//! Rigid, translated bodies. No world or contacts persist between calls.
use super::{BoxRay, Budget, Hit, INVALID, Op, Result, UNSUPPORTED, balls::Ball};
use parry2d::{
    math::{Pose as Pose2, Vector as Vec2},
    shape::Cuboid as Rect,
};
use parry3d::{
    math::{Pose as Pose3, Rotation, Vector as Vec3},
    shape::Cuboid,
};

#[derive(Clone, Copy)]
pub(super) enum Body {
    Ball(Ball),
    Rect(Pose2, Rect),
    Box(Pose3, Cuboid),
}

impl Body {
    pub fn rect(center: [f32; 3], half: [f32; 3], angle: f32) -> Self {
        Self::Rect(
            Pose2::new(Vec2::new(center[0], center[1]), angle),
            Rect::new(Vec2::new(half[0], half[1])),
        )
    }

    pub fn cuboid(center: [f32; 3], half: [f32; 3], q: [f32; 4]) -> Result<Self> {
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
        let r = Rotation::from_array(q.map(|x| x / scale + 0.0)).normalize();
        if q.into_iter()
            .zip(r.to_array())
            .any(|(x, u)| x != 0.0 && !u.is_normal())
        {
            return Err(INVALID);
        }
        Ok(Self::Box(
            Pose3::from_parts(Vec3::from_array(center), r),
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
            Self::cuboid(center, half, Rotation::IDENTITY.to_array())
        }
    }

    pub fn ray(self, ray: &BoxRay, limit: f32) -> Result<Option<(f32, [f32; 3])>> {
        use parry2d::query::RayCast as _;
        use parry3d::query::RayCast as _;
        match (self, ray) {
            (Self::Rect(p, b), BoxRay::D2(r)) => Ok(b
                .cast_ray_and_get_normal(&p, r, limit, true)
                .map(|h| (h.time_of_impact, [h.normal.x, h.normal.y, 0.0]))),
            (Self::Box(p, b), BoxRay::D3(r)) => Ok(b
                .cast_ray_and_get_normal(&p, r, limit, true)
                .map(|h| (h.time_of_impact, h.normal.to_array()))),
            _ => Err(UNSUPPORTED),
        }
    }
}

pub(super) struct Scratch<'s, 'meter> {
    manifold: parry3d::query::ContactManifold<(), ()>,
    // Single requests already paid for the worst case. A grouped sweep
    // charges the extra contact work only for an initial intersection.
    group: Option<&'s mut Budget<'meter>>,
}

impl<'s, 'meter> Scratch<'s, 'meter> {
    pub fn new(group: Option<&'s mut Budget<'meter>>) -> Self {
        Self {
            manifold: parry3d::query::ContactManifold::new(),
            group,
        }
    }

    pub fn charge_group(&mut self, units: u32) -> Result<()> {
        if let Some(budget) = &mut self.group {
            budget.charge(units)?;
        }
        Ok(())
    }
}

// In 3D Parry clips two four-vertex faces: at most eight contained vertices
// plus one candidate per edge pair. 2D stores two contacts inline.
const MAX_POINTS: usize = 4 + 4 + 4 * 4;
pub(super) const SCRATCH_BYTES: usize =
    MAX_POINTS * size_of::<parry3d::query::TrackedContact<()>>();

pub(super) fn hit(
    op: Op,
    source: Body,
    motion: [f32; 3],
    target: Body,
    mut hit: Hit,
    scratch: &mut Scratch,
) -> Result<Option<Hit>> {
    // The dispatcher uses heap-backed EPA for intersecting cuboids. Use
    // Parry's bounded box manifold at the start and its linear GJK cast for
    // separated pairs. Neither the contact set nor the simplex is warm-started.
    macro_rules! pair {
        ($backend:ident, $kind:ident, $manifold:expr, $($i:literal),+) => {{
            use $backend::{math::{Pose, Vector}, query::{self, details, gjk}, shape::{Ball, Shape}};
            let v = |p: [f32; 3]| Vector::new($(p[$i]),+);
            fn parts<'a>(body: &'a Body, ball: &'a mut Option<Ball>) -> Result<(Pose, &'a dyn Shape)> {
                match body {
                    Body::$kind(p, shape) => Ok((*p, shape)),
                    Body::Ball(b) => Ok((Pose::from_translation(Vector::new($(b.center[$i]),+)),
                        ball.insert(Ball::new(b.radius)))),
                    _ => Err(UNSUPPORTED),
                }
            }
            let (mut a_ball, mut b_ball) = (None, None);
            let (a, first) = parts(&source, &mut a_ball)?;
            let (b, second) = parts(&target, &mut b_ball)?;
            let relative = a.inv_mul(&b);
            let (normal, wa, wb) = if query::intersection_test(&a, first, &b, second)
                .map_err(|_| UNSUPPORTED)?.intersecting {
                if op == Op::Overlap {
                    return Ok(Some(hit));
                }
                scratch.charge_group(64)?;
                let (dist, n, pa, pb) = if let (Some(x), Some(y)) = (first.as_cuboid(), second.as_cuboid()) {
                    let m: &mut query::ContactManifold<(), ()> = $manifold;
                    m.points.clear();
                    details::contact_manifold_cuboid_cuboid(&relative, x, y, 0.0, m);
                    if let Some(c) = m.find_deepest_contact() {
                        (c.dist, a.rotation * m.local_n1, a * c.local_p1, b * c.local_p2)
                    } else {
                        // Tiny faces can clip to an empty set. Keep the proven
                        // intersection even if Parry has no single witness either.
                        let Some(c) = details::contact_cuboid_cuboid(&relative, x, y, 0.0)
                            else { return Ok(Some(hit)) };
                        (c.dist, a.rotation * c.normal1, a * c.point1, b * c.point2)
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
                if a.translation == b.translation {
                    return Ok(Some(hit));
                }
                (n, pa, pb)
            } else {
                if op != Op::Sweep || motion == [0.0; 3] {
                    return Ok(None);
                }
                let velocity = v(motion);
                let Some((t, n, pa, pb)) = gjk::directional_distance(
                    &relative,
                    first.as_support_map().ok_or(UNSUPPORTED)?,
                    second.as_support_map().ok_or(UNSUPPORTED)?,
                    a.rotation.inverse() * -velocity,
                    &mut gjk::VoronoiSimplex::new(),
                ) else {return Ok(None)};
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
                (a.rotation * n, a * pa + velocity * t, a * pb)
            };
            hit.contact([normal, wa, wb].map(|v| v.to_array()));
        }};
    }
    match (source, target) {
        (Body::Ball(_), Body::Ball(_)) => return Err(UNSUPPORTED),
        (Body::Rect(..), _) | (_, Body::Rect(..)) => {
            pair!(parry2d, Rect, &mut query::ContactManifold::new(), 0, 1)
        }
        _ => pair!(
            parry3d,
            Box,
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
