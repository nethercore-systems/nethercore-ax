//! Offline PNG subset: dense 8-bit RGB(A), no interlace or ancillary chunks.
use super::MAX_PACKAGED_BYTES;
use crate::cartridge::reader::inflate;

fn word(b: &[u8]) -> u32 {
    u32::from_be_bytes(b[..4].try_into().unwrap())
}

fn chunk<'a>(input: &mut &'a [u8]) -> Result<(&'a [u8], &'a [u8]), &'static str> {
    let (len, rest) = input.split_first_chunk::<4>().ok_or("missing PNG chunk")?;
    let n = u32::from_be_bytes(*len) as usize;
    if n > rest.len().saturating_sub(8) || rest.len() < 8 {
        return Err("truncated PNG chunk");
    }
    let (body, tail) = rest.split_at(4 + n);
    let mut crc = !0u32;
    for byte in body {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb88320 & (crc & 1).wrapping_neg());
        }
    }
    if !crc != word(tail) {
        return Err("bad PNG CRC");
    }
    *input = &tail[4..];
    Ok(body.split_at(4))
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let p = i32::from(a) + i32::from(b) - i32::from(c);
    [a, b, c]
        .into_iter()
        .min_by_key(|&v| (p - i32::from(v)).abs())
        .unwrap()
}

pub(super) fn decode(
    bytes: &[u8],
    grid: &mut Option<[u32; 2]>,
    count: usize,
) -> Result<Vec<[u8; 4]>, &'static str> {
    let mut input = bytes
        .strip_prefix(b"\x89PNG\r\n\x1a\n")
        .ok_or("expected PNG signature")?;
    let (tag, h) = chunk(&mut input)?;
    if tag != b"IHDR" || h.len() != 13 || h[8] != 8 || !matches!(h[9], 2 | 6) || h[10..] != [0; 3] {
        return Err("use noninterlaced 8-bit RGB or RGBA PNG");
    }
    let size @ [w, hgt] = [word(h), word(&h[4..])];
    if grid.get_or_insert(size) != &size {
        return Err("incompatible image grids");
    }
    // Include every resident input, output layers and one filtered scratch image.
    let pixels = u64::from(w) * u64::from(hgt);
    if pixels == 0 || pixels > (MAX_PACKAGED_BYTES / (4 * (count + 3) + 5)) as u64 {
        return Err("empty or oversized PNG decode; reduce image dimensions");
    }
    let channels = if h[9] == 6 { 4 } else { 3 };
    let stride = w as usize * channels + 1;
    let mut stream = Vec::new();
    loop {
        match chunk(&mut input)? {
            (b"IDAT", data) => stream.extend_from_slice(data),
            (b"IEND", []) if input.is_empty() => break,
            _ => return Err("use only PNG IHDR, IDAT and final IEND"),
        }
    }
    let mut raw = vec![0; stride * hgt as usize];
    inflate(&stream, &mut raw)?;
    let mut result = Vec::with_capacity(pixels as usize);
    for y in 0..hgt as usize {
        let (before, rest) = raw.split_at_mut(y * stride);
        let row = &mut rest[..stride];
        for i in 1..stride {
            let left = if i > channels { row[i - channels] } else { 0 };
            let up = |j| {
                if y == 0 {
                    0
                } else {
                    before[before.len() - stride + j]
                }
            };
            let above = up(i);
            let prediction = match row[0] {
                0 => 0,
                1 => left,
                2 => above,
                3 => left.midpoint(above),
                4 => paeth(left, above, if i > channels { up(i - channels) } else { 0 }),
                _ => return Err("invalid PNG row filter"),
            };
            row[i] = row[i].wrapping_add(prediction);
        }
        result.extend(
            row[1..]
                .chunks_exact(channels)
                .map(|p| [p[0], p[1], p[2], p.get(3).copied().unwrap_or(255)]),
        );
    }
    Ok(result)
}
