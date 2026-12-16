//! Shared Luau widget rows to clipped AX canvas commands.
use ax_bench::cartridge::budget::{Budgets, Pool, Reservation};
use ax_graphics::canvas::{Image, Quad};
use font8x8::{BASIC_FONTS, UnicodeFonts};
use mlua::{LuaString, Table};

pub fn paint(rows: Table, budgets: &Budgets) -> mlua::Result<(Vec<Quad>, Reservation<'_>)> {
    // One background and at most 8x8 lit pixels per visible character.
    let mut capacity = 0;
    for row in rows.clone().sequence_values::<Table>() {
        let row = row?;
        let label: LuaString = row.get(5)?;
        capacity += 1 + 64 * label.as_bytes().len().min(row.get::<usize>(3)? / 8);
    }
    let charge = budgets
        .reserve(Pool::Temporary, capacity * size_of::<Quad>())
        .map_err(|_| mlua::Error::runtime("Canvas exceeds temporary budget"))?;
    let mut out = Vec::with_capacity(capacity);
    for row in rows.sequence_values::<Table>() {
        let row = row?;
        let [x, y, w, h] = [row.get::<i32>(1)?, row.get(2)?, row.get(3)?, row.get(4)?];
        let clip = [x, y, x + w, y + h];
        let mut rect = |dst, rgba| {
            out.push(Quad {
                image: Image::Sprite(1, [1, 1, 1, 1]),
                dst,
                rgba,
                clip,
            })
        };
        rect([x, y, w, h], row.get(6)?);
        let label: LuaString = row.get(5)?;
        for (i, ch) in label
            .to_str()?
            .chars()
            .take((w.max(0) / 8) as usize)
            .enumerate()
        {
            let glyph = BASIC_FONTS
                .get(ch)
                .unwrap_or_else(|| BASIC_FONTS.get('?').unwrap());
            for (j, bits) in glyph.into_iter().enumerate() {
                for k in 0..8 {
                    if bits & (1 << k) != 0 {
                        rect(
                            [x + 8 + i as i32 * 8 + k, y + (h - 8) / 2 + j as i32, 1, 1],
                            0xe2eeffff,
                        );
                    }
                }
            }
        }
    }
    Ok((out, charge))
}
