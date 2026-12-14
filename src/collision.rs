//! Immediate Game queries and trusted launcher adapters.

pub(crate) mod game;
mod parry_boxes;
pub use parry_boxes::headless_ray_boxes;
use parry_boxes::{BoxRay, target};

fn valid(x: f32) -> bool {
    x.abs() <= 1_048_576.0 && !x.is_subnormal()
}

fn valid_ray(origin: [f32; 3], direction: [f32; 3], limit: f32) -> bool {
    direction != [0.0; 3]
        && limit >= 0.0
        && valid(limit)
        && origin.into_iter().chain(direction).all(valid)
}

fn axis_aligned(direction: [f32; 3]) -> bool {
    direction.into_iter().filter(|&x| x != 0.0).count() == 1
}

/// Trusted fixture only. The deformation probe uses the Game axis-ray path;
/// the launcher's historical oblique control is not a Game operation.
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
    let proxy = target(3, &[], (1, 1, lower, upper))?;
    if !axis_aligned(direction) {
        return Ok(oblique_fixture(
            origin,
            direction,
            max_distance,
            lower,
            upper,
        ));
    }
    let ray = BoxRay::new(3, origin, direction, max_distance)?;
    let mut storage = [(0.0, 0)];
    let hits = ray.hits(max_distance, &[proxy], 1, &[], 1, &mut storage)?;
    Ok(hits.first().map(|hit| f64::from(hit.0)))
}

// Only fixture_ray_box accepts oblique rays with binary64 distances. The
// normalized binary32 cast loses the exact corner distance (see test below).
// Retire when #17 qualifies oblique casts; never a fallback for Game.
fn oblique_fixture(
    origin: [f32; 3],
    direction: [f32; 3],
    limit: f32,
    lower: [f32; 3],
    upper: [f32; 3],
) -> Option<f64> {
    let [x, y, z] = direction.map(f64::from);
    let mut enter = 0.0_f64;
    let mut exit = f64::INFINITY;
    for (i, d) in [x, y, z].into_iter().enumerate() {
        let [o, lo, hi] = [origin[i], lower[i], upper[i]].map(f64::from);
        if d == 0.0 {
            if !(lo..=hi).contains(&o) {
                return None;
            }
            continue;
        }
        let a = (lo - o) / d;
        let b = (hi - o) / d;
        enter = enter.max(a.min(b));
        exit = exit.min(a.max(b));
        if enter > exit {
            return None;
        }
    }
    let distance = enter * (x * x + y * y + z * z).sqrt() + 0.0;
    let limit = f64::from(limit) + 0.0;
    // Relative roundoff in the conversion to metres, not a world-space margin.
    (distance - limit <= limit * (4.0 * f64::EPSILON)).then_some(distance.min(limit))
}

fn component(v: mlua::Value) -> mlua::Result<f32> {
    match v {
        mlua::Value::Integer(n) => Ok(n as f32),
        mlua::Value::Number(n) => Ok(n as f32),
        _ => Err(mlua::Error::runtime("expected numeric collision component")),
    }
}

fn vector(v: mlua::Table) -> mlua::Result<[f32; 3]> {
    vector_in_dimension(v, 3)
}

fn vector_in_dimension(v: mlua::Table, dimension: usize) -> mlua::Result<[f32; 3]> {
    if v.raw_len() != dimension {
        return Err(mlua::Error::runtime("wrong number of collision components"));
    }
    let mut result = [0.0; 3];
    for (i, x) in result[..dimension].iter_mut().enumerate() {
        *x = component(v.raw_get(i + 1)?)? + 0.0;
    }
    Ok(result)
}

/// Build the explicit-geometry ray/box binding for a metered headless fixture.
/// Numeric inputs round to binary32 before native validation; a miss is nil.
/// For trusted headless fixtures only; not a public cartridge API.
pub fn headless_ray_box(lua: &mlua::Lua) -> mlua::Result<mlua::Function> {
    use mlua::{Error, Table, Value};
    type Args = (Table, Table, Value, Table, Table);
    lua.create_function(|lua, (o, d, limit, lo, hi): Args| {
        // Fixed fixture charge for four 3-component vectors and one box cast.
        crate::host::charge_native(lua, 32)?;
        let (o, d) = (vector(o)?, vector(d)?);
        ray_box_distance(o, d, component(limit)?, vector(lo)?, vector(hi)?).map_err(Error::runtime)
    })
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
        let direction = [1.0, 12.0, 0.0];
        let ray = BoxRay::new(3, [0.0; 3], direction, 20.0).unwrap();
        let mut storage = [(0.0, 0)];
        let hits = ray
            .hits(20.0, &[(1, 1, lower, upper)], 1, &[], 1, &mut storage)
            .unwrap();
        assert_eq!(hits, &[(145.0_f32.sqrt(), 1)]);
        assert_ne!(f64::from(hits[0].0), 145.0_f64.sqrt());
        assert_eq!(
            ray_box_distance([0.0; 3], direction, 20.0, lower, upper),
            Ok(Some(145.0_f64.sqrt()))
        );
    }

    #[test]
    fn headless_ray_box_distance_and_recovery() -> Result<()> {
        HostVm::fixture(Profile::Game, false)?.run(|lua| {
            let ray = headless_ray_box(lua)?;
            lua.load(
                "local ray = ...
                 local lo, hi = {5,0,-1}, {6,13,1}
                 local o, d = {0,0,0}, {455,1092,0}
                 assert(ray(o, d, 12, lo, hi) == nil)
                 assert(not pcall(ray, o, {0,0,0}, 13, lo, hi))
                 assert(not pcall(ray, o, {1,0/0,0}, 13, lo, hi))
                 assert(not pcall(ray, o, d, '13', lo, hi))
                 assert(not pcall(ray, o, {455,1092}, 13, lo, hi))
                 assert(ray(o, d, 13, lo, hi) == 13)
                 local inside = ray({5,1,0}, {1,0,0}, -0.0, lo, hi)
                 assert(inside == 0 and 1 / inside > 0)",
            )
            .call(ray)
        })
    }

    // #17: keep the precision control until Game supports sphere/box overlap.
    // A unit gap plus a 2^-12 offset rounds to squared distance 1 in f32.
    fn sphere_box_overlap(
        center: [f32; 3],
        radius: f32,
        lower: [f32; 3],
        upper: [f32; 3],
    ) -> std::result::Result<bool, &'static str> {
        if !valid(radius) || radius <= 0.0 {
            return Err("invalid sphere radius");
        }
        target(3, &[], (1, 1, lower, upper))?;
        if !center.into_iter().all(valid) {
            return Err("invalid collision geometry");
        }
        let mut squared = 0.0;
        for ((c, lo), hi) in center.into_iter().zip(lower).zip(upper) {
            let d = f64::from(c) - f64::from(c.clamp(lo, hi));
            squared += d * d;
        }
        Ok(squared <= f64::from(radius).powi(2))
    }

    #[test]
    fn headless_sphere_box_contact_and_recovery() -> Result<()> {
        use mlua::{Table, Value};
        let offset = 1.0_f32 / 4096.0;
        assert_eq!(1.0 + offset * offset, 1.0);
        type Args = (Table, Value, Table, Table);
        HostVm::fixture(Profile::Game, false)?.run(|lua| {
            let overlap = lua.create_function(|_, (c, r, lo, hi): Args| {
                let (c, r) = (vector(c)?, component(r)?);
                sphere_box_overlap(c, r, vector(lo)?, vector(hi)?).map_err(Error::runtime)
            })?;
            lua.load(
                "local hit = ...
                 local lo, hi = {-1,-1,-1}, {1,1,1}
                 assert(hit({-0.0,0,0}, 1, lo, hi))
                 assert(hit({2,1,0}, 1, lo, hi))
                 assert(not hit({2,1+1/4096,0}, 1, lo, hi))
                 assert(not hit({2,2,0}, 1, lo, hi))
                 assert(not pcall(hit, {0,0,0}, '1', lo, hi))
                 assert(not pcall(hit, {0,0,'0'}, 1, lo, hi))
                 local ok = pcall(hit, {0/0,0,0}, 1, lo, hi)
                 assert(not ok and hit({0,0,0}, 1, lo, hi))",
            )
            .call(overlap)
        })
    }
}
