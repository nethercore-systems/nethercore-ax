//! Reversible prefilter for fixed-width rows. No float conversions: even
//! the halves of a u32 index travel as independent little-endian lanes.
//! Byte planes put small signed steps next to one another before Zstd.

pub(in crate::cartridge) fn predict(rows: &[u8], width: usize, planes: &mut [u8]) {
    let count = rows.len() / width;
    for i in (0..width).step_by(2) {
        let (low, high) = planes[i * count..].split_at_mut(count);
        let mut previous = 0u16;
        for (j, row) in rows.chunks_exact(width).enumerate() {
            let value = u16::from_le_bytes([row[i], row[i + 1]]);
            let step = value.wrapping_sub(previous) as i16;
            [low[j], high[j]] = ((step << 1) ^ (step >> 15)).to_le_bytes();
            previous = value;
        }
    }
}

pub(in crate::cartridge) fn restore(planes: &[u8], width: usize, rows: &mut [u8]) {
    let count = rows.len() / width;
    for i in (0..width).step_by(2) {
        let (low, high) = planes[i * count..].split_at(count);
        let mut previous = 0u16;
        for (j, row) in rows.chunks_exact_mut(width).enumerate() {
            let step = u16::from_le_bytes([low[j], high[j]]);
            previous = previous.wrapping_add((step >> 1) ^ (step & 1).wrapping_neg());
            [row[i], row[i + 1]] = previous.to_le_bytes();
        }
    }
}
