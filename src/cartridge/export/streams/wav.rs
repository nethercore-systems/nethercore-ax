use super::{Recording, STEP, opus};
use crate::{cartridge::export::document::Work, peer::Hashed};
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
    frames: u32,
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

    pub(super) fn convert(
        &mut self,
        kbps: i32,
        mono: bool,
        work: &mut usize,
        encode: bool,
    ) -> Result<Recording, &'static str> {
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
        let (mut stream, mut decoded) = match &mut self.samples {
            Samples::Wav(pcm) => (Some(pcm.samples()?), [].iter()),
            Samples::Decoded(pcm) => (None, pcm.iter()),
        };
        let mut sample = || {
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
        let mut next = || -> Result<_, &'static str> {
            let l = sample()?;
            let r = if self.stereo { sample()? } else { l };
            Ok([if mono { (l + r) / 2 } else { l }, r])
        };
        let mut a = next()?;
        let mut b = if self.frames > 1 { next()? } else { a };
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
                phase += self.rate as i32;
                if phase >= 48000 {
                    phase -= 48000;
                    index += 1;
                    a = b;
                    if index + 1 < self.frames {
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
