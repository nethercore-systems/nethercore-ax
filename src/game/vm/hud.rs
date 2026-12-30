//! The private paint callback writes final canvas commands directly. The
//! stable List outlives every draw and VM image. No Game value can name it.
use super::{DrawCall, Meter, State, View, Viewports, charge_draw, ffi};
use crate::cartridge::{AssetBytes, font::Face};
use crate::game::MouseMode;
use ax_graphics::canvas::{Canvas, Image, LABEL_FONT, Quad, Scale};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[derive(Default)]
pub(super) struct List {
    quads: RefCell<Vec<Quad>>,
    canvas: Cell<(u32, bool)>,
    mouse: Cell<Option<MouseMode>>,
    pub(super) labels: Option<Rc<dyn crate::game::BindingLabels>>,
    fonts: Option<Rc<AssetBytes>>,
    projection: Cell<Option<Projection>>,
    points: Cell<u32>,
}

impl List {
    pub(super) fn new(fonts: Option<Rc<AssetBytes>>) -> Self {
        Self {
            fonts,
            ..Self::default()
        }
    }
    pub fn usage(&self) -> (usize, usize) {
        let list = self.quads.borrow();
        (list.len(), list.capacity())
    }
    // Luau publishes the new HUD count only after the whole call succeeds.
    // Leave earlier commands and the work charge intact on a caught error.
    pub fn discard_from(&self, first: usize) {
        self.quads.borrow_mut().truncate(first);
    }
    pub fn take(&self) -> (Vec<Quad>, u32, bool, Option<MouseMode>) {
        self.projection.set(None);
        self.points.set(0);
        let (start, uniform) = self.canvas.take();
        (self.quads.take(), start, uniform, self.mouse.take())
    }
}

#[derive(Clone, Copy)]
struct Projection {
    size: [u32; 2],
    custom: bool,
    clip: glam::Mat4,
}

// The draw wrapper can install one camera and change the initial layout.
// Reuse the matrix until either happens. List::take clears it even on a fault.
unsafe fn project(l: State, list: &List, meter: &Meter) -> i32 {
    unsafe {
        let count = list.points.get() + 1;
        charge_draw(l, meter, DrawCall::Project, count.into(), 4);
        list.points.set(count);
        let size = [
            ffi::lua_tonumber(l, 2) as u32,
            ffi::lua_tonumber(l, 3) as u32,
        ];
        let custom = ffi::lua_isnil(l, 4) == 0;
        let clip = match list.projection.get() {
            Some(p) if p.custom == custom && p.size == size => p.clip,
            _ => {
                let camera = custom.then(|| {
                    std::array::from_fn(|i| {
                        ffi::lua_rawgeti(l, 4, (i + 1) as _);
                        let v = ffi::lua_tonumber(l, -1) as f32;
                        ffi::lua_pop(l, 1);
                        v
                    })
                });
                let Some((_, clip)) = View::camera_transform(camera, size) else {
                    ffi::luaL_error(l, c"camera outside projection range".as_ptr());
                };
                list.projection.set(Some(Projection { size, custom, clip }));
                clip
            }
        };
        let point = glam::Vec3::from_array(std::array::from_fn(|i| {
            ffi::lua_tonumber(l, (5 + i) as _) as f32
        }));
        // Clip before dividing. AX excludes the right and bottom pixel edges.
        let p = clip * point.extend(1.);
        let [x, y, z, w] = p.to_array();
        if p.is_finite() && -w <= x && x < w && -w < y && y <= w && 0. <= z && z <= w {
            ffi::lua_pushnumber(
                l,
                (1. + f64::from(x) / f64::from(w)) * 0.5 * f64::from(size[0]),
            );
            ffi::lua_pushnumber(
                l,
                (1. - f64::from(y) / f64::from(w)) * 0.5 * f64::from(size[1]),
            );
        } else {
            ffi::lua_pushnil(l);
            ffi::lua_pushnil(l);
        }
        2
    }
}

// The trusted draw wrapper validates the logical dimensions and holds the
// current view. Share the exact centered fit with the renderer and pointer.
unsafe fn canvas_transform(l: State, list: &List, start: u32) -> i32 {
    unsafe {
        let dim = |i| ffi::lua_tonumber(l, i) as u32;
        let mode = if ffi::lua_toboolean(l, 6) != 0 {
            Scale::Fit
        } else {
            Scale::Integer
        };
        let count = dim(7) as usize;
        list.canvas.set((start, count > 1));
        let (w, h) = (dim(2), dim(3));
        let available = if count > 1 {
            let layout = Viewports::new(count, ffi::lua_toboolean(l, 8) != 0);
            let screen = [dim(9), dim(10)];
            if layout.fits(screen) {
                layout.minimum(screen)
            } else {
                screen
            }
        } else {
            [w, h]
        };
        let canvas = Canvas::fit_within([0, 0, w, h], [dim(4), dim(5)], mode, available);
        let ([x, y], step, denominator) = canvas.transform();
        for v in [x, y, step] {
            ffi::lua_pushnumber(l, v as f64 / denominator as f64);
        }
    }
    3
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

enum Align {
    Left,
    Center,
    Right,
}

impl Align {
    unsafe fn read(l: State, at: i32) -> Self {
        unsafe {
            if ffi::lua_isnoneornil(l, at) != 0 {
                return Self::Left;
            }
            let mut len = 0;
            let p = ffi::luaL_checklstring(l, at, &mut len);
            match std::slice::from_raw_parts(p.cast::<u8>(), len) {
                b"left" => Self::Left,
                b"center" => Self::Center,
                b"right" => Self::Right,
                _ => ffi::luaL_error(l, c"expected left, center or right".as_ptr()),
            }
        }
    }
}

pub(super) unsafe fn record(l: State, list: &List, meter: &Meter, kind: &'static str) -> i32 {
    unsafe {
        if kind == "project" {
            return project(l, list, meter);
        }
        if kind == "binding" {
            let slot = ffi::lua_tointeger(l, 2) as u8;
            let mut len = 0;
            let name = ffi::luaL_checklstring(l, 3, &mut len);
            let index = ffi::lua_tointeger(l, 4);
            charge_draw(l, meter, DrawCall::Binding, index, 1);
            if len > crate::input::ActionSchema::MAX_NAME {
                ffi::lua_pushnil(l);
                return 1;
            }
            let action =
                std::str::from_utf8(std::slice::from_raw_parts(name.cast::<u8>(), len)).ok();
            if let (Some(labels), Some(action)) = (&list.labels, action)
                && let Some(label) = labels.label(slot, action, index as usize - 1)
            {
                ffi::lua_pushlstring(l, label.as_ptr().cast(), label.len());
            } else {
                ffi::lua_pushnil(l);
            }
            return 1;
        }
        if kind == "mouse" {
            let mut len = 0;
            let mode = ffi::luaL_checklstring(l, 2, &mut len);
            list.mouse.set(Some(
                match std::slice::from_raw_parts(mode.cast::<u8>(), len) {
                    b"free" => MouseMode::Free,
                    b"confined" => MouseMode::Confined,
                    b"captured" => MouseMode::Captured,
                    _ => ffi::luaL_error(l, c"expected free, confined or captured".as_ptr()),
                },
            ));
            return 0;
        }
        let first = list.quads.borrow().len();
        let mut count = first;
        if kind == "canvas" {
            // Text may emit several quads. Mark the actual boundary in this list.
            return canvas_transform(l, list, count as u32);
        }
        let sprite = kind == "sprite";
        let measure = kind == "text_size";
        let ink = if sprite {
            DrawCall::Sprite
        } else {
            DrawCall::Text
        };
        let scan = if measure {
            DrawCall::TextSize
        } else {
            DrawCall::TextAdvance
        };
        let mut character = 0;
        let mut emit = |quad: Option<Quad>| {
            // A measurement or inkless advance consumes work but has no HUD row.
            character += 1;
            let (call, row) = if quad.is_some() {
                (ink, (count + 1) as i64)
            } else {
                (scan, character)
            };
            charge_draw(l, meter, call, row, View::HUD_QUAD as u32);
            let Some(quad) = quad else { return };
            count += 1;
            // No fallible VM calls while borrowing the host list. Capacity
            // counts against this view just like the mesh and rectangle lists.
            list.quads.borrow_mut().push(quad);
        };
        let word = |i| integer(l, i, 0, u32::MAX.into()) as u32;
        let coordinate = |i| integer(l, i, i32::MIN.into(), i32::MAX.into()) as i32;
        let extent = |i| integer(l, i, 1, i32::MAX.into()) as i32;
        let id = word(2);
        if sprite {
            let src = [
                integer(l, 3, 0, i32::MAX.into()) as u32,
                integer(l, 4, 0, i32::MAX.into()) as u32,
                extent(5) as u32,
                extent(6) as u32,
            ];
            emit(Some(Quad {
                image: Image::Sprite(id, src),
                dst: [coordinate(7), coordinate(8), extent(9), extent(10)],
                rgba: word(11),
                clip: clip(l, 12),
            }));
        } else {
            ffi::luaL_checktype(l, 3, ffi::LUA_TSTRING);
            let (x, y, rgba, clip, align) = if measure {
                (0, 0, 0, [0; 4], Align::Left)
            } else {
                (
                    coordinate(4),
                    coordinate(5),
                    word(6),
                    clip(l, 7),
                    Align::read(l, 8),
                )
            };
            let face = list
                .fonts
                .as_ref()
                .and_then(|fonts| Face::find(fonts.data(), id));
            let (w, h) = if id == LABEL_FONT { (8, 8) } else { (6, 10) };
            let height = i64::from(face.as_ref().map_or(h, |f| f.height));
            let mut len = 0;
            let p = ffi::lua_tolstring(l, 3, &mut len);
            // Four bytes per scalar bounds the scan even on a huge string.
            // Charge the valid prefix before reporting a later encoding fault.
            let end = 4 * (meter.remaining() as usize / View::HUD_QUAD + 1);
            let bytes = std::slice::from_raw_parts(p.cast::<u8>(), len.min(end));
            let valid = std::str::from_utf8(bytes);
            let text =
                valid.unwrap_or_else(|e| std::str::from_utf8(&bytes[..e.valid_up_to()]).unwrap());
            let reject = |reason: &std::ffi::CStr| -> ! {
                list.discard_from(first);
                ffi::luaL_error(l, reason.as_ptr())
            };
            let mut widest = 0;
            let mut lines = 0;
            // The bounded scalar count times any i32 advance or offset fits i64.
            for line in text.split('\n') {
                if lines != 0 {
                    emit(None);
                }
                let top = i64::from(y) + lines * height;
                lines += 1;
                let advance = |ch| face.as_ref().map_or(8, |f| i64::from(f.glyph(ch).advance));
                if measure {
                    let width: i64 = line
                        .chars()
                        .map(|ch| {
                            emit(None);
                            advance(ch)
                        })
                        .sum();
                    widest = widest.max(width);
                    continue;
                }
                let mut pen = i64::from(x)
                    - match align {
                        Align::Left => 0,
                        Align::Center => line.chars().map(advance).sum::<i64>() / 2,
                        Align::Right => line.chars().map(advance).sum(),
                    };
                let coord = |v| {
                    i32::try_from(v).unwrap_or_else(|_| reject(c"text exceeds coordinate range"))
                };
                for ch in line.chars() {
                    if let Some(face) = &face {
                        let glyph = face.glyph(ch);
                        emit((glyph.src[2] != 0).then(|| Quad {
                            image: Image::Sprite(face.atlas, glyph.src),
                            dst: [
                                coord(pen + i64::from(glyph.offset[0])),
                                coord(top + i64::from(face.baseline) + i64::from(glyph.offset[1])),
                                glyph.src[2] as i32,
                                glyph.src[3] as i32,
                            ],
                            rgba,
                            clip,
                        }));
                        pen += i64::from(glyph.advance);
                    } else {
                        emit(Some(Quad {
                            image: Image::Glyph(id, ch as u32),
                            dst: [coord(pen), coord(top), w, h],
                            rgba,
                            clip,
                        }));
                        pen += 8;
                    }
                }
            }
            if valid.is_err() {
                reject(c"invalid UTF-8 code");
            }
            if measure {
                ffi::lua_pushnumber(l, widest as f64);
                ffi::lua_pushnumber(
                    l,
                    if text.is_empty() {
                        0.
                    } else {
                        (height * lines) as f64
                    },
                );
                return 2;
            }
        }
        ffi::lua_pushinteger(l, count as _);
        1
    }
}
