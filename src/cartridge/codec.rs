//! One checksummed Zstd frame per independently installed payload.
//! Section metadata stays readable so we can charge destinations before decoding.
use std::io::Write;
use zstd::{stream::write::Encoder, zstd_safe};

pub(super) const MAGIC: &[u8; 4] = b"AXZ1";
const LEVEL: i32 = 9;
const WINDOW_LOG: u32 = 21;
const INVALID: &str = "invalid Zstd frame or length";
pub(super) const ENCODE: &str = "Zstd compression failed";

// The single-pass decoder uses the destination as history. Bound its fixed
// context separately from the streaming window used for audio.
pub(super) const SCRATCH: usize = 128 << 10;

pub(super) fn encoder(
    out: &mut Vec<u8>,
    len: usize,
) -> Result<Encoder<'static, &mut Vec<u8>>, &'static str> {
    let mut encoder = Encoder::new(out, LEVEL).map_err(|_| ENCODE)?;
    encoder.window_log(WINDOW_LOG).map_err(|_| ENCODE)?;
    encoder.include_checksum(true).map_err(|_| ENCODE)?;
    encoder
        .set_pledged_src_size(Some(len as u64))
        .map_err(|_| ENCODE)?;
    Ok(encoder)
}

pub(super) fn encode(out: &mut Vec<u8>, pieces: &[&[u8]]) -> Result<(), &'static str> {
    let mut encoder = encoder(out, pieces.iter().map(|p| p.len()).sum())?;
    for piece in pieces {
        encoder.write_all(piece).map_err(|_| ENCODE)?;
    }
    encoder.finish().map_err(|_| ENCODE)?;
    Ok(())
}

// A missing optional section is represented by a zero length, never by
// an empty frame. Patch its stored length only after the encoder finishes.
pub(super) fn section(out: &mut Vec<u8>, data: &[u8]) -> Result<usize, &'static str> {
    let start = out.len();
    out.extend([0; 4]);
    if !data.is_empty() {
        encode(out, &[data])?;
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

pub(super) fn stream(frame: &[u8]) -> Result<impl std::io::Read + '_, &'static str> {
    expanded(frame)?;
    let mut decoder = zstd::stream::read::Decoder::with_buffer(frame).map_err(|_| INVALID)?;
    decoder.window_log_max(WINDOW_LOG).map_err(|_| INVALID)?;
    Ok(decoder.single_frame())
}

pub(super) fn decode(input: &[u8], output: &mut [u8]) -> Result<(), &'static str> {
    if expanded(input)? != output.len() {
        return Err(INVALID);
    }
    let mut ctx = zstd_safe::DCtx::try_create().ok_or("cannot allocate Zstd decoder")?;
    if ctx.sizeof() > SCRATCH || ctx.decompress(output, input) != Ok(output.len()) {
        return Err(INVALID);
    }
    Ok(())
}
