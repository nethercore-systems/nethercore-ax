//! Shared Luau widget rows to clipped AX canvas commands.
use ax_core::cartridge::budget::{Budgets, Pool, Reservation};
use ax_graphics::canvas::{Image, LABEL_FONT, Quad};
use mlua::{LuaString, Table};

pub fn paint(rows: Table, budgets: &Budgets) -> mlua::Result<(Vec<Quad>, Reservation<'_>)> {
    // One background and at most one quad per visible character.
    let mut capacity = 0;
    for row in rows.clone().sequence_values::<Table>() {
        let row = row?;
        let label: LuaString = row.get(5)?;
        capacity += 1 + label.as_bytes().len().min(row.get::<usize>(3)? / 8);
    }
    let charge = budgets
        .reserve(Pool::Temporary, capacity * size_of::<Quad>())
        .map_err(|_| mlua::Error::runtime("Canvas exceeds temporary budget"))?;
    let mut out = Vec::with_capacity(capacity);
    for row in rows.sequence_values::<Table>() {
        let row = row?;
        let [x, y, w, h] = [row.get::<i32>(1)?, row.get(2)?, row.get(3)?, row.get(4)?];
        let label: LuaString = row.get(5)?;
        line(&mut out, &label.to_str()?, [x, y, w, h], row.get(6)?);
    }
    Ok((out, charge))
}

pub fn line(out: &mut Vec<Quad>, label: &str, [x, y, w, h]: [i32; 4], rgba: u32) {
    let clip = [x, y, x + w, y + h];
    out.push(Quad {
        image: Image::Sprite(1, [1, 1, 1, 1]),
        dst: [x, y, w, h],
        rgba,
        clip,
    });
    for (i, ch) in label.chars().take((w.max(0) / 8) as usize).enumerate() {
        if ch == ' ' || ch.is_ascii_control() {
            continue;
        }
        out.push(Quad {
            image: Image::Glyph(LABEL_FONT, ch as u32),
            dst: [x + 8 + i as i32 * 8, y + (h - 8) / 2, 8, 8],
            rgba: 0xe2eeffff,
            clip,
        });
    }
}
