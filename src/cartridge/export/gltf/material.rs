//! One primitive, three ordinary surface layers, no runtime glTF state.
use super::{
    DVec3, Deserialize, Diagnostic, Document, MAX_PACKAGED_BYTES, Path, binary, mesh, png,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Material {
    #[serde(rename = "name")]
    _name: Option<String>,
    pbr_metallic_roughness: Pbr,
    normal_texture: Map,
    occlusion_texture: Option<Map>,
    emissive_texture: Option<Map>,
    emissive_factor: Option<[Box<serde_json::value::RawValue>; 3]>,
    alpha_mode: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Pbr {
    base_color_texture: Map,
    metallic_roughness_texture: Map,
    base_color_factor: Option<[f64; 4]>,
    metallic_factor: Option<f64>,
    roughness_factor: Option<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Map {
    index: usize,
    #[serde(default)]
    tex_coord: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Texture {
    sampler: usize,
    source: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Sampler {
    mag_filter: u32,
    min_filter: u32,
    wrap_s: Option<u32>,
    wrap_t: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Image {
    uri: Option<String>,
    buffer_view: Option<usize>,
    mime_type: Option<String>,
}

impl Material {
    pub(super) fn convert(
        &self,
        doc: &Document,
        data: &[u8],
        root: &Path,
        limit: usize,
        source: &mut mesh::Source,
    ) -> Result<usize, Diagnostic> {
        let p = &self.pbr_metallic_roughness;
        if p.base_color_factor.unwrap_or([1.; 4]) != [1.; 4]
            || p.metallic_factor.unwrap_or(1.) != 1.
            || p.roughness_factor.unwrap_or(1.) != 1.
        {
            return Err("use unit base color, roughness and metallic factors".into());
        }
        let opaque = match self.alpha_mode.as_deref().unwrap_or("OPAQUE") {
            "BLEND" => false,
            "OPAQUE" => true,
            _ => return Err("use BLEND or OPAQUE alphaMode".into()),
        };
        let textures = doc.textures.as_deref().unwrap_or_default();
        let images = doc.images.as_deref().unwrap_or_default();
        let samplers = doc.samplers.as_deref().unwrap_or_default();
        let mut used = vec![false; textures.len()];
        let mut sampled = vec![false; samplers.len()];
        let mut referenced = vec![false; images.len()];
        let mut resolve = |map: &Map| -> Result<usize, &'static str> {
            if map.tex_coord != 0 {
                return Err("incompatible UVs; use TEXCOORD_0 for all maps");
            }
            let t = textures.get(map.index).ok_or("invalid texture reference")?;
            let s = samplers.get(t.sampler).ok_or("invalid sampler reference")?;
            if s.mag_filter != 9728
                || s.min_filter != 9728
                || s.wrap_s.unwrap_or(10497) != 10497
                || s.wrap_t.unwrap_or(10497) != 10497
            {
                return Err("incompatible sampler; use NEAREST and REPEAT on both axes");
            }
            used[map.index] = true;
            sampled[t.sampler] = true;
            *referenced
                .get_mut(t.source)
                .ok_or("invalid image reference")? = true;
            Ok(t.source)
        };
        let base = resolve(&p.base_color_texture)?;
        let mr = resolve(&p.metallic_roughness_texture)?;
        let normal = resolve(&self.normal_texture)?;
        let ao = self
            .occlusion_texture
            .as_ref()
            .map(&mut resolve)
            .transpose()?;
        let emission = self.emissive_texture.as_ref().map(resolve).transpose()?;
        if used.contains(&false) || sampled.contains(&false) || referenced.contains(&false) {
            return Err("remove unused textures, samplers and images".into());
        }
        let packed = doc.buffers[0].uri.is_none();
        let mut views: Vec<_> = doc.accessors.iter().map(|a| a.buffer_view).collect();
        views.extend(images.iter().filter_map(|i| i.buffer_view));
        views.sort_unstable();
        if (source.skin.is_none() && doc.accessors.len() != 5)
            || views.into_iter().ne(0..doc.buffer_views.len())
        {
            return Err("use separate views for each accessor and embedded image".into());
        }
        let mut grid = None;
        let mut decoded = Vec::new();
        let mut external = 0;
        for (i, image) in images.iter().enumerate() {
            let file;
            let bytes = match (
                packed,
                image.buffer_view,
                image.uri.as_deref(),
                image.mime_type.as_deref(),
            ) {
                (true, Some(index), None, Some("image/png")) => {
                    // geometry() checked every nonempty, disjoint range against logical BIN.
                    let v = &doc.buffer_views[index];
                    if v.byte_stride.is_some() || v.target.is_some() {
                        return Err("remove image bufferView stride and target".into());
                    }
                    &data[v.byte_offset..][..v.byte_length]
                }
                (false, None, Some(uri), None | Some("image/png")) => {
                    let name = format!("image{i}.png");
                    if uri != name {
                        return Err(
                            format!("disallowed image URI; use {name} in project root").into()
                        );
                    }
                    let cap = limit.min(MAX_PACKAGED_BYTES - data.len() - external);
                    file = binary(root, &name, cap)?;
                    if file.len() > cap {
                        return Err(Diagnostic::new(
                            "limit",
                            format!("{name}: exceeds binary allowance"),
                        ));
                    }
                    external += file.len();
                    file.as_slice()
                }
                _ => {
                    return Err(
                        "use external PNGs for glTF or embedded image/png views for GLB".into(),
                    );
                }
            };
            decoded.push(
                png::decode(bytes, &mut grid, images.len())
                    .map_err(|why| format!("image {i}: {why}"))?,
            );
        }
        let mut color = decoded[base].clone();
        let mut orme = decoded[mr].clone();
        let mut factor = [0.; 3];
        if let Some(tokens) = &self.emissive_factor {
            for (value, token) in factor.iter_mut().zip(tokens) {
                let raw = token.get();
                *value = serde_json::from_str::<f64>(raw)
                    .map_err(|_| "emissiveFactor must contain numbers")?;
                if !(0.0..=1.).contains(value) {
                    return Err("emissiveFactor must be in [0,1]".into());
                }
                // Exponent digits don't make an authored zero nonzero.
                let significand = raw.split(['e', 'E']).next().unwrap();
                if *value == 0. && significand.bytes().any(|b| matches!(b, b'1'..=b'9')) {
                    return Err(
                        "emissiveFactor underflows binary64; use a representable value".into(),
                    );
                }
            }
        }
        for (i, (c, packed)) in color.iter_mut().zip(&mut orme).enumerate() {
            if opaque {
                c[3] = 255;
            }
            packed[0] = ao.map_or(255, |a| decoded[a][i][0]);
            let rgb = emission.map_or([255; 4], |e| decoded[e][i]);
            packed[3] = mask(*c, rgb, factor).ok_or_else(|| {
                format!("unrepresentable emission at texel {i}; use albedo times a UNORM8 mask")
            })?;
        }
        let layers = vec![color, orme, std::mem::take(&mut decoded[normal])];
        let images = mesh::ImageSource {
            size: grid.unwrap(),
            layers,
        };
        doc.surface(data, source, images)?;
        Ok(external)
    }
}

// Fixed draw strength 1. Compare *all* linear components after quantization,
// including zero albedo. Never infer a ratio from opacity or normal-map alpha.
fn mask(base: [u8; 4], emission: [u8; 4], factor: [f64; 3]) -> Option<u8> {
    fn linear(code: u8) -> f64 {
        let x = f64::from(code) / 255.;
        if x <= 0.04045 {
            x / 12.92
        } else {
            ((x + 0.055) / 1.055).powf(2.4)
        }
    }
    let mut mask = None;
    for i in 0..3 {
        let a = linear(base[i]);
        let e = linear(emission[i]) * factor[i];
        // A positive product that underflowed cannot be encoded as a zero mask.
        if e == 0. && emission[i] != 0 && factor[i] > 0. {
            return None;
        }
        if a == 0. && e == 0. {
            continue;
        }
        let m = *mask.get_or_insert_with(|| (255. * e / a).round() as u8);
        if (a * (f64::from(m) / 255.) - e).abs() > e * 1e-12 {
            return None;
        }
    }
    Some(mask.unwrap_or(0))
}

impl Document {
    fn surface(
        &self,
        data: &[u8],
        source: &mut mesh::Source,
        images: mesh::ImageSource,
    ) -> Result<(), &'static str> {
        let primitive = &self.meshes[0].primitives[0];
        let a = &primitive.attributes;
        let (Some(n), Some(t), Some(uv)) = (a.normal, a.tangent, a.uv) else {
            return Err("provide NORMAL, TANGENT and TEXCOORD_0");
        };
        let mut ids = [a.position, primitive.indices, n, t, uv];
        ids.sort_unstable();
        if ids.windows(2).any(|pair| pair[0] == pair[1])
            || [a.joints, a.weights, a.more_joints, a.more_weights]
                .into_iter()
                .flatten()
                .any(|id| ids.contains(&id))
        {
            return Err("use distinct surface, skin and index accessors");
        }
        let rows = |id, kind: &str, width| {
            let accessor = self.accessor(id)?;
            if accessor.component_type != 5126
                || accessor.kind != kind
                || accessor.count != source.positions.len()
                || accessor.min.is_some()
                || accessor.max.is_some()
            {
                return Err(
                    "use dense FLOAT NORMAL, TANGENT and TEXCOORD_0 without bounds in vertex order",
                );
            }
            accessor.elements(self, data, width, Some(34962))
        };
        let normals = rows(n, "VEC3", 12)?;
        let tangents = rows(t, "VEC4", 16)?;
        let coords = rows(uv, "VEC2", 8)?;
        // rig() requires an identity mesh node. Joint transforms apply at draw time.
        let basis = if source.skin.is_some() {
            glam::DMat3::IDENTITY
        } else {
            self.transform()?.matrix3
        };
        let inverse_transpose = basis.inverse().transpose();
        let mut ns = Vec::new();
        let mut ts = Vec::new();
        for (n, t) in normals.zip(tangents) {
            let n = DVec3::from(mesh::point(n).map(f64::from));
            let sign = f32::from_le_bytes(t[12..].try_into().unwrap());
            let t = DVec3::from(mesh::point(t).map(f64::from));
            if ![n, t]
                .iter()
                .all(|v| (0.999999..=1.000001).contains(&v.length_squared()))
                || n.dot(t).abs() > 1e-6
                || sign.abs() != 1.
            {
                return Err("use orthogonal unit NORMAL and TANGENT with sign +/-1");
            }
            let n = (inverse_transpose * n).normalize();
            let t = basis * t;
            let t = (t - n * n.dot(t)).normalize();
            ns.push(n.as_vec3().to_array());
            ts.push(t.as_vec3().extend(sign).to_array());
        }
        let uv = coords
            .map(|b| [0, 4].map(|i| f32::from_le_bytes(b[i..i + 4].try_into().unwrap())))
            .collect();
        source.normals = Some(ns);
        source.surface = Some(mesh::Surface {
            uv,
            tangents: ts,
            colors: None,
            images: Some(images),
        });
        source.packing = Some(Default::default());
        Ok(())
    }
}
