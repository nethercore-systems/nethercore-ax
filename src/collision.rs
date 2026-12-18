//! Game owns all mutable geometry. The native queries keep no collision world.
pub(crate) mod game;
mod parry_boxes;

fn valid(x: f32) -> bool {
    x.abs() <= 1_048_576.0 && !x.is_subnormal()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::{HostVm, Profile};
    use mlua::{Error, Result};

    fn component(v: mlua::Value) -> mlua::Result<f32> {
        match v {
            mlua::Value::Integer(n) => Ok(n as f32),
            mlua::Value::Number(n) => Ok(n as f32),
            _ => Err(mlua::Error::runtime("expected numeric collision component")),
        }
    }

    fn vector(v: mlua::Table) -> mlua::Result<[f32; 3]> {
        if v.raw_len() != 3 {
            return Err(mlua::Error::runtime("wrong number of collision components"));
        }
        let mut result = [0.0; 3];
        for (i, x) in result.iter_mut().enumerate() {
            *x = component(v.raw_get(i + 1)?)? + 0.0;
        }
        Ok(result)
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
        if (0..3).any(|j| !valid(lower[j]) || !valid(upper[j]) || lower[j] >= upper[j]) {
            return Err("invalid collision geometry");
        }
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
