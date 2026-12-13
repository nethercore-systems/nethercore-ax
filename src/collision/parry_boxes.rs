use super::{MAX_RAY_BOXES, RayBox, component, valid, valid_ray, vector_in_dimension};
use mlua::{Error, Function, Lua, Result, Table, Value};
use parry2d::{
    bounding_volume::Aabb as Aabb2,
    math::Vector as Vec2,
    query::{Ray as Ray2, RayCast as _},
};
use parry3d::{
    bounding_volume::Aabb as Aabb3,
    math::Vector as Vec3,
    query::{Ray as Ray3, RayCast as _},
};

pub(super) enum BoxRay {
    D2(Ray2),
    D3(Ray3),
}

impl BoxRay {
    pub(super) fn new(
        dimension: usize,
        origin: [f32; 3],
        direction: [f32; 3],
        limit: f32,
    ) -> Result<Self> {
        if !valid_ray(origin, direction, limit) {
            return Err(Error::runtime("invalid ray"));
        }
        let [x, y, z] = direction.map(f64::from);
        let length = (x * x + y * y + z * z).sqrt();
        let unit = direction.map(|x| (f64::from(x) / length) as f32);
        // Parry's slab cast reciprocates each nonzero component. Reject a
        // nonzero component lost to underflow or rounded to a subnormal.
        if direction
            .into_iter()
            .zip(unit)
            .any(|(input, normalized)| input != 0.0 && (normalized == 0.0 || !valid(normalized)))
        {
            return Err(Error::runtime("ray direction outside normalization range"));
        }
        Ok(if dimension == 2 {
            Self::D2(Ray2::new(
                Vec2::new(origin[0], origin[1]),
                Vec2::new(unit[0], unit[1]),
            ))
        } else {
            Self::D3(Ray3::new(Vec3::from_array(origin), Vec3::from_array(unit)))
        })
    }

    pub(super) fn cast(&self, lo: [f32; 3], hi: [f32; 3], limit: f32) -> Option<f32> {
        match self {
            Self::D2(ray) => Aabb2::new(Vec2::new(lo[0], lo[1]), Vec2::new(hi[0], hi[1]))
                .cast_local_ray(ray, limit, true),
            Self::D3(ray) => Aabb3::new(Vec3::from_array(lo), Vec3::from_array(hi))
                .cast_local_ray(ray, limit, true),
        }
    }
}

fn unsigned(value: Value, error: &'static str) -> Result<u32> {
    let n = match value {
        Value::Integer(n) => n as f64,
        Value::Number(n) => n,
        _ => return Err(Error::runtime(error)),
    };
    if (0.0..=f64::from(u32::MAX)).contains(&n) && n.fract() == 0.0 {
        Ok(n as u32)
    } else {
        Err(Error::runtime(error))
    }
}

/// Exhaustive Parry ray casts against explicit axis-aligned boxes in the
/// metered, trusted headless fixture. The analytic reference remains independent.
pub fn headless_ray_boxes(lua: &Lua) -> Result<Function> {
    type Args = (Value, Table, Table, Value, Table, Value, Value);
    lua.create_function(
        |lua, (dim, origin, direction, limit, targets, exclude, max_hits): Args| {
            // Fixture work reservation covers admission, duplicate-ID validation,
            // casts, ranking and output for the entire bounded set.
            crate::host::charge_native(lua, 32)?;
            let len = targets.raw_len();
            if len > MAX_RAY_BOXES {
                return Err(Error::runtime("too many ray targets"));
            }
            crate::host::charge_native(lua, 96 * len as u32)?;

            let dimension = match unsigned(dim, "expected ray dimension 2 or 3")? {
                n @ (2 | 3) => n as usize,
                _ => return Err(Error::runtime("expected ray dimension 2 or 3")),
            };
            let vector = |table| vector_in_dimension(table, dimension);
            let limit = component(limit)? + 0.0;
            let ray = BoxRay::new(dimension, vector(origin)?, vector(direction)?, limit)?;
            let target_id = |value| unsigned(value, "invalid ray target ID");
            let exclude = if exclude.is_nil() {
                None
            } else {
                Some(target_id(exclude)?)
            };
            let max_hits = unsigned(max_hits, "invalid ray hit cap")? as usize;
            let mut boxes: Vec<RayBox> = Vec::with_capacity(len);
            for i in 1..=len {
                let target: Table = targets.raw_get(i)?;
                let id = target_id(target.raw_get(1)?)?;
                let lo = vector(target.raw_get(2)?)?;
                let hi = vector(target.raw_get(3)?)?;
                if lo[..dimension]
                    .iter()
                    .zip(&hi[..dimension])
                    .any(|(&lo, &hi)| !valid(lo) || !valid(hi) || lo >= hi)
                {
                    return Err(Error::runtime("invalid collision geometry"));
                }
                if boxes.iter().any(|b| b.0 == id) {
                    return Err(Error::runtime("duplicate ray target ID"));
                }
                boxes.push((id, lo, hi));
            }

            let mut hits = Vec::with_capacity(len);
            for (id, lo, hi) in boxes {
                if exclude == Some(id) {
                    continue;
                }
                if let Some(distance) = ray.cast(lo, hi, limit) {
                    if !valid(distance) || !(0.0..=limit).contains(&distance) {
                        return Err(Error::runtime("ray distance outside collision range"));
                    }
                    hits.push((distance + 0.0, id));
                }
            }
            hits.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
            hits.truncate(max_hits);

            let result = lua.create_table_with_capacity(hits.len(), 0)?;
            for (i, (distance, id)) in hits.into_iter().enumerate() {
                let hit = lua.create_sequence_from([f64::from(distance), f64::from(id)])?;
                result.raw_set(i + 1, hit)?;
            }
            Ok(result)
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::{HostVm, Profile};

    #[test]
    fn rejects_bad_inputs_before_returning_hits_and_recovers() -> Result<()> {
        HostVm::fixture(Profile::Game, false)?.run(|lua| {
            let cast = headless_ray_boxes(lua)?;
            lua.load(
                "local cast = ...
                 local o, d = {0, 0}, {1, 0}
                 local box = {1, {2, -1}, {3, 1}}
                 local boxes = {box}
                 assert(not pcall(cast, 4, o, d, 3, boxes, nil, 1))
                 assert(not pcall(cast, 2, {0, 0, 0}, d, 3, boxes, nil, 1))
                 assert(not pcall(cast, 2, o, {0, 0}, 3, boxes, nil, 1))
                 assert(not pcall(cast, 2, o, {1, 0/0}, 3, boxes, nil, 1))
                 assert(not pcall(cast, 2, o, {1048576, 2e-38}, 3, boxes, nil, 1))
                 assert(not pcall(cast, 2, o, d, 3, {{'1', box[2], box[3]}}, nil, 1))
                 assert(not pcall(cast, 2, o, d, 3, {box, box}, 1, 0))
                 local bad = {2, {2, 1}, {3, 1}}
                 assert(not pcall(cast, 2, o, d, 3, {box, bad}, 2, 0))
                 local full = {}
                 for i = 1, 65 do full[i] = box end
                 assert(not pcall(cast, 2, o, d, 3, full, nil, 0))
                 local hits = cast(2, o, d, 2, boxes, nil, 1)
                 assert(hits[1][1] == 2 and hits[1][2] == 1)",
            )
            .call(cast)
        })
    }
}
