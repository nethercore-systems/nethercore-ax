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
    let mut result = Hit {
        id,
        ..Hit::default()
    };
    let mut t = 0.0;
    if moving {
        if op != Op::Sweep || motion == [0.0; 3] {
            return Ok(None);
        }
        let speed2 = dot(velocity, velocity);
        let approach = dot(delta, velocity);
        if approach <= 0.0 {
            return Ok(None);
        }
        if approach >= speed2 {
            let end = from_fn(|i| delta[i] - velocity[i]);
            if dot(end, end) > radius * radius {
                return Ok(None);
            }
        }
        // Compare before dividing: rounding a projected point can lose an
        // exact tangent. The cross product avoids subtracting two large
        // longitudinal terms for a long sweep past a small ball.
        let area = |i: usize, j: usize| delta[i] * velocity[j] - delta[j] * velocity[i];
        let cross = [area(1, 2), area(2, 0), area(0, 1)];
        let disc = speed2 * (radius * radius) - dot(cross, cross);
        if disc < 0.0 {
            return if approach >= speed2 {
                Err(INVALID)
            } else {
                Ok(None)
            };
        }
        // Rationalized first root. Parry's binary32 cast can collapse
        // distinct gaps before it even solves for time. Round only for rank
        // and publication, not for constructing the relative contact pose.
        t = (distance2 - radius * radius) / (approach + disc.sqrt());
        result.metric = t as f32;
        if !result.metric.is_normal() || result.metric > 1.0 {
            return Err(INVALID);
        }
    } else if op == Op::Contact {
        result.metric = (radius - distance2.sqrt()).max(0.0) as f32;
        if result.metric.is_subnormal() {
            return Err(INVALID);
        }
    }
    if op == Op::Overlap || distance2 == 0.0 {
        return Ok(Some(result));
    }

    let at: [f64; 3] = from_fn(|i| delta[i] - velocity[i] * t);
    // Parry supplies geometry at the accepted pose for both initial and
    // moving contacts. Prediction only bypasses its strict < at tangency.
    macro_rules! pair {
        ($backend:ident, $($i:literal),+) => {{
            use $backend::{math::Pose, query::details, shape::Ball};
            let pos = Pose::translation($(at[$i] as f32),+);
            let first = Ball::new(a.radius);
            let second = Ball::new(b.radius);
            let contact = details::contact_ball_ball(&pos, &first, &second, radius as f32).ok_or(INVALID)?;
            [contact.normal1, contact.point1, contact.point2].map(|v| {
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

    let length = if moving { radius } else { distance2.sqrt() };
    // Refuse ill-conditioned binary32 geometry, including an arbitrary axis
    // from an underflowed separation, rather than publishing a false normal.
    let mut geometry = [normal, wa, wb];
    for i in 0..dim {
        if (at[i] / length - n[i]).abs() > 0.00001 {
            return Err(INVALID);
        }
        let center = f64::from(a.center[i]) + velocity[i] * t;
        geometry[1][i] = (center + f64::from(wa[i])) as f32;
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
