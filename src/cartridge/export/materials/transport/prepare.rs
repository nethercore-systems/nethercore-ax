//! Only the local compiler can create this short-lived reply. It has
//! validated the complete archive, including unused modules and all rows.
//! No cartridge bytes are ever interpreted as bytecode by the Player.
use super::{Call, Directory, Game, Job, Root, Setting, game, generation};
use crate::cartridge::budget::{Budgets, Pool};
use bitcode::{Decode, Encode};

const PIPE: usize = Game::COMPILER_REPLY + 1;

#[derive(Default, Encode, Decode)]
pub(super) struct Programs {
    pub driver: Vec<u8>,
    pub code: Vec<(usize, Vec<u8>)>,
    pub indices: Vec<usize>,
}

#[derive(Encode, Decode)]
pub(super) struct Prepared {
    programs: Programs,
    roots: Vec<Root>,
    calls: Vec<Call>,
}

impl Programs {
    pub(super) fn reply(self, roots: Vec<Root>, calls: Vec<Call>) -> Result<Vec<u8>, String> {
        Prepared {
            programs: self,
            roots,
            calls,
        }
        .encode(generation::LAUNCH_TEMPORARY)
    }
}

impl Prepared {
    pub(super) fn encode(&self, temporary: usize) -> Result<Vec<u8>, String> {
        let working = self.workspace();
        // Descriptors span both phases. The pipe closes before launch.
        let peak = working.saturating_add(PIPE.max(generation::launch_scratch(self.calls.len())));
        let mut bytes = (working as u64).to_le_bytes().to_vec();
        bytes.extend(bitcode::encode(self));
        if bytes.len() + 32 > Game::COMPILER_REPLY || peak > temporary {
            return Err(
                "Texture compiler workspace exceeded. Share generators or bake explicitly.".into(),
            );
        }
        Ok(bytes)
    }

    // Size this in the bounded child before the host expands any collection.
    // Include the borrowed argument lists and one record per distinct job.
    fn workspace(&self) -> usize {
        let values = |s: &Setting| match s {
            Setting::Vector(xs) => xs.len() * size_of::<f64>(),
            _ => 0,
        };
        let mut bytes = self.programs.driver.len()
            + size_of_val(self.programs.indices.as_slice())
            + size_of_val(self.programs.code.as_slice())
            + size_of_val(self.roots.as_slice())
            + size_of_val(self.calls.as_slice());
        for (_, code) in &self.programs.code {
            bytes += code.len();
        }
        for root in &self.roots {
            bytes += root.id.len() + size_of_val(root.fields.as_slice());
            for (name, _, default) in &root.fields {
                bytes += name.len() + values(default);
            }
        }
        for c in &self.calls {
            bytes += size_of_val(c.values.as_slice())
                + size_of_val(c.expected.as_slice())
                + c.values.iter().map(values).sum::<usize>()
                + size_of::<Job<'_, generation::Source<'_>>>()
                + size_of::<generation::Entry<'_, generation::Source<'_>>>()
                + c.values.len() * size_of::<(&str, generation::Param<'_>)>()
                + 8 * size_of::<generation::Slot>();
        }
        bytes
    }
}

pub(in crate::cartridge) enum Error {
    Invalid(String),
    Host(String),
    Runtime(generation::Failure, String),
}

impl From<&'static str> for Error {
    fn from(message: &'static str) -> Self {
        Self::Invalid(message.into())
    }
}

fn failure(e: generation::Failure, id: &str) -> Error {
    Error::Runtime(e, id.into())
}

pub(in crate::cartridge) fn generate(
    bytes: &[u8],
    budgets: &Budgets,
    open: generation::OpenCache<'_>,
) -> Result<(generation::Batch, u32), Error> {
    let table = Directory::read(bytes)?;
    let mut load = generation::Load::startup(budgets, Default::default());
    let (set, _workspace) = {
        let _pipe = load
            .reserve("compiler", Pool::Temporary, PIPE)
            .map_err(|e| failure(e, "Texture"))?;
        let data = game::prepare_recipes(bytes).map_err(|fault| match fault {
            game::Fault::Invalid(why) => Error::Invalid(why),
            _ => Error::Host("texture compiler stopped".into()),
        })?;
        let stopped = || Error::Host("invalid compiler response".into());
        let (size, body) = data.split_first_chunk().ok_or_else(stopped)?;
        let bytes = usize::try_from(u64::from_le_bytes(*size)).map_err(|_| stopped())?;
        let workspace = load
            .reserve("descriptors", Pool::Temporary, bytes)
            .map_err(|e| failure(e, "Texture"))?;
        let set: Prepared = bitcode::decode(body).map_err(|_| stopped())?;
        if set.calls.len() != table.rows.len() || set.workspace() != bytes {
            return Err(stopped());
        }
        (set, workspace)
    };
    let programs = &set.programs;
    let mut jobs = Vec::with_capacity(table.rows.len());
    for (call, row) in set.calls.iter().zip(table.rows) {
        let program = programs.indices[call.root as usize];
        let (length, guest) = &programs.code[program];
        jobs.push(call.job(
            row,
            &set.roots,
            generation::Source::Compiled {
                program,
                length: *length,
                wrapper: &programs.driver,
                guest,
            },
        )?);
    }
    let records: Vec<_> = jobs.iter().map(Job::record).collect();
    let name = |i: usize| &set.roots[set.calls[i].root as usize].id;
    let mut cache = open.and_then(|open| open()).map(|cache| {
        cache.plan(
            &records,
            set.calls.iter().map(|call| call.expected.as_slice()),
        )
    });
    let (batch, work) = load.launch(&records, cache.as_mut()).map_err(|e| {
        let id = name(e.record);
        failure(e, id)
    })?;
    for (i, call) in set.calls.iter().enumerate() {
        if !cache.as_ref().is_some_and(|c| c.verified(i))
            && let Some(slot) = generation::mismatch(batch.layers(i).unwrap(), &call.expected)
        {
            return Err(Error::Invalid(format!(
                "Texture {} {} differs from qualification. Requalify or bake explicitly.",
                name(i),
                slot.name()
            )));
        }
    }
    // Never retain a partial set or a result which disagrees with qualification.
    if let Some(cache) = cache {
        cache.store(&load, &batch);
    }
    Ok((batch, work))
}
