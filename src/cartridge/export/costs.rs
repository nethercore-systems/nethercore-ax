//! Attribute records inside jointly compressed sections. Only the enclosing
//! section has a stored length. Keep no source, bytecode or pixels here.
use super::{BTreeMap, bake, font, materials::transport::Packed};
use crate::cartridge::{
    reader::{Layers, MaterialPlan},
    shader,
};
use std::fmt::{self, Write};

/// Source accounting follows packing order and the exact validated project
/// path. This never merges records, skips decoding or changes file limits.
pub(super) fn png_owners<'a>(
    skies: &'a super::SkyReport,
    atlases: &'a mut [super::AtlasCost],
) -> BTreeMap<&'a str, String> {
    let mut owners = BTreeMap::new();
    for sky in &skies.assets {
        for face in &sky.faces {
            owners
                .entry(face.as_str())
                .or_insert_with(|| format!("sky.{}", sky.id));
        }
    }
    for atlas in atlases {
        if let Some(owner) = owners.get(atlas.name.as_str()) {
            atlas.source_alias = Some(owner.clone());
        } else {
            owners.insert(atlas.name.as_str(), format!("atlas.{}", atlas.id));
        }
    }
    owners
}

#[derive(Debug)]
struct Row {
    label: String,
    original: Option<usize>,
    compiled: Option<usize>,
}

#[derive(Debug, Default)]
pub(super) struct Group {
    rows: Vec<Row>,
    largest: Option<(usize, String)>,
}

impl Group {
    fn consider(&mut self, bytes: usize, action: impl FnOnce() -> String) {
        if self.largest.as_ref().is_none_or(|(size, _)| *size < bytes) {
            self.largest = Some((bytes, action()));
        }
    }

    pub(super) fn advice(&self, f: &mut impl Write) -> fmt::Result {
        if let Some((_, action)) = &self.largest {
            write!(f, "\n{action}")?;
        }
        Ok(())
    }

    pub(super) fn write(&self, f: &mut impl Write, decoded: usize) -> fmt::Result {
        let mut shared = decoded;
        for row in &self.rows {
            write!(f, "{} ", row.label)?;
            for (name, bytes) in [("original", row.original), ("compiled", row.compiled)] {
                if let Some(n) = bytes {
                    write!(f, "{name}={n} ")?;
                } else {
                    write!(f, "{name}=shared ")?;
                }
            }
            shared -= row.compiled.unwrap_or(0);
            writeln!(f, "stored=shared")?;
        }
        writeln!(
            f,
            "  directory and bindings compiled={shared} stored=shared"
        )
    }
}

pub(super) fn shaders(files: &BTreeMap<String, String>, sizes: Vec<usize>, bytes: &[u8]) -> Group {
    let mut group = Group::default();
    let mut owners = BTreeMap::new();
    for (((id, path), size), compiled) in files.iter().zip(sizes).zip(shader::record_sizes(bytes)) {
        let mut label = format!("shader {path} id={id}");
        let owner = owners.entry(path).or_insert(id);
        let original = if id == *owner {
            Some(size)
        } else {
            write!(label, " source_alias={owner}").unwrap();
            None
        };
        group.rows.push(Row {
            label,
            original,
            compiled: Some(compiled),
        });
        group.consider(compiled, || {
            format!("{path} [shaders.{id}]: trim unused parameters or source")
        });
    }
    group
}

pub(super) fn fonts(data: &[u8]) -> Group {
    let mut group = Group::default();
    for (id, atlas, glyphs, compiled) in font::costs(data) {
        group.rows.push(Row {
            label: format!("font id={id} atlas={atlas} glyphs={glyphs}"),
            original: None, // already in ax.toml
            compiled: Some(compiled),
        });
        group.consider(compiled, || {
            format!("ax.toml [fonts.{id}]: remove unused glyphs or faces")
        });
    }
    group
}

pub(super) fn materials(
    bytes: &[u8],
    plan: &MaterialPlan,
    parts: &[&str],
    baked: &bake::Baked,
    generated: &Packed,
) -> Group {
    let mut group = Group::default();
    let mut names = Vec::new();
    let mut jobs = BTreeMap::new();
    let mut revisions = BTreeMap::new();
    for (id, maps, layers, span) in plan.records(bytes) {
        let mut label = format!("material id={id}");
        let mut original = None;
        match layers {
            Layers::Recipe { job, .. } => {
                write!(
                    label,
                    " mode=load job={} generator={}",
                    job + 1,
                    generated.generators[job]
                )
                .unwrap();
                let owner = jobs.entry(job).or_insert(id);
                if id != *owner {
                    write!(label, " alias={owner}").unwrap();
                }
            }
            Layers::Images(images) => {
                let product = &baked[id];
                let owned = images.pixels.len();
                write!(label, " mode=bake owned_pixels={owned}").unwrap();
                let owner = revisions.entry(&product.revision).or_insert(id);
                if id == *owner {
                    original = Some(product.original);
                } else {
                    write!(label, " source_alias={owner}").unwrap();
                }
                for (i, slot) in maps.slots().enumerate() {
                    if let Some((p, layer)) = images.source(i) {
                        write!(label, " {}_alias=", slot.name()).unwrap();
                        if let Some(mesh) = parts.get(p) {
                            write!(label, "mesh.{mesh}/part.{}", p + 1).unwrap();
                        } else {
                            write!(label, "material.{}", names[p - parts.len()]).unwrap();
                        }
                        write!(label, "/layer.{}", layer + 1).unwrap();
                    }
                }
                if owned > 0 {
                    group.consider(owned, || format!("ax.toml [materials.{id}]: reduce baked dimensions and rebake, or share its maps"));
                }
            }
        }
        names.push(id);
        group.rows.push(Row {
            label,
            original,
            compiled: Some(span.len()),
        });
    }
    if !generated.bytes.is_empty() {
        group.rows.push(Row {
            label: format!("recipe archive jobs={}", jobs.len()),
            original: None,
            compiled: Some(generated.bytes.len()),
        });
        for (size, ids) in &generated.sources {
            for (i, name) in ids.iter().enumerate() {
                let mut label = format!("recipe {name}.luau");
                if i != 0 {
                    write!(label, " text_alias={}.luau", ids[0]).unwrap();
                }
                group.rows.push(Row {
                    label,
                    original: Some(*size),
                    compiled: None,
                });
            }
        }
        if let Some((_, ids)) = generated.sources.iter().max_by_key(|(size, _)| *size) {
            group.consider(generated.bytes.len(), || {
                format!(
                    "{}.luau: trim recipe source and imports or share identical load settings",
                    ids[0]
                )
            });
        }
    } else if group.largest.is_none() {
        group.consider(0, || {
            "ax.toml [materials]: reuse one finish for identical bindings".into()
        });
    }
    group
}
