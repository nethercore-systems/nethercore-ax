//! Reading a recipe or binding never opens its generator or bake.
pub mod bake;
pub(in crate::cartridge) mod transport;
use super::{Diagnostic, file_stem, mesh, model, scene::number, valid_id};
use crate::cartridge::{
    generation::{Layer, Param, Slot},
    reader::MaterialRef,
};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use toml_edit::{Item, TableLike};

pub(super) const DEFAULT_MODE: &str = "load";

#[derive(Clone, Copy, bitcode::Encode, bitcode::Decode, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Boolean,
    Number,
    Integer,
}

// Keep the schema here. Defaults are editable values in the document itself.
#[derive(Clone, Copy, bitcode::Encode, bitcode::Decode, PartialEq)]
struct Parameter {
    kind: Kind,
    vector: Option<usize>,
    min: Option<f64>,
    max: Option<f64>,
}

// Persist exact numeric inputs, including integer-valued doubles. Normalize
// signed zero as the guest does. Never hash the spelling or order of TOML.
#[derive(bitcode::Encode, bitcode::Decode, Serialize, PartialEq)]
enum Setting {
    Flag(bool),
    Number(f64),
    Vector(Vec<f64>),
}

impl Setting {
    fn read(item: &Item) -> Option<Self> {
        let value = |v| number(v).map(|n| n + 0.);
        Some(if let Some(flag) = item.as_bool() {
            Self::Flag(flag)
        } else if let Some(vector) = item.as_array() {
            if vector.len() > 4 {
                return None;
            }
            Self::Vector(vector.iter().map(value).collect::<Option<_>>()?)
        } else {
            Self::Number(value(item.as_value()?)?)
        })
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

impl Parameter {
    fn accepts(&self, item: &Item) -> bool {
        Setting::read(item).is_some_and(|v| self.check(&v))
    }

    // Use one contract for defaults and overrides in projects and cartridges.
    fn check(&self, value: &Setting) -> bool {
        let finite = |n: f64| n.is_finite() && n.to_bits() != (-0.0_f64).to_bits();
        if !self.min.is_none_or(finite) || !self.max.is_none_or(finite) {
            return false;
        }
        let component = |n: f64| {
            finite(n)
                && self.kind != Kind::Boolean
                && (self.kind != Kind::Integer || n.fract() == 0.)
                && self.min.is_none_or(|lo| n >= lo)
                && self.max.is_none_or(|hi| n <= hi)
        };
        match value {
            Setting::Flag(_) => {
                self.kind == Kind::Boolean
                    && self.vector.is_none()
                    && self.min.is_none()
                    && self.max.is_none()
            }
            Setting::Number(n) => self.vector.is_none() && component(*n),
            Setting::Vector(v) => {
                (2..=4).contains(&v.len())
                    && self.vector == Some(v.len())
                    && v.iter().copied().all(component)
            }
        }
    }
}

#[derive(Default, PartialEq)]
struct Generator {
    seeded: bool,
    dependencies: BTreeSet<String>,
    params: BTreeMap<String, Parameter>,
}

fn entries<'a>(
    parent: &'a dyn TableLike,
    section: &'static str,
    id: Option<&str>,
) -> Result<impl Iterator<Item = (&'a str, &'a Item)>, Diagnostic> {
    let table = parent
        .get(section)
        .map(|item| {
            item.as_table_like().ok_or_else(|| {
                Diagnostic::located(section, id, section, format!("expected a {section} table"))
            })
        })
        .transpose()?;
    Ok(table.into_iter().flat_map(|t| t.iter()))
}

fn row<'a>(
    section: &'static str,
    id: &str,
    item: &'a Item,
    fields: &[&str],
) -> Result<&'a dyn TableLike, Diagnostic> {
    let error = |key, why| Diagnostic::at(section, id, key, why);
    if !valid_id(id) {
        return Err(error("id", "expected a project ID"));
    }
    let table = item
        .as_table_like()
        .ok_or_else(|| error(section, "expected a table"))?;
    for (key, _) in table.iter() {
        if !fields.contains(&key) {
            return Err(error(key, "unknown field"));
        }
    }
    Ok(table)
}

fn generator(id: &str, item: &Item) -> Result<Generator, Diagnostic> {
    let table = row(
        "generators",
        id,
        item,
        &["version", "seeded", "dependencies", "params"],
    )?;
    let error = |key, why| Diagnostic::at("generators", id, key, why);
    if !file_stem(id) {
        return Err(error("id", "expected a texture module ID"));
    }
    if table.get("version").and_then(Item::as_integer) != Some(1) {
        return Err(error("version", "expected texture version 1"));
    }
    let mut generator = Generator::default();
    if let Some(item) = table.get("seeded") {
        generator.seeded = item
            .as_bool()
            .ok_or_else(|| error("seeded", "expected a boolean"))?;
    }
    if let Some(item) = table.get("dependencies") {
        let invalid = || {
            error(
                "dependencies",
                "expected distinct imported module IDs, excluding the root",
            )
        };
        for value in item.as_array().ok_or_else(invalid)? {
            let dep = value
                .as_str()
                .filter(|s| file_stem(s) && *s != id)
                .ok_or_else(invalid)?;
            if !generator.dependencies.insert(dep.to_owned()) {
                return Err(invalid());
            }
        }
    }
    for (name, item) in entries(table, "params", Some(id))? {
        let declaration =
            row("params", name, item, &["type", "default", "min", "max"]).map_err(|e| {
                Diagnostic::located("params", Some(id), name, format!("{id}.{}", e.detail))
            })?;
        let bound = |key: &str| {
            declaration
                .get(key)
                .map(|item| {
                    item.as_value()
                        .and_then(number)
                        .map(|n| n + 0.)
                        .ok_or_else(|| error(name, "expected a finite bound"))
                })
                .transpose()
        };
        let min = bound("min")?;
        let max = bound("max")?;
        let default = declaration
            .get("default")
            .ok_or_else(|| error(name, "expected a parameter default"))?;
        let kind = match declaration.get("type").and_then(Item::as_str) {
            Some("boolean") if min.is_none() && max.is_none() => Kind::Boolean,
            Some("number") => Kind::Number,
            Some("integer") => Kind::Integer,
            _ => {
                return Err(error(
                    name,
                    "expected boolean without bounds, number or integer",
                ));
            }
        };
        let param = Parameter {
            kind,
            vector: default.as_array().map(|a| a.len()),
            min,
            max,
        };
        if !param.accepts(default) {
            return Err(error(
                name,
                "expected an in-range default of the declared type, scalar or 2-4 components",
            ));
        }
        generator.params.insert(name.to_owned(), param);
    }
    Ok(generator)
}

fn positive(item: &Item) -> Option<u32> {
    u32::try_from(item.as_integer()?).ok().filter(|&n| n != 0)
}

struct Recipe {
    revision: Option<String>,
    mode: &'static str,
    size: [u32; 2],
    maps: mesh::Maps,
}

fn recipe(
    id: &str,
    item: &Item,
    generators: &BTreeMap<String, Generator>,
) -> Result<Recipe, Diagnostic> {
    let table = row(
        "materials",
        id,
        item,
        &[
            "generator",
            "version",
            "mode",
            "last_bake",
            "width",
            "height",
            "seed",
            "layers",
            "params",
        ],
    )?;
    let error = |key, why| Diagnostic::at("materials", id, key, why);
    let generator = table
        .get("generator")
        .and_then(Item::as_str)
        .and_then(|name| generators.get(name))
        .ok_or_else(|| error("generator", "expected an ID declared in [generators]"))?;
    if table.get("version").and_then(Item::as_integer) != Some(1) {
        return Err(error("version", "expected texture version 1"));
    }
    let mode = match table.get("mode").map(Item::as_str) {
        None | Some(Some("load")) => DEFAULT_MODE,
        Some(Some("bake")) => "bake",
        _ => return Err(error("mode", "expected load or bake")),
    };
    if let Some(revision) = table.get("last_bake")
        && !revision.as_str().is_some_and(valid_id)
    {
        return Err(error("last_bake", "expected a bake revision ID"));
    }
    match (generator.seeded, table.get("seed")) {
        (false, None) => {}
        (true, Some(seed)) if seed.as_integer().is_some_and(|n| u32::try_from(n).is_ok()) => {}
        (true, _) => return Err(error("seed", "expected an explicit u32 seed")),
        _ => return Err(error("seed", "the declared generator does not take a seed")),
    }
    let size = |key| {
        table
            .get(key)
            .and_then(positive)
            .ok_or_else(|| error(key, "expected a positive u32 dimension"))
    };
    let size = [size("width")?, size("height")?];
    let texels = u64::from(size[0]) * u64::from(size[1]);
    let layers = table
        .get("layers")
        .and_then(Item::as_table_like)
        .filter(|t| !t.is_empty())
        .ok_or_else(|| error("layers", "declare at least one RGBA8 output"))?;
    let mut maps = mesh::Maps::default();
    for (slot, format) in layers.iter() {
        let Some(named) = Slot::ALL
            .iter()
            .find(|s| s.name() == slot)
            .filter(|_| format.as_str() == Some("rgba8"))
        else {
            return Err(error(slot, "expected a named rgba8 material layer"));
        };
        maps.0 |= 1 << *named as u8;
    }
    texels
        .checked_mul(4 * layers.len() as u64)
        .ok_or_else(|| error("layers", "output byte count overflows"))?;
    for (key, item) in entries(table, "params", Some(id))? {
        let param = generator
            .params
            .get(key)
            .ok_or_else(|| error(key, "undeclared parameter"))?;
        if !param.accepts(item) {
            return Err(error(
                key,
                "parameter violates the declared type, shape or range",
            ));
        }
    }
    Ok(Recipe {
        revision: table
            .get("last_bake")
            .and_then(Item::as_str)
            .map(String::from),
        mode,
        size,
        maps,
    })
}

fn resolve(
    item: &Item,
    generators: &Item,
    recipe: &Recipe,
) -> Result<(Settings, Vec<Slot>), Diagnostic> {
    let generator = item["generator"].as_str().unwrap();
    let schema = generators[generator].as_table_like().unwrap();
    let mut params = BTreeMap::new();
    for (key, field) in entries(schema, "params", Some(generator))? {
        let value = item
            .get("params")
            .and_then(|p| p.get(key))
            .unwrap_or(&field["default"]);
        params.insert(
            key.to_owned(),
            Setting::read(value).expect("validated setting"),
        );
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

pub(super) type Targets = BTreeMap<u32, mesh::Maps>;

pub(super) struct Usage {
    pub slots: Targets,
    pub unavailable: Option<Diagnostic>,
    pub opaque: BTreeSet<u32>,
    bindings: Vec<(u8, u32, String)>,
}

// Only a producer which has validated the complete product may supply these
// layers. In particular, a saved last_bake ID is never such a product.
pub(super) type Products<'a> = BTreeMap<String, &'a [Layer]>;

#[derive(Default)]
pub(in crate::cartridge) struct Catalog {
    generators: BTreeMap<String, Generator>,
    recipes: BTreeMap<String, Recipe>,
    pub(super) targets: BTreeMap<String, Usage>,
}

impl Catalog {
    pub(super) fn read(root: &dyn TableLike) -> Result<Self, Diagnostic> {
        let mut catalog = Self::default();
        for (id, item) in entries(root, "generators", None)? {
            catalog
                .generators
                .insert(id.to_owned(), generator(id, item)?);
        }
        for (id, item) in entries(root, "materials", None)? {
            catalog
                .recipes
                .insert(id.to_owned(), recipe(id, item, &catalog.generators)?);
        }
        Ok(catalog)
    }

    pub(super) fn same_generators(&self, other: &Self) -> bool {
        self.generators == other.generators
    }

    pub(in crate::cartridge) fn bind(
        &mut self,
        record: u8,
        id: &str,
        mesh: &str,
        item: &Item,
    ) -> Result<(), Diagnostic> {
        let error = |why: &str| Diagnostic::at("record", id, "materials", why);
        let slots = item
            .as_table_like()
            .ok_or_else(|| error("expected material slots such as { 1 = \"landing\" }"))?;
        if mesh.is_empty() && !slots.is_empty() {
            return Err(error("a material needs a mesh"));
        }
        for (slot, value) in slots.iter() {
            let Some(slot) = slot
                .parse::<u32>()
                .ok()
                .filter(|&i| i > 0 && i.to_string() == slot)
            else {
                return Err(error("material slots must be positive decimal integers"));
            };
            let (material, recipe) = value
                .as_str()
                .and_then(|name| self.recipes.get_key_value(name))
                .ok_or_else(|| error(&format!("unknown material at slot {slot}")))?;
            let usage = self
                .targets
                .entry(mesh.to_owned())
                .or_insert_with(|| Usage {
                    slots: Targets::new(),
                    opaque: BTreeSet::new(),
                    bindings: Vec::new(),
                    unavailable: None,
                });
            if (recipe.mode == "bake" && recipe.revision.is_none())
                || (usage.unavailable.is_none() && recipe.mode == DEFAULT_MODE)
            {
                let step = if recipe.mode == "bake" {
                    "Bake this material first."
                } else {
                    "Run ax-devkit qualify PROJECT_DIR or bake explicitly."
                };
                usage.unavailable = Some(error(&format!(
                    "slot {slot} uses {material} ({}). No verified material output is available. {step}",
                    recipe.mode
                )));
            }
            usage.slots.entry(slot).or_default().0 |= recipe.maps.0;
            usage.bindings.push((record, slot, material.clone()));
        }
        Ok(())
    }

    pub(super) fn pack(
        &self,
        products: Products<'_>,
        generated: &transport::Packed,
        first: usize,
        images: &mut mesh::ImageBank,
    ) -> Result<Vec<u8>, String> {
        if self.targets.is_empty() {
            return Ok(Vec::new());
        }
        let mut assignments: Vec<_> =
            self.targets
                .values()
                .flat_map(|usage| {
                    usage.bindings.iter().map(|&(record, slot, ref id)| {
                        (record, slot, id, usage.opaque.contains(&slot))
                    })
                })
                .collect();
        assignments.sort_unstable();
        let ids: BTreeSet<_> = assignments.iter().map(|row| row.2).collect();
        let mut bytes = model::word(ids.len())?.to_vec();
        let mut indices = BTreeMap::new();
        for (index, id) in ids.into_iter().enumerate() {
            let Recipe { size, maps, .. } = self.recipes[id];
            indices.insert(id, index);
            bytes.extend(model::word(id.len())?);
            bytes.extend_from_slice(id.as_bytes());
            if let Some(&job) = generated.indices.get(id) {
                bytes.extend([maps.0, 1]);
                bytes.extend(model::word(job)?);
                bytes.extend(size.into_iter().flat_map(u32::to_le_bytes));
                continue;
            }
            let product = products
                .get(id)
                .ok_or_else(|| format!("missing material output {id}"))?;
            let mut layers = Vec::new();
            for slot in maps.slots() {
                let error = || {
                    format!(
                        "material {id}.{}: expected one {}x{} RGBA8 output",
                        slot.name(),
                        size[0],
                        size[1]
                    )
                };
                let layer = product
                    .iter()
                    .find(|layer| layer.slot == slot && layer.size == size)
                    .ok_or_else(error)?;
                layers.push(layer.bytes.as_slice());
            }
            if product.len() != layers.len() {
                return Err(format!("material {id}: duplicate or undeclared layer"));
            }
            bytes.extend([maps.0, 0]); // ordinary RGBA8 layers
            let (_, local) = images
                .write_header(
                    &mut bytes,
                    first + index,
                    mesh::ImageSource {
                        size,
                        layer_sizes: Vec::new(),
                        layers,
                    },
                    Some(maps.apply(None)),
                )
                .map_err(|why| format!("material {id}: {why}"))?;
            for layer in local {
                bytes.extend_from_slice(layer);
            }
        }
        if !generated.bytes.is_empty() {
            bytes.extend(model::word(generated.bytes.len())?);
            bytes.extend_from_slice(&generated.bytes);
        }
        for (record, slot, id, opaque) in assignments {
            bytes.push(record);
            bytes.extend(slot.to_le_bytes());
            bytes.extend(MaterialRef::encode(
                indices[id],
                opaque && self.recipes[id].maps.contains(Slot::Base),
            )?);
        }
        Ok(bytes)
    }
}

#[cfg(test)]
fn winch_project(root: &std::path::Path, left: &str, right: &str) -> String {
    use std::{fs, path::Path};
    crate::ax_compile_worker();
    let game = Path::new("examples/winch");
    fs::create_dir(root.join("crane")).unwrap();
    fs::create_dir(root.join("lamp")).unwrap();
    fs::copy(game.join("crane/mesh.glb"), root.join("crane/mesh.glb")).unwrap();
    fs::copy(
        "examples/pickup/globe/mesh.json",
        root.join("lamp/mesh.json"),
    )
    .unwrap();
    let entry = fs::read_to_string(game.join("main.luau")).unwrap();
    fs::write(
        root.join("main.luau"),
        entry.replace(
            "materials = {Ivory",
            "material = stand.material, materials = {Ivory",
        ),
    )
    .unwrap();
    let mut source = fs::read_to_string(game.join("ax.toml")).unwrap();
    for (side, id) in [("left", left), ("right", right)] {
        let header = format!("[scene.records.{side}]");
        source = source.replace(
            &header,
            &format!("{header}\nmaterials = {{ 2 = \"{id}\" }}"),
        );
    }
    source
}

#[test]
fn winch_placements_share_geometry_but_select_their_own_finish() {
    use crate::{
        cartridge::{
            budget::{Budgets, CartridgeSlot, Pool},
            inspect_mesh,
        },
        game::{Delivery, Game},
    };
    use std::fs;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let common = winch_project(root, "red", "red")
        + r#"
[generators.flags]
version = 1
seeded = true
[materials.red]
generator = "flags"
version = 1
seed = 1
width = 2
height = 2
layers = { base = "rgba8" }
[materials.green]
generator = "flags"
version = 1
seed = 2
width = 2
height = 2
layers = { base = "rgba8" }
"#;

    let pools = Budgets::new(32 << 20);
    let batch = super::textures::winch_flags(root, &pools);
    let manifest = root.join("ax.toml");
    let baked = common.replace(
        "generator = \"flags\"",
        "generator = \"flags\"\nmode = \"bake\"",
    );
    fs::write(&manifest, &baked).unwrap();
    let mut host = crate::cartridge::generation::Load::new(
        &pools,
        crate::cartridge::generation::Limits {
            records: 8,
            work: 1_000_000,
            heap: 2 << 20,
            watchdog: crate::host::FIXTURE_WATCHDOG,
        },
        Default::default(),
    );
    let prepare = |name: &str| bake::prepare(root, name, usize::MAX.into()).unwrap();
    let red_key = prepare("red").bake(&mut host).unwrap();
    let green_key = prepare("green").bake(&mut host).unwrap();
    assert_ne!(red_key, green_key);
    let current = fs::read_to_string(&manifest).unwrap();
    assert_eq!(red_key, prepare("red").bake(&mut host).unwrap());
    assert_eq!(fs::read_to_string(&manifest).unwrap(), current);
    let stored = root.join(format!("{red_key}.axbake"));
    let original = fs::read(&stored).unwrap();
    let first = super::build(root).unwrap();
    let summary = first.report().to_string();
    assert!(summary.contains(&format!(
        "material id=red mode=bake owned_pixels=16 original={} compiled=",
        original.len()
    )));
    assert!(!summary.contains("material id=green"));
    let mut tip = String::new();
    first.report().materials.advice(&mut tip).unwrap();
    assert!(tip.contains("materials.red") && tip.contains("rebake"));

    // Two selected IDs, one baked file and one stored layer. The first
    // material in the directory owns the pixels regardless of draw order.
    let shared = current
        .replacen("2 = \"red\"", "2 = \"green\"", 1)
        .replace("seed = 2", "seed = 1")
        .replace(&green_key, &red_key);
    fs::write(&manifest, shared).unwrap();
    let summary = super::build(root).unwrap().to_string();
    assert!(summary.contains("id=green mode=bake owned_pixels=16"));
    assert!(summary.contains("id=red mode=bake owned_pixels=0 source_alias=green base_alias=material.green/layer.1 original=shared"));

    // With one valid binding, point to the other placement if its producer is missing.
    let mixed = current
        .replacen("2 = \"red\"", "2 = \"green\"", 1)
        .replace(&format!("last_bake = \"{red_key}\""), "");
    fs::write(&manifest, mixed).unwrap();
    let missing = super::build(root).err().unwrap();
    assert!(
        missing.contains("right") && missing.contains("red (bake)") && missing.contains("Bake"),
        "{missing}"
    );
    fs::write(&manifest, &current).unwrap();
    let mut bad = original.clone();
    *bad.last_mut().unwrap() ^= 1;
    fs::write(&stored, &bad).unwrap();
    let broken = super::build(root).err().unwrap();
    assert!(broken.contains("red") && broken.contains("move it aside"));
    assert!(prepare("red").bake(&mut host).is_err());
    assert_eq!(fs::read(&stored).unwrap(), bad);
    assert_eq!(fs::read_to_string(&manifest).unwrap(), current);
    let check = super::validate(root, None, false).project.unwrap();
    assert_eq!(check.issues.len(), 1);
    assert_eq!(check.issues[0].detail, broken);
    fs::write(
        &manifest,
        current.replace("mode = \"bake\"", "mode = \"load\""),
    )
    .unwrap();
    let load = super::build(root).err().unwrap();
    assert!(load.contains("red (load)") && !load.contains("damaged"));
    fs::write(&manifest, &current).unwrap();
    fs::remove_file(&stored).unwrap();
    assert!(super::build(root).err().unwrap().contains("red"));
    assert_eq!(prepare("red").bake(&mut host).unwrap(), red_key);
    assert_eq!(fs::read(&stored).unwrap(), original);
    let helper = root.join("rgba8.luau");
    let original_helper = fs::read_to_string(&helper).unwrap();
    fs::write(&helper, original_helper.clone() + "\n-- edited").unwrap();
    assert!(super::build(root).err().unwrap().contains("rgba8.luau"));
    fs::write(&helper, &original_helper).unwrap();
    let stale = prepare("red");
    fs::write(&manifest, current.replace("seed = 1", "seed = 7")).unwrap();
    assert!(stale.bake(&mut host).is_err());
    assert!(super::build(root).err().unwrap().contains("red"));
    fs::write(&manifest, &current).unwrap();
    assert_eq!(super::build(root).unwrap().bytes(), first.bytes());
    let blue = [0, 0, 255, 255];
    let colors = |ink| [ink, blue, blue, ink];
    let red = colors([255u8, 0, 0, 0]);
    let green = colors([0, 255, 0, 128]);
    let mut before = None;
    for (name, left, views) in [("red", &red, 4), ("green", &green, 8)] {
        // Only the left crane changes. An ordinary export still cannot
        // execute the generator or pick unverified pixels from disk.
        let edit = common.replacen("2 = \"red\"", &format!("2 = \"{name}\""), 1);
        fs::write(root.join("ax.toml"), edit).unwrap();
        assert!(
            super::build(root)
                .err()
                .unwrap()
                .contains("No verified material output")
        );
        fs::write(
            &manifest,
            current.replacen("2 = \"red\"", &format!("2 = \"{name}\""), 1),
        )
        .unwrap();
        let build = super::build(root).unwrap();
        assert!(
            super::validate(root, None, false)
                .project
                .unwrap()
                .issues
                .is_empty()
        );
        let inspect = inspect_mesh(build.bytes(), |_| {}).unwrap();
        assert_eq!(inspect["scene"]["records"]["left"]["materials"]["2"], name);
        assert_eq!(
            inspect["material_block"]["views"].as_array().unwrap().len(),
            views
        );
        let budgets = Budgets::new(32 << 20);
        let mut cart = CartridgeSlot::new(&budgets);
        cart.read_rom(build.bytes(), None).unwrap();
        let rom = cart.installed().unwrap();
        assert_eq!(
            budgets.usage(Pool::Resident).live,
            build.report().resident_bytes()
        );
        assert_eq!(
            budgets.usage(Pool::PlannedGraphics).live,
            build.report().planned_graphics()
        );
        let originals = rom.mesh_count();
        let views: Vec<_> = rom.draw_meshes().collect();
        for (part, mesh, opaque) in &views[originals..] {
            assert!(std::ptr::eq(mesh.geometry(), views[*part].1.geometry()));
            assert!(*opaque);
            let mut expected = views[*part].1.material.unwrap();
            expected.maps = [1, 0, 0, 0];
            assert_eq!(mesh.material, Some(expected));
        }
        let mut player = Game::from_rom(rom, build.preview(), Delivery::Live).unwrap();
        let draw = player.draw(&[Some(1), Some(2)]).unwrap().remove(0);
        let mut rows = draw.meshes;
        // Each crane draws four pieces of slot 2. Compare the original
        // draw order, transforms and tints after accounting for that finish.
        let mut painted = 0;
        for row in &mut rows {
            let (source, mesh, _) = &views[row.asset];
            if row.asset >= originals {
                let expected = if painted < 4 { left } else { &red };
                assert_eq!(mesh.images.unwrap().pixels, expected.as_flattened());
                painted += 1;
                row.asset = *source;
            }
        }
        assert_eq!(painted, 8);
        if let Some(original) = &before {
            assert_eq!(original, &rows);
        }
        before = Some(rows);
    }
    // Also reject incomplete external sets, even with the right texel count
    // in the wrong shape. Only the normal image encoder writes these layers.
    let layer = |slot, size, bytes| Layer {
        slot,
        size,
        bytes: vec![0; bytes],
    };
    let base = || layer(Slot::Base, [2, 2], 16);
    for invalid in [
        vec![],
        vec![layer(Slot::Base, [1, 4], 16)],
        vec![layer(Slot::Base, [2, 2], 15)],
        vec![base(), base()],
        vec![base(), layer(Slot::Orm, [2, 2], 16)],
    ] {
        let err = super::encode_manifest(&current.replacen("2 = \"red\"", "2 = \"green\"", 1))
            .unwrap()
            .materials
            .pack(
                Products::from([
                    ("red".into(), invalid.as_slice()),
                    ("green".into(), batch.layers(1).unwrap()),
                ]),
                &transport::Packed::default(),
                0,
                &mut mesh::ImageBank::default(),
            )
            .err()
            .unwrap();
        assert!(err.contains("material red"), "{err}");
    }
    drop(batch);
    assert_eq!(pools.usage(Pool::Resident).live, 0);
    assert_eq!(pools.usage(Pool::PlannedGraphics).live, 0);
}
