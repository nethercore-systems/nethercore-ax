//! One bounded authoring path. Never give a document URI to the filesystem.
use super::{
    Diagnostic, Imported, MeshInput, MeshTargets, artwork_file, mesh, mesh_json, read_sized,
};
use crate::cartridge::{model, skin};
use glam::{DAffine3, DQuat, DVec3};
use gltf::{
    Accessor,
    Semantic::*,
    accessor::{DataType::*, Dimensions::*, Item, Iter},
    buffer::Target::{self, ArrayBuffer, ElementArrayBuffer},
    json::{self, Index, validation::Checked::Valid},
};
use serde_json::Value;
use std::path::Path;

mod hierarchy;
mod material;
pub(super) mod png;
mod rig;
mod tangents;

pub(super) const NAME: &str = "mesh.gltf";
pub(super) const GLB: &str = "mesh.glb";
const BUFFER: &str = "mesh.bin";

struct Document {
    inner: gltf::Document,
    // ADR 0004 bakes TRS in binary64; gltf's Node rounds to f32 on input.
    raw: Value,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum VariantChoice {
    Name(String),
    Index(u32),
}

struct Variants {
    materials: Vec<Vec<Option<usize>>>,
    referenced: Vec<bool>,
}

impl std::ops::Deref for Document {
    type Target = json::Root;
    fn deref(&self) -> &Self::Target {
        self.inner.as_json()
    }
}

fn label(name: &str) -> String {
    format!("{:?}", &name[..name.floor_char_boundary(80)])
}

fn name_suffix(name: Option<&str>) -> String {
    name.map_or_else(String::new, |s| format!(" {}", label(s)))
}

impl Document {
    fn rotation(&self, node: usize, xyzw: [f64; 4]) -> Result<DQuat, String> {
        super::scene::unit_rotation(xyzw).ok_or_else(|| {
            let name = name_suffix(self.nodes.get(node).and_then(|n| n.name.as_deref()));
            format!("node {node}{name}: cannot normalize to a unit XYZW rotation, got {xyzw:?}")
        })
    }

    fn node_rotation(&self, node: usize) -> Result<DQuat, String> {
        let value = self.raw["nodes"][node].get("rotation");
        self.rotation(node, numbers(value, [0., 0., 0., 1.])?)
    }

    fn transform(&self) -> Result<DAffine3, String> {
        let [scene] = self.scenes.as_slice() else {
            return Err("export exactly one scene".into());
        };
        let [mut index] = scene.nodes[..] else {
            return Err("expected one scene root".into());
        };
        let mut world = DAffine3::IDENTITY;
        for step in 1..=self.nodes.len() {
            let node = self
                .nodes
                .get(index.value())
                .ok_or("invalid node reference")?;
            let raw = &self.raw["nodes"][index.value()];
            let scale = DVec3::from_array(numbers(raw.get("scale"), [1.; 3])?);
            if scale.min_element() <= 0. {
                return Err("use positive scale".into());
            }
            world *= DAffine3::from_scale_rotation_translation(
                scale,
                self.node_rotation(index.value())?,
                numbers(raw.get("translation"), [0.; 3])?.into(),
            );
            if !super::scene::valid_world(&world.to_cols_array().map(|n| n as f32)) {
                return Err("invalid or singular node transform".into());
            }
            match (node.mesh.map(|m| m.value()), node.children.as_deref()) {
                (None, Some([child])) => index = *child,
                (Some(0), None) if step == self.nodes.len() => return Ok(world),
                _ => break,
            }
        }
        Err("export one node chain ending in mesh 0; ambiguous or cyclic scene".into())
    }

    // gltf 1.4 assumes valid links and computes offset + stride * (count - 1)
    // unchecked. Check before constructing readers, not after collecting rows.
    fn accessor(&self, id: Index<json::Accessor>) -> Result<Accessor<'_>, &'static str> {
        let a = self
            .accessors
            .get(id.value())
            .ok_or("invalid accessor index")?;
        if !matches!(a.component_type, Valid(_)) || !matches!(a.type_, Valid(_)) {
            return Err("invalid accessor component or type");
        }
        self.inner
            .accessors()
            .nth(id.value())
            .ok_or("invalid accessor index")
    }

    fn view(&self, a: &Accessor<'_>) -> Result<&json::buffer::View, &'static str> {
        self.accessors[a.index()]
            .buffer_view
            .and_then(|i| self.buffer_views.get(i.value()))
            .ok_or("invalid bufferView index")
    }

    fn check(&self, a: &Accessor<'_>, target: Option<Target>) -> Result<(), &'static str> {
        let v = self.view(a)?;
        if v.target.is_some() && v.target != target.map(Valid)
            || a.normalized()
            || v.byte_stride.is_some() && target != Some(ArrayBuffer)
        {
            return Err("invalid buffer, target, normalization or stride");
        }
        Self::extent(a, v, target == Some(ArrayBuffer))
    }

    fn extent(a: &Accessor<'_>, v: &json::buffer::View, vertex: bool) -> Result<(), &'static str> {
        // Accessor::size excludes matrix column padding. Only unused declarations
        // in a combined skin can have short columns; the final pad is optional.
        let columns = match a.dimensions() {
            Mat2 => 2,
            Mat3 => 3,
            Mat4 => 4,
            _ => 1,
        };
        let column = a.size() / columns;
        let pitch = if columns == 1 {
            column
        } else {
            column.next_multiple_of(4)
        };
        let alignment = if columns > 1 || vertex {
            4
        } else {
            a.data_type().size()
        };
        if !a.offset().is_multiple_of(alignment)
            || !v
                .byte_offset
                .unwrap_or_default()
                .0
                .is_multiple_of(alignment as u64)
        {
            return Err("invalid accessor alignment");
        }
        let packed = columns * pitch;
        let stride = v.byte_stride.map_or(packed, |s| s.0);
        if v.byte_stride.is_some()
            && (!(4..=252).contains(&stride) || !stride.is_multiple_of(4) || stride < packed)
        {
            return Err(
                "invalid accessor stride; use a multiple of 4 from 4 to 252 at least as large as the padded element",
            );
        }
        let available = (v.byte_length.0 as usize)
            .checked_sub(a.offset())
            .ok_or("invalid accessor offset")?;
        let size = (columns - 1) * pitch + column;
        if a.count() == 0 || available < size || a.count() - 1 > (available - size) / stride {
            return Err("accessor count exceeds bufferView or is zero");
        }
        Ok(())
    }

    fn rows<'a, T: Item>(
        &self,
        a: Accessor<'_>,
        data: &'a [u8],
        target: Option<Target>,
    ) -> Result<Iter<'a, T>, &'static str> {
        self.check(&a, target)?;
        Iter::new(a, |_| Some(data)).ok_or("invalid accessor data")
    }

    fn validate_buffers(&self, data: &[u8]) -> Result<(), &'static str> {
        if self.asset.version != "2.0" || self.scene.is_some_and(|s| s.value() != 0) {
            return Err("expected glTF 2.0 and scene 0");
        }
        // glTF requires a stride for distinct vertex accessors sharing a view.
        // Reusing the same accessor in several primitives is always fine.
        let mut attributes = vec![None; self.buffer_views.len()];
        for p in self.meshes.iter().flat_map(|m| &m.primitives) {
            let idx = self.accessor(p.indices.ok_or("missing indices")?)?;
            self.check(&idx, Some(ElementArrayBuffer))?;
            for &id in p.attributes.values() {
                let view = self
                    .accessors
                    .get(id.value())
                    .ok_or("invalid accessor index")?
                    .buffer_view
                    .ok_or("missing vertex bufferView")?
                    .value();
                let owner = attributes.get_mut(view).ok_or("invalid bufferView index")?;
                if self.buffer_views[view].byte_stride.is_none()
                    && owner.replace(id).is_some_and(|other| other != id)
                {
                    return Err("shared vertex bufferView requires byteStride");
                }
            }
        }
        // View::new resolves its parent immediately, even for unused views.
        if self
            .buffer_views
            .iter()
            .any(|v| v.buffer.value() != 0 || v.byte_length.0 == 0)
        {
            return Err("expected a nonempty view of buffer 0");
        }
        let mut views: Vec<_> = self.inner.views().collect();
        views.sort_unstable_by_key(|v| v.offset());
        let mut end = 0;
        for v in views {
            if v.offset() < end {
                return Err("use non-overlapping bufferViews");
            }
            end = v
                .offset()
                .checked_add(v.length())
                .filter(|&n| n <= data.len())
                .ok_or("bufferView exceeds buffer")?;
        }
        Ok(())
    }

    // The early extent check also covers unused accessors. On error only,
    // identify the first affected vertex input when there is one.
    fn accessor_error(&self, id: usize, why: &str) -> String {
        for (mesh, object) in self.meshes.iter().enumerate() {
            for (index, primitive) in object.primitives.iter().enumerate() {
                if let Some((semantic, _)) =
                    primitive.attributes.iter().find(|(_, i)| i.value() == id)
                {
                    let name = name_suffix(object.name.as_deref());
                    return format!(
                        "mesh {mesh}{name} primitive {index}: {}: {why}",
                        semantic.to_string()
                    );
                }
            }
        }
        why.to_owned()
    }

    fn prepare(
        &self,
        text: &str,
        data: &[u8],
        root: &Path,
        limit: usize,
        targets: MeshTargets<'_>,
        input: &MeshInput,
    ) -> Result<Imported, Diagnostic> {
        self.validate_buffers(data)?;
        let variants = self.variants(input.variant.as_ref())?;
        let retain = input.retain;
        let skin = !self.skins.is_empty()
            || self.nodes.iter().any(|n| n.skin.is_some())
            || self.meshes.iter().flat_map(|m| &m.primitives).any(|p| {
                p.attributes
                    .keys()
                    .any(|k| matches!(k, Valid(Joints(_) | Weights(_))))
            });

        let multi = !skin
            && (retain
                || self.meshes.len() != 1
                || self.meshes[0].primitives.len() != 1
                || !self.animations.is_empty()
                || self.scenes.iter().any(|s| s.nodes.len() != 1)
                || self.nodes.iter().filter(|n| n.mesh.is_some()).count() != 1
                || self.nodes.iter().any(|n| {
                    n.children
                        .as_ref()
                        .is_some_and(|c| c.len() > 1 || n.mesh.is_some())
                }));
        let mut inline = None;
        let mut bindings = None;
        let mut model = if skin {
            let (rig, weights) = self.rig(data)?;
            let single = weights.placements.len() == 1
                && weights.placements[0].len() == 1
                && self.meshes[0].primitives.len() == 1;
            bindings = Some(weights);
            // A lone unnamed finish is always slot 1 and needs no directory.
            // Several material entries keep their table and slots even unnamed.
            let directory = self.materials.len() > 1
                || self
                    .materials
                    .iter()
                    .any(|m| m.name.as_ref().is_some_and(|n| !n.is_empty()));
            if single && !self.animations.is_empty() && !directory {
                inline = Some(rig);
                None
            } else {
                Some(model::Source {
                    rig: Some(rig),
                    ..Default::default()
                })
            }
        } else if multi {
            Some(self.hierarchy(data)?.0)
        } else {
            None
        };
        let basis = if skin || multi {
            DAffine3::IDENTITY
        } else {
            self.transform()?
        };
        let painted = !self.materials.is_empty()
            || !self.textures.is_empty()
            || !self.images.is_empty()
            || !self.samplers.is_empty();
        // A removed TANGENT attribute can leave a valid unused accessor.
        // Check extents independently of the number of active vertex lanes.
        if !skin || painted {
            for i in 0..self.accessors.len() {
                self.accessor(Index::new(i as u32))
                    .and_then(|a| Self::extent(&a, self.view(&a)?, false))
                    .map_err(|why| self.accessor_error(i, why))?;
            }
        }
        let mut warnings = Vec::new();
        let (mut paints, external) = if painted {
            self.paints(text, data, root, limit, &mut warnings)?
        } else {
            (Vec::new(), Default::default())
        };
        for (paint, &referenced) in paints.iter_mut().zip(&variants.referenced) {
            paint.used |= referenced;
        }
        if let Some(group) = &mut model {
            group.materials = self
                .materials
                .iter()
                .map(|m| m.name.clone().unwrap_or_default())
                .collect();
        }
        let mut owners = vec![None; paints.len()];
        let mut opaque = std::collections::BTreeSet::new();
        let mut remaining = super::workspace().min(super::RESIDENT_BYTES);
        let mut parts = Vec::new();
        // A mesh can be used both with authored weights and as a rigid prop.
        // In either role, retain its geometry once and preserve the original
        // placement/primitive order separately from the upload directory.
        let linked = bindings
            .as_ref()
            .is_some_and(|b| b.placements.iter().any(|rows| rows.as_slice() != [None]));
        let mut ranges = vec![[None; 2]; if linked { self.meshes.len() } else { 0 }];
        let meshes = self
            .inner
            .meshes()
            .zip(&self.meshes)
            .flat_map(|(mesh, raw)| {
                let placements = bindings
                    .as_ref()
                    .map_or(&[None][..], |b| &b.placements[mesh.index()]);
                placements
                    .iter()
                    .map(move |&rigid| (mesh.clone(), raw, rigid))
            });
        for (mesh, raw, rigid) in meshes {
            if linked {
                let group = model.as_mut().expect("shared rig");
                let range = &mut ranges[mesh.index()][usize::from(rigid.is_some())];
                let first = range.unwrap_or(parts.len());
                let count = raw.primitives.len();
                remaining = remaining
                    .checked_sub(count * 8)
                    .ok_or("expanded placements exceed import allowance")?;
                group.placements.extend(
                    (first..first + count)
                        .map(|part| [part as u32, rigid.map_or(0, |row| row + 1)]),
                );
                if range.replace(first).is_some() {
                    continue;
                }
            }
            for (index, (primitive, p)) in mesh.primitives().zip(&raw.primitives).enumerate() {
                let material_index = variants.materials[mesh.index()][index];
                let slot = if model.is_some() {
                    material_index.map_or(u32::from(self.materials.is_empty()), |m| m as u32 + 1)
                } else {
                    1
                };
                if let Some(group) = &mut model {
                    group.paints.push(0);
                    if !group.materials.is_empty() {
                        group.slots.push(slot);
                    }
                }
                // Keep only the extra vertex lanes that a selected finish needs.
                // A later placement may need a UV or tangent the original did not.
                let maps = targets.slots.get(&slot).copied().unwrap_or_default();
                let shaded = maps.0 != 0
                    || material_index.is_some()
                    || p.attributes
                        .keys()
                        .any(|k| matches!(k, Valid(Normals | Tangents | TexCoords(_) | Colors(_))));
                let locate = |why: String| {
                    let name = name_suffix(raw.name.as_deref());
                    format!("mesh {}{name} primitive {index}: {why}", mesh.index())
                };
                let mut source = self
                    .geometry(data, p, &primitive, skin, &mut remaining)
                    .map_err(locate)?;
                let check_faces = |source: &mesh::Source| {
                    let Some(triangle) = source.triangles.iter().position(|face| {
                        mesh::degenerate(face.map(|v| source.positions[v as usize]))
                    }) else {
                        return Ok(());
                    };
                    // Tangent generation can split vertices. Report the original corners.
                    let mut indices = primitive
                        .reader(|_| Some(data))
                        .read_indices()
                        .ok_or_else(|| locate("invalid indices".into()))?
                        .into_u32()
                        .skip(triangle * 3);
                    let [Some(a), Some(b), Some(c)] = std::array::from_fn(|_| indices.next())
                    else {
                        return Err(locate("invalid indices".into()));
                    };
                    Err(locate(format!(
                        "triangle {triangle} (indices {a}, {b}, {c}): degenerate mesh face"
                    )))
                };
                check_faces(&source)?;
                if let Some(bindings) = &bindings
                    && rigid.is_none()
                {
                    let vertices = source.positions.len();
                    let influences = self
                        .influences(p, &primitive, data, vertices, &bindings.palette)
                        .map_err(locate)?;
                    source.skin = Some(if let Some(mut rig) = inline.take() {
                        rig.influences = influences;
                        skin::Binding::Inline(rig)
                    } else {
                        skin::Binding::Shared(influences)
                    });
                }
                if shaded {
                    let mut default = material::Paint::default();
                    let mut inherited = mesh::ImportedMaterial::THREE_MAPS;
                    let (paint, material, uv_set, opaque_material) = if let Some(m) = material_index
                    {
                        let binding = paints.get_mut(m).ok_or("invalid primitive material")?;
                        binding.used = true;
                        let (id, material, uv_set, opaque_material) = (
                            binding.layer_source,
                            binding.defaults,
                            binding.uv_set,
                            binding.opaque,
                        );
                        let paint = &mut paints[id];
                        if let Some(group) = &mut model
                            && paint.mapped()
                        {
                            // Primitive order, not material declaration order, determines
                            // which draw contributes the only copy of these pixels.
                            let (first, original) =
                                *owners[id].get_or_insert((parts.len(), material));
                            if first != parts.len() {
                                group.paints[parts.len()] = (first + 1) as u32;
                                inherited = original;
                            }
                        }
                        (paint, material, uv_set, opaque_material)
                    } else {
                        let material = default.defaults;
                        let opaque_material = default.opaque;
                        (&mut default, material, 0, opaque_material)
                    };
                    // Imported OPAQUE pixels have already dropped their alpha.
                    // A replacement image may serve several different modes.
                    if maps.contains(crate::cartridge::generation::Slot::Base) && opaque_material {
                        opaque.insert(slot);
                    }
                    // A part with no normals needs its own unlit tag even
                    // when its pixels and factors match the first part.
                    source.material = (material != inherited
                        || (skin && model.is_some())
                        || (material.unlit && !p.attributes.contains_key(&Valid(Normals))))
                    .then_some(material);
                    self.surface(
                        (p, &primitive),
                        basis.matrix3,
                        data,
                        &mut source,
                        (
                            paint,
                            &material,
                            uv_set,
                            maps,
                            opaque_material,
                            targets.surface,
                        ),
                        &mut remaining,
                    )
                    .map_err(locate)?;
                }
                // Tangents are defined in mesh space, before baking a rigid node.
                if basis != DAffine3::IDENTITY {
                    for p in &mut source.positions {
                        *p = basis
                            .transform_point3(DVec3::from(p.map(f64::from)))
                            .as_vec3()
                            .to_array();
                    }
                    check_faces(&source)?;
                }
                parts.push(source);
            }
        }
        if paints.iter().any(|paint| !paint.used) {
            return Err("remove unreferenced materials".into());
        }
        Ok(Imported {
            parts,
            model,
            opaque,
            warnings,
            external,
        })
    }

    // Resolve the one finish selected by ax.toml and validate every authored
    // assignment, including variants and mappings that are not active.
    fn variants(&self, choice: Option<&VariantChoice>) -> Result<Variants, String> {
        let root = self
            .extensions
            .as_ref()
            .and_then(|extensions| extensions.khr_materials_variants.as_ref());
        let names: Vec<&str> = match root {
            Some(root) => {
                if root.variants.is_empty() {
                    return Err(format!(
                        "{VARIANTS} root extension requires a nonempty variants array"
                    ));
                }
                root.variants
                    .iter()
                    .map(|variant| variant.name.as_str())
                    .collect()
            }
            None => Vec::new(),
        };
        let selected = match choice {
            None => None,
            Some(VariantChoice::Name(name)) => {
                let mut matches = names.iter().enumerate().filter(|(_, n)| **n == name);
                match (matches.next(), matches.next()) {
                    (None, _) => {
                        return Err(format!("{VARIANTS} variant {} is unknown", label(name)));
                    }
                    (Some((index, _)), None) => Some(index),
                    (Some((first, _)), Some((second, _))) => {
                        return Err(format!(
                            "{VARIANTS} variant {} is ambiguous: variants {} and {} share that name; choose a one-based number",
                            label(name),
                            first + 1,
                            second + 1
                        ));
                    }
                }
            }
            Some(VariantChoice::Index(number)) => {
                let index = number
                    .checked_sub(1)
                    .map(|index| index as usize)
                    .filter(|&index| index < names.len());
                match index {
                    Some(index) => Some(index),
                    None if names.is_empty() => {
                        return Err(format!(
                            "{VARIANTS} variant {number} is unknown: the asset declares no variants"
                        ));
                    }
                    None => {
                        return Err(format!(
                            "{VARIANTS} variant {number} is out of range: choose 1-{}",
                            names.len()
                        ));
                    }
                }
            }
        };
        let mut materials = Vec::with_capacity(self.meshes.len());
        let mut referenced = vec![false; self.materials.len()];
        for (mesh_index, mesh) in self.meshes.iter().enumerate() {
            let name = name_suffix(mesh.name.as_deref());
            let mut effective = Vec::with_capacity(mesh.primitives.len());
            for (primitive_index, primitive) in mesh.primitives.iter().enumerate() {
                let locate = |why: String| {
                    format!("mesh {mesh_index}{name} primitive {primitive_index}: {why}")
                };
                let default = match primitive.material {
                    Some(index) => {
                        let index = index.value();
                        if index >= self.materials.len() {
                            return Err(locate(format!(
                                "invalid primitive material index {index} (out of range; {} materials)",
                                self.materials.len()
                            )));
                        }
                        referenced[index] = true;
                        Some(index)
                    }
                    None => None,
                };
                let extension = primitive
                    .extensions
                    .as_ref()
                    .and_then(|extensions| extensions.khr_materials_variants.as_ref());
                let chosen = match extension {
                    None => default,
                    Some(extension) => {
                        let Some(root) = root else {
                            return Err(locate(format!(
                                "{VARIANTS} mappings require a root {VARIANTS} variants declaration"
                            )));
                        };
                        if extension.mappings.is_empty() {
                            return Err(locate(format!("{VARIANTS} mappings must not be empty")));
                        }
                        let mut used = std::collections::BTreeSet::new();
                        let mut selected_material = None;
                        for (mapping_index, mapping) in extension.mappings.iter().enumerate() {
                            if mapping.variants.is_empty() {
                                return Err(locate(format!(
                                    "{VARIANTS} mapping {mapping_index}: variants must not be empty"
                                )));
                            }
                            let material = mapping.material as usize;
                            if material >= self.materials.len() {
                                return Err(locate(format!(
                                    "{VARIANTS} mapping {mapping_index}: material index {material} is out of range ({} materials)",
                                    self.materials.len()
                                )));
                            }
                            referenced[material] = true;
                            for &variant in &mapping.variants {
                                let variant = variant as usize;
                                if variant >= root.variants.len() {
                                    return Err(locate(format!(
                                        "{VARIANTS} mapping {mapping_index}: variant index {variant} is out of range ({} variants)",
                                        root.variants.len()
                                    )));
                                }
                                if !used.insert(variant) {
                                    return Err(locate(format!(
                                        "{VARIANTS}: duplicate use of variant {variant} in mappings"
                                    )));
                                }
                                if selected == Some(variant) {
                                    selected_material = Some(material);
                                }
                            }
                        }
                        selected_material.or(default)
                    }
                };
                effective.push(chosen);
            }
            materials.push(effective);
        }
        Ok(Variants {
            materials,
            referenced,
        })
    }

    fn geometry(
        &self,
        data: &[u8],
        primitive: &json::mesh::Primitive,
        source: &gltf::Primitive<'_>,
        skinned: bool,
        remaining: &mut usize,
    ) -> Result<mesh::Source, String> {
        let attr = &primitive.attributes;
        let pos = self.accessor(*attr.get(&Valid(Positions)).ok_or("missing POSITION")?)?;
        let idx = self.accessor(primitive.indices.ok_or("missing indices")?)?;
        if primitive.mode != Valid(gltf::mesh::Mode::Triangles)
            || pos.dimensions() != Vec3
            || pos.data_type() != F32
            || pos.count() < 3
            || idx.dimensions() != Scalar
            || !idx.count().is_multiple_of(3)
            || self.accessors[pos.index()].buffer_view == self.accessors[idx.index()].buffer_view
        {
            return Err("use indexed TRIANGLES and FLOAT VEC3 POSITION in separate views".into());
        }
        let restart = match idx.data_type() {
            U8 => 255,
            U16 => 65535,
            U32 => u32::MAX,
            _ => return Err("use unsigned byte, short or int indices".into()),
        };
        self.check(&pos, Some(ArrayBuffer))?;
        // Shared accessors can expand many times even from a tiny document.
        let bytes = pos.count() * if skinned { 44 } else { 12 } + idx.count() * 4;
        *remaining = remaining
            .checked_sub(bytes)
            .ok_or("model exceeds resident budget")?;
        let positions: Vec<[f32; 3]> = self.rows(pos.clone(), data, Some(ArrayBuffer))?.collect();
        for (declared, actual) in [pos.min(), pos.max()]
            .into_iter()
            .zip(mesh::bounds(positions.iter().copied())?)
        {
            if numbers(declared.as_ref(), [f64::NAN; 3])?.map(|n| n as f32) != actual {
                return Err("POSITION min/max must match local bounds".into());
            }
        }
        let reader = source.reader(|_| Some(data));
        let indices = reader.read_indices().ok_or("invalid indices")?.into_u32();
        let mut triangles = vec![[0; 3]; idx.count() / 3];
        let (mut min, mut max) = (u32::MAX, 0);
        for (out, index) in triangles.as_flattened_mut().iter_mut().zip(indices) {
            if index == restart {
                return Err("reserved primitive restart index".into());
            }
            min = min.min(index);
            max = max.max(index);
            *out = index;
        }
        if max as usize >= positions.len() {
            return Err("mesh index out of range".into());
        }
        for (bound, n) in [(idx.min(), min), (idx.max(), max)] {
            if numbers(bound.as_ref(), [f64::from(n)])? != [f64::from(n)] {
                return Err("incorrect index min/max".into());
            }
        }
        Ok(mesh::Source {
            material: None,
            packing: Default::default(),
            positions,
            triangles,
            normals: None,
            skin: None,
            surface: None,
        })
    }
}

fn numbers<const N: usize>(
    value: Option<&Value>,
    default: [f64; N],
) -> Result<[f64; N], &'static str>
where
    [f64; N]: serde::de::DeserializeOwned,
{
    value
        .map(serde::Deserialize::deserialize)
        .transpose()
        .map(|v| v.unwrap_or(default))
        .map_err(|_| "invalid bounds or transform")
}

fn packed_source(bytes: &[u8]) -> Result<gltf::Glb<'_>, String> {
    // 1.4 subtracts the header size before validating the declared length.
    let header = bytes.first_chunk::<12>().ok_or("truncated GLB header")?;
    if u32::from_le_bytes(header[8..].try_into().unwrap()) as usize != bytes.len() {
        return Err("GLB length does not match file".into());
    }
    let glb = gltf::Glb::from_slice(bytes).map_err(|e| match e {
        gltf::Error::Binary(gltf::binary::Error::ChunkLength { .. }) => "truncated chunk data",
        _ => "expected GLB 2 header and aligned JSON then BIN chunks",
    })?;
    let bin = glb.bin.as_ref().ok_or("missing BIN chunk")?;
    if !glb.json.len().is_multiple_of(4) || !bin.len().is_multiple_of(4) {
        return Err("expected 4-byte aligned chunk length".into());
    }
    if 28 + glb.json.len() + bin.len() != bytes.len() {
        return Err("unsupported trailing chunks or bytes after BIN".into());
    }
    Ok(glb)
}

pub(super) fn load(
    root: &Path,
    input: &MeshInput,
    limit: usize,
    targets: MeshTargets<'_>,
) -> Result<(Imported, usize), Diagnostic> {
    let name = input.source;
    let invalid = |why: &str| Diagnostic::new("invalid", format!("{name}: {why}"));
    let packed;
    let glb;
    let external;
    let (text, embedded) = if name == GLB {
        packed = artwork_file(root, GLB, "GLB", limit)?;
        glb = packed_source(&packed).map_err(|why| invalid(&why))?;
        let text = std::str::from_utf8(&glb.json).map_err(|_| invalid("expected UTF-8 JSON"))?;
        if !text.trim_end_matches(' ').ends_with('}') {
            return Err(invalid("expected a JSON object with space padding"));
        }
        (text, glb.bin.as_deref())
    } else {
        external = mesh_json(root, NAME, limit)?;
        (external.as_str(), None)
    };
    let doc = parse(text).map_err(|why| invalid(&why))?;
    let [buffer] = doc.buffers.as_slice() else {
        return Err(invalid("use exactly one buffer"));
    };
    let length = buffer.byte_length.0;
    if length == 0 {
        return Err(Diagnostic::new(
            "limit",
            format!(
                "{name}: buffers[0].byteLength is zero; provide a nonempty buffer and set its matching byte length"
            ),
        ));
    }
    // The container read includes the GLB framing and BIN. Sidecars
    // must fit beside their JSON before opening the first binary file.
    let cap = if embedded.is_some() {
        limit
    } else {
        limit - text.len()
    };
    if length > cap as u64 {
        return Err(Diagnostic::new(
            "limit",
            format!(
                "{name}: buffers[0].byteLength {length} exceeds {cap} bytes; reduce the buffer and update byteLength"
            ),
        ));
    }
    let length = length as usize;
    let sidecar;
    let (data, original) = if let Some(bin) = embedded {
        if buffer.uri.is_some() {
            return Err(invalid("remove buffer URI; use the packed BIN chunk"));
        }
        let (data, padding) = bin
            .split_at_checked(length)
            .ok_or_else(|| invalid("BIN shorter than buffer byteLength"))?;
        if padding.len() > 3 || padding.iter().any(|&b| b != 0) {
            return Err(invalid("expected at most three zero bytes of BIN padding"));
        }
        (data, 28 + text.len() + bin.len())
    } else {
        if buffer.uri.as_deref() != Some(BUFFER) {
            return Err(invalid(
                "disallowed buffer URI; use mesh.bin beside the glTF",
            ));
        }
        sidecar = read_sized(
            root,
            BUFFER,
            length..=length,
            Default::default(),
            |observed| {
                let why = if observed < length {
                    format!("truncated ({observed} bytes)")
                } else {
                    format!("oversized (at least {observed} bytes)")
                };
                invalid(&format!(
                    "{BUFFER} {why}; restore the matching file: buffers[0].byteLength requires exactly {length} bytes"
                ))
            },
        )?;
        (sidecar.as_slice(), text.len() + length)
    };
    let source = doc
        .prepare(text, data, root, limit - original, targets, input)
        .map_err(|e| Diagnostic::new(e.code, format!("{name}: {}", e.detail)))?;
    Ok((source, original))
}

// Both Value and gltf's attribute map silently overwrite repeated keys.
// Check decoded keys while building the existing source tree, before insertion.
struct SourceValue(Value);

impl<'de> serde::Deserialize<'de> for SourceValue {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(SourceVisitor).map(Self)
    }
}

struct SourceVisitor;
impl<'de> serde::de::Visitor<'de> for SourceVisitor {
    type Value = Value;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a glTF value")
    }

    fn visit_map<M: serde::de::MapAccess<'de>>(self, mut map: M) -> Result<Value, M::Error> {
        let mut fields = serde_json::Map::new();
        while let Some(key) = map.next_key::<String>()? {
            let serde_json::map::Entry::Vacant(slot) = fields.entry(key) else {
                return Err(serde::de::Error::custom("duplicate glTF field"));
            };
            slot.insert(map.next_value::<SourceValue>()?.0);
        }
        Ok(Value::Object(fields))
    }

    fn visit_seq<S: serde::de::SeqAccess<'de>>(self, mut seq: S) -> Result<Value, S::Error> {
        let mut items = Vec::new();
        while let Some(SourceValue(v)) = seq.next_element()? {
            items.push(v);
        }
        Ok(Value::Array(items))
    }

    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_str<E>(self, v: &str) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_u64<E>(self, v: u64) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_i64<E>(self, v: i64) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_f64<E>(self, v: f64) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_bool<E>(self, v: bool) -> Result<Value, E> {
        Ok(v.into())
    }
}

fn unsupported_extension(root: &Value, name: Option<&str>, required: bool) -> String {
    let Some(name) = name else {
        return "invalid glTF extension declaration".into();
    };
    let kind = if required { "required " } else { "" };
    let mut message = format!("unsupported {kind}extension {}", label(name));
    if let Some((index, material)) = root["materials"].as_array().and_then(|materials| {
        materials
            .iter()
            .enumerate()
            .find(|(_, m)| m["extensions"].get(name).is_some())
    }) {
        message.push_str(&format!(" on material {index}"));
        message.push_str(&name_suffix(material["name"].as_str()));
    }
    message.push_str(". Export core glTF 2.0.");
    message
}

const STRENGTH: &str = "KHR_materials_emissive_strength";
const TRANSMISSION: &str = "KHR_materials_transmission";
const IOR: &str = "KHR_materials_ior";
const UNLIT: &str = "KHR_materials_unlit";
const SPECULAR: &str = "KHR_materials_specular";
const VARIANTS: &str = "KHR_materials_variants";
const UV: &str = "KHR_texture_transform";

fn declared(root: &Value, name: &str) -> bool {
    root["extensionsUsed"]
        .as_array()
        .is_some_and(|list| list.iter().any(|n| n == name))
}

// Only annotations on the variant and mapping schema objects are ignored.
// Match Path structurally so keys containing dots cannot alias another field.
fn annotation(path: &serde_ignored::Path<'_>) -> bool {
    let serde_ignored::Path::Map { key, parent } = path else {
        return false;
    };
    if key != "extras" {
        return false;
    }
    let serde_ignored::Path::Seq { parent, .. } = *parent else {
        return false;
    };
    let serde_ignored::Path::Map {
        key: collection,
        parent,
    } = parent
    else {
        return false;
    };
    if collection != "variants" && collection != "mappings" {
        return false;
    }
    let serde_ignored::Path::Some { parent } = parent else {
        return false;
    };
    matches!(parent, serde_ignored::Path::Map { key, .. } if key == VARIANTS)
}

fn parse(text: &str) -> Result<Document, String> {
    let SourceValue(raw) = serde_json::from_str(text).map_err(|e| e.to_string())?;
    for key in ["extensionsRequired", "extensionsUsed"] {
        let Some(list) = raw.get(key) else { continue };
        let required = key == "extensionsRequired";
        let names = list
            .as_array()
            .filter(|a| !a.is_empty())
            .ok_or("invalid glTF extension declaration")?;
        for (i, value) in names.iter().enumerate() {
            let name = match value.as_str() {
                Some(name @ (STRENGTH | TRANSMISSION | UNLIT | SPECULAR | VARIANTS | UV)) => name,
                // AX uses core glTF's fixed 1.5. Only optional IOR can fall back.
                Some(IOR) if !required => IOR,
                other => return Err(unsupported_extension(&raw, other, required)),
            };
            if names[..i].contains(value) {
                return Err(format!("duplicate {name} in {key}"));
            }
            if required && !declared(&raw, name) {
                return Err(format!("include {name} in extensionsUsed"));
            }
        }
    }
    // Check the original names before gltf-json canonicalizes numeric suffixes.
    for (mesh, object) in raw["meshes"].as_array().into_iter().flatten().enumerate() {
        for (index, primitive) in object["primitives"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            if let Some(attributes) = primitive["attributes"].as_object() {
                for name in attributes.keys() {
                    if name
                        .strip_prefix("TEXCOORD_")
                        .is_some_and(|n| n.parse::<u32>().is_ok_and(|i| i.to_string() == n))
                    {
                        continue;
                    }
                    if !matches!(
                        name.as_str(),
                        "POSITION"
                            | "NORMAL"
                            | "TANGENT"
                            | "COLOR_0"
                            | "JOINTS_0"
                            | "WEIGHTS_0"
                            | "JOINTS_1"
                            | "WEIGHTS_1"
                    ) {
                        return Err(format!(
                            "mesh {mesh}{} primitive {index}: unsupported vertex attribute {}",
                            name_suffix(object["name"].as_str()),
                            label(name)
                        ));
                    }
                }
            }
        }
    }
    // gltf-json ignores extensions, accepts positional structs and narrows
    // indices/enums with `as u32` (4294967296 otherwise aliases index 0).
    fn profile(root: &Value, v: &Value, site: &str) -> Result<(), String> {
        match v {
            Value::Object(fields) => {
                for (k, v) in fields {
                    match k.as_str() {
                        "extensions" => {
                            let extensions = v.as_object().ok_or("invalid glTF extensions")?;
                            for (name, value) in extensions {
                                let placement = match name.as_str() {
                                    STRENGTH | TRANSMISSION | IOR | UNLIT | SPECULAR => {
                                        site == "materials"
                                    }
                                    VARIANTS => matches!(site, "" | "primitives"),
                                    UV => matches!(
                                        site,
                                        "baseColorTexture"
                                            | "metallicRoughnessTexture"
                                            | "normalTexture"
                                            | "occlusionTexture"
                                            | "emissiveTexture"
                                            | "transmissionTexture"
                                            | "specularColorTexture"
                                            | "specularTexture"
                                    ),
                                    _ => {
                                        return Err(unsupported_extension(root, Some(name), false));
                                    }
                                };
                                if name == VARIANTS {
                                    if !placement {
                                        return Err(format!(
                                            "{name} is only allowed on the glTF root and mesh primitives"
                                        ));
                                    }
                                    if !declared(root, name) {
                                        return Err(format!("declare {name} in extensionsUsed"));
                                    }
                                    if !value.is_object() {
                                        return Err(format!("{name} requires an extension object"));
                                    }
                                } else if !placement || !declared(root, name) || !value.is_object()
                                {
                                    let target = if name == UV { "texture" } else { "material" };
                                    return Err(format!(
                                        "declare {name} in extensionsUsed and use a {target} extension object"
                                    ));
                                }
                            }
                        }
                        "emissiveStrength" if v.is_number() => continue,
                        // gltf-json recognizes extras only on schema objects. Its
                        // contents are author data, never glTF fields or references.
                        "extras" => continue,
                        "matrix" | "targets" | "weights" | "sparse" | "camera" | "cameras"
                        | "minVersion" => {
                            return Err(format!("unsupported glTF field {k}"));
                        }
                        "attributes" if !v.is_object() => {
                            return Err("expected named objects".into());
                        }
                        "asset"
                        | "pbrMetallicRoughness"
                        | "baseColorTexture"
                        | "metallicRoughnessTexture"
                        | "normalTexture"
                        | "occlusionTexture"
                        | "emissiveTexture"
                        | "transmissionTexture"
                        | "specularColorTexture"
                        | "specularTexture"
                            if !v.is_object() =>
                        {
                            return Err("expected named objects, no nulls".into());
                        }
                        "target" if v.is_array() => {
                            return Err("expected named objects, no nulls".into());
                        }
                        "min" | "max" | "translation" | "rotation" | "scale" | "emissiveFactor"
                        | "baseColorFactor"
                            if v.as_array().is_some_and(|a| a.iter().all(Value::is_number)) =>
                        {
                            continue;
                        }
                        "count" | "byteLength" | "byteOffset" | "byteStride" if v.is_u64() => {
                            continue;
                        }
                        _ => {}
                    }
                    profile(root, v, k)?;
                }
            }
            Value::Array(items) => {
                for item in items {
                    if item.is_array() {
                        return Err("expected named objects, no nulls".into());
                    }
                    profile(root, item, site)?;
                }
            }
            Value::Null => return Err("expected named objects, no nulls".into()),
            Value::Number(n) if n.as_u64().is_some_and(|n| n > u32::MAX as u64) => {
                return Err("glTF index or enum exceeds u32".into());
            }
            _ => {}
        }
        Ok(())
    }
    if !raw.is_object() {
        return Err("expected named objects".into());
    }
    profile(&raw, &raw, "")?;
    let mut ignored = None;
    let root: json::Root =
        serde_ignored::deserialize(&mut serde_json::Deserializer::from_str(text), |path| {
            if !annotation(&path) {
                ignored = Some(path.to_string());
            }
        })
        .map_err(|e| e.to_string())?;
    if let Some(path) = ignored {
        return Err(format!(
            "unsupported glTF field {:?}",
            &path[..path.floor_char_boundary(180)]
        ));
    }
    // #280 permits unused missing views on untextured skins. Only follow
    // checked references; whole-document validation has a different contract.
    Ok(Document {
        inner: gltf::Document::from_json_without_validation(root),
        raw,
    })
}
