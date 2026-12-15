//! Binary32 Parry geometry, with exact closed-boundary predicates.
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

// A nonzero admitted component is a signed 24-bit integer times
// 2^(biased exponent - 1) in units of 2^-149. Accumulate products BEFORE
// subtracting centres or adding radii: even f64 can lose the entire gap.
// At most 16 terms, each < 2^(48+59); shifts are 0..=292.
fn add_product(bins: &mut [i128; 6], x: f32, y: f32) {
    if x == 0.0 || y == 0.0 {
        return;
    }
    let parts = |x: f32| {
        let bits = x.to_bits();
        let m = i128::from((bits & 0x7fffff) | 0x800000);
        (if x < 0.0 { -m } else { m }, ((bits >> 23) & 255) - 1)
    };
    let (a, i) = parts(x);
    let (b, j) = parts(y);
    bins[((i + j) / 60) as usize] += (a * b) << ((i + j) % 60);
}

// Balanced radix 2^60: lower digits cannot cancel the leading digit when
// converted to f64. Six digits cover squared quantities (< 2^343 in units
// of 2^-298), twelve cover the discriminant. No heap or adaptive retries.
fn balance<const N: usize>(bins: [i128; N]) -> [i64; N] {
    let mut carry = 0;
    let digits = bins.map(|bin| {
        let sum = bin + carry;
        carry = (sum + (1 << 59)) >> 60;
        (sum - (carry << 60)) as i64
    });
    debug_assert_eq!(carry, 0);
    digits
}

fn value(digits: &[i64]) -> f64 {
    digits
        .iter()
        .rev()
        .fold(0.0, |n, &d| n * (1_u64 << 60) as f64 + d as f64)
}

// At entry d-tv = (v × (d × v) + v√D)/s, d=B-A. Form each minor
// exactly before conversion. For an accepted hit |d × v| and √D are
// both <= r|v|, so each term after division is bounded by r, not travel.
// The minors, √D and s share the same 2^-298 scale, which cancels.
fn projected(a: [f32; 3], b: [f32; 3], v: [f32; 3], along: f64, speed2: f64) -> [f64; 3] {
    let velocity = v.map(f64::from);
    let mut offset = velocity.map(|x| x * along);
    for (i, j) in [(0, 1), (0, 2), (1, 2)] {
        let mut minor = [0; 6];
        add_product(&mut minor, b[i], v[j]);
        add_product(&mut minor, -a[i], v[j]);
        add_product(&mut minor, -b[j], v[i]);
        add_product(&mut minor, a[j], v[i]);
        let area = value(&balance(minor));
        offset[i] += velocity[j] * area;
        offset[j] -= velocity[i] * area;
    }
    offset.map(|x| x / speed2)
}

struct Entry {
    gap: f64,
    t: f64,
    at: [f64; 3],
    // Centre of the smaller ball at contact, independent of rounded travel.
    anchor: [f64; 3],
}

// Solve |B-A-tv|²-r² = gap - 2pt + st² on the closed segment.
fn entry(a: Ball, b: Ball, v: [f32; 3]) -> Option<Entry> {
    let mut gap = [0; 6];
    for (x, y) in a.center.into_iter().zip(b.center) {
        for u in [y, -x] {
            add_product(&mut gap, u, y);
            add_product(&mut gap, u, -x);
        }
    }
    for r in [a.radius, b.radius] {
        add_product(&mut gap, -r, a.radius);
        add_product(&mut gap, -r, b.radius);
    }
    let g = balance(gap);
    let gap = value(&g);
    let metres2 = gap * 2_f64.powi(-298);
    if gap <= 0.0 {
        let delta = from_fn(|i| f64::from(b.center[i]) - f64::from(a.center[i]));
        let smaller = if a.radius < b.radius { a } else { b };
        return Some(Entry {
            gap: metres2,
            t: 0.0,
            at: delta,
            anchor: smaller.center.map(f64::from),
        });
    }
    if v == [0.0; 3] {
        return None;
    }
    let mut p = [0; 6];
    let mut s = [0; 6];
    for (i, speed) in v.into_iter().enumerate() {
        add_product(&mut p, b.center[i], speed);
        add_product(&mut p, -a.center[i], speed);
        add_product(&mut s, speed, speed);
    }
    let p = balance(p);
    let s = balance(s);
    let approach = value(&p);
    if approach <= 0.0 {
        return None;
    }
    let residual = |i: usize| i128::from(p[i] - s[i]);
    let mut endpoint = false;
    if value(&balance::<6>(from_fn(residual))) >= 0.0 {
        let end = value(&balance::<6>(from_fn(|i| {
            i128::from(g[i] - p[i]) - residual(i)
        })));
        if end > 0.0 {
            return None;
        }
        endpoint = end == 0.0;
    }
    // p² - sg. At most twelve products of balanced digits per bin, each
    // <= 2^118. The common quadratic scale cancels in the first root.
    let mut disc = [0; 12];
    for i in 0..6 {
        for j in 0..6 {
            disc[i + j] +=
                i128::from(p[i]) * i128::from(p[j]) - i128::from(s[i]) * i128::from(g[j]);
        }
    }
    let discriminant = value(&balance(disc));
    if discriminant < 0.0 {
        return None;
    }
    let chord = discriminant.sqrt();
    let t = if endpoint {
        1.0
    } else {
        gap / (approach + chord)
    };
    let speed2 = value(&s);
    let anchor = if a.radius < b.radius {
        // A(t) retains A's perpendicular component. Its dot with v is
        // q-√D, q=B·v. Rationalize before conversion when q is positive:
        // q²-D can be tiny even when both terms are large. Reuse the
        // discriminant bins (at most 18 products <= 2^118 per bin).
        let mut q = [0; 6];
        for (x, y) in b.center.into_iter().zip(v) {
            add_product(&mut q, x, y);
        }
        let q = balance(q);
        let projection = value(&q);
        let along = if projection > 0.0 {
            for i in 0..6 {
                for j in 0..6 {
                    disc[i + j] -= i128::from(q[i]) * i128::from(q[j]);
                }
            }
            -value(&balance(disc)) / (projection + chord)
        } else {
            projection - chord
        };
        projected([0.0; 3], a.center, v, along, speed2)
    } else {
        b.center.map(f64::from)
    };
    let at = projected(a.center, b.center, v, chord, speed2);
    Some(Entry {
        gap: metres2,
        t,
        at,
        anchor,
    })
}

pub(super) fn hit(
    dim: usize,
    op: Op,
    a: Ball,
    motion: [f32; 3],
    b: Ball,
    id: u32,
) -> Result<Option<Hit>> {
    let Some(Entry { gap, t, at, anchor }) = entry(a, b, motion) else {
        return Ok(None);
    };
    let radius = f64::from(a.radius) + f64::from(b.radius);
    let distance2 = dot(at, at);
    let moving = gap > 0.0;
    let length = if moving { radius } else { distance2.sqrt() };
    let depth = if moving {
        0.0
    } else {
        -gap / (radius + length)
    };
    let mut result = Hit {
        id,
        ..Hit::default()
    };
    if moving {
        result.metric = t as f32;
        if !result.metric.is_normal() || t > 1.0 {
            return Err(INVALID);
        }
    } else if op == Op::Contact {
        result.metric = depth as f32 + 0.0;
        if gap < 0.0 && !result.metric.is_normal() {
            return Err(INVALID);
        }
    }
    if op == Op::Overlap || (!moving && distance2 == 0.0) {
        return Ok(Some(result));
    }

    // A moving hit is at touch. Scale tiny pairs uniformly so Parry can
    // square the separation without underflow, even at minimum radius.
    let scale = if moving && radius < 2_f64.powi(-60) {
        2_f32.powi(80)
    } else {
        1.0
    };
    // Parry supplies the normal at the accepted pose for both initial and
    // moving contacts. Prediction only bypasses its strict < at tangency.
    macro_rules! pair {
        ($backend:ident, $($i:literal),+) => {{
            use $backend::{math::Pose, query::details, shape::Ball};
            let pos = Pose::translation($((at[$i] * f64::from(scale)) as f32),+);
            let first = Ball::new(a.radius * scale);
            let second = Ball::new(b.radius * scale);
            let contact = details::contact_ball_ball(&pos, &first, &second, radius as f32 * scale).ok_or(INVALID)?;
            let mut normal = [0.0; 3];
            normal[..dim].copy_from_slice(&contact.normal1.to_array());
            normal
        }};
    }
    let normal = if dim == 2 {
        pair!(parry2d, 0, 1)
    } else {
        pair!(parry3d, 0, 1, 2)
    };
    let n = normal.map(f64::from);

    // Refuse ill-conditioned binary32 geometry, including an arbitrary axis
    // from an underflowed separation, rather than publishing a false normal.
    let mut geometry = [normal, [0.0; 3], [0.0; 3]];
    for i in 0..dim {
        let direction = at[i] / length;
        if (direction - n[i]).abs() > 0.00001 {
            return Err(INVALID);
        }
        // The smaller surface point and signed penetration determine both
        // witnesses. Never translate a rounded binary32 local offset.
        let (wa, wb) = if gap == 0.0 {
            // Both weighted products are exact in binary64, including
            // when they cancel at a translated tangent.
            let point = (f64::from(a.center[i]) * f64::from(b.radius)
                + f64::from(b.center[i]) * f64::from(a.radius))
                / radius;
            (point, point)
        } else if a.radius < b.radius {
            let point = anchor[i] + f64::from(a.radius) * direction;
            (point, point - depth * direction)
        } else {
            let point = anchor[i] - f64::from(b.radius) * direction;
            (point + depth * direction, point)
        };
        geometry[1][i] = wa as f32;
        geometry[2][i] = wb as f32;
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
