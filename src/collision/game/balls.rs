//! Binary32 Parry geometry, with a single widened closed-boundary test.
use super::{INVALID, Result};
use std::array::from_fn;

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

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(super) fn hit(
    dim: usize,
    op: Op,
    a: Ball,
    motion: [f32; 3],
    b: Ball,
    id: u32,
) -> Result<Option<Hit>> {
    let delta = from_fn(|i| f64::from(b.center[i]) - f64::from(a.center[i]));
    let radius = f64::from(a.radius) + f64::from(b.radius);
    let distance2 = dot(delta, delta);
    let moving = distance2 > radius * radius;
    let velocity = motion.map(f64::from);
    if moving {
        if op != Op::Sweep || motion == [0.0; 3] {
            return Ok(None);
        }
        // A short or grazing miss can round to a Parry hit (even at t=0).
        let t = (dot(delta, velocity) / dot(velocity, velocity)).clamp(0.0, 1.0);
        let closest = from_fn(|i| delta[i] - velocity[i] * t);
        if dot(closest, closest) > radius * radius {
            return Ok(None);
        }
    }
    let mut result = Hit {
        id,
        ..Hit::default()
    };
    if op == Op::Contact {
        result.metric = (radius - distance2.sqrt()).max(0.0) as f32;
        if result.metric.is_subnormal() {
            return Err(INVALID);
        }
    }
    if op == Op::Overlap || distance2 == 0.0 {
        return Ok(Some(result));
    }

    // The two pinned crates differ only in vector width here. Parry wants B
    // relative to A, including velocity; its witnesses are local to each ball.
    macro_rules! pair {
        ($backend:ident, $($i:literal),+) => {{
            use $backend::{math::{Pose, Vector}, query::details, shape::Ball};
            let pos = Pose::translation($(delta[$i] as f32),+);
            let first = Ball::new(a.radius);
            let second = Ball::new(b.radius);
            let (normal, wa, wb) = if moving {
                let cast = details::cast_shapes_ball_ball(
                    &pos, Vector::new($(-motion[$i]),+), &first, &second, Default::default(),
                ).ok_or(INVALID)?;
                let t = cast.time_of_impact;
                if !t.is_normal() || t <= 0.0 || t > 1.0 + 8.0 * f32::EPSILON {
                    return Err(INVALID);
                }
                result.metric = t.min(1.0);
                (cast.normal1, cast.witness1, cast.witness2)
            } else {
                // Parry uses strict <. Prediction only obtains geometry after
                // the inclusive test above; it never expands the hit set.
                let contact = details::contact_ball_ball(&pos, &first, &second, radius as f32).ok_or(INVALID)?;
                (contact.normal1, contact.point1, contact.point2)
            };
            [normal, wa, wb].map(|v| {
                let mut point = [0.0; 3];
                point[..dim].copy_from_slice(&v.to_array());
                point
            })
        }};
    }
    let [normal, wa, wb] = if dim == 2 {
        pair!(parry2d, 0, 1)
    } else {
        pair!(parry3d, 0, 1, 2)
    };
    let n = normal.map(f64::from);
    let t = if moving {
        f64::from(result.metric)
    } else {
        0.0
    };
    let length = if moving { radius } else { distance2.sqrt() };
    // Refuse ill-conditioned binary32 geometry, including an arbitrary axis
    // from an underflowed separation, rather than publishing a false normal.
    let mut geometry = [normal, wa, wb];
    for i in 0..dim {
        let offset = velocity[i] * t;
        if ((delta[i] - offset) / length - n[i]).abs() > 0.00001 {
            return Err(INVALID);
        }
        geometry[1][i] = (f64::from(a.center[i]) + offset + f64::from(wa[i])) as f32;
        geometry[2][i] += b.center[i];
    }
    if (dot(n, n) - 1.0).abs() > 0.00001
        || geometry
            .iter()
            .flatten()
            .any(|&v| !v.is_finite() || v.is_subnormal())
    {
        return Err(INVALID);
    }
    result.geometry = Some(geometry.map(|v| v.map(|x| x + 0.0)));
    Ok(Some(result))
}
