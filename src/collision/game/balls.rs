//! Matching circles/spheres. Both Parry crates use B relative to A.
use super::{INVALID, Result};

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

#[derive(Clone, Copy, Default)]
pub(super) struct Hit {
    pub metric: f32,
    pub id: u32,
    pub geometry: Option<[[f32; 3]; 3]>,
}

pub(super) fn hit(
    dim: usize,
    op: Op,
    a: Ball,
    motion: [f32; 3],
    b: Ball,
    id: u32,
) -> Result<Option<Hit>> {
    let mut hit = Hit {
        id,
        ..Hit::default()
    };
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
            if normal != Vector::ZERO {
                hit.geometry = Some([normal, wa, wb].map(|v| {
                    let mut xyz = [0.0; 3];
                    xyz[..dim].copy_from_slice(&v.to_array());
                    xyz.map(|x| x + 0.0)
                }));
            }
        }};
    }
    if dim == 2 {
        pair!(parry2d, 0, 1);
    } else {
        pair!(parry3d, 0, 1, 2);
    }
    if std::iter::once(&hit.metric)
        .chain(hit.geometry.iter().flatten().flatten())
        .any(|x| !x.is_finite() || x.is_subnormal())
    {
        return Err(INVALID);
    }
    Ok(Some(hit))
}
