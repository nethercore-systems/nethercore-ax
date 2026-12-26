//! Conservative screen bounds for draw ordering and shared transparent depth.
use super::{Budgets, Pool, Reservation, Result, StaticMesh, pose_bounds};
use glam::{DVec3, DVec4, Mat3, Mat4, Vec2, Vec3, Vec4, Vec4Swizzles};
use std::rc::Rc;

pub type Coverage = [Vec2; 2];
const FULL: Coverage = [Vec2::NEG_ONE, Vec2::ONE];

pub struct Footprint<'a> {
    bounds: [[f32; 3]; 2],
    geometry: Rc<GeometryBounds<'a>>,
}

struct GeometryBounds<'a> {
    vertices: usize,
    vertex_alpha: bool,
    joints: Vec<Joint>,
    _charge: Reservation<'a>,
}

#[derive(Clone, Copy)]
struct Joint {
    lo: DVec3,
    hi: DVec3,
}

impl Joint {
    fn center(&self) -> DVec4 {
        ((self.hi + self.lo) * 0.5).extend(1.)
    }

    fn radius(&self) -> DVec4 {
        ((self.hi - self.lo) * 0.5).extend(0.)
    }
}

// Only vertices referenced by the index stream can affect the transparent sort.
fn joint_bounds(asset: &StaticMesh<'_>, count: usize) -> Result<Vec<Joint>> {
    let mut joints = Vec::new();
    if count == 0 {
        return Ok(joints);
    }
    joints
        .try_reserve_exact(count)
        .map_err(|_| "mesh_resident")?;
    joints.resize(
        count,
        Joint {
            lo: DVec3::INFINITY,
            hi: DVec3::NEG_INFINITY,
        },
    );
    for (point, indices, weights) in asset.skinned_triangles().flatten() {
        let p = Vec3::from(point).as_dvec3();
        for (index, weight) in indices.into_iter().zip(weights) {
            if weight == 0. {
                break;
            }
            let joint = &mut joints[index as usize];
            joint.lo = joint.lo.min(p);
            joint.hi = joint.hi.max(p);
        }
    }
    Ok(joints)
}

impl<'a> Footprint<'a> {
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
        let geometry = if let Some(geometry) = shared
            .map(|s| &s.geometry)
            .filter(|s| s.vertices == vertices && s.joints.len() == joints)
        {
            // Identical bytes can have a different stride or palette length.
            Rc::clone(geometry)
        } else {
            let charge = budgets
                .reserve(
                    Pool::Resident,
                    size_of::<GeometryBounds>()
                        + 2 * size_of::<usize>()
                        + joints * size_of::<Joint>(),
                )
                .map_err(|_| "mesh_resident")?;
            Rc::new(GeometryBounds {
                vertices,
                vertex_alpha: asset.has_vertex_alpha(),
                joints: joint_bounds(asset, joints)?,
                _charge: charge,
            })
        };
        Ok(Self {
            geometry,
            bounds: asset.bounds,
        })
    }

    pub fn vertex_alpha(&self) -> bool {
        self.geometry.vertex_alpha
    }

    /// Sort by the center of the geometry along this camera's depth axis.
    /// Ignore the common camera offset. Pivots can be far outside the mesh,
    /// and the symmetric safety bounds below lose animated translation.
    pub fn depth(&self, clip: Mat4, origin: Vec3, basis: Mat3, pose: &[[f32; 16]]) -> Result<f64> {
        if self.geometry.joints.len() != pose.len() {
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
            + match self.geometry.joints.as_slice() {
                [] => {
                    let [lo, hi] = self.bounds.map(|p| Vec3::from(p).as_dvec3());
                    local.dot((lo + hi) * 0.5)
                }
                joints => {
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
    pub fn bounds_and_error(
        &self,
        clip: Mat4,
        origin: Vec3,
        basis: Mat3,
        pose: &[[f32; 16]],
    ) -> Result<([Vec3; 2], Vec4)> {
        if self.geometry.joints.len() != pose.len() {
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

    /// Test the same bounds for color and shadow clips. Only the camera needs
    /// an ordering rectangle, and it must not be used for visibility: a
    /// clamped edge can belong to an object on either side of the plane.
    pub fn project(
        &self,
        clip: Mat4,
        origin: Vec3,
        basis: Mat3,
        pose: &[[f32; 16]],
        size: Option<[u32; 2]>,
    ) -> Result<(bool, Coverage)> {
        let ([lo, hi], round) = self.bounds_and_error(clip, origin, basis, pose)?;
        // A Blender object's pivot can be metres from all its vertices.
        // Bound around the geometry while allowing for transform cancellation.
        let midpoint = lo * 0.5 + hi * 0.5;
        let extent = hi * 0.5 - lo * 0.5;
        let center = clip * (basis * midpoint + origin).extend(1.);
        let world_extent = basis.abs() * extent;
        let radius = clip.abs() * world_extent.extend(0.) + round;
        if !center.is_finite() || !radius.is_finite() {
            return Ok((true, FULL));
        }
        // Homogeneous wgpu clip planes: -w <= x,y <= w and 0 <= z <= w.
        // Reject only an entire interval strictly outside one plane, before
        // dividing by w. A crossing, touching or uncertain bound survives.
        // Perspective z and w grow together. Bound their difference directly
        // or a nearby spot can retain even distant casters.
        let beyond_far = || {
            let plane = clip.row(2) - clip.row(3);
            let extent = plane.truncate().abs().dot(world_extent) + round.z + round.w;
            center.z - center.w > extent
        };
        let max_w = center.w + radius.w;
        let visible = center.x.abs() - radius.x <= max_w
            && center.y.abs() - radius.y <= max_w
            && center.z + radius.z >= 0.
            && (center.z <= center.w || !beyond_far());
        let Some([width, height]) = size else {
            return Ok((visible, FULL));
        };
        if center.w <= radius.w {
            return Ok((visible, FULL));
        }
        // For NDC x in [-1,1], |w x - X| <= |dX| + |dw|. Include raster
        // rounding on both edges. This rectangle is only used for batching.
        let xy = center.xy();
        let screen_extent = radius.xy() + radius.w;
        let pad = Vec2::new(4. / width as f32, 4. / height as f32);
        Ok((
            visible,
            [
                ((xy - screen_extent) / center.w - pad).clamp(Vec2::NEG_ONE, Vec2::ONE),
                ((xy + screen_extent) / center.w + pad).clamp(Vec2::NEG_ONE, Vec2::ONE),
            ],
        ))
    }
}

#[test]
fn clipping_preserves_intersections_with_the_eye_and_near_plane() {
    use glam::camera::rh::proj::directx::perspective;
    let budgets = Budgets::new(0);
    let box_mesh = Footprint {
        bounds: [[-0.5; 3], [0.5; 3]],
        geometry: Rc::new(GeometryBounds {
            vertices: 8,
            vertex_alpha: false,
            joints: vec![],
            _charge: budgets
                .reserve(Pool::Resident, size_of::<GeometryBounds>())
                .unwrap(),
        }),
    };
    let clip = perspective(std::f32::consts::FRAC_PI_2, 1., 0.25, 10.);
    let visible = |p| {
        box_mesh
            .project(clip, p, Mat3::IDENTITY, &[], None)
            .unwrap()
            .0
    };
    assert!(visible(Vec3::ZERO)); // crosses the eye
    assert!(visible(Vec3::Z * 0.25)); // touches near
    assert!(!visible(Vec3::Z * 0.26));
    assert!(!visible(Vec3::Z));
    assert!(visible(Vec3::NEG_Z * 10.5));
    assert!(!visible(Vec3::NEG_Z * 11.));
    for side in [Vec3::X, -Vec3::X, Vec3::Y, -Vec3::Y] {
        assert!(visible(3. * side - 2. * Vec3::Z));
        assert!(!visible(3.1 * side - 2. * Vec3::Z));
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
        geometry: Rc::new(GeometryBounds {
            vertices: 3,
            vertex_alpha: false,
            joints: vec![Joint {
                lo: DVec3::new(-1., -1., 0.),
                hi: DVec3::new(1., 1., 0.),
            }],
            _charge: budgets
                .reserve(
                    Pool::Resident,
                    size_of::<GeometryBounds>() + size_of::<Joint>(),
                )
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
fn ordering_bounds_include_geometry_far_from_its_pivot() {
    let size = [1920, 1080];
    let faces = (0..32).map(|i| {
        let p = Vec3::new(
            18. + (i % 8) as f32 * 0.2,
            (i / 8) as f32 * 0.3,
            i as f32 * 0.025,
        );
        [p, p + Vec3::X * 0.08, p + Vec3::Y * 0.1 + Vec3::Z * 0.02]
    });
    let budgets = Budgets::new(0);
    let rigid = Footprint {
        bounds: [[18., 0., 0.], [19.5, 1., 0.8]],
        geometry: Rc::new(GeometryBounds {
            vertices: 96,
            vertex_alpha: false,
            joints: vec![],
            _charge: budgets
                .reserve(Pool::Resident, size_of::<GeometryBounds>())
                .unwrap(),
        }),
    };
    let basis = Mat3::from_cols(-Vec3::X, Vec3::new(0.1, 1., 0.), Vec3::new(0., 0.1, 0.5));
    let offset = Vec3::new(18.75, -0.5, 0.25);
    for depth in [0., 0.8] {
        let mut clip = Mat4::IDENTITY;
        clip.z_axis.w = depth;
        let (visible, [lo, hi]) = rigid.project(clip, offset, basis, &[], Some(size)).unwrap();
        assert!(visible);
        for point in faces.clone().flatten() {
            let v = clip * (basis * point + offset).extend(1.);
            let p = v.xy() / v.w;
            assert!(lo.cmple(p).all() && p.cmple(hi).all());
        }
    }

    // Crossing the eye cannot justify reordering.
    let mut eye = Mat4::IDENTITY;
    eye.z_axis.w = 1.;
    eye.w_axis.w = -0.5;
    assert_eq!(
        rigid
            .project(eye, offset, basis, &[], Some(size))
            .unwrap()
            .1,
        FULL
    );
}
