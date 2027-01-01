//! Optional lossless RGBA8 prediction. Only the layout owner selects pixel
//! ranges. Directories, geometry, links and unselected images pass through.
use super::Decoded;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::ops::Range;

const MAGIC: &[u8; 4] = b"AXP1";
const ENTRY: usize = 13;
// Whole-row prediction restarts are part of AXP1. Changing the
// decoder workspace allowance must not move those boundaries.
const BAND: usize = 128 << 10;
const _: () = assert!(BAND <= super::SCRATCH);
const INVALID: &str = "invalid image filter layout";
const MODES: [u8; 8] = [0, 4, 5, 7, 8, 12, 13, 14];
const H: u8 = 1;
const V: u8 = 2;
const PLANES: u8 = 4;
const GREEN: u8 = 8;

fn green(bytes: &mut [u8], op: fn(u8, u8) -> u8) {
    for p in bytes.chunks_exact_mut(4) {
        p[0] = op(p[0], p[1]);
        p[2] = op(p[2], p[1]);
    }
}

fn predict(src: &[u8], row: usize, mode: u8, out: &mut [u8], scratch: &mut [u8]) {
    out.copy_from_slice(src);
    if mode & GREEN != 0 {
        green(out, u8::wrapping_sub);
    }
    if mode & H != 0 {
        for line in out.chunks_exact_mut(row) {
            for i in (4..row).rev() {
                line[i] = line[i].wrapping_sub(line[i - 4]);
            }
        }
    }
    if mode & V != 0 {
        for i in (row..out.len()).rev() {
            out[i] = out[i].wrapping_sub(out[i - row]);
        }
    }
    if mode & PLANES != 0 {
        let temp = &mut scratch[..out.len()];
        temp.copy_from_slice(out);
        let n = out.len() / 4;
        for (i, pixel) in temp.chunks_exact(4).enumerate() {
            for k in 0..4 {
                out[k * n + i] = pixel[k];
            }
        }
    }
}

fn restore(data: &mut [u8], row: usize, mode: u8, scratch: &mut [u8]) {
    if mode & PLANES != 0 {
        let temp = &mut scratch[..data.len()];
        temp.copy_from_slice(data);
        let n = data.len() / 4;
        for (i, pixel) in data.chunks_exact_mut(4).enumerate() {
            for k in 0..4 {
                pixel[k] = temp[k * n + i];
            }
        }
    }
    if mode & V != 0 {
        for i in row..data.len() {
            data[i] = data[i].wrapping_add(data[i - row]);
        }
    }
    if mode & H != 0 {
        for line in data.chunks_exact_mut(row) {
            for i in 4..row {
                line[i] = line[i].wrapping_add(line[i - 4]);
            }
        }
    }
    if mode & GREEN != 0 {
        green(data, u8::wrapping_add);
    }
}

// One whole-row band fits in the existing single-pass decoder allowance.
// Include gaps for the streaming export and readback comparison.
fn spans(
    table: &[u8],
    range: Range<usize>,
    mut run: impl FnMut(usize, usize, usize, u8) -> Result<(), &'static str>,
) -> Result<(), &'static str> {
    let mut after = range.start;
    for entry in table.chunks_exact(ENTRY) {
        let [start, w, h] = std::array::from_fn(|i| {
            u32::from_le_bytes(entry[i * 4..][..4].try_into().unwrap()) as usize
        });
        let mode = entry[12];
        if start < after
            || !(1..=BAND / 4).contains(&w)
            || h == 0
            || mode == 0
            || !MODES.contains(&mode)
        {
            return Err(INVALID);
        }
        let row = w * 4;
        let end = row
            .checked_mul(h)
            .and_then(|n| start.checked_add(n))
            .filter(|&n| n <= range.end)
            .ok_or(INVALID)?;
        run(after, start, 1, 0)?;
        run(start, end, row, mode)?;
        after = end;
    }
    run(after, range.end, 1, 0)
}

fn visit(
    table: &[u8],
    range: Range<usize>,
    mut run: impl FnMut(Range<usize>, usize, u8) -> Result<(), &'static str>,
) -> Result<(), &'static str> {
    spans(table, range, |mut cursor, end, row, mode| {
        let band = BAND / row * row;
        while cursor < end {
            let next = cursor + band.min(end - cursor);
            run(cursor..next, row, mode)?;
            cursor = next;
        }
        Ok(())
    })
}

#[derive(Clone, Copy)]
pub(in crate::cartridge) struct Frame<'a> {
    pub stream: &'a [u8],
    table: &'a [u8],
}

impl<'a> From<&'a [u8]> for Frame<'a> {
    fn from(stream: &'a [u8]) -> Self {
        Self { stream, table: &[] }
    }
}

impl<'a> Frame<'a> {
    pub fn read(input: &'a [u8]) -> Result<Self, &'static str> {
        if !input.starts_with(MAGIC) {
            return Ok(input.into());
        }
        let (body, seal) = input.split_last_chunk::<32>().ok_or(INVALID)?;
        if Sha256::digest(body)[..] != *seal {
            return Err("image filter checksum mismatch");
        }
        let (len, tail) = body
            .get(4..)
            .and_then(|b| b.split_first_chunk::<4>())
            .ok_or(INVALID)?;
        let size = (u32::from_le_bytes(*len) as usize)
            .checked_mul(ENTRY)
            .ok_or(INVALID)?;
        let (table, stream) = tail
            .split_at_checked(size)
            .filter(|(t, s)| !t.is_empty() && !s.is_empty())
            .ok_or(INVALID)?;
        // Validate all offsets against the frame's declared expansion
        // before admission, without walking any of the expanded bytes.
        spans(table, 0..super::expanded(stream)?, |_, _, _, _| Ok(()))?;
        Ok(Self { stream, table })
    }

    pub fn independent(input: &'a [u8], expected: usize) -> Result<Self, &'static str> {
        let frame = Self::read(input)?;
        // Preflight the new table against the mesh declaration. Ordinary
        // v12 records still check their resident budget before inflation.
        if !frame.table.is_empty() && super::expanded(frame.stream)? != expected {
            return Err(super::INVALID);
        }
        Ok(frame)
    }

    fn verify(self, prefix: &[u8], data: &[u8]) -> Option<()> {
        let len = prefix.len() + data.len();
        let mut storage = Vec::new();
        storage.try_reserve_exact(BAND * 3).ok()?;
        storage.resize(BAND * 3, 0);
        let (buf, other) = storage.split_at_mut(BAND);
        let (work, tmp) = other.split_at_mut(BAND);
        if super::expanded(self.stream).ok()? != len {
            return None;
        }
        let mut decoder = super::stream(self.stream).ok()?;
        let mut expected = prefix.chain(data);
        visit(self.table, 0..len, |range, row, mode| {
            let block = &mut buf[..range.len()];
            let raw = &mut tmp[..range.len()];
            decoder.read_exact(block).map_err(|_| INVALID)?;
            restore(block, row, mode, work);
            expected.read_exact(raw).map_err(|_| INVALID)?;
            if block != raw {
                return Err(INVALID);
            }
            Ok(())
        })
        .ok()?;
        if decoder.read(&mut [0]).ok()? != 0 {
            return None;
        }
        Some(())
    }

    pub fn decode(self, data: &mut [u8]) -> Decoded<()> {
        super::decode(self.stream, data)?;
        if !self.table.is_empty() {
            let mut scratch = Vec::new();
            let len = BAND.min(data.len());
            scratch.try_reserve_exact(len)?;
            scratch.resize(len, 0);
            visit(self.table, 0..data.len(), |range, row, mode| {
                if mode != 0 {
                    restore(&mut data[range], row, mode, &mut scratch);
                }
                Ok(())
            })?;
        }
        Ok(())
    }
}

// Store descriptor bytes only for images which win a bounded sample.
// Choose deterministically, including on incompressible data.
#[derive(Default)]
pub(in crate::cartridge) struct Plan {
    images: Vec<(usize, [u32; 2])>,
}

impl Plan {
    pub fn push(&mut self, at: usize, size: [u32; 2]) {
        // Wider rows stay raw, as do small inputs below the search threshold.
        if (1..=BAND / 4).contains(&(size[0] as usize))
            && u64::from(size[0]) * u64::from(size[1]) >= 16
            && self.images.try_reserve(1).is_ok()
        {
            self.images.push((at, size));
        }
    }

    pub fn shrink(&self, out: &mut Vec<u8>, at: usize, prefix: &[u8], data: &[u8]) {
        if self.images.is_empty() || data.len() < 2048 {
            return;
        }
        let limit = (out.len() - at)
            .saturating_sub(1)
            .min(crate::cartridge::MAX_PACKAGED_BYTES);
        if let Some(smaller) = self.trial(limit, prefix, data) {
            out.truncate(at);
            out.extend(smaller);
        }
    }

    // A second bank with fewer physical owners must also beat the first
    // one after counting the new directory. The filtered option can still
    // win if neither unfiltered frame fits.
    pub fn below(&self, data: &[u8], limit: usize) -> Option<Vec<u8>> {
        let mut best = super::bounded(&[data], limit, false).ok()?;
        let bound = |frame: &Option<Vec<u8>>| frame.as_ref().map_or(limit, |v| v.len() - 1);
        if data.len() >= crate::cartridge::MAX_PACKAGED_BYTES
            && let Some(other) = super::bounded(&[data], bound(&best), true).ok()?
        {
            best = Some(other);
        }
        if !self.images.is_empty()
            && data.len() >= 2048
            && let Some(filtered) = self.trial(bound(&best), &[], data)
        {
            return Some(filtered);
        }
        let result = best?;
        Frame::read(&result).ok()?.verify(&[], data)?;
        Some(result)
    }

    fn trial(&self, limit: usize, prefix: &[u8], data: &[u8]) -> Option<Vec<u8>> {
        let capacity = limit.checked_sub(32)?;
        let len = prefix.len() + data.len();
        let mut candidate = Vec::new();
        candidate.try_reserve_exact(limit).ok()?;
        candidate.extend_from_slice(MAGIC);
        candidate.extend([0; 4]);
        let allocate = |len| {
            let mut v = Vec::new();
            v.try_reserve_exact(len).ok()?;
            v.resize(len, 0);
            Some(v)
        };
        let mut buf = allocate(BAND)?;
        let mut work = allocate(BAND)?;
        let mut tmp = allocate(zstd::zstd_safe::compress_bound(BAND))?;
        {
            let mut probe = zstd::bulk::Compressor::new(1).ok()?;
            for &(at, [w, h]) in &self.images {
                let row = w as usize * 4;
                let height = h as usize;
                let rows = height.min(((64 << 10) / row).max(1));
                let start = at + (height - rows) / 2 * row;
                let sample = data.get(start..start + rows * row)?;
                let mut best = (usize::MAX, 0);
                for mode in MODES {
                    let block = &mut buf[..sample.len()];
                    predict(sample, row, mode, block, &mut work);
                    let bytes = probe.compress_to_buffer(block, &mut tmp[..]).ok()?;
                    best = best.min((bytes + if mode == 0 { 0 } else { ENTRY }, mode));
                }
                if best.1 == 0 {
                    continue;
                }
                if candidate.len() + ENTRY >= capacity {
                    return None;
                }
                candidate.extend(u32::try_from(prefix.len() + at).ok()?.to_le_bytes());
                candidate.extend(w.to_le_bytes());
                candidate.extend(h.to_le_bytes());
                candidate.push(best.1);
            }
        }
        let n = (candidate.len() - 8) / ENTRY;
        if n == 0 {
            return None;
        }
        candidate[4..8].copy_from_slice(&(n as u32).to_le_bytes());
        let start = candidate.len();
        candidate.resize(capacity, 0);
        let (header, mut space) = candidate.split_at_mut(start);
        {
            let mut encoder = super::encoder(&mut space, len).ok()?;
            if len >= crate::cartridge::MAX_PACKAGED_BYTES {
                encoder.long_distance_matching(true).ok()?;
            }
            encoder.write_all(prefix).ok()?;
            visit(&header[8..], prefix.len()..len, |range, row, mode| {
                let block = &mut buf[..range.len()];
                let input = &data[range.start - prefix.len()..range.end - prefix.len()];
                predict(input, row, mode, block, &mut work);
                encoder.write_all(block).map_err(|_| super::ENCODE)
            })
            .ok()?;
            encoder.finish().ok()?;
        }
        let used = capacity - space.len();
        candidate.truncate(used);
        candidate.extend(Sha256::digest(&candidate));
        // Stream the candidate through the same inverse and compare the
        // entire original, without allocating another image bank.
        drop((buf, work, tmp));
        Frame::read(&candidate).ok()?.verify(prefix, data)?;
        Some(candidate)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixel_modes_reset_at_rows_images_and_band_edges() {
        let mut scratch = vec![0; BAND];
        // Non-power of two width, wrapping values, RGB beneath zero alpha.
        let w = 259u32;
        let h = 131u32;
        let mut input = vec![0x81; 17];
        for i in 0..w * h {
            let mut p = i.wrapping_mul(0x9e37_79b9).to_le_bytes();
            if i % 5 == 0 {
                p[3] = 0;
            }
            input.extend(p);
        }
        input.extend([0x55; 11]);
        for mode in MODES {
            let mut encoded = input.clone();
            let mut restored = Vec::new();
            let row = w as usize * 4;
            let band = BAND / row * row;
            for chunk in encoded[17..input.len() - 11].chunks_mut(band) {
                let original = chunk.to_vec();
                predict(&original, row, mode, chunk, &mut scratch);
                restore(chunk, row, mode, &mut scratch);
                restored.extend_from_slice(chunk);
            }
            assert_eq!(restored, input[17..input.len() - 11]);
            assert!(encoded == input);
        }
    }

    #[test]
    fn pixel_frame_covers_prefix_gaps_and_trailer() {
        let mut plan = Plan::default();
        let prefix = b"fixed mesh prefix";
        let mut data = vec![0xf1; 37];
        for (w, h) in [(259, 271), (65, 44)] {
            plan.push(data.len(), [w, h]);
            for i in 0..w * h {
                let g = (i / w + i % w) as u8;
                data.extend([
                    g.wrapping_add(42),
                    g,
                    g.wrapping_sub(7),
                    if i % 13 == 0 { 0 } else { 255 },
                ]);
            }
            data.extend([0x82; 19]);
        }
        let mut out = vec![0x91; 29];
        let at = out.len();
        super::super::frame(&mut out, &[prefix, &data], true).unwrap();
        let original = out.len();
        plan.shrink(&mut out, at, prefix, &data);
        assert!(out.len() < original);
        assert_eq!(out[..at], [0x91; 29]);
        let packed = &out[at..];
        let selected = Frame::read(packed).unwrap();
        assert_eq!(selected.table.len(), 2 * ENTRY);
        assert!(Frame::independent(packed, prefix.len() + data.len() + 1).is_err());
        let mut decoded = vec![0; prefix.len() + data.len()];
        selected.decode(&mut decoded).unwrap();
        assert!(decoded.starts_with(prefix) && decoded[prefix.len()..] == data);
        // Enforce the full candidate cap, seals and layout even on a
        // syntactically valid checksummed compressed stream.
        assert!(plan.trial(packed.len() - 1, prefix, &data).is_none());
        let mut tied = packed.to_vec();
        plan.shrink(&mut tied, 0, prefix, &data);
        assert!(tied == packed);
        let mut damaged = packed.to_vec();
        damaged[8] ^= 1;
        assert!(Frame::read(&damaged).is_err());
        for table_byte in [4, 8, 12, 16, 20, 8 + ENTRY] {
            let mut invalid = packed[..packed.len() - 32].to_vec();
            if table_byte == 20 {
                invalid[table_byte] = 0xff;
            } else {
                let n = if table_byte == 12 || table_byte == 8 + ENTRY {
                    0
                } else {
                    u32::MAX
                };
                invalid[table_byte..table_byte + 4].copy_from_slice(&n.to_le_bytes());
            }
            invalid.extend(Sha256::digest(&invalid));
            assert!(Frame::read(&invalid).is_err());
        }
        selected.decode(&mut decoded).unwrap();
        assert!(decoded.starts_with(prefix) && decoded[prefix.len()..] == data);
    }
}
