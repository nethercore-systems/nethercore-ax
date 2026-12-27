//! Shared Luau widget rows to clipped AX canvas commands.
use ax_core::cartridge::budget::{Budgets, Pool, Reservation};
use ax_graphics::canvas::{Image, LABEL_FONT, Quad};
use mlua::{LuaString, Table};

pub fn paint(rows: Table, budgets: &Budgets) -> mlua::Result<(Vec<Quad>, Reservation<'_>)> {
    // Each panel supplies either a single fill or its sliced background.
    let mut capacity = 0;
    for row in rows.clone().sequence_values::<Table>() {
        let row = row?;
        let label: LuaString = row.get(5)?;
        let panels = row
            .get::<Option<Table>>("parts")?
            .map_or(1, |parts| parts.raw_len());
        capacity += panels + label.as_bytes().len().min(row.get::<usize>(3)? / 8);
    }
    let charge = budgets
        .reserve(Pool::Temporary, capacity * size_of::<Quad>())
        .map_err(|_| mlua::Error::runtime("Canvas exceeds temporary budget"))?;
    let mut out = Vec::with_capacity(capacity);
    for row in rows.sequence_values::<Table>() {
        let row = row?;
        let [x, y, w, h] = [row.get::<i32>(1)?, row.get(2)?, row.get(3)?, row.get(4)?];
        let label: LuaString = row.get(5)?;
        let rect = [x, y, w, h];
        let clip = [x, y, x + w, y + h];
        let ink = row.get::<Option<u32>>("ink")?;
        if let Some(parts) = row.get::<Option<Table>>("parts")? {
            for part in parts.sequence_values::<Table>() {
                let p = part?;
                panel(
                    &mut out,
                    [p.get(1)?, p.get(2)?, p.get(3)?, p.get(4)?],
                    clip,
                    p.get(5)?,
                );
            }
        } else if ink.is_none() {
            line(&mut out, &label.to_str()?, rect, row.get(6)?);
            continue;
        }
        let size = if row.get::<Option<i32>>("size")? == Some(16) {
            16
        } else {
            8
        };
        let ink = ink.unwrap_or(0xe2eeffff);
        let detail = row.get::<Option<[u32; 2]>>("detail")?;
        text(&mut out, &label.to_str()?, rect, size, ink, detail);
    }
    Ok((out, charge))
}

pub fn line(out: &mut Vec<Quad>, label: &str, [x, y, w, h]: [i32; 4], rgba: u32) {
    let clip = [x, y, x + w, y + h];
    panel(out, [x, y, w, h], clip, rgba);
    text(out, label, [x, y, w, h], 8, 0xe2eeffff, None);
}

fn panel(out: &mut Vec<Quad>, dst: [i32; 4], clip: [i32; 4], rgba: u32) {
    if rgba != 0 {
        out.push(Quad {
            image: Image::Sprite(1, [1, 1, 1, 1]),
            dst,
            rgba,
            clip,
        });
    }
}

fn text(
    out: &mut Vec<Quad>,
    label: &str,
    [x, y, w, h]: [i32; 4],
    size: i32,
    ink: u32,
    detail: Option<[u32; 2]>,
) {
    let clip = [x, y, x + w, y + h];
    for (i, ch) in label.chars().take((w.max(0) / size) as usize).enumerate() {
        if ch == ' ' || ch.is_ascii_control() {
            continue;
        }
        out.push(Quad {
            image: Image::Glyph(LABEL_FONT, ch as u32),
            dst: [x + 8 + i as i32 * size, y + (h - size) / 2, size, size],
            rgba: match detail {
                Some([start, color]) if i >= start as usize => color,
                _ => ink,
            },
            clip,
        });
    }
}
