use super::{Diagnostic, read_bytes, valid_id};
use crate::cartridge::{
    budget::{Budgets, Pool, RESIDENT_LIMIT},
    tracker,
};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fmt, path::Path};

pub(super) type Inputs = BTreeMap<String, String>;

pub(super) fn filename(name: &str, extensions: &[&str]) -> bool {
    let Some((stem, suffix)) = name.split_once('.') else {
        return false;
    };
    extensions.contains(&suffix) && self::stem(stem)
}

pub(super) fn stem(stem: &str) -> bool {
    valid_id(stem)
        && !matches!(stem, "con" | "prn" | "aux" | "nul")
        && !matches!(
            stem.as_bytes(),
            [b'c', b'o', b'm', b'0'..=b'9'] | [b'l', b'p', b't', b'0'..=b'9']
        )
}

pub(super) fn load(
    root: &Path,
    id: &str,
    name: &str,
    limit: usize,
) -> Result<(Vec<u8>, &'static str), Diagnostic> {
    let error = |why: &str| Diagnostic::at("trackers", id, name, why);
    let limit = limit.min(RESIDENT_LIMIT);
    let bytes = read_bytes(root, name, limit).map_err(|e| error(&e.detail))?;
    if bytes.len() > limit {
        let mut e = error("module exceeds input allowance; reduce embedded samples");
        e.code = "limit";
        return Err(e);
    }
    let format = tracker::validate(&bytes).map_err(error)?;
    Ok((bytes, format))
}

#[derive(Debug, Default)]
pub struct TrackerReport {
    pub assets: Vec<Module>,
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
    let mut streams = Vec::new();
    let start = bytes.len();
    bytes.extend([0; 4]);
    bytes.push(inputs.len() as u8);
    for (id, name) in inputs {
        bytes.push(id.len() as u8);
        bytes.extend(id.as_bytes());
        let (mut original, mut compiled, mut stored) = (0, 0, 0);
        let (index, owner, format) = if let Some(row) = sources.get(&name) {
            row.clone()
        } else {
            let (data, format) = load(root, &id, &name, limit).map_err(|e| e.detail)?;
            original = data.len();
            let row = if let Some((index, owner, _)) = unique.get(&data) {
                (*index, owner.clone(), format)
            } else {
                let guard = budgets
                    .reserve(Pool::Resident, original)
                    .map_err(|_| format!("{id}: module residency exceeded; reduce samples"))?;
                let index = unique.len() as u8;
                let compressed = miniz_oxide::deflate::compress_to_vec_zlib(&data, 1);
                compiled = original;
                stored = compressed.len();
                streams.extend((original as u32).to_le_bytes());
                streams.extend((stored as u32).to_le_bytes());
                streams.extend(compressed);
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
            stored,
            alias: (compiled == 0).then_some(owner),
        });
    }
    report.resident =
        bytes.len() - start - 4 + unique.len() * 4 + budgets.usage(Pool::Resident).live;
    bytes.extend(streams);
    bytes.extend(Sha256::digest(&bytes[start + 4..]));
    report.stored = bytes.len() - start - 4;
    bytes[start..start + 4].copy_from_slice(&(report.stored as u32).to_le_bytes());
    Ok(report)
}
