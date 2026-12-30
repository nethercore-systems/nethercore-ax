//! Rigid, translated bodies. No world or contacts persist between calls.
use super::{BoxRay, Budget, Hit, INVALID, Op, Result, UNSUPPORTED, balls::Ball};
use parry2d::{
    bounding_volume::{Aabb as Aabb2, BoundingVolume as _},
    math::{Pose as Pose2, Vector as Vec2},
    shape::{Capsule as Capsule2, Cuboid as Rect, Shape as Shape2, Triangle as Triangle2},
};
use parry3d::{
    bounding_volume::{Aabb as Aabb3, BoundingVolume as _},
    math::{Pose as Pose3, Rotation, Vector as Vec3},
    shape::{Capsule as Capsule3, Cuboid, Shape as Shape3, Triangle as Triangle3},
};

#[derive(Clone, Copy)]
pub(super) enum Body {
    Ball(Ball),
    Rect(Pose2, Rect),
    Box(Pose3, Cuboid),
    Capsule2(Vec2, Capsule2),
    Capsule3(Vec3, Capsule3),
    Triangle2(Triangle2),
    Triangle3(Triangle3),
}

#[derive(Clone, Copy)]
pub(super) enum BoxBounds {
    D2(Aabb2),
    D3(Aabb3),
}

impl BoxBounds {
    pub fn intersects(self, other: Self) -> bool {
        match (self, other) {
            (Self::D2(a), Self::D2(b)) => a.intersects(&b),
            (Self::D3(a), Self::D3(b)) => a.intersects(&b),
            _ => unreachable!("one dimension per scan"),
        }
    }
}

pub(super) fn pose2(center: [f32; 3], angle: f32) -> Pose2 {
    Pose2::new(Vec2::new(center[0], center[1]), angle)
}

pub(super) fn pose3(center: [f32; 3], q: [f32; 4]) -> Result<Pose3> {
    // q and -q must produce the same witnesses. Divide by the signed
    // largest component before normalizing, even for very small rotations.
    let scale = q.into_iter().fold(
        0.0_f32,
        |best, x| {
            if x.abs() > best.abs() { x } else { best }
        },
    );
    if scale == 0.0 {
        return Err(INVALID);
    }
    let r = Rotation::from_array(q.map(|x| x / scale)).normalize();
    if !r.is_finite() {
        return Err(INVALID);
    }
    let rotation = Rotation::from_array(r.to_array().map(super::flush_tiny));
    Ok(Pose3::from_parts(Vec3::from_array(center), rotation))
}

impl Body {
    // The half-axis already gives the direction in world space. Keep the
    // segment centred locally so small offsets survive a large translation.
    pub fn capsule(dim: usize, center: [f32; 3], axis: [f32; 3], radius: f32) -> Self {
        if dim == 2 {
            let v = Vec2::new(axis[0], axis[1]);
            Self::Capsule2(
                Vec2::new(center[0], center[1]),
                Capsule2::new(-v, v, radius),
            )
        } else {
            let v = Vec3::from_array(axis);
            Self::Capsule3(Vec3::from_array(center), Capsule3::new(-v, v, radius))
        }
    }

    pub fn triangle(dim: usize, [a, b, c]: [Vec3; 3]) -> Result<Self> {
        if !super::hull::noncollinear(a, b, c) {
            return Err(INVALID);
        }
        Ok(if dim == 2 {
            Self::Triangle2(Triangle2::new(a.truncate(), b.truncate(), c.truncate()))
        } else {
            Self::Triangle3(Triangle3::new(a, b, c))
        })
    }

    fn rigid2(&self) -> Option<(Pose2, &dyn Shape2)> {
        match self {
            Self::Rect(p, shape) => Some((*p, shape)),
            Self::Triangle2(t) => Some((Pose2::IDENTITY, t)),
            Self::Capsule2(c, shape) => Some((Pose2::from_translation(*c), shape)),
            _ => None,
        }
    }

    fn rigid3(&self) -> Option<(Pose3, &dyn Shape3)> {
        match self {
            Self::Box(p, shape) => Some((*p, shape)),
            Self::Triangle3(t) => Some((Pose3::IDENTITY, t)),
            Self::Capsule3(c, shape) => Some((Pose3::from_translation(*c), shape)),
            _ => None,
        }
    }

    pub fn rect(center: [f32; 3], half: [f32; 3], angle: f32) -> Self {
        Self::Rect(pose2(center, angle), Rect::new(Vec2::new(half[0], half[1])))
    }

    pub fn cuboid(center: [f32; 3], half: [f32; 3], q: [f32; 4]) -> Result<Self> {
        Ok(Self::Box(
            pose3(center, q)?,
            Cuboid::new(Vec3::from_array(half)),
        ))
    }

    pub fn bounds(dim: usize, lo: [f32; 3], hi: [f32; 3]) -> Result<Self> {
        let center = std::array::from_fn(|i| (lo[i] + hi[i]) * 0.5);
        let half = std::array::from_fn(|i| (hi[i] - lo[i]) * 0.5);
        if half[..dim].iter().any(|x| !x.is_normal()) {
            return Err(INVALID);
        }
        if dim == 2 {
            Ok(Self::rect(center, half, 0.0))
        } else {
            Ok(Self::Box(
                Pose3::from_translation(Vec3::from_array(center)),
                Cuboid::new(Vec3::from_array(half)),
            ))
        }
    }

    // Linear sweeps keep their rotation. Parry merges the two endpoint boxes.
    pub fn box_bounds(self, motion: Option<[f32; 3]>) -> Option<BoxBounds> {
        if let Some((p, shape)) = self.rigid2() {
            Some(BoxBounds::D2(match motion {
                Some([x, y, _]) => {
                    let mut end = p;
                    end.translation += Vec2::new(x, y);
                    shape.compute_swept_aabb(&p, &end)
                }
                None => shape.compute_aabb(&p),
            }))
        } else {
            let (p, shape) = self.rigid3()?;
            Some(BoxBounds::D3(match motion {
                Some(v) => {
                    let mut end = p;
                    end.translation += Vec3::from_array(v);
                    shape.compute_swept_aabb(&p, &end)
                }
                None => shape.compute_aabb(&p),
            }))
        }
    }

    pub fn ray(self, ray: &BoxRay, limit: f32, normal: bool) -> Result<Option<(f32, [f32; 3])>> {
        if let Self::Ball(b) = self {
            return Ok(b.ray(ray, limit, normal));
        }
        Ok(match ray {
            BoxRay::D2(r) => {
                let (p, b) = self.rigid2().ok_or(UNSUPPORTED)?;
                if normal {
                    b.cast_ray_and_get_normal(&p, r, limit, true).map(|h| {
                        // Parry gives a solid 2D triangle a fallback +Y on
                        // an interior start. There is no entry face there.
                        let n = if matches!(self, Self::Triangle2(_)) && h.time_of_impact == 0.0 {
                            [0.0; 3]
                        } else {
                            [h.normal.x, h.normal.y, 0.0]
                        };
                        (h.time_of_impact, n)
                    })
                } else {
                    b.cast_ray(&p, r, limit, true).map(|t| (t, [0.0; 3]))
                }
            }
            BoxRay::D3(r) => {
                let (p, b) = self.rigid3().ok_or(UNSUPPORTED)?;
                if normal {
                    b.cast_ray_and_get_normal(&p, r, limit, true)
                        .map(|h| (h.time_of_impact, h.normal.to_array()))
                } else {
                    b.cast_ray(&p, r, limit, true).map(|t| (t, [0.0; 3]))
                }
            }
        })
    }
}

pub(super) struct Scratch<'s, 'meter> {
    pub(super) manifold: parry3d::query::ContactManifold<(), ()>,
    pub budget: &'s mut Budget<'meter>,
}

impl<'s, 'meter> Scratch<'s, 'meter> {
    pub fn new(budget: &'s mut Budget<'meter>) -> Self {
        let mut manifold = parry3d::query::ContactManifold::new();
        manifold.points = budget.meter.queries.contacts.take();
        Self { manifold, budget }
    }
}

// In 3D Parry clips two four-vertex faces: at most eight contained vertices
// plus one candidate per edge pair. 2D stores two contacts inline.
const MAX_POINTS: usize = 4 + 4 + 4 * 4;
pub(super) const SCRATCH_BYTES: usize =
    MAX_POINTS * size_of::<parry3d::query::TrackedContact<()>>();

// Share the dimension-specific poses and witness conversions between
// primitive pairs and convex terrain. No state survives a pair.
macro_rules! geometry {
    ($backend:ident, $parts:ident, $rigid:ident, $gap:ident, $sweep:ident, $($i:literal),+) => {
        impl Body {
            pub(super) fn $parts<'a>(
                &'a self,
                ball: &'a mut Option<$backend::shape::Ball>,
            ) -> Result<($backend::math::Pose, &'a dyn $backend::shape::Shape)> {
                use $backend::{math::{Pose, Vector}, shape::Ball};
                match self {
                    Self::Ball(b) => Ok((Pose::from_translation(Vector::new($(b.center[$i]),+)),
                        ball.insert(Ball::new(b.radius)))),
                    _ => self.$rigid().ok_or(UNSUPPORTED),
                }
            }
        }

        pub(super) fn $gap(
            op: Op,
            a: $backend::math::Pose,
            b: $backend::math::Pose,
            relative: &$backend::math::Pose,
            points: $backend::query::ClosestPoints,
            mut hit: Hit,
        ) -> Result<Option<Hit>> {
            use $backend::query::ClosestPoints;
            match points {
                ClosestPoints::Intersecting => (),
                // No cutoff was requested. Never turn a failed calculation
                // into a missing target or a zero gap.
                ClosestPoints::Disjoint => return Err(INVALID),
                ClosestPoints::WithinMargin(pa, pb) => {
                    // Each witness is local to its shape. Measure in A's
                    // frame before rounding both positions into world space.
                    let delta = *relative * pb - pa;
                    hit.metric = delta.length();
                    if op == Op::Closest && hit.metric > 0.0 {
                        let normal = a.rotation * (delta / hit.metric);
                        hit.contact([normal, a * pa, b * pb].map(|v| v.to_array()));
                    }
                }
            }
            Ok(Some(hit))
        }

        pub(super) fn $sweep<
            A: ?Sized + $backend::shape::SupportMap,
            B: ?Sized + $backend::shape::SupportMap,
        >(
            a: $backend::math::Pose,
            relative: &$backend::math::Pose,
            first: &A,
            second: &B,
            velocity: $backend::math::Vector,
            mut hit: Hit,
        ) -> Result<Option<Hit>> {
            use $backend::query::gjk;
            let Some((t, n, pa, pb)) = gjk::directional_distance(
                relative,
                first,
                second,
                a.rotation.inverse() * -velocity,
                &mut gjk::VoronoiSimplex::new(),
            ) else {
                return Ok(None);
            };
            if !t.is_finite() || t < 0.0 {
                return Err(INVALID);
            }
            if t > 1.0 {
                return Ok(None);
            }
            hit.metric = t + 0.0;
            // At zero GJK has no witnesses. Both nonzero witnesses
            // are in A's initial frame; only A moves.
            if t == 0.0 {
                return Ok(Some(hit));
            }
            hit.contact([a.rotation * n, a * pa + velocity * t, a * pb].map(|v| v.to_array()));
            Ok(Some(hit))
        }
    };
}
geometry!(parry2d, parts2, rigid2, gap2, sweep2, 0, 1);
geometry!(parry3d, parts3, rigid3, gap3, sweep3, 0, 1, 2);

pub(super) fn hit(
    dim: usize,
    op: Op,
    source: Body,
    motion: [f32; 3],
    target: Body,
    mut hit: Hit,
    scratch: &mut Scratch,
) -> Result<Option<Hit>> {
    // Use Parry's bounded manifolds at the start and its linear GJK cast
    // for separated pairs. No heap-backed EPA or warm-started simplex.
    macro_rules! pair {
        ($backend:ident, $parts:ident, $gap:ident, $sweep:ident, $manifold:expr, $($i:literal),+) => {{
            use $backend::{math::Vector, query::{self, DefaultQueryDispatcher, PointQuery as _, QueryDispatcher as _, details}};
            let v = |p: [f32; 3]| Vector::new($(p[$i]),+);
            let (mut a_ball, mut b_ball) = (None, None);
            let (a, first) = source.$parts(&mut a_ball)?;
            let (b, second) = target.$parts(&mut b_ball)?;
            let relative = a.inv_mul(&b);
            // Keep concrete cuboids through Parry's intersection test and GJK
            // support calls. The dispatcher uses this same test for two boxes.
            let boxes = first.as_cuboid().zip(second.as_cuboid());
            let (ca, cb) = (first.as_capsule(), second.as_capsule());
            let capsules = ca.zip(cb);
            // The generic capsule/box contact dispatcher needs EPA.
            // Reject this operation for a selected pair even on a miss.
            let capsule_box = ca.is_some() && second.as_cuboid().is_some()
                || cb.is_some() && first.as_cuboid().is_some();
            let no_depth = capsule_box || second.as_triangle().is_some();
            if no_depth && op == Op::Contact {
                return Err(UNSUPPORTED);
            }
            let intersecting = if let Some((x, y)) = boxes {
                details::intersection_test_cuboid_cuboid(&relative, x, y)
            } else {
                DefaultQueryDispatcher.intersection_test(&relative, first, second)
                    .map_err(|_| UNSUPPORTED)?.intersecting
            };
            let (normal, wa, wb) = if intersecting {
                if op == Op::Overlap || op.separation() || no_depth {
                    return Ok(Some(hit));
                }
                // Reserve the manifold or contact query before entering Parry.
                scratch.budget.charge(72)?;
                let (dist, n, pa, pb) = if boxes.is_some() || capsules.is_some() {
                    let m: &mut query::ContactManifold<(), ()> = $manifold;
                    m.points.clear();
                    if let Some((x, y)) = boxes {
                        details::contact_manifold_cuboid_cuboid(&relative, x, y, 0.0, m);
                    } else if let Some((x, y)) = capsules {
                        details::contact_manifold_capsule_capsule(&relative, x, y, 0.0, m);
                    }
                    if let Some(c) = m.find_deepest_contact() {
                        (c.dist, a.rotation * m.local_n1, a * c.local_p1, b * c.local_p2)
                    } else if let Some((x, y)) = boxes {
                        // Tiny faces can clip to an empty set. Keep the proven
                        // intersection even if Parry has no single witness either.
                        let Some(c) = details::contact_cuboid_cuboid(&relative, x, y, 0.0)
                            else { return Ok(Some(hit)) };
                        (c.dist, a.rotation * c.normal1, a * c.point1, b * c.point2)
                    } else {
                        return Ok(Some(hit));
                    }
                } else {
                    let c = query::contact(&a, first, &b, second, 1.0)
                        .map_err(|_| UNSUPPORTED)?.ok_or(INVALID)?;
                    (c.dist, c.normal1, c.point1, c.point2)
                };
                if !dist.is_finite() {
                    return Err(INVALID);
                }
                if op == Op::Contact {
                    hit.metric = (-dist).max(0.0) + 0.0;
                }
                // Parry picks a fallback direction on the spine. A tiny
                // capsule's radius can be absent from the ball contact depth.
                let on_spine = match (ca, cb) {
                    (Some(x), Some(y)) => -dist >= x.radius + y.radius,
                    (Some(x), None) => x.segment.contains_point(&a, b.translation),
                    (None, Some(y)) => y.segment.contains_point(&b, a.translation),
                    _ => false,
                };
                if a.translation == b.translation || on_spine {
                    return Ok(Some(hit));
                }
                (n, pa, pb)
            } else {
                if op.separation() {
                    let points = DefaultQueryDispatcher.closest_points(&relative, first, second, f32::MAX)
                        .map_err(|_| UNSUPPORTED)?;
                    return $gap(op, a, b, &relative, points, hit);
                }
                if op != Op::Sweep || motion == [0.0; 3] {
                    return Ok(None);
                }
                if let Some((x, y)) = boxes {
                    return $sweep(a, &relative, x, y, v(motion), hit);
                }
                return $sweep(a, &relative, first.as_support_map().ok_or(UNSUPPORTED)?, second.as_support_map().ok_or(UNSUPPORTED)?, v(motion), hit);
            };
            hit.contact([normal, wa, wb].map(|v| v.to_array()));
        }};
    }
    match dim {
        2 => {
            pair!(
                parry2d,
                parts2,
                gap2,
                sweep2,
                &mut query::ContactManifold::new(),
                0,
                1
            )
        }
        _ => pair!(
            parry3d,
            parts3,
            gap3,
            sweep3,
            {
                if scratch.manifold.points.capacity() == 0 {
                    scratch.manifold.points.reserve_exact(MAX_POINTS);
                }
                &mut scratch.manifold
            },
            0,
            1,
            2
        ),
    }
    Ok(Some(hit))
}
