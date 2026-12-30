//! Run linked texture recipes before Game, or for a headless authoring operation.
//! The caller supplies qualified descriptors and limits. No cartridge grants
//! execution through this module until the loader admits a complete recipe set.
mod cache;
mod guest;
#[cfg(test)]
mod tests;

pub use cache::TextureCache;
pub(crate) use guest::texture_environment;
pub(crate) type OpenCache<'a> = Option<&'a dyn Fn() -> Option<TextureCache>>;
pub(crate) const DRIVER: &str = include_str!("generation/call.luau");

use super::budget::{Budgets, OwnedReservation, Pool};
use crate::{
    game::Game,
    host::{Meter, Stop},
};
use std::{
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Slot {
    Base,
    Orm,
    Normal,
    Emissive,
    Specular,
    Transmission,
}

impl Slot {
    pub(super) const ALL: [Self; 6] = [
        Self::Base,
        Self::Orm,
        Self::Normal,
        Self::Emissive,
        Self::Specular,
        Self::Transmission,
    ];

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Base => "base",
            Self::Orm => "orm",
            Self::Normal => "normal",
            Self::Emissive => "emissive",
            Self::Specular => "specular",
            Self::Transmission => "transmission",
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Param<'a> {
    Flag(bool),
    Number(f64),
    Vector(&'a [f64]),
}

/// All declared layers are straight RGBA8 and share these dimensions.
/// Source is the complete linked version 1 module, never a file name.
pub type Recipe<'a> = Definition<'a, &'a str>;
pub type Record<'a> = Entry<'a, &'a str>;

#[derive(Clone, Copy, PartialEq)]
pub struct Definition<'a, S> {
    pub source: S,
    pub size: [u32; 2],
    pub params: &'a [(&'a str, Param<'a>)],
    pub seed: Option<u32>,
    pub layers: &'a [Slot],
}

pub struct Entry<'a, S> {
    /// The caller's canonical identity covers the closure and effective inputs.
    pub identity: [u8; 32],
    pub recipe: Definition<'a, S>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Problem {
    Invalid(&'static str),
    Limit {
        counter: &'static str,
        used: usize,
        requested: usize,
        limit: usize,
    },
    Host(Stop),
    Compiler,
    Script(String),
}

#[derive(Debug, PartialEq, Eq)]
pub struct Failure {
    /// Index in the original request. The caller owns material and source maps.
    pub record: usize,
    pub contributor: &'static str,
    pub problem: Problem,
}

impl Failure {
    pub(super) fn describe(&self, id: &str) -> String {
        format!("{}. {}", self.message(id), self.remedy())
    }

    pub(super) fn message(&self, id: &str) -> String {
        let reason = match &self.problem {
            Problem::Invalid(why) => why.to_string(),
            Problem::Script(why) => why.clone(),
            Problem::Compiler => "compiler unavailable".into(),
            Problem::Host(stop) => stop.to_string(),
            Problem::Limit {
                counter,
                used,
                requested,
                limit,
            } => format!("{counter} needs {requested} with {used} already used. Limit {limit}"),
        };
        format!("{} failed for {}. {reason}", self.contributor, id)
    }

    pub fn remedy(&self) -> &'static str {
        match self.problem {
            Problem::Limit {
                counter: "work", ..
            } => "Simplify the recipe, share a material or bake it.",
            Problem::Limit {
                counter: "records", ..
            } => "Reduce the number of declarations.",
            Problem::Limit { .. } | Problem::Host(Stop::Memory) => {
                "Reduce layer resolution or scratch space."
            }
            Problem::Host(_) | Problem::Compiler => "Retry the operation and check host resources.",
            _ => "Check the recipe, inputs and declared layers.",
        }
    }
}

/// A distinct job writes one contiguous range per layer. Aliases refer to
/// that same allocation. It is impossible to publish one layer at a time.
pub struct Batch {
    index: Vec<std::ops::Range<usize>>,
    images: Vec<Layer>,
    _resident: OwnedReservation,
    _graphics: OwnedReservation,
}

pub(super) struct Stack {
    pub owner: usize,
    pub bytes: Vec<u8>,
}

pub(super) struct Stacks {
    pub stacks: Vec<Stack>,
    _resident: OwnedReservation,
}

/// One straight, tightly packed RGBA8 map. The batch owns all storage and
/// its reservations. Consumers can borrow the complete set without copying.
pub struct Layer {
    pub slot: Slot,
    pub size: [u32; 2],
    pub bytes: Vec<u8>,
}

// Transport validates the expected count and order against the slot mask.
pub(super) fn mismatch(layers: &[Layer], expected: &[[u8; 32]]) -> Option<Slot> {
    use sha2::{Digest, Sha256};
    layers
        .iter()
        .zip(expected)
        .find_map(|(layer, hash)| (Sha256::digest(&layer.bytes)[..] != *hash).then_some(layer.slot))
}

impl Batch {
    // The launch directory already has exactly one row per unique job.
    // A mesh texture array requires adjacent planes in declared slot order.
    pub(super) fn into_stacks(
        mut self,
        pools: &Budgets,
    ) -> Result<(Stacks, OwnedReservation), Pool> {
        let count = self.index.len();
        let overhead = count * size_of::<Stack>();
        let _directory = pools.hold_launch(overhead).map_err(|_| Pool::Temporary)?;
        let mut stored = overhead;
        let mut stacks = Vec::new();
        stacks
            .try_reserve_exact(count)
            .map_err(|_| Pool::Temporary)?;
        for range in self.index {
            let layers = &mut self.images[range];
            let bytes = if layers.len() == 1 {
                std::mem::take(&mut layers[0].bytes)
            } else {
                let len = layers.len() * layers[0].bytes.len();
                // Reuse the resident handoff space. The VM has already gone
                // and each joined stack replaces its separate planes in turn.
                let mut buffer = Vec::new();
                buffer.try_reserve_exact(len).map_err(|_| Pool::Temporary)?;
                for layer in layers {
                    buffer.extend_from_slice(&layer.bytes);
                    layer.bytes = Vec::new();
                }
                buffer
            };
            stored += bytes.capacity();
            stacks.push(Stack {
                owner: usize::MAX,
                bytes,
            });
        }
        drop(self.images);
        self._resident.shrink_to(stored);
        Ok((
            Stacks {
                stacks,
                _resident: self._resident,
            },
            self._graphics,
        ))
    }

    pub fn layers(&self, record: usize) -> Option<&[Layer]> {
        self.images.get(self.index.get(record)?.clone())
    }

    pub fn layer(&self, record: usize, slot: Slot) -> Option<&[u8]> {
        self.layers(record)?
            .iter()
            .find(|image| image.slot == slot)
            .map(|image| image.bytes.as_slice())
    }
}

#[derive(Clone, Copy)]
pub struct Limits {
    pub records: usize,
    pub work: u32,
    pub heap: usize,
    pub watchdog: Duration,
}

// Qualification and Player use exactly one of these per cartridge. Offline
// bakes keep their own host allowance through Load::new.
pub(crate) const LAUNCH_TEMPORARY: usize = 64 << 20;
pub(super) const LAUNCH: Limits = Limits {
    records: usize::MAX,
    work: Game::STARTUP_WORK,
    heap: 32 << 20,
    watchdog: Game::WATCHDOG,
};
const COMPILE_START: usize = 250_000;
const VM_START: usize = 8_192;

// This stamp covers the qualified compiler, VM, grants and meter. It is
// checked by the existing inventory, not derived from an executable hash.
pub(crate) const QUALIFICATION: &str =
    "41ac1edc88b15520db46b07650d1873a695500120d9b5f1efee66b2ef8e0a3f7";
#[cfg(test)]
pub(crate) const POLICY: [usize; 6] = [
    2, // Advance for changes to Texture behavior or charging semantics.
    LAUNCH.work as usize,
    LAUNCH_TEMPORARY,
    LAUNCH.heap,
    COMPILE_START,
    VM_START,
];

// Prepared chunks come only from the isolated compiler. Both source paths
// use the same guest, source-length charges and exact-source startup costs.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Source<'s> {
    Text(&'s str),
    Compiled {
        program: usize,
        length: usize,
        wrapper: &'s [u8],
        guest: &'s [u8],
    },
}

impl<'s> From<&'s str> for Source<'s> {
    fn from(text: &'s str) -> Self {
        Self::Text(text)
    }
}

#[derive(Eq, PartialEq, Ord, PartialOrd)]
enum ProgramKey<'s> {
    Source(&'s str),
    Index(usize),
}

fn program_bytes(jobs: usize) -> usize {
    jobs.saturating_mul(size_of::<ProgramKey<'_>>())
}

fn directory_bytes(jobs: usize) -> usize {
    jobs.saturating_mul(size_of::<(usize, usize)>())
}

// The program index is gone before execute. The job directory stays
// live while each compiled guest runs in its own heap, one at a time.
pub(super) fn launch_scratch(jobs: usize) -> usize {
    program_bytes(jobs).max(directory_bytes(jobs).saturating_add(LAUNCH.heap))
}

impl Source<'_> {
    fn len(self) -> usize {
        match self {
            Self::Text(text) => text.len(),
            Self::Compiled { length, .. } => length,
        }
    }
}

/// Take the unique, key-ordered jobs after resolving material aliases.
/// Startup costs depend on exact source, never a compiler cache hit or time.
pub(crate) fn launch(
    pools: &Budgets,
    records: &[Record<'_>],
    cancel: Arc<AtomicBool>,
) -> Result<(Batch, u32), Failure> {
    let mut load = Load::startup(pools, cancel);
    load.launch(records, None)
}

impl<'a> Load<'a> {
    pub(super) fn startup(pools: &'a Budgets, cancel: Arc<AtomicBool>) -> Self {
        let mut load = Load::new(pools, LAUNCH, cancel);
        load.launch_base = Some(pools.usage(Pool::Temporary).live);
        load
    }

    pub(super) fn launch<'s, S: Into<Source<'s>> + Copy + PartialEq>(
        &mut self,
        records: &[Entry<'_, S>],
        cache: Option<&mut cache::Plan<'_>>,
    ) -> Result<(Batch, u32), Failure> {
        self.charge("VM startup", records.len().saturating_mul(VM_START))?;
        if records.windows(2).any(|r| r[0].identity >= r[1].identity) {
            return Err(self.invalid("expected unique jobs in key order"));
        }
        {
            // All Texture 1 programs use the same compiler options.
            let _index = self.reserve("programs", Pool::Temporary, program_bytes(records.len()))?;
            let mut sources = Vec::<ProgramKey<'_>>::new();
            sources
                .try_reserve_exact(records.len())
                .map_err(|_| self.failure("programs", Problem::Host(Stop::Memory)))?;
            for (i, record) in records.iter().enumerate() {
                let key = match record.recipe.source.into() {
                    Source::Text(s) => ProgramKey::Source(s),
                    Source::Compiled { program, .. } => ProgramKey::Index(program),
                };
                if let Err(at) = sources.binary_search(&key) {
                    self.current = i;
                    self.charge("compiler startup", COMPILE_START)?;
                    sources.insert(at, key);
                }
            }
        }
        let batch = self.execute(records, cache)?;
        Ok((batch, self.work()))
    }
}

// Jobs run serially. While copying out, only the current job has both
// rooted Luau buffers and host planes. The same space covers stack assembly.
#[derive(Default)]
pub(crate) struct OutputPlan {
    pub upload: usize,
    layers: usize,
    largest: usize,
}

impl OutputPlan {
    pub fn add(&mut self, plane: usize, layers: usize) -> Option<()> {
        let bytes = plane.checked_mul(layers)?;
        self.upload = self.upload.checked_add(bytes)?;
        self.layers = self.layers.checked_add(layers)?;
        self.largest = self.largest.max(bytes);
        Some(())
    }

    pub fn launch_resident(&self, records: usize) -> Option<usize> {
        resident_bytes(self.upload, self.layers, records)?.checked_add(self.largest)
    }
}

/// The batch owns each generated pixel plane once and one range per record.
pub(crate) fn resident_bytes(
    pixel_bytes: usize,
    layer_count: usize,
    record_count: usize,
) -> Option<usize> {
    pixel_bytes
        .checked_add(layer_count.checked_mul(size_of::<Layer>())?)?
        .checked_add(record_count.checked_mul(size_of::<std::ops::Range<usize>>())?)
}

pub struct Load<'a> {
    pools: &'a Budgets,
    limits: Limits,
    launch_base: Option<usize>,
    records: usize,
    current: usize,
    compiler_peak: usize,
    meter: Rc<Meter>,
    cancel: Arc<AtomicBool>,
}

impl<'a> Load<'a> {
    pub fn new(pools: &'a Budgets, limits: Limits, cancel: Arc<AtomicBool>) -> Self {
        Self {
            pools,
            limits,
            launch_base: None,
            records: 0,
            current: 0,
            compiler_peak: 0,
            meter: Rc::new(Meter::budget(limits.work)),
            cancel,
        }
    }

    pub fn work(&self) -> u32 {
        self.limits.work - self.meter.remaining()
    }

    pub fn records(&self) -> usize {
        self.records
    }

    /// Worst simultaneous reservation, including existing host allocations and
    /// the external compiler's process ceiling while that process is running.
    /// This is an upper bound on the charged memory, not measured physical RSS.
    pub fn scratch_envelope(&self) -> usize {
        self.compiler_peak
            .max(self.pools.usage(Pool::Temporary).peak)
    }

    fn failure(&self, contributor: &'static str, problem: Problem) -> Failure {
        Failure {
            record: self.current,
            contributor,
            problem,
        }
    }

    fn limit(
        &self,
        contributor: &'static str,
        counter: &'static str,
        used: usize,
        requested: usize,
        limit: usize,
    ) -> Failure {
        self.failure(
            contributor,
            Problem::Limit {
                counter,
                used,
                requested,
                limit,
            },
        )
    }

    pub(super) fn check(&self) -> Result<(), Failure> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(self.failure("generation", Problem::Host(Stop::Cancelled)));
        }
        Ok(())
    }

    fn charge(&self, contributor: &'static str, units: usize) -> Result<(), Failure> {
        self.check()?;
        if u32::try_from(units)
            .ok()
            .is_none_or(|v| self.meter.charge(v).is_err())
        {
            return Err(self.limit(
                contributor,
                "work",
                self.work() as usize,
                units,
                self.limits.work as usize,
            ));
        }
        Ok(())
    }

    pub(super) fn reserve(
        &self,
        contributor: &'static str,
        pool: Pool,
        bytes: usize,
    ) -> Result<OwnedReservation, Failure> {
        if pool == Pool::Temporary
            && let Some(base) = self.launch_base
        {
            let live = self.pools.usage(pool).live;
            let used = live.saturating_sub(base);
            if bytes > LAUNCH_TEMPORARY.saturating_sub(used) {
                return Err(self.limit(contributor, "temporary", used, bytes, LAUNCH_TEMPORARY));
            }
            return self
                .pools
                .hold_launch(bytes)
                .map_err(|limit| self.limit(contributor, "temporary", live, bytes, limit));
        }
        let (name, result) = match pool {
            Pool::Temporary => ("temporary", self.pools.hold_temporary(bytes)),
            Pool::Resident => ("resident", self.pools.hold_resident(bytes)),
            Pool::PlannedGraphics => ("graphics", self.pools.hold_graphics(bytes)),
            Pool::Display => unreachable!("display memory is not a texture generation resource"),
        };
        result.map_err(|_| {
            let used = self.pools.usage(pool).live;
            self.limit(
                contributor,
                name,
                used,
                bytes,
                used + self.pools.remaining(pool),
            )
        })
    }

    fn invalid(&self, message: &'static str) -> Failure {
        self.failure("descriptor", Problem::Invalid(message))
    }

    fn plan<'s, S: Into<Source<'s>> + Copy>(
        &self,
        r: &Definition<'_, S>,
    ) -> Result<usize, Failure> {
        let len = r.source.into().len();
        let [w, h] = r.size;
        if r.layers.is_empty() || w == 0 || h == 0 || len == 0 {
            return Err(self.invalid("missing source, dimensions or layers"));
        }
        let bytes = (w as usize)
            .checked_mul(h as usize)
            .and_then(|n| n.checked_mul(4))
            .ok_or_else(|| self.invalid("RGBA8 byte count overflow"))?;
        for (i, &slot) in r.layers.iter().enumerate() {
            if r.layers[..i].contains(&slot) {
                return Err(self.invalid("duplicate layer"));
            }
        }
        // Effective parameters arrive sorted by name from the caller.
        let mut previous = "";
        for &(name, value) in r.params {
            self.charge("parameter", 1 + units(name.len()))?;
            if name <= previous {
                return Err(self.invalid("expected sorted unique parameter names"));
            }
            previous = name;
            let valid = match value {
                Param::Flag(_) => true,
                Param::Number(x) => x.is_finite(),
                Param::Vector(xs) => {
                    (2..=4).contains(&xs.len()) && xs.iter().all(|x| x.is_finite())
                }
            };
            if !valid {
                return Err(self.invalid("invalid parameter"));
            }
        }
        self.charge("linked source", units(len))?;
        let total = bytes
            .checked_mul(r.layers.len())
            .ok_or_else(|| self.invalid("output byte count overflow"))?;
        if self.launch_base.is_none() && total > self.limits.heap {
            return Err(self.limit("layers", "VM heap", 0, total, self.limits.heap));
        }
        if len > Game::COMPILER_INPUT {
            return Err(self.limit("compiler", "source bytes", 0, len, Game::COMPILER_INPUT));
        }
        Ok(bytes)
    }

    /// Preflight every declaration before allocating a single pixel. Renderer
    /// residency is for the unique payload. Validation is per input record.
    pub fn generate(&mut self, records: &[Record<'_>]) -> Result<Batch, Failure> {
        self.execute(records, None)
    }

    fn execute<'s, S: Into<Source<'s>> + Copy + PartialEq>(
        &mut self,
        records: &[Entry<'_, S>],
        mut cache: Option<&mut cache::Plan<'_>>,
    ) -> Result<Batch, Failure> {
        self.current = 0;
        self.check()?;
        let count = records.len();
        if count > self.limits.records - self.records {
            return Err(self.limit(
                "declarations",
                "records",
                self.records,
                count,
                self.limits.records,
            ));
        }
        self.records += count;
        let depth = count.checked_ilog2().unwrap_or(0) as usize;
        self.charge("declarations", count.saturating_mul(1 + depth))?;
        let _plan = self.reserve("directory", Pool::Temporary, directory_bytes(count))?;
        let mut order = Vec::new();
        order
            .try_reserve_exact(count)
            .map_err(|_| self.failure("directory", Problem::Host(Stop::Memory)))?;
        for (i, row) in records.iter().enumerate() {
            self.current = i;
            order.push((i, self.plan(&row.recipe)?));
        }
        order.sort_unstable_by_key(|&(i, _)| (records[i].identity, i));
        let groups =
            || order.chunk_by(|&(a, _), &(b, _)| records[a].identity == records[b].identity);
        let mut outputs = OutputPlan::default();
        for group in groups() {
            let (first, layer_bytes) = group[0];
            self.current = first;
            let r = records[first].recipe;
            for &(other, _) in &group[1..] {
                self.current = other;
                self.check()?;
                if records[other].recipe != r {
                    return Err(self.invalid("different recipes have the same identity"));
                }
            }
            outputs
                .add(layer_bytes, r.layers.len())
                .ok_or_else(|| self.invalid("total byte count overflow"))?;
        }
        let storage = if self.launch_base.is_some() {
            outputs.launch_resident(count)
        } else {
            // Offline generation keeps the writable planes in its VM heap.
            resident_bytes(outputs.upload, outputs.layers, count)
        }
        .ok_or_else(|| self.invalid("directory overflow"))?;
        let _resident = self.reserve("layers", Pool::Resident, storage)?;
        let _graphics = self.reserve("layers", Pool::PlannedGraphics, outputs.upload)?;
        let mut images = Vec::new();
        let mut index = Vec::new();
        images
            .try_reserve_exact(outputs.layers)
            .map_err(|_| self.failure("layers", Problem::Host(Stop::Memory)))?;
        index
            .try_reserve_exact(count)
            .map_err(|_| self.failure("directory", Problem::Host(Stop::Memory)))?;
        index.resize(count, 0..0);
        for group in groups() {
            let (first, layer_bytes) = group[0];
            self.current = first;
            let start = images.len();
            self.invoke(
                records[first].recipe,
                layer_bytes,
                &mut images,
                cache.as_deref_mut(),
            )?;
            for &(i, _) in group {
                index[i] = start..images.len();
            }
        }
        self.check()?;
        Ok(Batch {
            images,
            index,
            _resident,
            _graphics,
        })
    }
}

// Prototype cost model for calibration. Round up each operation independently.
fn units(n: usize) -> usize {
    n.div_ceil(64)
}
