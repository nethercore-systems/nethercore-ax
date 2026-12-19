//! The private paint callback writes final canvas commands directly. The
//! stable List outlives every draw and VM image. No Game value can name it.
use super::{Meter, State, View, charge_draw, ffi};
use ax_graphics::canvas::{Image, LABEL_FONT, Quad};
use std::cell::RefCell;

#[derive(Default)]
pub(super) struct List(RefCell<Vec<Quad>>);

impl List {
    pub fn usage(&self) -> (usize, usize) {
        let list = self.0.borrow();
        (list.len(), list.capacity())
    }
    pub fn take(&self) -> Vec<Quad> {
        self.0.take()
    }
}

unsafe fn integer(l: State, index: i32, lo: i64, hi: i64) -> i64 {
    unsafe {
        ffi::luaL_checktype(l, index, ffi::LUA_TNUMBER);
        let v = ffi::lua_tonumber(l, index);
        if !(lo as f64..=hi as f64).contains(&v) || v.trunc() != v {
            ffi::luaL_error(l, c"expected an integer in the HUD field's range".as_ptr());
        }
        v as i64
    }
}

unsafe fn clip(l: State, at: i32) -> [i32; 4] {
    unsafe {
        if ffi::lua_isnoneornil(l, at) != 0 {
            return [0, 0, i32::MAX, i32::MAX];
        }
        ffi::luaL_checktype(l, at, ffi::LUA_TTABLE);
        std::array::from_fn(|i| {
            ffi::lua_rawgeti(l, at, (i + 1) as _);
            let value = integer(l, -1, i32::MIN.into(), i32::MAX.into());
            ffi::lua_pop(l, 1);
            value as i32
        })
    }
}

pub(super) unsafe fn record(l: State, meter: &Meter, kind: &'static str) -> i32 {
    unsafe {
        let list = &*ffi::lua_tolightuserdata(l, ffi::lua_upvalueindex(1)).cast::<List>();
        let mut count = list.0.borrow().len();
        let mut push = |quad| {
            count += 1;
            charge_draw(l, meter, kind, count as _, View::HUD_QUAD as u32);
            // No fallible VM calls while borrowing the host list. Capacity
            // counts against this view just like the mesh and rectangle lists.
            list.0.borrow_mut().push(quad);
        };
        let word = |i| integer(l, i, 0, u32::MAX.into()) as u32;
        let coordinate = |i| integer(l, i, i32::MIN.into(), i32::MAX.into()) as i32;
        let extent = |i| integer(l, i, 1, i32::MAX.into()) as i32;
        let id = word(2);
        if kind == "sprite" {
            let src = [
                integer(l, 3, 0, i32::MAX.into()) as u32,
                integer(l, 4, 0, i32::MAX.into()) as u32,
                extent(5) as u32,
                extent(6) as u32,
            ];
            push(Quad {
                image: Image::Sprite(id, src),
                dst: [coordinate(7), coordinate(8), extent(9), extent(10)],
                rgba: word(11),
                clip: clip(l, 12),
            });
        } else {
            ffi::luaL_checktype(l, 3, ffi::LUA_TSTRING);
            let x = coordinate(4);
            let y = coordinate(5);
            let rgba = word(6);
            let clip = clip(l, 7);
            let (w, h) = if id == LABEL_FONT { (8, 8) } else { (6, 10) };
            let mut len = 0;
            let p = ffi::lua_tolstring(l, 3, &mut len);
            // Four bytes per scalar bounds the scan even on a huge string.
            // Charge the valid prefix before reporting a later encoding fault.
            let end = 4 * (meter.remaining() as usize / View::HUD_QUAD + 1);
            let bytes = std::slice::from_raw_parts(p.cast::<u8>(), len.min(end));
            let valid = std::str::from_utf8(bytes);
            let text =
                valid.unwrap_or_else(|e| std::str::from_utf8(&bytes[..e.valid_up_to()]).unwrap());
            for (i, ch) in text.chars().enumerate() {
                let Some(x) = x.checked_add(i as i32 * 8) else {
                    ffi::luaL_error(l, c"text exceeds coordinate range".as_ptr());
                };
                push(Quad {
                    image: Image::Glyph(id, ch as u32),
                    dst: [x, y, w, h],
                    rgba,
                    clip,
                });
            }
            if valid.is_err() {
                ffi::luaL_error(l, c"invalid UTF-8 code".as_ptr());
            }
        }
        ffi::lua_pushinteger(l, count as _);
        1
    }
}
