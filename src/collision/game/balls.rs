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
fn product(x: f32, y: f32) -> (i128, usize) {
    if x == 0.0 || y == 0.0 {
        return (0, 0);
    }
    let parts = |x: f32| {
        let bits = x.to_bits();
        let m = i128::from((bits & 0x7fffff) | 0x800000);
        (if x < 0.0 { -m } else { m }, ((bits >> 23) & 255) - 1)
    };
    let (a, i) = parts(x);
    let (b, j) = parts(y);
    (a * b, (i + j) as usize)
}

fn add_product(bins: &mut [i128; 6], x: f32, y: f32) {
    let (m, shift) = product(x, y);
    bins[shift / 60] += m << (shift % 60);
}

// Balanced radix 2^60: lower digits cannot cancel the leading digit when
// converted to f64. Six digits cover squared quantities (< 2^343 in units
// of 2^-298), twelve cover the discriminant. No heap or adaptive retries.
fn normalize(bins: &mut [i128]) {
    let mut carry = 0;
    for bin in bins {
        let sum = *bin + carry;
        carry = (sum + (1 << 59)) >> 60;
        *bin = sum - (carry << 60);
    }
    debug_assert_eq!(carry, 0);
}

fn balance<const N: usize>(mut bins: [i128; N]) -> [i64; N] {
    normalize(&mut bins);
    bins.map(|x| x as i64)
}

fn value<T: Copy + Into<i128>>(digits: &[T]) -> f64 {
    digits
        .iter()
        .rev()
        .fold(0.0, |n, &d| n * (1_u64 << 60) as f64 + d.into() as f64)
}

// Split before shifting: a coefficient digit times two significands can
// already occupy 107 bits. Each half contributes at most 119 bits.
fn shifted(bins: &mut [i128], m: i128, shift: usize) {
    let (i, k) = (shift / 60, shift % 60);
    bins[i] += (m & ((1 << 60) - 1)) << k;
    bins[i + 1] += (m >> 60) << k;
}

fn reduced(bins: &mut [i128]) -> f64 {
    normalize(bins);
    value(bins)
}

// Retain p-√D as digits, not a rounded projection. Each new chunk uses
// the exact residual D-root². Padding small D by six radix places makes
// all four 45-bit chunks integral, even for the smallest nonzero D.
fn travel(mut disc: [i128; 12], p: [i64; 6], chord: f64) -> ([i64; 9], usize) {
    let pad = if chord > 0.0 && chord < 2_f64.powi(179) {
        3
    } else {
        0
    };
    if pad != 0 {
        disc.copy_within(..6, 6);
        disc[..6].fill(0);
    }
    let root = chord * 2_f64.powi(60 * pad as i32);
    let bits = ((root.to_bits() >> 52) as usize).saturating_sub(1022);
    let mut chunks = [0_i64; 4];
    let mut correction = root;
    for i in 0..4 {
        let shift = bits.saturating_sub(45 * (i + 1));
        let x = (correction / 2_f64.powi(shift as i32)).round() as i64;
        chunks[i] = x;
        if correction == 0.0 {
            break;
        }
        if i < 3 {
            for (j, &y) in chunks[..=i].iter().enumerate() {
                let term = -i128::from(x) * i128::from(y);
                shifted(
                    &mut disc,
                    if i == j { term } else { 2 * term },
                    shift + bits - 45 * (j + 1),
                );
            }
            correction = reduced(&mut disc) / (2.0 * root);
        }
    }
    let mut bins = [0; 9];
    for (i, x) in p.into_iter().enumerate() {
        bins[i + pad] = i128::from(x);
    }
    for (i, x) in chunks.into_iter().enumerate() {
        shifted(&mut bins, -i128::from(x), bits.saturating_sub(45 * (i + 1)));
    }
    (balance(bins), pad)
}

// Evaluate (x*y + z*w + t*v*k) before narrowing any component.
fn component(s: &[i64; 6], time: &[i64; 9], pad: usize, factors: [(f32, f32); 3]) -> f64 {
    let mut bins = [0; 15];
    for (i, (x, y)) in factors.into_iter().enumerate() {
        let (m, shift) = product(x, y);
        if m == 0 {
            continue;
        }
        let (digits, start): (&[i64], _) = if i == 2 { (time, 0) } else { (s, pad) };
        for (j, &d) in digits.iter().enumerate() {
            if d != 0 {
                shifted(&mut bins, i128::from(d) * m, shift + 60 * (start + j));
            }
        }
    }
    reduced(&mut bins) * 2_f64.powi(-298 - 60 * pad as i32) / value(s)
}

struct Entry {
    gap: f64,
    t: f64,
    at: [f64; 3],
    point: [f64; 3],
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
        return Some(Entry {
            gap: metres2,
            t: 0.0,
            at: delta,
            point: [0.0; 3],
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
    let discriminant = reduced(&mut disc);
    if discriminant < 0.0 {
        return None;
    }
    let chord = discriminant.sqrt();
    let t = if endpoint {
        1.0
    } else {
        gap / (approach + chord)
    };
    let (time, pad) = travel(disc, p, chord);
    let radius = f64::from(a.radius) + f64::from(b.radius);
    let at = from_fn(|i| {
        component(
            &s,
            &time,
            pad,
            [(b.center[i], 1.0), (-a.center[i], 1.0), (-v[i], 1.0)],
        )
    });
    let point = from_fn(|i| {
        component(
            &s,
            &time,
            pad,
            [
                (b.center[i], a.radius),
                (a.center[i], b.radius),
                (v[i], b.radius),
            ],
        ) / radius
    });
    Some(Entry {
        gap: metres2,
        t,
        at,
        point,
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
    let Some(Entry { gap, t, at, point }) = entry(a, b, motion) else {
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
        let (wa, wb) = if moving {
            (point[i], point[i])
        } else if gap == 0.0 {
            // Both weighted products are exact in binary64, including
            // when they cancel at a translated tangent.
            let point = (f64::from(a.center[i]) * f64::from(b.radius)
                + f64::from(b.center[i]) * f64::from(a.radius))
                / radius;
            (point, point)
        } else if a.radius < b.radius {
            let point = f64::from(a.center[i]) + f64::from(a.radius) * direction;
            (point, point - depth * direction)
        } else {
            let point = f64::from(b.center[i]) - f64::from(b.radius) * direction;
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
