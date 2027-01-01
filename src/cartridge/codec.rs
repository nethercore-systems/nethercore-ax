//! One checksummed Zstd frame per independently installed payload.
//! Section metadata stays readable so we can charge destinations before decoding.
pub(super) mod delta;
pub(super) mod pixels;
use std::io::{self, Write};
use zstd::{stream::write::Encoder, zstd_safe};

pub(super) const MAGIC: &[u8; 4] = b"AXZ1";
const LEVEL: i32 = 9;
const WINDOW_LOG: u32 = 21;
const INVALID: &str = "invalid Zstd frame or length";
pub(super) const ENCODE: &str = "Zstd compression failed";

// The single-pass decoder uses the destination as history. Bound its fixed
// context separately from the streaming window used for audio.
pub(super) const SCRATCH: usize = 128 << 10;

pub(super) fn encoder<W: Write>(
    out: &mut W,
    len: usize,
) -> Result<Encoder<'static, &mut W>, &'static str> {
    encoder_at(out, len, LEVEL)
}

pub(super) fn encoder_at<W: Write>(
    out: &mut W,
    len: usize,
    level: i32,
) -> Result<Encoder<'static, &mut W>, &'static str> {
    let mut encoder = Encoder::new(out, level).map_err(|_| ENCODE)?;
    encoder.window_log(WINDOW_LOG).map_err(|_| ENCODE)?;
    encoder.include_checksum(true).map_err(|_| ENCODE)?;
    encoder
        .set_pledged_src_size(Some(len as u64))
        .map_err(|_| ENCODE)?;
    Ok(encoder)
}

fn write_frame(mut encoder: Encoder<'_, impl Write>, pieces: &[&[u8]]) -> io::Result<()> {
    for piece in pieces {
        encoder.write_all(piece)?;
    }
    encoder.finish().map(drop)
}

pub(super) fn encode(out: &mut Vec<u8>, pieces: &[&[u8]]) -> Result<(), &'static str> {
    frame(out, pieces, false)
}

pub(super) fn frame(
    out: &mut Vec<u8>,
    pieces: &[&[u8]],
    has_pixels: bool,
) -> Result<(), &'static str> {
    let len = pieces.iter().map(|p| p.len()).sum();
    let start = out.len();
    write_frame(encoder(out, len)?, pieces).map_err(|_| ENCODE)?;
    if !has_pixels || len < super::MAX_PACKAGED_BYTES {
        return Ok(());
    }

    // Reuse the same borrowed pieces and 2 MiB window. A fixed slice stops
    // the second pass as soon as a strictly smaller, usable frame is impossible.
    let limit = (out.len() - start - 1).min(super::MAX_PACKAGED_BYTES);
    if let Some(candidate) = bounded(pieces, limit, true)? {
        out.truncate(start);
        out.extend_from_slice(&candidate);
    }
    Ok(())
}

// For optional layouts, stop before retaining a second oversized frame.
pub(super) fn bounded(
    pieces: &[&[u8]],
    limit: usize,
    long: bool,
) -> Result<Option<Vec<u8>>, &'static str> {
    let len = pieces.iter().map(|p| p.len()).sum();
    let mut candidate = Vec::new();
    candidate.try_reserve_exact(limit).map_err(|_| ENCODE)?;
    candidate.resize(limit, 0);
    let mut remaining = candidate.as_mut_slice();
    let mut other = encoder(&mut remaining, len)?;
    if long {
        other.long_distance_matching(true).map_err(|_| ENCODE)?;
    }
    match write_frame(other, pieces) {
        Ok(()) => {
            let stored = limit - remaining.len();
            candidate.truncate(stored);
            Ok(Some(candidate))
        }
        Err(e) if remaining.is_empty() && e.kind() == io::ErrorKind::WriteZero => Ok(None),
        Err(_) => Err(ENCODE),
    }
}

pub(super) fn section(out: &mut Vec<u8>, data: &[u8]) -> Result<usize, &'static str> {
    write_section(out, data, None)
}

// A missing optional section is represented by a zero length, never by
// an empty frame. Patch its stored length only after the encoder finishes.
pub(super) fn write_section(
    out: &mut Vec<u8>,
    data: &[u8],
    images: Option<&pixels::Plan>,
) -> Result<usize, &'static str> {
    let start = out.len();
    out.extend([0; 4]);
    if !data.is_empty() {
        frame(out, &[data], images.is_some())?;
        if let Some(plan) = images {
            plan.shrink(out, start + 4, &[], data);
        }
    }
    let stored = out.len() - start - 4;
    let word = u32::try_from(stored).map_err(|_| "section length overflow")?;
    out[start..start + 4].copy_from_slice(&word.to_le_bytes());
    Ok(stored)
}

pub(super) fn expanded(input: &[u8]) -> Result<usize, &'static str> {
    // Require checksum, no dictionary and exactly one ordinary frame.
    if !input.starts_with(&[0x28, 0xb5, 0x2f, 0xfd])
        || input.get(4).is_none_or(|flags| flags & 7 != 4)
        || zstd_safe::find_frame_compressed_size(input) != Ok(input.len())
    {
        return Err(INVALID);
    }
    zstd_safe::get_frame_content_size(input)
        .ok()
        .flatten()
        .and_then(|n| usize::try_from(n).ok())
        .ok_or(INVALID)
}

// Stream into a frame-sized QOA buffer rather than staging a whole sample.
// The Zstd window, block buffers and decoder context are live together.
pub(super) const STREAM_SCRATCH: usize = (1 << WINDOW_LOG) + (512 << 10) + SCRATCH;

pub(super) type Decoded<T> = Result<T, DecodeError>;

#[derive(Debug)]
pub(super) enum DecodeError {
    Invalid(&'static str),
    Allocation,
}

impl From<&'static str> for DecodeError {
    fn from(message: &'static str) -> Self {
        Self::Invalid(message)
    }
}

impl From<std::collections::TryReserveError> for DecodeError {
    fn from(_: std::collections::TryReserveError) -> Self {
        Self::Allocation
    }
}

impl DecodeError {
    pub(super) fn from_io(error: io::Error, fallback: &'static str) -> Self {
        if error.kind() == io::ErrorKind::OutOfMemory {
            Self::Allocation
        } else {
            Self::Invalid(fallback)
        }
    }
}

pub(super) fn stream(frame: &[u8]) -> Decoded<impl io::Read + '_> {
    expanded(frame)?;
    let decode_error = |e| DecodeError::from_io(e, INVALID);
    let mut decoder = zstd::stream::read::Decoder::with_buffer(frame).map_err(decode_error)?;
    decoder.window_log_max(WINDOW_LOG).map_err(decode_error)?;
    Ok(decoder.single_frame())
}

/// Reuse a single streaming window for a sequence of independent owners.
pub(super) struct Streams(zstd_safe::DCtx<'static>);

impl Streams {
    pub fn new() -> Decoded<Self> {
        let mut context = zstd_safe::DCtx::try_create().ok_or(DecodeError::Allocation)?;
        context
            .set_parameter(zstd_safe::DParameter::WindowLogMax(WINDOW_LOG))
            .map_err(|_| DecodeError::Invalid(INVALID))?;
        Ok(Self(context))
    }

    pub fn open<'a>(&'a mut self, frame: &'a [u8]) -> Decoded<(usize, impl io::Read + 'a)> {
        let size = expanded(frame)?;
        // with_context drops any partial header read from the previous session,
        // preserving the window limit. Each owner must still end at its frame.
        let decoder = zstd::stream::read::Decoder::with_context(frame, &mut self.0);
        Ok((size, decoder.single_frame()))
    }
}

pub(super) fn decode(input: &[u8], output: &mut [u8]) -> Decoded<()> {
    use zstd_safe::zstd_sys::ZSTD_ErrorCode::ZSTD_error_memory_allocation;
    if expanded(input)? != output.len() {
        return Err(DecodeError::Invalid(INVALID));
    }
    let mut ctx = zstd_safe::DCtx::try_create().ok_or(DecodeError::Allocation)?;
    if ctx.sizeof() > SCRATCH {
        return Err(DecodeError::Invalid(INVALID));
    }
    match ctx.decompress(output, input) {
        Ok(len) if len == output.len() => Ok(()),
        Err(code) if zstd_safe::is_error_kind(code, ZSTD_error_memory_allocation) => {
            Err(DecodeError::Allocation)
        }
        _ => Err(DecodeError::Invalid(INVALID)),
    }
}

#[test]
fn keep_the_ordinary_section_on_ties_and_overflow() {
    let mut pixels = vec![0; super::MAX_PACKAGED_BYTES];
    let check = |bytes: &[u8]| {
        let mut ordinary = vec![42];
        let size = section(&mut ordinary, bytes).unwrap();
        let mut selected = vec![42];
        assert_eq!(
            write_section(&mut selected, bytes, Some(&pixels::Plan::default())).unwrap(),
            size
        );
        assert!(selected == ordinary);
        size
    };
    // Constant pixels are already cheap. Noise exhausts the candidate
    // buffer before its checksum, leaving the complete first frame intact.
    assert!(check(&pixels) < 1024);
    let mut seed = 1u32;
    for pixel in pixels.chunks_exact_mut(4) {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        pixel.copy_from_slice(&seed.to_le_bytes());
    }
    assert!(check(&pixels) > super::MAX_PACKAGED_BYTES);
}
