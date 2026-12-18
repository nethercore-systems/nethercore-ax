//! Luau 748's lmathlib.cpp delegates these calls to the host C library.
//! Even sin(-pi/4) changes a branch between MSVC and GNU (#342). Keep
//! Luau's argument checks and stack protocol, but share one scalar libm.
use super::{State, ffi};

macro_rules! unary {
    ($name:ident) => {
        unsafe extern "C-unwind" fn $name(l: State) -> i32 {
            unsafe { ffi::lua_pushnumber(l, libm::$name(ffi::luaL_checknumber(l, 1))) };
            1
        }
    };
}

unary!(sin);
unary!(cos);
unary!(tan);
unary!(asin);
unary!(acos);
unary!(atan);

unsafe extern "C-unwind" fn atan2(l: State) -> i32 {
    unsafe {
        let y = ffi::luaL_checknumber(l, 1);
        let x = ffi::luaL_checknumber(l, 2);
        ffi::lua_pushnumber(l, libm::atan2(y, x));
    }
    1
}

// Only the private Game state, before authority selects and freezes grants.
pub(super) unsafe fn install(l: State) {
    unsafe {
        ffi::lua_rawgetfield(l, ffi::LUA_GLOBALSINDEX, c"math".as_ptr());
        for (name, op) in [
            (c"sin", sin as ffi::lua_CFunction),
            (c"cos", cos),
            (c"tan", tan),
            (c"asin", asin),
            (c"acos", acos),
            (c"atan", atan),
            (c"atan2", atan2),
        ] {
            ffi::lua_pushcfunctiond(l, op, name.as_ptr());
            ffi::lua_rawsetfield(l, -2, name.as_ptr());
        }
        ffi::lua_pop(l, 1);
    }
}
