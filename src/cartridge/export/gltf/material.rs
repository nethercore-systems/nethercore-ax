//! Base color, ORM, normal, emissive and transmission layers. No runtime glTF state.
use super::{DVec3, Diagnostic, Document, Path, artwork_file, mesh, numbers, png};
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
fn linear_filter(s: &gltf::json::texture::Sampler) -> Result<bool, String> {
    let mag = s.mag_filter.unwrap_or(Valid(MagFilter::Linear));
    let min = s.min_filter.unwrap_or(Valid(MinFilter::Linear));
    if s.wrap_s == Valid(WrappingMode::Repeat) && s.wrap_t == Valid(WrappingMode::Repeat) {
        match (mag, min) {
            (
                Valid(MagFilter::Nearest),
                Valid(
                    MinFilter::Nearest
                    | MinFilter::NearestMipmapNearest
                    | MinFilter::NearestMipmapLinear,
                ),
            ) => return Ok(false),
            (
                Valid(MagFilter::Linear),
                Valid(
                    MinFilter::Linear
                    | MinFilter::LinearMipmapNearest
                    | MinFilter::LinearMipmapLinear,
                ),
            ) => return Ok(true),
            _ => {}
        }
    }
    Err(format!(
        "incompatible sampler (magFilter {mag:?}, minFilter {min:?}, wrapS {:?}, wrapT {:?}); use Repeat with Closest or Linear for both filters",
        s.wrap_s, s.wrap_t
    ))
}

// Key the bytes we actually build. glTF can give two texture records the
// same image. Only opacity mode changes the pixels. Factors stay per draw.
#[derive(Eq, Ord, PartialEq, PartialOrd)]
struct LayerKey {
    color: Option<(usize, bool)>,
    metal_rough: Option<usize>,
    occlusion: Option<usize>,
    normal: Option<usize>,
    emission: Option<usize>,
    transmission: Option<usize>,
}

pub(super) struct Paint {
    pub defaults: mesh::ImportedMaterial,
    pub layer_source: usize,
    pub used: bool,
    grid: Option<[u32; 2]>,
    layers: Vec<Vec<[u8; 4]>>,
}

impl Paint {
    pub(super) fn mapped(&self) -> bool {
        self.defaults.layer_count() != 0
    }

    fn image_bytes(&self) -> usize {
        self.layers.iter().map(|l| l.len() * 4).sum()
    }
}

impl Default for Paint {
    fn default() -> Self {
        Self {
            defaults: mesh::ImportedMaterial {
                maps: [0; 4],
                ..mesh::ImportedMaterial::THREE_MAPS
            },
            grid: None,
            layer_source: 0,
            used: false,
            layers: Vec::new(),
        }
    }
}

struct Maps<'a> {
    root: &'a Path,
    data: &'a [u8],
    limit: usize,
    remaining: usize,
    external: usize,
    textures: Vec<bool>,
    samplers: Vec<bool>,
    decoded: Vec<Vec<[u8; 4]>>,
    sizes: Vec<Option<[u32; 2]>>,
    factors: Vec<SourceFactors>,
    layers: std::collections::BTreeMap<LayerKey, usize>,
}

impl Document {
    pub(super) fn paints(
        &self,
        text: &str,
        data: &[u8],
        root: &Path,
        limit: usize,
    ) -> Result<(Vec<Paint>, usize), Diagnostic> {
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
            external: 0,
            textures: vec![false; self.textures.len()],
            samplers: vec![false; self.samplers.len()],
            sizes: vec![None; images.len()],
            decoded: vec![Vec::new(); images.len()],
            factors,
            layers: Default::default(),
        };
        let mut paints = Vec::new();
        for i in 0..self.materials.len() {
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

    // Resolve images from the consuming material. A shared image decodes once
    // but participates in the grid check of every material.
    fn image(
        &self,
        maps: &mut Maps<'_>,
        i: usize,
        grid: &mut Option<[u32; 2]>,
    ) -> Result<(), Diagnostic> {
        if let Some(size) = maps.sizes[i] {
            png::validate_grid(size, grid).map_err(|why| format!("image {i}: {why}"))?;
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
                maps.external = maps
                    .external
                    .checked_add(file.len())
                    .ok_or("source size overflow")?;
                file.as_slice()
            }
            _ => {
                return Err(
                    "use external PNGs for glTF or embedded image/png views for GLB".into(),
                );
            }
        };
        let decoded = png::decode(bytes, grid, maps.remaining, super::super::RESIDENT_BYTES)
            .map_err(|why| format!("image {i}: {why}"))?;
        maps.remaining -= decoded.len() * 4;
        maps.decoded[i] = decoded;
        maps.sizes[i] = *grid;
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
        for (slot, field) in [("normalTexture", "scale"), ("occlusionTexture", "strength")] {
            if !unlit
                && let Some(value) = authored[slot].get(field)
                && value.as_f64() != Some(1.)
            {
                return Err(format!("{slot} {field} {value}; use 1").into());
            }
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
        let mut grid = None;
        let mut resolve =
            |index: usize, uv: u32, used: bool| -> Result<Option<usize>, Diagnostic> {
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
                if !used {
                    self.image(maps, image, &mut None)?;
                    return Ok(None);
                }
                if uv != 0 {
                    return Err("incompatible UVs; use TEXCOORD_0 for all maps".into());
                }
                let filter = sampler.map_or(Ok(true), linear_filter)?;
                if linear.replace(filter).is_some_and(|old| old != filter) {
                    return Err(format!(
                    "incompatible sampler for texture {index}; use one filter across the material"
                ).into());
                }
                self.image(maps, image, &mut grid)?;
                Ok(Some(image))
            };
        let base = p
            .base_color_texture
            .as_ref()
            .map_or(Ok(None), |m| resolve(m.index.value(), m.tex_coord, true))?;
        let mr = p
            .metallic_roughness_texture
            .as_ref()
            .map_or(Ok(None), |m| resolve(m.index.value(), m.tex_coord, !unlit))?;
        let normal = material
            .normal_texture
            .as_ref()
            .map_or(Ok(None), |m| resolve(m.index.value(), m.tex_coord, !unlit))?;
        let ao = material
            .occlusion_texture
            .as_ref()
            .map_or(Ok(None), |m| resolve(m.index.value(), m.tex_coord, !unlit))?;
        let emission = material
            .emissive_texture
            .as_ref()
            .map_or(Ok(None), |m| resolve(m.index.value(), m.tex_coord, !unlit))?;
        let glass = material
            .extensions
            .as_ref()
            .and_then(|e| e.transmission.as_ref())
            .and_then(|t| t.transmission_texture.as_ref())
            .map_or(Ok(None), |m| resolve(m.index.value(), m.tex_coord, !unlit))?;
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
        let orm = mr.is_some() || ao.is_some();
        let mut count = 0;
        let mut slots =
            [base.is_some(), orm, normal.is_some(), separate.is_some()].map(|present| {
                if !present {
                    return 0;
                }
                count += 1;
                count as u32
            });
        if emission.is_some() && emission == base {
            slots[3] = slots[0];
        }
        let source = factors
            .and_then(|e| e.extensions.get(super::TRANSMISSION))
            .and_then(|s| s.transmission.as_deref())
            .map_or(Ok(0.), |token| source_number(token, "transmissionFactor"))?;
        if !(0.0..=1.).contains(&source) || (source != 0. && !(source as f32).is_normal()) {
            return Err("transmissionFactor must be zero or a positive normal f32 in [0,1]".into());
        }
        // All stored layers have a linear view. ORM red comes from occlusion,
        // not the metallic-roughness image. Never overwrite another map's alpha.
        let mut extra = None;
        let transmission = (source != 0.).then(|| {
            let map = glass.map_or(0, |id| {
                for (image, slot) in [base, ao, normal, emission].into_iter().zip(slots) {
                    if image == Some(id) {
                        return slot;
                    }
                }
                extra = Some(id);
                count += 1;
                count as u32
            });
            mesh::Transmission {
                factor: source as f32,
                map,
            }
        });
        let mut color = base_factor.map(|v| v as f32);
        if opaque {
            color[3] = 1.;
        }
        let defaults = mesh::ImportedMaterial {
            base: color,
            unlit,
            alpha_cutoff,
            transmission,
            metallic,
            roughness,
            maps: slots,
            emissive,
            double_sided: material.double_sided,
            linear: linear.unwrap_or(false) && count != 0,
        };
        let mut paint = Paint {
            defaults,
            grid,
            layer_source: index,
            ..Default::default()
        };
        if count == 0 {
            return Ok(paint);
        }
        let key = LayerKey {
            color: base.map(|id| (id, opaque)),
            metal_rough: mr,
            occlusion: ao,
            normal,
            emission: separate,
            transmission: extra,
        };
        paint.layer_source = *maps.layers.entry(key).or_insert(index);
        if paint.layer_source != index {
            return Ok(paint);
        }
        let [w, h] = grid.ok_or("missing material image dimensions")?;
        let pixels = w as usize * h as usize;
        let bytes = count * pixels * 4;
        maps.remaining = maps.remaining.checked_sub(bytes).ok_or_else(|| {
            format!(
                "material layers require {bytes} bytes, {} available for import",
                maps.remaining
            )
        })?;
        let copy = |id: Option<usize>| -> Result<Vec<[u8; 4]>, Diagnostic> {
            let mut layer = Vec::new();
            layer
                .try_reserve_exact(pixels)
                .map_err(|_| "not enough memory for material layer")?;
            if let Some(i) = id {
                layer.extend_from_slice(&decoded[i]);
            } else {
                layer.resize(pixels, [255; 4]);
            }
            Ok(layer)
        };
        let layers = &mut paint.layers;
        layers.reserve_exact(count);
        if let Some(i) = base {
            let mut color = copy(Some(i))?;
            if opaque {
                for c in &mut color {
                    c[3] = 255;
                }
            }
            layers.push(color);
        }
        if orm {
            let mut pixels = copy(mr)?;
            for (i, pixel) in pixels.iter_mut().enumerate() {
                pixel[0] = ao.map_or(255, |id| decoded[id][i][0]);
                pixel[3] = 255;
            }
            layers.push(pixels);
        }
        if let Some(i) = normal {
            layers.push(copy(Some(i))?);
        }
        if let Some(i) = separate {
            let mut pixels = copy(Some(i))?;
            for pixel in &mut pixels {
                pixel[3] = 255;
            }
            layers.push(pixels);
        }
        if let Some(i) = extra {
            let mut pixels = copy(Some(i))?;
            for pixel in &mut pixels {
                *pixel = [pixel[0], 0, 0, 255];
            }
            layers.push(pixels);
        }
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
        let opaque = primitive.material().alpha_mode() == AlphaMode::Opaque;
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
        (primitive, input): (&gltf::json::mesh::Primitive, gltf::Primitive<'_>),
        basis: glam::DMat3,
        data: &[u8],
        source: &mut mesh::Source,
        paint: &mut Paint,
        remaining: &mut usize,
    ) -> Result<(), String> {
        let attrs = &primitive.attributes;
        let n = attrs.get(&Valid(Normals)).copied();
        if n.is_none() && !source.material.is_some_and(|m| m.unlit) {
            return Err(if attrs.contains_key(&Valid(Colors(0))) {
                "COLOR_0: missing NORMAL; export mesh normals".into()
            } else {
                "missing NORMAL; export mesh normals".into()
            });
        }
        if paint.grid.is_some() && !attrs.contains_key(&Valid(TexCoords(0))) {
            return Err("missing TEXCOORD_0; export the first UV map".into());
        }
        let a = attrs;
        let t = a.get(&Valid(Tangents)).copied();
        let uv = a.get(&Valid(TexCoords(0))).copied();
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
            return Err(
                "use distinct accessors for POSITION, NORMAL, TANGENT, TEXCOORD_0, COLOR_0, skin and indices".into(),
            );
        }
        let attribute = |id, kind| {
            let accessor = self.accessor(id)?;
            if accessor.data_type() != F32
                || accessor.dimensions() != kind
                || accessor.count() != source.positions.len()
            {
                return Err("use dense FLOAT NORMAL, TANGENT and TEXCOORD_0 in vertex order");
            }
            Ok(accessor)
        };
        let count = source.positions.len();
        let keep = paint.mapped() || source.skin.is_some() || color.is_some();
        // Positions and indices are already charged. Unused UVs and tangents
        // are still checked but do not need an array of their own.
        let attributes = if keep { 52 } else { 12 };
        *remaining = remaining
            .checked_sub(paint.image_bytes() + count * attributes)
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
                    return Err("use finite TEXCOORD_0".into());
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
                    self.colors(&input, id, data, count)
                        .map_err(|why| format!("COLOR_0: {why}"))
                })
                .transpose()?,
            images: None,
        };
        if paint.defaults.maps[2] != 0 && supplied.is_none() {
            for (i, n) in ns.iter_mut().enumerate() {
                *n = direction(DVec3::from_array(n.map(f64::from)), "NORMAL", i)?
                    .as_vec3()
                    .to_array();
            }
            super::tangents::generate(source, &mut ns, &mut surface, remaining)?;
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
        let mut packing = mesh::compact::Packing::default();
        if keep {
            if input.material().alpha_mode() == AlphaMode::Mask
                && let Some(colors) = &surface.colors
            {
                packing.preserve_alpha(colors);
            }
            // The first primitive takes the layers. Following primitives need
            // only the grid for their UV error check.
            if paint.mapped() && paint.layers.is_empty() {
                packing.shared_grid = paint.grid;
            } else {
                surface.images =
                    paint
                        .grid
                        .filter(|_| paint.mapped())
                        .map(|size| mesh::ImageSource {
                            size,
                            layers: std::mem::take(&mut paint.layers),
                        });
            }
            source.surface = Some(surface);
        }
        source.packing = Some(packing);
        Ok(())
    }
}
