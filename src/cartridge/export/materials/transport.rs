//! Texture 1. The reader can check sizes and references without parsing
//! Luau or expanding guest-sized collections. Only the compiler child
//! opens the source archive. Bakes never enter this path.
use super::super::{SourceLimits, limited_input, modules};
use super::{Catalog, Diagnostic, Parameter, Setting, file_stem, mesh, resolve, valid_id};
use crate::cartridge::{
    generation::{self, Param, Slot},
    model,
};
use crate::game::{self, Game};
use bitcode::{Decode, Encode};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use toml_edit::Document;

mod prepare;
mod qualify;
pub(in crate::cartridge) use prepare::{Error as PreparationError, generate};
pub use qualify::{Qualification, qualify};

#[cfg(test)]
mod tests;

type Hash = [u8; 32];
const VERSION: [u8; 2] = [1, 1]; // record schema and Texture API/behavior

#[derive(Default)]
pub(in crate::cartridge::export) struct Packed {
    pub indices: BTreeMap<String, usize>,
    pub bytes: Vec<u8>,
    pub sources: Vec<(usize, Vec<String>)>,
    pub generators: Vec<String>,
}

// Once per distinct selected module, root schema and effective call.
// Module bytes include the original imports, which remain the only graph.
#[derive(Encode, Decode)]
struct Archive {
    // Equal text under different IDs occupies the ROM once. The IDs retain
    // their own import slots and remain distinct in each closure's key.
    sources: Vec<(String, Vec<String>)>,
    roots: Vec<Root>,
    calls: Vec<Call>,
}

#[derive(Encode, Decode)]
struct Root {
    id: String,
    linked: Hash,
    seeded: bool,
    fields: Vec<(String, Parameter, Setting)>,
}

#[derive(Encode, Decode, PartialEq)]
struct Call {
    root: u32,
    seed: Option<u32>,
    values: Vec<Setting>,
    expected: Vec<Hash>,
}

// Width, height, mask, and canonical key. The directory is also the
// pre-execution resource plan. One output may have many placement aliases.
type Row = [u8; 41];

pub(in crate::cartridge) struct Directory<'a> {
    pub rows: &'a [Row],
    archive: &'a [u8],
}

impl<'a> Directory<'a> {
    pub fn read(bytes: &'a [u8]) -> Result<Self, &'static str> {
        let (head, tail) = bytes
            .split_first_chunk::<6>()
            .ok_or("short recipe header")?;
        if head[..2] != VERSION {
            return Err("unsupported recipe schema or Texture version");
        }
        let count = u32::from_le_bytes(head[2..].try_into().unwrap()) as usize;
        let len = count
            .checked_mul(size_of::<Row>())
            .ok_or("recipe directory overflow")?;
        let (rows, archive) = tail.split_at_checked(len).ok_or("short recipe directory")?;
        let rows = rows.as_chunks::<41>().0;
        if count == 0 || archive.is_empty() || rows.windows(2).any(|r| r[0][9..] >= r[1][9..]) {
            return Err("empty, duplicate or unordered recipe");
        }
        Ok(Self { rows, archive })
    }

    pub fn output(&self, index: usize) -> Result<([u32; 2], mesh::Maps), &'static str> {
        Self::decode(self.rows.get(index).ok_or("unknown recipe")?)
    }

    fn decode(row: &Row) -> Result<([u32; 2], mesh::Maps), &'static str> {
        let size =
            std::array::from_fn(|i| u32::from_le_bytes(row[i * 4..][..4].try_into().unwrap()));
        let maps = mesh::Maps(row[8]);
        if maps.0 == 0 || maps.0 >> Slot::ALL.len() != 0 || size.contains(&0) {
            return Err("invalid recipe output");
        }
        Ok((size, maps))
    }

    // Each directory row is already a distinct job, regardless of aliases.
    pub fn outputs(&self) -> Result<generation::OutputPlan, &'static str> {
        let mut outputs = generation::OutputPlan::default();
        for row in self.rows {
            let ([w, h], maps) = Self::decode(row)?;
            (w as usize)
                .checked_mul(h as usize)
                .and_then(|n| n.checked_mul(4))
                .and_then(|plane| outputs.add(plane, maps.0.count_ones() as usize))
                .ok_or("recipe byte count overflow")?;
        }
        Ok(outputs)
    }
}

// Sort the closure by logical ID, independently of DFS order or which other
// roots are present. Keep both identities: module boundaries and linked text.
fn link<'s, T>(
    id: &str,
    limit: usize,
    mut read: impl FnMut(&str, usize) -> Result<Cow<'s, str>, String>,
    validate: impl FnOnce(&str) -> Result<T, String>,
) -> Result<(String, Hash, T), String> {
    let mut members = BTreeMap::new();
    let (source, _, compiled, _) = modules::link_from(
        id,
        modules::TEXTURE,
        limit,
        None,
        |name, max| {
            let text = read(name, max)?;
            if text.len() > max {
                return Err(format!("{name}: module exceeds source allowance"));
            }
            members.insert(
                name.to_owned(),
                <Hash>::from(Sha256::digest(text.as_bytes())),
            );
            Ok(text)
        },
        validate,
    )?;
    Ok((
        source,
        Sha256::digest(bitcode::encode(&members)).into(),
        compiled,
    ))
}

impl Root {
    fn key(&self, closure: Hash) -> Hash {
        Sha256::new()
            .chain_update(VERSION)
            .chain_update(closure)
            .chain_update(bitcode::encode(self))
            .finalize()
            .into()
    }
}

// Own only the borrowed parameter list and slot order. Qualification and
// preparation use the same exact values, including f64 vector components.
struct Job<'a, S> {
    identity: Hash,
    source: S,
    size: [u32; 2],
    seed: Option<u32>,
    params: Vec<(&'a str, Param<'a>)>,
    layers: Vec<Slot>,
}

impl<S: Copy> Job<'_, S> {
    fn record(&self) -> generation::Entry<'_, S> {
        generation::Entry {
            identity: self.identity,
            recipe: generation::Definition {
                source: self.source,
                size: self.size,
                seed: self.seed,
                params: &self.params,
                layers: &self.layers,
            },
        }
    }
}

impl Call {
    fn job<'a, S>(
        &'a self,
        row: &Row,
        roots: &'a [Root],
        source: S,
    ) -> Result<Job<'a, S>, &'static str> {
        let index = self.root as usize;
        let (size, maps) = Directory::decode(row)?;
        let root = roots.get(index).ok_or("unknown texture root")?;
        if self.values.len() != root.fields.len() {
            return Err("invalid texture parameter count");
        }
        Ok(Job {
            identity: row[9..].try_into().unwrap(),
            source,
            size,
            seed: self.seed,
            params: root
                .fields
                .iter()
                .zip(&self.values)
                .map(|((name, _, _), value)| (name.as_str(), value.param()))
                .collect(),
            layers: maps.slots().collect(),
        })
    }

    fn row(&self, key: Hash, [w, h]: [u32; 2], maps: mesh::Maps) -> Row {
        let mut row = [0; 41];
        row[..4].copy_from_slice(&w.to_le_bytes());
        row[4..8].copy_from_slice(&h.to_le_bytes());
        row[8] = maps.0;
        let identity = Sha256::new()
            .chain_update(key)
            .chain_update(&row[..9])
            .chain_update(bitcode::encode(&self.seed))
            .chain_update(bitcode::encode(&self.values))
            .finalize();
        row[9..].copy_from_slice(&identity);
        row
    }
}

// Selection and proof are separate. A revision string or a cached bake
// cannot be used as the expected result of running a load-time program.
struct Selected {
    modules: BTreeMap<String, String>,
    roots: Vec<Root>,
    jobs: BTreeMap<Hash, Candidate>,
    names: BTreeMap<String, Hash>,
}

#[derive(PartialEq)]
struct Candidate {
    row: Row,
    call: Call,
}

impl Catalog {
    fn select(
        &self,
        project: &Path,
        config: &str,
        limits: SourceLimits,
        mut keep: impl FnMut(String),
    ) -> Result<Selected, String> {
        let doc = Document::parse(config).map_err(|e| e.to_string())?;
        let mut groups = BTreeMap::<String, BTreeSet<&str>>::new();
        for (_, _, id) in self.targets.values().flat_map(|usage| &usage.bindings) {
            let recipe = &self.recipes[id];
            if recipe.mode != "bake" {
                let root = doc["materials"][id]["generator"].as_str().unwrap();
                groups.entry(root.to_owned()).or_default().insert(id);
            }
        }
        let mut modules = BTreeMap::<String, String>::new();
        let mut roots = Vec::new();
        let mut jobs = BTreeMap::new();
        let mut names = BTreeMap::new();
        for (id, ids) in groups {
            let schema = &self.generators[&id];
            let fields = schema
                .params
                .iter()
                .map(|(name, &p)| {
                    let default = &doc["generators"][&id]["params"][name]["default"];
                    (
                        name.clone(),
                        p,
                        Setting::read(default).expect("validated default"),
                    )
                })
                .collect();
            // The isolated compiler checks the complete, serialized set once below.
            let (linked, closure, ()) = link(
                &id,
                limits.code_bytes,
                |name, limit| {
                    let text = match modules.entry(name.to_owned()) {
                        std::collections::btree_map::Entry::Vacant(v) => v.insert(
                            limited_input(project, &format!("{name}.luau"), limit)
                                .map_err(|e| e.detail)?,
                        ),
                        std::collections::btree_map::Entry::Occupied(o) => o.into_mut(),
                    };
                    Ok(Cow::Owned(text.clone()))
                },
                |_| Ok(()),
            )?;
            let root = Root {
                id,
                linked: Sha256::digest(&linked).into(),
                seeded: schema.seeded,
                fields,
            };
            keep(linked);
            let key = root.key(closure);
            for name in ids {
                let recipe = &self.recipes[name];
                let (settings, _) = resolve(&doc["materials"][name], &doc["generators"], recipe)
                    .map_err(|e| e.detail)?;
                let call = Call {
                    root: u32::try_from(roots.len()).map_err(|_| "too many generators")?,
                    seed: settings.seed,
                    values: settings.params.into_values().collect(),
                    expected: Vec::new(),
                };
                let row = call.row(key, settings.size, recipe.maps);
                let identity = row[9..].try_into().unwrap();
                if let Some(prior) = jobs.insert(identity, Candidate { row, call })
                    && prior != jobs[&identity]
                {
                    return Err(format!("material {name}: different inputs for one recipe"));
                }
                names.insert(name.to_owned(), identity);
            }
            roots.push(root);
        }
        Ok(Selected {
            modules,
            roots,
            jobs,
            names,
        })
    }

    // Leave the original scene location and mesh diagnostics intact until
    // every required output is accounted for. The caller rejects any
    // unavailable binding before packing or publishing a cartridge.
    pub(in crate::cartridge::export) fn verified(
        &mut self,
        project: &Path,
        config: &str,
        limits: SourceLimits,
    ) -> Result<Packed, String> {
        if !self
            .targets
            .values()
            .flat_map(|t| &t.bindings)
            .any(|(_, _, id)| self.recipes[id].mode != "bake")
        {
            return Ok(Packed::default());
        }
        let result = self
            .select(project, config, limits, drop)?
            .verified(project, limits)?;
        self.clear_load_sites();
        Ok(result)
    }

    // A missing bake takes precedence over any pending load at the same mesh.
    fn load_sites(&mut self) -> impl Iterator<Item = &mut Option<Diagnostic>> {
        self.targets.values_mut().filter_map(|target| {
            target
                .bindings
                .iter()
                .all(|(_, _, id)| {
                    let recipe = &self.recipes[id];
                    recipe.mode != "bake" || recipe.revision.is_some()
                })
                .then_some(&mut target.unavailable)
        })
    }

    fn clear_load_sites(&mut self) {
        for site in self.load_sites() {
            *site = None;
        }
    }

    // A single binding can keep its original scene and mesh diagnostics.
    // Otherwise report the set once. AXQ1 cannot identify a stale placement,
    // even when two placements refer to the same material or share a job.
    pub(in crate::cartridge::export) fn load_issue(&mut self, reason: &str) -> Option<Diagnostic> {
        let mut loads = self
            .targets
            .values()
            .flat_map(|t| &t.bindings)
            .map(|(_, _, id)| id)
            .filter(|id| self.recipes[*id].mode != "bake");
        let id = loads.next()?;
        let next = loads.next();
        let unique = next.into_iter().chain(loads).all(|other| other == id);
        let material = unique.then(|| id.clone());
        if next.is_none()
            && let Some(issue) = self.load_sites().flatten().next()
        {
            issue.detail.push(' ');
            issue.detail.push_str(reason);
            return None;
        }
        self.clear_load_sites();
        let name = material
            .as_ref()
            .map_or(String::new(), |id| format!(" for {id} (load)"));
        let detail = format!(
            "{reason} No verified material output is available{name}. Run ax-devkit qualify PROJECT_DIR to check all load-time materials together."
        );
        Some(Diagnostic {
            context: Some("materials"),
            record: material,
            ..Diagnostic::new("invalid", detail)
        })
    }
}

impl Selected {
    fn pack(self) -> Result<Packed, String> {
        let jobs = self.jobs;
        let mut bytes = VERSION.to_vec();
        bytes.extend(model::word(jobs.len())?);
        let mut index = BTreeMap::new();
        let mut calls = Vec::new();
        for (key, candidate) in jobs {
            index.insert(key, calls.len());
            bytes.extend(candidate.row);
            calls.push(candidate.call);
        }
        let mut sources = BTreeMap::<String, Vec<String>>::new();
        for (id, source) in self.modules {
            sources.entry(source).or_default().push(id);
        }
        let archive = Archive {
            sources: sources.into_iter().collect(),
            roots: self.roots,
            calls,
        };
        bytes.extend(bitcode::encode(&archive));
        let generators = archive
            .calls
            .iter()
            .map(|call| archive.roots[call.root as usize].id.clone())
            .collect();
        let sources = archive
            .sources
            .into_iter()
            .map(|(source, names)| (source.len(), names))
            .collect();
        drop((archive.calls, archive.roots));
        // Validate exactly what a moved cartridge will supply, in one
        // bounded compiler. No authored code executes in either direction.
        game::inspect_recipes(&bytes).map_err(String::from)?;
        Ok(Packed {
            bytes,
            generators,
            sources,
            indices: self
                .names
                .into_iter()
                .map(|(id, k)| (id, index[&k]))
                .collect(),
        })
    }
}

// Keep parameter numbers as exact IEEE bits on the private compiler pipe.
// The default JSON decimal reader can turn the value just below 1 into 1.
fn value(setting: &Setting) -> Value {
    match setting {
        Setting::Flag(b) => json!(b),
        Setting::Number(n) => json!(n.to_bits()),
        Setting::Vector(v) => json!(v.iter().copied().map(f64::to_bits).collect::<Vec<_>>()),
    }
}

pub(in crate::cartridge) fn inspection(reply: &[u8]) -> Option<Value> {
    fn restore(v: &mut Value) -> Option<()> {
        match v {
            Value::Number(n) => *n = serde_json::Number::from_f64(f64::from_bits(n.as_u64()?))?,
            Value::Array(a) => a.iter_mut().try_for_each(restore)?,
            Value::Object(o) => o.values_mut().try_for_each(restore)?,
            _ => {}
        }
        Some(())
    }
    let mut report: Value = serde_json::from_slice(reply).ok()?;
    for group in ["roots", "jobs"] {
        for item in report[group].as_array_mut()? {
            restore(item.get_mut("params")?)?;
        }
    }
    Some(report)
}

// In the isolated compiler only. Decode a bounded archive, reconstruct the
// same factories and check every call before returning declaration metadata.
// There is no project path, supplied bytecode or generator invocation here.
pub(crate) fn check_recipes(
    bytes: &[u8],
    prepare: bool,
    mut validate: impl FnMut(&str) -> Result<(Vec<u8>, Vec<u8>), String>,
) -> Result<Vec<u8>, String> {
    let table = Directory::read(bytes)?;
    let output_bytes = table.outputs()?.upload;
    let archive: Archive = bitcode::decode(table.archive).map_err(|_| "invalid recipe archive")?;
    if archive.calls.len() != table.rows.len() || bitcode::encode(&archive) != table.archive {
        return Err("invalid or noncanonical recipe archive".into());
    }
    let mut previous = "";
    let mut modules = BTreeMap::new();
    for (source, ids) in &archive.sources {
        if source.as_str() <= previous || ids.is_empty() || ids.windows(2).any(|s| s[0] >= s[1]) {
            return Err("empty, duplicate or unordered texture source".into());
        }
        previous = source;
        for id in ids {
            if !file_stem(id)
                || modules
                    .insert(id.as_str(), (source.as_str(), false))
                    .is_some()
            {
                return Err("invalid or duplicate texture module".into());
            }
        }
    }
    let hex = |digest: Hash| format!("{:x}", sha2::digest::Output::<Sha256>::from(digest));
    let mut programs = prepare::Programs::default();
    let mut compiled_sources = BTreeMap::<String, usize>::new();
    let mut keys = Vec::new();
    let mut roots = Vec::new();
    previous = "";
    for root in &archive.roots {
        if root.id.as_str() <= previous {
            return Err("duplicate or unordered generator".into());
        }
        previous = &root.id;
        let mut field = "";
        let mut params = BTreeMap::new();
        for (name, param, default) in &root.fields {
            if !valid_id(name) || name.as_str() <= field || !param.check(default) {
                return Err("invalid texture parameter schema".into());
            }
            field = name;
            if prepare {
                continue;
            }
            params.insert(
                name,
                json!({"type":param.kind,"default":value(default),
                       "min":param.min.map(f64::to_bits),"max":param.max.map(f64::to_bits)}),
            );
        }
        let (linked, closure, index) = link(
            &root.id,
            Game::COMPILER_INPUT,
            |id, _| {
                let (text, used) = modules
                    .get_mut(id)
                    .ok_or_else(|| format!("missing texture module {id}"))?;
                *used = true;
                Ok(Cow::Borrowed(*text))
            },
            |text| {
                if let Some(&index) = compiled_sources.get(text) {
                    return Ok(index);
                }
                let (driver, code) = validate(text)?;
                let index = programs.code.len();
                if index == 0 {
                    programs.driver = driver;
                }
                programs.code.push((text.len(), code));
                Ok(index)
            },
        )?;
        if Sha256::digest(&linked)[..] != root.linked {
            return Err("linked texture digest mismatch".into());
        }
        let length = linked.len();
        if index == compiled_sources.len() {
            compiled_sources.insert(linked, index);
        }
        programs.indices.push(index);
        keys.push(root.key(closure));
        if prepare {
            continue;
        }
        let compiled = programs.code[index].1.len();
        roots.push(json!({"id":root.id,"linked_bytes":length,"linked_sha256":hex(root.linked),
                          "closure_sha256":hex(closure),"compiled_bytes":compiled,"seeded":root.seeded,"params":params}));
    }
    if modules.values().any(|(_, used)| !used) {
        return Err("unreachable texture module".into());
    }

    let mut seen = vec![false; archive.roots.len()];
    let mut recipes = Vec::new();
    for (i, call) in archive.calls.iter().enumerate() {
        let (size, maps) = table.output(i)?;
        let index = call.root as usize;
        let root = archive.roots.get(index).ok_or("unknown texture root")?;
        seen[index] = true;
        if call.seed.is_some() != root.seeded
            || call.values.len() != root.fields.len()
            || !root
                .fields
                .iter()
                .zip(&call.values)
                .all(|((_, p, _), v)| p.check(v))
            || call.expected.len() != maps.0.count_ones() as usize
        {
            return Err("invalid effective texture settings or outputs".into());
        }
        let row = call.row(keys[index], size, maps);
        if row != table.rows[i] {
            return Err("texture recipe identity mismatch".into());
        }
        if prepare {
            continue;
        }
        let planes: BTreeMap<_, _> = maps
            .slots()
            .zip(&call.expected)
            .map(|(slot, hash)| (slot.name(), hex(*hash)))
            .collect();
        let params: BTreeMap<_, _> = root
            .fields
            .iter()
            .zip(&call.values)
            .map(|((key, ..), v)| (key, value(v)))
            .collect();
        recipes.push(json!({"generator":root.id, "size":size, "seed":call.seed,"params":params, "key":hex(row[9..].try_into().unwrap()),
                            "expected_rgba8_sha256":planes}));
    }
    if seen.contains(&false) {
        return Err("unreferenced texture root".into());
    }
    // Both export and inspect require a set that fits the same bounded
    // compiler channel as Play. Only Play receives the private chunks.
    let prepared = programs.reply(archive.roots, archive.calls)?;
    if prepare {
        return Ok(prepared);
    }
    serde_json::to_vec(
        &json!({"schema":VERSION[0],"texture_version":VERSION[1],"roots":roots,"jobs":recipes,
                         "module_count":modules.len(),"modules":modules.keys().collect::<Vec<_>>(),
                         "source_count":archive.sources.len(),"planned_rgba8_bytes":output_bytes}),
    )
    .map_err(|e| e.to_string())
}
