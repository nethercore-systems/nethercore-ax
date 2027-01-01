use super::{Diagnostic, document::Work};
use crate::cartridge::{
    budget::{Budgets, Pool},
    codec, tracker,
};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fmt, path::Path};

pub(super) type Inputs = BTreeMap<String, String>;

pub(super) fn load(
    root: &Path,
    id: &str,
    name: &str,
    limit: usize,
    work: Work,
) -> Result<(Vec<u8>, &'static str), Diagnostic> {
    let error = |why: &str| Diagnostic::at("trackers", id, name, why);
    let bytes = super::read_sized(root, name, 0..=limit, work, |_| {
        let mut e = error("module exceeds input allowance; reduce embedded samples");
        e.code = "limit";
        e
    })
    .map_err(|e| {
        if e.code == "limit" {
            e
        } else {
            error(&e.detail)
        }
    })?;
    let format = tracker::validate(&bytes).map_err(error)?;
    Ok((bytes, format))
}

#[derive(Debug, Default)]
pub struct TrackerReport {
    pub assets: Vec<Module>,
    /// Full bank with ordinary independent frames, including the checksum.
    pub independent: usize,
    // These slot headers sit inside the frame. Count them in pre-Zstd bytes.
    pub(super) grouped_headers: usize,
    pub stored: usize,
    pub resident: usize,
}

#[derive(Debug)]
pub struct Module {
    pub id: String,
    pub name: String,
    pub format: &'static str,
    pub original: usize,
    pub compiled: usize,
    pub stored: usize,
    pub alias: Option<String>,
    /// First module charged for our frame. This module still owns its bytes.
    pub frame_source: Option<String>,
}

impl fmt::Display for TrackerReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (mut original, mut compiled, mut streams) = (0, 0, 0);
        let mut payloads = BTreeMap::new();
        for m in &self.assets {
            // Tracker payloads are the unmodified source module, including for aliases.
            let size = m.alias.as_ref().map_or(m.compiled, |id| payloads[id]);
            payloads.insert(&m.id, size);
            write!(
                f,
                "tracker {} id={} format={} source_bytes={size} compiled_bytes={size} original={} compiled={} stored={}",
                m.name, m.id, m.format, m.original, m.compiled, m.stored
            )?;
            if let Some(id) = &m.alias {
                write!(f, " alias={id}")?;
            }
            if let Some(id) = &m.frame_source {
                write!(f, " frame_source={id}")?;
            }
            writeln!(f)?;
            original += m.original;
            compiled += m.compiled;
            streams += m.stored;
        }
        if self.stored != 0 {
            writeln!(
                f,
                "trackers original={original} compiled={compiled} stored={} metadata={} resident={}",
                self.stored,
                self.stored - streams,
                self.resident
            )?;
            if self.independent > self.stored {
                writeln!(
                    f,
                    "tracker frames independent={} saved={}",
                    self.independent,
                    self.independent - self.stored
                )?;
            }
        }
        Ok(())
    }
}

pub(super) fn pack(
    root: &Path,
    inputs: Inputs,
    limit: usize,
    bytes: &mut Vec<u8>,
) -> Result<TrackerReport, String> {
    let mut report = TrackerReport::default();
    if inputs.is_empty() {
        return Ok(report);
    }
    let budgets = Budgets::new(0);
    let mut unique = BTreeMap::<Vec<u8>, (u8, String, _)>::new();
    let mut sources = BTreeMap::<String, (u8, String, &'static str)>::new();
    let start = bytes.len();
    bytes.extend([0; 4]);
    bytes.push(inputs.len() as u8);
    for (id, name) in inputs {
        bytes.push(id.len() as u8);
        bytes.extend(id.as_bytes());
        let (mut original, mut compiled) = (0, 0);
        let (index, owner, format) = if let Some(row) = sources.get(&name) {
            row.clone()
        } else {
            let (data, format) =
                load(root, &id, &name, limit, Work::default()).map_err(|e| e.detail)?;
            original = data.len();
            let row = if let Some((index, owner, _)) = unique.get(&data) {
                (*index, owner.clone(), format)
            } else {
                let guard = budgets
                    .reserve(Pool::Resident, original)
                    .map_err(|_| format!("{id}: module residency exceeded; reduce samples"))?;
                let index = unique.len() as u8;
                compiled = original;
                unique.insert(data, (index, id.clone(), guard));
                (index, id.clone(), format)
            };
            sources.insert(name.clone(), row.clone());
            row
        };
        bytes.push(index);
        report.assets.push(Module {
            id,
            name,
            format,
            original,
            compiled,
            stored: 0,
            frame_source: None,
            alias: (compiled == 0).then_some(owner),
        });
    }
    report.resident = bytes.len() - start - 4
        + unique.len() * tracker::HEADER
        + budgets.usage(Pool::Resident).live;
    report.independent = bytes.len() - start - 4 + 32;
    let mut songs = vec![&[][..]; unique.len()];
    for (data, (index, _, _)) in &unique {
        songs[usize::from(*index)] = data;
    }
    frames(&songs, &mut report, bytes)?;
    bytes.extend(Sha256::digest(&bytes[start + 4..]));
    report.stored = bytes.len() - start - 4;
    bytes[start..start + 4].copy_from_slice(&(report.stored as u32).to_le_bytes());
    Ok(report)
}

// The winning record includes its length words and every layout byte.
// On a tie or a failed optional check, the previous choice survives.
struct Record {
    bytes: Vec<u8>,
    stored: usize,
    grouped_headers: usize,
}

fn trial(songs: &[&[u8]], predicted: bool, before: usize) -> Option<Record> {
    const PREFIX: usize = 8 + 6;
    let limit = before
        .checked_sub(PREFIX + 1)?
        .min(crate::cartridge::MAX_PACKAGED_BYTES);
    let total = songs.iter().map(|s| tracker::HEADER + s.len()).sum();
    if total > tracker::GROUP_LIMIT {
        return None;
    }
    let mut buffer = Vec::new();
    buffer.try_reserve_exact(total).ok()?;
    for song in songs {
        buffer.extend((song.len() as u32).to_le_bytes());
        buffer.extend([0; 5]);
        if predicted {
            for band in song.chunks(tracker::BAND) {
                let even = band.len() & !1;
                let start = buffer.len();
                buffer.resize(start + even, 0);
                codec::delta::predict(&band[..even], 2, &mut buffer[start..]);
                buffer.extend_from_slice(&band[even..]);
            }
        } else {
            buffer.extend_from_slice(song);
        }
    }
    let frame = codec::bounded(&[&buffer], limit, false).ok()??;
    let stored = frame.len();
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(PREFIX + stored).ok()?;
    bytes.extend([0; 4]);
    bytes.extend(((stored + 6) as u32).to_le_bytes());
    bytes.extend(tracker::GROUP);
    bytes.extend([u8::try_from(songs.len()).ok()?, u8::from(predicted)]);
    bytes.extend(frame);
    let group = tracker::Group::read(&bytes[8..]).ok()?;
    if group.count != songs.len() {
        return None;
    }
    group.decode(&mut buffer).ok()?;
    let mut tail = buffer.as_slice();
    for song in songs {
        let header = tail.split_off(..tracker::HEADER)?;
        if header[..4] != (song.len() as u32).to_le_bytes()
            || tail.split_off(..song.len())? != *song
        {
            return None;
        }
    }
    if !tail.is_empty() {
        return None;
    }
    Some(Record {
        bytes,
        stored,
        grouped_headers: songs.len() * tracker::HEADER,
    })
}

fn frames(
    mut songs: &[&[u8]],
    report: &mut TrackerReport,
    bytes: &mut Vec<u8>,
) -> Result<(), &'static str> {
    let mut owners = report.assets.iter_mut().filter(|m| m.alias.is_none());
    while !songs.is_empty() {
        let mut size = 0;
        let mut count = 0;
        for s in songs {
            let len = tracker::HEADER + s.len();
            if len > tracker::GROUP_LIMIT - size {
                break;
            }
            size += len;
            count += 1;
        }
        // A larger single module keeps its existing independent stream.
        let batch = songs.split_off(..count.max(1)).unwrap();
        let mut independent = Vec::with_capacity(batch.len());
        let mut before = 0;
        for song in batch {
            let mut raw = vec![0; 8];
            codec::encode(&mut raw, &[song])?;
            let stored = raw.len() - 8;
            raw[..4].copy_from_slice(&(song.len() as u32).to_le_bytes());
            raw[4..8].copy_from_slice(&(stored as u32).to_le_bytes());
            report.independent += raw.len();
            let filtered = if count != 0 && stored >= 2048 {
                trial(&[song], true, raw.len())
            } else {
                None
            };
            let record = filtered.unwrap_or(Record {
                bytes: raw,
                stored,
                grouped_headers: 0,
            });
            before += record.bytes.len();
            independent.push(record);
        }
        let mut best = None;
        if count > 1 && before >= 2048 {
            for predicted in [false, true] {
                if let Some(record) = trial(batch, predicted, before) {
                    before = record.bytes.len();
                    best = Some(record);
                }
            }
        }
        if let Some(record) = best {
            let first = owners.next().unwrap();
            first.stored = record.stored;
            for follower in owners.by_ref().take(count - 1) {
                follower.frame_source = Some(first.id.clone());
            }
            report.grouped_headers += record.grouped_headers;
            bytes.extend(record.bytes);
        } else {
            for record in independent {
                report.grouped_headers += record.grouped_headers;
                owners.next().unwrap().stored = record.stored;
                bytes.extend(record.bytes);
            }
        }
    }
    Ok(())
}
