//! Matching circles/spheres. Both Parry crates use B relative to A.
use super::{BoxRay, Hit, INVALID, Result};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Op {
    Overlap,
    Contact,
    Sweep,
}

#[derive(Clone, Copy)]
pub(super) struct Ball {
    pub center: [f32; 3],
    pub radius: f32,
}

impl Ball {
    pub(super) fn ray(self, ray: &BoxRay, limit: f32, normal: bool) -> Option<(f32, [f32; 3])> {
        macro_rules! cast {
            ($backend:ident, $ray:expr, $($i:literal),+) => {{
                use $backend::{math::Vector, query::RayCast, shape::Ball};
                let local = $ray.translate_by(-Vector::new($(self.center[$i]),+));
                let t = Ball::new(self.radius).cast_local_ray(&local, limit, true)?;
                // A solid start has no entry face. Even an outside hit can
                // round to the centre, where a unit normal is undefined.
                let mut face = [0.0; 3];
                if normal && t > 0.0 && let Some(n) = local.point_at(t).try_normalize() {
                    $(face[$i] = n[$i];)+
                }
                Some((t, face))
            }};
        }
        match ray {
            BoxRay::D2(r) => cast!(parry2d, r, 0, 1),
            BoxRay::D3(r) => cast!(parry3d, r, 0, 1, 2),
        }
    }
}

pub(super) fn hit(
    dim: usize,
    op: Op,
    a: Ball,
    motion: [f32; 3],
    b: Ball,
    mut hit: Hit,
) -> Result<Option<Hit>> {
    macro_rules! pair {
        ($backend:ident, $($i:literal),+) => {{
            use $backend::{math::{Pose, Vector}, query::{details, ShapeCastOptions}, shape::Ball};
            let origin = Vector::new($(a.center[$i]),+);
            let target = Vector::new($(b.center[$i]),+);
            let delta = target - origin;
            let pose = Pose::translation($(delta[$i]),+);
            let first = Ball::new(a.radius);
            let second = Ball::new(b.radius);
            let (normal, wa, wb) = if details::intersection_test_ball_ball(delta, &first, &second) {
                if op == Op::Overlap {
                    return Ok(Some(hit));
                }
                // Contact uses strict < (unit balls two metres apart give None).
                // Request geometry only AFTER the inclusive intersection test.
                // A penetrating cast itself would scale the normal by separation.
                let c = details::contact_ball_ball(&pose, &first, &second, 1.0).ok_or(INVALID)?;
                if op == Op::Contact {
                    hit.metric = (-c.dist).max(0.0) + 0.0;
                }
                // At zero squared distance Parry substitutes an arbitrary X axis.
                let normal = if delta.length_squared() == 0.0 { Vector::ZERO } else { c.normal1 };
                (normal, origin + c.point1, target + c.point2)
            } else {
                if op != Op::Sweep || motion == [0.0; 3] {
                    return Ok(None);
                }
                let v = Vector::new($(motion[$i]),+);
                let Some(c) = details::cast_shapes_ball_ball(
                    &pose, -v, &first, &second, ShapeCastOptions::with_max_time_of_impact(1.0),
                ) else { return Ok(None) };
                hit.metric = c.time_of_impact + 0.0;
                if !(0.0..=1.0).contains(&hit.metric) {
                    return Err(INVALID);
                }
                (c.normal1, origin + v * hit.metric + c.witness1, target + c.witness2)
            };
            hit.contact([normal, wa, wb].map(|v| v.to_array()));
        }};
    }
    if dim == 2 {
        pair!(parry2d, 0, 1);
    } else {
        pair!(parry3d, 0, 1, 2);
    }
    Ok(Some(hit))
}
