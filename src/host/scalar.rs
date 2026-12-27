//! Luau 748's lmathlib.cpp delegates these calls to the host C library.
//! Even sin(-pi/4) and pow(x, 2) change branches between MSVC and GNU (#342). Keep
//! Luau's argument checks and stack protocol, but share one scalar libm.
use mlua::{Function, Lua, ffi};
type State = *mut ffi::lua_State;

macro_rules! scalar {
    ($name:ident, $($arg:literal),+) => {
        unsafe extern "C-unwind" fn $name(l: State) -> i32 {
            unsafe {
                let value = libm::$name($(ffi::luaL_checknumber(l, $arg)),+);
                ffi::lua_pushnumber(l, value);
            }
            1
        }
    };
}

scalar!(sin, 1);
scalar!(cos, 1);
scalar!(tan, 1);
scalar!(asin, 1);
scalar!(acos, 1);
scalar!(atan, 1);
scalar!(atan2, 1, 2);
scalar!(pow, 1, 2);

// Texture programs get only pow from this list. Use the same Luau argument
// convention and the same deterministic implementation as Game.
pub(crate) fn power(lua: &Lua) -> mlua::Result<Function> {
    // SAFETY: pow above takes a live Luau state and returns a single number.
    unsafe { lua.create_c_function(pow) }
}

// Install into the private Game state before authority selects its grants.
pub(crate) unsafe fn install(l: State) {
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
            (c"pow", pow),
        ] {
            ffi::lua_pushcfunctiond(l, op, name.as_ptr());
            ffi::lua_rawsetfield(l, -2, name.as_ptr());
        }
        ffi::lua_pop(l, 1);
    }
}
