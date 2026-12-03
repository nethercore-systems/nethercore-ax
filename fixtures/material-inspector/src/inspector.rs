use ax_graphics::Material;
use font8x8::{BASIC_FONTS, UnicodeFonts};
use glam::Vec3;
use mlua::{Error, Function, Lua, Result, StdLib, Table};
use std::cell::RefCell;

pub const W: u32 = 640;
pub const H: u32 = 120;
pub struct State {
    pub reference: Material,
    pub edit: Material,
    pub eye: Vec3,
    pub light: Vec3,
    pub lit: bool,
}
pub struct Inspector {
    lua: Lua,
    input: Function,
    state: Function,
    paint: Function,
}
fn material([r, g, b, rough, metal]: [f32; 5]) -> Result<Material> {
    Material::new([r, g, b], rough, metal)
        .ok_or_else(|| Error::runtime("material must be finite and in [0,1]"))
}
impl Inspector {
    pub fn new() -> Result<Self> {
        let lua = Lua::new_with(
            StdLib::MATH | StdLib::STRING | StdLib::TABLE,
            Default::default(),
        )?;
        lua.sandbox(true)?;
        let app: Table = lua
            .load(include_str!("../inspector.luau"))
            .set_name("material inspector")
            .eval()?;
        Ok(Self {
            input: app.get("input")?,
            state: app.get("state")?,
            paint: app.get("paint")?,
            lua,
        })
    }
    pub fn input(&self, key: &str, x: f64, y: f64) -> Result<()> {
        self.input.call((key, x, y))
    }
    pub fn state(&self) -> Result<State> {
        let (reference, edit, eye, light, lit): ([f32; 5], [f32; 5], [f32; 3], [f32; 3], bool) =
            self.state.call(())?;
        let direction = |v| {
            Vec3::from_array(v)
                .try_normalize()
                .filter(|v| v.is_finite())
                .ok_or_else(|| Error::runtime("invalid direction"))
        };
        Ok(State {
            reference: material(reference)?,
            edit: material(edit)?,
            eye: direction(eye)?,
            light: direction(light)?,
            lit,
        })
    }
    pub fn paint(&self, pixels: &mut [u8]) -> Result<()> {
        let pixels = RefCell::new(pixels);
        let rect = |x: i32, y: i32, w: i32, h: i32, color: u32| {
            let mut buf = pixels.borrow_mut();
            let [_, r, g, b] = color.to_be_bytes();
            for row in y.max(0)..y.saturating_add(h).min(H as i32) {
                for col in x.max(0)..x.saturating_add(w).min(W as i32) {
                    let i = (row as usize * W as usize + col as usize) * 4;
                    buf[i..i + 4].copy_from_slice(&[r, g, b, 255]);
                }
            }
        };
        self.lua.scope(|scope| {
            let fill = scope.create_function(|_, (x, y, w, h, c)| {
                rect(x, y, w, h, c);
                Ok(())
            })?;
            let text = scope.create_function(|_, (x, y, s, c): (i32, i32, String, u32)| {
                for (i, ch) in s.chars().enumerate() {
                    if let Some(glyph) = BASIC_FONTS.get(ch) {
                        for (row, bits) in glyph.into_iter().enumerate() {
                            for col in 0..8 {
                                if bits & (1 << col) != 0 {
                                    rect(x + i as i32 * 8 + col, y + row as i32, 1, 1, c)
                                }
                            }
                        }
                    }
                }
                Ok(())
            })?;
            self.paint.call((fill, text))
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn edits_are_local_and_bad_frame_is_atomic() -> Result<()> {
        let app = Inspector::new()?;
        let initial = app.state()?;
        app.input("more", 0., 0.)?;
        let mut frame = app.state()?;
        assert_eq!(frame.reference, initial.reference);
        assert_ne!(frame.edit, initial.edit);
        let (_, values, _, _, _): (Table, Table, Table, Table, bool) = app.state.call(())?;
        values.set(4, f64::NAN)?;
        let last = frame.edit;
        let rejected = app.state().map(|next| frame = next);
        assert!(rejected.is_err());
        assert_eq!(frame.edit, last);
        app.input("reset", 0., 0.)?;
        assert_eq!(app.state()?.edit, initial.edit);
        Ok(())
    }
}
