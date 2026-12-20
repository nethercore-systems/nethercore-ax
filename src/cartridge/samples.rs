//! Immutable short recordings. A directory row can share another row's PCM
//! while keeping its own logical ID and loop.
use super::{MAX_ID_BYTES, opus, qoa, tracker, valid_id};
use sha2::{Digest, Sha256};
use std::ops::Range;

pub(super) const VERSION: u8 = 1;
pub(super) const SCRATCH: usize =
    size_of::<Sha256>() + 2 * 32 + qoa::MAX_FRAME_BYTES + super::codec::STREAM_SCRATCH;
const INVALID: &str = "invalid sample directory";
const ALLOC: &str = "cannot allocate sample bank";
type Check<T> = Result<T, &'static str>;

#[derive(Debug)]
pub struct Sample<'a> {
    pub id: &'a str,
    pub alias: Option<&'a str>,
    pub channels: u8,
    pub sample_rate: u32,
    pub frames: u32,
    pub loop_frames: Option<Range<u32>>,
    pub pcm: &'a [i16],
    pub(super) stored: usize,
}

#[derive(Clone)]
struct Entry {
    name: [u8; MAX_ID_BYTES],
    format: qoa::Format,
    owner: u32,
    start: u32,
    encoded: Range<u32>,
    range: Range<u32>,
}

impl Entry {
    fn id(&self) -> &str {
        let n = self
            .name
            .iter()
            .position(|&x| x == 0)
            .unwrap_or(MAX_ID_BYTES);
        std::str::from_utf8(&self.name[..n]).unwrap()
    }
}

pub(super) fn directory_bytes(count: usize) -> usize {
    count * size_of::<Entry>()
}

fn word(data: &mut &[u8]) -> Check<u32> {
    Ok(u32::from_le_bytes(
        data.split_off(..4).ok_or(INVALID)?.try_into().unwrap(),
    ))
}

pub(super) fn count(bytes: &[u8]) -> Check<usize> {
    if bytes.is_empty() {
        return Ok(0);
    }
    let (body, digest) = bytes.split_last_chunk::<32>().ok_or(INVALID)?;
    if body.first() != Some(&VERSION) || Sha256::digest(body)[..] != *digest {
        return Err("unsupported sample version or checksum mismatch");
    }
    let mut rows = &body[1..];
    let n = word(&mut rows)? as usize;
    if n == 0 || n > rows.len() / 14 {
        return Err(INVALID);
    }
    Ok(n)
}

#[derive(Default)]
pub(super) struct Bank {
    entries: Vec<Entry>,
    pcm: Vec<i16>,
}

impl Bank {
    pub fn index(&self, id: &str) -> Option<usize> {
        self.entries.binary_search_by(|e| e.id().cmp(id)).ok()
    }

    pub fn samples(&self) -> impl ExactSizeIterator<Item = Sample<'_>> {
        (0..self.entries.len()).map(|i| self.get(i))
    }

    pub fn get(&self, i: usize) -> Sample<'_> {
        let entry = &self.entries[i];
        let id = entry.id();
        let start = entry.start as usize;
        let owner = entry.owner as usize;
        Sample {
            id,
            alias: (i != owner).then(|| self.entries[owner].id()),
            channels: entry.format.channels,
            sample_rate: entry.format.rate,
            frames: entry.format.frames,
            loop_frames: (!entry.range.is_empty()).then(|| entry.range.clone()),
            pcm: &self.pcm[start..start + entry.format.pcm_len()],
            stored: 13
                + id.len()
                + if i == owner {
                    4 + entry.encoded.len()
                } else {
                    0
                },
        }
    }

    pub fn pcm_bytes(&self) -> usize {
        self.pcm.capacity() * 2
    }

    // Header, checksum, plausible count and directory reservation precede
    // this pass. No decoded samples are allocated until every row is valid.
    pub fn plan(
        bytes: &[u8],
        n: usize,
        max_pcm: usize,
        meshes: &[&str],
        mut streams: &[u8],
        mut trackers: &[u8],
    ) -> Check<(Self, usize)> {
        let mut bank = Self::default();
        if n == 0 {
            return Ok((bank, 0));
        }
        let mut rows = &bytes[5..bytes.len() - 32];
        let mut len = 0usize;
        bank.entries.try_reserve_exact(n).map_err(|_| ALLOC)?;
        let mut last = "";
        for i in 0..n {
            let size = usize::from(*rows.split_off_first().ok_or(INVALID)?);
            let id =
                std::str::from_utf8(rows.split_off(..size).ok_or(INVALID)?).map_err(|_| INVALID)?;
            if !valid_id(id) || id <= last || meshes.binary_search(&id).is_ok() {
                return Err(INVALID);
            }
            last = id;
            let owner = word(&mut rows)?;
            let range = word(&mut rows)?..word(&mut rows)?;
            let mut name = [0; MAX_ID_BYTES];
            name[..size].copy_from_slice(id.as_bytes());
            let entry = if owner as usize == i {
                let bytes_len = word(&mut rows)? as usize;
                let at = bytes.len() - 32 - rows.len();
                let body = rows.split_off(..bytes_len).ok_or(INVALID)?;
                let format = qoa::read(super::codec::stream(body)?, max_pcm - len, None)?;
                let start = len as u32;
                len = len.checked_add(format.pcm_len()).ok_or(INVALID)?;
                Entry {
                    name,
                    owner,
                    range,
                    format,
                    start,
                    encoded: at as u32..(at + bytes_len) as u32,
                }
            } else {
                let original = bank
                    .entries
                    .get(owner as usize)
                    .filter(|e| e.owner == owner)
                    .ok_or("invalid sample alias")?;
                Entry {
                    name,
                    range,
                    ..original.clone()
                }
            };
            if entry.range != (0..0)
                && (entry.range.is_empty() || entry.range.end > entry.format.frames)
            {
                return Err("invalid sample loop");
            }
            bank.entries.push(entry);
        }
        if !rows.is_empty() {
            return Err("trailing sample bytes");
        }
        let mut overlap = false;
        if !streams.is_empty() {
            opus::directory(&mut streams, |id, _, _, _, _| {
                overlap |= bank.index(id).is_some()
            })?;
        }
        if !trackers.is_empty() {
            tracker::directory(&mut trackers, |id, _| overlap |= bank.index(id).is_some())?;
        }
        if overlap {
            return Err("sample ID already used by stream or tracker");
        }
        Ok((bank, len * 2))
    }

    pub fn decode(&mut self, bytes: &[u8], pcm_bytes: usize) -> Check<()> {
        self.pcm
            .try_reserve_exact(pcm_bytes / 2)
            .map_err(|_| ALLOC)?;
        self.pcm.resize(pcm_bytes / 2, 0);
        for (i, e) in self.entries.iter().enumerate() {
            if i != e.owner as usize {
                continue;
            }
            let start = e.start as usize;
            qoa::read(
                super::codec::stream(&bytes[e.encoded.start as usize..e.encoded.end as usize])?,
                e.format.pcm_len(),
                Some(&mut self.pcm[start..start + e.format.pcm_len()]),
            )?;
        }
        Ok(())
    }
}
