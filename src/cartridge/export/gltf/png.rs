//! Offline PNG subset: dense 8-bit RGB(A). The consuming channel defines its transfer function.
use miniz_oxide::inflate::{
    TINFLStatus,
    core::{DecompressorOxide, decompress, inflate_flags::*},
};
use oxiarc_png::{
    BytesPerPixel, RowFilter,
    chunk::{ChunkIter, IDAT, IEND, IHDR, acTL, chunk_crc, fcTL, fdAT, tRNS},
    filter::unfilter,
};

fn inflate(input: &[u8], output: &mut [u8]) -> Result<(), &'static str> {
    let decoded = decompress(
        &mut DecompressorOxide::new(),
        input,
        output,
        0,
        TINFL_FLAG_PARSE_ZLIB_HEADER | TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF,
    );
    if decoded != (TINFLStatus::Done, input.len(), output.len()) {
        return Err("invalid zlib stream or length");
    }
    Ok(())
}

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
) -> Result<Vec<[u8; 4]>, String> {
    if !oxiarc_png::is_png(bytes) {
        return Err("expected PNG signature".into());
    }
    let mut chunks = ChunkIter::new(bytes);
    let mut next = || -> Result<_, String> {
        let (tag, data) = chunks
            .next()
            .ok_or("missing PNG chunk")?
            .map_err(|_| "truncated PNG chunk")?;
        let end = chunks.position();
        if chunk_crc(tag, data) != word(&bytes[end - 4..end]) {
            return Err(format!("bad PNG CRC in {tag}"));
        }
        Ok((tag, data, end))
    };
    let (tag, h, _) = next()?;
    if tag != IHDR || h.len() != 13 || h[8] != 8 || !matches!(h[9], 2 | 6) || h[10..] != [0; 3] {
        return Err("use noninterlaced 8-bit RGB or RGBA PNG".into());
    }
    let size @ [w, hgt] = [word(h), word(&h[4..])];
    validate_grid(size, grid)?;
    let pixels = u64::from(w) * u64::from(hgt);
    if pixels == 0 || pixels > (output_limit.min(workspace) / 4) as u64 {
        return Err("empty or oversized PNG decode; reduce image dimensions".into());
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
    // The strict frame reader rejects valid IDAT splits. Check the whole
    // file and count just the compressed pixels before allocating a join.
    let mut first = None;
    let mut compressed = 0;
    let mut after_data = None;
    loop {
        match next()? {
            (IDAT, data, _) => {
                if let Some(tag) = after_data {
                    return Err(format!("PNG {tag} interrupts consecutive IDAT chunks"));
                }
                first.get_or_insert(data);
                compressed += data.len();
            }
            (IEND, [], end) if end == bytes.len() => break,
            // Ancillary metadata does not affect our raw texels. Skip it
            // without decompressing it. Transparency and animation would
            // change the result, so require explicit RGBA and one frame.
            (tag, _, _)
                if tag.is_valid()
                    && tag.0[0].is_ascii_lowercase()
                    && ![tRNS, acTL, fcTL, fdAT].contains(&tag) =>
            {
                if first.is_some() {
                    after_data.get_or_insert(tag);
                }
            }
            (tag, _, _) => {
                return Err(format!(
                    "unsupported, malformed or misplaced PNG chunk {tag}"
                ));
            }
        }
    }
    let first = first.ok_or("missing PNG IDAT")?;
    let join = if compressed == first.len() {
        0
    } else {
        compressed
    };
    if filtered + join.max(pixels * 4) > workspace {
        return Err("PNG rows and pixels exceed import workspace".into());
    }
    let allocation = "not enough memory for PNG pixels";
    let mut raw = Vec::new();
    raw.try_reserve_exact(filtered).map_err(|_| allocation)?;
    raw.resize(filtered, 0);
    if join == 0 {
        inflate(first, &mut raw)?;
    } else {
        let mut stream = Vec::new();
        stream.try_reserve_exact(join).map_err(|_| allocation)?;
        for chunk in ChunkIter::new(bytes) {
            if let (IDAT, data) = chunk.map_err(|_| "truncated PNG chunk")? {
                stream.extend_from_slice(data);
            }
        }
        inflate(&stream, &mut raw)?;
    }
    let mut result = Vec::new();
    result.try_reserve_exact(pixels).map_err(|_| allocation)?;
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
