//! Conservative raster work and ordering bounds shared by Console and Workshop.
use super::{Budgets, Pool, Reservation, Result, StaticMesh, pose_bounds};
use glam::{DMat4, DVec3, DVec4, Mat3, Mat4, Vec2, Vec3, Vec4, Vec4Swizzles};
use std::rc::Rc;

pub type Coverage = [Vec2; 2];
const FULL: Coverage = [Vec2::NEG_ONE, Vec2::ONE];

pub struct Footprint<'a> {
    bounds: [[f32; 3]; 2],
    rigid: Option<Rc<Spans<'a>>>,
}

struct Spans<'a> {
    vertices: usize,
    sum: DMat4,
    _charge: Reservation<'a>,
}

// For a triangle let q = (model-space width, height, depth, 1).
// If its pixel spans are bounded by x·q and y·q, the sum of all the
// bounding rectangle areas is x·(Σ q qᵀ)y. Retain one matrix per
// distinct rigid geometry, independent of instance and triangle counts.
fn triangle_spans(triangles: impl Iterator<Item = [DVec3; 3]>) -> DMat4 {
    let mut sum = DMat4::ZERO;
    for [a, b, c] in triangles {
        let q = (a.max(b).max(c) - a.min(b).min(c)).extend(1.);
        sum += DMat4::from_cols(q * q.x, q * q.y, q * q.z, q);
    }
    sum
}

impl<'a> Footprint<'a> {
    pub fn from_bounds(bounds: [[f32; 3]; 2]) -> Self {
        Self {
            bounds,
            rigid: None,
        }
    }

    pub fn new(
        budgets: &'a Budgets,
        asset: &StaticMesh<'_>,
        shared: Option<&Self>,
    ) -> Result<Self> {
        let vertices = asset.positions().len();
        if asset.skin.is_some() {
            return Ok(Self::from_bounds(asset.bounds));
        }
        let rigid = if let Some(spans) = shared
            .and_then(|s| s.rigid.as_ref())
            .filter(|s| s.vertices == vertices)
        {
            // The same bytes and vertex/index split can have another stride.
            Some(Rc::clone(spans))
        } else {
            let charge = budgets
                .reserve(Pool::Resident, size_of::<Spans>() + 2 * size_of::<usize>())
                .map_err(|_| "mesh_resident")?;
            let sum = triangle_spans(
                asset
                    .triangles()
                    .map(|t| t.map(|p| Vec3::from(p).as_dvec3())),
            );
            Some(Rc::new(Spans {
                vertices,
                sum,
                _charge: charge,
            }))
        };
        Ok(Self {
            bounds: asset.bounds,
            rigid,
        })
    }

    pub fn project(
        &self,
        clip: Mat4,
        origin: Vec3,
        basis: Mat3,
        pose: &[[f32; 16]],
        triangles: usize,
        size: Option<[u32; 2]>,
    ) -> Result<(usize, Coverage)> {
        let bounds = if pose.is_empty() {
            self.bounds
        } else {
            pose_bounds(self.bounds, pose)?
        };
        let [lo, hi] = bounds.map(Vec3::from);
        let world = basis.abs() * lo.abs().max(hi.abs());
        let magnitude = clip.abs() * (world + origin.abs()).extend(1.);
        if !magnitude.is_finite() {
            return Err("transform_range");
        }
        let Some([width, height]) = size else {
            return Ok((0, FULL)); // The caller already charged the entire view.
        };
        // A Blender object's pivot can be metres from all its vertices.
        // Bound around the geometry while allowing for transform cancellation.
        let midpoint = lo * 0.5 + hi * 0.5;
        let extent = hi * 0.5 - lo * 0.5;
        let center = clip * (basis * midpoint + origin).extend(1.);
        let round = magnitude.max(Vec4::ONE) * (64. * f32::EPSILON);
        let radius = clip.abs() * (basis.abs() * extent).extend(0.) + round;
        let full = (width as usize * height as usize).saturating_mul(triangles);
        if !radius.is_finite() || !center.is_finite() {
            return Ok((full, FULL));
        }
        // Only reject a bound wholly outside a clip plane. At the eye
        // keep full coverage and original submission order.
        let far_w = center.w + radius.w;
        if far_w < 0. || center.x.abs() > far_w + radius.x || center.y.abs() > far_w + radius.y {
            return Ok((triangles, FULL));
        }
        if center.w <= radius.w {
            return Ok((full, FULL));
        }

        // For visible x in [-1,1], |w x - X| <= |dX| + |dw|. This bound
        // covers the whole mesh. Only it can justify reordering commands.
        let span = |n: u32, r: f32| {
            let pixels = n as f32 * ((r + radius.w) / center.w);
            (pixels.ceil() + 2.).min(n as f32) as usize
        };
        let area = span(width, radius.x) * span(height, radius.y);
        let mut work = area.saturating_mul(triangles);
        let xy = center.xy();
        let extent = radius.xy() + radius.w;
        let pad = Vec2::new(4. / width as f32, 4. / height as f32);
        let coverage = [
            ((xy - extent) / center.w - pad).clamp(Vec2::NEG_ONE, Vec2::ONE),
            ((xy + extent) / center.w + pad).clamp(Vec2::NEG_ONE, Vec2::ONE),
        ];

        if let Some(spans) = &self.rigid {
            // For any two visible points on a clipped triangle,
            // w1 |x1-x2| = |ΔX - x2 Δw| <= |ΔX| + |Δw|.
            // Bound each difference by the absolute transform applied
            // to q.xyz plus rounding at both endpoints. Add one pixel
            // for ceil and two for raster rounding on each axis.
            let linear = clip.as_dmat4().abs() * DMat4::from_mat3(basis.as_dmat3().abs());
            let min_w = f64::from(center.w) - f64::from(radius.w);
            let axis = |i: usize, n: u32| -> DVec4 {
                let scale = f64::from(n) * 0.5 / min_w;
                let delta = (linear.row(i) + linear.row(3)).truncate() * scale;
                delta.extend(3. + 2. * scale * (f64::from(round[i]) + f64::from(round.w)))
            };
            let sum = axis(0, width).dot(spans.sum * axis(1, height));
            if sum.is_finite() {
                // Round outwards, including accumulation over the admitted index stream.
                work = work.min((sum * 1.000001).ceil() as usize);
            }
        }
        Ok((work, coverage))
    }
}

#[test]
fn projected_rigid_work_bounds_each_face_even_with_a_distant_pivot() {
    let size = [1920, 1080];
    let faces = (0..32).map(|i| {
        let p = Vec3::new(
            18. + (i % 8) as f32 * 0.2,
            (i / 8) as f32 * 0.3,
            i as f32 * 0.025,
        );
        [p, p + Vec3::X * 0.08, p + Vec3::Y * 0.1 + Vec3::Z * 0.02]
    });
    let sum = triangle_spans(faces.clone().map(|face| face.map(|p| p.as_dvec3())));
    let budgets = Budgets::new(0);
    let rigid = Footprint {
        bounds: [[18., 0., 0.], [19.5, 1., 0.8]],
        rigid: Some(Rc::new(Spans {
            vertices: 96,
            sum,
            _charge: budgets.reserve(Pool::Resident, size_of::<Spans>()).unwrap(),
        })),
    };
    let basis = Mat3::from_cols(-Vec3::X, Vec3::new(0.1, 1., 0.), Vec3::new(0., 0.1, 0.5));
    let offset = Vec3::new(18.75, -0.5, 0.25);
    for depth in [0., 0.8] {
        let mut clip = Mat4::IDENTITY;
        clip.z_axis.w = depth;
        let (work, [lo, hi]) = rigid
            .project(clip, offset, basis, &[], 32, Some(size))
            .unwrap();
        let mut direct = 0.;
        for face in faces.clone() {
            let [a, b, c] = face.map(|point| {
                let v = clip * (basis * point + offset).extend(1.);
                let p = v.xy() / v.w;
                assert!(lo.cmple(p).all() && p.cmple(hi).all());
                p
            });
            let extent = a.max(b).max(c) - a.min(b).min(c);
            direct += ((extent.x * 960.).ceil() + 2.) * ((extent.y * 540.).ceil() + 2.);
        }
        assert!(work >= direct as usize && work < 1920 * 1080);
    }
    let mut eye = Mat4::IDENTITY;
    eye.z_axis.w = 1.;
    eye.w_axis.w = -0.5;
    assert_eq!(
        rigid
            .project(eye, offset, basis, &[], 32, Some(size))
            .unwrap(),
        (32 * 1920 * 1080, FULL)
    );
}
