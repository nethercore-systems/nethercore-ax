//! Envelope 11. The directory survives upload, the cube pixels do not.
use sha2::{Digest, Sha256};

pub(super) struct Plan<'a> {
    pub directory: &'a [u8],
    pub stream: &'a [u8],
    pub pixels: usize,
}

// Six RGBA8 faces per level, from the sharp image through 4×4.
// No untrusted offsets, pitch or independently varying face dimensions.
pub(super) fn bytes(side: u32) -> Option<usize> {
    if !side.is_power_of_two() || side < 8 {
        return None;
    }
    let area = u64::from(side).pow(2);
    ((area.checked_mul(4)? - 16) / 3)
        .checked_mul(24)?
        .try_into()
        .ok()
}

// An ordinary directory starts with a positive ID length. A zero marker
// selects fixed-size slots followed by the same ordered names. Lookups
// of earlier owners take constant time and never follow chains.
const SLOT: usize = 6;

pub(super) struct Entry<'a> {
    pub id: &'a str,
    pub side: u32,
    pub offset: usize,
    pub owner: Option<usize>,
}

struct Directory<'a> {
    slots: Option<&'a [u8]>,
    names: &'a [u8],
    index: usize,
    pixels: usize,
}

fn slot(data: &[u8]) -> Option<(u32, usize)> {
    let (side, rest) = data.split_first_chunk::<2>()?;
    let (field, _) = rest.split_first_chunk::<4>()?;
    Some((
        u16::from_le_bytes(*side).into(),
        u32::from_le_bytes(*field) as usize,
    ))
}

impl<'a> Directory<'a> {
    fn read(data: &'a [u8]) -> Option<Self> {
        let (slots, names) = match data.strip_prefix(&[0]) {
            None => (None, data),
            Some(rest) => {
                let (len, body) = rest.split_first_chunk::<4>()?;
                let count = usize::try_from(u32::from_le_bytes(*len)).ok()?;
                let (table, names) = body.split_at_checked(count.checked_mul(SLOT)?)?;
                if count == 0 || names.is_empty() {
                    return None;
                }
                (Some(table), names)
            }
        };
        Some(Self {
            slots,
            names,
            index: 0,
            pixels: 0,
        })
    }

    fn next(&mut self) -> Option<Entry<'a>> {
        let (&len, rest) = self.names.split_first()?;
        let (name, tail) = rest.split_at_checked(usize::from(len))?;
        let id = std::str::from_utf8(name).ok()?;
        let (side, offset, owner) = if let Some(table) = self.slots {
            self.names = tail;
            let (side, field) = slot(table.get(self.index * SLOT..)?)?;
            if side == 0 {
                if field >= self.index {
                    return None;
                }
                let (side, offset) = slot(&table[field * SLOT..])?;
                if side == 0 {
                    return None;
                }
                (side, offset, Some(field))
            } else {
                (side, field, None)
            }
        } else {
            let (size, tail) = tail.split_first_chunk::<2>()?;
            self.names = tail;
            (u16::from_le_bytes(*size).into(), self.pixels, None)
        };
        if owner.is_none() {
            if offset != self.pixels {
                return None;
            }
            self.pixels = self.pixels.checked_add(bytes(side)?)?;
        }
        self.index += 1;
        Some(Entry {
            id,
            side,
            offset,
            owner,
        })
    }
}

pub(super) fn rows(directory: &[u8]) -> impl Iterator<Item = Entry<'_>> {
    let mut rows = Directory::read(directory).expect("admitted sky directory");
    std::iter::from_fn(move || rows.next())
}

pub(super) fn entries(directory: &[u8]) -> impl Iterator<Item = (&str, u32)> {
    rows(directory).map(|r| (r.id, r.side))
}

pub(super) fn plan(
    block: &[u8],
    mut taken: impl FnMut(&str) -> bool,
) -> Result<Plan<'_>, &'static str> {
    if block.is_empty() {
        return Ok(Plan {
            directory: &[],
            stream: &[],
            pixels: 0,
        });
    }
    let (body, digest) = block.split_last_chunk::<32>().ok_or("truncated sky")?;
    if Sha256::digest(body)[..] != *digest {
        return Err("sky checksum mismatch");
    }
    let (len, data) = body
        .split_first_chunk::<4>()
        .ok_or("missing sky directory")?;
    let (directory, stream) = data
        .split_at_checked(u32::from_le_bytes(*len) as usize)
        .filter(|(d, s)| !d.is_empty() && !s.is_empty())
        .ok_or("invalid sky directory")?;
    let mut rows = Directory::read(directory).ok_or("invalid sky directory")?;
    let mut prior = "";
    while !rows.names.is_empty() {
        let id = rows.next().ok_or("invalid sky entry or mip layout")?.id;
        if !super::valid_id(id) || id <= prior || taken(id) {
            return Err("invalid, duplicate or unordered sky ID");
        }
        prior = id;
    }
    if rows
        .slots
        .is_some_and(|table| rows.index * SLOT != table.len())
    {
        return Err("wrong number of sky names");
    }
    let pixels = rows.pixels;
    Ok(Plan {
        directory,
        stream,
        pixels,
    })
}

impl Plan<'_> {
    // Both music directories and the sky names are sorted.
    pub fn check_music(&self, mut streams: &[u8], mut trackers: &[u8]) -> Result<(), &'static str> {
        let checker = || {
            let mut names = entries(self.directory).peekable();
            move |id: &str| {
                while names.next_if(|&(name, _)| name < id).is_some() {}
                names.peek().is_some_and(|&(name, _)| name == id)
            }
        };
        let mut overlap = false;
        if !streams.is_empty() {
            let mut taken = checker();
            super::opus::directory(&mut streams, |id, _, _, _, _| overlap |= taken(id))?;
        }
        if !trackers.is_empty() {
            let mut taken = checker();
            super::tracker::directory(&mut trackers, |id, _| overlap |= taken(id))?;
        }
        if overlap {
            Err("sky ID already used by music")
        } else {
            Ok(())
        }
    }
}

#[test]
fn indexed_skies_require_direct_earlier_sources_and_contiguous_mips() {
    fn pixels(slots: &[(u16, u32)], names: &[u8]) -> Option<usize> {
        let mut block = vec![0u8; 5];
        block.extend((slots.len() as u32).to_le_bytes());
        for &(side, field) in slots {
            block.extend(side.to_le_bytes());
            block.extend(field.to_le_bytes());
        }
        block.extend(names);
        let len = (block.len() - 4) as u32;
        block[..4].copy_from_slice(&len.to_le_bytes());
        block.push(42); // The reader checks compression separately.
        block.extend(Sha256::digest(&block));
        plan(&block, |_| false).ok().map(|p| p.pixels)
    }
    let ids = b"\x01a\x01b\x01c";
    let n = bytes(8).unwrap() as u32;
    let valid = [(8, 0), (0, 0), (8, n)];
    assert_eq!(pixels(&valid, ids), Some(2 * n as usize));
    assert_eq!(pixels(&valid[..2], ids), None);
    assert_eq!(pixels(&valid, &ids[..4]), None);
    for bad in [
        [(0, 0), (8, 0), (8, n)],
        [(8, 0), (0, 1), (8, n)],
        [(8, 0), (0, 2), (8, n)],
        [(8, 0), (0, u32::MAX), (8, n)],
        [(8, 0), (0, 0), (0, 1)],
        [(8, 0), (0, 0), (8, n - 1)],
        [(8, 0), (0, 0), (8, n + 1)],
    ] {
        assert_eq!(pixels(&bad, ids), None);
    }
}
