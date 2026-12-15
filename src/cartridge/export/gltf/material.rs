//! One primitive, three ordinary surface layers, no runtime glTF state.
use super::{DVec3, Diagnostic, Document, MAX_PACKAGED_BYTES, Path, binary, mesh, numbers, png};
use gltf::{
    Semantic::*,
    accessor::{DataType::F32, Dimensions::*},
    buffer::Target::ArrayBuffer,
    json::{
        Material,
        material::AlphaMode,
        texture::{MagFilter, MinFilter, WrappingMode},
        validation::Checked::Valid,
    },
};

// gltf stores f32 factors. The mask contract distinguishes 112/255 from its
// f32 rounding and authored zero from a nonzero token below binary64.
#[derive(serde::Deserialize)]
struct Emission {
    #[serde(rename = "emissiveFactor")]
    factor: Option<[Box<serde_json::value::RawValue>; 3]>,
}

impl Document {
    pub(super) fn convert(
        &self,
        material: &Material,
        text: &str,
        data: &[u8],
        root: &Path,
        limit: usize,
        source: &mut mesh::Source,
    ) -> Result<usize, Diagnostic> {
        let p = &material.pbr_metallic_roughness;
        let raw = &self.raw["materials"][0]["pbrMetallicRoughness"];
        if numbers(raw.get("baseColorFactor"), [1.; 4])? != [1.; 4]
            || ["metallicFactor", "roughnessFactor"]
                .iter()
                .any(|k| raw.get(k).is_some_and(|v| v.as_f64() != Some(1.)))
        {
            return Err("use unit base color, roughness and metallic factors".into());
        }
        let opaque = match material.alpha_mode {
            Valid(AlphaMode::Blend) => false,
            Valid(AlphaMode::Opaque) => true,
            _ => return Err("use BLEND or OPAQUE alphaMode".into()),
        };
        let (textures, images, samplers) = (&self.textures, &self.images, &self.samplers);
        let mut used = vec![false; textures.len()];
        let mut sampled = vec![false; samplers.len()];
        let mut referenced = vec![false; images.len()];
        let mut resolve = |index: usize, uv: u32| -> Result<usize, &'static str> {
            if uv != 0 {
                return Err("incompatible UVs; use TEXCOORD_0 for all maps");
            }
            let t = textures.get(index).ok_or("invalid texture reference")?;
            let sampler = t.sampler.ok_or("missing sampler")?.value();
            let s = samplers.get(sampler).ok_or("invalid sampler reference")?;
            if s.mag_filter != Some(Valid(MagFilter::Nearest))
                || s.min_filter != Some(Valid(MinFilter::Nearest))
                || s.wrap_s != Valid(WrappingMode::Repeat)
                || s.wrap_t != Valid(WrappingMode::Repeat)
            {
                return Err("incompatible sampler; use NEAREST and REPEAT on both axes");
            }
            used[index] = true;
            sampled[sampler] = true;
            *referenced
                .get_mut(t.source.value())
                .ok_or("invalid image reference")? = true;
            Ok(t.source.value())
        };
        let base = p
            .base_color_texture
            .as_ref()
            .ok_or("missing base color texture")?;
        let mr = p
            .metallic_roughness_texture
            .as_ref()
            .ok_or("missing metallic roughness texture")?;
        let normal = material
            .normal_texture
            .as_ref()
            .ok_or("missing normal texture")?;
        let base = resolve(base.index.value(), base.tex_coord)?;
        let mr = resolve(mr.index.value(), mr.tex_coord)?;
        let normal = resolve(normal.index.value(), normal.tex_coord)?;
        let ao = material
            .occlusion_texture
            .as_ref()
            .map(|m| resolve(m.index.value(), m.tex_coord))
            .transpose()?;
        let emission = material
            .emissive_texture
            .as_ref()
            .map(|m| resolve(m.index.value(), m.tex_coord))
            .transpose()?;
        if used.contains(&false) || sampled.contains(&false) || referenced.contains(&false) {
            return Err("remove unused textures, samplers and images".into());
        }
        let packed = self.buffers[0].uri.is_none();
        let mut views: Vec<_> = self
            .accessors
            .iter()
            .filter_map(|a| a.buffer_view.map(|i| i.value()))
            .collect();
        views.extend(
            images
                .iter()
                .filter_map(|i| i.buffer_view.map(|v| v.value())),
        );
        views.sort_unstable();
        if (source.skin.is_none() && self.accessors.len() != 5)
            || views.into_iter().ne(0..self.buffer_views.len())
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
                image.mime_type.as_ref().map(|m| m.0.as_str()),
            ) {
                (true, Some(index), None, Some("image/png")) => {
                    // geometry() checked every nonempty, disjoint range against logical BIN.
                    let v = &self.buffer_views[index.value()];
                    if v.byte_stride.is_some() || v.target.is_some() {
                        return Err("remove image bufferView stride and target".into());
                    }
                    &data[v.byte_offset.unwrap_or_default().0 as usize..]
                        [..v.byte_length.0 as usize]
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
        #[derive(serde::Deserialize)]
        struct Factors {
            materials: [Emission; 1],
        }
        let factors: Factors = serde_json::from_str(text).map_err(|_| "invalid emissiveFactor")?;
        if let Some(tokens) = &factors.materials[0].factor {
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
        self.surface(data, source, images)?;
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
        let [Some(n), Some(t), Some(uv)] =
            [Normals, Tangents, TexCoords(0)].map(|k| a.get(&Valid(k)).copied())
        else {
            return Err("provide NORMAL, TANGENT and TEXCOORD_0");
        };
        let mut ids = [a[&Valid(Positions)], primitive.indices.unwrap(), n, t, uv];
        ids.sort_unstable_by_key(|i| i.value());
        if ids.windows(2).any(|pair| pair[0] == pair[1])
            || a.iter()
                .any(|(k, id)| matches!(k, Valid(Joints(_) | Weights(_))) && ids.contains(id))
        {
            return Err("use distinct surface, skin and index accessors");
        }
        let attribute = |id, kind| {
            let accessor = self.accessor(id)?;
            if accessor.data_type() != F32
                || accessor.dimensions() != kind
                || accessor.count() != source.positions.len()
                || accessor.min().is_some()
                || accessor.max().is_some()
            {
                return Err(
                    "use dense FLOAT NORMAL, TANGENT and TEXCOORD_0 without bounds in vertex order",
                );
            }
            Ok(accessor)
        };
        let normals = self.rows::<[f32; 3]>(attribute(n, Vec3)?, data, Some(ArrayBuffer))?;
        let tangents = self.rows::<[f32; 4]>(attribute(t, Vec4)?, data, Some(ArrayBuffer))?;
        let coords = self.rows::<[f32; 2]>(attribute(uv, Vec2)?, data, Some(ArrayBuffer))?;
        // rig() requires an identity mesh node. Joint transforms apply at draw time.
        let basis = if source.skin.is_some() {
            glam::DMat3::IDENTITY
        } else {
            self.transform()?.matrix3
        };
        let inverse_transpose = basis.inverse().transpose();
        let mut ns = Vec::new();
        let mut ts = Vec::new();
        for (n, [x, y, z, sign]) in normals.zip(tangents) {
            let n = DVec3::from(n.map(f64::from));
            let t = DVec3::from([x, y, z].map(f64::from));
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

        source.normals = Some(ns);
        source.surface = Some(mesh::Surface {
            uv: coords.collect(),
            tangents: ts,
            colors: None,
            images: Some(images),
        });
        source.packing = Some(Default::default());
        Ok(())
    }
}
