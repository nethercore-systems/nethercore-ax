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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::{HostVm, Profile};
    use mlua::{Error, Result};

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
