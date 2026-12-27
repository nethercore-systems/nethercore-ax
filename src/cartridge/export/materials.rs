//! Reading a recipe or binding never opens its generator or bake.
use super::{Diagnostic, file_stem, mesh, model, scene::number, valid_id};
use crate::cartridge::{
    generation::{Layer, Slot},
    reader::MaterialRef,
};
use std::collections::{BTreeMap, BTreeSet};
use toml_edit::{Item, TableLike};

pub(super) const DEFAULT_MODE: &str = "load";

#[derive(PartialEq)]
enum Kind {
    Boolean,
    Number,
    Integer,
}

// Keep the schema here. Defaults are editable values in the document itself.
#[derive(PartialEq)]
struct Parameter {
    kind: Kind,
    vector: Option<usize>,
    min: Option<f64>,
    max: Option<f64>,
}

impl Parameter {
    fn accepts(&self, input: &Item) -> bool {
        if self.kind == Kind::Boolean {
            return input.as_bool().is_some();
        }
        let component = |value| {
            number(value).is_some_and(|n| {
                (self.kind != Kind::Integer || n.fract() == 0.)
                    && self.min.is_none_or(|lo| n >= lo)
                    && self.max.is_none_or(|hi| n <= hi)
            })
        };
        match self.vector {
            Some(n) => {
                (2..=4).contains(&n)
                    && input
                        .as_array()
                        .is_some_and(|a| a.len() == n && a.iter().all(component))
            }
            None => input.as_value().is_some_and(component),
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
    Ok(Recipe { mode, size, maps })
}

pub(super) type Targets = BTreeMap<u32, mesh::Maps>;

pub(super) struct Usage {
    pub slots: Targets,
    pub unavailable: Diagnostic,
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
            let usage = self.targets.entry(mesh.to_owned()).or_insert_with(|| Usage {
                slots: Targets::new(),
                opaque: BTreeSet::new(),
                bindings: Vec::new(),
                unavailable: error(&format!(
                    "slot {slot} uses {material} ({}). No verified material output is available. Remove the binding to export the imported paint.",
                    recipe.mode,
                )),
            });
            usage.slots.entry(slot).or_default().0 |= recipe.maps.0;
            usage.bindings.push((record, slot, material.clone()));
        }
        Ok(())
    }

    pub(super) fn pack(
        &self,
        products: Products<'_>,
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
            indices.insert(id, index);
            bytes.extend(model::word(id.len())?);
            bytes.extend_from_slice(id.as_bytes());
            bytes.extend([maps.0, 0]); // ordinary RGBA8 layers
            images
                .write(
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

#[test]
fn winch_placements_share_geometry_but_select_their_own_finish() {
    use crate::{
        cartridge::{
            budget::{Budgets, CartridgeSlot, Pool},
            inspect_mesh,
        },
        game::{Delivery, Game},
    };
    use std::{fs, path::Path};
    crate::ax_compile_worker();
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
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
    let source = fs::read_to_string(game.join("ax.toml")).unwrap();
    let common = source.replace(
        "mesh = \"crane\"",
        "mesh = \"crane\"\nmaterials = { 2 = \"red\" }",
    ) + r#"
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
    let blue = [0, 0, 255, 255];
    let colors = |ink| [ink, blue, blue, ink];
    let red = colors([255u8, 0, 0, 0]);
    let green = colors([0, 255, 0, 128]);
    let limits = super::SourceLimits::from(usize::MAX).bounded();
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
        let build = super::assemble(
            root,
            limits,
            Products::from([
                ("red".into(), batch.layers(0).unwrap()),
                ("green".into(), batch.layers(1).unwrap()),
            ]),
        )
        .unwrap();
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
        let err = super::assemble(
            root,
            limits,
            Products::from([
                ("red".into(), invalid.as_slice()),
                ("green".into(), batch.layers(1).unwrap()),
            ]),
        )
        .err()
        .unwrap();
        assert!(err.contains("material red"), "{err}");
    }
    drop(batch);
    assert_eq!(pools.usage(Pool::Resident).live, 0);
    assert_eq!(pools.usage(Pool::PlannedGraphics).live, 0);
}
