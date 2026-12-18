use super::{Diagnostic, document, trackers, valid_id};
use crate::cartridge::{
    budget::RESIDENT_LIMIT,
    opus::{self, STEP, Usage},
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
mod wav;

pub(super) type Inputs = BTreeMap<String, Input>;
#[derive(PartialEq)]
pub(super) struct Input {
    pub name: String,
    usage: Usage,
    range: Range<u32>,
    bitrate: Option<i32>,
    mono: Option<bool>,
}

pub(super) fn source_name(name: &str) -> bool {
    super::asset_path(name, &["opus", "ogg", "wav", "flac", "mp3"])
}

pub(super) fn declarations(
    item: Option<&Item>,
    mesh: &[&str],
    modules: &trackers::Inputs,
) -> Result<Inputs, Diagnostic> {
    let mut inputs = Inputs::new();
    let Some(item) = item else { return Ok(inputs) };
    let table = item
        .as_table()
        .filter(|t| (1..=255).contains(&t.len()))
        .ok_or_else(|| Diagnostic::new("invalid", "expected [streams] with 1-255 IDs"))?;
    for (id, value) in table {
        if !valid_id(id) {
            return Err(Diagnostic::located(
                "streams",
                Some(id),
                "id",
                "expected a valid, distinct stream ID",
            ));
        }
        let error = |field, why| Diagnostic::at("streams", id, field, why);
        if mesh.binary_search(&id).is_ok() || modules.contains_key(id) {
            return Err(error("id", "stream ID already used by a mesh or tracker"));
        }
        let row = value
            .as_inline_table()
            .ok_or_else(|| error("source", "expected { source, usage, optional loop }"))?;
        for (field, _) in row {
            if !matches!(field, "source" | "usage" | "loop" | "bitrate" | "mono") {
                return Err(error(field, "unsupported stream setting"));
            }
        }
        let name = row
            .get("source")
            .and_then(|v| v.as_str())
            .ok_or_else(|| error("source", "provide a project-relative audio path"))?;
        if !source_name(name) {
            return Err(error(
                "source",
                &format!(
                    "{name:?}: use a project-relative path with ID names and .opus, .ogg, .wav, .flac or .mp3, such as audio/theme.wav"
                ),
            ));
        }
        let bitrate = row
            .get("bitrate")
            .map(|v| {
                v.as_integer()
                    .filter(|n| (32..=128).contains(n))
                    .map(|n| n as i32)
                    .ok_or_else(|| error("bitrate", "expected 32–128 total kbps"))
            })
            .transpose()?;
        let mono = row
            .get("mono")
            .map(|v| {
                v.as_bool()
                    .ok_or_else(|| error("mono", "expected true or false"))
            })
            .transpose()?;
        let usage = match row.get("usage").and_then(|v| v.as_str()) {
            Some("music") => Usage::Music,
            Some("dialogue") => Usage::Dialogue,
            Some("ambience") => Usage::Ambience,
            _ => return Err(error("usage", "expected music, dialogue or ambience")),
        };
        let mut range = 0..0;
        if let Some(v) = row.get("loop") {
            let invalid = || {
                error(
                    "loop",
                    "expected [start, exclusive end] in trimmed 48 kHz frames",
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
                usage,
                range,
                bitrate,
                mono,
            },
        );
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

enum Source<T> {
    Passthrough(T),
    Wave(wav::Wave),
}

// Feed exact pages to the upstream reader. No resynchronization, multiplexing,
// partial packets or continuation chains in this development profile.
fn parse(mut bytes: &[u8], budget: &mut usize) -> Result<Source<Recording>, &'static str> {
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
                return Ok(Source::Wave(v.finish()?));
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
                        vorbis = Some(compressed::Vorbis::new(b)?);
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
                    out.offsets.extend((out.packets.len() as u32).to_le_bytes());
                    out.packets.extend_from_slice(b);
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
                "opus {} id={} source_bytes={source} compiled_bytes={compiled} original={} packets={} index={} loop=8 stored={}",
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
                self.stored - packets - index - loops,
                self.stored,
                self.resident,
                opus::SCRATCH
            )?;
            if self.decode_work_bytes != 0 {
                writeln!(f, "source_decode_pcm16_bound={}", self.decode_work_bytes)?;
            }
        }
        Ok(())
    }
}

// Select by bytes on the same regular file we consume. A PCM master may be
// much larger than a source we must retain and decode in the editor.
fn read_source(
    root: &Path,
    input: &Input,
    limits: &mut super::SourceLimits,
    remaining: &mut usize,
    decoded: &mut usize,
    catalog: bool,
    meter: document::Work,
) -> Result<(Source<Recording>, usize), Diagnostic> {
    let name = &input.name;
    let path = super::source_path(root, name)?;
    let (file, len, pcm) = super::with_input(&path, format_args!("{name}:1"), |mut file| {
        let len = file.metadata()?.len();
        let mut tag = [0; 4];
        if len >= 4 {
            file.read_exact(&mut tag)?;
            file.rewind()?;
        }
        Ok((file, len, tag == *b"RIFF"))
    })
    .map_err(|detail| Diagnostic::new("io", detail))?;
    let base = if pcm {
        limits.pcm_bytes.max(limits.input_bytes)
    } else {
        limits.input_bytes
    };
    if len > (*remaining).min(limits.media_bytes().max(base)) as u64 {
        return Err(Diagnostic::new(
            "limit",
            "recording exceeds input allowance; shorten audio",
        ));
    }
    let size = len as usize;
    limits.extra_media -= size.saturating_sub(base);
    *remaining -= size;
    let source = if pcm {
        Source::Wave(wav::Wave::open(
            file,
            size,
            limits.input_bytes,
            catalog,
            meter,
        )?)
    } else {
        meter.reserve(size.max(limits.input_bytes))?;
        let mut data = Vec::new();
        file.take(len + 1)
            .read_to_end(&mut data)
            .map_err(|_| "recording read failed")?;
        if data.len() != size {
            return Err("recording changed during import; retry".into());
        }
        document::observe(root, name, &data)?;
        if data.starts_with(b"OggS") {
            parse(&data, decoded)?
        } else {
            Source::Wave(compressed::read(&data, decoded)?)
        }
    };
    Ok((source, size))
}

// One open per path, one encode per distinct recipe, one body per compiled payload.
// Catalog validation uses the same traversal but retains no packet bytes.
pub(super) fn process(
    root: &Path,
    inputs: &Inputs,
    limits: &mut super::SourceLimits,
    mut output: Option<&mut Vec<u8>>,
    meter: document::Work,
) -> Result<StreamReport, Diagnostic> {
    let mut report = StreamReport::default();
    if inputs.is_empty() {
        return Ok(report);
    }

    let mut sources = BTreeMap::new();
    let last: BTreeMap<_, _> = inputs.iter().map(|(id, item)| (&item.name, id)).collect();
    let mut recipes = BTreeMap::new();
    let mut work = RESIDENT_LIMIT / (2 * STEP as usize);
    let mut unique = BTreeMap::new();
    let mut remaining = RESIDENT_LIMIT;
    let mut decoded = RESIDENT_LIMIT;
    let mut bodies = Vec::new();
    let start = output.as_ref().map_or(0, |v| v.len());
    if let Some(v) = &mut output {
        v.extend([0; 4]);
        v.push(inputs.len() as u8);
    }
    for (id, input) in inputs {
        let name = &input.name;
        let error = |why: &str| Diagnostic::at("streams", id, name, why);
        let mut cost = RecordingCost {
            id: id.clone(),
            name: name.clone(),
            original: 0,
            packets: 0,
            index: 0,
            alias: None,
        };
        let mut store = |rec: Recording, cost: &mut RecordingCost| {
            if output.is_none() {
                return (0, id, rec.frames);
            }
            store(rec, id, cost, &mut unique, &mut bodies)
        };
        if let Entry::Vacant(entry) = sources.entry(name) {
            let (source, size) = read_source(
                root,
                input,
                limits,
                &mut remaining,
                &mut decoded,
                output.is_none(),
                meter,
            )
            .map_err(|e| {
                let mut diagnostic = error(&e.detail);
                if e.code == "limit" {
                    diagnostic.code = e.code;
                }
                diagnostic
            })?;
            cost.original = size;
            entry.insert(match source {
                Source::Passthrough(rec) => Source::Passthrough(store(rec, &mut cost)),
                Source::Wave(pcm) => Source::Wave(pcm),
            });
        }
        let (index, owner, frames) = match sources.get_mut(name).unwrap() {
            Source::Passthrough(row) => {
                if input.bitrate.is_some() || input.mono.is_some() {
                    return Err(error("bitrate and mono cannot change Opus passthrough"));
                }
                *row
            }
            Source::Wave(wave) => {
                let kbps = input.bitrate.unwrap_or(64);
                let mono = input.mono.unwrap_or(false) && wave.stereo;
                let entry = recipes.entry((name, kbps, mono));
                *match entry {
                    Entry::Occupied(e) => e.into_mut(),
                    Entry::Vacant(e) => {
                        let rec = wave
                            .convert(kbps, mono, &mut work, output.is_some())
                            .map_err(error)?;
                        if output.is_some()
                            && let Some(digest) = wave.finish().map_err(error)?
                        {
                            document::observe_input(root, name, cost.original, || digest)?;
                        }
                        e.insert(store(rec, &mut cost))
                    }
                }
            }
        };
        if last[name] == id {
            sources.remove(name);
        }
        if input.range.end > frames {
            return Err(error("loop exceeds trimmed Opus duration"));
        }
        if owner != id {
            cost.alias = Some(owner.clone());
        }
        if let Some(v) = &mut output {
            v.push(id.len() as u8);
            v.extend(id.as_bytes());
            v.extend([index, input.usage as u8]);
            v.extend(input.range.start.to_le_bytes());
            v.extend(input.range.end.to_le_bytes());
        }
        report.assets.push(cost);
    }
    report.decode_work_bytes = RESIDENT_LIMIT - decoded;
    if let Some(v) = output {
        v.extend(bodies);
        report.resident = v.len() - start - 4;
        v.extend(Sha256::digest(&v[start + 4..]));
        report.stored = report.resident + 32;
        v[start..start + 4].copy_from_slice(&(report.stored as u32).to_le_bytes());
    }
    Ok(report)
}

type Row<'a> = (u8, &'a String, u32);

fn store<'a>(
    rec: Recording,
    id: &'a String,
    cost: &mut RecordingCost,
    unique: &mut BTreeMap<[u8; 32], Row<'a>>,
    bodies: &mut Vec<u8>,
) -> Row<'a> {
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
    *unique.entry(key.into()).or_insert_with(|| {
        cost.index = rec.offsets.len();
        cost.packets = rec.packets.len();
        bodies.extend(((header.len() + cost.index + cost.packets) as u32).to_le_bytes());
        bodies.extend(header);
        bodies.extend(rec.offsets);
        bodies.extend(rec.packets);
        (next, id, rec.frames)
    })
}
