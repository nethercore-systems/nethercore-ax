//! Restricted glTF 2.0 source for static-v1. No URI resolution or scene selection
//! at runtime. Require the entire scene to describe one indexed relief.
use super::{Diagnostic, MAX_PACKAGED_BYTES, limited_input, mesh, regular_file};
use glam::{DAffine3, DQuat, DVec3};
use serde::Deserialize;
use std::{io::Read, path::Path};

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
    accessors: [Accessor; 2],
    buffer_views: [View; 2],
    buffers: [Buffer; 1],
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
    attributes: Attributes,
    indices: usize,
    mode: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Attributes {
    #[serde(rename = "POSITION")]
    position: usize,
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
        if self.asset.version != "2.0" || self.scene != 0 {
            return Err("expected glTF 2.0 and scene 0");
        }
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

    fn geometry(&self, data: &[u8]) -> Result<mesh::Source, &'static str> {
        let world = self.transform()?;
        let [mesh] = self.meshes.as_slice() else {
            return Err("export exactly one mesh");
        };
        let [primitive] = mesh.primitives.as_slice() else {
            return Err("export exactly one primitive");
        };
        let get = |i: usize| self.accessors.get(i).ok_or("invalid accessor index");
        let pos = get(primitive.attributes.position)?;
        let idx = get(primitive.indices)?;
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
        let xyz = pos.elements(&self.buffer_views, data, 12)?;
        let indices = idx.elements(&self.buffer_views, data, width)?;
        let [a, b] = &self.buffer_views;
        // Both ends are within the acquired buffer, so the sums fit.
        if a.byte_offset + a.byte_length > b.byte_offset
            && b.byte_offset + b.byte_length > a.byte_offset
        {
            return Err("use non-overlapping position and index bufferViews");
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
        for p in &mut positions {
            *p = world
                .transform_point3(DVec3::from(p.map(f64::from)))
                .as_vec3()
                .to_array();
        }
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
            packing: None,
            positions,
            triangles,
            normals: None,
            skin: None,
            surface: None,
        })
    }
}

impl Accessor {
    fn elements<'a>(
        &self,
        views: &[View],
        data: &'a [u8],
        size: usize,
    ) -> Result<impl Iterator<Item = &'a [u8]> + 'a, &'static str> {
        let v = views
            .get(self.buffer_view)
            .ok_or("invalid bufferView index")?;
        let view = data
            .get(v.byte_offset..)
            .and_then(|b| b.get(..v.byte_length))
            .ok_or("bufferView exceeds buffer")?;
        let position = size == 12;
        let alignment = size.min(4);
        let stride = v.byte_stride.unwrap_or(size);
        if v.buffer != 0
            || v.target
                .is_some_and(|t| t != if position { 34962 } else { 34963 })
            || self.normalized
            || !self.byte_offset.is_multiple_of(alignment)
            || !v.byte_offset.is_multiple_of(alignment)
            || v.byte_stride.is_some()
                && (!position || !(12..=252).contains(&stride) || !stride.is_multiple_of(4))
        {
            return Err("invalid buffer, target, normalization, alignment or stride");
        }
        let bytes = view
            .get(self.byte_offset..)
            .ok_or("invalid accessor offset")?;
        let count = self.count;
        if count == 0 || bytes.len() < size || count - 1 > (bytes.len() - size) / stride {
            return Err("accessor count exceeds bufferView or is zero");
        }
        Ok(bytes
            .chunks(stride)
            .take(count)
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
    Ok((doc.geometry(data).map_err(invalid)?, original))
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
    fn shape(v: &serde_json::Value) -> bool {
        match v {
            serde_json::Value::Null => false,
            serde_json::Value::Object(fields) => fields.iter().all(|(k, v)| {
                (!matches!(k.as_str(), "attributes" | "asset") || v.is_object()) && shape(v)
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
            "invalid or unsupported static geometry at line {}: {:?}",
            e.line(),
            &msg[..msg.floor_char_boundary(180)]
        )
    })
}
