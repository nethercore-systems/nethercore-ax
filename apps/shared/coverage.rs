//! Conservative raster work and ordering bounds shared by Console and Workshop.
use super::{Budgets, Pool, Reservation, Result, StaticMesh, pose_bounds};
use glam::{DMat4, DVec3, DVec4, Mat3, Mat4, Vec2, Vec3, Vec4, Vec4Swizzles};
use std::rc::Rc;

pub type Coverage = [Vec2; 2];
const FULL: Coverage = [Vec2::NEG_ONE, Vec2::ONE];

pub struct Footprint<'a> {
    bounds: [[f32; 3]; 2],
    spans: Rc<Spans<'a>>,
}

// The whole-mesh estimate prioritizes the limited per-face checks.
// Only the part surviving clipping counts against the frame.
#[derive(Debug, PartialEq)]
pub struct Work {
    pub whole: usize,
    pub visible: usize,
}

impl Work {
    fn both(pixels: usize) -> Self {
        Self {
            whole: pixels,
            visible: pixels,
        }
    }

    fn by_depth(w: f64, clipped_w: f64, estimate: impl Fn(f64) -> f64) -> Self {
        let pixels = |depth| {
            if depth <= 0. {
                return usize::MAX;
            }
            let sum = estimate(depth);
            if sum.is_finite() {
                // Round outwards, including accumulation over the admitted index stream.
                (sum * 1.000001).ceil() as usize
            } else {
                usize::MAX
            }
        };
        let whole = pixels(w);
        let visible = if clipped_w > w {
            whole.min(pixels(clipped_w))
        } else {
            whole
        };
        Self { whole, visible }
    }
}

struct Spans<'a> {
    vertices: usize,
    vertex_alpha: bool,
    sum: Summary,
    _charge: Reservation<'a>,
}

enum Summary {
    Rigid(DMat4),
    Skin(Vec<Joint>),
}

#[derive(Clone, Copy)]
struct Joint {
    lo: DVec3,
    hi: DVec3,
    span: DVec4,
}

impl Joint {
    fn center(&self) -> DVec4 {
        ((self.hi + self.lo) * 0.5).extend(1.)
    }

    fn radius(&self) -> DVec4 {
        ((self.hi - self.lo) * 0.5).extend(0.)
    }
}

impl Spans<'_> {
    fn joints(&self) -> usize {
        match &self.sum {
            Summary::Rigid(_) => 0,
            Summary::Skin(s) => s.len(),
        }
    }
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

// Each corner contributes weight * (position, 1) to a joint, or zero
// when absent. For the k joints on a face and any transformed axis u,
// (Σ u_j·span_j)² ≤ k Σ (u_j·span_j)². Accumulate squared spans at
// upload so projection costs one pass over the palette, never the skin.
fn skin_spans(asset: &StaticMesh<'_>, joints: usize) -> Result<Vec<Joint>> {
    let mut sums = Vec::new();
    sums.try_reserve_exact(joints)
        .map_err(|_| "mesh_resident")?;
    sums.resize(
        joints,
        Joint {
            lo: DVec3::INFINITY,
            hi: DVec3::NEG_INFINITY,
            span: DVec4::ZERO,
        },
    );
    for face in asset.skinned_triangles() {
        let mut active = [(0, [DVec4::ZERO; 3]); 3 * 4];
        let mut count = 0;
        for (corner, (point, indices, weights)) in face.into_iter().enumerate() {
            let p = Vec3::from(point).as_dvec3().extend(1.);
            for (joint, weight) in indices.into_iter().zip(weights) {
                if weight == 0. {
                    break;
                }
                let bounds = &mut sums[joint as usize];
                bounds.lo = bounds.lo.min(p.truncate());
                bounds.hi = bounds.hi.max(p.truncate());
                let slot = active[..count]
                    .iter()
                    .position(|&(id, _)| id == joint)
                    .unwrap_or_else(|| {
                        active[count].0 = joint;
                        count += 1;
                        count - 1
                    });
                active[slot].1[corner] = p * f64::from(weight);
            }
        }
        for &(joint, [a, b, c]) in &active[..count] {
            let q = a.max(b).max(c) - a.min(b).min(c);
            sums[joint as usize].span += q * q * count as f64;
        }
    }
    for sum in &mut sums {
        sum.span = sum.span.map(f64::sqrt);
    }
    Ok(sums)
}

// The signed projection retains cancellation in the sampled joint transform.
// Offset is common to every point. It affects depth but cancels in a span.
fn skin_work(
    joints: &[Joint],
    pose: &[[f32; 16]],
    mut projection: DMat4,
    round: Vec4,
    clipped_w: f64,
    faces: usize,
    [width, height]: [u32; 2],
) -> Work {
    let offset = projection.w_axis;
    projection.w_axis = DVec4::ZERO;
    let mut lo = DVec4::INFINITY;
    let mut hi = DVec4::NEG_INFINITY;
    let mut xx = 0.;
    let mut yy = 0.;
    for (joint, matrix) in joints.iter().zip(pose) {
        if joint.lo.x > joint.hi.x {
            continue;
        }
        let m = projection * Mat4::from_cols_array(matrix).as_dmat4();
        let w = m.row(3);
        // Nonnegative weights keep a point inside the transformed joint
        // hull, up to the 1e-6 weight tolerance and GPU arithmetic below.
        let center = m * joint.center();
        let radius = m.abs() * joint.radius();
        lo = lo.min(center - radius);
        hi = hi.max(center + radius);
        xx += (m.row(0).abs() + w.abs()).dot(joint.span).powi(2);
        yy += (m.row(1).abs() + w.abs()).dot(joint.span).powi(2);
    }
    let lo = lo + offset - round.as_dvec4();
    let hi = hi + offset + round.as_dvec4();
    if Footprint::outside(lo.as_vec4(), hi.as_vec4()) {
        return Work::both((faces as f64 * 1.000001).ceil() as usize);
    }
    Work::by_depth(lo.w, clipped_w, |min_w| {
        // For visible points, w1 |x1-x2| ≤ |ΔX| + |Δw|. Bound the L2
        // norm of those pixel spans across all faces, adding rounding at
        // both ends plus ceil and raster padding. Cauchy bounds total area.
        let axis = |i: usize, pixels: u32, sq: f64| {
            let scale = f64::from(pixels) * 0.5 / min_w;
            let pad = 3. + 2. * scale * (f64::from(round[i]) + f64::from(round.w));
            sq.sqrt() * scale + pad * (faces as f64).sqrt()
        };
        axis(0, width, xx) * axis(1, height, yy)
    })
}

impl<'a> Footprint<'a> {
    /// Only dismiss geometry wholly outside one clip plane.
    pub fn outside(lo: Vec4, hi: Vec4) -> bool {
        hi.z < 0. || lo.z > hi.w || lo.x > hi.w || hi.x < -hi.w || lo.y > hi.w || hi.y < -hi.w
    }

    pub fn new(
        budgets: &'a Budgets,
        asset: &StaticMesh<'_>,
        skin: ax_graphics::Skinning,
        shared: Option<&Self>,
    ) -> Result<Self> {
        let vertices = asset.positions().len();
        // Project previews read the original positions, even on a rig.
        let joints = match skin {
            ax_graphics::Skinning::Animated => asset.skin.ok_or("pose_range")?.joint_count(),
            ax_graphics::Skinning::Static | ax_graphics::Skinning::BindPose => 0,
        };
        let spans = if let Some(spans) = shared
            .map(|s| &s.spans)
            .filter(|s| s.vertices == vertices && s.joints() == joints)
        {
            // Identical bytes can have a different stride or palette length.
            Rc::clone(spans)
        } else {
            let charge = budgets
                .reserve(
                    Pool::Resident,
                    size_of::<Spans>() + 2 * size_of::<usize>() + joints * size_of::<Joint>(),
                )
                .map_err(|_| "mesh_resident")?;
            let sum = if joints == 0 {
                Summary::Rigid(triangle_spans(
                    asset
                        .triangles()
                        .map(|t| t.map(|p| Vec3::from(p).as_dvec3())),
                ))
            } else {
                Summary::Skin(skin_spans(asset, joints)?)
            };
            Rc::new(Spans {
                vertices,
                vertex_alpha: asset.has_vertex_alpha(),
                sum,
                _charge: charge,
            })
        };
        Ok(Self {
            spans,
            bounds: asset.bounds,
        })
    }

    pub fn vertex_alpha(&self) -> bool {
        self.spans.vertex_alpha
    }

    /// Sort by the center of the geometry along this camera's depth axis.
    /// Ignore the common camera offset. Pivots can be far outside the mesh,
    /// and the symmetric safety bounds below lose animated translation.
    pub fn depth(&self, clip: Mat4, origin: Vec3, basis: Mat3, pose: &[[f32; 16]]) -> Result<f64> {
        if self.spans.joints() != pose.len() {
            return Err("pose_range");
        }
        // Perspective W and orthographic Z increase with view distance.
        let axis = if clip.row(3).truncate() == Vec3::ZERO {
            clip.row(2)
        } else {
            clip.row(3)
        }
        .truncate()
        .as_dvec3();
        let local = basis.as_dmat3().transpose() * axis;
        let depth = axis.dot(origin.as_dvec3())
            + match &self.spans.sum {
                Summary::Rigid(_) => {
                    let [lo, hi] = self.bounds.map(|p| Vec3::from(p).as_dvec3());
                    local.dot((lo + hi) * 0.5)
                }
                Summary::Skin(joints) => {
                    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
                    for (joint, m) in joints.iter().zip(pose) {
                        if joint.lo.x > joint.hi.x {
                            continue;
                        }
                        let row =
                            Mat4::from_cols_array(m).as_dmat4().transpose() * local.extend(0.);
                        let center = row.dot(joint.center());
                        let radius = row.abs().dot(joint.radius());
                        lo = lo.min(center - radius);
                        hi = hi.max(center + radius);
                    }
                    (lo + hi) * 0.5
                }
            };
        depth.is_finite().then_some(depth).ok_or("transform_range")
    }

    // Bound all intermediate products, including cancelling joint transforms.
    // The same per-endpoint clip error covers the aggregate and face checks.
    pub fn bounds_and_error(
        &self,
        clip: Mat4,
        origin: Vec3,
        basis: Mat3,
        pose: &[[f32; 16]],
    ) -> Result<([Vec3; 2], Vec4)> {
        if self.spans.joints() != pose.len() {
            return Err("pose_range");
        }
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
        Ok(([lo, hi], magnitude.max(Vec4::ONE) * (64. * f32::EPSILON)))
    }

    pub fn project(
        &self,
        clip: Mat4,
        origin: Vec3,
        basis: Mat3,
        pose: &[[f32; 16]],
        triangles: usize,
        size: Option<[u32; 2]>,
    ) -> Result<(Work, Coverage)> {
        let ([lo, hi], round) = self.bounds_and_error(clip, origin, basis, pose)?;
        let Some([width, height]) = size else {
            return Ok((Work::both(0), FULL)); // The caller already charged the entire view.
        };
        // A Blender object's pivot can be metres from all its vertices.
        // Bound around the geometry while allowing for transform cancellation.
        let midpoint = lo * 0.5 + hi * 0.5;
        let extent = hi * 0.5 - lo * 0.5;
        let center = clip * (basis * midpoint + origin).extend(1.);
        let radius = clip.abs() * (basis.abs() * extent).extend(0.) + round;
        let full = (width as usize * height as usize).saturating_mul(triangles);
        if !radius.is_finite() || !center.is_finite() {
            return Ok((Work::both(full), FULL));
        }
        let far_w = center.w + radius.w;
        if far_w < 0. || center.x.abs() > far_w + radius.x || center.y.abs() > far_w + radius.y {
            return Ok((Work::both(triangles), FULL));
        }
        // Test the combined clip planes in object space. Near the eye
        // the extrema of X (or Y) and W can be on opposite sides of the
        // box. Treating them independently can charge every screen pixel.
        let mut world = DMat4::from_mat3(basis.as_dmat3());
        world.w_axis = origin.as_dvec3().extend(1.);
        let linear = clip.as_dmat4() * world;
        let plane_span = |plane: DVec4| plane.truncate().abs().dot(extent.as_dvec3());
        let w = linear.row(3);
        let outside = [0, 1].into_iter().any(|axis| {
            let margin = f64::from(center.w) + f64::from(round.w) + f64::from(round[axis]);
            let x = f64::from(center[axis]);
            let row = linear.row(axis);
            margin - x + plane_span(w - row) < 0. || margin + x + plane_span(w + row) < 0.
        });
        // Any point that survives near clipping has Z >= 0 and hence
        // W >= W-Z. Bound W-Z directly, even when part of the mesh is
        // behind the eye. This also holds for posed bounds and shadows.
        let clipped_w = f64::from(center.w)
            - f64::from(center.z)
            - plane_span(w - linear.row(2))
            - f64::from(round.w)
            - f64::from(round.z);
        let mut cap = full;
        let coverage = if center.w > radius.w {
            // For visible x in [-1,1], |w x - X| <= |dX| + |dw|. This bound
            // covers the whole mesh. Only it can justify reordering commands.
            let span = |n: u32, r: f32| {
                let pixels = n as f32 * ((r + radius.w) / center.w);
                (pixels.ceil() + 2.).min(n as f32) as usize
            };
            let area = span(width, radius.x) * span(height, radius.y);
            cap = cap.min(area.saturating_mul(triangles));
            let xy = center.xy();
            let screen_extent = radius.xy() + radius.w;
            let pad = Vec2::new(4. / width as f32, 4. / height as f32);
            [
                ((xy - screen_extent) / center.w - pad).clamp(Vec2::NEG_ONE, Vec2::ONE),
                ((xy + screen_extent) / center.w + pad).clamp(Vec2::NEG_ONE, Vec2::ONE),
            ]
        } else {
            FULL
        };

        let mut work = match &self.spans.sum {
            Summary::Skin(joints) => skin_work(
                joints,
                pose,
                linear,
                round,
                clipped_w,
                triangles,
                [width, height],
            ),
            Summary::Rigid(sum) => {
                // For any two visible points on a clipped triangle,
                // w1 |x1-x2| = |ΔX - x2 Δw| ≤ |ΔX| + max|x| |Δw|.
                // Bound each difference by the absolute transform applied
                // to q.xyz plus rounding at both endpoints. Add one pixel
                // for ceil and two for raster rounding on each axis.
                // Compose before taking magnitudes. Opposing rotations commonly
                // cancel in a level assembled from nested Blender nodes.
                let whole_w = if center.w > radius.w {
                    (f64::from(center.w) - plane_span(w) - f64::from(round.w))
                        .max(f64::from(center.w) - f64::from(radius.w))
                } else {
                    0.
                };
                Work::by_depth(whole_w, clipped_w, |min_w| {
                    let linear = linear.abs();
                    let limit = coverage[0].abs().max(coverage[1].abs());
                    let axis = |i: usize, n: u32| -> DVec4 {
                        let scale = f64::from(n) * 0.5 / min_w;
                        let delta = (linear.row(i) + linear.row(3) * f64::from(limit[i]))
                            .truncate()
                            * scale;
                        delta.extend(3. + 2. * scale * (f64::from(round[i]) + f64::from(round.w)))
                    };
                    axis(0, width).dot(*sum * axis(1, height))
                })
            }
        };
        work.whole = work.whole.min(cap);
        work.visible = work.visible.min(if outside { triangles } else { cap });
        Ok((work, coverage))
    }
}

#[test]
fn transparent_depth_follows_the_joint_across_another_layer() {
    use glam::camera::rh::{
        proj::directx::{orthographic, perspective},
        view::look_at_mat4,
    };
    let budgets = Budgets::new(0);
    let panel = Footprint {
        bounds: [[-1., -1., 0.], [1., 1., 0.]],
        spans: Rc::new(Spans {
            vertices: 3,
            vertex_alpha: false,
            sum: Summary::Skin(vec![Joint {
                lo: DVec3::new(-1., -1., 0.),
                hi: DVec3::new(1., 1., 0.),
                span: DVec4::ZERO,
            }]),
            _charge: budgets
                .reserve(Pool::Resident, size_of::<Spans>() + size_of::<Joint>())
                .unwrap(),
        }),
    };
    for side in [1., -1.] {
        let view = look_at_mat4(Vec3::Z * (side * 2.), Vec3::ZERO, Vec3::Y);
        for projection in [
            orthographic(-1., 1., -1., 1., 0.1, 10.),
            perspective(1., 1., 0.1, 10.),
        ] {
            let depth = |origin, z| {
                let pose = Mat4::from_translation(Vec3::Z * z).to_cols_array();
                panel
                    .depth(projection * view, origin, Mat3::IDENTITY, &[pose])
                    .unwrap()
            };
            let smoke = depth(Vec3::Z * 0.31, 0.);
            assert_eq!(depth(Vec3::ZERO, 0.) > smoke, side > 0.);
            assert_eq!(depth(Vec3::ZERO, 0.56) < smoke, side > 0.);
        }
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
        spans: Rc::new(Spans {
            vertices: 96,
            vertex_alpha: false,
            sum: Summary::Rigid(sum),
            _charge: budgets.reserve(Pool::Resident, size_of::<Spans>()).unwrap(),
        }),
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
        assert!(work.visible >= direct as usize && work.visible < 1920 * 1080);
    }
    // The bottom of this box is closest to the screen edge. Its top
    // crosses the eye, so projecting X, Y and W separately loses the gap.
    use glam::camera::rh::proj::directx::perspective;
    let clip = perspective(std::f32::consts::FRAC_PI_2, 1., 0.25, 10.);
    let tilted = Mat3::from_cols(Vec3::X * 0.2, Vec3::new(0., 0.2, 0.5), Vec3::Z * 0.1);
    let project = |y| {
        let position = Vec3::new(-3.75, y, -0.5);
        rigid
            .project(clip, position, tilted, &[], 32, Some(size))
            .unwrap()
    };
    assert_eq!(
        project(-0.55),
        (
            Work {
                whole: 32 * 1920 * 1080,
                visible: 32
            },
            FULL
        )
    );
    let (work, order) = project(-0.45);
    assert_eq!(work.whole, 32 * 1920 * 1080);
    assert!(work.visible > 32 && work.visible < work.whole);
    assert_eq!(order, FULL);

    let mut eye = Mat4::IDENTITY;
    eye.z_axis.w = 1.;
    eye.w_axis.w = -0.5;
    assert_eq!(
        rigid
            .project(eye, offset, basis, &[], 32, Some(size))
            .unwrap(),
        (Work::both(32 * 1920 * 1080), FULL)
    );
}
