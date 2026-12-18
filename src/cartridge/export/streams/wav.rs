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
use wav_io::reader::Reader;

const FORMAT: &str = "expected PCM16 WAV, mono/stereo at 44100 or 48000 Hz, 16-byte fmt and one whole-frame data chunk";
const ENCODE: &str = "cannot encode recording with pinned Opus settings";
const SKIP: u16 = 120; // Restricted low delay at 48 kHz; verify against the live encoder.

pub(super) struct Wave {
    samples: Samples,
    rate: u32,
    pub(super) stereo: bool,
    pub(super) frames: u32,
}

enum Samples {
    Wav(Box<Pcm>),
    Decoded(Box<[i16]>),
}

// The catalog seeks past PCM and opaque metadata. Export hashes the bytes it
// actually consumes, including the tags, without retaining a track in memory.
struct Pcm {
    input: Hashed<File>,
    start: u64,
    bytes: u64,
    trailing: u64,
    prefix: Sha256,
    first: Option<[u8; 32]>,
    headers: usize,
}

impl Pcm {
    fn chunks(&mut self, catalog: bool, work: Work) -> Result<(), &'static str> {
        // The first KiB is covered by the directory row. Meter extra headers before reading them.
        let mut window = 1024 - 40;
        while self.trailing > 0 {
            self.headers = self
                .headers
                .checked_sub(8)
                .ok_or("WAV headers exceed input allowance")?;
            if window == 0 {
                work.reserve(1024)?;
                window = 1024;
            }
            window -= 8;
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
                b"LIST" | b"id3 " | b"ID3 " | b"JUNK" | b"bext" => {}
                _ => return Err(FORMAT),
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
        self.chunks(false, Work::default())?;
        if self.input.read(&mut [0]).map_err(|_| FORMAT)? != 0 {
            return Err(FORMAT);
        }
        Ok(Some(self.input.1.clone().finalize().into()))
    }
}

impl Wave {
    pub(super) fn decoded(samples: Box<[i16]>, rate: u32, channels: usize) -> Self {
        Self {
            frames: (samples.len() / channels) as u32,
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
        // format reader only the fixed prefix, after checking fields it defaults.
        let mut input = Hashed(file, Sha256::new());
        let mut data = vec![0; 36];
        input.read_exact(&mut data).map_err(|_| FORMAT)?;
        if size <= 44
            || data[12..20] != *b"fmt \x10\0\0\0"
            || data[4..8] != ((size - 8) as u32).to_le_bytes()
            || data[20..22] != 1u16.to_le_bytes()
            || !matches!(&data[22..24], [1 | 2, 0])
        {
            return Err(FORMAT);
        }
        let mut reader = Reader::from_vec(data).map_err(|_| FORMAT)?;
        let h = reader.read_header().map_err(|_| FORMAT)?;
        let align = h.channels * 2;
        let data = reader.cur.get_ref();
        if !matches!(h.sample_rate, 44100 | 48000)
            || h.bits_per_sample != 16
            || data[28..32] != (h.sample_rate * u32::from(align)).to_le_bytes()
            || data[32..34] != align.to_le_bytes()
        {
            return Err(FORMAT);
        }
        let mut pcm = Pcm {
            input,
            start: 0,
            bytes: 0,
            trailing: (size - data.len()) as u64,
            prefix: Sha256::new(),
            first: None,
            headers: header_limit.saturating_sub(data.len()),
        };
        pcm.chunks(catalog, work)?;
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
            Samples::Wav(pcm) => (Some(pcm.samples()?), [].iter()),
            Samples::Decoded(pcm) => (None, pcm.iter()),
        };
        let mut sample = move || {
            let value = if let Some(r) = &mut stream {
                let mut bytes = [0; 2];
                r.read_exact(&mut bytes)
                    .ok()
                    .map(|()| i16::from_le_bytes(bytes))
            } else {
                decoded.next().copied()
            };
            value.map(i32::from).ok_or("truncated PCM")
        };
        Ok(move || {
            let l = sample()?;
            let r = if stereo { sample()? } else { l };
            Ok([if mono { (l + r) / 2 } else { l }, r])
        })
    }

    pub(super) fn format(&self, rate: Option<u32>, mono: bool) -> qoa::Format {
        let rate = rate.unwrap_or(self.rate);
        qoa::Format {
            channels: if self.stereo && !mono { 2 } else { 1 },
            frames: (u64::from(self.frames) * u64::from(rate)).div_ceil(u64::from(self.rate))
                as u32,
            rate,
        }
    }

    pub(super) fn sample(&mut self, fmt: qoa::Format) -> Result<Vec<u8>, &'static str> {
        let ch = fmt.channels as usize;
        let (rate, frames) = (self.rate as usize, self.frames as usize);
        let mut next = self.reader(ch == 1)?;
        if rate == fmt.rate as usize {
            return qoa::encode(fmt, |pcm| {
                for frame in pcm.chunks_exact_mut(ch) {
                    for (v, x) in frame.iter_mut().zip(next()?) {
                        *v = x as i16;
                    }
                }
                Ok(())
            });
        }
        convert_rate(fmt, rate, frames, next)
    }

    pub(super) fn convert(
        &mut self,
        kbps: i32,
        mono: bool,
        work: &mut usize,
        encode: bool,
    ) -> Result<Recording, &'static str> {
        let (input_frames, rate) = (self.frames, self.rate);
        let channels = if self.stereo && !mono {
            Channels::Stereo
        } else {
            Channels::Mono
        };
        let frames = (u64::from(self.frames) * 48000).div_ceil(u64::from(self.rate)) as u32;
        let count = (frames + u32::from(SKIP)).div_ceil(STEP);
        *work = work
            .checked_sub(count as usize)
            .ok_or("conversion allowance exceeded; shorten audio or share settings")?;
        let mut out = Recording {
            channels: channels as u8,
            skip: SKIP,
            frames,
            ..Recording::default()
        };
        if !encode {
            return Ok(out);
        } // Catalog checks the plan, never runs the codec.
        let mut enc = Encoder::new(48000, channels, Application::LowDelay).map_err(|_| ENCODE)?;
        enc.set_force_channels(Some(channels)).map_err(|_| ENCODE)?;
        enc.set_complexity(10).map_err(|_| ENCODE)?;
        enc.set_vbr(true).map_err(|_| ENCODE)?;
        enc.set_bitrate(Bitrate::Bits(kbps * 1000))
            .map_err(|_| ENCODE)?;
        if enc.get_lookahead().map_err(|_| ENCODE)? != i32::from(SKIP) {
            return Err(ENCODE);
        }

        // Integer phase across packets. Hold the final endpoint, then zero-fill
        // through lookahead; the existing packet index carries the audible end.
        let mut next = self.reader(mono)?;
        let mut a = next()?;
        let mut b = if input_frames > 1 { next()? } else { a };
        let mut phase = 0;
        let mut index = 0;
        let mut packet = [0; 1276];
        for n in 0..count {
            let mut buffer = [0i16; 2 * STEP as usize];
            let pcm = &mut buffer[..STEP as usize * channels as usize];
            for (i, frame) in pcm.chunks_exact_mut(channels as usize).enumerate() {
                if n * STEP + i as u32 >= frames {
                    break;
                }
                for (c, value) in frame.iter_mut().enumerate() {
                    *value = ((a[c] * (48000 - phase) + b[c] * phase) / 48000) as i16;
                }
                phase += rate as i32;
                if phase >= 48000 {
                    phase -= 48000;
                    index += 1;
                    a = b;
                    if index + 1 < input_frames {
                        b = next()?;
                    }
                }
            }
            let len = enc.encode(pcm, &mut packet).map_err(|_| ENCODE)?;
            opus::packet(&packet[..len], out.channels)?;
            out.offsets.extend((out.packets.len() as u32).to_le_bytes());
            out.packets.extend_from_slice(&packet[..len]);
        }
        out.offsets.extend((out.packets.len() as u32).to_le_bytes());
        Ok(out)
    }
}

// Filter only when requested. Rubato processes fixed input blocks and
// preserves fractional phase across QOA slices, frames and stereo channels.
fn convert_rate(
    fmt: qoa::Format,
    rate: usize,
    frames: usize,
    mut next: impl FnMut() -> Result<[i32; 2], &'static str>,
) -> Result<Vec<u8>, &'static str> {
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
    qoa::encode(fmt, |pcm| {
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
