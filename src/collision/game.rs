//! axis-box-v1. Raw access inside the protected Game call, not mlua handles
//! that would outlive a restored arena. No guest callbacks or heap scratch.
use super::{parry_boxes::BoxRay, valid};
use crate::host::Meter;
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

unsafe fn tag(l: State, name: &[u8]) -> Result<()> {
    unsafe {
        ffi::lua_rawgeti(l, -1, 1);
        if ffi::lua_type(l, -1) != ffi::LUA_TSTRING {
            return Err(INVALID);
        }
        let mut len = 0;
        let p = ffi::lua_tolstring(l, -1, &mut len);
        if std::slice::from_raw_parts(p.cast::<u8>(), len) != name {
            return Err(UNSUPPORTED);
        }
        ffi::lua_pop(l, 1);
        Ok(())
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
        tag(l, b"ray")?;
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
        let direction = vector(l, 4, dim)?;
        let limit = component(l, 5)?;
        let mask = uint(l, 7)?;
        let cap = uint(l, 9)? as usize;
        if cap > MAX || limit < 0.0 || direction == [0.0; 3] {
            return Err(INVALID);
        }
        if direction.iter().filter(|&&v| v != 0.0).count() != 1 {
            return Err(UNSUPPORTED);
        }
        ffi::lua_rawgeti(l, -1, 6);
        let n = dense(l, MAX)?;
        ffi::lua_pop(l, 1);
        // Fixed arrays plus worst-case result payload, even for excluded
        // candidates and zero caps. Nothing has been cast or published yet.
        if !meter.reserve_query(1024 + 128 * n) {
            return Err(c"budget");
        }
        charge(l, meter, 96 * n as u32);
        let ray = BoxRay::new(dim, origin, direction, limit).map_err(|_| INVALID)?;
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
        let mut boxes = [(0, 0, [0.0; 3], [0.0; 3]); MAX];
        for i in 0..n {
            ffi::lua_rawgeti(l, -1, (i + 1) as _);
            if dense(l, 5)? != 5 {
                return Err(INVALID);
            }
            tag(l, b"box")?;
            let id = uint(l, 2)?;
            let category = uint(l, 3)?;
            let lo = vector(l, 4, dim)?;
            let hi = vector(l, 5, dim)?;
            if id == 0 || boxes[..i].iter().any(|b| b.0 == id) || (0..dim).any(|j| lo[j] >= hi[j]) {
                return Err(INVALID);
            }
            boxes[i] = (id, category, lo, hi);
            ffi::lua_pop(l, 1);
        }
        let mut hits = [(0.0, 0); MAX];
        let mut count = 0;
        for &(id, category, lo, hi) in &boxes[..n] {
            if category & mask != 0
                && !excluded.contains(&id)
                && let Some(distance) = ray.cast(lo, hi, limit)
            {
                if !valid(distance) || !(0.0..=limit).contains(&distance) {
                    return Err(INVALID);
                }
                hits[count] = (distance + 0.0, id);
                count += 1;
            }
        }
        hits[..count].sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let len = count.min(cap);
        ffi::lua_createtable(l, len as _, 0);
        for (i, &(distance, id)) in hits[..len].iter().enumerate() {
            ffi::lua_createtable(l, 2, 0);
            ffi::lua_pushnumber(l, distance.into());
            ffi::lua_rawseti(l, -2, 1);
            ffi::lua_pushnumber(l, id.into());
            ffi::lua_rawseti(l, -2, 2);
            ffi::lua_rawseti(l, -2, (i + 1) as _);
        }
        Ok(())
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
