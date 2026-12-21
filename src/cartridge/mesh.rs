//! Development meshes. Packed records expand to these same immutable views.
pub(super) mod compact;
mod uv;
use super::{
    budget::{Budgets, Pool},
    skin, valid_id,
};
use glam::{Mat4, Vec3};
use robust::{Coord, orient2d};
use sha2::Sha256;
pub use uv::{TextureTransform, TextureTransforms};

const STATIC: usize = 12;
const SMOOTH: usize = 24;
const SKINNED: usize = 44;
pub(super) const SURFACE: usize = 64;
pub(super) const SKIN_SURFACE: usize = 96;
const HEADER: usize = 37;
pub(super) const CHECKSUM: usize = 32;

#[derive(Clone, Copy, Default)]
pub(super) struct Entry {
    // Both streams together fit the decoded 256 MiB allowance.
    pub end: u32,
    pub skin_end: u32,
    pub stored: u32,
    pub paint: u32,
    pub packing: &'static str,
}

/// After upload only indexed positions (and skin weights) are needed for
/// exact coverage. Reuse the admitted position-only layouts. Each write
/// ends before the next input row, including across adjacent records.
pub(super) fn retain_geometry(
    bytes: &mut [u8],
    start: usize,
    end: usize,
    mut out: usize,
    rig: &[u8],
) -> usize {
    let mesh = StaticMesh::with_rig(&bytes[start..end], rig).expect("admitted mesh");
    let header = HEADER + mesh.id.len();
    let stride = mesh.stride;
    let vertices = mesh.vertex_bytes;
    let indices = mesh.indices().len() * 4;
    let skinned = matches!(stride, SKIN_SURFACE | SKINNED);
    let compact = if skinned { SKINNED } else { STATIC };
    debug_assert!(out <= start && (mesh.skin.is_none() || !rig.is_empty()));
    bytes.copy_within(start..start + header, out);
    bytes[out] = match bytes[out] {
        2 | 6 | 8 | 11 => bytes[out],
        7 => 6, // two-clip skin without the surface rows
        9 | 10 if skinned => 8,
        _ => 1,
    };
    bytes[out + 2] = compact as u8;
    let data = start + header;
    out += header;
    if compact == stride {
        let size = vertices + indices;
        bytes.copy_within(data..data + size, out);
        return out + size;
    }
    for at in (data..data + vertices).step_by(stride) {
        bytes.copy_within(at..at + STATIC, out);
        if skinned {
            bytes.copy_within(at + SURFACE..at + stride, out + STATIC);
        }
        out += compact;
    }
    bytes.copy_within(data + vertices..data + vertices + indices, out);
    out + indices
}

pub(super) fn directory_bytes(count: usize) -> usize {
    count.saturating_sub(1) * size_of::<Entry>()
}

type SkinCorner = ([f32; 3], [u32; 4], [f32; 4]);

fn skin_corner(row: &[u8]) -> SkinCorner {
    let (joints, weights) = skin::influences(row);
    (point(row), joints, weights)
}

fn weighted_point((point, joints, weights): SkinCorner, palette: &[[f32; 16]]) -> [f32; 3] {
    let mut sum = Vec3::ZERO;
    for (i, weight) in joints.into_iter().zip(weights) {
        // The reader requires positive influences before padding.
        if weight == 0. {
            break;
        }
        let Some(matrix) = palette.get(i as usize) else {
            return [f32::NAN; 3];
        };
        sum += Mat4::from_cols_array(matrix).transform_point3(point.into()) * weight;
    }
    sum.to_array()
}

pub struct StaticMesh<'a> {
    pub id: &'a str,
    pub bounds: [[f32; 3]; 2],
    pub skin: Option<skin::Skin<'a>>,
    /// Zero-based primitive index for draws sharing one skin palette.
    pub skin_part: Option<usize>,
    pub(super) inline_bytes: usize,
    pub images: Option<Images<'a>>,
    pub material: Option<ImportedMaterial>,
    /// Distance to the earlier primitive owning these layers, zero if unshared.
    pub material_back: usize,
    data: &'a [u8],
    vertex_bytes: usize,
    stride: usize,
}

pub(super) fn point(bytes: &[u8]) -> [f32; 3] {
    std::array::from_fn(|i| f32::from_le_bytes(bytes[i * 4..][..4].try_into().unwrap()))
}

impl<'a> StaticMesh<'a> {
    pub fn vertices(&self) -> &'a [u8] {
        &self.data[..self.vertex_bytes]
    }

    pub fn has_normals(&self) -> bool {
        self.stride == SMOOTH || self.has_surface()
    }

    pub fn has_surface(&self) -> bool {
        matches!(self.stride, SURFACE | SKIN_SURFACE)
    }

    /// Surface rows end in linear RGBA, before any joint influences.
    pub fn has_vertex_alpha(&self) -> bool {
        self.has_surface()
            && self
                .vertices()
                .chunks_exact(self.stride)
                .any(|row| row[SURFACE - 4..SURFACE] != 1f32.to_le_bytes())
    }

    pub fn positions(&self) -> impl ExactSizeIterator<Item = [f32; 3]> + '_ {
        self.vertices().chunks_exact(self.stride).map(point)
    }

    pub fn indices(&self) -> impl ExactSizeIterator<Item = u32> + '_ {
        self.data[self.vertex_bytes..]
            .chunks_exact(4)
            .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
    }

    fn faces<T>(&self, mut read: impl FnMut(u32, &[u8]) -> T) -> impl Iterator<Item = [T; 3]> {
        let mut corners = self.indices().map(move |i| {
            let start = i as usize * self.stride;
            read(i, &self.vertices()[start..start + self.stride])
        });
        std::iter::from_fn(move || Some([corners.next()?, corners.next()?, corners.next()?]))
    }

    /// Read admitted faces in index order with a direct lookup per corner.
    pub fn triangles(&self) -> impl Iterator<Item = [[f32; 3]; 3]> + '_ {
        self.faces(|_, row| point(row))
    }

    /// Indexed skin corners in the same order and layout used by the vertex shader.
    pub fn skinned_triangles(&self) -> impl Iterator<Item = [SkinCorner; 3]> + '_ {
        self.skin
            .into_iter()
            .flat_map(|_| self.faces(|_, row| skin_corner(row)))
    }

    /// The same indexed faces after applying one sampled skin palette.
    pub fn posed_triangles(&self, palette: &[[f32; 16]]) -> impl Iterator<Item = [[f32; 3]; 3]> {
        self.skin
            .into_iter()
            .flat_map(move |_| self.map_triangles(palette, |p| p))
    }

    /// Reuse recently projected corners of adjacent triangles. A miss simply
    /// recomputes the same vertex. No mesh-sized scratch or cross-pose state.
    pub fn map_triangles<T: Copy>(
        &self,
        palette: &[[f32; 16]],
        project: impl Fn([f32; 3]) -> T,
    ) -> impl Iterator<Item = [T; 3]> {
        let mut recent = [None; 256];
        self.faces(move |index, row| {
            let slot = index as usize % recent.len();
            if let Some((key, value)) = recent[slot]
                && key == index
            {
                return value;
            }
            let p = if self.skin.is_some() {
                weighted_point(skin_corner(row), palette)
            } else {
                point(row)
            };
            let value = project(p);
            recent[slot] = Some((index, value));
            value
        })
    }

    /// Contiguous LE vertex and index buffers, without metadata or animation.
    pub fn geometry(&self) -> &'a [u8] {
        self.data
    }

    pub(super) fn link_rig(
        mut self,
        group: Option<super::model::Model<'a>>,
        part: usize,
    ) -> Result<Self, &'static str> {
        let linked = matches!(self.stride, SKINNED | SKIN_SURFACE) && self.skin.is_none();
        let rig = group.and_then(|m| m.rig);
        if linked != rig.is_some() || (group.is_some() && self.skin.is_some()) {
            return Err("skin and model primitive do not match");
        }
        if let Some(skin) = rig {
            self.skin = Some(skin);
            self.skin_part = Some(part);
        }
        Ok(self)
    }

    /// Later parts of a skinned placement use the palette of its first draw.
    pub fn shares_pose(&self) -> bool {
        self.skin_part.is_some_and(|part| part > 0)
    }

    pub(super) fn validate_weights(&self) -> Result<(), &'static str> {
        if let Some(skin) = self.skin {
            skin.validate_vertices(self.vertices().chunks_exact(self.stride))?;
        }
        Ok(())
    }

    pub(super) fn with_paint(mut self, owner: Self, back: usize) -> Result<Self, &'static str> {
        let material = owner.material.ok_or("invalid shared model material")?;
        if self.id != owner.id
            || !self.has_surface()
            || self.images.is_some()
            || owner.images.is_none()
        {
            return Err("invalid shared model material");
        }
        if self.material.get_or_insert(material).layers() != material.layers() {
            return Err("shared material layers do not match");
        }
        self.images = owner.images;
        self.material_back = back;
        Ok(self)
    }

    pub(super) fn missing_layers(&self) -> bool {
        self.images.is_none() && self.material.is_some_and(|m| m.layer_count() != 0)
    }

    pub fn planned_graphics(&self) -> usize {
        self.data.len()
            + if self.material.is_some_and(|m| m.needs_uniform()) {
                size_of::<ax_graphics::MaterialUniform>()
            } else {
                0
            }
            + self
                .images
                .filter(|_| self.material_back == 0)
                .map_or(0, |i| i.pixels.len())
    }

    /// Spatial fit of the indexed draw, not a bound on intermediate arithmetic.
    pub fn displayed_bounds(
        &self,
        poses: &[Vec<[f32; 16]>],
        budgets: &Budgets,
    ) -> Result<[[f32; 3]; 2], &'static str> {
        let joints = self.skin.map_or(0, |s| s.joint_count());
        if matches!(self.stride, SKINNED | SKIN_SURFACE) != (joints != 0)
            || poses.is_empty() != (joints == 0)
            || poses.iter().any(|p| p.len() != joints)
        {
            return Err("invalid display palette");
        }
        // Mark once: repeated triangles must not multiply skinning work.
        let count = self.positions().len();
        let _scratch = budgets
            .reserve(Pool::Temporary, count)
            .map_err(|_| "mesh fit budget")?;
        let mut used = Vec::new();
        used.try_reserve_exact(count)
            .map_err(|_| "mesh fit allocation")?;
        used.resize(count, false);
        for i in self.indices() {
            used[i as usize] = true;
        }
        let rows = self
            .vertices()
            .chunks_exact(self.stride)
            .zip(used)
            .filter_map(|(row, used)| used.then_some(row));
        if poses.is_empty() {
            return bounds(rows.map(point));
        }
        bounds(rows.flat_map(|row| {
            let corner = skin_corner(row);
            poses
                .iter()
                .map(move |palette| weighted_point(corner, palette))
        }))
    }

    pub(super) fn layout(bytes: &'a [u8]) -> Result<Self, &'static str> {
        Self::with_rig(bytes, &[])
    }

    pub(super) fn with_rig(bytes: &'a [u8], rig: &'a [u8]) -> Result<Self, &'static str> {
        let (header, rest) = bytes
            .split_first_chunk::<HEADER>()
            .ok_or("short mesh header")?;
        let stride = match header[..4] {
            [1, 0, 12, 0] => STATIC,
            [2 | 6 | 8 | 11, 0, 44, 0] => SKINNED,
            [3 | 10, 0, 24, 0] => SMOOTH,
            [4 | 10, 0, 64, 0] => SURFACE,
            [7 | 9 | 10 | 11, 0, 96, 0] => SKIN_SURFACE,
            _ => return Err("unsupported mesh version or stride"),
        };
        let (name, data) = rest
            .split_at_checked(usize::from(header[36]))
            .ok_or("short mesh ID")?;
        let id = std::str::from_utf8(name)
            .ok()
            .filter(|id| valid_id(id))
            .ok_or("invalid mesh ID")?;
        let v = u32::from_le_bytes(header[4..8].try_into().unwrap()) as usize;
        let i = u32::from_le_bytes(header[8..12].try_into().unwrap()) as usize;
        if v < 3
            || v > data.len() / stride
            || i == 0
            || !i.is_multiple_of(3)
            || i > (data.len() - v * stride) / 4
        {
            return Err("invalid mesh counts or length");
        }
        let (data, mut tail) = data.split_at(v * stride + i * 4);
        let shared = header[0] == 11;
        let material = (header[0] == 10 || (shared && stride == SKIN_SURFACE))
            .then(|| ImportedMaterial::take(&mut tail))
            .transpose()?;
        let images = if let Some(m) = &material {
            let count = m.layer_count();
            // A model can supply local factors and borrow the mapped
            // pixels. Admission must resolve this reference before installation.
            let borrowed = (stride == SURFACE || shared) && tail.is_empty();
            let images = (count != 0 && !borrowed)
                .then(|| Images::take(&mut tail, count))
                .transpose()?;
            if images.is_some_and(|i| i.layers != count || stride == SMOOTH)
                || (count == 0 && (m.linear || m.min_linear.is_some()))
            {
                return Err("material does not match mesh layers");
            }
            images
        } else if stride == SKIN_SURFACE || (stride == SURFACE && !tail.is_empty()) {
            // Untagged surfaces can use the implicit three-map material.
            let images = Images::take(&mut tail, 3)?;
            if stride == SKIN_SURFACE && images.layers != 3 {
                return Err("expected three skinned surface layers");
            }
            Some(images)
        } else {
            None
        };
        // The three-layer profile has an implicit base / ORM / normal
        // material. A Game can always supply an explicit replacement.
        let material = material.or_else(|| {
            images
                .filter(|i| i.layers == 3)
                .map(|_| ImportedMaterial::THREE_MAPS)
        });
        if !rig.is_empty() {
            debug_assert!(tail.is_empty());
            tail = rig;
        }
        let skin = if !shared && matches!(stride, SKINNED | SKIN_SURFACE) {
            Some(skin::Skin::layout(tail, header[0])?)
        } else if tail.is_empty() {
            None
        } else {
            return Err("invalid mesh length");
        };
        Ok(Self {
            id,
            skin,
            images,
            material,
            material_back: 0,
            skin_part: None,
            inline_bytes: tail.len(),
            bounds: [point(&header[12..]), point(&header[24..])],
            data,
            vertex_bytes: v * stride,
            stride,
        })
    }
}

/// Thin dielectric transmission, independent of coverage. A nonzero map
/// selects the linear red channel of a one-based image layer.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct Transmission {
    pub factor: f32,
    pub map: u32,
}

/// Dielectric reflectance. Color uses sRGB texture RGB, strength uses linear alpha.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct Specular {
    pub color: [f32; 3],
    pub factor: f32,
    pub color_map: u32,
    pub map: u32,
}

impl Specular {
    pub const DEFAULT: Self = Self {
        color: [1.; 3],
        factor: 1.,
        color_map: 0,
        map: 0,
    };

    fn last_layer(self) -> u32 {
        self.color_map.max(self.map)
    }
}

fn unit_factor(value: &f32) -> bool {
    *value == 1.
}

/// Linear glTF factors. Absent channels have no layer and cost no texels.
/// One-based layers in base, occlusion/roughness/metallic, normal, emissive order.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct ImportedMaterial {
    pub base: [f32; 4],
    /// Use base color and coverage without lighting.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unlit: bool,
    /// glTF MASK compares the product of base, texture and vertex alpha.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alpha_cutoff: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transmission: Option<Transmission>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub specular: Option<Specular>,
    #[serde(skip_serializing_if = "unit_factor")]
    pub normal_scale: f32,
    #[serde(skip_serializing_if = "unit_factor")]
    pub occlusion_strength: f32,
    /// A dedicated red channel when occlusion and metallic-roughness differ in size.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub occlusion_map: Option<u32>,
    pub roughness: f32,
    pub metallic: f32,
    pub maps: [u32; 4],
    /// Linear RGB including KHR_materials_emissive_strength.
    pub emissive: [f32; 3],
    pub double_sided: bool,
    /// Magnification and, unless overridden, minification.
    pub linear: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_linear: Option<bool>,
    #[serde(skip_serializing_if = "TextureTransforms::is_identity")]
    pub uv: TextureTransforms,
}

impl ImportedMaterial {
    // The original three-map profile needed no extra bytes.
    pub const THREE_MAPS: Self = Self {
        base: [1.; 4],
        unlit: false,
        alpha_cutoff: None,
        transmission: None,
        specular: None,
        normal_scale: 1.,
        occlusion_strength: 1.,
        occlusion_map: None,
        roughness: 1.,
        metallic: 1.,
        maps: [1, 2, 3, 0],
        emissive: [0.; 3],
        double_sided: false,
        linear: false,
        min_linear: None,
        uv: TextureTransforms::IDENTITY,
    };

    // GPUs can flush a subnormal cutoff to zero, accepting even fully
    // transparent texels. Reject such materials before either preview or play.
    pub(super) fn valid_cutoff(cutoff: f32) -> bool {
        cutoff == 0. || (cutoff > 0. && cutoff.is_normal())
    }

    fn scaled_maps(&self) -> bool {
        self.normal_scale != 1. || self.occlusion_strength != 1.
    }

    pub fn needs_uniform(&self) -> bool {
        self.specular.is_some() || self.scaled_maps() || !self.uv.is_identity()
    }

    pub fn uniform(&self) -> Option<ax_graphics::MaterialUniform> {
        self.needs_uniform().then(|| {
            let s = self.specular.unwrap_or(Specular::DEFAULT);
            let [r, g, b] = s.color;
            ax_graphics::MaterialUniform {
                uv: self.uv.rows(),
                specular: [r, g, b, s.factor],
                specular_maps: [s.color_map, s.map],
                normal_scale: self.normal_scale,
                occlusion_strength: self.occlusion_strength,
            }
        })
    }

    pub(super) fn layer_count(&self) -> u32 {
        self.maps
            .into_iter()
            .max()
            .unwrap()
            .max(self.occlusion_map.unwrap_or(0))
            .max(self.transmission.map_or(0, |t| t.map))
            .max(self.specular.map_or(0, Specular::last_layer))
    }

    // Sharing depends on physical layers. Emission can sample base, and
    // transmission can sample any layer already carrying the right red.
    fn layers(&self) -> [u32; 7] {
        let [base, orm, normal, emission] = self.maps;
        let occlusion = self.occlusion_map.unwrap_or(0);
        let last = self.maps.into_iter().max().unwrap().max(occlusion);
        let glass = self.transmission.map_or(0, |t| t.map);
        let specular = self.specular.map_or(0, Specular::last_layer);
        [
            base,
            orm,
            normal,
            if emission == base { 0 } else { emission },
            occlusion,
            if glass > last { glass } else { 0 },
            if specular > last.max(glass) {
                specular
            } else {
                0
            },
        ]
    }

    // Keep ordinary surfaces at 25 bytes. The fourth map may reuse the
    // base image (its alpha is immaterial to emission) or follow the others.
    const EMISSIVE: u8 = 32;
    const EMISSIVE_IMAGE: u8 = 64;
    const REUSE_BASE: u8 = 128;
    // A layer cannot be both separate and reused. This otherwise invalid
    // byte introduces a cutoff followed by the ordinary flags and factors.
    const MASK: u8 = Self::EMISSIVE_IMAGE | Self::REUSE_BASE;
    // A transmitting finish prefixes the existing record (including MASK).
    const TRANSMISSION: u8 = Self::MASK | 1;
    const UNLIT: u8 = Self::MASK | 2;
    const MIXED_FILTER: u8 = Self::MASK | 3;
    const TRANSFORMS: u8 = Self::MASK | 4;
    const SPECULAR: u8 = Self::MASK | 5;
    const MAP_FACTORS: u8 = Self::MASK | 6;
    const OCCLUSION: u8 = Self::MASK | 7;

    fn write(self, bytes: &mut Vec<u8>) {
        bytes.extend(
            self.base
                .into_iter()
                .chain([self.roughness, self.metallic])
                .flat_map(f32::to_le_bytes),
        );
        let mut flags = (u8::from(self.double_sided) << 3) | (u8::from(self.linear) << 4);
        for (bit, id) in self.maps[..3].iter().enumerate() {
            flags |= u8::from(*id != 0) << bit;
        }
        if self.maps[3] != 0 {
            flags |= if self.maps[3] == self.maps[0] {
                Self::REUSE_BASE
            } else {
                Self::EMISSIVE_IMAGE
            };
        }
        if self.emissive != [0.; 3] {
            flags |= Self::EMISSIVE;
        }
        if self.unlit {
            bytes.push(Self::UNLIT);
        } else if let Some(t) = self.transmission {
            bytes.push(Self::TRANSMISSION);
            bytes.extend(t.factor.to_le_bytes());
            bytes.push(t.map as u8);
        }
        if let Some(cutoff) = self.alpha_cutoff {
            bytes.push(Self::MASK);
            bytes.extend(cutoff.to_le_bytes());
        }
        if let Some(s) = self.specular {
            bytes.push(Self::SPECULAR);
            bytes.extend(
                s.color
                    .into_iter()
                    .chain([s.factor])
                    .flat_map(f32::to_le_bytes),
            );
            bytes.extend([s.color_map as u8, s.map as u8]);
        }
        if self.scaled_maps() {
            bytes.push(Self::MAP_FACTORS);
            bytes.extend(self.normal_scale.to_le_bytes());
            bytes.extend(self.occlusion_strength.to_le_bytes());
        }
        if self.occlusion_map.is_some() {
            bytes.push(Self::OCCLUSION);
        }
        if !self.uv.is_identity() {
            bytes.push(Self::TRANSFORMS);
            self.uv.write(bytes);
        }
        if self.min_linear.is_some_and(|min| min != self.linear) {
            bytes.push(Self::MIXED_FILTER);
        }
        bytes.push(flags);
        if flags & Self::EMISSIVE != 0 {
            bytes.extend(self.emissive.into_iter().flat_map(f32::to_le_bytes));
        }
    }

    fn take(bytes: &mut &[u8]) -> Result<Self, &'static str> {
        let (data, mut tail) = bytes
            .split_first_chunk::<24>()
            .ok_or("short mesh material")?;
        let values: [f32; 6] =
            std::array::from_fn(|i| f32::from_le_bytes(data[4 * i..][..4].try_into().unwrap()));
        // Optional prefixes have a fixed order. A duplicate or a misplaced
        // marker will be rejected as an impossible pair of emission flags.
        let unlit = tail.first() == Some(&Self::UNLIT);
        let transmission = if unlit {
            tail = &tail[1..];
            None
        } else if let Some(data) = tail.strip_prefix(&[Self::TRANSMISSION]) {
            let (glass, rest) = data.split_first_chunk::<5>().ok_or("short transmission")?;
            tail = rest;
            let factor = f32::from_le_bytes(glass[..4].try_into().unwrap());
            if !factor.is_normal() || !(0.0..=1.).contains(&factor) {
                return Err("invalid transmission factor");
            }
            Some(Transmission {
                factor,
                map: glass[4].into(),
            })
        } else {
            None
        };
        let alpha_cutoff = if let Some(data) = tail.strip_prefix(&[Self::MASK]) {
            let (mask, rest) = data.split_first_chunk().ok_or("short alpha cutoff")?;
            tail = rest;
            let cutoff = f32::from_le_bytes(*mask);
            if !Self::valid_cutoff(cutoff) {
                return Err("invalid alpha cutoff");
            }
            Some(cutoff)
        } else {
            None
        };
        let specular = if let Some(data) = tail.strip_prefix(&[Self::SPECULAR]) {
            let (s, rest) = data
                .split_first_chunk::<18>()
                .ok_or("short specular material")?;
            tail = rest;
            let color = point(s);
            let factor = f32::from_le_bytes(s[12..16].try_into().unwrap());
            if !color.into_iter().all(|v| v.is_finite() && v >= 0.) || !(0.0..=1.).contains(&factor)
            {
                return Err("invalid specular factors");
            }
            Some(Specular {
                color,
                factor,
                color_map: s[16].into(),
                map: s[17].into(),
            })
        } else {
            None
        };
        let (normal_scale, occlusion_strength) =
            if let Some(data) = tail.strip_prefix(&[Self::MAP_FACTORS]) {
                let (factors, rest) = data.split_first_chunk::<8>().ok_or("short map factors")?;
                tail = rest;
                (
                    f32::from_le_bytes(factors[..4].try_into().unwrap()),
                    f32::from_le_bytes(factors[4..].try_into().unwrap()),
                )
            } else {
                (1., 1.)
            };
        let separate_ao = tail.first() == Some(&Self::OCCLUSION);
        if separate_ao {
            tail = &tail[1..];
        }
        let mut uv = TextureTransforms::IDENTITY;
        if let Some(data) = tail.strip_prefix(&[Self::TRANSFORMS]) {
            tail = data;
            uv = TextureTransforms::take(&mut tail)?;
        }
        let mixed = tail.first() == Some(&Self::MIXED_FILTER);
        if mixed {
            tail = &tail[1..];
        }
        let (&flags, rest) = tail.split_first().ok_or("short material flags")?;
        if !values.into_iter().all(|v| (0.0..=1.).contains(&v))
            || unlit && flags & !(1 | 8 | 16) != 0
            || flags & Self::REUSE_BASE != 0
                && (flags & Self::EMISSIVE_IMAGE != 0 || flags & 1 == 0)
        {
            return Err("invalid mesh material");
        }
        let mut layer = 0;
        let mut maps = [1, 2, 4, Self::EMISSIVE_IMAGE].map(|slot| {
            if flags & slot == 0 {
                0
            } else {
                layer += 1;
                layer
            }
        });
        if flags & Self::REUSE_BASE != 0 {
            maps[3] = maps[0];
        }
        if !normal_scale.is_finite()
            || (normal_scale != 1. && maps[2] == 0)
            || !(0.0..=1.).contains(&occlusion_strength)
            || (occlusion_strength != 1. && maps[1] == 0)
        {
            return Err("invalid map factors");
        }
        let occlusion_map = if separate_ao {
            if maps[1] == 0 {
                return Err("occlusion layer without metallic-roughness");
            }
            layer += 1;
            Some(layer)
        } else {
            None
        };
        if transmission.is_some_and(|t| t.map > layer + 1) {
            return Err("invalid transmission layer");
        }
        let last = layer.max(transmission.map_or(0, |t| t.map));
        if specular
            .is_some_and(|s| unlit || s.color_map > last + 1 || s.map > last.max(s.color_map) + 1)
        {
            return Err("invalid specular layer");
        }
        let present = [
            maps[0],
            maps[1],
            maps[2],
            maps[3],
            transmission.map_or(0, |t| t.map),
            maps[1],
            specular.map_or(0, |s| s.color_map),
            specular.map_or(0, |s| s.map),
        ];
        if present
            .into_iter()
            .zip(uv.0)
            .any(|(layer, t)| layer == 0 && t != TextureTransform::IDENTITY)
        {
            return Err("texture transform without map");
        }
        *bytes = rest;
        let mut emissive = [0.; 3];
        if flags & Self::EMISSIVE != 0 {
            let (rgb, tail) = rest
                .split_first_chunk::<12>()
                .ok_or("short emissive factor")?;
            emissive = point(rgb);
            if !emissive.into_iter().all(|v| v.is_finite() && v >= 0.) {
                return Err("invalid emissive factor");
            }
            *bytes = tail;
        }
        Ok(Self {
            emissive,
            base: values[..4].try_into().unwrap(),
            unlit,
            alpha_cutoff,
            transmission,
            specular,
            normal_scale,
            occlusion_strength,
            occlusion_map,
            roughness: values[4],
            metallic: values[5],
            maps,
            double_sided: flags & 8 != 0,
            linear: flags & 16 != 0,
            min_linear: mixed.then_some(flags & 16 == 0),
            uv,
        })
    }
}

/// Borrow the original RGBA8 levels. Uniform layers use a single texture
/// array. Mixed material maps carry a size table followed by native texels.
#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
pub struct Images<'a> {
    pub size: [u32; 2],
    pub layers: u32,
    pub pixels: &'a [u8],
    dimensions: &'a [[u8; 8]],
}

impl<'a> Images<'a> {
    fn take(bytes: &mut &'a [u8], material_layers: u32) -> Result<Self, &'static str> {
        const INVALID: &str = "invalid RGBA8 dimensions or layer count";
        let (header, rest) = bytes
            .split_first_chunk::<12>()
            .ok_or("short image header")?;
        let [w, h, layers] =
            std::array::from_fn(|i| u32::from_le_bytes(header[i * 4..][..4].try_into().unwrap()));
        // Only a material with that many mapped slots can declare a size table.
        let (dimensions, rest) = if [w, h] == [0, 0] && layers > 1 && layers == material_layers {
            let (table, rest) = rest.split_at_checked(layers as usize * 8).ok_or(INVALID)?;
            (table.as_chunks::<8>().0, rest)
        } else {
            (&[][..], rest)
        };
        let mut images = Self {
            size: [w, h],
            layers,
            pixels: &[],
            dimensions,
        };
        let mut bytes_needed = 0usize;
        for ([width, height], depth) in images.groups() {
            let len = [width, height, depth]
                .into_iter()
                .try_fold(4usize, |n, x| n.checked_mul(x as usize))
                .filter(|&n| n != 0)
                .ok_or(INVALID)?;
            bytes_needed = bytes_needed.checked_add(len).ok_or(INVALID)?;
        }
        let (pixels, tail) = rest.split_at_checked(bytes_needed).ok_or(INVALID)?;
        *bytes = tail;
        images.pixels = pixels;
        images.size = images.sizes().next().ok_or(INVALID)?;
        Ok(images)
    }

    pub fn mixed_sizes(self) -> bool {
        !self.dimensions.is_empty()
    }

    pub fn sizes(self) -> impl ExactSizeIterator<Item = [u32; 2]> + 'a {
        (0..self.layers).map(move |layer| {
            if !self.mixed_sizes() {
                return self.size;
            }
            let size = self.dimensions[layer as usize];
            [0, 4].map(|i| u32::from_le_bytes(size[i..i + 4].try_into().unwrap()))
        })
    }

    fn groups(self) -> impl Iterator<Item = ([u32; 2], u32)> + 'a {
        let (count, depth) = if self.mixed_sizes() {
            (self.layers, 1)
        } else {
            (1, self.layers)
        };
        self.sizes()
            .take(count as usize)
            .map(move |size| (size, depth))
    }

    pub fn uploads(self) -> impl Iterator<Item = ([u32; 2], u32, &'a [u8])> + 'a {
        let mut rest = self.pixels;
        self.groups().map(move |([w, h], depth)| {
            let (pixels, tail) = rest.split_at(w as usize * h as usize * depth as usize * 4);
            rest = tail;
            ([w, h], depth, pixels)
        })
    }
}

pub(super) fn bounds(
    points: impl Iterator<Item = [f32; 3]>,
) -> Result<[[f32; 3]; 2], &'static str> {
    let mut min = [f32::INFINITY; 3];
    let mut max = [f32::NEG_INFINITY; 3];
    for p in points {
        for axis in 0..3 {
            if !p[axis].is_finite() {
                return Err("non-finite mesh position");
            }
            min[axis] = min[axis].min(p[axis]);
            max[axis] = max[axis].max(p[axis]);
        }
    }
    Ok([min, max])
}

// Fixed work space only: borrowed layout, extrema, face and checksum state.
pub(super) const SCRATCH: usize = size_of::<StaticMesh>()
    + skin::SCRATCH
    + size_of::<[f32; 10]>() // surface UV, tangent and color
    + size_of::<[[f32; 3]; 2]>()
    + size_of::<[[f32; 3]; 3]>()
    + size_of::<[Coord<f64>; 3]>()
    // robust 1.2.0 orient2dadapt: B, three U expansions, C1, C2 and D.
    + size_of::<[f64; 4 + 3 * 4 + 8 + 12 + 16]>()
    + size_of::<Sha256>()
    + CHECKSUM;

// Check the source before quantization. Three distinct corners may round
// onto the same line in a render-only record.
pub(super) fn degenerate(face: [[f32; 3]; 3]) -> bool {
    [(0, 1), (1, 2), (2, 0)].into_iter().all(|(x, y)| {
        let [a, b, c] = face.map(|p| Coord { x: p[x], y: p[y] });
        orient2d(a, b, c) == 0.
    })
}

pub(super) fn validate(bytes: &[u8]) -> Result<usize, &'static str> {
    validate_geometry(bytes, false)
}

pub(super) fn validate_geometry(bytes: &[u8], quantized: bool) -> Result<usize, &'static str> {
    let mesh = StaticMesh::layout(bytes)?;
    if mesh.bounds != bounds(mesh.positions())? {
        return Err("invalid mesh bounds");
    }
    let mut indices = mesh.indices();
    while indices.len() != 0 {
        let mut face = [[0.; 3]; 3];
        let mut handedness = None;
        let corners: [usize; 3] = std::array::from_fn(|_| indices.next().unwrap() as usize);
        for (p, index) in face.iter_mut().zip(corners) {
            if index >= mesh.positions().len() {
                return Err("mesh index out of range");
            }
            let vertex = &mesh.data[index * mesh.stride..];
            if mesh.has_surface() {
                let sign = f32::from_le_bytes(vertex[44..48].try_into().unwrap());
                if handedness
                    .replace(sign)
                    .is_some_and(|previous| previous != sign)
                {
                    return Err("split vertices at mirrored tangent seams");
                }
            }
            *p = point(vertex);
        }
        let [a, b, c] = corners;
        if a == b || a == c || b == c || (!quantized && degenerate(face)) {
            return Err("degenerate mesh face");
        }
    }
    if mesh.has_normals() {
        let flat =
            mesh.material.is_some_and(|m| m.unlit) && point(&mesh.vertices()[12..]) == [0.; 3];
        for vertex in mesh.vertices().chunks_exact(mesh.stride) {
            let n = point(&vertex[12..]);
            let length2 = n.into_iter().map(|v| v * v).sum::<f32>();
            let valid = if flat {
                n == [0.; 3]
            } else {
                (0.999999..=1.000001).contains(&length2)
            };
            if !valid {
                return Err("expected finite unit mesh normal");
            }
            if mesh.has_surface() {
                let n = glam::Vec3::from(n);
                let [u, v, tx, ty, tz, sign, r, g, b, a] = std::array::from_fn(|i| {
                    f32::from_le_bytes(vertex[24 + i * 4..][..4].try_into().unwrap())
                });
                let t = glam::Vec3::new(tx, ty, tz);
                if !u.is_finite()
                    || !v.is_finite()
                    || !(0.999999..=1.000001).contains(&t.length_squared())
                    || n.dot(t).abs() > 1e-6
                    || sign.abs() != 1.
                    || ![r, g, b, a].into_iter().all(|c| (0.0..=1.).contains(&c))
                {
                    return Err(
                        "expected finite UV, orthogonal unit tangent with sign +/-1 and linear RGBA in [0,1]",
                    );
                }
            }
        }
    }
    if let Some(skin) = mesh.skin {
        mesh.validate_weights()?;
        skin.validate()?;
    }
    Ok(mesh.planned_graphics())
}

// Optional fields may be absent but not explicitly null.
fn present<'de, D: serde::Deserializer<'de>, T: serde::Deserialize<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

// A positional struct would let [true] authorize triangle reordering. Require
// a map, then let Packing's derive check field names, duplicates and types.
fn packing<'de, D: serde::Deserializer<'de>>(d: D) -> Result<compact::Packing, D::Error> {
    struct Named;
    impl<'de> serde::de::Visitor<'de> for Named {
        type Value = compact::Packing;

        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("a packing object")
        }

        fn visit_map<M: serde::de::MapAccess<'de>>(self, map: M) -> Result<Self::Value, M::Error> {
            serde::Deserialize::deserialize(serde::de::value::MapAccessDeserializer::new(map))
        }
    }
    d.deserialize_map(Named)
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Source {
    #[serde(skip)]
    pub material: Option<ImportedMaterial>,
    #[serde(default, deserialize_with = "packing")]
    pub packing: compact::Packing,
    pub positions: Vec<[f32; 3]>,
    pub triangles: Vec<[u32; 3]>,
    #[serde(default, deserialize_with = "present")]
    pub normals: Option<Vec<[f32; 3]>>,
    #[serde(default, deserialize_with = "present")]
    pub skin: Option<skin::Binding>,
    #[serde(default, deserialize_with = "present")]
    pub surface: Option<Surface>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Surface {
    pub uv: Vec<[f32; 2]>,
    pub tangents: Vec<[f32; 4]>,
    #[serde(default, deserialize_with = "present")]
    pub colors: Option<Vec<[f32; 4]>>,
    #[serde(default, deserialize_with = "present")]
    pub images: Option<ImageSource>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ImageSource {
    pub size: [u32; 2],
    #[serde(skip)]
    pub layer_sizes: Vec<[u32; 2]>,
    pub layers: Vec<Vec<[u8; 4]>>,
}

pub(super) fn json(source: &str) -> Result<Source, String> {
    // Serde also accepts a positional array for a struct. Require named fields.
    if !source.trim_start().starts_with('{') {
        return Err("mesh.json: expected an object".into());
    }
    serde_json::from_str(source).map_err(|e| format!("mesh.json:{}: {e}", e.line()))
}

// Validate the exact float layout used by the reader, including any remap.
// Catalog requests stop here, before vertex packing, compression and checksums.
pub(super) fn prepare(id: &str, source: Source) -> Result<(Vec<u8>, usize), &'static str> {
    let Source {
        material,
        packing,
        positions,
        triangles,
        normals,
        skin,
        surface,
    } = source;
    let mut bytes = Vec::new();
    if let Some(s) = &surface {
        let n = positions.len();
        if normals.is_none()
            || s.uv.len() != n
            || s.tangents.len() != n
            || s.colors.as_ref().is_some_and(|c| c.len() != n)
        {
            return Err(
                "surface requires normals, UVs, tangents and optional colors in vertex order",
            );
        }
    }
    if normals.as_ref().is_some_and(|n| n.len() != positions.len()) {
        return Err("expected one normal per vertex");
    }
    let (version, stride) = if let Some(skin) = &skin {
        if skin.influences().len() != positions.len() {
            return Err("expected influences for every vertex");
        }
        match skin {
            skin::Binding::Shared(_) => {
                if normals.is_some() != surface.is_some() || surface.is_some() != material.is_some()
                {
                    return Err("expected a complete surface on a shaded skin part");
                }
                (
                    11,
                    if surface.is_some() {
                        SKIN_SURFACE
                    } else {
                        SKINNED
                    },
                )
            }
            skin::Binding::Inline(skin) if normals.is_some() => {
                if skin.names.is_none()
                    || surface
                        .as_ref()
                        .is_none_or(|s| material.is_none() && s.images.is_none())
                {
                    return Err("use a textured glTF or GLB with named clips for skinned normals");
                }
                let version = if skin.names.as_ref().is_some_and(|n| n.len() == 2) {
                    7
                } else {
                    9
                };
                (version, SKIN_SURFACE)
            }
            skin::Binding::Inline(skin) => {
                let version = skin
                    .names
                    .as_ref()
                    .map_or(2, |n| if n.len() == 2 { 6 } else { 8 });
                (version, SKINNED)
            }
        }
    } else if surface.is_some() {
        (4, SURFACE)
    } else if normals.is_some() {
        (3, SMOOTH)
    } else {
        (1, STATIC)
    };
    let version = if material.is_some() && version != 11 {
        10
    } else {
        version
    };
    bytes.extend([version, 0, stride as u8, 0]);
    for count in [positions.len(), triangles.as_flattened().len()] {
        bytes.extend(
            u32::try_from(count)
                .map_err(|_| "count exceeds u32")?
                .to_le_bytes(),
        );
    }
    for p in bounds(positions.iter().copied())? {
        bytes.extend(p.into_iter().flat_map(f32::to_le_bytes));
    }
    bytes.push(id.len() as u8);
    bytes.extend_from_slice(id.as_bytes());
    for (i, position) in positions.into_iter().enumerate() {
        bytes.extend(position.into_iter().flat_map(f32::to_le_bytes));
        if let Some(normals) = &normals {
            bytes.extend(normals[i].into_iter().flat_map(f32::to_le_bytes));
        }
        if let Some(s) = &surface {
            let color = s.colors.as_ref().map_or([1.; 4], |c| c[i]);
            bytes.extend(
                s.uv[i]
                    .into_iter()
                    .chain(s.tangents[i])
                    .chain(color)
                    .flat_map(f32::to_le_bytes),
            );
        }
        if let Some(skin) = &skin {
            skin.influences()[i].write(&mut bytes);
        }
    }
    bytes.extend(triangles.into_iter().flatten().flat_map(u32::to_le_bytes));
    if let Some(m) = material {
        m.write(&mut bytes);
    }
    if let Some(images) = surface.and_then(|s| s.images) {
        let count = u32::try_from(images.layers.len()).map_err(|_| "layer count exceeds u32")?;
        let [w, h] = if images.layer_sizes.is_empty() {
            images.size
        } else {
            [0; 2]
        };
        bytes.extend([w, h, count].into_iter().flat_map(u32::to_le_bytes));
        bytes.extend(
            images
                .layer_sizes
                .iter()
                .flatten()
                .flat_map(|n| n.to_le_bytes()),
        );
        for (index, layer) in images.layers.into_iter().enumerate() {
            let [w, h] = images
                .layer_sizes
                .get(index)
                .copied()
                .unwrap_or(images.size);
            if (w as usize).checked_mul(h as usize) != Some(layer.len()) {
                return Err("expected width times height RGBA8 pixels per image");
            }
            bytes.extend_from_slice(layer.as_flattened());
        }
    }
    if let Some(skin::Binding::Inline(skin)) = skin {
        skin.encode(&mut bytes, version >= 8)?;
    }
    compact::prepare(&bytes, &packing)
}

pub(super) fn encode(id: &str, source: Source) -> Result<(Vec<u8>, usize), &'static str> {
    let float = source.packing.float;
    let colors = source.surface.as_ref().is_some_and(|s| s.colors.is_some());
    let (bytes, upload) = prepare(id, source)?;
    Ok((compact::encode(&bytes, float, colors)?, upload))
}

#[test]
fn material_images_stop_before_the_skin() {
    let mut data: Vec<_> = [0u32, 0, 3, 4, 2, 2, 1, 1, 4]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
    data.extend(0..56);
    for end in 0..data.len() {
        assert!(Images::take(&mut &data[..end], 3).is_err());
    }
    data.push(99);
    let mut tail = data.as_slice();
    let images = Images::take(&mut tail, 3).unwrap();
    assert_eq!(tail, [99]);
    assert_eq!(
        images
            .uploads()
            .map(|(size, depth, bytes)| (size, depth, bytes[0], bytes.len()))
            .collect::<Vec<_>>(),
        [([4, 2], 1, 0, 32), ([2, 1], 1, 32, 8), ([1, 4], 1, 40, 16)]
    );
    assert!(Images::take(&mut data.as_slice(), 2).is_err());
    data[12..20].fill(0);
    assert!(Images::take(&mut data.as_slice(), 3).is_err());
    data[12..20].fill(255);
    assert!(Images::take(&mut data.as_slice(), 3).is_err());
}

#[test]
fn smooth_mesh_admission() {
    let source = r#"{"positions":[[0,0,0],[1,0,0],[0,1,0]],"triangles":[[0,1,2]],"normals":[[0,0,1],[0,1,0],[1,0,0]]}"#;
    let (mut bytes, upload) = prepare("m", json(source).unwrap()).unwrap();
    assert_eq!(upload, 3 * SMOOTH + 12);
    let saved = bytes.clone();
    for v in [0., 2., f32::NAN, f32::INFINITY] {
        let z = HEADER + 1 + 20;
        bytes[z..z + 4].copy_from_slice(&v.to_le_bytes());
        assert_eq!(validate(&bytes), Err("expected finite unit mesh normal"));
    }
    assert_eq!(validate(&saved), Ok(upload));
    assert!(encode("m", json(&source.replace("[0,0,1],", "")).unwrap()).is_err());
}

#[cfg(test)]
fn fit_triangle() -> Source {
    let mut s = json(include_str!("../../examples/pickup/pose.json")).unwrap();
    s.positions = vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]];
    s.triangles = vec![[0, 1, 2]];
    let Some(skin::Binding::Inline(skin)) = &mut s.skin else {
        unreachable!()
    };
    skin.influences = vec![vec![(0, 0.25), (1, 0.75)].try_into().unwrap(); 3];
    skin.names = Some(vec!["first".into(), "second".into()]);
    skin.joints[0].channels[0].clip = 1;
    skin.joints[0].channels.rotate_left(1);
    s
}

#[test]
fn displayed_bounds_both_skin_layouts() {
    for textured in [false, true] {
        let mut s = fit_triangle();
        if textured {
            s.normals = Some(vec![[0., 0., 1.]; 3]);
            s.surface = Some(Surface {
                uv: vec![[0.; 2]; 3],
                tangents: vec![[1., 0., 0., 1.]; 3],
                colors: None,
                images: Some(ImageSource {
                    size: [1, 1],
                    layer_sizes: Vec::new(),
                    layers: vec![vec![[255; 4]]; 3],
                }),
            });
        }
        let (bytes, _) = prepare("fit", s).unwrap();
        let m = StaticMesh::layout(&bytes).unwrap();
        let skin = m.skin.unwrap();
        let mut poses = vec![vec![[0.; 16]; 2]; 4];
        for (i, p) in poses.iter_mut().enumerate() {
            skin.sample_clip(i / 2, Some((i % 2) as f32), p).unwrap();
        }
        let b = Budgets::new(3);
        let pressure = b.reserve(Pool::Temporary, 1).unwrap();
        assert_eq!(m.displayed_bounds(&poses, &b), Err("mesh fit budget"));
        drop(pressure);
        let all = m.displayed_bounds(&poses, &b).unwrap();
        assert_ne!(all, m.displayed_bounds(&poses[..2], &b).unwrap());
        let translate = |x| Mat4::from_translation(Vec3::X * x).to_cols_array();
        assert_eq!(
            m.displayed_bounds(&[vec![translate(-6.), translate(2.)]], &b),
            Ok(m.bounds)
        );
        assert!(m.displayed_bounds(&[vec![translate(0.)]], &b).is_err());
        assert!(
            m.displayed_bounds(&[vec![translate(f32::INFINITY); 2]], &b)
                .is_err()
        );
        assert_eq!(b.usage(Pool::Temporary).live, 0);
    }
}

#[test]
#[ignore = "release measurement at the Workshop staging boundary"]
fn displayed_bounds_cost() {
    let bytes = 32 << 20;
    for unique in [false, true] {
        let mut s = fit_triangle();
        if unique {
            let faces = bytes / (3 * (SKINNED + 4));
            s.positions = s.positions.repeat(faces);
            let Some(skin::Binding::Inline(skin)) = &mut s.skin else {
                unreachable!()
            };
            skin.influences.resize(3 * faces, skin.influences[0]);
            s.triangles = (0..faces as u32)
                .map(|i| [3 * i, 3 * i + 1, 3 * i + 2])
                .collect();
        } else {
            s.triangles.resize((bytes - 3 * SKINNED) / 12, [0, 1, 2]);
        }
        let (raw, _) = prepare("fit", s).unwrap();
        let m = StaticMesh::layout(&raw).unwrap();
        let b = Budgets::new(bytes);
        let poses = vec![vec![Mat4::IDENTITY.to_cols_array(); 2]; 4];
        let start = std::time::Instant::now();
        assert_eq!(m.displayed_bounds(&poses, &b), Ok(m.bounds));
        println!(
            "{} vertices {} indices {} bytes fit {:?} scratch {:?}",
            m.positions().len(),
            m.indices().len(),
            m.geometry().len(),
            start.elapsed(),
            b.usage(Pool::Temporary)
        );
        assert_eq!(b.usage(Pool::Temporary).live, 0);
        assert_eq!(b.usage(Pool::Temporary).peak, m.positions().len());
    }
}
