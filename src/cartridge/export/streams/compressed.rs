//! Export-only readers. Never reserve from the recording's claimed total duration.
use super::{
    Source, comments, take,
    wav::{self, Converter, Wave},
};
use crate::cartridge::qoa;
use ogg::reading::BasePacketReader;
use sha2::{Digest, Sha256};
use std::io::Cursor;
use symphonia::core::{
    codecs::audio::{
        AudioCodecParameters, AudioDecoder, AudioDecoderOptions,
        well_known::{CODEC_ID_FLAC, CODEC_ID_MP3, CODEC_ID_VORBIS},
    },
    formats::FormatReader,
    io::MediaSourceStream,
    packet::Packet,
    units::{Duration, Timestamp},
};
use symphonia::default::{
    formats::{FlacReader, MpaReader},
    get_codecs,
};

const LIMIT: &str = "decoded recording allowance exceeded; shorten audio";
const SPEC: &str =
    "expected mono/stereo at 8000–48000 Hz for FLAC, 44100 or 48000 Hz for MP3 and Vorbis";
const FLAC: &str = "expected 8/16/24-bit FLAC with STREAMINFO, optional comments and padding";
const MP3: &str = "expected MPEG-1 Layer III with Xing/Info length and gapless encoder tag";
const VORBIS: &str = "expected Ogg Vorbis with libvorbis quality 3, 4 or 5 setup";

#[derive(Clone, Copy)]
pub(super) struct StreamSettings {
    pub(super) kbps: i32,
    pub(super) mono: bool,
    pub(super) encode: bool,
    pub(super) available: usize,
}

struct Pcm {
    rate: u32,
    channels: usize,
    frames: usize,
    mode: Mode,
}

enum Mode {
    Buffered(Vec<i16>),
    Streamed(Box<Streaming>),
}

enum StreamState {
    Catalog,
    Active(Box<Converter>),
    Failed(&'static str),
}

struct Streaming {
    settings: StreamSettings,
    block: Vec<i16>,
    state: StreamState,
}

impl Streaming {
    fn flush(&mut self) {
        if self.block.is_empty() {
            return;
        }
        let cap = self.block.capacity().saturating_mul(size_of::<i16>());
        let available = self.settings.available.saturating_sub(cap);
        let StreamState::Active(converter) = &mut self.state else {
            self.block.clear();
            return;
        };
        converter.set_available(available);
        let failed = match converter.push_block(&self.block) {
            Ok(()) => {
                debug_assert!(converter.storage() <= available);
                None
            }
            Err(error) => Some(error),
        };
        if let Some(error) = failed {
            self.fail(error);
        } else {
            self.block.clear();
        }
    }

    fn fail(&mut self, error: &'static str) {
        self.state = StreamState::Failed(error);
        self.block = Vec::new();
    }

    fn prepare(&mut self, count: usize) -> Result<Option<&mut [i16]>, &'static str> {
        if matches!(self.state, StreamState::Active(_)) {
            self.flush();
        }
        let storage = match &self.state {
            StreamState::Active(converter) => converter.storage(),
            _ => return Ok(None),
        };
        if self.block.capacity() < count {
            let want = count.checked_mul(size_of::<i16>()).ok_or(LIMIT)?;
            if want.saturating_add(storage) > self.settings.available {
                self.fail(super::MEMORY);
                return Ok(None);
            }
            self.block.clear();
            self.block.try_reserve_exact(count).map_err(|_| LIMIT)?;
        }
        let cap = self.block.capacity().saturating_mul(size_of::<i16>());
        if cap.saturating_add(storage) > self.settings.available {
            self.fail(super::MEMORY);
            return Ok(None);
        }
        self.block.clear();
        self.block.resize(count, 0);
        Ok(Some(&mut self.block))
    }

    fn finish(
        mut self,
        stereo: bool,
        plan: wav::Plan,
        pcm_bytes: usize,
    ) -> Result<Source, &'static str> {
        if matches!(self.state, StreamState::Active(_)) {
            self.flush();
        }
        match self.state {
            StreamState::Failed(error) => Err(error),
            StreamState::Catalog => Ok(Source::Streamed(wav::Streamed {
                recording: wav::catalog(plan),
                stereo,
                pcm_bytes,
            })),
            StreamState::Active(mut converter) => {
                self.block = Vec::new();
                converter.set_available(self.settings.available);
                let recording = converter.finish(plan)?;
                if recording.storage() > self.settings.available {
                    return Err(super::MEMORY);
                }
                Ok(Source::Streamed(wav::Streamed {
                    recording,
                    stereo,
                    pcm_bytes,
                }))
            }
        }
    }
}

impl Pcm {
    fn new(
        rate: u32,
        channels: usize,
        stream: Option<StreamSettings>,
    ) -> Result<Self, &'static str> {
        if !qoa::supported_rate(rate) || !matches!(channels, 1 | 2) {
            return Err(SPEC);
        }
        let mode = match stream {
            None => Mode::Buffered(Vec::new()),
            Some(settings) => {
                let stereo = channels == 2;
                let mono = settings.mono && stereo;
                let state = if settings.encode {
                    match Converter::bounded(rate, stereo, mono, settings.kbps, settings.available)
                    {
                        Ok(converter) => StreamState::Active(Box::new(converter)),
                        Err(error) => StreamState::Failed(error),
                    }
                } else {
                    StreamState::Catalog
                };
                Mode::Streamed(Box::new(Streaming {
                    settings,
                    block: Vec::new(),
                    state,
                }))
            }
        };
        Ok(Self {
            rate,
            channels,
            frames: 0,
            mode,
        })
    }

    fn frames(&self) -> usize {
        self.frames
    }

    fn decode(
        &mut self,
        decoder: &mut dyn AudioDecoder,
        packet: &Packet,
        budget: &mut usize,
        bound: usize,
    ) -> Result<usize, &'static str> {
        // Check a complete block including discarded samples before each codec call.
        *budget = budget.checked_sub(bound * self.channels * 2).ok_or(LIMIT)?;
        let block = decoder
            .decode(packet)
            .map_err(|_| "invalid compressed audio packet")?;
        let n = block.frames();
        if block.spec().rate() != self.rate
            || block.spec().channels().count() != self.channels
            || n > bound
        {
            return Err(SPEC);
        }
        let count = n * self.channels;
        match &mut self.mode {
            Mode::Buffered(samples) => {
                let start = samples.len();
                // Amortize growth, but never request capacity beyond the remaining
                // allowance. Only the actual samples survive this source's decode.
                if start + count > samples.capacity() {
                    let grow = start.max(count).min(count + *budget / 2);
                    samples.try_reserve_exact(grow).map_err(|_| LIMIT)?;
                }
                samples.resize(start + count, 0);
                block.copy_to_slice_interleaved(&mut samples[start..]);
            }
            Mode::Streamed(stream) => {
                if let Some(samples) = stream.prepare(count)? {
                    block.copy_to_slice_interleaved(samples);
                }
            }
        }
        self.frames += n;
        Ok(n)
    }

    fn truncate(&mut self, frames: usize) {
        let frames = frames.min(self.frames);
        if frames == self.frames {
            return;
        }
        match &mut self.mode {
            Mode::Buffered(samples) => samples.truncate(frames * self.channels),
            Mode::Streamed(stream) => {
                if matches!(stream.state, StreamState::Active(_)) {
                    let pending = stream.block.len() / self.channels;
                    let keep = frames.saturating_sub(self.frames - pending).min(pending);
                    stream.block.truncate(keep * self.channels);
                }
            }
        }
        self.frames = frames;
    }

    fn finish(self) -> Result<Source, &'static str> {
        if self.frames == 0 {
            return Err("empty recording");
        }
        let frames = u32::try_from(self.frames).map_err(|_| wav::TOO_LONG)?;
        let pcm_bytes = self.frames.saturating_mul(self.channels).saturating_mul(2);
        match self.mode {
            Mode::Buffered(samples) => Ok(Source::Wave(Wave::decoded(
                samples.into_boxed_slice(),
                self.rate,
                self.channels,
                frames,
            ))),
            Mode::Streamed(stream) => {
                let stereo = self.channels == 2;
                let mono = stream.settings.mono && stereo;
                let plan = wav::plan(self.rate, stereo, mono, frames)?;
                (*stream).finish(stereo, plan, pcm_bytes)
            }
        }
    }
}

// Preflight only small, complete metadata blocks. In particular don't forward
// picture, seek-table or application lengths to a general metadata parser.
fn flac_start(data: &[u8]) -> Result<usize, &'static str> {
    let mut bytes = data;
    let info = take(&mut bytes, 42)?;
    if !matches!(info[4], 0 | 128) || info[5..8] != [0, 0, 34] {
        return Err(FLAC);
    }
    let mut last = info[4] == 128;
    for kind in [4, 1] {
        if last || bytes.first().map(|b| b & 127) != Some(kind) {
            continue;
        }
        let h = take(&mut bytes, 4)?;
        last = h[0] >= 128;
        let n = u32::from_be_bytes([0, h[1], h[2], h[3]]) as usize;
        let block = take(&mut bytes, n)?;
        if kind == 4 {
            if n > 65535 {
                return Err(FLAC);
            }
            comments(block, true)?;
        } else if block.iter().any(|&b| b != 0) {
            return Err(FLAC);
        }
    }
    if !last {
        return Err(FLAC);
    }
    Ok(data.len() - bytes.len())
}

#[cfg(test)]
pub(super) fn read(data: &[u8], budget: &mut usize) -> Result<Source, &'static str> {
    read_with(data, budget, None)
}

pub(super) fn read_with(
    mut data: &[u8],
    budget: &mut usize,
    settings: Option<StreamSettings>,
) -> Result<Source, &'static str> {
    let flac = data.starts_with(b"fLaC");
    // Skip one bounded, opaque ID3v2 prefix. No embedded files or tag decoding.
    if data.starts_with(b"ID3") {
        let h = take(&mut data, 10)?;
        if !matches!(h[3], 3 | 4) || h[4..6] != [0, 0] || h[6..].iter().any(|&b| b >= 128) {
            return Err(MP3);
        }
        let n = h[6..].iter().fold(0usize, |n, &b| n * 128 + b as usize);
        take(&mut data, n)?;
    }
    let stream = MediaSourceStream::new(Box::new(Cursor::new(data)), Default::default());
    let mut offset;
    let mut reader: Box<dyn FormatReader + '_> = if flac {
        offset = flac_start(data)?;
        Box::new(FlacReader::try_new(stream, Default::default()).map_err(|_| FLAC)?)
    } else {
        if data.first() != Some(&0xff) {
            return Err(
                "unrecognized audio header. Supply a WAV, Ogg Opus, FLAC or gapless MP3 recording",
            );
        }
        if !data.starts_with(&[0xff, 0xfb]) || data.len() < 52 {
            return Err(MP3);
        }
        let tag = if data[3] >> 6 == 3 { 21 } else { 36 };
        if !matches!(&data[tag..tag + 4], b"Xing" | b"Info")
            || data[tag + 4..tag + 8] != 15u32.to_be_bytes()
            || u32::from_be_bytes(data[tag + 12..tag + 16].try_into().unwrap()) as usize
                != data.len()
        {
            return Err(MP3);
        }
        // The reader skips the information frame. Check its exact byte cost so
        // resynchronization or a truncated last frame can't silently drop data.
        let kbps = [
            0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 0,
        ][usize::from(data[2] >> 4)];
        let rate = match data[2] & 12 {
            0 => 44100,
            4 => 48000,
            _ => return Err(SPEC),
        };
        offset = 144000 * kbps / rate + usize::from(data[2] & 2 != 0);
        if offset < tag + 156 || offset > data.len() {
            return Err(MP3);
        }
        Box::new(MpaReader::try_new(stream, Default::default()).map_err(|_| MP3)?)
    };
    let [track] = reader.tracks() else {
        return Err(SPEC);
    };
    let params = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .ok_or(SPEC)?;
    let mut pcm = Pcm::new(
        params.sample_rate.ok_or(SPEC)?,
        params.channels.as_ref().ok_or(SPEC)?.count(),
        settings,
    )?;
    let frames = track.num_frames.ok_or("missing recording duration")?;
    let mut raw = frames;
    if flac {
        if params.codec != CODEC_ID_FLAC || !matches!(params.bits_per_sample, Some(8 | 16 | 24)) {
            return Err(FLAC);
        }
    } else {
        let delay = track.delay.filter(|&d| d == 1105).ok_or(MP3)?;
        let padding = track
            .padding
            .filter(|&n| (1..=1152).contains(&n))
            .ok_or(MP3)?;
        if params.codec != CODEC_ID_MP3 || frames == 0 {
            return Err(MP3);
        }
        raw += u64::from(delay + padding);
    }
    if raw > (*budget / (2 * pcm.channels)) as u64 {
        return Err(LIMIT);
    }
    let mut decoder = get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default().verify(true))
        .map_err(|_| SPEC)?;
    while let Some(packet) = reader
        .next_packet()
        .map_err(|_| "invalid FLAC or MP3 frame")?
    {
        // Symphonia 0.6.1's MPEG packet duration still includes trim. Check
        // actual full Layer III blocks and the gapless total independently.
        let n = if flac { packet.block_dur().get() } else { 1152 };
        if n == 0
            || n > 65535
            || n > raw
            || !data[offset..].starts_with(&packet.data)
            || (flac && packet.pts.get() != pcm.frames() as i64)
        {
            return Err("inconsistent frame length, duration or skipped audio");
        }
        offset += packet.data.len();
        raw -= n;
        let got = pcm.decode(&mut *decoder, &packet, budget, n as usize)?;
        if flac && got as u64 != packet.dur.get() {
            return Err("inconsistent decoded duration");
        }
    }
    if offset != data.len() || raw != 0 || pcm.frames() as u64 != frames {
        return Err("truncated or inconsistent recording");
    }
    if flac && decoder.finalize().verify_ok != Some(true) {
        return Err("missing or inconsistent FLAC MD5");
    }
    pcm.finish()
}

pub(super) struct Vorbis {
    pcm: Pcm,
    ident: Vec<u8>,
    decoder: Option<Box<dyn AudioDecoder>>,
}

impl Vorbis {
    pub(super) fn new(id: &[u8], stream: Option<StreamSettings>) -> Result<Self, &'static str> {
        if id.len() != 30 || id[28..] != [0xb8, 1] {
            return Err(VORBIS);
        }
        let rate = u32::from_le_bytes(id[12..16].try_into().unwrap());
        if !matches!(rate, 44100 | 48000) {
            return Err(SPEC);
        }
        Ok(Self {
            pcm: Pcm::new(rate, id[11] as usize, stream)?,
            ident: id.to_vec(),
            decoder: None,
        })
    }

    pub(super) fn page(
        &mut self,
        reader: &mut BasePacketReader,
        sequence: u32,
        granule: u64,
        eos: bool,
        budget: &mut usize,
    ) -> Result<(), &'static str> {
        if sequence == 1 {
            let tags = reader.read_packet().ok_or(VORBIS)?;
            comments(
                tags.data
                    .strip_prefix(b"\x03vorbis")
                    .and_then(|b| b.strip_suffix(&[1]))
                    .ok_or(VORBIS)?,
                false,
            )?;
            let setup = reader.read_packet().ok_or(VORBIS)?;
            // Upstream limits each codebook, not their sum. Admit known bounded
            // libvorbis setups only, before any decoder allocation (not song IDs).
            let hash = format!("{:x}", Sha256::digest(&setup.data));
            let known = match (self.pcm.rate, self.pcm.channels) {
                (44100, 1) => [
                    "15204c180b5425de9e2c6402ed9a8487300943ed8013ac3ea63e5f073011a732",
                    "1a6785f8c979186c86ecee059a76609e6f44cdfbd7e9cd6ba6361f5bdb019a92",
                    "00830733c1983d78a0c4310d04ce6d80ec6077c73ff9464a86d10e1e97a49a06",
                ],
                (44100, 2) => [
                    "86fb99a97cc994e8359346ccc14f4e81c418d5955c11550a75ed1cd283175e7d",
                    "8dbb400d1883f8e30fd473a66978e934dfd4029393d187050f82e2069ceef7eb",
                    "936eace142731fecb7dff30e8eb7d4f858fa7d1be96675338d65bca0e289effe",
                ],
                (48000, 1) => [
                    "b27f80cb28852e2c96e62c51c8a6fa49123a589161888185c4089edd7215ef70",
                    "b1a3a1c2751584eea2585654ae118c35bd490ccb8870bf2494ea391a352ee704",
                    "b31b8ab438221970929ce5efe2b1d3e09dd923b23d2c2599573b48fb674f35ca",
                ],
                (48000, 2) => [
                    "a3286e615432ebd190bd804bc7970f4ae3ef33e2164145a20260c948d4bc7124",
                    "12f062eaac0fbe65db9c4f84da5c68a019ac14c21a24310ce0405328a03b6d0d",
                    "e29696dc86b52d72b5611c41a93605302dd96b1e8781ac48ab180fff4cc093fd",
                ],
                _ => return Err(VORBIS),
            };
            if granule != 0 || reader.read_packet().is_some() || !known.contains(&hash.as_str()) {
                return Err(VORBIS);
            }
            self.ident.extend(setup.data);
            let mut params = AudioCodecParameters::new();
            params
                .for_codec(CODEC_ID_VORBIS)
                .with_extra_data(std::mem::take(&mut self.ident).into_boxed_slice());
            self.decoder = Some(
                get_codecs()
                    .make_audio_decoder(&params, &Default::default())
                    .map_err(|_| VORBIS)?,
            );
            return Ok(());
        }
        let decoder = self.decoder.as_deref_mut().ok_or(VORBIS)?;
        let mut last = self.pcm.frames();
        while let Some(p) = reader.read_packet() {
            last = self.pcm.frames();
            let packet = Packet::new(0, Timestamp::ZERO, Duration::ZERO, p.data);
            self.pcm.decode(decoder, &packet, budget, 1024)?;
        }
        let end = self.pcm.frames() as u64;
        if granule > end
            || if eos {
                granule <= last as u64
            } else {
                granule != end
            }
        {
            return Err("invalid Vorbis granule or end trim");
        }
        self.pcm.truncate(granule as usize);
        Ok(())
    }

    pub(super) fn finish(self) -> Result<Source, &'static str> {
        self.pcm.finish()
    }
}

#[cfg(test)]
#[test]
fn compressed_work() {
    let silence = include_bytes!("../../../../tests/fixtures/opus/silence.flac");
    let vorbis = include_bytes!("../../../../tests/fixtures/opus/left.ogg");
    let mut budget = 192000;
    assert_eq!(read(silence, &mut (budget - 1)).err(), Some(LIMIT));
    read(silence, &mut budget).unwrap();
    assert_eq!(budget, 0);
    // Granules don't grant allocation. Stop part-way through a valid page.
    let mut remaining = 3 * 4096;
    assert_eq!(super::parse(vorbis, &mut remaining).err(), Some(LIMIT));
    assert_eq!(remaining, 0);
    assert!(super::parse(vorbis, &mut 300000).is_ok());
}

#[cfg(test)]
#[test]
fn compressed_stream() {
    use ogg::{
        PacketReader,
        PacketWriteEndInfo::{EndPage, EndStream, NormalPacket},
        PacketWriter,
    };
    use std::io::Cursor;

    let settings = |mono: bool, available: usize| StreamSettings {
        kbps: 64,
        mono,
        encode: true,
        available,
    };
    let flac = include_bytes!("../../../../tests/fixtures/opus/left.flac");
    let mp3 = include_bytes!("../../../../tests/fixtures/opus/left.mp3");
    let ogg = include_bytes!("../../../../tests/fixtures/opus/left.ogg");
    let silence = include_bytes!("../../../../tests/fixtures/opus/silence.flac");
    let mono_flac = include_bytes!("../../../../tests/fixtures/opus/mono.flac");
    let mono_mp3 = include_bytes!("../../../../tests/fixtures/opus/mono.mp3");
    let mono_ogg = include_bytes!("../../../../tests/fixtures/opus/vorbis.ogg");
    let mono48 = include_bytes!("../../../../tests/fixtures/opus/mono48.ogg");
    let stereo48 = include_bytes!("../../../../tests/fixtures/opus/stereo48.ogg");

    let buffered = |data: &[u8], ogg: bool, mono: bool, kbps: i32| {
        let mut budget = 16 << 20;
        let source = if ogg {
            super::parse(data, &mut budget)
        } else {
            read(data, &mut budget)
        }
        .unwrap();
        let Source::Wave(mut wave) = source else {
            panic!("expected buffered PCM");
        };
        let pcm = wave.storage();
        let stereo = wave.stereo;
        let recording = wave.convert(kbps, mono, Some(16 << 20)).unwrap();
        (pcm, stereo, recording)
    };
    let streamed = |data: &[u8], ogg: bool, config: StreamSettings| {
        let mut budget = 16 << 20;
        let source = if ogg {
            super::parse_with(data, &mut budget, Some(config))
        } else {
            read_with(data, &mut budget, Some(config))
        }
        .unwrap();
        let Source::Streamed(streamed) = source else {
            panic!("expected streamed result");
        };
        streamed
    };
    let same = |left: &super::Recording, right: &super::Recording| {
        left.channels == right.channels
            && left.skip == right.skip
            && left.frames == right.frames
            && left.offsets == right.offsets
            && left.packets == right.packets
    };
    for (data, ogg, mono) in [
        (flac as &[u8], false, false),
        (mp3, false, false),
        (ogg, true, false),
        (silence, false, false),
        (mono_flac, false, false),
        (mono_mp3, false, false),
        (mono_ogg, true, false),
        (mono48, true, false),
        (stereo48, true, false),
        (ogg, true, true),
        (flac, false, true),
        (mp3, false, true),
    ] {
        let (pcm, stereo, recording) = buffered(data, ogg, mono, 64);
        let result = streamed(data, ogg, settings(mono, 1 << 20));
        assert_eq!(result.pcm_bytes, pcm);
        assert_eq!(result.stereo, stereo);
        assert!(same(&result.recording, &recording));
    }

    // Exact decode allowance and one-short for the single-use path.
    let mut budget = 192000;
    let source = read_with(silence, &mut budget, Some(settings(false, 1 << 20))).unwrap();
    assert!(matches!(source, Source::Streamed(_)));
    assert_eq!(budget, 0);
    let mut budget = 192000 - 1;
    assert_eq!(
        read_with(silence, &mut budget, Some(settings(false, 1 << 20))).err(),
        Some(LIMIT)
    );
    let mut probe = 16 << 20;
    let start = probe;
    let source = super::parse_with(ogg, &mut probe, Some(settings(false, 1 << 20))).unwrap();
    assert!(matches!(source, Source::Streamed(_)));
    let cost = start - probe;
    let mut exact = cost;
    assert!(super::parse_with(ogg, &mut exact, Some(settings(false, 1 << 20))).is_ok());
    assert_eq!(exact, 0);
    let mut short = cost - 1;
    assert_eq!(
        super::parse_with(ogg, &mut short, Some(settings(false, 1 << 20))).err(),
        Some(LIMIT)
    );

    // Full decoded PCM is far larger than the retained streaming budget.
    let bounded = 65536;
    let result = streamed(flac, false, settings(false, bounded));
    assert_eq!(result.pcm_bytes, 220500);
    assert!(result.pcm_bytes > bounded);
    let (_, _, recording) = buffered(flac, false, false, 64);
    assert!(same(&result.recording, &recording));

    // Out-of-range durations fail before either mode can narrow the count.
    if let Ok(frames) = usize::try_from(u64::from(u32::MAX) + 1) {
        let catalog = StreamSettings {
            kbps: 64,
            mono: false,
            encode: false,
            available: 0,
        };
        for stream in [None, Some(catalog)] {
            let mut pcm = Pcm::new(48000, 2, stream).unwrap();
            pcm.frames = frames;
            assert_eq!(pcm.finish().err(), Some(wav::TOO_LONG));
        }
    }

    // Growth stays within a tight physical limit, including the final offset.
    let packets = [60usize, 1, 1, 55, 1];
    let limit = 4 * (packets.len() + 1) + packets.iter().sum::<usize>();
    assert_eq!(limit, 142);
    let mut recording = super::Recording::default();
    for len in packets {
        recording.push_bounded(&vec![0x5a; len], limit).unwrap();
        assert!(recording.storage() <= limit);
    }
    recording
        .offsets
        .extend((recording.packets.len() as u32).to_le_bytes());
    assert_eq!(recording.offsets.len(), 4 * (packets.len() + 1));
    assert_eq!(recording.packets.len(), packets.iter().sum::<usize>());
    assert_eq!(recording.storage(), limit);

    let mut short = super::Recording::default();
    let mut refused = false;
    for len in packets {
        if short.push_bounded(&vec![0x5a; len], limit - 1).is_err() {
            refused = true;
            break;
        }
        assert!(short.storage() < limit);
    }
    assert!(refused && short.storage() < limit);

    let count = 50_000;
    let long_limit = 4 * (count + 1) + 73 * count;
    let packet = vec![0x5a; 73];
    let mut long = super::Recording::default();
    for _ in 0..count {
        long.push_bounded(&packet, long_limit).unwrap();
        assert!(long.storage() <= long_limit);
    }
    long.offsets
        .extend((long.packets.len() as u32).to_le_bytes());
    assert_eq!(long.storage(), long_limit);

    // Decode failures drain past a failed encoder and keep their precedence.
    let mut budget = 16 << 20;
    let expected = read(&silence[..silence.len() - 1], &mut budget).err();
    let mut budget = 16 << 20;
    let got = read_with(
        &silence[..silence.len() - 1],
        &mut budget,
        Some(settings(false, 0)),
    )
    .err();
    assert_eq!(got, expected);
    assert_ne!(got, Some(super::MEMORY));

    let packets = |source: &[u8]| {
        let mut reader = PacketReader::new(Cursor::new(source));
        let mut all = Vec::new();
        while let Some(packet) = reader.read_packet().unwrap() {
            all.push(packet.data);
        }
        all
    };
    let rewrap = |p: &[Vec<u8>], end: u64| {
        let mut writer = PacketWriter::new(Vec::new());
        writer.write_packet(&p[0][..], 1, EndPage, 0).unwrap();
        writer.write_packet(&p[1][..], 1, NormalPacket, 0).unwrap();
        writer.write_packet(&p[2][..], 1, EndPage, 0).unwrap();
        for packet in &p[3..p.len() - 1] {
            writer
                .write_packet(&packet[..], 1, NormalPacket, 0)
                .unwrap();
        }
        writer
            .write_packet(&p.last().unwrap()[..], 1, EndStream, end)
            .unwrap();
        writer.into_inner()
    };
    let bad = rewrap(&packets(ogg), u64::MAX);
    let mut budget = 16 << 20;
    let expected = super::parse(&bad, &mut budget).err();
    assert!(expected.is_some());
    let mut budget = 16 << 20;
    let got = super::parse_with(&bad, &mut budget, Some(settings(false, 0))).err();
    assert_eq!(got, expected);
    assert_ne!(got, Some(super::MEMORY));
}
