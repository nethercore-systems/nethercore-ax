//! Static mono/stereo QOA 1.0. See https://qoaformat.org/qoa-specification.pdf.
//! The encoder analyzes each scale using the very same predictor as the decoder.
use super::codec::{DecodeError, Decoded};

const SLICE: usize = 20;
const FRAME: usize = SLICE * 256;
pub(super) const MAX_FRAME_BYTES: usize = 8 + 2 * (16 + 8 * 256);
pub(super) const INVALID: &str = "invalid or truncated static QOA sample";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Format {
    pub rate: u32,
    pub channels: u8,
    pub frames: u32,
}

impl Format {
    pub fn pcm_len(self) -> usize {
        self.channels as usize * self.frames as usize
    }

    fn frame_size(self, frames: usize) -> usize {
        8 + self.channels as usize * (16 + 8 * frames.div_ceil(SLICE))
    }

    pub fn encoded_len(self) -> usize {
        let n = self.frames as usize;
        let channels = self.channels as usize;
        8 + n.div_ceil(FRAME) * (8 + 16 * channels) + n.div_ceil(SLICE) * 8 * channels
    }

    fn format_word(self) -> u32 {
        u32::from(self.channels) << 24 | self.rate
    }
}

// round((s + 1)^2.75), multiplied by the four positive residual levels
// expressed in quarters. Apply sign after rounding so ties go away from zero.
const LEVELS: [[i32; 4]; 16] = {
    let factors = [
        1, 7, 21, 45, 84, 138, 211, 304, 421, 562, 731, 928, 1157, 1419, 1715, 2048,
    ];
    let mut table = [[0; 4]; 16];
    let mut i = 0;
    while i < 16 {
        let s = factors[i];
        table[i] = [(3 * s + 2) / 4, (10 * s + 2) / 4, (18 * s + 2) / 4, 7 * s];
        i += 1;
    }
    table
};

#[derive(Clone, Copy)]
struct Predictor {
    history: [i32; 4],
    weights: [i32; 4],
}

impl Predictor {
    fn read(state: &[u8]) -> Self {
        let mut words = state
            .chunks_exact(2)
            .map(|pair| i32::from(i16::from_be_bytes([pair[0], pair[1]])));
        Self {
            history: std::array::from_fn(|_| words.next().unwrap()),
            weights: std::array::from_fn(|_| words.next().unwrap()),
        }
    }

    fn write(&mut self, output: &mut Vec<u8>) {
        // A frame restarts from signed 16-bit weights, even after a loud transient.
        for w in &mut self.weights {
            *w = i32::from(clamp(*w));
        }
        for value in self.history.into_iter().chain(self.weights) {
            output.extend((value as i16).to_be_bytes());
        }
    }

    fn predict(&self) -> i32 {
        // Even adversarial states are bounded by 5,120 updates before a reset.
        let dot: i64 = self
            .history
            .iter()
            .zip(self.weights)
            .map(|(&s, w)| i64::from(s) * i64::from(w))
            .sum();
        (dot >> 13) as i32
    }

    fn reconstruct(&mut self, predicted: i32, residual: i32) -> i16 {
        let value = clamp(predicted + residual);
        let delta = residual >> 4;
        for (w, s) in self.weights.iter_mut().zip(self.history) {
            *w += if s < 0 { -delta } else { delta };
        }
        self.history.rotate_left(1);
        self.history[3] = i32::from(value);
        value
    }

    fn encode(&mut self, pcm: &[i16], channels: usize, hint: usize) -> u64 {
        let mut best = (i64::MAX, 0, *self);
        // Neighbouring slices tend to agree. A good first candidate lets
        // the other scales stop as soon as they cannot beat its error.
        'scales: for offset in 0..LEVELS.len() {
            let scale = (hint + offset) % LEVELS.len();
            let levels = LEVELS[scale];
            let mut state = *self;
            let mut word = (scale as u64) << 60;
            let mut error = 0;
            for (i, &sample) in pcm.iter().step_by(channels).enumerate() {
                let predicted = state.predict();
                // At high predictor gain, favour codes whose weight update
                // reduces it. Otherwise sustained tones can drive the next
                // slice into alternating full-scale clipping. Decoder unchanged.
                let norm = state
                    .weights
                    .iter()
                    .map(|&w| i64::from(w).pow(2))
                    .sum::<i64>();
                let direction = state
                    .weights
                    .iter()
                    .zip(state.history)
                    .map(|(w, s)| if s < 0 { -w } else { *w })
                    .sum::<i32>();
                let diff = i32::from(sample)
                    - predicted
                    - if norm > (1 << 28) { direction / 16 } else { 0 };
                let mag = diff.abs() * 2;
                let index = usize::from(mag > levels[0] + levels[1])
                    + usize::from(mag > levels[1] + levels[2])
                    + usize::from(mag > levels[2] + levels[3]);
                let residual = if diff < 0 {
                    -levels[index]
                } else {
                    levels[index]
                };
                let decoded = state.reconstruct(predicted, residual);
                error += (i64::from(decoded) - i64::from(sample)).pow(2);
                // Scale occupies the high nibble. A smaller scale can
                // still win a tie if every remaining residual is exact.
                if (error, word) >= (best.0, best.1) {
                    continue 'scales;
                }
                let code = (index as u64) * 2 + u64::from(diff < 0);
                word |= code << (57 - 3 * i);
            }
            best = (error, word, state);
        }
        *self = best.2;
        best.1
    }

    fn decode(&mut self, word: u64, pcm: &mut [i16], channels: usize) {
        let levels = LEVELS[(word >> 60) as usize];
        for (i, value) in pcm.iter_mut().step_by(channels).enumerate() {
            let code = ((word >> (57 - 3 * i)) & 7) as usize;
            let mag = levels[code / 2];
            *value = self.reconstruct(
                self.predict(),
                if code.is_multiple_of(2) { mag } else { -mag },
            );
        }
    }
}

#[test]
fn a_scale_hint_cannot_change_a_tie_or_the_next_predictor() {
    let mut initial = Predictor {
        history: [0; 4],
        weights: [0, 0, 0, 8192],
    };
    // Both scales 0 and 1 reconstruct +5 exactly, with different codes.
    let mut hinted = initial;
    assert_eq!(hinted.encode(&[5], 1, 1), 4 << 57);
    initial.encode(&[5], 1, 0);
    let tone = [8, 11, 13, 14, 13, 11, 8, 5, 2, -1, -3, -4, -3, -1, 2, 5];
    assert_eq!(hinted.encode(&tone, 1, 15), initial.encode(&tone, 1, 0));
    assert_eq!(hinted.history, initial.history);
    assert_eq!(hinted.weights, initial.weights);
}

fn clamp(x: i32) -> i16 {
    x.clamp(i16::MIN.into(), i16::MAX.into()) as i16
}

pub(super) fn encode(
    format: Format,
    mut emit: impl FnMut(&[u8]) -> Result<(), &'static str>,
    mut read: impl FnMut(&mut [i16]) -> Result<(), &'static str>,
) -> Result<(), &'static str> {
    let Format {
        channels, frames, ..
    } = format;
    let channels = channels as usize;
    let mut states = [Predictor {
        history: [0; 4],
        weights: [0, 0, 0, 8192],
    }; 2];
    let mut hints = [0; 2];
    let mut bytes = Vec::new();
    let mut left = frames as usize;
    bytes
        .try_reserve_exact(MAX_FRAME_BYTES)
        .map_err(|_| "cannot allocate QOA output")?;
    bytes.extend(b"qoaf");
    bytes.extend(frames.to_be_bytes());
    emit(&bytes)?;
    let mut scratch = [0i16; FRAME * 2];
    while left > 0 {
        let n = left.min(FRAME);
        let block = &mut scratch[..n * channels];
        read(block)?;
        bytes.clear();
        bytes.extend(format.format_word().to_be_bytes());
        bytes.extend((n as u16).to_be_bytes());
        bytes.extend((format.frame_size(n) as u16).to_be_bytes());
        for state in &mut states[..channels] {
            state.write(&mut bytes);
        }
        for slice in block.chunks(SLICE * channels) {
            for (channel, state) in states[..channels].iter_mut().enumerate() {
                let word = state.encode(&slice[channel..], channels, hints[channel]);
                hints[channel] = (word >> 60) as usize;
                bytes.extend(word.to_be_bytes());
            }
        }
        emit(&bytes)?;
        left -= n;
    }
    Ok(())
}

// Only the file header and first format word are needed to size a PCM range.
pub(super) fn header(mut data: impl std::io::Read, remaining_pcm: usize) -> Decoded<Format> {
    let read_error = |e| DecodeError::from_io(e, INVALID);
    let mut header = [0; 8];
    data.read_exact(&mut header).map_err(read_error)?;
    let frames = u32::from_be_bytes(header[4..].try_into().unwrap());
    let mut word = [0; 4];
    data.read_exact(&mut word).map_err(read_error)?;
    let desc = u32::from_be_bytes(word);
    let spec = Format {
        channels: (desc >> 24) as u8,
        rate: desc & 0x00ff_ffff,
        frames,
    };
    if &header[..4] != b"qoaf"
        || frames == 0
        || !matches!(spec.channels, 1 | 2)
        || !supported_rate(spec.rate)
    {
        return Err(INVALID.into());
    }
    if spec.pcm_len() > remaining_pcm {
        return Err(DecodeError::Invalid(
            "sample exceeds remaining resident budget",
        ));
    }
    Ok(spec)
}

// Validate the entire stream as we decode into the reserved range. When
// another directory error is pending, check earlier owners without allocation.
pub(super) fn read(
    mut data: impl std::io::Read,
    remaining_pcm: usize,
    mut output: Option<&mut [i16]>,
) -> Decoded<Format> {
    let spec = header(&mut data, remaining_pcm)?;
    if output.as_ref().is_some_and(|p| p.len() != spec.pcm_len()) {
        return Err(INVALID.into());
    }
    let read_error = |e| DecodeError::from_io(e, INVALID);
    let desc = spec.format_word();
    let mut buf = [0; MAX_FRAME_BYTES];
    buf[..4].copy_from_slice(&desc.to_be_bytes());
    let channels = spec.channels as usize;
    let frames = spec.frames;
    let mut left = frames as usize;
    while left > 0 {
        let n = left.min(FRAME);
        let size = spec.frame_size(n);
        let block = &mut buf[..size];
        let offset = if left == frames as usize { 4 } else { 0 };
        data.read_exact(&mut block[offset..]).map_err(read_error)?;
        if block[..4] != desc.to_be_bytes()
            || block[4..6] != (n as u16).to_be_bytes()
            || block[6..8] != (size as u16).to_be_bytes()
        {
            return Err(INVALID.into());
        }
        let (seed, slices) = block[8..].split_at(channels * 16);
        if !n.is_multiple_of(SLICE) {
            let mask = (1u64 << (3 * (SLICE - n % SLICE))) - 1;
            for word in slices.rchunks_exact(8).take(channels) {
                if u64::from_be_bytes(word.try_into().unwrap()) & mask != 0 {
                    return Err(INVALID.into());
                }
            }
        }
        if let Some(pcm) = output.as_deref_mut() {
            let mut words = slices.chunks_exact(8);
            let mut states = [Predictor::read(&seed[..16]); 2];
            if channels == 2 {
                states[1] = Predictor::read(&seed[16..]);
            }
            let start = (frames as usize - left) * channels;
            for chunk in pcm[start..start + n * channels].chunks_mut(SLICE * channels) {
                for (ch, state) in states[..channels].iter_mut().enumerate() {
                    let word = u64::from_be_bytes(words.next().unwrap().try_into().unwrap());
                    state.decode(word, &mut chunk[ch..], channels);
                }
            }
        }
        left -= n;
    }
    if data.read(&mut [0]).map_err(read_error)? != 0 {
        return Err(INVALID.into());
    }
    Ok(spec)
}

pub(super) fn supported_rate(rate: u32) -> bool {
    (8000..=48000).contains(&rate)
}
