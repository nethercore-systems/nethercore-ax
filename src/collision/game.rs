//! Raw access inside the protected Game call, not mlua handles
//! that would outlive a restored arena. No guest callbacks or heap scratch.
mod balls;
use super::{
    parry_boxes::{BoxRay, TARGET_WORK, target},
    valid,
};
use crate::host::Meter;
use balls::{Ball, Hit, Op};
use mlua::ffi;
use std::ffi::CStr;

type State = *mut ffi::lua_State;
type Result<T> = std::result::Result<T, &'static CStr>;
const INVALID: &CStr = c"invalid";
const UNSUPPORTED: &CStr = c"unsupported";
const MAX: usize = 16;

// All helpers use the table at the top, restore the stack on success and
// abandon it on rejection. Only raw reads; never coerce strings to numbers.
unsafe fn dense(l: State, max: usize) -> Result<usize> {
    unsafe {
        if ffi::lua_type(l, -1) != ffi::LUA_TTABLE {
            return Err(INVALID);
        }
        let mut count = 0;
        let mut highest = 0;
        ffi::lua_pushnil(l);
        while ffi::lua_next(l, -2) != 0 {
            if count == max || ffi::lua_type(l, -2) != ffi::LUA_TNUMBER {
                return Err(INVALID);
            }
            let k = ffi::lua_tonumber(l, -2);
            if !(1.0..=max as f64).contains(&k) || k.fract() != 0.0 {
                return Err(INVALID);
            }
            count += 1;
            highest = highest.max(k as usize);
            ffi::lua_pop(l, 1);
        }
        // Distinct positive integer keys with max == count are exactly 1..n.
        (highest == count).then_some(count).ok_or(INVALID)
    }
}

unsafe fn tag<T>(l: State, parse: impl FnOnce(&[u8]) -> Option<T>) -> Result<T> {
    unsafe {
        ffi::lua_rawgeti(l, -1, 1);
        if ffi::lua_type(l, -1) != ffi::LUA_TSTRING {
            return Err(INVALID);
        }
        let mut len = 0;
        let p = ffi::lua_tolstring(l, -1, &mut len);
        let value = parse(std::slice::from_raw_parts(p.cast::<u8>(), len)).ok_or(UNSUPPORTED)?;
        ffi::lua_pop(l, 1);
        Ok(value)
    }
}

unsafe fn number(l: State, index: usize) -> Result<f64> {
    unsafe {
        ffi::lua_rawgeti(l, -1, index as _);
        if ffi::lua_type(l, -1) != ffi::LUA_TNUMBER {
            return Err(INVALID);
        }
        let n = ffi::lua_tonumber(l, -1);
        ffi::lua_pop(l, 1);
        Ok(n)
    }
}

unsafe fn uint(l: State, index: usize) -> Result<u32> {
    let n = unsafe { number(l, index)? };
    (n == f64::from(n as u32))
        .then_some(n as u32)
        .ok_or(INVALID)
}

unsafe fn component(l: State, index: usize) -> Result<f32> {
    let n = unsafe { number(l, index)? };
    let x = n as f32;
    (valid(x) && (n == 0.0 || x != 0.0))
        .then_some(x + 0.0)
        .ok_or(INVALID)
}

unsafe fn vector(l: State, index: usize, dim: usize) -> Result<[f32; 3]> {
    unsafe {
        ffi::lua_rawgeti(l, -1, index as _);
        if dense(l, dim)? != dim {
            return Err(INVALID);
        }
        let mut v = [0.0; 3];
        for (i, x) in v[..dim].iter_mut().enumerate() {
            *x = component(l, i + 1)?;
        }
        ffi::lua_pop(l, 1);
        Ok(v)
    }
}

unsafe fn cast(l: State, meter: &Meter) -> Result<()> {
    unsafe {
        if ffi::lua_gettop(l) != 2 || ffi::lua_toboolean(l, 1) == 0 || dense(l, 9)? != 9 {
            return Err(INVALID);
        }
        let op = tag(l, |name| match name {
            b"ray" => Some(None),
            b"overlap" => Some(Some(Op::Overlap)),
            b"contact" => Some(Some(Op::Contact)),
            b"sweep" => Some(Some(Op::Sweep)),
            _ => None,
        })?;
        if !cfg!(all(
            target_arch = "x86_64",
            any(
                all(target_os = "windows", target_env = "msvc"),
                all(target_os = "linux", target_env = "gnu")
            ),
            not(any(target_feature = "avx", target_feature = "fma"))
        )) {
            return Err(UNSUPPORTED);
        }
        let dim = uint(l, 2)? as usize;
        if !matches!(dim, 2 | 3) {
            return Err(UNSUPPORTED);
        }
        let origin = vector(l, 3, dim)?;
        let mask = uint(l, 7)?;
        let cap = uint(l, 9)? as usize;
        if cap > MAX {
            return Err(INVALID);
        }
        let (direction, limit) = if let Some(op) = op {
            let motion = vector(l, 5, dim)?;
            if op != Op::Sweep && motion != [0.0; 3] {
                return Err(INVALID);
            }
            (motion, radius(l, 4)?)
        } else {
            let direction = vector(l, 4, dim)?;
            let limit = component(l, 5)?;
            if limit < 0.0 || direction == [0.0; 3] {
                return Err(INVALID);
            }
            if !super::axis_aligned(direction) {
                return Err(UNSUPPORTED);
            }
            (direction, limit)
        };
        ffi::lua_rawgeti(l, -1, 6);
        let n = dense(l, MAX)?;
        ffi::lua_pop(l, 1);
        // Fixed arrays plus worst-case result payload, even for excluded
        // candidates and zero caps. Nothing has been cast or published yet.
        let (bytes, work) = if op.is_some() {
            // Include the fixed exact predicate even on a filtered target.
            (1280 + 448 * n, 320)
        } else {
            (1024 + 128 * n, TARGET_WORK)
        };
        if !meter.reserve_query(bytes) {
            return Err(c"budget");
        }
        charge(l, meter, work * n as u32);
        ffi::lua_rawgeti(l, -1, 8);
        let mut excluded = [0; MAX];
        let excluded = &mut excluded[..dense(l, MAX)?];
        for (i, id) in excluded.iter_mut().enumerate() {
            *id = uint(l, i + 1)?;
            if *id == 0 {
                return Err(INVALID);
            }
        }
        ffi::lua_pop(l, 1);
        ffi::lua_rawgeti(l, -1, 6);
        if let Some(op) = op {
            let source = Ball {
                center: origin,
                radius: limit,
            };
            let mut ids = [0; MAX];
            let mut hits = [Hit::default(); MAX];
            let mut count = 0;
            for i in 0..n {
                let (id, category) = candidate(l, i, b"ball")?;
                if ids[..i].contains(&id) {
                    return Err(INVALID);
                }
                ids[i] = id;
                let other = Ball {
                    center: vector(l, 4, dim)?,
                    radius: radius(l, 5)?,
                };
                ffi::lua_pop(l, 1);
                if category & mask != 0
                    && !excluded.contains(&id)
                    && let Some(hit) = balls::hit(dim, op, source, direction, other, id)?
                {
                    hits[count] = hit;
                    count += 1;
                }
            }
            hits[..count].sort_unstable_by(|a, b| {
                let order = a.metric.total_cmp(&b.metric);
                (if op == Op::Contact {
                    order.reverse()
                } else {
                    order
                })
                .then(a.id.cmp(&b.id))
            });
            ffi::lua_createtable(l, count.min(cap) as _, 0);
            for (i, h) in hits[..count.min(cap)].iter().enumerate() {
                push_hit(l, h.metric, h.id, h.geometry.as_ref(), dim);
                ffi::lua_rawseti(l, -2, (i + 1) as _);
            }
            return Ok(());
        }
        let ray = BoxRay::new(dim, origin, direction, limit).map_err(|_| INVALID)?;
        let mut boxes = [(0, 0, [0.0; 3], [0.0; 3]); MAX];
        for i in 0..n {
            let (id, category) = candidate(l, i, b"box")?;
            let lo = vector(l, 4, dim)?;
            let hi = vector(l, 5, dim)?;
            boxes[i] = target(dim, &boxes[..i], (id, category, lo, hi)).map_err(|_| INVALID)?;
            ffi::lua_pop(l, 1);
        }
        let mut storage = [(0.0, 0); MAX];
        let hits = ray
            .hits(limit, &boxes[..n], mask, excluded, cap, &mut storage)
            .map_err(|_| INVALID)?;
        ffi::lua_createtable(l, hits.len() as _, 0);
        for (i, &(distance, id)) in hits.iter().enumerate() {
            push_hit(l, distance, id, None, dim);
            ffi::lua_rawseti(l, -2, (i + 1) as _);
        }
        Ok(())
    }
}

unsafe fn radius(l: State, index: usize) -> Result<f32> {
    let r = unsafe { component(l, index)? };
    (r > 0.0).then_some(r).ok_or(INVALID)
}

unsafe fn candidate(l: State, i: usize, shape: &[u8]) -> Result<(u32, u32)> {
    unsafe {
        ffi::lua_rawgeti(l, -1, (i + 1) as _);
        if dense(l, 5)? != 5 {
            return Err(INVALID);
        }
        tag(l, |name| (name == shape).then_some(()))?;
        let id = uint(l, 2)?;
        if id == 0 {
            return Err(INVALID);
        }
        Ok((id, uint(l, 3)?))
    }
}

unsafe fn push_hit(l: State, metric: f32, id: u32, geometry: Option<&[[f32; 3]; 3]>, dim: usize) {
    unsafe {
        ffi::lua_createtable(l, if geometry.is_some() { 5 } else { 2 }, 0);
        ffi::lua_pushnumber(l, metric.into());
        ffi::lua_rawseti(l, -2, 1);
        ffi::lua_pushnumber(l, id.into());
        ffi::lua_rawseti(l, -2, 2);
        if let Some(vectors) = geometry {
            for (i, v) in vectors.iter().enumerate() {
                ffi::lua_createtable(l, dim as _, 0);
                for (j, x) in v[..dim].iter().enumerate() {
                    ffi::lua_pushnumber(l, (*x).into());
                    ffi::lua_rawseti(l, -2, (j + 1) as _);
                }
                ffi::lua_rawseti(l, -2, (i + 3) as _);
            }
        }
    }
}

// Shared work exhaustion stops Game; only scratch refusal is recoverable.
unsafe fn charge(l: State, meter: &Meter, units: u32) {
    if meter.charge(units).is_err() {
        unsafe {
            ffi::lua_pushnil(l);
            ffi::lua_error(l);
        }
    }
}

// Only installed by Vm::new, whose boxed Meter outlives every protected
// call. The trusted wrapper supplies the phase bit, never a guest grant.
pub(crate) unsafe extern "C-unwind" fn query(l: State) -> i32 {
    unsafe {
        let meter = &*(*ffi::lua_callbacks(l)).userdata.cast::<Meter>();
        charge(l, meter, 128);
        if let Err(status) = cast(l, meter) {
            ffi::lua_pushnil(l);
            ffi::lua_pushstring(l, status.as_ptr());
        } else {
            ffi::lua_pushnil(l);
        }
        2
    }
}
