//! Cartridge bitmap fonts. The sorted directory and glyph runs stay in the
//! decoded section after upload. Each lookup borrows a run, never the PNG.
use toml_edit::Item;

const HEADER: usize = 20;
const ROW: usize = 32;

pub(super) fn encode(item: &Item) -> Result<Vec<u8>, String> {
    let fonts = item
        .as_table()
        .filter(|table| !table.is_empty())
        .ok_or("fonts: expected at least one [fonts.<id>] table")?;
    let mut faces = Vec::new();
    for (key, value) in fonts {
        let id = key
            .parse::<u32>()
            .ok()
            .filter(|id| *id >= 3 && id.to_string() == key)
            .ok_or_else(|| format!("fonts.{key}: use a canonical decimal font ID from 3"))?;
        let table = value
            .as_table_like()
            .filter(|table| !table.is_empty())
            .ok_or_else(|| {
                format!("fonts.{id}: expected a table with atlas, line_height, baseline and glyphs")
            })?;
        for field in table.iter().map(|(field, _)| field) {
            if !matches!(field, "atlas" | "line_height" | "baseline" | "glyphs") {
                return Err(format!("fonts.{id}.{field}: unexpected field"));
            }
        }
        let number = |field: &str| {
            table
                .get(field)
                .and_then(Item::as_integer)
                .and_then(|n| u32::try_from(n).ok())
                .ok_or_else(|| format!("fonts.{id}.{field}: expected a nonnegative integer"))
        };
        let atlas = number("atlas")?;
        let line = number("line_height")?;
        let baseline = number("baseline")?;
        if line == 0 || line > i32::MAX as u32 || baseline > line {
            return Err(format!(
                "fonts.{id}: use a positive line_height and a baseline in 0..=line_height"
            ));
        }
        let glyph_table = table
            .get("glyphs")
            .and_then(Item::as_table_like)
            .ok_or_else(|| format!("fonts.{id}: expected a glyphs table"))?;
        let mut glyphs = Vec::new();
        for (key, value) in glyph_table.iter() {
            let mut chars = key.chars();
            let cp = match (chars.next(), chars.next()) {
                (Some(ch), None) if ch != '\r' && ch != '\n' => ch as u32,
                _ => {
                    return Err(format!(
                        "fonts.{id}.glyphs.{key:?}: key must be one Unicode scalar except CR and LF"
                    ));
                }
            };
            let invalid = || {
                format!(
                    "fonts.{id}.glyphs.{key:?}: use [advance], [advance, x, y, w, h] or [advance, x, y, w, h, dx, dy]"
                )
            };
            let array = value
                .as_array()
                .filter(|a| matches!(a.len(), 1 | 5 | 7))
                .ok_or_else(invalid)?;
            let mut row = [0_u32; 8];
            row[0] = cp;
            for (i, v) in array.iter().enumerate() {
                let n = v
                    .as_integer()
                    .and_then(|x| i32::try_from(x).ok())
                    .ok_or_else(invalid)?;
                if (i < 5 && n < 0) || (matches!(i, 3 | 4) && n == 0) {
                    return Err(invalid());
                }
                row[i + 1] = n as u32;
            }
            if array.len() == 5 {
                row[7] = (-(row[5] as i32)) as u32;
            }
            glyphs.push(row);
        }
        glyphs.sort_unstable_by_key(|row| row[0]);
        faces.push(([id, atlas, line, baseline], glyphs));
    }
    faces.sort_unstable_by_key(|(row, _)| row[0]);
    let mut out = u32::try_from(faces.len())
        .map_err(|_| "too many fonts")?
        .to_le_bytes()
        .to_vec();
    let mut total = 0u32;
    for (row, glyphs) in &faces {
        total = total
            .checked_add(u32::try_from(glyphs.len()).map_err(|_| "too many glyphs")?)
            .ok_or("too many glyphs")?;
        out.extend(
            row.iter()
                .copied()
                .chain([total])
                .flat_map(u32::to_le_bytes),
        );
    }
    for (_, glyphs) in faces {
        out.extend(glyphs.into_iter().flatten().flat_map(u32::to_le_bytes));
    }
    Ok(out)
}

fn word(row: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(row[at * 4..][..4].try_into().unwrap())
}

struct Table<'a> {
    faces: &'a [[u8; HEADER]],
    glyphs: &'a [[u8; ROW]],
}

impl<'a> Table<'a> {
    fn read(data: &'a [u8]) -> Option<Self> {
        let (count, data) = data.split_first_chunk::<4>()?;
        let size = (u32::from_le_bytes(*count) as usize).checked_mul(HEADER)?;
        let (faces, glyphs) = data.split_at_checked(size)?;
        let (glyphs, rest) = glyphs.as_chunks::<ROW>();
        (size != 0 && rest.is_empty()).then_some(Self {
            faces: faces.as_chunks().0,
            glyphs,
        })
    }

    fn face(&self, i: usize) -> Option<Face<'a>> {
        let header = &self.faces[i];
        let start = if i == 0 {
            0
        } else {
            word(&self.faces[i - 1], 4) as usize
        };
        let end = word(header, 4) as usize;
        Some(Face {
            atlas: word(header, 1),
            height: word(header, 2) as i32,
            baseline: word(header, 3) as i32,
            glyphs: self.glyphs.get(start..end)?,
        })
    }
}

pub(super) fn costs(data: &[u8]) -> impl Iterator<Item = (u32, u32, usize, usize)> + '_ {
    Table::read(data).into_iter().flat_map(|table| {
        table.faces.iter().enumerate().map(move |(i, header)| {
            let face = table.face(i).expect("validated font");
            let glyphs = face.glyphs.len();
            (word(header, 0), face.atlas, glyphs, HEADER + ROW * glyphs)
        })
    })
}

// The exporter collects the minimum size of each sheet. The reader checks
// those same rectangles against the decoded sheets before starting Game.
pub(super) fn check(
    data: &[u8],
    mut sheet: impl FnMut(u32, [u32; 2]) -> bool,
) -> Result<(), &'static str> {
    let table = Table::read(data).ok_or("invalid bitmap font directory")?;
    let mut last = 2;
    for (i, header) in table.faces.iter().enumerate() {
        let id = word(header, 0);
        let face = table.face(i).ok_or("invalid glyph range")?;
        if id <= last || face.height <= 0 || !(0..=face.height).contains(&face.baseline) {
            return Err("invalid font ID, line height or baseline");
        }
        last = id;
        let mut previous = None;
        let mut needed = [0, 0];
        for row in face.glyphs {
            let code = word(row, 0);
            if previous >= Some(code) || matches!(char::from_u32(code), None | Some('\n' | '\r')) {
                return Err("invalid or unordered bitmap character");
            }
            previous = Some(code);
            let glyph = Glyph::read(row);
            let [x, y, w, h] = glyph.src;
            if glyph.advance < 0
                || (w == 0 || h == 0) && (glyph.src != [0; 4] || glyph.offset != [0; 2])
            {
                return Err("invalid glyph metrics");
            }
            for (dim, end) in needed.iter_mut().zip([x.checked_add(w), y.checked_add(h)]) {
                *dim = (*dim).max(end.ok_or("glyph rectangle overflow")?);
            }
        }
        if face.lookup('?').is_none_or(|g| g.src[2] == 0) {
            return Err("each font needs a '?' fallback with a source rectangle");
        }
        if !sheet(face.atlas, needed) {
            return Err("bitmap fonts need a declared atlas with space for every glyph");
        }
    }
    if word(table.faces.last().unwrap(), 4) as usize != table.glyphs.len() {
        return Err("unused bitmap glyphs");
    }
    Ok(())
}

pub(crate) struct Face<'a> {
    pub atlas: u32,
    pub height: i32,
    pub baseline: i32,
    glyphs: &'a [[u8; ROW]],
}

pub(crate) struct Glyph {
    pub advance: i32,
    pub src: [u32; 4],
    pub offset: [i32; 2],
}

impl Glyph {
    fn read(row: &[u8; ROW]) -> Self {
        Self {
            advance: word(row, 1) as i32,
            src: std::array::from_fn(|i| word(row, i + 2)),
            offset: [word(row, 6) as i32, word(row, 7) as i32],
        }
    }
}

impl<'a> Face<'a> {
    pub fn find(data: &'a [u8], id: u32) -> Option<Self> {
        let table = Table::read(data)?;
        let index = table
            .faces
            .binary_search_by_key(&id, |row| word(row, 0))
            .ok()?;
        table.face(index)
    }

    fn lookup(&self, ch: char) -> Option<Glyph> {
        let index = self
            .glyphs
            .binary_search_by_key(&(ch as u32), |row| word(row, 0))
            .ok()?;
        Some(Glyph::read(&self.glyphs[index]))
    }

    pub fn glyph(&self, ch: char) -> Glyph {
        self.lookup(ch)
            .or_else(|| self.lookup('?'))
            .expect("admitted fallback")
    }
}
