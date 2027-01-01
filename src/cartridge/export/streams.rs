use super::{Diagnostic, document};
use crate::cartridge::{
    codec,
    opus::{self, STEP, Usage},
    qoa, samples,
};
use ogg::reading::{BasePacketReader, PageParser};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, btree_map::Entry},
    fmt,
    io::{Read, Seek},
    ops::Range,
    path::Path,
};
use toml_edit::Item;

mod compressed;
mod effects;
pub use effects::{SampleCost, SampleReport};
mod wav;

pub(super) type Inputs = BTreeMap<String, Input>;
#[derive(PartialEq)]
pub(super) struct Input {
    pub name: String,
    target: Target,
    range: Range<u32>,
    mono: Option<bool>,
}

impl Input {
    pub(super) fn section(&self) -> &'static str {
        match self.target {
            Target::Sample(_) => "samples",
            Target::Stream(..) => "streams",
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Target {
    Stream(Usage, Option<i32>),
    Sample(Option<u32>),
}

pub(super) fn source_name(name: &str) -> bool {
    super::asset_path(name, &["opus", "ogg", "wav", "flac", "mp3"])
}

pub(super) fn declarations(
    streams: Option<&Item>,
    samples: Option<&Item>,
) -> Result<Inputs, Diagnostic> {
    let mut inputs = Inputs::new();
    for (section, item, effect) in [("streams", streams, false), ("samples", samples, true)] {
        let Some(item) = item else { continue };
        let table = item
            .as_table()
            .filter(|t| !t.is_empty() && (effect || t.len() <= 255))
            .ok_or_else(|| {
                Diagnostic::new(
                    "invalid",
                    if effect {
                        "expected [samples] with at least one ID"
                    } else {
                        "expected [streams] with 1-255 IDs"
                    },
                )
            })?;
        for (id, value) in table {
            let error = |field, why| Diagnostic::at(section, id, field, why);
            let row = value.as_inline_table();
            if let Some(row) = row {
                for (field, _) in row {
                    if !matches!(field, "source" | "usage" | "loop" | "mono")
                        && field != if effect { "sample_rate" } else { "bitrate" }
                    {
                        return Err(error(
                            field,
                            if effect {
                                "expected source, optional sample_rate, mono and loop"
                            } else {
                                "unsupported stream setting"
                            },
                        ));
                    }
                }
            } else if !effect || value.as_str().is_none() {
                return Err(error(
                    "source",
                    if effect {
                        "expected a path or { source, optional sample_rate, mono, loop }"
                    } else {
                        "expected { source, usage, optional loop }"
                    },
                ));
            }
            let get = |key: &str| row.and_then(|r| r.get(key));
            let name = value
                .as_str()
                .or_else(|| get("source").and_then(|v| v.as_str()))
                .ok_or_else(|| error("source", "provide a project-relative audio path"))?;
            if !source_name(name) {
                return Err(error(
                    "source",
                    &format!(
                        "{name:?}: use a project-relative path with ID names and .opus, .ogg, .wav, .flac or .mp3, such as audio/theme.wav"
                    ),
                ));
            }
            let target = if effect {
                if get("usage").is_some_and(|v| v.as_str() != Some("effect")) {
                    return Err(error(
                        "usage",
                        "[samples] holds effects; put music, dialogue and ambience in [streams]",
                    ));
                }
                let rate = get("sample_rate")
                    .map(|v| {
                        v.as_integer()
                            .and_then(|n| u32::try_from(n).ok())
                            .filter(|&n| qoa::supported_rate(n))
                            .ok_or_else(|| {
                                error("sample_rate", "expected an integer from 8000 to 48000 Hz")
                            })
                    })
                    .transpose()?;
                Target::Sample(rate)
            } else {
                let bitrate = get("bitrate")
                    .map(|v| {
                        v.as_integer()
                            .filter(|n| (32..=128).contains(n))
                            .map(|n| n as i32)
                            .ok_or_else(|| error("bitrate", "expected 32–128 total kbps"))
                    })
                    .transpose()?;
                let usage = match get("usage").and_then(|v| v.as_str()) {
                    Some("music") => Usage::Music,
                    Some("dialogue") => Usage::Dialogue,
                    Some("ambience") => Usage::Ambience,
                    _ => return Err(error("usage", "expected music, dialogue or ambience")),
                };
                Target::Stream(usage, bitrate)
            };
            let mono = get("mono")
                .map(|v| {
                    v.as_bool()
                        .ok_or_else(|| error("mono", "expected true or false"))
                })
                .transpose()?;
            let mut range = 0..0;
            if let Some(v) = get("loop") {
                let invalid = || {
                    error(
                        "loop",
                        if effect {
                            "expected [start, exclusive end] in output sample frames"
                        } else {
                            "expected [start, exclusive end] in trimmed 48 kHz frames"
                        },
                    )
                };
                let a = v.as_array().filter(|a| a.len() == 2).ok_or_else(invalid)?;
                let frame = |i| {
                    a.get(i)
                        .and_then(|v| v.as_integer())
                        .and_then(|n| u32::try_from(n).ok())
                        .ok_or_else(invalid)
                };
                range = frame(0)?..frame(1)?;
                if range.is_empty() {
                    return Err(invalid());
                }
            }
            inputs.insert(
                id.to_owned(),
                Input {
                    name: name.to_owned(),
                    target,
                    range,
                    mono,
                },
            );
        }
    }
    Ok(inputs)
}

fn take<'a>(bytes: &mut &'a [u8], n: usize) -> Result<&'a [u8], &'static str> {
    bytes.split_off(..n).ok_or("truncated recording")
}
fn tags(mut bytes: &[u8]) -> Result<(), &'static str> {
    if take(&mut bytes, 8)? != b"OpusTags" {
        return Err("missing OpusTags");
    }
    comments(bytes, false)
}
fn comments(mut bytes: &[u8], flac: bool) -> Result<(), &'static str> {
    fn len(b: &mut &[u8]) -> Result<usize, &'static str> {
        Ok(u32::from_le_bytes(take(b, 4)?.try_into().unwrap()) as usize)
    }
    let n = len(&mut bytes)?;
    std::str::from_utf8(take(&mut bytes, n)?).map_err(|_| "invalid vendor UTF-8")?;
    for _ in 0..len(&mut bytes)? {
        let n = len(&mut bytes)?;
        let tag = take(&mut bytes, n)?;
        let (key, _) = std::str::from_utf8(tag)
            .ok()
            .and_then(|s| s.split_once('='))
            .ok_or("invalid audio comment")?;
        if flac
            && (key.eq_ignore_ascii_case("metadata_block_picture")
                || key.eq_ignore_ascii_case("coverart"))
        {
            return Err("remove embedded FLAC artwork");
        }
        if key.is_empty()
            || !key.bytes().all(|b| (32..=125).contains(&b))
            || key.get(..4).is_some_and(|k| k.eq_ignore_ascii_case("loop"))
        {
            return Err("invalid comment or embedded loop; declare loop in ax.toml");
        }
    }
    if !bytes.is_empty() {
        return Err("unsupported comment padding");
    }
    Ok(())
}

#[derive(Default)]
struct Recording {
    channels: u8,
    skip: u16,
    frames: u32,
    offsets: Vec<u8>,
    packets: Vec<u8>,
}

const MEMORY: &str = "not enough import memory for recording";

fn reserve_exact_to(bytes: &mut Vec<u8>, target: usize) -> Result<(), &'static str> {
    if bytes.capacity() >= target {
        return Ok(());
    }
    bytes
        .try_reserve_exact(target - bytes.len())
        .map_err(|_| MEMORY)?;
    if bytes.capacity() > target {
        return Err(MEMORY);
    }
    Ok(())
}

fn grow_target(capacity: usize, need: usize, limit: usize) -> usize {
    let doubled = capacity.saturating_mul(2).max(need);
    if doubled <= limit {
        doubled
    } else {
        need + (limit - need) / 2
    }
}

fn reclaim_spare(bytes: &mut Vec<u8>, min: usize, max: usize) -> Result<(), &'static str> {
    if bytes.capacity() <= max {
        return Ok(());
    }
    bytes.shrink_to(min);
    if bytes.capacity() > max {
        bytes.shrink_to_fit();
        if bytes.capacity() < min {
            bytes
                .try_reserve_exact(min - bytes.len())
                .map_err(|_| MEMORY)?;
        }
        if bytes.capacity() > max {
            return Err(MEMORY);
        }
    }
    Ok(())
}

impl Recording {
    fn storage(&self) -> usize {
        self.offsets.capacity() + self.packets.capacity()
    }

    fn length(&self) -> usize {
        self.offsets.len() + self.packets.len()
    }

    fn append(&mut self, packet: &[u8]) {
        self.offsets
            .extend((self.packets.len() as u32).to_le_bytes());
        self.packets.extend_from_slice(packet);
    }

    fn push(&mut self, packet: &[u8], available: usize) -> Result<(), &'static str> {
        // Include the final offset. A passthrough track has no PCM work to
        // charge, but both its index and its packets stay live during packing.
        let size = self.offsets.len() + 8 + self.packets.len() + packet.len();
        if size > available || size > u32::MAX as usize {
            return Err(MEMORY);
        }
        self.offsets.try_reserve(8).map_err(|_| MEMORY)?;
        self.packets.try_reserve(packet.len()).map_err(|_| MEMORY)?;
        self.append(packet);
        Ok(())
    }

    // Bound both capacities before allocating. Double while it fits, halve
    // the remaining slack near the cap, and reclaim spare capacity only when
    // a valid sum cannot otherwise grow.
    fn push_bounded(&mut self, packet: &[u8], available: usize) -> Result<(), &'static str> {
        let offsets_need = self.offsets.len().checked_add(8).ok_or(MEMORY)?;
        let packets_need = self.packets.len().checked_add(packet.len()).ok_or(MEMORY)?;
        let size = offsets_need.checked_add(packets_need).ok_or(MEMORY)?;
        if size > available || size > u32::MAX as usize {
            return Err(MEMORY);
        }
        let mut offsets_cap = self.offsets.capacity();
        let mut packets_cap = self.packets.capacity();
        if offsets_cap < offsets_need {
            let mut reserve = packets_cap.max(packets_need);
            if offsets_need.saturating_add(reserve) > available {
                reclaim_spare(&mut self.packets, packets_need, available - offsets_need)?;
                packets_cap = self.packets.capacity();
                reserve = packets_cap.max(packets_need);
                if offsets_need.saturating_add(reserve) > available {
                    return Err(MEMORY);
                }
            }
            let target = grow_target(offsets_cap, offsets_need, available - reserve);
            reserve_exact_to(&mut self.offsets, target)?;
            offsets_cap = self.offsets.capacity();
        }
        if packets_cap < packets_need {
            if packets_need.saturating_add(offsets_cap) > available {
                reclaim_spare(&mut self.offsets, offsets_need, available - packets_need)?;
                offsets_cap = self.offsets.capacity();
                if packets_need.saturating_add(offsets_cap) > available {
                    return Err(MEMORY);
                }
            }
            let target = grow_target(packets_cap, packets_need, available - offsets_cap);
            reserve_exact_to(&mut self.packets, target)?;
            packets_cap = self.packets.capacity();
        }
        if offsets_cap.saturating_add(packets_cap) > available {
            return Err(MEMORY);
        }
        self.append(packet);
        Ok(())
    }

    // An Opus source used as a short effect needs the audible PCM region,
    // with the header pre-skip and final granule applied once.
    fn decode(&self, budget: &mut usize) -> Result<wav::Wave, &'static str> {
        use ::opus::{Channels, Decoder};
        let channels = self.channels as usize;
        let len = self.frames as usize * channels;
        *budget = budget
            .checked_sub((self.offsets.len() / 4 - 1) * STEP as usize * channels * 2)
            .ok_or("source decode allowance exceeded")?;
        if *budget < self.storage() {
            return Err(MEMORY);
        }
        let mut pcm = Vec::new();
        pcm.try_reserve_exact(len)
            .map_err(|_| "cannot allocate decoded sample")?;
        let mut decoder = Decoder::new(
            48000,
            if channels == 1 {
                Channels::Mono
            } else {
                Channels::Stereo
            },
        )
        .map_err(|_| "cannot initialize Opus decoder")?;
        let mut block = [0; 2 * STEP as usize];
        let mut start = 0;
        for offset in self.offsets.chunks_exact(4).skip(1) {
            let end = u32::from_le_bytes(offset.try_into().unwrap()) as usize;
            let n = decoder
                .decode(&self.packets[start..end], &mut block, false)
                .map_err(|_| "cannot decode Opus effect")?;
            if n != STEP as usize {
                return Err("invalid Opus effect duration");
            }
            let first = if start == 0 {
                self.skip as usize * channels
            } else {
                0
            };
            let count = (len - pcm.len()).min(n * channels - first);
            pcm.extend_from_slice(&block[first..first + count]);
            start = end;
        }
        if pcm.len() != len {
            return Err("truncated Opus effect");
        }
        Ok(wav::Wave::decoded(
            pcm.into_boxed_slice(),
            48000,
            channels,
            self.frames,
        ))
    }
}

enum Source {
    Passthrough(Recording),
    Wave(wav::Wave),
    Streamed(wav::Streamed),
}

impl Source {
    fn storage(&self) -> usize {
        match self {
            Source::Wave(w) => w.storage(),
            Source::Passthrough(rec) => rec.storage(),
            Source::Streamed(s) => s.pcm_bytes,
        }
    }
}

#[cfg(test)]
fn parse(bytes: &[u8], budget: &mut usize) -> Result<Source, &'static str> {
    parse_with(bytes, budget, None)
}

// Feed exact pages to the upstream reader. No resynchronization, multiplexing,
// partial packets or continuation chains in this development profile.
fn parse_with(
    mut bytes: &[u8],
    budget: &mut usize,
    settings: Option<compressed::StreamSettings>,
) -> Result<Source, &'static str> {
    let mut reader = BasePacketReader::new();
    let mut vorbis: Option<compressed::Vorbis> = None;
    let mut out = Recording::default();
    let serial = bytes.get(14..18).ok_or("truncated Ogg header")?;
    let mut sequence = 0u32;
    let mut decoded = 0u32;
    loop {
        let h: [u8; 27] = take(&mut bytes, 27)?.try_into().unwrap();
        let eos = h[5] == 4;
        let flags_ok = match sequence {
            0 => h[5] == 2,
            1 => h[5] == 0,
            _ => h[5] == 0 || eos,
        };
        if &h[..4] != b"OggS"
            || !flags_ok
            || h[18..22] != sequence.to_le_bytes()
            || serial != &h[14..18]
        {
            return Err("invalid Ogg capture, flags, stream serial or sequence");
        }
        let (mut parser, n) = PageParser::new(h).map_err(|_| "invalid Ogg header")?;
        let lace = take(&mut bytes, n)?;
        if n == 0 || lace.last() == Some(&255) {
            return Err("empty or continued Ogg page");
        }
        let size = parser.parse_segments(lace.to_vec());
        let page = parser
            .parse_packet_data(take(&mut bytes, size)?.to_vec())
            .map_err(|_| "invalid Ogg checksum")?;
        reader
            .push_page(page)
            .map_err(|_| "invalid Ogg packet sequence")?;
        let granule = u64::from_le_bytes(h[6..14].try_into().unwrap());
        if let Some(mut v) = vorbis {
            v.page(&mut reader, sequence, granule, eos, budget)?;
            if eos {
                if !bytes.is_empty() {
                    return Err("chained Vorbis stream");
                }
                return v.finish();
            }
            vorbis = Some(v);
            sequence += 1;
            continue;
        }
        while let Some(p) = reader.read_packet() {
            let b = p.data.as_slice();
            if sequence < 2 && (granule != 0 || b.len() != size) {
                return Err("expected one Opus header per page at zero");
            }
            match sequence {
                0 => {
                    if b.starts_with(b"\x01vorbis") {
                        vorbis = Some(compressed::Vorbis::new(b, settings)?);
                        continue;
                    }
                    if b.len() != 19
                        || &b[..9] != b"OpusHead\x01"
                        || !matches!(b[9], 1 | 2)
                        || b[16..] != [0; 3]
                    {
                        return Err(
                            "expected OpusHead v1, mono/stereo, zero gain and mapping family 0",
                        );
                    }
                    out.channels = b[9];
                    out.skip = u16::from_le_bytes([b[10], b[11]]);
                    if out.skip >= 960 {
                        return Err("unsupported Opus pre-skip");
                    }
                }
                1 => tags(b)?,
                _ => {
                    opus::packet(b, out.channels)?;
                    decoded = decoded.checked_add(STEP).ok_or("Opus duration overflow")?;
                    out.push(b, *budget)?;
                }
            }
        }
        if eos {
            if !bytes.is_empty()
                || granule > u64::from(decoded)
                || granule <= u64::from(decoded - STEP)
                || granule <= u64::from(out.skip)
            {
                return Err("invalid final Opus trim or chained stream");
            }
            out.frames = granule as u32 - u32::from(out.skip);
            out.offsets.extend((out.packets.len() as u32).to_le_bytes());
            return Ok(Source::Passthrough(out));
        }
        if granule != u64::from(decoded) {
            return Err("inconsistent Opus page duration");
        }
        sequence += 1;
    }
}

#[derive(Debug, Default)]
pub struct StreamReport {
    pub assets: Vec<RecordingCost>,
    pub index_saved: usize,
    pub stored: usize,
    pub resident: usize,
    pub decode_work_bytes: usize,
}
#[derive(Debug)]
pub struct RecordingCost {
    pub id: String,
    pub name: String,
    pub original: usize,
    pub packets: usize,
    pub index: usize,
    pub alias: Option<String>,
}
impl fmt::Display for StreamReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (mut original, mut packets, mut index) = (0, 0, 0);
        let mut sources = BTreeMap::new();
        let mut payloads = BTreeMap::new();
        for a in &self.assets {
            // Per-ID sizes include shared bytes; only the first charge contributes to totals.
            let source = sources.entry(&a.name).or_insert(a.original);
            let compiled = a
                .alias
                .as_ref()
                .map_or(a.packets + a.index, |id| payloads[id]);
            payloads.insert(&a.id, compiled);
            original += a.original;
            packets += a.packets;
            index += a.index;
            write!(
                f,
                "opus {} id={} source_bytes={source} compiled_bytes={compiled} original={} packets={} index={} loop=8 packed={} stored=shared",
                a.name,
                a.id,
                a.original,
                a.packets,
                a.index,
                11 + a.id.len() + a.packets + a.index + if a.alias.is_none() { 15 } else { 0 }
            )?;
            if let Some(id) = &a.alias {
                write!(f, " alias={id}")?;
            }
            writeln!(f)?;
        }
        if self.stored != 0 {
            let loops = 8 * self.assets.len();
            writeln!(
                f,
                "streams original={original} packets={packets} index={index} loops={loops} metadata={} stored={} resident={} admission_scratch={}",
                self.resident + 32 + self.index_tag() - packets - index - loops,
                self.stored,
                self.resident,
                opus::SCRATCH
            )?;
            if self.index_saved != 0 {
                writeln!(f, "opus indexes saved={}", self.index_saved)?;
            }
            if self.decode_work_bytes != 0 {
                writeln!(f, "source_decode_pcm16_bound={}", self.decode_work_bytes)?;
            }
        }
        Ok(())
    }
}

// Select by bytes on the same regular file we consume. A PCM master may be
// much larger than a source we must retain and decode in the editor.
pub(super) fn classify(file: &mut std::fs::File) -> std::io::Result<(u64, bool)> {
    let len = file.metadata()?.len();
    let mut tag = [0; 4];
    if len >= 4 {
        file.read_exact(&mut tag)?;
        file.rewind()?;
    }
    Ok((len, tag == *b"RIFF"))
}

pub(super) fn recording_limit(pcm: bool, limits: super::SourceLimits) -> usize {
    if pcm {
        limits.pcm_bytes.max(limits.media_bytes())
    } else {
        limits.media_bytes()
    }
}

fn open_source(
    root: &Path,
    name: &str,
    limits: super::SourceLimits,
) -> Result<(std::fs::File, usize, bool), Diagnostic> {
    let path = super::source_path(root, name)?;
    let (file, len, pcm) = super::with_input(&path, format_args!("{name}:1"), |mut file| {
        let (len, pcm) = classify(&mut file)?;
        Ok((file, len, pcm))
    })
    .map_err(|detail| Diagnostic::new("io", detail))?;
    if len > recording_limit(pcm, limits) as u64 {
        return Err(Diagnostic::new(
            "limit",
            "recording exceeds input allowance; shorten audio",
        ));
    }
    Ok((file, len as usize, pcm))
}

pub(super) fn wav_header(
    file: std::fs::File,
    size: usize,
    limits: super::SourceLimits,
    meter: document::Work,
) -> Result<[u8; 32], Diagnostic> {
    Ok(wav::Wave::open(file, size, limits.input_bytes, true, meter)?.header_digest())
}

pub(super) fn wav_headers(
    root: &Path,
    name: &str,
    limits: super::SourceLimits,
    meter: document::Work,
) -> Result<Option<[u8; 32]>, Diagnostic> {
    let (file, size, pcm) = open_source(root, name, limits)?;
    if !pcm {
        return Ok(None);
    }
    Ok(Some(wav_header(file, size, limits, meter)?))
}

fn read_source(
    root: &Path,
    input: &Input,
    limits: super::SourceLimits,
    decoded: &mut usize,
    catalog: bool,
    single: bool,
    meter: document::Work,
) -> Result<(Source, usize), Diagnostic> {
    let name = &input.name;
    let (file, size, pcm) = open_source(root, name, limits)?;
    let source = if pcm {
        let wave = wav::Wave::open(file, size, limits.input_bytes, catalog, meter)?;
        if catalog {
            document::observe_headers(name, wave.header_digest());
        }
        Source::Wave(wave)
    } else {
        meter.reserve(size)?;
        *decoded = decoded.checked_sub(size).ok_or(MEMORY)?;
        let data = super::buffer_input(file, size).map_err(|_| "recording read failed")?;
        if data.len() != size {
            return Err("recording changed during import; retry".into());
        }
        document::observe(root, name, &data)?;
        let settings = if single {
            let Target::Stream(_, bitrate) = input.target else {
                unreachable!()
            };
            Some(compressed::StreamSettings {
                kbps: bitrate.unwrap_or(64),
                mono: input.mono.unwrap_or(false),
                encode: !catalog,
                available: *decoded,
            })
        } else {
            None
        };
        let source = if data.starts_with(b"OggS") {
            parse_with(&data, decoded, settings)?
        } else {
            compressed::read_with(&data, decoded, settings)?
        };
        *decoded += size;
        source
    };
    Ok((source, size))
}

// Visit streams first so that an Opus source can pass through intact before
// a sample recipe decodes it. Both tables share sources and the host workspace.
pub(super) fn process(
    root: &Path,
    inputs: &Inputs,
    limits: super::SourceLimits,
    mut output: Option<(&mut Vec<u8>, &mut Vec<u8>)>,
    meter: document::Work,
) -> Result<(StreamReport, SampleReport), Diagnostic> {
    let mut music = OpusPack::default();
    let mut effects = effects::Effects::default();
    let streams = inputs
        .iter()
        .filter(|(_, input)| matches!(input.target, Target::Stream(..)));
    let samples = inputs
        .iter()
        .filter(|(_, input)| matches!(input.target, Target::Sample(_)));
    let count = streams.clone().count();
    // Leave space for the IDs before the unique payloads so sealing never
    // has to copy an entire soundtrack into a second allocation.
    let directory = streams.clone().map(|(id, _)| 11 + id.len()).sum::<usize>();
    let mut sources: BTreeMap<_, (Source, usize)> = BTreeMap::new();
    let ordered = streams.chain(samples);
    let last: BTreeMap<_, _> = ordered.clone().map(|(id, item)| (&item.name, id)).collect();
    let workspace = super::workspace();
    let mut retained = 0;
    if let Some((streams, effects)) = &mut output {
        if count > 0 {
            streams.extend([0; 4]);
            streams.push(count as u8);
            streams.resize(5 + directory, 0);
        }
        if count < inputs.len() {
            effects.extend([0; 4]);
            effects.push(samples::VERSION);
            effects.extend(((inputs.len() - count) as u32).to_le_bytes());
        }
    }
    for (id, input) in ordered {
        let name = &input.name;
        let error = |why: &str| Diagnostic::at(input.section(), id, name, why);
        let entry = sources.entry(name);
        if let Entry::Occupied(cached) = &entry {
            retained -= cached.get().0.storage();
        }
        let single = matches!(&entry, Entry::Vacant(_))
            && last[name] == id
            && matches!(input.target, Target::Stream(..));
        let packed = output.as_ref().map_or(0, |(v, s)| v.len() + s.len());
        let prior_decode = workspace
            .checked_sub(retained + packed)
            .ok_or_else(|| error(MEMORY))?;
        let mut decoded = prior_decode;
        let mut original = 0;
        let (source, size) = match entry {
            Entry::Occupied(e) => e.into_mut(),
            Entry::Vacant(e) => {
                let loaded = read_source(
                    root,
                    input,
                    limits,
                    &mut decoded,
                    output.is_none(),
                    single,
                    meter,
                )
                .map_err(|e| {
                    let mut diagnostic = error(&e.detail);
                    if e.code == "limit" {
                        diagnostic.code = e.code;
                    }
                    diagnostic
                })?;
                original = loaded.1;
                e.insert(loaded)
            }
        };
        let fingerprint = match input.target {
            Target::Sample(_) => {
                if let Source::Passthrough(rec) = source {
                    *source = Source::Wave(rec.decode(&mut decoded).map_err(error)?);
                }
                effects.report.decode_work_bytes += prior_decode - decoded;
                let Source::Wave(wave) = source else {
                    unreachable!()
                };
                let available = prior_decode.saturating_sub(wave.storage());
                effects
                    .write(
                        input,
                        id,
                        wave,
                        (original, *size),
                        output.as_mut().map(|(_, v)| (&mut **v, available)),
                    )
                    .map_err(error)?
            }
            Target::Stream(..) => {
                music.report.decode_work_bytes += prior_decode - decoded;
                let available = prior_decode.saturating_sub(source.storage());
                music
                    .write(
                        input,
                        id,
                        source,
                        original,
                        output.as_mut().map(|(v, _)| (&mut **v, available)),
                    )
                    .map_err(error)?
            }
        };
        if let Some(hash) = fingerprint {
            document::observe_input(root, name, *size, || hash)?;
        }
        if last[name] == id {
            sources.remove(name);
        } else {
            // Later stream IDs use the recipe row. Only an effect still
            // needs the original packets to decode its PCM.
            if matches!(inputs[last[name]].target, Target::Stream(..))
                && let Source::Passthrough(rec) = source
            {
                rec.offsets = Vec::new();
                rec.packets = Vec::new();
            }
            retained += source.storage();
        }
    }
    let mut report = music.report;
    let mut samples = effects.report;
    if let Some((v, s)) = output {
        if count > 0 {
            v[5..5 + directory].copy_from_slice(&music.directory);
        }
        if !v.is_empty() {
            let mut packed = std::mem::take(v);
            report.resident = packed.len() - 4;
            v.extend([0; 4]);
            codec::encode(v, &[&packed[4..]])?;
            if report.assets.iter().map(|a| a.index).sum::<usize>() >= 2048
                && let Some(trial) = shorter_index(&v[4..], &mut packed[4..])
            {
                report.index_saved = v.len() - 4 - opus::DELTA.len() - trial.len();
                v.truncate(4);
                v.extend(opus::DELTA);
                v.extend(trial);
            }
            report.stored = seal(v);
        }
        samples.stored = seal(s);
        samples.resident = samples::directory_bytes(samples.assets.len()) + samples.pcm_bytes;
    }
    Ok((report, samples))
}

impl StreamReport {
    pub(super) fn index_tag(&self) -> usize {
        usize::from(self.index_saved != 0) * opus::DELTA.len()
    }
}

// The original checked frame is already a lossless reference. Reuse
// the packed bank as the decode destination and compare the inverse
// against that reference in bands, without retaining a second bank.
fn shorter_index(ordinary: &[u8], bank: &mut [u8]) -> Option<Vec<u8>> {
    let limit = ordinary
        .len()
        .checked_sub(1 + opus::DELTA.len())?
        .min(crate::cartridge::MAX_PACKAGED_BYTES);
    opus::convert(bank, opus::Index::Lengths).ok()?;
    let trial = codec::bounded(&[bank], limit, false).ok()??;
    codec::decode(&trial, bank).ok()?;
    opus::convert(bank, opus::Index::Offsets).ok()?;
    let mut reference = codec::stream(ordinary).ok()?;
    let mut temp = Vec::new();
    let n = bank.len().min(codec::SCRATCH);
    temp.try_reserve_exact(n).ok()?;
    temp.resize(n, 0);
    for part in bank.chunks(n) {
        let buf = &mut temp[..part.len()];
        reference.read_exact(buf).ok()?;
        if part != buf {
            return None;
        }
    }
    (reference.read(&mut [0]).ok()? == 0).then_some(trial)
}

fn seal(bytes: &mut Vec<u8>) -> usize {
    if bytes.is_empty() {
        return 0;
    }
    bytes.extend(Sha256::digest(&bytes[4..]));
    let size = bytes.len() - 4;
    bytes[..4].copy_from_slice(&(size as u32).to_le_bytes());
    size
}

type Row<'a> = (u8, &'a String, u32);

#[derive(Default)]
struct OpusPack<'a> {
    report: StreamReport,
    recipes: BTreeMap<(&'a String, Option<i32>, bool), Row<'a>>,
    unique: BTreeMap<[u8; 32], Row<'a>>,
    directory: Vec<u8>,
}

impl<'a> OpusPack<'a> {
    fn write(
        &mut self,
        input: &'a Input,
        id: &'a String,
        source: &mut Source,
        original: usize,
        mut output: Option<(&mut Vec<u8>, usize)>,
    ) -> Result<Option<[u8; 32]>, &'static str> {
        let Target::Stream(usage, bitrate) = input.target else {
            unreachable!()
        };
        let name = &input.name;
        let mut fingerprint = None;
        let mut cost = RecordingCost {
            id: id.clone(),
            name: name.clone(),
            original,
            packets: 0,
            index: 0,
            alias: None,
        };
        let key = match source {
            Source::Passthrough(_) => {
                if bitrate.is_some() || input.mono.is_some() {
                    return Err("bitrate and mono cannot change Opus passthrough");
                }
                (name, None, false)
            }
            Source::Wave(wave) => (
                name,
                Some(bitrate.unwrap_or(64)),
                input.mono.unwrap_or(false) && wave.stereo,
            ),
            Source::Streamed(streamed) => (
                name,
                Some(bitrate.unwrap_or(64)),
                input.mono.unwrap_or(false) && streamed.stereo,
            ),
        };
        let (index, owner, frames) = *match self.recipes.entry(key) {
            Entry::Occupied(e) => e.into_mut(),
            Entry::Vacant(e) => {
                let converted;
                let rec = match source {
                    Source::Passthrough(rec) => &*rec,
                    Source::Wave(wave) => {
                        converted =
                            wave.convert(key.1.unwrap(), key.2, output.as_ref().map(|f| f.1))?;
                        if let Some((_, available)) = &mut output {
                            *available = available.saturating_sub(converted.storage());
                            fingerprint = wave.finish()?;
                        }
                        &converted
                    }
                    Source::Streamed(streamed) => {
                        if let Some((_, available)) = &mut output {
                            if streamed.recording.length() > *available {
                                return Err(MEMORY);
                            }
                            *available = available.saturating_sub(streamed.recording.storage());
                        }
                        &streamed.recording
                    }
                };
                e.insert(if let Some((bytes, available)) = &mut output {
                    store(rec, id, &mut cost, &mut self.unique, bytes, *available)?
                } else {
                    (0, id, rec.frames)
                })
            }
        };
        if input.range.end > frames {
            return Err("loop exceeds trimmed Opus duration");
        }
        if owner != id {
            cost.alias = Some(owner.clone());
        }
        if output.is_some() {
            let v = &mut self.directory;
            v.push(id.len() as u8);
            v.extend(id.as_bytes());
            v.extend([index, usage as u8]);
            v.extend(input.range.start.to_le_bytes());
            v.extend(input.range.end.to_le_bytes());
        }
        self.report.assets.push(cost);
        Ok(fingerprint)
    }
}

fn store<'a>(
    rec: &Recording,
    id: &'a String,
    cost: &mut RecordingCost,
    unique: &mut BTreeMap<[u8; 32], Row<'a>>,
    bodies: &mut Vec<u8>,
    available: usize,
) -> Result<Row<'a>, &'static str> {
    let count = rec.offsets.len() / 4 - 1;
    let mut header = vec![rec.channels];
    header.extend(rec.skip.to_le_bytes());
    header.extend(rec.frames.to_le_bytes());
    header.extend((count as u32).to_le_bytes());
    let key = Sha256::new()
        .chain_update(&header)
        .chain_update(&rec.offsets)
        .chain_update(&rec.packets)
        .finalize();
    let next = unique.len() as u8;
    let entry = match unique.entry(key.into()) {
        Entry::Occupied(e) => return Ok(*e.get()),
        Entry::Vacant(e) => e,
    };
    cost.index = rec.offsets.len();
    cost.packets = rec.packets.len();
    let length = header.len() + cost.index + cost.packets;
    if length + 4 > available {
        return Err(MEMORY);
    }
    bodies
        .try_reserve_exact(length + 4 + 32)
        .map_err(|_| MEMORY)?;
    bodies.extend((length as u32).to_le_bytes());
    bodies.extend(header);
    bodies.extend(&rec.offsets);
    bodies.extend(&rec.packets);
    Ok(*entry.insert((next, id, rec.frames)))
}
