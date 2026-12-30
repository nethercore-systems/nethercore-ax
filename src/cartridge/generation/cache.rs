//! Optional private CPU output reuse for one local selection. A cartridge
//! never supplies paths, a cache key, executable bytes or a trusted debit.
mod files;
#[cfg(test)]
mod tests;

use super::{Batch, Entry, Layer, Load, Pool, QUALIFICATION, Slot, Source};
use crate::cartridge::codec;
use files::Files;
use hmac::Mac;
use sha2::{Digest, Sha256};
use std::{
    io::{self, ErrorKind, Read, Write},
    path::{Path, PathBuf},
};

type Hash = [u8; 32];
// Desktop retention and I/O policy. Never an admission limit.
const JOBS: usize = 32;
const MIN_WORK: u32 = 100_000;
const ENTRY: usize = 8 << 20;
const WRITES: usize = 16 << 20;
const READS: usize = 64 << 20;
const HEADER: usize = 32 + 4; // local tag, post-reservation work, then one frame
// Single-threaded level 1 encoder, 2 MiB window, LDM tables and I/O buffers.
const ENCODER: usize = 16 << 20;

struct Job<'a> {
    id: Hash,
    expected: &'a [Hash],
    verified: bool,
    // Nonzero only on a successful fresh execution.
    store: u32,
}

pub(super) enum Lookup<'a> {
    Hit(u32),
    Miss(&'a mut u32),
    Skip,
}

/// A trusted host opts in with its private profile and running image.
/// Only the ordinary reader can populate or consume entries.
pub struct TextureCache {
    files: Files,
    player: Hash,
}

pub(in crate::cartridge) struct Plan<'a> {
    files: Files,
    jobs: [Option<Job<'a>>; JOBS],
    remaining: usize,
}

impl TextureCache {
    pub fn open(
        directory: PathBuf,
        key: &Path,
        player: Hash,
        guard: fn(&Path) -> io::Result<()>,
    ) -> io::Result<Self> {
        Ok(Self {
            files: Files::open(directory, key, guard)?,
            player,
        })
    }

    // The compiler already verified closure, schema, effective parameters,
    // seed, dimensions and slot mask in identity. Program ordinals and the
    // enclosing ROM may change independently when a different finish changes.
    pub(in crate::cartridge) fn plan<'a>(
        self,
        records: &[Entry<'_, Source<'_>>],
        expected: impl Iterator<Item = &'a [Hash]>,
    ) -> Plan<'a> {
        let mut jobs = [const { None }; JOBS];
        for (job, (record, planes)) in jobs.iter_mut().zip(records.iter().zip(expected)) {
            let Source::Compiled {
                length,
                wrapper,
                guest,
                ..
            } = record.recipe.source
            else {
                continue;
            };
            let mut h = Sha256::new()
                .chain_update(b"AX Texture output 1")
                .chain_update(self.player)
                .chain_update(QUALIFICATION)
                .chain_update(record.identity)
                .chain_update(length.to_le_bytes())
                .chain_update(Sha256::digest(wrapper))
                .chain_update(Sha256::digest(guest));
            for digest in planes {
                h.update(digest);
            }
            *job = Some(Job {
                id: h.finalize().into(),
                expected: planes,
                verified: false,
                store: 0,
            });
        }
        Plan {
            files: self.files,
            jobs,
            remaining: READS,
        }
    }
}

impl Plan<'_> {
    pub(in crate::cartridge) fn verified(&self, i: usize) -> bool {
        self.jobs
            .get(i)
            .and_then(Option::as_ref)
            .is_some_and(|job| job.verified)
    }

    pub(super) fn lookup(
        &mut self,
        load: &Load<'_>,
        size: [u32; 2],
        slots: &[Slot],
        bytes: usize,
        images: &mut Vec<Layer>,
    ) -> Lookup<'_> {
        let Some(Some(job)) = self.jobs.get_mut(load.current) else {
            return Lookup::Skip;
        };
        let start = images.len();
        let result: io::Result<u32> = (|| {
            let lock = self.files.lock()?;
            let (mut file, len) = self.files.entry(&job.id)?;
            if !(HEADER..=ENTRY).contains(&len) {
                return Err(ErrorKind::InvalidData.into());
            }
            self.remaining = self
                .remaining
                .checked_sub(len)
                .ok_or(ErrorKind::QuotaExceeded)?;
            let _scratch = load
                .reserve("cache", Pool::Temporary, len + codec::STREAM_SCRATCH)
                .map_err(|_| ErrorKind::OutOfMemory)?;
            let mut data = buffer(len)?;
            file.read_exact(&mut data)?;
            drop(file);
            drop(lock);
            let (tag, signed) = data.split_at(32);
            self.files
                .mac(&job.id, signed)
                .verify_slice(tag)
                .map_err(|_| ErrorKind::InvalidData)?;
            let work = u32::from_le_bytes(signed[..4].try_into().unwrap());
            if work < MIN_WORK || work > load.meter.remaining() {
                // Run normally to preserve the exact refusal and contributor.
                return Err(ErrorKind::QuotaExceeded.into());
            }
            let frame = &signed[4..];
            if codec::expanded(frame) != Ok(bytes * slots.len()) {
                return Err(ErrorKind::InvalidData.into());
            }
            let mut reader = codec::stream(frame).map_err(|_| ErrorKind::InvalidData)?;
            for &slot in slots {
                let mut plane = buffer(bytes)?;
                reader.read_exact(&mut plane)?;
                images.push(Layer {
                    slot,
                    size,
                    bytes: plane,
                });
            }
            if reader.read(&mut [0])? != 0
                || slots.len() != job.expected.len()
                || super::mismatch(&images[start..], job.expected).is_some()
            {
                return Err(ErrorKind::InvalidData.into());
            }
            // Even an intact frame must match every declared output before
            // it can replace computation or spend any work.
            job.verified = true;
            Ok(work)
        })();
        match result {
            Ok(work) => Lookup::Hit(work),
            Err(e) => {
                images.truncate(start);
                match e.kind() {
                    ErrorKind::NotFound | ErrorKind::InvalidData | ErrorKind::UnexpectedEof => {
                        Lookup::Miss(&mut job.store)
                    }
                    _ => Lookup::Skip,
                }
            }
        }
    }

    pub(in crate::cartridge) fn store(self, load: &Load<'_>, batch: &Batch) {
        let mut pending = self
            .jobs
            .iter()
            .enumerate()
            .filter_map(|(i, j)| {
                j.as_ref()
                    .filter(|j| j.store >= MIN_WORK)
                    .map(|job| (i, job))
            })
            .peekable();
        if pending.peek().is_none() {
            return;
        }
        let Ok(_scratch) = load.reserve("cache", Pool::Temporary, ENTRY + ENCODER) else {
            return;
        };
        let Ok(mut data) = buffer(ENTRY) else { return };
        let mut left = WRITES;
        for (i, job) in pending {
            if left <= HEADER || load.check().is_err() {
                break;
            }
            let out = &mut data[..left.min(ENTRY)];
            let Some(frame) = compress(&mut out[HEADER..], batch.layers(i).unwrap()) else {
                continue;
            };
            let len = HEADER + frame;
            let (tag, signed) = out[..len].split_at_mut(32);
            signed[..4].copy_from_slice(&job.store.to_le_bytes());
            tag.copy_from_slice(&self.files.mac(&job.id, signed).finalize().into_bytes());
            if self.files.publish(&job.id, &out[..len]).is_err() {
                break;
            }
            left -= len;
        }
    }
}

fn buffer(len: usize) -> io::Result<Vec<u8>> {
    let mut data = Vec::new();
    data.try_reserve_exact(len)
        .map_err(|_| ErrorKind::OutOfMemory)?;
    data.resize(len, 0);
    Ok(data)
}

fn compress(mut out: &mut [u8], layers: &[Layer]) -> Option<usize> {
    let capacity = out.len();
    let len = layers.iter().map(|l| l.bytes.len()).sum();
    let mut encoder = codec::encoder_at(&mut out, len, 1).ok()?;
    encoder.long_distance_matching(true).ok()?;
    for layer in layers {
        encoder.write_all(&layer.bytes).ok()?;
    }
    encoder.finish().ok()?;
    Some(capacity - out.len())
}
