//! Effect directory and per-ID receipts. Aliases point at their first owner,
//! so a different loop neither re-encodes nor retains a second sample.
use super::{Input, MEMORY, wav::Wave};
use crate::cartridge::{budget::RESIDENT_BYTES, codec, qoa, samples};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fmt, io::Write};

#[derive(Debug, Default)]
pub struct SampleReport {
    pub assets: Vec<SampleCost>,
    pub stored: usize,
    pub resident: usize,
    pub decode_work_bytes: usize,
    pub pcm_bytes: usize,
    pub(in crate::cartridge::export) payload_bytes: usize,
}

#[derive(Debug)]
pub struct SampleCost {
    pub id: String,
    pub name: String,
    pub original: usize,
    pub source_bytes: usize,
    pub stored: usize,
    pub compiled: usize,
    pub pcm_bytes: usize,
    pub alias: Option<String>,
    format: qoa::Format,
}

impl fmt::Display for SampleReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.assets.is_empty() {
            return Ok(());
        }
        let mut original = 0;
        let mut compiled = 0;
        let mut largest = None;
        for a in &self.assets {
            original += a.original;
            compiled += a.compiled;
            let spec = a.format;
            write!(
                f,
                "qoa {} id={} rate={} channels={} frames={} source_bytes={} compiled_bytes={} original={} compiled={} stored={} pcm16={}",
                a.name,
                a.id,
                spec.rate,
                spec.channels,
                spec.frames,
                a.source_bytes,
                spec.encoded_len(),
                a.original,
                a.compiled,
                a.stored,
                a.pcm_bytes
            )?;
            if let Some(alias) = &a.alias {
                write!(f, " alias={alias}")?;
            }
            if a.pcm_bytes > 0
                && largest.is_none_or(|prev: &SampleCost| a.pcm_bytes > prev.pcm_bytes)
            {
                largest = Some(a);
            }
            writeln!(f)?;
        }
        writeln!(
            f,
            "samples original={original} compiled={compiled} metadata={} stored={} pcm16={} resident={} admission_scratch={}",
            self.stored - self.payload_bytes,
            self.stored,
            self.pcm_bytes,
            self.resident,
            samples::SCRATCH
        )?;
        if self.decode_work_bytes > 0 {
            writeln!(f, "source_decode_pcm16_bound={}", self.decode_work_bytes)?;
        }
        if let Some(a) = largest.filter(|a| a.pcm_bytes >= 1 << 20) {
            writeln!(
                f,
                "{} uses {} decoded bytes. For long ambience use [streams], or reduce sample_rate or choose mono.",
                a.id, a.pcm_bytes
            )?;
        }
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct Effects<'a> {
    recipes: BTreeMap<(&'a str, u32, u8), usize>,
    unique: BTreeMap<[u8; 32], usize>,
    pub report: SampleReport,
}

impl<'a> Effects<'a> {
    pub fn write(
        &mut self,
        input: &'a Input,
        id: &str,
        wave: &mut Wave,
        source: (usize, usize),
        output: Option<(&mut Vec<u8>, usize)>,
    ) -> Result<Option<[u8; 32]>, &'static str> {
        let super::Target::Sample(rate) = input.target else {
            unreachable!()
        };
        let mut digest = None;
        let spec = wave.format(rate, input.mono.unwrap_or(false))?;
        if input.range.end > spec.frames {
            return Err("loop exceeds output sample duration");
        }
        let Some((v, available)) = output else {
            return Ok(None);
        };
        let key = (input.name.as_str(), spec.rate, spec.channels);
        let index = self.report.assets.len();
        let row = 1 + id.len() + 4 + 8;
        if row > available {
            return Err(MEMORY);
        }
        let at = v.len();
        v.try_reserve(row).map_err(|_| MEMORY)?;
        v.push(id.len() as u8);
        v.extend(id.as_bytes());
        let owner_at = v.len();
        v.extend([0; 4]);
        v.extend(input.range.start.to_le_bytes());
        v.extend(input.range.end.to_le_bytes());
        let mut compiled = 0;
        let mut pcm_bytes = 0;
        let owner = if let Some(&owner) = self.recipes.get(&key) {
            owner
        } else {
            if spec.pcm_len() > RESIDENT_BYTES / 2 {
                return Err(
                    "sample exceeds decoded resident budget. Use [streams], reduce sample_rate or choose mono",
                );
            }
            if row + 4 + zstd::zstd_safe::compress_bound(spec.encoded_len()) > available {
                return Err(MEMORY);
            }
            let size_at = v.len();
            v.extend([0; 4]);
            let mut sink = codec::encoder(v, spec.encoded_len())?;
            let mut hash = Sha256::new();
            wave.sample(spec, |frame| {
                hash.update(frame);
                sink.write_all(frame).map_err(|_| codec::ENCODE)
            })?;
            sink.finish().map_err(|_| codec::ENCODE)?;
            digest = wave.finish()?;
            let owner = *self.unique.entry(hash.finalize().into()).or_insert(index);
            self.recipes.insert(key, owner);
            if owner == index {
                let size = v.len() - size_at - 4;
                v[size_at..size_at + 4].copy_from_slice(&(size as u32).to_le_bytes());
                self.report.payload_bytes += size;
                compiled = spec.encoded_len();
                pcm_bytes = spec.pcm_len() * 2;
                self.report.pcm_bytes += pcm_bytes;
            } else {
                v.truncate(size_at);
            }
            owner
        };
        v[owner_at..owner_at + 4].copy_from_slice(&(owner as u32).to_le_bytes());
        self.report.assets.push(SampleCost {
            id: id.to_owned(),
            name: input.name.clone(),
            format: spec,
            original: source.0,
            source_bytes: source.1,
            alias: (owner != index).then(|| self.report.assets[owner].id.clone()),
            stored: v.len() - at,
            compiled,
            pcm_bytes,
        });
        Ok(digest)
    }
}
