//! Mesh-v13 shares a Zstd frame across consecutive parts of one asset.
//! The v12 prefix and canonical body still describe each part independently.
use super::{Digest, Record, Result, Sha256, codec, word};
use crate::cartridge::mesh::CHECKSUM;

pub(super) const VERSION: u8 = 13;
pub(super) const LIMIT: usize = 8 << 20;
const CONTROL: usize = 5;
const PLAIN: u8 = 0;
const PREDICTED: u8 = 1;
const MEMBER: u8 = 2;
const ALIAS: u8 = 3;
const INVALID: &str = "invalid packed mesh group";

#[derive(Clone, Copy, Default, PartialEq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub(in crate::cartridge) enum Storage {
    #[default]
    Independent,
    Group,
    Predicted,
    Member,
    Alias,
}

pub(in crate::cartridge) struct Part<'a> {
    pub record: Record<'a>,
    pub stored: usize,
    pub at: usize,
}

impl<'a> Part<'a> {
    pub fn read(bytes: &'a [u8], prior: &mut &'a [u8], at: usize) -> Result<Self> {
        let (payload, seal) = bytes
            .split_last_chunk::<CHECKSUM>()
            .ok_or("truncated mesh")?;
        let record = Record::parse(payload)?;
        // Bind each follower to its own frame and position. A new leader
        // or an independent frame always starts a fresh chain.
        let mut hash = Sha256::new();
        if matches!(record.storage(), Storage::Member | Storage::Alias) {
            hash.update(*prior);
        }
        if hash.chain_update(payload).finalize()[..] != *seal {
            return Err("mesh checksum mismatch");
        }
        *prior = seal;
        Ok(Self {
            record,
            stored: bytes.len(),
            at,
        })
    }
}

pub(super) fn check_control(stream: &[u8]) -> Result<()> {
    match stream {
        [PLAIN | PREDICTED, _, _, _, _, _, ..] | [MEMBER | ALIAS, _, _, _, _] => Ok(()),
        _ => Err(INVALID),
    }
}

impl Record<'_> {
    pub(in crate::cartridge) fn storage(&self) -> Storage {
        if self.prefix[0] != VERSION {
            return Storage::Independent;
        }
        match self.stream[0] {
            PLAIN => Storage::Group,
            PREDICTED => Storage::Predicted,
            MEMBER => Storage::Member,
            ALIAS => Storage::Alias,
            _ => unreachable!(),
        }
    }

    fn argument(&self) -> usize {
        word(&self.stream[1..]) as usize
    }

    fn offset(&self) -> usize {
        if self.storage() == Storage::Member {
            self.argument()
        } else {
            0
        }
    }

    pub(in crate::cartridge) fn alias(&self) -> Option<usize> {
        (self.storage() == Storage::Alias).then(|| self.argument())
    }

    fn transform(&self, source: &[u8], dest: &mut [u8], run: fn(&[u8], usize, &mut [u8])) {
        let v = self.vertices * self.stride;
        let end = self.packed_geometry_bytes();
        run(&source[..v], self.stride, &mut dest[..v]);
        run(&source[v..end], self.width, &mut dest[v..end]);
        dest[end..].copy_from_slice(&source[end..]);
    }
}

pub(in crate::cartridge) struct Group<'a> {
    pub parts: &'a [Part<'a>],
    pub scratch: usize,
    frame: codec::pixels::Frame<'a>,
}

impl<'a> Group<'a> {
    pub fn read(input: &'a [Part<'a>]) -> Result<Self> {
        let first = &input.first().ok_or(INVALID)?.record;
        match first.storage() {
            Storage::Independent => {
                let frame = codec::pixels::Frame::read(first.stream)?;
                if codec::expanded(frame.stream)? != first.expanded {
                    return Err(codec::INVALID);
                }
                return Ok(Self {
                    parts: &input[..1],
                    frame,
                    scratch: 0,
                });
            }
            Storage::Group | Storage::Predicted => (),
            _ => return Err(INVALID),
        }
        let n = first.argument();
        let parts = input.get(..n).filter(|s| !s.is_empty()).ok_or(INVALID)?;
        let mut remaining = LIMIT.checked_sub(first.expanded).ok_or(INVALID)?;
        let mut size = first.expanded;
        for (i, part) in parts.iter().enumerate().skip(1) {
            let r = &part.record;
            // The bound includes repeats. Each part must still be budgeted,
            // installed, widened and validated against the live model.
            remaining = remaining.checked_sub(r.expanded).ok_or(INVALID)?;
            match r.storage() {
                Storage::Member if r.id == first.id && r.offset() == size => size += r.expanded,
                Storage::Alias => {
                    let source = &parts[..i].get(r.argument()).ok_or(INVALID)?.record;
                    if source.storage() == Storage::Alias || source.prefix != r.prefix {
                        return Err(INVALID);
                    }
                }
                _ => return Err(INVALID),
            }
        }
        let frame = codec::pixels::Frame::read(&first.stream[CONTROL..])?;
        if codec::expanded(frame.stream)? != size {
            return Err(INVALID);
        }
        Ok(Self {
            parts,
            scratch: size,
            frame,
        })
    }

    // The caller reserves this exact expansion before inflation. Legacy
    // frames continue to go straight to the resident destination.
    pub fn inflate(&self) -> codec::Decoded<Vec<u8>> {
        let mut bytes = Vec::new();
        if self.scratch != 0 {
            bytes.try_reserve_exact(self.scratch)?;
            bytes.resize(self.scratch, 0);
            self.frame.decode(&mut bytes)?;
        }
        Ok(bytes)
    }

    pub fn expand(&self, index: usize, data: &[u8], out: &mut [u8]) -> codec::Decoded<()> {
        let r = &self.parts[index].record;
        if self.scratch == 0 {
            return self.frame.decode(out);
        }
        let start = self.parts[r.alias().unwrap_or(index)].record.offset();
        let bytes = &data[start..start + r.expanded];
        if self.parts[0].record.storage() == Storage::Predicted {
            r.transform(bytes, out, codec::delta::restore);
        } else {
            out.copy_from_slice(bytes);
        }
        Ok(())
    }
}

// Search within one named asset. A lower authoring threshold skips work
// on very small props. The reader needs neither this policy nor a search.
const MIN_STORED: usize = 2048;
const BATCH: usize = 1024;

#[derive(Debug, Default)]
pub(in crate::cartridge) struct Savings {
    pub groups: usize,
    pub predicted: usize,
    pub members: usize,
    pub aliases: usize,
    pub shared: usize,
    pub omitted: usize,
    pub saved: usize,
}

impl Savings {
    pub(in crate::cartridge) fn metadata(&self) -> usize {
        self.members * CONTROL
    }
}

fn original(bytes: &[u8]) -> Option<Record<'_>> {
    Record::parse(bytes.get(..bytes.len().checked_sub(CHECKSUM)?)?).ok()
}

pub(in crate::cartridge) fn optimize(mut sections: &mut [Vec<u8>], workspace: usize) -> Savings {
    let limit = LIMIT.min(workspace);
    let mut result = Savings::default();
    while !sections.is_empty() {
        // Cap bookkeeping as well as the uncompressed payload. A single
        // oversize mesh keeps its independent v12 frame.
        let mut size = 0;
        let mut n = 0;
        for section in sections.iter().take(BATCH) {
            let Some(r) = original(section) else { break };
            if r.expanded > limit - size {
                break;
            }
            size += r.expanded;
            n += 1;
        }
        let (rows, rest) = sections.split_at_mut(n.max(1));
        sections = rest;
        let before = rows.iter().map(Vec::len).sum::<usize>();
        if n > 0 && before >= MIN_STORED {
            let _ = try_group(rows, size, before, &mut result);
        }
    }
    result
}

fn try_group(rows: &mut [Vec<u8>], size: usize, before: usize, totals: &mut Savings) -> Option<()> {
    let mut plain = Vec::new();
    let mut predicted = Vec::new();
    plain.try_reserve_exact(size).ok()?;
    predicted.try_reserve_exact(size).ok()?;
    let mut trial = Vec::with_capacity(rows.len());
    let mut owners = std::collections::HashMap::new();
    let mut images = codec::pixels::Plan::default();
    let mut aliases = 0;
    let mut overhead = 0;
    for (i, bytes) in rows.iter().enumerate() {
        let r = original(bytes)?;
        let mut section = r.prefix.to_vec();
        section[0] = VERSION;
        // The full sealed v12 bytes are the lookup key. A hash match
        // alone is never enough and only input order assigns an owner.
        let owner = *owners.entry(bytes.as_slice()).or_insert(i);
        let (kind, value) = if owner != i {
            aliases += 1;
            (ALIAS, owner)
        } else {
            let from = plain.len();
            plain.resize(from + r.expanded, 0);
            codec::decode(r.stream, &mut plain[from..]).ok()?;
            let mut tail = &plain[from + r.packed_geometry_bytes()..];
            let (_, layers) =
                super::StaticMesh::appearance(r.prefix[2] & !super::COLOR, r.target, &mut tail)
                    .ok()?;
            if let Some(layers) = layers {
                layers.plan_images(plain.len() - tail.len(), &mut images);
            }
            predicted.resize(plain.len(), 0);
            r.transform(
                &plain[from..],
                &mut predicted[from..],
                codec::delta::predict,
            );
            if i == 0 {
                (PLAIN, rows.len())
            } else {
                (MEMBER, from)
            }
        };
        section.push(kind);
        section.extend((value as u32).to_le_bytes());
        overhead += section.len() + CHECKSUM;
        trial.push(section);
    }
    drop(owners);
    let mut frame = Vec::new();
    if rows.len() - aliases == 1 {
        frame.extend_from_slice(original(&rows[0])?.stream);
    } else {
        codec::encode(&mut frame, &[&plain]).ok()?;
    }
    let mut delta = Vec::new();
    codec::encode(&mut delta, &[&predicted]).ok()?;
    let use_delta = delta.len() < frame.len();
    if use_delta {
        frame = delta;
    }
    images.shrink(
        &mut frame,
        0,
        &[],
        if use_delta { &predicted } else { &plain },
    );
    let after = overhead + frame.len();
    if after >= before {
        return None;
    }
    let leader = &mut trial[0];
    if use_delta {
        let tag = leader.len() - CONTROL;
        leader[tag] = PREDICTED;
    }
    leader.extend_from_slice(&frame);
    let frame_len = frame.len();
    drop(frame);
    let mut prior = None;
    for section in &mut trial {
        let mut hash = Sha256::new();
        if let Some(seal) = prior {
            hash.update(seal);
        }
        let seal = hash.chain_update(&*section).finalize();
        section.extend_from_slice(&seal);
        prior = Some(seal);
    }
    // Check the actual wire records with the same reader used on install.
    // Reuse the two encoding buffers, including when checking aliases.
    let mut previous = &[][..];
    let parts: Vec<_> = trial
        .iter()
        .map(|v| Part::read(v, &mut previous, 0))
        .collect::<Result<_>>()
        .ok()?;
    let group = Group::read(&parts).ok()?;
    if group.parts.len() != rows.len() {
        return None;
    }
    let data = group.inflate().ok()?;
    for (i, bytes) in rows.iter().enumerate() {
        let old = original(bytes)?;
        let new = &parts[i].record;
        if new.prefix[1..] != old.prefix[1..] {
            return None;
        }
        plain.resize(old.expanded, 0);
        predicted.resize(old.expanded, 0);
        codec::decode(old.stream, &mut plain).ok()?;
        group.expand(i, &data, &mut predicted).ok()?;
        if plain != predicted {
            return None;
        }
    }
    totals.groups += 1;
    totals.members += rows.len();
    totals.predicted += usize::from(use_delta);
    totals.shared += frame_len;
    totals.saved += before - after;
    totals.aliases += aliases;
    totals.omitted += size - data.len();
    rows.swap_with_slice(&mut trial);
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cartridge::mesh::{self, compact};

    fn barrier(skinned: bool, float: bool) -> Vec<u8> {
        let (_, mut source) = compact::compact_fixture::fixture(skinned);
        // Keep corners ordered, including both sides of the mirrored seam.
        source["packing"] = serde_json::json!({"float":float});
        mesh::encode(
            "test",
            mesh::json(&source.to_string()).unwrap(),
            0,
            &mut Default::default(),
        )
        .unwrap()
        .0
    }

    fn installed(parts: &[Part<'_>]) -> Vec<Vec<u8>> {
        let mut result = Vec::new();
        let mut remaining = parts;
        while !remaining.is_empty() {
            let group = Group::read(remaining).unwrap();
            let data = group.inflate().unwrap();
            for (i, part) in group.parts.iter().enumerate() {
                let mut out = vec![0xee; part.record.resident];
                part.record
                    .install(&mut out, |dst| group.expand(i, &data, dst))
                    .unwrap();
                mesh::validate_geometry(&out, part.record.quantized()).unwrap();
                result.push(out);
            }
            remaining = &remaining[group.parts.len()..];
        }
        result
    }

    fn read(rows: &[Vec<u8>]) -> Result<Vec<Part<'_>>> {
        let mut previous = &[][..];
        rows.iter()
            .map(|v| Part::read(v, &mut previous, 0))
            .collect()
    }

    fn reseal(rows: &mut [Vec<u8>]) {
        let mut previous = Vec::new();
        for row in rows {
            let end = row.len() - CHECKSUM;
            let (data, seal) = row.split_at_mut(end);
            seal.copy_from_slice(
                &Sha256::new()
                    .chain_update(&previous)
                    .chain_update(data)
                    .finalize(),
            );
            previous = seal.to_vec();
        }
    }

    #[test]
    fn filter_only_direct_images_inside_shared_mesh_frame() {
        let mut bank = mesh::ImageBank::default();
        let mut rows = Vec::new();
        for i in 0..2u8 {
            let mut source = mesh::painted_triangle([4, 2, 5]);
            let images = source.surface.as_mut().unwrap().images.as_mut().unwrap();
            images.layer_sizes = vec![[129, 168], [1, 1], [1, 1]];
            images.layers[0] = (0..129 * 168u32)
                .map(|n| {
                    let g = (n / 129 + n % 129) as u8;
                    [
                        g.wrapping_add(i),
                        g,
                        g.wrapping_add(10),
                        if n % 13 == 0 { 0 } else { 255 },
                    ]
                })
                .collect::<Vec<_>>()
                .into();
            rows.push(
                mesh::encode("car", source, usize::from(i), &mut bank)
                    .unwrap()
                    .0,
            );
        }
        rows.push(rows[0].clone());
        let expected = installed(&read(&rows).unwrap());
        let result = optimize(&mut rows, LIMIT);
        assert_eq!(result.aliases, 1);
        assert_eq!(result.predicted, 0);
        let parts = read(&rows).unwrap();
        let group = Group::read(&parts).unwrap();
        assert_eq!(group.parts.len(), 3);
        assert!(parts[0].record.stream[CONTROL..].starts_with(b"AXP1"));
        assert_eq!(installed(&parts), expected);
    }

    #[test]
    fn group_restores_ordered_seams_skin_and_float_rows() {
        let part = barrier(false, false);
        let mut rows = vec![
            part.clone(),
            barrier(true, true),
            barrier(true, false),
            part.clone(),
            barrier(false, true),
            part,
        ];
        let original = installed(&read(&rows).unwrap());
        let total = |v: &[Vec<u8>]| v.iter().map(Vec::len).sum::<usize>();
        let before = total(&rows);
        let savings = optimize(&mut rows, LIMIT);
        assert_eq!((savings.groups, savings.aliases), (1, 2));
        assert!(savings.saved > 0);
        assert_eq!(total(&rows) + savings.saved, before);
        assert_eq!(installed(&read(&rows).unwrap()), original);
        rows.swap(1, 2);
        assert!(matches!(read(&rows), Err("mesh checksum mismatch")));
        rows.swap(1, 2);
        let bad = |i: usize, value: u32| {
            let mut trial = rows.clone();
            let row = &mut trial[i];
            let end = row.len() - CHECKSUM;
            row[end - 4..end].copy_from_slice(&value.to_le_bytes());
            // Recompute valid seals. These must fail directory checks too.
            reseal(&mut trial);
            assert!(Group::read(&read(&trial).unwrap()).is_err());
        };
        bad(1, 0); // overlapped direct body
        bad(3, 1); // different stride and skin
        bad(3, 5); // forward
        bad(5, 3); // alias chain
        let parts = read(&rows).unwrap();
        assert!(Group::read(&parts[..5]).is_err());
        assert_eq!(installed(&parts), original);
    }

    #[test]
    fn grouped_wide_indices_and_scratch_boundary() {
        // 65,537 positions, preserving the high word of a u32 index and
        // the supplied triangle order. Fill lanes across signed wraps.
        let n = 65537u32;
        let mut header = vec![1, 0, 12, 0];
        header.extend(n.to_le_bytes());
        header.extend((n - 2).checked_mul(3).unwrap().to_le_bytes());
        header.extend([0; 12]);
        header.extend([1f32; 3].into_iter().flat_map(f32::to_le_bytes));
        header.extend([1, b'm']);
        let mut geometry = Vec::new();
        for i in 0..n {
            geometry.extend((i as u16).to_le_bytes());
            geometry.extend((i.wrapping_mul(257) as u16).to_le_bytes());
            geometry.extend((i.wrapping_mul(32768) as u16).to_le_bytes());
        }
        for i in 1..n - 1 {
            geometry.extend([0, i + 1, i].into_iter().flat_map(u32::to_le_bytes));
        }
        let row = compact::compress(&header, 6, false, &geometry, &[], &[], None).unwrap();
        let mut rows = vec![row; 7];
        // Even a very small compressed frame must fit beside the live
        // directory for the rest of the cartridge.
        let original = rows.clone();
        let room = crate::cartridge::reader::group_workspace(90_000);
        assert!(room > 0 && room < geometry.len());
        assert_eq!(optimize(&mut rows, room).groups, 0);
        assert!(rows == original);
        let saved = optimize(&mut rows, crate::cartridge::reader::group_workspace(7));
        assert_eq!((saved.groups, saved.predicted, saved.aliases), (1, 1, 6));
        let parts = read(&rows).unwrap();
        {
            let group = Group::read(&parts).unwrap();
            assert_eq!(group.scratch, geometry.len());
            let frame = group.inflate().unwrap();
            let mut dst = vec![0; geometry.len()];
            group.expand(6, &frame, &mut dst).unwrap();
            assert!(geometry == dst);
        }
        // A small physical frame cannot hide an unbounded sum of aliases.
        let mut over = rows;
        let at = header.len() + 4;
        let count = (LIMIT / geometry.len() + 1) as u32;
        over[0][at + 1..at + 5].copy_from_slice(&count.to_le_bytes());
        let repeated = over[1].clone();
        over.resize(count as usize, repeated);
        reseal(&mut over);
        assert!(Group::read(&read(&over).unwrap()).is_err());
    }
}
