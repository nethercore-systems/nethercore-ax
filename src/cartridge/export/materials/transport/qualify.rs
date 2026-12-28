//! One project-local receipt covers the exact set that will run at launch.
//! It cannot grant a capability or replace runtime checking.
use super::{Hash, Job, Packed, Selected, SourceLimits, generation, limited_input};
use crate::cartridge::{
    budget::{Budgets, Pool},
    export::{Diagnostic, document::Inputs, encode_manifest, publication, read_sized},
};
use sha2::{Digest, Sha256};
use std::{
    path::Path,
    time::{Duration, Instant},
};

const FILE: &str = "ax.textureproof";
const MAGIC: &[u8; 4] = b"AXQ1";
const STALE: &str = "Missing, damaged or stale ax.textureproof.";
const LIMITS: (u32, usize) = (generation::LAUNCH.work, generation::LAUNCH_TEMPORARY);

/// The slowest pass is advice for authors, never part of the receipt.
#[derive(Debug, Default)]
pub struct Qualification {
    pub jobs: usize,
    pub work: u32,
    pub temporary: usize,
    pub slowest: Duration,
}

/// Run only bound load-time Texture programs in a disposable authoring host.
/// No Game, Editor tool, bake or project edit is part of this operation.
pub fn qualify(project: &Path, limits: impl Into<SourceLimits>) -> Result<Qualification, String> {
    let limits = limits.into().bounded();
    let root = project
        .canonicalize()
        .map_err(|e| format!("Cannot open project: {e}"))?;
    let output = root.join(FILE);
    let replace = output.try_exists().map_err(|e| e.to_string())?;
    let mut linked = Vec::new();
    let (selected, inputs) = Inputs::record(&root, None, || {
        let config = limited_input(&root, "ax.toml", limits.input_bytes).map_err(|e| e.detail)?;
        let data = encode_manifest(&config).map_err(|e| e.detail)?;
        let selected = data
            .materials
            .select(&root, &config, limits, |s| linked.push(s))?;
        if replace && !selected.jobs.is_empty() {
            // Observe the previous proof too. Do not replace an unrelated
            // file, or overwrite a concurrent edit after the runs.
            let occupied = || format!("Move the existing {FILE} before qualifying.");
            let old = read_sized(
                &root,
                FILE,
                4..=limits.input_bytes,
                Default::default(),
                |_| Diagnostic::new("io", occupied()),
            )
            .map_err(|e| e.detail)?;
            if !old.starts_with(MAGIC) {
                return Err(occupied());
            }
        }
        Ok(selected)
    })?;
    if selected.jobs.is_empty() {
        return Ok(Qualification::default());
    }
    let (report, proof) = selected.measure(&linked)?;
    // Admit the exact serialized set, including the static grant checks
    // used by a moved cartridge, before publishing any evidence.
    selected.accept(&proof, LIMITS)?;
    publication::replace(
        &output,
        &proof,
        replace,
        |e| e,
        || inputs.verify(&root, limits),
    )?;
    Ok(report)
}

impl Selected {
    // The directory determines the expected length and slot order. The seal
    // covers the ordered identity of each distinct job, never alias names.
    fn seal(&self, body: &[u8]) -> Hash {
        let mut h = Sha256::new()
            .chain_update(generation::QUALIFICATION)
            .chain_update((self.jobs.len() as u64).to_le_bytes());
        for key in self.jobs.keys() {
            h.update(key);
        }
        h.chain_update(body).finalize().into()
    }

    fn length(&self) -> usize {
        let planes: usize = self
            .jobs
            .values()
            .map(|job| job.row[8].count_ones() as usize)
            .sum();
        // AXQ1, measured work and peak reservation, per-plane hashes, seal.
        12 + 32 * (planes + 1)
    }

    fn measure(&self, linked: &[String]) -> Result<(Qualification, Vec<u8>), String> {
        let jobs = self
            .jobs
            .values()
            .map(|c| {
                c.call
                    .job(&c.row, &self.roots, linked[c.call.root as usize].as_str())
            })
            .collect::<Result<Vec<_>, _>>()?;
        let records: Vec<_> = jobs.iter().map(Job::record).collect();
        let run = || {
            let pools = Budgets::new(generation::LAUNCH_TEMPORARY);
            let start = Instant::now();
            let (batch, work) =
                generation::launch(&pools, &records, Default::default()).map_err(|e| {
                    let key = records[e.record].identity;
                    let (id, _) = self.names.iter().find(|(_, k)| **k == key).unwrap();
                    e.describe(id)
                })?;
            Ok::<_, String>((
                batch,
                work,
                pools.usage(Pool::Temporary).peak,
                start.elapsed(),
            ))
        };
        let (first, work, a, first_time) = run()?;
        let (second, repeated, b, second_time) = run()?;
        if work != repeated {
            return Err(
                "Texture work changed between fresh runs. Check inputs or bake explicitly.".into(),
            );
        }
        let temporary = a.max(b);
        let mut proof = Vec::with_capacity(self.length());
        proof.extend(MAGIC);
        proof.extend(work.to_le_bytes());
        proof.extend((temporary as u32).to_le_bytes());
        for (index, job) in jobs.iter().enumerate() {
            for &slot in &job.layers {
                let bytes = first.layer(index, slot).ok_or("missing texture output")?;
                if Some(bytes) != second.layer(index, slot) {
                    return Err(format!(
                        "Texture job {} changed its {} layer between fresh runs. Check the recipe or bake explicitly.",
                        index + 1,
                        slot.name()
                    ));
                }
                proof.extend(Sha256::digest(bytes));
            }
        }
        proof.extend(self.seal(&proof));
        Ok((
            Qualification {
                jobs: jobs.len(),
                work,
                temporary,
                slowest: first_time.max(second_time),
            },
            proof,
        ))
    }

    pub(super) fn verified(self, project: &Path, limits: SourceLimits) -> Result<Packed, String> {
        let length = self.length();
        if length > limits.input_bytes {
            return Err("Insufficient host space for ax.textureproof.".into());
        }
        let proof = read_sized(project, FILE, length..=length, Default::default(), |_| {
            Diagnostic::new("invalid", STALE)
        })
        .map_err(|e| e.detail)?;
        self.accept(&proof, LIMITS)
    }

    pub(super) fn accept(
        mut self,
        proof: &[u8],
        (max_work, max_temporary): (u32, usize),
    ) -> Result<Packed, String> {
        if proof.len() != self.length() || !proof.starts_with(MAGIC) {
            return Err(STALE.into());
        }
        let (body, seal) = proof.split_last_chunk::<32>().unwrap();
        if self.seal(body) != *seal {
            return Err(STALE.into());
        }
        let work = u32::from_le_bytes(body[4..8].try_into().unwrap());
        let temporary = u32::from_le_bytes(body[8..12].try_into().unwrap()) as usize;
        if !(1..=max_work).contains(&work)
            || !(generation::LAUNCH.heap..=max_temporary).contains(&temporary)
        {
            return Err("Texture qualification exceeds the launch allowance.".into());
        }
        let mut planes = body[12..].as_chunks::<32>().0.iter();
        for job in self.jobs.values_mut() {
            let n = job.row[8].count_ones() as usize;
            job.call.expected.extend(planes.by_ref().take(n));
        }
        self.pack()
    }
}
