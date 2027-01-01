//! Base color, ORM, normal, emissive and transmission layers. No runtime glTF state.
use super::super::ExternalImages;
use super::{DVec3, Diagnostic, Document, Path, artwork_file, mesh, numbers, png};
use crate::cartridge::generation::Slot;
use gltf::{
    Semantic::*,
    accessor::{DataType::F32, Dimensions::*},
    buffer::Target::ArrayBuffer,
    json::{
        material::AlphaMode,
        texture::{MagFilter, MinFilter, WrappingMode},
        validation::Checked::Valid,
    },
};
use serde_json::value::RawValue;

// A nonzero token can underflow before the typed glTF reader sees it.
// Losing it turns an emitter black or a transparent cutout solid.
#[derive(serde::Deserialize)]
struct SourceFactors {
    #[serde(rename = "alphaCutoff")]
    cutoff: Option<Box<RawValue>>,
    #[serde(rename = "emissiveFactor")]
    factor: Option<[Box<RawValue>; 3]>,
    #[serde(default)]
    extensions: std::collections::BTreeMap<String, ExtensionFactors>,
}

#[derive(serde::Deserialize)]
struct ExtensionFactors {
    #[serde(rename = "emissiveStrength")]
    strength: Option<Box<RawValue>>,
    #[serde(rename = "transmissionFactor")]
    transmission: Option<Box<RawValue>>,
}

fn source_number(token: &RawValue, field: &str) -> Result<f64, String> {
    let raw = token.get();
    let value =
        serde_json::from_str::<f64>(raw).map_err(|_| format!("{field} requires a number"))?;
    // Exponent digits don't make an authored zero nonzero.
    let significand = raw.split(['e', 'E']).next().unwrap();
    if value == 0. && significand.bytes().any(|b| matches!(b, b'1'..=b'9')) {
        return Err(format!(
            "{field} underflows binary64; use a representable value"
        ));
    }
    Ok(value)
}

// The mesh owns only adjacent, regular PNG files. Decode escapes once before
// checking for path components on either platform.
fn image_name(uri: &str) -> Result<std::borrow::Cow<'_, str>, &'static str> {
    const ERROR: &str = "disallowed image URI; use a PNG filename beside the glTF";
    let name = percent_encoding::percent_decode_str(uri)
        .decode_utf8()
        .map_err(|_| ERROR)?;
    if name.starts_with(['.', ' '])
        || name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|', '#', '%'])
        || name.chars().any(char::is_control)
        || !name
            .rsplit_once('.')
            .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("png"))
        || crate::cartridge::device_name(&name)
    {
        return Err(ERROR);
    }
    Ok(name)
}

// AX retains one image level. Use the corresponding level-zero fallback for
// mip filters, as specified by glTF 2.0 §3.8.3. All slots share a sampler.
fn linear_filters(s: &gltf::json::texture::Sampler) -> Result<[bool; 2], String> {
    let mag = s.mag_filter.unwrap_or(Valid(MagFilter::Linear));
    let min = s.min_filter.unwrap_or(Valid(MinFilter::Linear));
    if s.wrap_s != Valid(WrappingMode::Repeat) || s.wrap_t != Valid(WrappingMode::Repeat) {
        return Err(format!(
            "incompatible sampler (wrapS {:?}, wrapT {:?}); use Repeat",
            s.wrap_s, s.wrap_t
        ));
    }
    let Valid(mag) = mag else {
        return Err("invalid sampler magFilter".into());
    };
    let Valid(min) = min else {
        return Err("invalid sampler minFilter".into());
    };
    Ok([
        mag == MagFilter::Linear,
        matches!(
            min,
            MinFilter::Linear | MinFilter::LinearMipmapNearest | MinFilter::LinearMipmapLinear
        ),
    ])
}

// gltf-json exposes the typed extension for texture::Info but not the
// separate normal and occlusion types. Decode all slots with its same schema.
fn coordinates(
    info: &serde_json::Value,
    set: u32,
) -> Result<(u32, mesh::TextureTransform), String> {
    let Some(value) = info["extensions"].get(super::UV) else {
        return Ok((set, mesh::TextureTransform::IDENTITY));
    };
    let mut unknown = None;
    let t: gltf::json::extensions::texture::TextureTransform =
        serde_ignored::deserialize(value, |path| unknown = Some(path.to_string()))
            .map_err(|_| "invalid KHR_texture_transform")?;
    if let Some(name) = unknown {
        return Err(format!("unsupported KHR_texture_transform field {name}"));
    }
    let m = mesh::TextureTransform {
        offset: t.offset.0,
        scale: t.scale.0,
        rotation: t.rotation.0,
    };
    if !m
        .offset
        .into_iter()
        .chain(m.scale)
        .chain([m.rotation])
        .all(f32::is_finite)
    {
        return Err("nonfinite KHR_texture_transform".into());
    }
    Ok((t.tex_coord.unwrap_or(set), m))
}

// Key the bytes we actually build. glTF can give two texture records the
// same image. Only opacity mode changes the pixels. Factors stay per draw.
// The layer plan is also the sharing key. Pair channels only on a common
// texel grid, without changing resolution or filtering at export.
#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
enum Layer {
    Base(usize, bool),
    Orm(Option<usize>, Option<usize>),
    Normal(usize),
    Emissive(usize),
    Occlusion(usize),
    Transmission(usize),
    Specular(Option<usize>, Option<usize>),
}

impl Layer {
    fn source(self) -> usize {
        match self {
            Self::Base(i, _)
            | Self::Normal(i)
            | Self::Emissive(i)
            | Self::Occlusion(i)
            | Self::Transmission(i) => i,
            Self::Orm(a, b) | Self::Specular(a, b) => a.or(b).expect("mapped channel"),
        }
    }

    fn build(self, images: &[Vec<[u8; 4]>]) -> Result<Vec<[u8; 4]>, Diagnostic> {
        let len = images[self.source()].len();
        let mut pixels = Vec::new();
        pixels
            .try_reserve_exact(len)
            .map_err(|_| "not enough memory for material layer")?;
        pixels.extend((0..len).map(|i| {
            let pixel = |id: usize| images[id][i];
            match self {
                Self::Base(id, false) | Self::Normal(id) => pixel(id),
                Self::Base(id, true) | Self::Emissive(id) => {
                    let [r, g, b, _] = pixel(id);
                    [r, g, b, 255]
                }
                Self::Orm(mr, ao) => {
                    let [_, rough, metal, _] = mr.map_or([255; 4], pixel);
                    [ao.map_or(255, |id| pixel(id)[0]), rough, metal, 255]
                }
                Self::Occlusion(id) | Self::Transmission(id) => [pixel(id)[0], 0, 0, 255],
                Self::Specular(tint, strength) => {
                    let [r, g, b, _] = tint.map_or([255; 4], pixel);
                    [r, g, b, strength.map_or(255, |id| pixel(id)[3])]
                }
            }
        }));
        Ok(pixels)
    }
}

pub(super) struct Paint {
    pub defaults: mesh::ImportedMaterial,
    pub uv_set: u32,
    pub layer_source: usize,
    pub used: bool,
    pub opaque: bool,
    sizes: Vec<[u32; 2]>,
    layers: Vec<mesh::Pixels>,
    unique_bytes: usize,
}

impl Paint {
    pub(super) fn mapped(&self) -> bool {
        self.defaults.layer_count() != 0
    }
}

impl Default for Paint {
    fn default() -> Self {
        Self {
            defaults: mesh::ImportedMaterial {
                maps: [0; 4],
                ..mesh::ImportedMaterial::THREE_MAPS
            },
            sizes: Vec::new(),
            uv_set: 0,
            layer_source: 0,
            used: false,
            opaque: true,
            layers: Vec::new(),
            unique_bytes: 0,
        }
    }
}

struct Maps<'a> {
    root: &'a Path,
    data: &'a [u8],
    limit: usize,
    remaining: usize,
    external: ExternalImages,
    textures: Vec<bool>,
    samplers: Vec<bool>,
    decoded: Vec<Vec<[u8; 4]>>,
    opaque: Vec<Option<bool>>,
    sizes: Vec<Option<[u32; 2]>>,
    factors: Vec<SourceFactors>,
    layers: std::collections::BTreeMap<Vec<Layer>, usize>,
    prepared: std::collections::BTreeMap<Layer, mesh::Pixels>,
}

impl Document {
    pub(super) fn paints(
        &self,
        text: &str,
        data: &[u8],
        root: &Path,
        limit: usize,
        warnings: &mut Vec<String>,
    ) -> Result<(Vec<Paint>, ExternalImages), Diagnostic> {
        let images = &self.images;
        #[derive(serde::Deserialize)]
        struct Factors {
            #[serde(default)]
            materials: Vec<SourceFactors>,
        }
        let factors = if self.raw["materials"].as_array().is_some_and(|list| {
            list.iter().any(|m| {
                m.get("alphaCutoff").is_some()
                    || m.get("emissiveFactor").is_some()
                    || m.get("extensions").is_some()
            })
        }) {
            serde_json::from_str::<Factors>(text)
                .map_err(|_| "invalid material factors")?
                .materials
        } else {
            Vec::new()
        };
        let mut maps = Maps {
            root,
            data,
            limit,
            remaining: super::super::workspace(),
            external: ExternalImages::new(),
            textures: vec![false; self.textures.len()],
            samplers: vec![false; self.samplers.len()],
            sizes: vec![None; images.len()],
            decoded: vec![Vec::new(); images.len()],
            opaque: vec![None; images.len()],
            factors,
            layers: Default::default(),
            prepared: Default::default(),
        };
        let mut paints = Vec::new();
        for (i, material) in self.materials.iter().enumerate() {
            if let Some(ext) = material.extensions.as_ref().and_then(|e| e.ior.as_ref())
                && ext.ior.0 != 1.5
            {
                let value = ext.ior.0;
                let name = super::name_suffix(material.name.as_deref());
                if !value.is_finite() || (value != 0. && value < 1.) {
                    return Err(format!(
                        "material {i}{name}: {} requires 0 or a value of at least 1",
                        super::IOR
                    )
                    .into());
                }
                warnings.push(format!(
                    "{} {value} on material {i}{name}. AX uses 1.5.",
                    super::IOR
                ));
            }
            let paint = self
                .convert(i, &mut maps)
                .map_err(|e| Diagnostic::new(e.code, format!("material {i}: {}", e.detail)))?;
            paints.push(paint);
        }
        if maps.textures.contains(&false)
            || maps.samplers.contains(&false)
            || maps.sizes.contains(&None)
        {
            return Err("remove unused textures, samplers and images".into());
        }
        Ok((paints, maps.external))
    }

    // A shared image decodes once at its own native size.
    fn image(&self, maps: &mut Maps<'_>, i: usize) -> Result<(), Diagnostic> {
        if maps.sizes[i].is_some() {
            return Ok(());
        }
        let image = &self.images[i];
        let data = maps.data;
        let file;
        let bytes = match (
            self.buffers[0].uri.is_none(),
            image.buffer_view,
            image.uri.as_deref(),
            image.mime_type.as_ref().map(|m| m.0.as_str()),
        ) {
            (true, Some(index), None, Some("image/png")) => {
                // validate_buffers checked every extent against the logical BIN.
                let v = self
                    .buffer_views
                    .get(index.value())
                    .ok_or("invalid image bufferView")?;
                if v.byte_stride.is_some() || v.target.is_some() {
                    return Err("remove image bufferView stride and target".into());
                }
                &data[v.byte_offset.unwrap_or_default().0 as usize..][..v.byte_length.0 as usize]
            }
            (false, None, Some(uri), None | Some("image/png")) => {
                let name = image_name(uri)?;
                // Only the current PNG coexists with the JSON, BIN and decoded maps.
                file = artwork_file(maps.root, &name, "binary", maps.limit.min(maps.remaining))?;
                maps.external.insert(name.into_owned(), file.len());
                file.as_slice()
            }
            _ => {
                return Err(
                    "use external PNGs for glTF or embedded image/png views for GLB".into(),
                );
            }
        };
        let decoded = png::decode(
            bytes,
            &mut maps.sizes[i],
            maps.remaining,
            super::super::RESIDENT_BYTES,
        )
        .map_err(|why| format!("image {i}: {why}"))?;
        maps.remaining -= decoded.len() * 4;
        maps.decoded[i] = decoded;
        Ok(())
    }

    fn convert(&self, index: usize, maps: &mut Maps<'_>) -> Result<Paint, Diagnostic> {
        let material = &self.materials[index];
        let unlit = material
            .extensions
            .as_ref()
            .is_some_and(|e| e.unlit.is_some());
        let p = &material.pbr_metallic_roughness;
        let authored = &self.raw["materials"][index];
        let normal_scale = material
            .normal_texture
            .as_ref()
            .filter(|_| !unlit)
            .map_or(1., |m| m.scale);
        if !normal_scale.is_finite() {
            return Err("normalTexture scale must be finite".into());
        }
        let occlusion_strength = material
            .occlusion_texture
            .as_ref()
            .filter(|_| !unlit)
            .map_or(1., |m| m.strength.0);
        if !(0.0..=1.).contains(&occlusion_strength) {
            return Err("occlusionTexture strength must be in [0,1]".into());
        }
        let raw = &authored["pbrMetallicRoughness"];
        let base_factor = numbers(raw.get("baseColorFactor"), [1.; 4])
            .map_err(|_| "baseColorFactor requires four numbers")?;
        if !base_factor.into_iter().all(|x| (0.0..=1.).contains(&x)) {
            return Err(format!("baseColorFactor {base_factor:?} must be in [0,1]").into());
        }
        let scalar = |name: &str| -> Result<f32, String> {
            let Some(v) = raw.get(name) else {
                return Ok(1.);
            };
            v.as_f64()
                .filter(|x| (0.0..=1.).contains(x))
                .map(|x| x as f32)
                .ok_or_else(|| format!("{name} {v} must be in [0,1]"))
        };
        let roughness = scalar("roughnessFactor")?;
        let metallic = scalar("metallicFactor")?;
        let cutoff = material.alpha_cutoff.unwrap_or_default().0;
        if authored.get("alphaCutoff").is_some() {
            let token = maps
                .factors
                .get(index)
                .and_then(|f| f.cutoff.as_deref())
                .ok_or("alphaCutoff requires a number")?;
            let source = source_number(token, "alphaCutoff")?;
            if !mesh::ImportedMaterial::valid_cutoff(cutoff) || (source != 0. && cutoff == 0.) {
                return Err("alphaCutoff must be zero or a positive normal f32".into());
            }
        }
        let (opaque, alpha_cutoff) = match material.alpha_mode {
            Valid(AlphaMode::Opaque) => (true, None),
            Valid(AlphaMode::Blend) => (false, None),
            Valid(AlphaMode::Mask) => (false, Some(cutoff)),
            _ => {
                return Err(format!(
                    "alphaMode {} is unsupported; use OPAQUE, MASK or BLEND",
                    authored["alphaMode"]
                )
                .into());
            }
        };
        let (textures, samplers) = (&self.textures, &self.samplers);
        let mut linear = None;
        let mut uv_set = None;
        let mut transforms = mesh::TextureTransforms::IDENTITY;
        let spec = &authored["extensions"][super::SPECULAR];
        let infos = [
            &raw["baseColorTexture"],
            &raw["metallicRoughnessTexture"],
            &authored["normalTexture"],
            &authored["emissiveTexture"],
            &authored["extensions"][super::TRANSMISSION]["transmissionTexture"],
            &authored["occlusionTexture"],
            &spec["specularColorTexture"],
            &spec["specularTexture"],
        ];
        let mut resolve = |slot: usize,
                           index: usize,
                           set: u32,
                           used: bool|
         -> Result<Option<usize>, Diagnostic> {
            let t = textures.get(index).ok_or("invalid texture reference")?;
            let sampler = if let Some(id) = t.sampler {
                let s = samplers
                    .get(id.value())
                    .ok_or("invalid sampler reference")?;
                maps.samplers[id.value()] = true;
                Some(s)
            } else {
                None
            };
            maps.textures[index] = true;
            let image = t.source.value();
            if image >= self.images.len() {
                return Err("invalid image reference".into());
            }
            // Unlit materials may carry fallback lighting maps. Validate the
            // files but only the base image participates in the AX surface.
            let (uv, transform) = coordinates(infos[slot], set)?;
            if !used {
                self.image(maps, image)?;
                return Ok(None);
            }
            if let Some(first) = uv_set.replace(uv)
                && first != uv
            {
                return Err(format!("incompatible UVs: TEXCOORD_{first} and TEXCOORD_{uv}; use one UV set per material").into());
            }
            transforms.0[slot] = transform;
            let filter = sampler.map_or(Ok([true; 2]), linear_filters)?;
            if linear.replace(filter).is_some_and(|old| old != filter) {
                return Err(format!(
                    "incompatible sampler for texture {index}; use one sampler per material"
                )
                .into());
            }
            self.image(maps, image)?;
            Ok(Some(image))
        };
        let base = p
            .base_color_texture
            .as_ref()
            .map_or(Ok(None), |m| resolve(0, m.index.value(), m.tex_coord, true))?;
        let mr = p
            .metallic_roughness_texture
            .as_ref()
            .map_or(Ok(None), |m| {
                resolve(1, m.index.value(), m.tex_coord, !unlit)
            })?;
        let normal = material.normal_texture.as_ref().map_or(Ok(None), |m| {
            resolve(2, m.index.value(), m.tex_coord, !unlit)
        })?;
        let ao = material.occlusion_texture.as_ref().map_or(Ok(None), |m| {
            resolve(5, m.index.value(), m.tex_coord, !unlit)
        })?;
        let emission = material.emissive_texture.as_ref().map_or(Ok(None), |m| {
            resolve(3, m.index.value(), m.tex_coord, !unlit)
        })?;
        let glass = material
            .extensions
            .as_ref()
            .and_then(|e| e.transmission.as_ref())
            .and_then(|t| t.transmission_texture.as_ref())
            .map_or(Ok(None), |m| {
                resolve(4, m.index.value(), m.tex_coord, !unlit)
            })?;
        let specular = material
            .extensions
            .as_ref()
            .and_then(|e| e.specular.as_ref());
        let tint = specular
            .and_then(|s| s.specular_color_texture.as_ref())
            .map_or(Ok(None), |m| {
                resolve(6, m.index.value(), m.tex_coord, !unlit)
            })?;
        let reflection = specular
            .and_then(|s| s.specular_texture.as_ref())
            .map_or(Ok(None), |m| {
                resolve(7, m.index.value(), m.tex_coord, !unlit)
            })?;
        let mut factor = [0.; 3];
        let decoded = &maps.decoded;
        let factors = maps.factors.get(index).filter(|_| !unlit);
        if let Some(tokens) = factors.and_then(|e| e.factor.as_ref()) {
            for (value, token) in factor.iter_mut().zip(tokens) {
                *value = source_number(token, "emissiveFactor")?;
                if !(0.0..=1.).contains(value) {
                    return Err("emissiveFactor must be in [0,1]".into());
                }
            }
        }
        let strength = factors
            .and_then(|e| e.extensions.get(super::STRENGTH))
            .and_then(|s| s.strength.as_deref())
            .map_or(Ok(1.), |token| source_number(token, "emissiveStrength"))?;
        if strength < 0. {
            return Err("emissiveStrength must be a nonnegative number".into());
        }
        let emissive = factor.map(|c| (c * strength) as f32);
        if emissive
            .into_iter()
            .zip(factor)
            .any(|(value, c)| !value.is_finite() || value == 0. && c != 0. && strength != 0.)
        {
            return Err("emissiveFactor times emissiveStrength must fit a finite linear f32 without underflow".into());
        }
        let emission = emission.filter(|_| emissive != [0.; 3]);
        let separate = emission.filter(|id| Some(*id) != base);
        let different = |a: Option<usize>, b: Option<usize>| {
            a.zip(b)
                .is_some_and(|(a, b)| maps.sizes[a] != maps.sizes[b])
        };
        let split_ao = different(mr, ao);
        let mut layers = Vec::new();
        let mut add = |layer: Layer| {
            layers.push(layer);
            layers.len() as u32
        };
        let mut slots = [
            base.map(|id| Layer::Base(id, opaque)),
            (mr.is_some() || ao.is_some()).then_some(Layer::Orm(mr, ao.filter(|_| !split_ao))),
            normal.map(Layer::Normal),
            separate.map(Layer::Emissive),
        ]
        .map(|layer| layer.map_or(0, &mut add));
        if emission.is_some() && emission == base {
            slots[3] = slots[0];
        }
        let occlusion_map = ao.filter(|_| split_ao).map(|id| add(Layer::Occlusion(id)));
        let source = factors
            .and_then(|e| e.extensions.get(super::TRANSMISSION))
            .and_then(|s| s.transmission.as_deref())
            .map_or(Ok(0.), |token| source_number(token, "transmissionFactor"))?;
        if !(0.0..=1.).contains(&source) || (source != 0. && !(source as f32).is_normal()) {
            return Err("transmissionFactor must be zero or a positive normal f32 in [0,1]".into());
        }
        // All stored layers have a linear view. ORM red comes from occlusion,
        // not the metallic-roughness image. Never overwrite another map's alpha.
        let transmission = (source != 0.).then(|| {
            let map = glass.map_or(0, |id| {
                let mut red = slots;
                red[1] = occlusion_map.unwrap_or(slots[1]);
                for (image, slot) in [base, ao, normal, emission].into_iter().zip(red) {
                    if image == Some(id) {
                        return slot;
                    }
                }
                add(Layer::Transmission(id))
            });
            mesh::Transmission {
                factor: source as f32,
                map,
            }
        });
        // A layer may supply tint (RGB), strength (A), or both. OPAQUE
        // paint and emission discard source alpha, so matching the source
        // image alone does not prove that the strength survived.
        let specular = if let Some(s) = specular.filter(|_| !unlit) {
            let factor = s.specular_factor.0;
            let color = s.specular_color_factor.0;
            if spec
                .get("specularFactor")
                .is_some_and(|v| !v.as_f64().is_some_and(|n| (0.0..=1.).contains(&n)))
            {
                return Err("specularFactor must be in [0,1]".into());
            }
            if !color.into_iter().all(|c| c.is_finite() && c >= 0.) {
                return Err("specularColorFactor requires finite nonnegative RGB".into());
            }
            let mut color_map = tint.map_or(0, |i| {
                for (source, slot) in [base, mr.filter(|_| mr == ao), normal, emission]
                    .into_iter()
                    .zip(slots)
                {
                    if source == Some(i) {
                        return slot;
                    }
                }
                0
            });
            let mut map = reflection.map_or(0, |i| {
                if normal == Some(i) {
                    return slots[2];
                }
                if base == Some(i) && !opaque {
                    return slots[0];
                }
                if (base == Some(i) || emission == Some(i))
                    && *maps.opaque[i].get_or_insert_with(|| decoded[i].iter().all(|p| p[3] == 255))
                {
                    return if base == Some(i) { slots[0] } else { slots[3] };
                }
                0
            });
            let tint = tint.filter(|_| color_map == 0);
            let strength = reflection.filter(|_| map == 0);
            if different(tint, strength) {
                color_map = add(Layer::Specular(tint, None));
                map = add(Layer::Specular(None, strength));
            } else if tint.is_some() || strength.is_some() {
                let slot = add(Layer::Specular(tint, strength));
                if tint.is_some() {
                    color_map = slot;
                }
                if strength.is_some() {
                    map = slot;
                }
            }
            let s = mesh::Specular {
                color,
                factor,
                color_map,
                map,
            };
            (s != mesh::Specular::DEFAULT).then_some(s)
        } else {
            None
        };
        let mut color = base_factor.map(|v| v as f32);
        if opaque {
            color[3] = 1.;
        }
        let [mag, min] = linear.filter(|_| !layers.is_empty()).unwrap_or_default();
        // Omitted emitters and glass have no texture. An ORM channel with
        // no source is a constant, so sample at its neighbour's coordinates.
        if emission.is_none() {
            transforms.0[3] = mesh::TextureTransform::IDENTITY;
        }
        if transmission.is_none() {
            transforms.0[4] = mesh::TextureTransform::IDENTITY;
        }
        if mr.is_none() {
            transforms.0[1] = transforms.0[5];
        }
        if ao.is_none() {
            transforms.0[5] = transforms.0[1];
        }
        let defaults = mesh::ImportedMaterial {
            base: color,
            unlit,
            alpha_cutoff,
            transmission,
            specular,
            normal_scale,
            occlusion_strength,
            occlusion_map,
            metallic,
            roughness,
            maps: slots,
            emissive,
            double_sided: material.double_sided,
            linear: mag,
            min_linear: (mag != min).then_some(min),
            uv: transforms,
        };
        let mut paint = Paint {
            defaults,
            uv_set: uv_set.unwrap_or(0),
            sizes: layers
                .iter()
                .map(|layer| maps.sizes[layer.source()].expect("resolved image"))
                .collect(),
            layer_source: index,
            opaque,
            ..Default::default()
        };
        if layers.is_empty() {
            return Ok(paint);
        }
        let entry = maps.layers.entry(layers);
        if let std::collections::btree_map::Entry::Occupied(owner) = entry {
            paint.layer_source = *owner.get();
            return Ok(paint);
        }
        // A shared base can have several finishes, each with different
        // companion maps. Build and account for each physical layer once.
        for &key in entry.key() {
            let pixels = match maps.prepared.entry(key) {
                std::collections::btree_map::Entry::Occupied(row) => row.get().clone(),
                std::collections::btree_map::Entry::Vacant(row) => {
                    let bytes = decoded[key.source()].len() * 4;
                    maps.remaining = maps.remaining.checked_sub(bytes).ok_or_else(|| {
                        format!(
                            "material layers require {bytes} bytes, {} available for import",
                            maps.remaining
                        )
                    })?;
                    paint.unique_bytes += bytes;
                    row.insert(mesh::Pixels::from(key.build(decoded)?)).clone()
                }
            };
            paint.layers.push(pixels);
        }
        entry.or_insert(index);
        Ok(paint)
    }
}

fn direction(v: DVec3, kind: &str, vertex: usize) -> Result<DVec3, String> {
    v.try_normalize().ok_or_else(|| {
        format!(
            "vertex {vertex}: cannot normalize {kind} {:?} (length {})",
            v.to_array(),
            v.length()
        )
    })
}

impl Document {
    // Check the layout before using gltf’s normalized conversion and implicit RGB alpha.
    fn colors(
        &self,
        primitive: &gltf::Primitive<'_>,
        id: gltf::json::Index<gltf::json::Accessor>,
        data: &[u8],
        count: usize,
        opaque: bool,
    ) -> Result<Vec<[f32; 4]>, String> {
        use gltf::accessor::DataType::{U8, U16};
        let a = self.accessor(id)?;
        let view = self.view(&a)?;
        if !matches!(
            (a.data_type(), a.normalized()),
            (F32, false) | (U8 | U16, true)
        ) || !matches!(a.dimensions(), Vec3 | Vec4)
            || a.count() != count
            || view.target.is_some_and(|t| t != Valid(ArrayBuffer))
            || view.byte_stride.is_none() && !a.size().is_multiple_of(4)
        {
            return Err(
                "expected one aligned FLOAT or normalized U8/U16 VEC3 or VEC4 per vertex".into(),
            );
        }
        Self::extent(&a, view, true)?;
        let rows = primitive
            .reader(|_| Some(data))
            .read_colors(0)
            .ok_or("invalid accessor data")?;
        rows.into_rgba_f32()
            .enumerate()
            .map(|(i, mut c)| {
                if !c.into_iter().all(|x| (0.0..=1.0).contains(&x)) {
                    return Err(format!("vertex {i} color {c:?} must be in [0,1]"));
                }
                if opaque {
                    c[3] = 1.;
                }
                Ok(c)
            })
            .collect()
    }

    pub(super) fn surface(
        &self,
        (primitive, input): (&gltf::json::mesh::Primitive, &gltf::Primitive<'_>),
        basis: glam::DMat3,
        data: &[u8],
        source: &mut mesh::Source,
        (paint, material, set, maps, opaque, hook): (
            &mut Paint,
            &mesh::ImportedMaterial,
            u32,
            mesh::Maps,
            bool,
            bool,
        ),
        remaining: &mut usize,
    ) -> Result<(), String> {
        let attrs = &primitive.attributes;
        let n = attrs.get(&Valid(Normals)).copied();
        let needs_frame = material.maps[2] != 0 || maps.contains(Slot::Normal);
        if n.is_none() && (!material.unlit || needs_frame) {
            return Err(if attrs.contains_key(&Valid(Colors(0))) {
                "COLOR_0: missing NORMAL; export mesh normals".into()
            } else {
                "missing NORMAL; export mesh normals".into()
            });
        }
        let uv = attrs.get(&Valid(TexCoords(set))).copied();
        let mapped = paint.mapped() || maps.0 != 0;
        if mapped && uv.is_none() {
            return Err(format!(
                "missing TEXCOORD_{set}; export the selected UV map"
            ));
        }
        let a = attrs;
        let t = a.get(&Valid(Tangents)).copied();
        let color = a.get(&Valid(Colors(0))).copied();
        let mut ids = vec![a[&Valid(Positions)], primitive.indices.unwrap()];
        ids.extend(n);
        ids.extend(t);
        ids.extend(uv);
        ids.extend(color);
        ids.sort_unstable_by_key(|i| i.value());
        if ids.windows(2).any(|pair| pair[0] == pair[1])
            || a.iter()
                .any(|(k, id)| matches!(k, Valid(Joints(_) | Weights(_))) && ids.contains(id))
        {
            return Err(format!(
                "use distinct accessors for POSITION, NORMAL, TANGENT, TEXCOORD_{set}, COLOR_0, skin and indices"
            ));
        }
        let attribute = |id, kind| {
            let accessor = self.accessor(id)?;
            if accessor.data_type() != F32
                || accessor.dimensions() != kind
                || accessor.count() != source.positions.len()
            {
                return Err("use dense FLOAT NORMAL, TANGENT and UVs in vertex order");
            }
            Ok(accessor)
        };
        let count = source.positions.len();
        let keep = mapped
            || source.skin.is_some()
            || color.is_some()
            || (hook && (uv.is_some() || (n.is_some() && t.is_some())));
        // Positions and indices are already charged. Unused UVs and tangents
        // are still checked but do not need an array of their own.
        let attributes = if keep { 52 } else { 12 };
        *remaining = remaining
            .checked_sub(std::mem::take(&mut paint.unique_bytes) + count * attributes)
            .ok_or("model surfaces exceed resident budget")?;
        let mut ns: Vec<[f32; 3]> = if let Some(id) = n {
            self.rows(attribute(id, Vec3)?, data, Some(ArrayBuffer))?
                .collect()
        } else {
            Vec::new()
        };
        let mut supplied = t
            .map(|id| self.rows::<[f32; 4]>(attribute(id, Vec4)?, data, Some(ArrayBuffer)))
            .transpose()?;
        let size = if keep { count } else { 0 };
        let mut texcoords = Vec::with_capacity(size);
        if let Some(id) = uv {
            for xy in self.rows::<[f32; 2]>(attribute(id, Vec2)?, data, Some(ArrayBuffer))? {
                if !xy.into_iter().all(f32::is_finite) {
                    return Err(format!("use finite TEXCOORD_{set}"));
                }
                if keep {
                    texcoords.push(xy);
                }
            }
        } else {
            texcoords.resize(size, [0.; 2]);
        }
        let mut surface = mesh::Surface {
            uv: texcoords,
            tangents: vec![[0.; 4]; size],
            colors: color
                .map(|id| {
                    self.colors(input, id, data, count, opaque)
                        .map_err(|why| format!("COLOR_0: {why}"))
                })
                .transpose()?,
            images: None,
        };
        // The image owner and the first draw need not be the same finish.
        if needs_frame && supplied.is_none() {
            for (i, n) in ns.iter_mut().enumerate() {
                *n = direction(DVec3::from_array(n.map(f64::from)), "NORMAL", i)?
                    .as_vec3()
                    .to_array();
            }
            super::tangents::generate(source, &mut ns, &mut surface, material.uv.0[2], remaining)?;
        }
        let inverse_transpose = basis.inverse().transpose();
        for (vertex, normal) in ns.iter_mut().enumerate() {
            let n = DVec3::from_array(normal.map(f64::from));
            let transformed = direction(inverse_transpose * n, "NORMAL", vertex)?;
            *normal = transformed.as_vec3().to_array();
            let frame = supplied
                .as_mut()
                .and_then(Iterator::next)
                .or_else(|| surface.tangents.get(vertex).copied());
            let Some([x, y, z, sign]) = frame else {
                continue;
            };
            if supplied.is_none() && sign == 0. {
                // No normal map, or an unreferenced vertex retained for bounds.
                surface.tangents[vertex] = transformed
                    .any_orthonormal_vector()
                    .as_vec3()
                    .extend(1.)
                    .to_array();
                continue;
            }
            // Cross the original f32 directions in f64. Normalizing them first
            // can turn an exactly parallel pair into a spurious tiny vector.
            let tangent = DVec3::from_array([x, y, z].map(f64::from));
            let across = n.cross(tangent);
            if !across.is_finite() || across == DVec3::ZERO || sign.abs() != 1. {
                return Err(format!(
                    "vertex {vertex}: expected nonparallel NORMAL and TANGENT with sign +/-1, got {:?}, {:?}, sign {sign}",
                    n.to_array(),
                    tangent.to_array()
                ));
            }
            if keep {
                // Project onto the surface before nonuniform scale can amplify skew.
                let tangent = basis * across.cross(n).normalize();
                surface.tangents[vertex] = direction(
                    tangent.reject_from_normalized(transformed),
                    "TANGENT",
                    vertex,
                )?
                .as_vec3()
                .extend(sign)
                .to_array();
            }
        }
        if n.is_none() {
            // Zero selects the deformed face normal if Game later replaces
            // this unlit material with a lit one. No frame can be authored
            // without normals, so ignore TANGENT as specified by glTF.
            ns.resize(count, [0.; 3]);
            surface.tangents.fill([1., 0., 0., 1.]);
        }
        source.normals = Some(ns);
        if keep {
            if let Some(&size) = paint.sizes.first()
                && !paint.layers.is_empty()
            {
                let mixed = paint.sizes.iter().any(|&s| s != size);
                surface.images = Some(mesh::ImageSource {
                    size,
                    layer_sizes: if mixed {
                        paint.sizes.clone()
                    } else {
                        Vec::new()
                    },
                    layers: std::mem::take(&mut paint.layers),
                });
            }
            source.surface = Some(surface);
        }
        Ok(())
    }
}
