//! Offline PNG subset: dense 8-bit RGB(A). The consuming channel defines its transfer function.
use crate::cartridge::reader::inflate;
use oxiarc_png::{
    BytesPerPixel, RowFilter,
    chunk::{ChunkIter, IDAT, IEND, IHDR, chunk_crc},
    filter::unfilter,
};

fn word(b: &[u8]) -> u32 {
    u32::from_be_bytes(b[..4].try_into().unwrap())
}

pub(in crate::cartridge::export) fn validate_grid(
    size: [u32; 2],
    grid: &mut Option<[u32; 2]>,
) -> Result<(), &'static str> {
    if grid.get_or_insert(size) != &size {
        return Err("incompatible image grids");
    }
    Ok(())
}

pub(in crate::cartridge::export) fn decode(
    bytes: &[u8],
    grid: &mut Option<[u32; 2]>,
    workspace: usize,
    output_limit: usize,
) -> Result<Vec<[u8; 4]>, &'static str> {
    if !oxiarc_png::is_png(bytes) {
        return Err("expected PNG signature");
    }
    let mut chunks = ChunkIter::new(bytes);
    let mut next = || {
        let (tag, data) = chunks
            .next()
            .ok_or("missing PNG chunk")?
            .map_err(|_| "truncated PNG chunk")?;
        let end = chunks.position();
        if chunk_crc(tag, data) != word(&bytes[end - 4..end]) {
            return Err("bad PNG CRC");
        }
        Ok((tag, data, end))
    };
    let (tag, h, _) = next()?;
    if tag != IHDR || h.len() != 13 || h[8] != 8 || !matches!(h[9], 2 | 6) || h[10..] != [0; 3] {
        return Err("use noninterlaced 8-bit RGB or RGBA PNG");
    }
    let size @ [w, hgt] = [word(h), word(&h[4..])];
    validate_grid(size, grid)?;
    let pixels = u64::from(w) * u64::from(hgt);
    if pixels == 0 || pixels > (output_limit.min(workspace) / 4) as u64 {
        return Err("empty or oversized PNG decode; reduce image dimensions");
    }
    let pixels = pixels as usize;
    let bpp = if h[9] == 6 {
        BytesPerPixel::Four
    } else {
        BytesPerPixel::Three
    };
    let channels = bpp.into_usize();
    let stride = w as usize * channels + 1;
    let filtered = stride * hgt as usize;
    // The input is borrowed. Filtered rows coexist first with the joined
    // IDAT data, then with the RGBA pixels. Only those pixels survive decode.
    if filtered + bytes.len().max(pixels * 4) > workspace {
        return Err("PNG rows and pixels exceed import workspace");
    }
    // The strict frame reader rejects valid IDAT splits. Join within the binary
    // input bound and require exact zlib consumption before reconstructing rows.
    let mut stream = Vec::with_capacity(bytes.len());
    let mut seen = Vec::new();
    let mut started = false;
    loop {
        match next()? {
            (IDAT, data, _) => {
                started = true;
                stream.extend_from_slice(data);
            }
            (IEND, [], end) if started && end == bytes.len() => break,
            // Blender and other exporters attach colour and physical metadata.
            // Check framing and CRC, but never decompress profiles or follow EXIF.
            (tag, data, _) if !started && !seen.contains(&tag) && metadata(&tag.0, data) => {
                seen.push(tag);
            }
            _ => return Err("use PNG IHDR, supported metadata, consecutive IDAT and final IEND"),
        }
    }
    let mut raw = vec![0; filtered];
    inflate(&stream, &mut raw)?;
    drop(stream);
    let mut result = Vec::with_capacity(pixels);
    let mut previous: &[u8] = &[];
    for row in raw.chunks_exact_mut(stride) {
        let filter = RowFilter::from_u8(row[0]).map_err(|_| "invalid PNG row filter")?;
        unfilter(filter, bpp, previous, &mut row[1..]);
        previous = &row[1..];
        result.extend(
            previous
                .chunks_exact(channels)
                .map(|p| [p[0], p[1], p[2], p.get(3).copied().unwrap_or(255)]),
        );
    }
    Ok(result)
}

fn metadata(tag: &[u8; 4], data: &[u8]) -> bool {
    match tag {
        b"cICP" => data.len() == 4,
        b"cHRM" => data.len() == 32,
        b"gAMA" => data.len() == 4 && word(data) > 0,
        b"sRGB" => matches!(data, [0..=3]),
        b"pHYs" | b"oFFs" => data.len() == 9 && data[8] <= 1,
        b"iCCP" => data
            .iter()
            .position(|&x| x == 0)
            .is_some_and(|n| (1..=79).contains(&n) && data.len() > n + 2 && data[n + 1] == 0),
        b"eXIf" => data.starts_with(b"MM\0*") || data.starts_with(b"II*\0"),
        _ => false,
    }
}
