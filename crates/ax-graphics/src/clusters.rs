//! Forward+ assignment. A cluster's set is the intersection of its three
//! slab masks. Store each slab once, even when every light fills the view.
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3, Vec4};

type Mask = [u32; 4];
pub const LOCAL_LIGHT_LIMIT: usize = size_of::<Mask>() * 8;
const X: usize = 16;
const Y: usize = 9;
const Z: usize = 24;
const HEADER: usize = 1 + X + Y + Z;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct LocalLight {
    position: [f32; 3],
    range: f32,
    intensity: [f32; 3],
    outer_chord2: f32,
    direction: [f32; 3],
    inner_chord2: f32,
}

impl LocalLight {
    /// Zero direction denotes a point. Spot direction points away from the source.
    pub fn new(
        position: Vec3,
        range: f32,
        intensity: Vec3,
        direction: Vec3,
        inner: f32,
        outer: f32,
    ) -> Self {
        // Squared chord = 2(1 - cos(angle)). It preserves the gradient of
        // narrow cones whose cosines would both round to 1 in the shader.
        let chord2 = |angle: f32| (2. * (0.5 * angle).sin()).powi(2);
        Self {
            position: position.to_array(),
            range,
            intensity: intensity.to_array(),
            outer_chord2: if direction == Vec3::ZERO {
                -1.
            } else {
                chord2(outer)
            },
            direction: direction.normalize_or_zero().to_array(),
            inner_chord2: chord2(inner),
        }
    }

    pub(super) fn beam(&self) -> (Vec3, Vec3, f32, f32) {
        let outer = 2. * (self.outer_chord2.sqrt() * 0.5).asin();
        (
            self.position.into(),
            self.direction.into(),
            self.range,
            outer,
        )
    }

    fn sphere(&self) -> (Vec3, f32) {
        let source = Vec3::from(self.position);
        let cos = 1. - self.outer_chord2 * 0.5;
        if self.outer_chord2 >= 0. && cos >= std::f32::consts::FRAC_1_SQRT_2 {
            // Enclose the source and the rim of the spherical sector.
            let radius = self.range / (2. * cos);
            (source + Vec3::from(self.direction) * radius, radius)
        } else {
            (source, self.range)
        }
    }
}

pub struct Clusters {
    pub(crate) words: u32,
    // One vec4 of screen/depth scales, X/Y/Z masks, then three vec4s per light.
    pub(crate) data: Vec<Mask>,
}

impl Clusters {
    pub fn bytes(count: usize) -> usize {
        if count == 0 {
            0
        } else {
            HEADER * size_of::<Mask>() + count * size_of::<LocalLight>()
        }
    }

    pub fn new(lights: &[LocalLight], clip: Mat4, [w, h]: [u32; 2], near: f32, far: f32) -> Self {
        assert!(!lights.is_empty() && lights.len() <= LOCAL_LIGHT_LIMIT);
        let mut data = Vec::with_capacity(Self::bytes(lights.len()) / size_of::<Mask>());
        data.resize(HEADER, [0; 4]);
        let row_w = clip.row(3);
        let ortho = row_w.truncate() == Vec3::ZERO;
        let depth = if ortho { clip.row(2) } else { row_w };
        // Perspective buckets are logarithmic in clip W. Orthographic clip Z
        // is already linear in [0,1]. Collapse an indistinguishable near/far.
        let start = if ortho { 0. } else { near.log2() };
        let span = if ortho { 0. } else { far.log2() - start };
        let scale = if span > 0. { Z as f32 / span } else { 0. };
        data[0] = bytemuck::cast([X as f32 / w as f32, Y as f32 / h as f32, scale, start]);
        let bucket = |d: f32| {
            if ortho {
                d * Z as f32
            } else {
                (d.max(near).log2() - start) * scale
            }
        };
        let (_, slabs) = data.split_first_mut().unwrap();
        let (xs, rest) = slabs.split_at_mut(X);
        let (ys, zs) = rest.split_at_mut(Y);
        for (i, light) in lights.iter().enumerate() {
            let (center, radius) = light.sphere();
            let point = center.extend(1.);
            let mark = |mask: &mut Mask| mask[i / 32] |= 1 << (i % 32);
            // Intersect the sphere with each pair of clip half-spaces.
            // Keep touching or numerically ambiguous cases on both sides.
            let overlaps = |plane: Vec4| {
                let distance = plane.dot(point);
                let extent = plane.truncate().length() * radius;
                let error = 16. * f32::EPSILON * (plane.abs().dot(point.abs()) + extent + 1.);
                distance + extent >= -error || !distance.is_finite()
            };
            let fill = |axis: Vec4, masks: &mut [Mask]| {
                let count = masks.len() as f32;
                let mut lower = axis + row_w;
                for (index, mask) in masks.iter_mut().enumerate() {
                    let upper = axis - row_w * (2. * (index + 1) as f32 / count - 1.);
                    if overlaps(lower) && overlaps(-upper) {
                        mark(mask);
                    }
                    lower = upper;
                }
            };
            fill(clip.row(0), xs);
            fill(-clip.row(1), ys);
            let d = depth.dot(point);
            let r = depth.truncate().length() * radius;
            let error = 16. * f32::EPSILON * (depth.abs().dot(point.abs()) + r + 1.);
            let lo = bucket(d - r - error) - 0.001;
            let hi = bucket(d + r + error) + 0.001;
            for (j, mask) in zs.iter_mut().enumerate() {
                if !d.is_finite() || (lo <= (j + 1) as f32 && hi >= j as f32) {
                    mark(mask);
                }
            }
        }
        data.extend_from_slice(bytemuck::cast_slice(lights));
        Self {
            data,
            words: lights.len().div_ceil(32) as u32,
        }
    }

    /// Diagnostic only. Count assignments, not fragment invocations.
    pub fn occupancy(&self) -> (u32, u32) {
        let (xs, rest) = self.data[1..HEADER].split_at(X);
        let (ys, zs) = rest.split_at(Y);
        let mut total = 0;
        let mut peak = 0;
        for x in xs {
            for y in ys {
                for z in zs {
                    let count: u32 = (0..4).map(|i| (x[i] & y[i] & z[i]).count_ones()).sum();
                    total += count;
                    peak = peak.max(count);
                }
            }
        }
        (total, peak)
    }
}

#[test]
fn all_lights_survive_a_cluster_boundary() {
    // Touch two columns and two depth slices in one row. Every word and
    // its high bit must reach all four cells, with no per-cell truncation.
    let near = LocalLight::new(Vec3::new(0., 0., 0.5), 0.01, Vec3::ONE, Vec3::ZERO, 0., 0.);
    let grid = Clusters::new(
        &[near; LOCAL_LIGHT_LIMIT],
        Mat4::IDENTITY,
        [320, 180],
        0.,
        1.,
    );
    assert_eq!(grid.data.len() * size_of::<Mask>(), Clusters::bytes(128));
    assert_eq!(grid.words, 4);
    assert_eq!(grid.occupancy(), (4 * 128, 128));
}
