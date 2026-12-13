//! Restricted glTF 2.0 source for indexed meshes. No URI resolution or scene selection
//! at runtime. Require the entire scene to describe one indexed relief.
use super::{Diagnostic, MAX_PACKAGED_BYTES, limited_input, mesh, regular_file};
use glam::{DAffine3, DQuat, DVec3};
use serde::Deserialize;
use std::{io::Read, path::Path};

mod material;
mod png;
mod rig;

pub(super) const NAME: &str = "mesh.gltf";
pub(super) const GLB: &str = "mesh.glb";
const MAX_JSON: usize = 64 << 10;
const BUFFER: &str = "mesh.bin";

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Document {
    asset: Asset,
    #[serde(default)]
    scene: usize,
    scenes: Vec<Scene>,
    nodes: Vec<Node>,
    meshes: Vec<Mesh>,
    accessors: Vec<Accessor>,
    buffer_views: Vec<View>,
    buffers: [Buffer; 1],
    skins: Option<Vec<rig::Skin>>,
    animations: Option<Vec<rig::Animation>>,
    materials: Option<[material::Material; 1]>,
    textures: Option<Vec<material::Texture>>,
    samplers: Option<Vec<material::Sampler>>,
    images: Option<Vec<material::Image>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Asset {
    version: String,
    #[serde(rename = "copyright")]
    _copyright: Option<String>,
    #[serde(rename = "generator")]
    _generator: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Scene {
    nodes: Vec<usize>,
    #[serde(rename = "name")]
    _name: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Node {
    mesh: Option<usize>,
    skin: Option<usize>,
    children: Option<Vec<usize>>,
    translation: Option<[f64; 3]>,
    rotation: Option<[f64; 4]>,
    scale: Option<[f64; 3]>,
    #[serde(rename = "name")]
    _name: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Mesh {
    primitives: Vec<Primitive>,
    #[serde(rename = "name")]
    _name: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Primitive {
    material: Option<usize>,
    attributes: Attributes,
    indices: usize,
    mode: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Attributes {
    #[serde(rename = "POSITION")]
    position: usize,
    #[serde(rename = "NORMAL")]
    normal: Option<usize>,
    #[serde(rename = "TANGENT")]
    tangent: Option<usize>,
    #[serde(rename = "TEXCOORD_0")]
    uv: Option<usize>,
    #[serde(rename = "JOINTS_0")]
    joints: Option<usize>,
    #[serde(rename = "WEIGHTS_0")]
    weights: Option<usize>,
    #[serde(rename = "JOINTS_1")]
    more_joints: Option<usize>,
    #[serde(rename = "WEIGHTS_1")]
    more_weights: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Accessor {
    buffer_view: usize,
    #[serde(default)]
    byte_offset: usize,
    component_type: u32,
    count: usize,
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    normalized: bool,
    min: Option<Vec<f64>>,
    max: Option<Vec<f64>>,
    #[serde(rename = "name")]
    _name: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct View {
    buffer: usize,
    #[serde(default)]
    byte_offset: usize,
    byte_length: usize,
    byte_stride: Option<usize>,
    target: Option<u32>,
    #[serde(rename = "name")]
    _name: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Buffer {
    uri: Option<String>,
    byte_length: usize,
    #[serde(rename = "name")]
    _name: Option<String>,
}

impl Document {
    fn transform(&self) -> Result<DAffine3, &'static str> {
        let [scene] = self.scenes.as_slice() else {
            return Err("export exactly one scene");
        };
        let [mut index] = scene.nodes[..] else {
            return Err("expected one scene root");
        };

        let mut world = DAffine3::IDENTITY;
        // A single chain ending at the mesh must visit every node. A cycle
        // cannot reach a leaf; stop after N steps without following it forever.
        for step in 1..=self.nodes.len() {
            let node = self.nodes.get(index).ok_or("invalid node reference")?;
            let scale = DVec3::from(node.scale.unwrap_or([1.; 3]));
            let rotation = DQuat::from_array(node.rotation.unwrap_or([0., 0., 0., 1.]));
            if scale.min_element() <= 0. || (rotation.length() - 1.).abs() > 1e-6 {
                return Err("use positive scale and a unit XYZW rotation");
            }
            world *= DAffine3::from_scale_rotation_translation(
                scale,
                rotation.normalize(),
                node.translation.unwrap_or_default().into(),
            );
            if !super::scene::valid_world(&world.to_cols_array().map(|n| n as f32)) {
                return Err("invalid or singular node transform");
            }
            match (node.mesh, node.children.as_deref()) {
                (None, Some([child])) => index = *child,
                (Some(0), None) if step == self.nodes.len() => return Ok(world),
                _ => break,
            }
        }
        Err("export one node chain ending in mesh 0; ambiguous or cyclic scene")
    }

    fn accessor(&self, index: usize) -> Result<&Accessor, &'static str> {
        self.accessors.get(index).ok_or("invalid accessor index")
    }

    fn geometry(&self, data: &[u8]) -> Result<mesh::Source, &'static str> {
        if self.asset.version != "2.0" || self.scene != 0 {
            return Err("expected glTF 2.0 and scene 0");
        }
        let [mesh] = self.meshes.as_slice() else {
            return Err("export exactly one mesh");
        };
        let [primitive] = mesh.primitives.as_slice() else {
            return Err("export exactly one primitive");
        };
        let attr = &primitive.attributes;
        let skinned = self.skins.is_some()
            || self.animations.is_some()
            || self.nodes.iter().any(|n| n.skin.is_some())
            || [
                attr.joints,
                attr.weights,
                attr.more_joints,
                attr.more_weights,
            ]
            .iter()
            .any(Option::is_some);
        let textured = primitive.material.is_some()
            || self.materials.is_some()
            || self.textures.is_some()
            || self.images.is_some()
            || self.samplers.is_some()
            || attr.normal.is_some()
            || attr.tangent.is_some()
            || attr.uv.is_some();
        if textured && (primitive.material != Some(0) || self.materials.is_none()) {
            return Err("use one material 0 with NORMAL, TANGENT and TEXCOORD_0");
        }
        if !textured && !skinned && (self.accessors.len() != 2 || self.buffer_views.len() != 2) {
            return Err("use two accessors and two bufferViews for a static mesh");
        }
        let pos = self.accessor(attr.position)?;
        let idx = self.accessor(primitive.indices)?;
        if primitive.mode.unwrap_or(4) != 4
            || pos.kind != "VEC3"
            || pos.component_type != 5126
            || pos.count < 3
            || idx.kind != "SCALAR"
            || !idx.count.is_multiple_of(3)
            || pos.buffer_view == idx.buffer_view
        {
            return Err("use indexed TRIANGLES and FLOAT VEC3 POSITION in separate views");
        }
        let width = match idx.component_type {
            5121 => 1,
            5123 => 2,
            5125 => 4,
            _ => return Err("use unsigned byte, short or int indices"),
        };
        let xyz = pos.elements(self, data, 12, Some(34962))?;
        let indices = idx.elements(self, data, width, Some(34963))?;
        let mut views: Vec<_> = self.buffer_views.iter().collect();
        views.sort_unstable_by_key(|v| v.byte_offset);
        let mut end = 0;
        for v in views {
            if v.byte_offset < end {
                return Err("use non-overlapping bufferViews");
            }
            end = v
                .byte_offset
                .checked_add(v.byte_length)
                .filter(|&n| n <= data.len())
                .ok_or("bufferView exceeds buffer")?;
            if v.buffer != 0 || v.byte_length == 0 {
                return Err("expected a nonempty view of buffer 0");
            }
        }
        // A combined mesh has a variable accessor set. Check even unconsumed
        // declarations without counting references (tracks can share times).
        if textured && skinned {
            for accessor in &self.accessors {
                let view = self
                    .buffer_views
                    .get(accessor.buffer_view)
                    .ok_or("invalid bufferView index")?;
                accessor.check_extent(view)?;
            }
        }
        // Both accessors fit actual bytes before either count drives allocation.
        let mut positions: Vec<_> = xyz.map(mesh::point).collect();
        for (declared, actual) in [pos.min.as_deref(), pos.max.as_deref()]
            .into_iter()
            .zip(mesh::bounds(positions.iter().copied())?)
        {
            if !declared.is_some_and(|d| d.iter().map(|&n| n as f32).eq(actual)) {
                return Err("POSITION min/max must match local bounds");
            }
        }
        let skin = if skinned {
            Some(self.rig(attr, data, pos.count)?)
        } else {
            let world = self.transform()?;
            for p in &mut positions {
                *p = world
                    .transform_point3(DVec3::from(p.map(f64::from)))
                    .as_vec3()
                    .to_array();
            }
            None
        };
        let mut triangles = vec![[0; 3]; idx.count / 3];
        let (mut min, mut max) = (u32::MAX, 0);
        for (out, bytes) in triangles.as_flattened_mut().iter_mut().zip(indices) {
            if bytes.iter().all(|&b| b == 255) {
                return Err("reserved primitive restart index");
            }
            let mut word = [0; 4];
            word[..width].copy_from_slice(bytes);
            let index = u32::from_le_bytes(word);
            min = min.min(index);
            max = max.max(index);
            *out = index;
        }
        if idx.min.as_deref().is_some_and(|a| a != [f64::from(min)])
            || idx.max.as_deref().is_some_and(|a| a != [f64::from(max)])
        {
            return Err("incorrect index min/max");
        }
        Ok(mesh::Source {
            packing: skin.as_ref().map(|_| Default::default()),
            positions,
            triangles,
            normals: None,
            skin,
            surface: None,
        })
    }
}

impl Accessor {
    fn check_extent(&self, view: &View) -> Result<(), &'static str> {
        let component: usize = match self.component_type {
            5120 | 5121 => 1,
            5122 | 5123 => 2,
            5125 | 5126 => 4,
            _ => return Err("invalid accessor component type"),
        };
        let (rows, columns) = match self.kind.as_str() {
            "SCALAR" => (1, 1),
            "VEC2" => (2, 1),
            "VEC3" => (3, 1),
            "VEC4" => (4, 1),
            "MAT2" => (2, 2),
            "MAT3" => (3, 3),
            "MAT4" => (4, 4),
            _ => return Err("invalid accessor type"),
        };
        // Matrix columns start on four-byte boundaries; the last may omit padding.
        let column = rows * component;
        let pitch = if columns == 1 {
            column
        } else {
            column.next_multiple_of(4)
        };
        let alignment = if columns == 1 { component } else { 4 };
        let stride = self.checked_stride(view, alignment, columns * pitch)?;
        self.check_count(view.byte_length, (columns - 1) * pitch + column, stride)
    }

    fn checked_stride(
        &self,
        view: &View,
        alignment: usize,
        packed: usize,
    ) -> Result<usize, &'static str> {
        // Checking each offset also aligns their sum without adding untrusted sizes.
        if !self.byte_offset.is_multiple_of(alignment)
            || !view.byte_offset.is_multiple_of(alignment)
        {
            return Err("invalid accessor alignment");
        }
        if let Some(stride) = view.byte_stride
            && (!(4..=252).contains(&stride) || !stride.is_multiple_of(4) || stride < packed)
        {
            return Err(
                "invalid accessor stride; use a multiple of 4 from 4 to 252 at least as large as the padded element",
            );
        }
        Ok(view.byte_stride.unwrap_or(packed))
    }

    fn check_count(&self, length: usize, size: usize, stride: usize) -> Result<(), &'static str> {
        let available = length
            .checked_sub(self.byte_offset)
            .ok_or("invalid accessor offset")?;
        if stride < size
            || self.count == 0
            || available < size
            || self.count - 1 > (available - size) / stride
        {
            return Err("accessor count exceeds bufferView or is zero");
        }
        Ok(())
    }

    fn elements<'a>(
        &self,
        doc: &Document,
        data: &'a [u8],
        size: usize,
        target: Option<u32>,
    ) -> Result<impl Iterator<Item = &'a [u8]> + 'a, &'static str> {
        let v = doc
            .buffer_views
            .get(self.buffer_view)
            .ok_or("invalid bufferView index")?;
        let view = data
            .get(v.byte_offset..)
            .and_then(|b| b.get(..v.byte_length))
            .ok_or("bufferView exceeds buffer")?;

        if v.buffer != 0
            || v.target.is_some() && v.target != target
            || self.normalized
            || v.byte_stride.is_some() && target != Some(34962)
        {
            return Err("invalid buffer, target, normalization or stride");
        }
        let stride = self.checked_stride(v, size.min(4), size)?;
        self.check_count(view.len(), size, stride)?;
        Ok(view[self.byte_offset..]
            .chunks(stride)
            .take(self.count)
            .map(move |chunk| &chunk[..size]))
    }
}

fn binary(root: &Path, name: &str, limit: usize) -> Result<Vec<u8>, Diagnostic> {
    let mut data = Vec::new();
    regular_file(root, name)?
        .take(limit as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|_| Diagnostic::new("io", format!("{name}: cannot read buffer")))?;
    Ok(data)
}

// Borrow both chunks only after checking their extents against actual input.
fn unpack(bytes: &[u8]) -> Result<(&str, &[u8]), &'static str> {
    fn chunk<'a>(bytes: &'a [u8], tag: &[u8; 4]) -> Result<(&'a [u8], &'a [u8]), &'static str> {
        let (length, rest) = bytes.split_first_chunk().ok_or("truncated chunk length")?;
        let rest = rest
            .strip_prefix(tag)
            .ok_or("expected JSON then BIN chunks")?;
        let length = u32::from_le_bytes(*length) as usize;
        if !length.is_multiple_of(4) {
            return Err("expected 4-byte aligned chunk length");
        }
        rest.split_at_checked(length).ok_or("truncated chunk data")
    }
    let rest = bytes
        .strip_prefix(b"glTF\x02\0\0\0")
        .ok_or("expected GLB 2 header")?;
    let (length, rest) = rest.split_first_chunk().ok_or("truncated GLB header")?;
    if u32::from_le_bytes(*length) as usize != bytes.len() {
        return Err("GLB length does not match file");
    }
    let (json, rest) = chunk(rest, b"JSON")?;
    let (bin, tail) = chunk(rest, b"BIN\0")?;
    if !tail.is_empty() {
        return Err("unsupported trailing chunks or bytes after BIN");
    }
    if json.len() > MAX_JSON || bin.len() > MAX_PACKAGED_BYTES {
        return Err("JSON or BIN chunk exceeds import allowance");
    }
    let text = std::str::from_utf8(json).map_err(|_| "expected UTF-8 JSON")?;
    if !text.trim_end_matches(' ').ends_with('}') {
        return Err("expected a JSON object with space padding");
    }
    Ok((text, bin))
}

pub(super) fn load(
    root: &Path,
    name: &str,
    limit: usize,
) -> Result<(mesh::Source, usize), Diagnostic> {
    let invalid = |why: &str| Diagnostic::new("invalid", format!("{name}: {why}"));
    let packed;
    let external;
    let (text, embedded) = if name == GLB {
        // One host input including the 12-byte header and two chunk headers.
        let cap = limit.min(28 + MAX_JSON + MAX_PACKAGED_BYTES);
        packed = binary(root, GLB, cap)?;
        if packed.len() > cap {
            return Err(Diagnostic::new(
                "limit",
                "mesh.glb: input exceeds host allowance",
            ));
        }
        let (text, bin) = unpack(&packed).map_err(invalid)?;
        (text, Some((bin, packed.len())))
    } else {
        external = limited_input(root, NAME, limit.min(MAX_JSON))?;
        (external.as_str(), None)
    };
    let doc = parse(text).map_err(|why| invalid(&why))?;
    let [buffer] = &doc.buffers;
    let length = buffer.byte_length;
    if length == 0 || length > limit.min(MAX_PACKAGED_BYTES) {
        return Err(Diagnostic::new(
            "limit",
            format!("{name}: buffer byteLength is zero or exceeds host allowance"),
        ));
    }
    // Never pass a URI from the document to the OS, even for a local file.
    let sidecar;
    let (data, original) = if let Some((bin, size)) = embedded {
        if buffer.uri.is_some() {
            return Err(invalid("remove buffer URI; use the packed BIN chunk"));
        }
        let (data, padding) = bin
            .split_at_checked(length)
            .ok_or_else(|| invalid("BIN shorter than buffer byteLength"))?;
        if padding.len() > 3 || padding.iter().any(|&b| b != 0) {
            return Err(invalid("expected at most three zero bytes of BIN padding"));
        }
        (data, size)
    } else {
        if buffer.uri.as_deref() != Some(BUFFER) {
            return Err(invalid(
                "disallowed buffer URI; use mesh.bin in the project root",
            ));
        }
        sidecar = binary(root, BUFFER, length)?;
        if sidecar.len() != length {
            return Err(invalid(
                "mesh.bin truncated or oversized; match buffer byteLength exactly",
            ));
        }
        (sidecar.as_slice(), text.len() + length)
    };
    let mut source = doc.geometry(data).map_err(invalid)?;
    let mut original = original;
    if let Some([material]) = &doc.materials {
        original += material
            .convert(&doc, data, root, limit, &mut source)
            .map_err(|e| Diagnostic::new(e.code, format!("{name}: material 0: {}", e.detail)))?;
    }
    Ok((source, original))
}

fn parse(text: &str) -> Result<Document, String> {
    // Report a required extension even if its payload precedes the declaration.
    // Also exclude positional arrays (accepted as structs by Serde) and nulls.
    let value: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    if let Some(required) = value.get("extensionsRequired") {
        let name = required[0].as_str().unwrap_or("invalid declaration");
        return Err(format!(
            "unsupported required extension {:?}; export core glTF 2.0",
            &name[..name.floor_char_boundary(80)]
        ));
    }
    if value.get("materials").is_some() && value.get("extensionsUsed").is_some() {
        return Err(
            "material: unsupported extensionsUsed; use core glTF without texture transforms".into(),
        );
    }
    fn shape(v: &serde_json::Value) -> bool {
        match v {
            serde_json::Value::Null => false,
            serde_json::Value::Object(fields) => fields.iter().all(|(k, v)| {
                (!matches!(
                    k.as_str(),
                    "attributes"
                        | "asset"
                        | "pbrMetallicRoughness"
                        | "baseColorTexture"
                        | "metallicRoughnessTexture"
                        | "normalTexture"
                        | "occlusionTexture"
                        | "emissiveTexture"
                ) || v.is_object())
                    && !(k == "target" && v.is_array())
                    && shape(v)
            }),
            serde_json::Value::Array(items) => items.iter().all(|v| !v.is_array() && shape(v)),
            _ => true,
        }
    }
    if !value.is_object() || !shape(&value) {
        return Err("expected named objects, no nulls".into());
    }
    // Read the original bytes, not the map: duplicate fields must be errors.
    serde_json::from_str(text).map_err(|e| {
        let msg = e.to_string();
        format!(
            "invalid or unsupported glTF data at line {}: {:?}",
            e.line(),
            &msg[..msg.floor_char_boundary(180)]
        )
    })
}
