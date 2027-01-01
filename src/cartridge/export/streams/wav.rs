use super::{Recording, STEP, opus};
use crate::{
    cartridge::{export::document::Work, qoa},
    peer::Hashed,
};
use ::opus::{Application, Bitrate, Channels, Encoder};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{self, BufReader, Read, Seek, SeekFrom},
};
use symphonia::core::audio::conv::FromSample;
use wav_io::{
    header::{SampleFormat, WavHeader},
    reader::Reader,
};

const FORMAT: &str = "expected 8/16/24/32-bit integer or 32-bit float WAV, mono/stereo at 8000–48000 Hz with one whole-frame data chunk";
const ENCODE: &str = "cannot encode recording with pinned Opus settings";
const SKIP: u16 = 120; // Restricted low delay at 48 kHz; verify against the live encoder.
pub(super) const TOO_LONG: &str = "recording too long at the requested sample rate";

pub(super) struct Wave {
    samples: Samples,
    rate: u32,
    pub(super) stereo: bool,
    frames: u32,
}

pub(super) struct Streamed {
    pub(super) recording: Recording,
    pub(super) stereo: bool,
    pub(super) pcm_bytes: usize,
}

pub(super) struct Plan {
    pub(super) channels: u8,
    pub(super) frames: u32,
    pub(super) count: u32,
}

fn scale_frames(frames: u32, from: u32, to: u32) -> Result<u32, &'static str> {
    (u64::from(frames) * u64::from(to))
        .div_ceil(u64::from(from))
        .try_into()
        .map_err(|_| TOO_LONG)
}

fn opus_channels(stereo: bool, mono: bool) -> Channels {
    if stereo && !mono {
        Channels::Stereo
    } else {
        Channels::Mono
    }
}

fn downmix(l: i32, r: i32, stereo: bool, mono: bool) -> [i32; 2] {
    let r = if stereo { r } else { l };
    [if mono { (l + r) / 2 } else { l }, r]
}

fn opus_encoder(channels: Channels, kbps: i32) -> Result<Encoder, &'static str> {
    let mut enc = Encoder::new(48000, channels, Application::LowDelay).map_err(|_| ENCODE)?;
    enc.set_force_channels(Some(channels)).map_err(|_| ENCODE)?;
    enc.set_complexity(10).map_err(|_| ENCODE)?;
    enc.set_vbr(true).map_err(|_| ENCODE)?;
    enc.set_bitrate(Bitrate::Bits(kbps * 1000))
        .map_err(|_| ENCODE)?;
    if enc.get_lookahead().map_err(|_| ENCODE)? != i32::from(SKIP) {
        return Err(ENCODE);
    }
    Ok(enc)
}

pub(super) fn plan(
    rate: u32,
    stereo: bool,
    mono: bool,
    input_frames: u32,
) -> Result<Plan, &'static str> {
    let channels = opus_channels(stereo, mono);
    let frames = scale_frames(input_frames, rate, 48000)?;
    let count = frames
        .checked_add(u32::from(SKIP))
        .ok_or("recording too long for Opus pre-skip")?
        .div_ceil(STEP);
    Ok(Plan {
        channels: channels as u8,
        frames,
        count,
    })
}

pub(super) fn catalog(plan: Plan) -> Recording {
    Recording {
        channels: plan.channels,
        skip: SKIP,
        frames: plan.frames,
        ..Recording::default()
    }
}

pub(super) struct Converter {
    rate: u32,
    stereo: bool,
    mono: bool,
    out_channels: usize,
    encoder: Encoder,
    recording: Recording,
    available: usize,
    bounded: bool,
    a: [i32; 2],
    b: [i32; 2],
    started: bool,
    phase: i32,
    packet: [i16; 2 * STEP as usize],
    fill: usize,
}

impl Converter {
    pub(super) fn new(
        rate: u32,
        stereo: bool,
        mono: bool,
        kbps: i32,
        available: usize,
    ) -> Result<Self, &'static str> {
        Self::with_bound(rate, stereo, mono, kbps, available, false)
    }

    pub(super) fn bounded(
        rate: u32,
        stereo: bool,
        mono: bool,
        kbps: i32,
        available: usize,
    ) -> Result<Self, &'static str> {
        Self::with_bound(rate, stereo, mono, kbps, available, true)
    }

    fn with_bound(
        rate: u32,
        stereo: bool,
        mono: bool,
        kbps: i32,
        available: usize,
        bounded: bool,
    ) -> Result<Self, &'static str> {
        let channels = opus_channels(stereo, mono);
        let encoder = opus_encoder(channels, kbps)?;
        Ok(Self {
            rate,
            stereo,
            mono,
            out_channels: usize::from(stereo && !mono) + 1,
            encoder,
            recording: Recording {
                channels: channels as u8,
                skip: SKIP,
                frames: 0,
                ..Recording::default()
            },
            available,
            bounded,
            a: [0; 2],
            b: [0; 2],
            started: false,
            phase: 0,
            packet: [0; 2 * STEP as usize],
            fill: 0,
        })
    }

    pub(super) fn set_available(&mut self, available: usize) {
        self.available = available;
    }

    pub(super) fn storage(&self) -> usize {
        self.recording.storage()
    }

    pub(super) fn push_block(&mut self, samples: &[i16]) -> Result<(), &'static str> {
        let input = if self.stereo { 2 } else { 1 };
        for frame in samples.chunks_exact(input) {
            let l = i32::from(frame[0]);
            let r = if self.stereo { i32::from(frame[1]) } else { l };
            self.push_raw(downmix(l, r, self.stereo, self.mono))?;
        }
        Ok(())
    }

    fn push_raw(&mut self, sample: [i32; 2]) -> Result<(), &'static str> {
        if !self.started {
            self.a = sample;
            self.started = true;
            return Ok(());
        }
        self.b = sample;
        loop {
            self.emit()?;
            self.phase += self.rate as i32;
            if self.phase >= 48000 {
                self.phase -= 48000;
                self.a = self.b;
                break;
            }
        }
        Ok(())
    }

    fn emitted(&self) -> usize {
        (self.recording.offsets.len() / 4) * STEP as usize + self.fill
    }

    fn emit(&mut self) -> Result<(), &'static str> {
        let at = self.fill * self.out_channels;
        for c in 0..self.out_channels {
            self.packet[at + c] =
                ((self.a[c] * (48000 - self.phase) + self.b[c] * self.phase) / 48000) as i16;
        }
        self.fill += 1;
        if self.fill == STEP as usize {
            self.flush_packet()?;
        }
        Ok(())
    }

    fn flush_packet(&mut self) -> Result<(), &'static str> {
        let mut packet = [0; 1276];
        let pcm = &self.packet[..STEP as usize * self.out_channels];
        let len = self.encoder.encode(pcm, &mut packet).map_err(|_| ENCODE)?;
        opus::packet(&packet[..len], self.recording.channels)?;
        if self.bounded {
            self.recording
                .push_bounded(&packet[..len], self.available)?;
        } else {
            self.recording.push(&packet[..len], self.available)?;
        }
        self.fill = 0;
        self.packet.fill(0);
        Ok(())
    }

    pub(super) fn finish(mut self, plan: Plan) -> Result<Recording, &'static str> {
        debug_assert_eq!(self.recording.channels, plan.channels);
        debug_assert!(self.emitted() <= plan.frames as usize);
        // Hold the final endpoint through the remaining output frames.
        self.b = self.a;
        while self.emitted() < plan.frames as usize {
            self.emit()?;
        }
        if self.fill > 0 {
            self.flush_packet()?;
        }
        while self.recording.offsets.len() / 4 < plan.count as usize {
            self.flush_packet()?;
        }
        debug_assert_eq!(self.recording.offsets.len() / 4, plan.count as usize);
        debug_assert!(self.recording.offsets.capacity() >= self.recording.offsets.len() + 4);
        self.recording
            .offsets
            .extend((self.recording.packets.len() as u32).to_le_bytes());
        self.recording.frames = plan.frames;
        Ok(self.recording)
    }
}

enum Samples {
    Wav(Box<Pcm>),
    Decoded(Box<[i16]>),
}

#[derive(Clone, Copy)]
enum Encoding {
    Unsigned8,
    Signed(usize),
    Float32,
}

impl Encoding {
    fn parse(h: &WavHeader, extra: &[u8]) -> Result<Self, &'static str> {
        use SampleFormat::{Float, Int, SubFormat};
        let bits = h.bits_per_sample;
        let kind = match (h.sample_format, extra) {
            (kind @ (Int | Float), [] | [0, 0]) => kind,
            // WAVEFORMATEXTENSIBLE carries the real format in a subtype GUID.
            (SubFormat, e) if e.len() == 24 && e[..2] == [22, 0] => {
                let valid = u16::from_le_bytes([e[2], e[3]]);
                let mask = u32::from_le_bytes(e[4..8].try_into().unwrap());
                if !(1..=bits).contains(&valid)
                    || !matches!((h.channels, mask), (_, 0) | (1, 4) | (2, 3))
                    || e[12..] != [0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71]
                {
                    return Err(FORMAT);
                }
                match u32::from_le_bytes(e[8..12].try_into().unwrap()) {
                    1 => Int,
                    3 if valid == 32 => Float,
                    _ => return Err(FORMAT),
                }
            }
            _ => return Err(FORMAT),
        };
        match (kind, bits) {
            (Int, 8) => Ok(Self::Unsigned8),
            (Int, 16 | 24 | 32) => Ok(Self::Signed(usize::from(bits / 8))),
            (Float, 32) => Ok(Self::Float32),
            _ => Err(FORMAT),
        }
    }

    // Use the same PCM16 conversion as the compressed recording readers.
    fn read(self, r: &mut impl Read) -> Result<i16, &'static str> {
        let mut word = [0; 4];
        let width = match self {
            Self::Unsigned8 => 1,
            Self::Signed(bytes) => bytes,
            Self::Float32 => 4,
        };
        // Left-align signed samples, including packed 24-bit negatives.
        r.read_exact(&mut word[4 - width..])
            .map_err(|_| "truncated PCM")?;
        Ok(match self {
            Self::Unsigned8 => i16::from_sample(word[3]),
            Self::Signed(_) => i16::from_sample(i32::from_le_bytes(word)),
            Self::Float32 => {
                let value = f32::from_le_bytes(word);
                if !value.is_finite() {
                    return Err("nonfinite WAV sample");
                }
                i16::from_sample(value)
            }
        })
    }
}

// The catalog seeks past PCM and opaque metadata. Export hashes the bytes it
// actually consumes, including the tags, without retaining a track in memory.
struct Pcm {
    encoding: Encoding,
    input: Hashed<File>,
    start: u64,
    bytes: u64,
    trailing: u64,
    prefix: Sha256,
    first: Option<[u8; 32]>,
    headers: usize,
}

impl Pcm {
    fn chunks(
        &mut self,
        catalog: bool,
        work: Work,
        prefix_bytes: usize,
    ) -> Result<(), &'static str> {
        // The first KiB is covered by the directory row. Meter extra headers before reading them.
        let mut window = (1024 - prefix_bytes) / 8;
        while self.trailing > 0 {
            self.headers = self
                .headers
                .checked_sub(8)
                .ok_or("WAV headers exceed input allowance")?;
            if window == 0 {
                work.reserve(1024)?;
                window = 1024 / 8;
            }
            window -= 1;
            let mut chunk = [0; 8];
            self.input.read_exact(&mut chunk).map_err(|_| FORMAT)?;
            let len = u64::from(u32::from_le_bytes(chunk[4..].try_into().unwrap()));
            let padded = len + (len & 1);
            self.trailing = self.trailing.checked_sub(8 + padded).ok_or(FORMAT)?;
            match &chunk[..4] {
                b"data" if self.bytes == 0 && len > 0 => {
                    self.bytes = len;
                    self.start = self.input.0.stream_position().map_err(|_| FORMAT)?;
                    if !catalog {
                        self.prefix = self.input.1.clone();
                        return Ok(());
                    }
                }
                b"data" | b"fmt " => return Err(FORMAT),
                // The game supplies loop points. Skip well-framed metadata
                // (including fact, PEAK and editor tags) without allocating it.
                _ => {}
            }
            if catalog {
                self.input
                    .0
                    .seek_relative(padded as i64)
                    .map_err(|_| FORMAT)?;
            } else if io::copy(&mut self.input.by_ref().take(padded), &mut io::sink())
                .map_err(|_| FORMAT)?
                != padded
            {
                return Err(FORMAT);
            }
        }
        if self.bytes == 0 {
            return Err(FORMAT);
        }
        Ok(())
    }

    fn samples(&mut self) -> Result<BufReader<io::Take<&mut Hashed<File>>>, &'static str> {
        if self.first.is_some() {
            self.input
                .0
                .seek(SeekFrom::Start(self.start))
                .map_err(|_| FORMAT)?;
            self.input.1 = self.prefix.clone();
        }
        Ok(BufReader::new(self.input.by_ref().take(self.bytes)))
    }

    fn finish(&mut self) -> Result<Option<[u8; 32]>, &'static str> {
        let hash = self.input.1.clone().finalize().into();
        if let Some(first) = self.first {
            // Another recipe for this path rereads just the samples.
            if first != hash {
                return Err("WAV changed during conversion; retry");
            }
            return Ok(None);
        }
        self.first = Some(hash);
        // A mono 8- or 24-bit recording can end on an odd byte. Hash
        // the RIFF pad once as metadata, never as another sample.
        if self.bytes % 2 == 1 {
            self.input.read_exact(&mut [0]).map_err(|_| FORMAT)?;
        }
        self.chunks(false, Work::default(), 0)?;
        if self.input.read(&mut [0]).map_err(|_| FORMAT)? != 0 {
            return Err(FORMAT);
        }
        Ok(Some(self.input.1.clone().finalize().into()))
    }
}

impl Wave {
    pub(super) fn storage(&self) -> usize {
        match &self.samples {
            Samples::Wav(_) => 0,
            Samples::Decoded(samples) => size_of_val(&**samples),
        }
    }

    pub(super) fn decoded(samples: Box<[i16]>, rate: u32, channels: usize, frames: u32) -> Self {
        Self {
            frames,
            samples: Samples::Decoded(samples),
            rate,
            stereo: channels == 2,
        }
    }

    pub(super) fn open(
        file: File,
        size: usize,
        header_limit: usize,
        catalog: bool,
        work: Work,
    ) -> Result<Self, &'static str> {
        // wav_io reads the whole file and allocates from LIST sizes. Give its
        // format reader only the bounded prefix, after checking fields it defaults.
        let mut input = Hashed(file, Sha256::new());
        let mut data = vec![0; 36];
        input.read_exact(&mut data).map_err(|_| FORMAT)?;
        if size < 36
            || data[12..16] != *b"fmt "
            || data[4..8] != u32::try_from(size - 8).map_err(|_| FORMAT)?.to_le_bytes()
            || !matches!(&data[22..24], [1 | 2, 0])
        {
            return Err(FORMAT);
        }
        let len = u32::from_le_bytes(data[16..20].try_into().unwrap());
        if !matches!(len, 16 | 18 | 40) || size <= 28 + len as usize {
            return Err(FORMAT);
        }
        data.resize(20 + len as usize, 0);
        input.read_exact(&mut data[36..]).map_err(|_| FORMAT)?;
        let mut reader = Reader::from_vec(data).map_err(|_| FORMAT)?;
        let h = reader.read_header().map_err(|_| FORMAT)?;
        let data = reader.cur.get_ref();
        let encoding = Encoding::parse(&h, &data[36..])?;
        let align = h.channels * (h.bits_per_sample / 8);
        if !qoa::supported_rate(h.sample_rate)
            || data[28..32] != (h.sample_rate * u32::from(align)).to_le_bytes()
            || data[32..34] != align.to_le_bytes()
        {
            return Err(FORMAT);
        }
        let mut pcm = Pcm {
            encoding,
            input,
            start: 0,
            bytes: 0,
            trailing: (size - data.len()) as u64,
            prefix: Sha256::new(),
            first: None,
            headers: header_limit.saturating_sub(data.len()),
        };
        pcm.chunks(catalog, work, data.len())?;
        if !pcm.bytes.is_multiple_of(u64::from(align)) {
            return Err(FORMAT);
        }
        Ok(Self {
            rate: h.sample_rate,
            stereo: h.channels == 2,
            frames: (pcm.bytes / u64::from(align)) as u32,
            samples: Samples::Wav(Box::new(pcm)),
        })
    }

    // In catalog mode the reader has hashed every structural byte and
    // skipped the sample and metadata payloads.
    pub(super) fn header_digest(&self) -> [u8; 32] {
        let Samples::Wav(pcm) = &self.samples else {
            unreachable!()
        };
        pcm.input.1.clone().finalize().into()
    }

    pub(super) fn finish(&mut self) -> Result<Option<[u8; 32]>, &'static str> {
        match &mut self.samples {
            Samples::Wav(pcm) => pcm.finish(),
            Samples::Decoded(_) => Ok(None),
        }
    }

    fn reader(
        &mut self,
        mono: bool,
    ) -> Result<impl FnMut() -> Result<[i32; 2], &'static str> + '_, &'static str> {
        let stereo = self.stereo;
        let (mut stream, mut decoded) = match &mut self.samples {
            Samples::Wav(pcm) => (Some((pcm.encoding, pcm.samples()?)), [].iter()),
            Samples::Decoded(pcm) => (None, pcm.iter()),
        };
        let mut sample = move || {
            if let Some((encoding, r)) = &mut stream {
                encoding.read(r).map(i32::from)
            } else {
                decoded
                    .next()
                    .copied()
                    .map(i32::from)
                    .ok_or("truncated PCM")
            }
        };
        Ok(move || {
            let l = sample()?;
            let r = if stereo { sample()? } else { l };
            Ok(downmix(l, r, stereo, mono))
        })
    }

    fn frames_at(&self, rate: u32) -> Result<u32, &'static str> {
        scale_frames(self.frames, self.rate, rate)
    }

    pub(super) fn format(
        &self,
        rate: Option<u32>,
        mono: bool,
    ) -> Result<qoa::Format, &'static str> {
        let rate = rate.unwrap_or(self.rate);
        Ok(qoa::Format {
            channels: if self.stereo && !mono { 2 } else { 1 },
            frames: self.frames_at(rate)?,
            rate,
        })
    }

    pub(super) fn sample(
        &mut self,
        fmt: qoa::Format,
        emit: impl FnMut(&[u8]) -> Result<(), &'static str>,
    ) -> Result<(), &'static str> {
        let ch = fmt.channels as usize;
        let (rate, frames) = (self.rate as usize, self.frames as usize);
        let mut next = self.reader(ch == 1)?;
        if rate == fmt.rate as usize {
            return qoa::encode(fmt, emit, |pcm| {
                for frame in pcm.chunks_exact_mut(ch) {
                    for (v, x) in frame.iter_mut().zip(next()?) {
                        *v = x as i16;
                    }
                }
                Ok(())
            });
        }
        convert_rate(fmt, rate, frames, next, emit)
    }

    pub(super) fn convert(
        &mut self,
        kbps: i32,
        mono: bool,
        available: Option<usize>,
    ) -> Result<Recording, &'static str> {
        let input_frames = self.frames;
        let plan = plan(self.rate, self.stereo, mono, input_frames)?;
        let Some(available) = available else {
            return Ok(catalog(plan)); // Catalog checks the plan, never runs the codec.
        };
        let mut converter = Converter::new(self.rate, self.stereo, mono, kbps, available)?;
        // Integer phase across packets. Hold the final endpoint, then zero-fill
        // through lookahead; the existing packet index carries the audible end.
        let mut next = self.reader(mono)?;
        for _ in 0..input_frames {
            converter.push_raw(next()?)?;
        }
        converter.finish(plan)
    }
}

// Filter only when requested. Rubato processes fixed input blocks and
// preserves fractional phase across QOA slices, frames and stereo channels.
fn convert_rate(
    fmt: qoa::Format,
    rate: usize,
    frames: usize,
    mut next: impl FnMut() -> Result<[i32; 2], &'static str>,
    emit: impl FnMut(&[u8]) -> Result<(), &'static str>,
) -> Result<(), &'static str> {
    use rubato::{
        Async, FixedAsync, Resampler, SincInterpolationParameters, SincInterpolationType,
        WindowFunction, audioadapter_buffers::direct::InterleavedSlice,
    };
    const FILTER: usize = 128;
    const ERROR: &str = "sample rate conversion failed";
    let target = fmt.rate as usize;
    let channels = fmt.channels as usize;
    let params = SincInterpolationParameters::new(FILTER, WindowFunction::Blackman2)
        .oversampling_factor(32)
        .interpolation(SincInterpolationType::Linear);
    let mut resampler = Async::<f64>::new_sinc(
        target as f64 / rate as f64,
        1.,
        &params,
        1024,
        channels,
        FixedAsync::Input,
    )
    .map_err(|_| ERROR)?;

    // Put the first source frame on the output grid. Rubato 5.1.1 steps
    // once before its first output, so trim one less than the aligned delay.
    let (mut a, mut b) = (rate, target);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    let period = rate / a;
    let delay = (FILTER / 2).next_multiple_of(period);
    let pad = delay - FILTER / 2;
    let mut discard = delay * target / rate - 1;
    let mut input = vec![0.; resampler.input_frames_max() * channels];
    let mut output = vec![0.; resampler.output_frames_max() * channels];
    let mut pending = 0..0;
    let mut pos = 0;
    qoa::encode(fmt, emit, |pcm| {
        for frame in pcm.chunks_exact_mut(channels) {
            while pending.is_empty() {
                for values in input.chunks_exact_mut(channels) {
                    let source = if (pad..pad + frames).contains(&pos) {
                        next()?
                    } else {
                        [0; 2]
                    };
                    for (v, x) in values.iter_mut().zip(source) {
                        *v = f64::from(x);
                    }
                    pos += 1;
                }
                let src = InterleavedSlice::new(&input, channels, resampler.input_frames_max())
                    .map_err(|_| ERROR)?;
                let mut dst =
                    InterleavedSlice::new_mut(&mut output, channels, resampler.output_frames_max())
                        .map_err(|_| ERROR)?;
                let (_, n) = resampler
                    .process_into_buffer(&src, &mut dst, None)
                    .map_err(|_| ERROR)?;
                let drop = discard.min(n);
                discard -= drop;
                pending = drop * channels..n * channels;
            }
            for value in frame {
                *value = output[pending.start].round() as i16;
                pending.start += 1;
            }
        }
        Ok(())
    })
}
