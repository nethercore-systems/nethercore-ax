//! Explicit generation from a saved material. Ordinary project reads never
//! run scripts. The isolated authoring caller selects the root and limits.
use super::super::{
    Diagnostic, SourceLimits,
    document::{self, Inputs},
    limited_input, modules,
};
use super::{Catalog, entries, number};
use crate::cartridge::generation::{self, Param, Slot};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, path::Path};
use toml_edit::{Document, Item};

const TOOL: &str = "ax-texture-1";

// Persist exact numeric inputs, including integer-valued doubles. Normalize
// signed zero as the guest does. Never hash the spelling or order of TOML.
#[derive(Serialize)]
enum Setting {
    Flag(bool),
    Number(f64),
    Vector(Vec<f64>),
}

impl Setting {
    // Only called after Catalog checks type, finiteness, shape and range.
    fn read(item: &Item) -> Self {
        let value = |v| number(v).unwrap() + 0.;
        if let Some(flag) = item.as_bool() {
            Self::Flag(flag)
        } else if let Some(vector) = item.as_array() {
            Self::Vector(vector.iter().map(value).collect())
        } else {
            Self::Number(value(item.as_value().unwrap()))
        }
    }

    fn param(&self) -> Param<'_> {
        match self {
            Self::Flag(b) => Param::Flag(*b),
            Self::Number(n) => Param::Number(*n),
            Self::Vector(v) => Param::Vector(v),
        }
    }
}

#[derive(Serialize)]
struct Settings {
    generator: String,
    size: [u32; 2],
    seed: Option<u32>,
    params: BTreeMap<String, Setting>,
    slots: Vec<&'static str>,
}

/// A single approved module closure and the effective settings of one material.
pub struct Selection {
    settings: Settings,
    layers: Vec<Slot>,
    linked: String,
    inputs: Sources,
    id: String,
    project: std::path::PathBuf,
    config: String,
    limits: SourceLimits,
    identity: [u8; 32],
}

impl Selection {
    pub fn generate(
        &self,
        load: &mut generation::Load<'_>,
    ) -> Result<generation::Batch, generation::Failure> {
        let params: Vec<_> = self
            .settings
            .params
            .iter()
            .map(|(k, v)| (k.as_str(), v.param()))
            .collect();
        load.generate(&[generation::Record {
            identity: self.identity,
            recipe: generation::Recipe {
                source: &self.linked,
                size: self.settings.size,
                seed: self.settings.seed,
                params: &params,
                layers: &self.layers,
            },
        }])
    }
}

/// Run inside the existing isolated authoring process. Link only the selected
/// root. A dependencies snapshot in the document never authorizes an import.
pub fn prepare(project: &Path, id: &str, limits: SourceLimits) -> Result<Selection, Diagnostic> {
    let limits = limits.bounded();
    let text = limited_input(project, "ax.toml", limits.input_bytes)?;
    select(project, id, limits, text)
}

fn select(
    project: &Path,
    id: &str,
    limits: SourceLimits,
    text: String,
) -> Result<Selection, Diagnostic> {
    let doc =
        Document::parse(text.as_str()).map_err(|e| Diagnostic::new("project", e.to_string()))?;
    let catalog = Catalog::read(doc.as_table())?;
    let recipe = catalog
        .recipes
        .get(id)
        .ok_or_else(|| Diagnostic::at("materials", id, "generator", "unknown material"))?;
    let (settings, layers) = resolve(
        doc.as_table().get("materials").unwrap().get(id).unwrap(),
        doc.as_table().get("generators").unwrap(),
        recipe,
    )?;
    let generator = settings.generator.as_str();
    let (linked, inputs) = Inputs::record(project, None, || {
        modules::link_entry(
            project,
            generator,
            "--@module texture 1",
            limits.code_bytes,
            None,
        )
        .map(|(source, ..)| source)
        .map_err(|why| Diagnostic::at("materials", id, "generator", &why))
    })?;
    let inputs = inputs.module_sources()?;
    let key = serde_json::to_vec(&(TOOL, &settings, &inputs))
        .map_err(|err| Diagnostic::new("materials", err.to_string()))?;
    Ok(Selection {
        id: id.into(),
        config: text,
        project: project.into(),
        limits,
        settings,
        layers,
        linked,
        inputs,
        identity: Sha256::digest(key).into(),
    })
}

fn resolve(
    item: &Item,
    generators: &Item,
    recipe: &super::Recipe,
) -> Result<(Settings, Vec<Slot>), Diagnostic> {
    let generator = item["generator"].as_str().unwrap();
    let schema = generators[generator].as_table_like().unwrap();
    let mut params = BTreeMap::new();
    for (key, field) in entries(schema, "params", Some(generator))? {
        let value = item
            .get("params")
            .and_then(|p| p.get(key))
            .unwrap_or(&field["default"]);
        params.insert(key.to_owned(), Setting::read(value));
    }
    let layers: Vec<_> = recipe.maps.slots().collect();
    let settings = Settings {
        generator: generator.to_owned(),
        size: recipe.size,
        seed: item.get("seed").map(|s| s.as_integer().unwrap() as u32),
        params,
        slots: layers.iter().map(|s| s.name()).collect(),
    };
    Ok((settings, layers))
}

// The checked-in object contains a canonical JSON receipt, LF, then the
// declaration-ordered RGBA8 planes. Only last_bake changes on publication.
type Sources = BTreeMap<String, (usize, [u8; 32])>;

#[derive(Serialize)]
struct Receipt<'a> {
    tool: &'static str,
    modules: &'a Sources,
    settings: &'a Settings,
    outputs: BTreeMap<&'static str, [u8; 32]>,
}

fn receipt(
    settings: &Settings,
    modules: &Sources,
    layers: &[generation::Layer],
) -> Result<Vec<u8>, String> {
    serde_json::to_vec(&Receipt {
        tool: TOOL,
        modules,
        settings,
        outputs: layers
            .iter()
            .map(|layer| (layer.slot.name(), Sha256::digest(&layer.bytes).into()))
            .collect(),
    })
    .map_err(|e| e.to_string())
}

// One project ID for the entire set. The receipt uses full SHA-256 digests.
fn revision(digest: &sha2::digest::Output<Sha256>) -> String {
    format!("b{}", &format!("{digest:x}")[..31])
}

fn unchanged(root: &Path, sources: &Sources, limit: usize) -> Result<(), String> {
    // Match modules::Linker. Each file has a host allowance and the whole
    // dependency closure must fit the compiler input.
    let mut remaining = crate::game::Game::COMPILER_INPUT;
    for (name, (size, hash)) in sources {
        if !name.strip_suffix(".luau").is_some_and(super::file_stem) {
            return Err("invalid source list".into());
        }
        if *size > limit.min(remaining) {
            return Err(format!("{name} exceeds the source allowance"));
        }
        document::verify_content(&root.join(name), name, *size, hash, Default::default())
            .map_err(|e| e.detail)?;
        document::observe_input(root, name, *size, || *hash).map_err(|e| e.detail)?;
        remaining -= size;
    }
    Ok(())
}

fn set_revision(text: &str, id: &str, key: &str) -> Result<String, String> {
    let doc = Document::parse(text).map_err(|e| e.to_string())?;
    let item = &doc["materials"][id];
    let mut updated = text.to_owned();
    let quoted = format!("\"{key}\"");
    if let Some(span) = item.get("last_bake").and_then(Item::span) {
        updated.replace_range(span, &quoted);
    } else if let Some(table) = item.as_inline_table() {
        // A dotted child in an inline table has no braces of its own.
        let (container, prefix) = if table.is_dotted() {
            (&doc["materials"], format!("{id}."))
        } else {
            (item, String::new())
        };
        let at = container.span().ok_or("missing inline material")?.start + 1;
        updated.insert_str(at, &format!(" {prefix}last_bake = {quoted}, "));
    } else {
        // Reuse the exact dotted prefix, including quotes, on the same table.
        let at = item
            .as_table()
            .and_then(|t| t.key("generator"))
            .and_then(|k| k.span())
            .ok_or("missing generator")?
            .start;
        let prefix = text[..at].rsplit('\n').next().unwrap();
        let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
        updated.insert_str(at, &format!("last_bake = {quoted}{eol}{prefix}"));
    }
    let verified = Document::parse(updated.as_str()).map_err(|e| e.to_string())?;
    if verified["materials"][id]
        .get("last_bake")
        .and_then(Item::as_str)
        != Some(key)
    {
        return Err("cannot update the material reference".into());
    }
    Ok(updated)
}

impl Selection {
    /// Explicit generation only. Publish one immutable set before switching
    /// the document reference. A lost race leaves the old revision readable.
    pub fn bake(self, load: &mut generation::Load<'_>) -> Result<String, String> {
        self.write(load, None).map(|(key, _)| key)
    }

    // A tool can have an uncommitted document. Compare against the original
    // on disk, then let the tool publish the updated text with its other edits
    // only after a successful export. Never save an intermediate revision.
    fn write(
        self,
        load: &mut generation::Load<'_>,
        original: Option<&str>,
    ) -> Result<(String, String), String> {
        let batch = self.generate(load).map_err(|e| {
            use generation::Problem;
            let reason = match &e.problem {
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
            format!(
                "{} failed for {}. {reason}. {}",
                e.contributor,
                self.id,
                e.remedy()
            )
        })?;
        let layers = batch.layers(0).unwrap();
        let mut bytes = receipt(&self.settings, &self.inputs, layers)?;
        let len = layers
            .iter()
            .try_fold(bytes.len() + 1, |n, layer| n.checked_add(layer.bytes.len()))
            .ok_or("output overflow")?;
        if len > self.limits.artwork_bytes {
            return Err("insufficient host space for the baked material".into());
        }
        bytes
            .try_reserve_exact(len - bytes.len())
            .map_err(|_| "insufficient bake workspace")?;
        bytes.push(b'\n');
        for layer in layers {
            bytes.extend_from_slice(&layer.bytes);
        }
        drop(batch);
        let digest = Sha256::digest(&bytes);
        let key = revision(&digest);
        let name = format!("{key}.axbake");
        let file = self.project.join(&name);
        let updated = set_revision(&self.config, &self.id, &key)?;
        if updated.len() > self.limits.input_bytes {
            return Err("updated document exceeds host allowance".into());
        }
        let verify = || {
            if limited_input(&self.project, "ax.toml", self.limits.input_bytes)
                .map_err(|e| e.detail)?
                != original.unwrap_or(&self.config)
            {
                return Err("ax.toml changed during bake".into());
            }
            unchanged(&self.project, &self.inputs, self.limits.code_bytes)?;
            load.check().map_err(|e| format!("bake stopped: {e:?}"))
        };
        if !file.try_exists().map_err(|e| e.to_string())? {
            super::super::publication::replace(&file, &bytes, false, |e| e, verify)?;
        }
        drop(bytes);
        let commit = || {
            document::verify_content(&file, &name, len, digest.as_ref(), Default::default())
                .map_err(|e| {
                    format!(
                        "{}. Restore {name} or move it aside and bake again.",
                        e.detail
                    )
                })?;
            document::observe_input(&self.project, &name, len, || digest.into())
                .map_err(|e| e.detail)?;
            verify()
        };
        if original.is_some() || updated == self.config {
            commit()?;
        } else {
            super::super::publication::replace(
                &self.project.join("ax.toml"),
                updated.as_bytes(),
                true,
                |e| e,
                commit,
            )?;
        }
        Ok((key, updated))
    }
}

pub(in crate::cartridge::export) fn stage_edit(
    project: &Path,
    id: &str,
    limits: SourceLimits,
    original: &str,
    candidate: &str,
    load: &mut generation::Load<'_>,
) -> Result<(String, String), Diagnostic> {
    select(project, id, limits, candidate.to_owned())?
        .write(load, Some(original))
        .map_err(|why| Diagnostic::at("materials", id, "last_bake", &why))
}

fn read_revision(
    project: &Path,
    key: &str,
    settings: &Settings,
    slots: &[Slot],
    limit: usize,
    code: usize,
) -> Result<Vec<generation::Layer>, String> {
    let name = format!("{key}.axbake");
    let bytes = super::super::artwork_file(project, &name, "bake", limit).map_err(|e| e.detail)?;
    if revision(&Sha256::digest(&bytes)) != key {
        return Err(format!("damaged {name}. Restore it or move it aside"));
    }
    let [w, h] = settings.size;
    let stride = (w as usize)
        .checked_mul(h as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or("image too large")?;
    let split = slots
        .len()
        .checked_mul(stride)
        .and_then(|n| bytes.len().checked_sub(n))
        .ok_or("incomplete pixel set")?;
    let (header, pixels) = bytes.split_at(split);
    let header = header.strip_suffix(b"\n").ok_or("wrong image shape")?;
    // Read only the source list. Everything else must match fresh encoding
    // from the selected settings and the actual image bytes, including order.
    #[derive(serde::Deserialize)]
    struct SourceList {
        modules: Sources,
    }
    let sources = serde_json::from_slice::<SourceList>(header)
        .map_err(|_| "invalid bake record")?
        .modules;
    if !sources.contains_key(&format!("{}.luau", settings.generator)) {
        return Err("generator changed".into());
    }
    unchanged(project, &sources, code)?;
    let mut layers = Vec::new();
    for (&slot, plane) in slots.iter().zip(pixels.chunks_exact(stride)) {
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(stride)
            .map_err(|_| "insufficient host memory")?;
        bytes.extend_from_slice(plane);
        layers.push(generation::Layer {
            slot,
            size: settings.size,
            bytes,
        });
    }
    if receipt(settings, &sources, &layers)? != header {
        return Err("settings, tool or output changed".into());
    }
    Ok(layers)
}

pub(in crate::cartridge::export) type Baked = BTreeMap<String, Vec<generation::Layer>>;

impl Catalog {
    // Resolve only selected baked assets. Loading or saving an editable
    // document neither requires fresh products nor executes a module.
    pub(in crate::cartridge::export) fn baked(
        &self,
        root: &Path,
        config: &str,
        limits: SourceLimits,
    ) -> Result<Baked, Diagnostic> {
        let mut products = Baked::new();
        if self.targets.is_empty()
            || self
                .targets
                .values()
                .any(|usage| usage.unavailable.is_some())
        {
            return Ok(products);
        }
        let doc = Document::parse(config).map_err(|e| Diagnostic::new("project", e.to_string()))?;
        // The host grants each source independently. Only the planes from
        // previous products stay in memory until the shared image pass.
        let mut remaining = super::super::workspace();
        for (_, _, id) in self.targets.values().flat_map(|usage| &usage.bindings) {
            let recipe = &self.recipes[id];
            if products.contains_key(id) {
                continue;
            }
            let item = &doc["materials"][id];
            let key = recipe
                .revision
                .as_deref()
                .expect("all targets have revisions");
            let (settings, layers) = resolve(item, &doc["generators"], recipe)?;
            let output = read_revision(
                root,
                key,
                &settings,
                &layers,
                remaining.min(limits.artwork_bytes),
                limits.code_bytes,
            )
            .map_err(|reason| {
                Diagnostic::at(
                    "materials",
                    id,
                    "last_bake",
                    &format!("{id}: {reason}. Bake this material again."),
                )
            })?;
            for layer in &output {
                remaining -= layer.bytes.len();
            }
            products.insert(id.clone(), output);
        }
        Ok(products)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cartridge::budget::{Budgets, Pool};
    use std::fs;

    #[test]
    fn only_the_selected_reference_changes() {
        for (before, after) in [
            (
                "[materials.x]\r\n  generator='g' # keep",
                "[materials.x]\r\n  last_bake = \"b1\"\r\n  generator='g' # keep",
            ),
            (
                "materials.'x'.generator='g'",
                "materials.'x'.last_bake = \"b1\"\nmaterials.'x'.generator='g'",
            ),
            (
                "materials = {y = {}, 'x'.generator='g', x.version=1}",
                "materials = { x.last_bake = \"b1\", y = {}, 'x'.generator='g', x.version=1}",
            ),
            (
                "materials.x={generator='g'}",
                "materials.x={ last_bake = \"b1\", generator='g'}",
            ),
            (
                "[materials.x]\nlast_bake='old' # keep",
                "[materials.x]\nlast_bake=\"b1\" # keep",
            ),
        ] {
            let text = set_revision(before, "x", "b1").unwrap();
            assert_eq!(text, after);
            assert_eq!(set_revision(&text, "x", "b1").unwrap(), text);
        }
    }

    #[test]
    fn selected_settings_and_imports() {
        crate::ax_compile_worker();
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let mut limits = SourceLimits::from(usize::MAX);
        limits.code_bytes = 0;
        for file in ["checker", "grid", "rgba8", "paint"] {
            let name = format!("{file}.luau");
            let bytes =
                fs::copy(Path::new("authoring/textures").join(&name), root.join(name)).unwrap();
            limits.code_bytes = limits.code_bytes.max(bytes as usize);
        }
        let config = root.join("ax.toml");
        let project = fs::read_to_string("examples/winch/ax.toml").unwrap()
            + r#"
[generators.checker]
version = 1
[generators.checker.params]
cells = { type = "integer", default = 2, min = 2, max = 64 }
light = { type = "integer", default = [255, 255, 240, 255], min = 0, max = 255 }
dark = { type = "integer", default = [18, 24, 40, 255], min = 0, max = 255 }

[materials.scale]
generator = "checker"
mode = "bake"
version = 1
width = 4
height = 4
layers = { orm = "rgba8", base = "rgba8" }
"#;
        fs::write(&config, &project).unwrap();
        let prepare = || super::prepare(root, "scale", limits);
        let normal = prepare().unwrap();
        assert!(normal.inputs.values().map(|(n, _)| n).sum::<usize>() > limits.code_bytes);
        assert!(unchanged(root, &normal.inputs, limits.code_bytes - 1).is_err());
        let pools = Budgets::new(32 << 20);
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut host = generation::Load::new(
            &pools,
            generation::Limits {
                records: 8,
                work: 1_000_000,
                heap: 2 << 20,
                watchdog: crate::host::FIXTURE_WATCHDOG,
            },
            cancel.clone(),
        );
        let a = normal.generate(&mut host).unwrap();
        let base = a.layer(0, Slot::Base).unwrap();
        assert_eq!(&base[4..8], [18, 24, 40, 255]);
        let change = |cells| {
            fs::write(
                &config,
                format!("{project}params = {{ cells = {cells} }}\n"),
            )
            .unwrap()
        };
        change(2);
        assert_eq!(normal.identity, prepare().unwrap().identity);
        let key = prepare().unwrap().bake(&mut host).unwrap();
        let saved = fs::read_to_string(&config).unwrap();
        let prior = fs::read(root.join(format!("{key}.axbake"))).unwrap();
        let edited = saved.replace("cells = 2", "cells = 4");
        fs::write(&config, &edited).unwrap();
        cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(prepare().unwrap().bake(&mut host).is_err());
        cancel.store(false, std::sync::atomic::Ordering::Relaxed);
        let occupied = root.join("ax.toml.partial");
        fs::write(&occupied, b"existing edit").unwrap();
        assert!(prepare().unwrap().bake(&mut host).is_err());
        assert_eq!(fs::read(&occupied).unwrap(), b"existing edit");
        fs::remove_file(occupied).unwrap();
        assert_eq!(fs::read_to_string(&config).unwrap(), edited);
        assert_eq!(fs::read(root.join(format!("{key}.axbake"))).unwrap(), prior);
        assert_ne!(prepare().unwrap().bake(&mut host).unwrap(), key);
        change(4);
        let dense = prepare().unwrap();
        assert_ne!(normal.identity, dense.identity);
        let b = dense.generate(&mut host).unwrap();
        assert_eq!(&b.layer(0, Slot::Base).unwrap()[4..8], [255, 255, 240, 255]);
        assert_eq!(a.layer(0, Slot::Orm), b.layer(0, Slot::Orm));
        change(65);
        assert!(prepare().is_err());
        change(4);
        let helper = root.join("rgba8.luau");
        fs::write(
            &helper,
            fs::read_to_string(&helper).unwrap() + "\n-- revision\n",
        )
        .unwrap();
        assert_ne!(
            dense.identity,
            super::prepare(root, "scale", usize::MAX.into())
                .unwrap()
                .identity
        );
        fs::remove_file(helper).unwrap();
        assert!(prepare().is_err());
        assert_eq!(pools.usage(Pool::Temporary).live, 0);
    }
}
