//! Project declarations only. Reading a recipe never opens its generator or bake.
use super::{Diagnostic, file_stem, scene::number, valid_id};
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

fn recipe(
    id: &str,
    item: &Item,
    generators: &BTreeMap<String, Generator>,
) -> Result<&'static str, Diagnostic> {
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
    let texels = u64::from(size("width")?) * u64::from(size("height")?);
    let layers = table
        .get("layers")
        .and_then(Item::as_table_like)
        .filter(|t| !t.is_empty())
        .ok_or_else(|| error("layers", "declare at least one RGBA8 output"))?;
    for (slot, format) in layers.iter() {
        if !matches!(
            slot,
            "base" | "orm" | "normal" | "emissive" | "specular" | "transmission"
        ) || format.as_str() != Some("rgba8")
        {
            return Err(error(slot, "expected a named rgba8 material layer"));
        }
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
    Ok(mode)
}

#[derive(Default)]
pub(in crate::cartridge) struct Catalog {
    generators: BTreeMap<String, Generator>,
    modes: BTreeMap<String, &'static str>,
    pub(super) unresolved: Option<Diagnostic>,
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
                .modes
                .insert(id.to_owned(), recipe(id, item, &catalog.generators)?);
        }
        Ok(catalog)
    }

    pub(super) fn same_generators(&self, other: &Self) -> bool {
        self.generators == other.generators
    }

    pub(in crate::cartridge) fn bind(
        &mut self,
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
            if !slot
                .parse::<u32>()
                .is_ok_and(|i| i > 0 && i.to_string() == slot)
            {
                return Err(error("material slots must be positive decimal integers"));
            }
            let (material, mode) = value
                .as_str()
                .and_then(|name| self.modes.get_key_value(name))
                .ok_or_else(|| error(&format!("unknown material at slot {slot}")))?;
            // Authoring remains available before Console can consume these bindings.
            self.unresolved.get_or_insert_with(|| error(&format!(
                "slot {slot} uses {material} ({mode}). Material export is not available yet. Remove the binding to export the imported paint."
            )));
        }
        Ok(())
    }
}
