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

fn row<'a>(data: &mut &'a [u8]) -> Option<(&'a str, u32)> {
    let (&len, rest) = data.split_first()?;
    let (name, rest) = rest.split_at_checked(usize::from(len))?;
    let (size, rest) = rest.split_first_chunk::<2>()?;
    *data = rest;
    Some((
        std::str::from_utf8(name).ok()?,
        u16::from_le_bytes(*size).into(),
    ))
}

pub(super) fn entries(mut directory: &[u8]) -> impl Iterator<Item = (&str, u32)> {
    std::iter::from_fn(move || row(&mut directory))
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
    let mut rows = directory;
    let mut prior = "";
    let mut pixels = 0usize;
    while !rows.is_empty() {
        let (id, side) = row(&mut rows).ok_or("truncated sky entry")?;
        if !super::valid_id(id) || id <= prior || taken(id) {
            return Err("invalid, duplicate or unordered sky ID");
        }
        prior = id;
        pixels = pixels
            .checked_add(bytes(side).ok_or("invalid sky mip layout")?)
            .ok_or("sky length overflow")?;
    }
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
