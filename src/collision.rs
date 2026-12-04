//! Headless analytic reference queries, not a qualified game backend.

/// Test a sphere against an axis-aligned box in metres. Touching counts.
/// Inputs are binary32, bounded to +/- 2^20, with signed zero treated as zero
/// and subnormals rejected. The reference computes squared distance in f64.
/// Both the radius and every box extent must be positive.
pub fn sphere_box_overlap(
    center: [f32; 3],
    radius: f32,
    lower: [f32; 3],
    upper: [f32; 3],
) -> Result<bool, &'static str> {
    let valid = |x: f32| x.abs() <= 1_048_576.0 && !x.is_subnormal();
    if !valid(radius) || radius <= 0.0 {
        return Err("invalid sphere radius");
    }
    let mut squared = 0.0;
    for ((c, lo), hi) in center.into_iter().zip(lower).zip(upper) {
        if !valid(c) || !valid(lo) || !valid(hi) || lo >= hi {
            return Err("invalid collision geometry");
        }
        let d = f64::from(c) - f64::from(c.clamp(lo, hi));
        squared += d * d;
    }
    let radius = f64::from(radius);
    Ok(squared <= radius * radius)
}

fn valid(x: f32) -> bool {
    x.abs() <= 1_048_576.0 && !x.is_subnormal()
}

fn valid_ray(origin: [f32; 3], direction: [f32; 3], limit: f32) -> bool {
    direction != [0.0; 3]
        && limit >= 0.0
        && valid(limit)
        && origin.into_iter().chain(direction).all(valid)
}

/// Distance in metres to a solid box, using the overlap input domain.
/// The reference uses f64 arithmetic and output. Bounds are inclusive;
/// starts inside return +0. No normal is computed.
pub fn ray_box_distance(
    origin: [f32; 3],
    direction: [f32; 3],
    max_distance: f32,
    lower: [f32; 3],
    upper: [f32; 3],
) -> Result<Option<f64>, &'static str> {
    if !valid_ray(origin, direction, max_distance) {
        return Err("invalid ray");
    }
    if lower
        .into_iter()
        .zip(upper)
        .any(|(lo, hi)| !valid(lo) || !valid(hi) || lo >= hi)
    {
        return Err("invalid collision geometry");
    }
    let [x, y, z] = direction.map(f64::from);
    let length = (x * x + y * y + z * z).sqrt();
    let mut enter = 0.0_f64;
    let mut exit = f64::INFINITY;
    for (i, d) in [x, y, z].into_iter().enumerate() {
        let [o, lo, hi] = [origin[i], lower[i], upper[i]].map(f64::from);
        if d == 0.0 {
            if o < lo || o > hi {
                return Ok(None);
            }
            continue;
        }
        // Compare ray parameters before rounding the hit to metres.
        let a = (lo - o) / d;
        let b = (hi - o) / d;
        enter = enter.max(a.min(b));
        exit = exit.min(a.max(b));
        if enter > exit {
            return Ok(None);
        }
    }
    let distance = enter * length + 0.0;
    let limit = f64::from(max_distance) + 0.0;
    // Allow f64 roundoff in the distance conversion at the inclusive cap.
    // This is a relative bound, not a world-space margin; a zero cap stays exact.
    if distance - limit > limit * (4.0 * f64::EPSILON) {
        return Ok(None);
    }
    Ok(Some(distance.min(limit)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::{HostVm, Profile};
    use mlua::{Error, Result};

    #[test]
    fn scaled_ray_hits_at_inclusive_distance_cap() {
        let lower = [5.0, 0.0, -1.0];
        let upper = [6.0, 13.0, 1.0];
        let cap = 13.0_f32;
        let short = f32::from_bits(cap.to_bits() - 1);
        for direction in [[5.0, 12.0, 0.0], [455.0, 1092.0, 0.0]] {
            assert_eq!(
                ray_box_distance([0.0; 3], direction, cap, lower, upper),
                Ok(Some(f64::from(cap)))
            );
            assert_eq!(
                ray_box_distance([0.0; 3], direction, short, lower, upper),
                Ok(None)
            );
        }
    }

    #[test]
    fn oblique_ray_touches_box_corner() {
        let lower = [1.0, 0.0, -1.0];
        let upper = [2.0, 12.0, 1.0];
        assert_eq!(
            ray_box_distance([0.0; 3], [1.0, 12.0, 0.0], 20.0, lower, upper),
            Ok(Some(145.0_f64.sqrt()))
        );
    }

    #[test]
    fn ray_box_reference() {
        let ray = |o, d, max| ray_box_distance(o, d, max, [-1.0; 3], [1.0; 3]);
        assert_eq!(ray([3.0, 1.0, 0.0], [-2.0, 0.0, 0.0], 2.0), Ok(Some(2.0)));
        assert_eq!(ray([3.0, 1.0, 0.0], [-2.0, 0.0, 0.0], 1.0), Ok(None));
        assert_eq!(ray([3.0, 2.0, 0.0], [-2.0, 0.0, 0.0], 2.0), Ok(None));
        assert_eq!(ray([0.0; 3], [1.0, 0.0, 0.0], 0.0), Ok(Some(0.0)));
        assert!(ray([0.0; 3], [0.0; 3], 2.0).is_err());
    }

    #[test]
    fn headless_ray_box_distance_and_recovery() -> Result<()> {
        type Args = ([f32; 3], [f32; 3], f32, [f32; 3], [f32; 3]);
        HostVm::fixture(Profile::Game, false)?.run(|lua| {
            let ray = lua.create_function(|_, (o, d, limit, lo, hi): Args| {
                ray_box_distance(o, d, limit, lo, hi).map_err(Error::runtime)
            })?;
            lua.load(
                "local ray = ...
                 local lo, hi = {5,0,-1}, {6,13,1}
                 local o, d = {0,0,0}, {455,1092,0}
                 assert(ray(o, d, 12, lo, hi) == nil)
                 assert(not pcall(ray, o, {0,0,0}, 13, lo, hi))
                 assert(not pcall(ray, o, {1,0/0,0}, 13, lo, hi))
                 assert(ray(o, d, 13, lo, hi) == 13)
                 local inside = ray({5,1,0}, {1,0,0}, -0.0, lo, hi)
                 assert(inside == 0 and 1 / inside > 0)",
            )
            .call(ray)
        })
    }

    #[test]
    fn headless_sphere_box_contact_and_recovery() -> Result<()> {
        type Args = ([f32; 3], f32, [f32; 3], [f32; 3]);
        HostVm::fixture(Profile::Game, false)?.run(|lua| {
            let overlap = lua.create_function(|_, (c, r, lo, hi): Args| {
                sphere_box_overlap(c, r, lo, hi).map_err(Error::runtime)
            })?;
            lua.load(
                "local hit = ...
                 local lo, hi = {-1,-1,-1}, {1,1,1}
                 assert(hit({-0.0,0,0}, 1, lo, hi))
                 assert(hit({2,1,0}, 1, lo, hi))
                 assert(not hit({2,2,0}, 1, lo, hi))
                 local ok = pcall(hit, {0/0,0,0}, 1, lo, hi)
                 assert(not ok and hit({0,0,0}, 1, lo, hi))",
            )
            .call(overlap)
        })
    }
}
