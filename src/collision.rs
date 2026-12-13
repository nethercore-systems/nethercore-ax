//! Immediate Game queries and independent headless references.

pub(crate) mod game;
mod parry_boxes;
pub use parry_boxes::headless_ray_boxes;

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

/// Stable ID, lower corner, upper corner.
pub type RayBox = (u32, [f32; 3], [f32; 3]);

/// Return (metres, ID), breaking exact ties by ascending ID.
/// At most 64 boxes are admitted in this reference, not a runtime limit.
/// Excluded boxes are validated but cannot win.
pub fn nearest_ray_box(
    origin: [f32; 3],
    direction: [f32; 3],
    limit: f32,
    boxes: &[RayBox],
    exclude: Option<u32>,
) -> Result<Option<(f64, u32)>, &'static str> {
    let mut best = None;
    visit_ray_box_hits(origin, direction, limit, boxes, exclude, |hit| {
        if best.is_none_or(|prev| hit < prev) {
            best = Some(hit);
        }
    })?;
    Ok(best)
}

const MAX_RAY_BOXES: usize = 64;

fn visit_ray_box_hits(
    origin: [f32; 3],
    direction: [f32; 3],
    limit: f32,
    boxes: &[RayBox],
    exclude: Option<u32>,
    mut visit: impl FnMut((f64, u32)),
) -> Result<(), &'static str> {
    if !valid_ray(origin, direction, limit) {
        return Err("invalid ray");
    }
    if boxes.len() > MAX_RAY_BOXES {
        return Err("too many ray targets");
    }
    // ponytail: quadratic ID check for the fixture; index larger sets on admission.
    for (i, target) in boxes.iter().enumerate() {
        if boxes[..i].iter().any(|b| b.0 == target.0) {
            return Err("duplicate ray target ID");
        }
    }
    for &(id, lo, hi) in boxes {
        let Some(d) = ray_box_distance(origin, direction, limit, lo, hi)? else {
            continue;
        };
        if exclude != Some(id) {
            visit((d, id));
        }
    }
    Ok(())
}

/// Return (metres, ID) in ascending distance/ID order, then apply the cap.
/// Uses the same 64-target bound, validation and exclusion as nearest.
pub fn ray_box_hits(
    origin: [f32; 3],
    direction: [f32; 3],
    limit: f32,
    boxes: &[RayBox],
    exclude: Option<u32>,
    max_hits: usize,
) -> Result<Vec<(f64, u32)>, &'static str> {
    let mut hits = Vec::new();
    visit_ray_box_hits(origin, direction, limit, boxes, exclude, |hit| {
        hits.push(hit);
    })?;
    hits.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    hits.truncate(max_hits);
    Ok(hits)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::{HostVm, Profile};
    use mlua::{Error, Result};

    #[test]
    fn parry_axis_aligned_rays_match_reference() {
        use parry2d::{
            bounding_volume::Aabb as Aabb2,
            math::Vector as Vec2,
            query::{Ray as Ray2, RayCast as RayCast2},
        };
        use parry3d::{
            bounding_volume::Aabb as Aabb3,
            math::Vector as Vec3,
            query::{Ray as Ray3, RayCast as RayCast3},
        };

        let box2 = Aabb2::new(Vec2::splat(-1.0), Vec2::splat(1.0));
        let box3 = Aabb3::new(Vec3::splat(-1.0), Vec3::splat(1.0));
        for (x, y, cap, expected) in [
            (3.0, 1.0, 2.0, Some(2.0_f32)),
            (3.0, 1.0, 1.0, None),
            (3.0, 2.0, 2.0, None),
            (0.0, 0.0, 0.0, Some(0.0)),
        ] {
            let ray2 = Ray2::new(Vec2::new(x, y), -Vec2::X);
            let ray3 = Ray3::new(Vec3::new(x, y, 0.0), -Vec3::X);
            assert_eq!(
                ray_box_distance([x, y, 0.0], [-1.0, 0.0, 0.0], cap, [-1.0; 3], [1.0; 3]),
                Ok(expected.map(f64::from))
            );
            let expected_bits = expected.map(f32::to_bits);
            assert_eq!(
                box2.cast_local_ray(&ray2, cap, true).map(f32::to_bits),
                expected_bits
            );
            assert_eq!(
                box3.cast_local_ray(&ray3, cap, true).map(f32::to_bits),
                expected_bits
            );
        }
    }

    #[test]
    fn ray_hit_order_and_caps_ignore_target_order() {
        let b = |id, x: f32| (id, [x, -1.0, -1.0], [x + 1.0, 1.0, 1.0]);
        let mut boxes = [b(7, 2.0), b(3, 2.0), b(9, 1.0)];
        let (o, d) = ([0.0; 3], [1.0, 0.0, 0.0]);
        let cast = |boxes: &[RayBox], skip| nearest_ray_box(o, d, 4.0, boxes, skip);
        for _ in 0..2 {
            let hits = |skip, cap| ray_box_hits(o, d, 4.0, &boxes, skip, cap).unwrap();
            assert_eq!(hits(None, 3), [(1.0, 9), (2.0, 3), (2.0, 7)]);
            assert_eq!(hits(None, 2), [(1.0, 9), (2.0, 3)]);
            assert!(hits(None, 0).is_empty());
            assert_eq!(hits(Some(9), 1), [(2.0, 3)]);
            assert_eq!(cast(&boxes, None), Ok(Some((1.0, 9))));
            assert_eq!(cast(&boxes, Some(9)), Ok(Some((2.0, 3))));
            boxes.reverse();
        }
        assert_eq!(cast(&[boxes[0]; 65], None), Err("too many ray targets"));
        assert_eq!(
            cast(&[boxes[0]; 2], Some(7)),
            Err("duplicate ray target ID")
        );
        assert_eq!(nearest_ray_box(o, o, 4.0, &[], None), Err("invalid ray"));
    }

    #[test]
    fn all_hits_preserves_admission_when_output_is_capped() {
        let mut boxes: Vec<_> = (1..=64)
            .map(|id| (id, [1.0, -1.0, -1.0], [2.0, 1.0, 1.0]))
            .collect();
        let hits = |boxes: &[RayBox], cap| {
            ray_box_hits([0.0; 3], [1.0, 0.0, 0.0], 4.0, boxes, Some(64), cap)
        };
        assert_eq!(hits(&boxes, 1), Ok(vec![(1.0, 1)]));
        boxes.push((65, boxes[0].1, boxes[0].2));
        assert_eq!(hits(&boxes, 0), Err("too many ray targets"));
        boxes.pop();
        boxes[63].2[0] = 1.0;
        assert_eq!(hits(&boxes, 0), Err("invalid collision geometry"));
        boxes[63].2[0] = 2.0;
        assert_eq!(hits(&boxes, 1), Ok(vec![(1.0, 1)]));
    }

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
    fn luau_nearest_ray_returns_golden_distance_and_id() -> Result<()> {
        HostVm::fixture(Profile::Game, false)?.run(|lua| {
            use mlua::{Table, Value};
            // Fixture-only budget: each candidate costs one unit at the 64-box worst case.
            let remaining = std::cell::Cell::new(MAX_RAY_BOXES);
            let nearest = lua.create_function(move |_, (targets, skip): (Table, Value)| {
                let len = targets.raw_len();
                if len > MAX_RAY_BOXES {
                    return Err(Error::runtime("too many ray targets"));
                }
                let left = remaining
                    .get()
                    .checked_sub(len.max(1))
                    .ok_or_else(|| Error::runtime("ray fixture work budget exhausted"))?;
                remaining.set(left);
                let id = |v| {
                    let n = match v {
                        Value::Integer(n) => n as f64,
                        Value::Number(n) => n,
                        _ => f64::NAN,
                    };
                    if (0.0..=f64::from(u32::MAX)).contains(&n) && n.fract() == 0.0 {
                        Ok(n as u32)
                    } else {
                        Err(Error::runtime("invalid ray target ID"))
                    }
                };
                let skip = if skip.is_nil() { None } else { Some(id(skip)?) };
                let mut boxes = Vec::with_capacity(len);
                for i in 1..=len {
                    let b: Table = targets.raw_get(i)?;
                    boxes.push((
                        id(b.raw_get(1)?)?,
                        vector(b.raw_get(2)?)?,
                        vector(b.raw_get(3)?)?,
                    ));
                }
                let hit = nearest_ray_box([0.0; 3], [1.0, 0.0, 0.0], 4.0, &boxes, skip);
                let (distance, id) = hit.map_err(Error::runtime)?.unzip();
                let prefix = ray_box_hits([0.0; 3], [1.0, 0.0, 0.0], 4.0, &boxes, skip, 1)
                    .map_err(Error::runtime)?;
                let (first_distance, first_id) = prefix.first().copied().unzip();
                Ok((distance, id, first_distance, first_id))
            })?;
            lua.load(
                "local nearest = ...
                 local function box(id, x) return {id, {x,-1,-1}, {x+1,1,1}} end
                 assert(not pcall(nearest, {box('7', 2)}, nil))
                 assert(not pcall(nearest, {box(7.5, 2)}, nil))
                 assert(not pcall(nearest, {box(7, 2)}, '7'))
                 local function matches(cast, reverse, skip, distance, id, x)
                     local a, b, c = box(7, 2), box(3, 2), box(9, x or 1)
                     local d, i, first_d, first_i = cast(if reverse then {c,b,a} else {a,b,c}, skip)
                     return d == distance and i == id and first_d == d and first_i == i
                 end
                 assert(matches(nearest, false, nil, 1, 9))
                 assert(matches(nearest, false, 9, 2, 3))
                 assert(matches(nearest, true, 9, 2, 3))
                 -- Move the closest box behind the tied pair, then restore it.
                 assert(matches(nearest, false, nil, 2, 3, 3))
                 assert(matches(nearest, true, nil, 2, 3, 3))
                 assert(matches(nearest, true, nil, 1, 9))
                 -- Both paths agree on the distance and on the wrong tied ID.
                 local function wrong_tie() return 2, 7, 2, 7 end
                 assert(not matches(wrong_tie, true, 9, 2, 3))
                 -- Individually admissible, but not after the preceding calls.
                 local full = {}
                 for i = 1, 64 do full[i] = box(i, 2) end
                 assert(not pcall(nearest, full, nil))
                 assert(matches(nearest, false, nil, 1, 9))",
            )
            .call(nearest)
        })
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

    #[test]
    fn headless_sphere_box_contact_and_recovery() -> Result<()> {
        use mlua::{Table, Value};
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
