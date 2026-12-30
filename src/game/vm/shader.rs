//! The draw wrapper keeps per-instance values in the rollback arena.
//! Each submission retains only copied, validated effective changes.
use super::{DrawCall, Meter, Paint, State, View, charge_draw, ffi, models};
pub(super) use crate::cartridge::shader::Domain;
use crate::{
    cartridge::shader::{self, ScreenStage, Value},
    game::{ScreenEffect, ShaderRun, SurfaceEffect},
};

unsafe fn components<const N: usize>(l: State) -> [f32; N] {
    unsafe {
        ffi::luaL_checktype(l, 4, ffi::LUA_TTABLE);
        if ffi::lua_objlen(l, 4) != N {
            ffi::luaL_error(l, c"wrong shader vector length".as_ptr());
        }
        models::read_floats(l, 4)
    }
}

unsafe fn replacement(l: State, default: Value) -> Value {
    use Value::*;
    unsafe {
        let number = || {
            ffi::luaL_checktype(l, 4, ffi::LUA_TNUMBER);
            ffi::lua_tonumber(l, 4)
        };
        match default {
            Scalar(_) => Scalar(number() as f32),
            Integer(_) => {
                let x = number();
                if f64::from(x as i32) != x {
                    ffi::luaL_error(l, c"expected i32 shader value".as_ptr());
                }
                Integer(x as i32)
            }
            Texture2d(_) => {
                let x = number();
                if f64::from(x as u32) != x {
                    ffi::luaL_error(l, c"expected atlas ID".as_ptr());
                }
                Texture2d(x as u32)
            }
            Bool(_) => {
                ffi::luaL_checktype(l, 4, ffi::LUA_TBOOLEAN);
                Bool(ffi::lua_toboolean(l, 4) != 0)
            }
            Vec2(_) => Vec2(components(l)),
            Vec3(_) => Vec3(components(l)),
            Vec4(_) => Vec4(components(l)),
            Color(_) => Color(components(l)),
        }
    }
}

// The caller holds Paint and the string arguments on the protected VM stack
// throughout this call. Never borrow a guest table or keep a pointer in it.
pub(super) unsafe fn record(l: State, list: &Paint, meter: &Meter, submit: Option<Domain>) -> i32 {
    use Value::*;
    unsafe {
        let argc = ffi::lua_gettop(l);
        let cost = if submit.is_some() {
            View::HUD_QUAD as u32
        } else {
            1
        };
        charge_draw(l, meter, DrawCall::Shader, 1, cost);
        let name = |at| {
            let mut len = 0;
            let p = ffi::luaL_checklstring(l, at, &mut len);
            if len > crate::cartridge::MAX_ID_BYTES {
                ffi::luaL_error(l, c"invalid shader name".as_ptr());
            }
            std::str::from_utf8(std::slice::from_raw_parts(p.cast(), len)).unwrap_or("")
        };
        let Some(assets) = &list.shaders else {
            ffi::luaL_error(l, c"no shader assets".as_ptr())
        };
        let bytes = assets.data();
        let fail = |why: &str| -> ! {
            ffi::lua_pushlstring(l, why.as_ptr().cast(), why.len());
            ffi::lua_error(l)
        };
        if let Some(domain) = submit
            && argc == 3
        {
            let shader = shader::draw_index(bytes, name(2), domain).unwrap_or_else(|e| {
                // Canvas binds an already recorded range. A rejected material
                // must not leave its sprite or label visible without shading.
                if domain == Domain::Canvas {
                    list.hud.discard_from(ffi::lua_tointeger(l, 3) as usize);
                }
                fail(e)
            });
            if domain == Domain::Surface {
                let mut out = list.effects.borrow_mut();
                let at = out.edits.len();
                out.surfaces.push(SurfaceEffect {
                    shader,
                    edits: at..at,
                });
                let index = out.surfaces.len();
                drop(out);
                ffi::lua_pushnumber(l, index as f64);
                return 1;
            }
            if domain == Domain::Screen {
                let stage = match name(3) {
                    "hdr" => ScreenStage::Hdr,
                    "display" => ScreenStage::Display,
                    _ => fail("screen expects hdr or display"),
                };
                if list
                    .effects
                    .borrow()
                    .screen
                    .iter()
                    .any(|r| r.stage == stage)
                {
                    fail("only one Screen shader per stage and view")
                }
                let mut out = list.effects.borrow_mut();
                let at = out.edits.len();
                out.screen.push(ScreenEffect {
                    stage,
                    shader,
                    edits: at..at,
                });
                return 0;
            }
            let first = ffi::lua_tointeger(l, 3) as usize;
            let end = list.hud.usage().0;
            let mut out = list.effects.borrow_mut();
            let at = out.edits.len();
            out.runs.push(ShaderRun {
                quads: first..end,
                shader,
                edits: at..at,
            });
            return 0;
        }
        let resolved = shader::resolve(bytes, name(2), (argc >= 3).then(|| name(3)));
        let Some((slot, p)) = resolved.unwrap_or_else(|e| fail(e)) else {
            return 0;
        };
        let value = if argc == 4 {
            let v = replacement(l, p.default);
            if let Err(e) = p.check(v, |id| shader::has_texture(bytes, id)) {
                fail(e)
            }
            v
        } else {
            p.default
        };
        if let Some(domain) = submit {
            // Only the private wrapper submits edits after their own run.
            // Finish every fallible VM operation before borrowing the list.
            let mut out = list.effects.borrow_mut();
            out.edits.push(shader::Edit { slot, value });
            let edits = match domain {
                Domain::Surface => &mut out.surfaces.last_mut().expect("submitted surface").edits,
                Domain::Screen => &mut out.screen.last_mut().expect("submitted screen").edits,
                Domain::Canvas => &mut out.runs.last_mut().expect("submitted shader").edits,
            };
            edits.end += 1;
            return 0;
        }
        let kind = match value {
            Scalar(x) => {
                ffi::lua_pushnumber(l, x.into());
                "scalar"
            }
            Integer(x) => {
                ffi::lua_pushnumber(l, x.into());
                "integer"
            }
            Texture2d(x) => {
                ffi::lua_pushnumber(l, x.into());
                "texture2d"
            }
            Bool(x) => {
                ffi::lua_pushboolean(l, x.into());
                "bool"
            }
            Vec2(x) => {
                models::vector(l, &x, true);
                "vec2"
            }
            Vec3(x) => {
                models::vector(l, &x, true);
                "vec3"
            }
            Vec4(x) => {
                models::vector(l, &x, true);
                "vec4"
            }
            Color(x) => {
                models::vector(l, &x, true);
                "color"
            }
        };
        ffi::lua_pushlstring(l, kind.as_ptr().cast(), kind.len());
        2
    }
}
