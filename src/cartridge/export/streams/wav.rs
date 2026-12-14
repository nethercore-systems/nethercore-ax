use super::{Recording, STEP, opus};
use ::opus::{Application, Bitrate, Channels, Encoder};
use wav_io::reader::Reader;

const FORMAT: &str = "expected PCM16 WAV, mono/stereo at 44100 or 48000 Hz, fmt then data only";
const ENCODE: &str = "cannot encode WAV with pinned Opus settings";
const SKIP: u16 = 120; // Restricted low delay at 48 kHz; verify against the live encoder.

pub(super) struct Wave {
    reader: Reader,
    rate: u32,
    pub(super) stereo: bool,
    frames: u32,
}

impl Wave {
    pub(super) fn open(data: Vec<u8>) -> Result<Self, &'static str> {
        // Exclude variable metadata before wav_io can allocate from a LIST length.
        // The reader also defaults invalid channel counts and ignores block alignment.
        if data.len() <= 44
            || data[12..20] != *b"fmt \x10\0\0\0"
            || data[36..40] != *b"data"
            || data[4..8] != ((data.len() - 8) as u32).to_le_bytes()
            || data[40..44] != ((data.len() - 44) as u32).to_le_bytes()
            || data[20..22] != 1u16.to_le_bytes()
            || !matches!(&data[22..24], [1 | 2, 0])
        {
            return Err(FORMAT);
        }
        let mut reader = Reader::from_vec(data).map_err(|_| FORMAT)?;
        let h = reader.read_header().map_err(|_| FORMAT)?;
        let align = h.channels * 2;
        let data = reader.cur.get_ref();
        let bytes = (data.len() - 44) as u32;
        if !matches!(h.sample_rate, 44100 | 48000)
            || h.bits_per_sample != 16
            || data[28..32] != (h.sample_rate * u32::from(align)).to_le_bytes()
            || data[32..34] != align.to_le_bytes()
            || !bytes.is_multiple_of(u32::from(align))
        {
            return Err(FORMAT);
        }
        Ok(Self {
            reader,
            rate: h.sample_rate,
            stereo: h.channels == 2,
            frames: bytes / u32::from(align),
        })
    }

    fn next(&mut self, mono: bool) -> Result<[i32; 2], &'static str> {
        let l = i32::from(self.reader.read_i16().ok_or(FORMAT)?);
        let r = if self.stereo {
            i32::from(self.reader.read_i16().ok_or(FORMAT)?)
        } else {
            l
        };
        Ok([if mono { (l + r) / 2 } else { l }, r])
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
            .ok_or("WAV conversion allowance exceeded; shorten audio or share settings")?;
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
        self.reader.cur.set_position(44);
        let mut a = self.next(mono)?;
        let mut b = if self.frames > 1 { self.next(mono)? } else { a };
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
                        b = self.next(mono)?;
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
