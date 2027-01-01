//! Immutable short recordings. A directory row can share another row's PCM
//! while keeping its own logical ID and loop.
use super::{
    MAX_ID_BYTES,
    budget::{Budgets, Pool},
    codec, opus, qoa, tracker, valid_id,
};
use sha2::{Digest, Sha256};
use std::ops::Range;

pub(super) const VERSION: u8 = 1;
pub(super) const SCRATCH: usize =
    size_of::<Sha256>() + 2 * 32 + qoa::MAX_FRAME_BYTES + codec::STREAM_SCRATCH;
const INVALID: &str = "invalid sample directory";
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

#[derive(Clone, Copy, Default)]
pub(super) struct Directory<'a> {
    pub count: usize,
    pub rows: &'a [u8],
}

pub(super) fn directory(bytes: &[u8]) -> Check<Directory<'_>> {
    if bytes.is_empty() {
        return Ok(Directory::default());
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
    Ok(Directory { count: n, rows })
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

    pub fn plan(
        directory: Directory<'_>,
        max_pcm: usize,
        meshes: &[&str],
        streams: &[u8],
        trackers: &tracker::Plan<'_>,
    ) -> codec::Decoded<(Self, usize)> {
        let mut bank = Self::default();
        if directory.count == 0 {
            return Ok((bank, 0));
        }
        bank.entries.try_reserve_exact(directory.count)?;
        match bank.plan_rows(directory, max_pcm, meshes, streams, trackers) {
            Ok(len) => Ok((bank, len * 2)),
            Err(error) => {
                // Keep file order even when a later row failed before we
                // decoded an earlier owner. Only malformed banks take this path.
                bank.check_blocks(directory.rows)?;
                Err(error)
            }
        }
    }

    fn plan_rows(
        &mut self,
        directory: Directory<'_>,
        max_pcm: usize,
        meshes: &[&str],
        mut streams: &[u8],
        trackers: &tracker::Plan<'_>,
    ) -> codec::Decoded<usize> {
        let mut rows = directory.rows;
        let mut len = 0usize;
        let mut last = "";
        let mut decoder = codec::Streams::new()?;
        for i in 0..directory.count {
            let size = usize::from(*rows.split_off_first().ok_or(INVALID)?);
            let id =
                std::str::from_utf8(rows.split_off(..size).ok_or(INVALID)?).map_err(|_| INVALID)?;
            if !valid_id(id) || id <= last || meshes.binary_search(&id).is_ok() {
                return Err(INVALID.into());
            }
            last = id;
            let owner = word(&mut rows)?;
            let range = word(&mut rows)?..word(&mut rows)?;
            let mut name = [0; MAX_ID_BYTES];
            name[..size].copy_from_slice(id.as_bytes());
            let entry = if owner as usize == i {
                let bytes_len = word(&mut rows)? as usize;
                let at = directory.rows.len() - rows.len();
                let body = rows.split_off(..bytes_len).ok_or(INVALID)?;
                let (size, stream) = decoder.open(body)?;
                let format = qoa::header(stream, max_pcm - len)?;
                if size != format.encoded_len() {
                    return Err(qoa::INVALID.into());
                }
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
                let original = self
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
            let bad_loop = entry.range != (0..0)
                && (entry.range.is_empty() || entry.range.end > entry.format.frames);
            self.entries.push(entry);
            if bad_loop {
                return Err("invalid sample loop".into());
            }
        }
        if !rows.is_empty() {
            return Err("trailing sample bytes".into());
        }
        let mut overlap = false;
        if !streams.is_empty() {
            opus::directory(&mut streams, |id, _, _, _, _| {
                overlap |= self.index(id).is_some()
            })?;
        }
        if overlap || trackers.names().any(|id| self.index(id).is_some()) {
            return Err("sample ID already used by stream or tracker".into());
        }
        Ok(len)
    }

    pub fn check_blocks(&self, rows: &[u8]) -> codec::Decoded<()> {
        decode_range(&self.entries, rows, None)
    }

    pub fn decode(
        &mut self,
        rows: &[u8],
        pcm_bytes: usize,
        parallel: Option<&Budgets>,
    ) -> codec::Decoded<()> {
        self.pcm.try_reserve_exact(pcm_bytes / 2)?;
        self.pcm.resize(pcm_bytes / 2, 0);
        if let Some(budgets) = parallel
            && self.pcm.len() >= 2 * MIN_SAMPLES
            && self.entries.len() > 1
        {
            let workers = (self.pcm.len() / MIN_SAMPLES)
                .min(4)
                .min(1 + budgets.remaining(Pool::Temporary) / WORKER)
                .min(std::thread::available_parallelism().map_or(1, usize::from));
            if workers > 1 {
                return decode_parts(&self.entries, rows, &mut self.pcm, workers, budgets);
            }
        }
        decode_range(&self.entries, rows, Some(&mut self.pcm))
    }
}

// One decoder belongs to the reader. Each extra worker borrows its own
// window and stack only for the duration of this load.
const STACK: usize = 256 << 10;
const WORKER: usize = STACK + SCRATCH;
const MIN_SAMPLES: usize = (1 << 20) / size_of::<i16>();

fn decode_parts(
    entries: &[Entry],
    rows: &[u8],
    pcm: &mut [i16],
    workers: usize,
    budgets: &Budgets,
) -> codec::Decoded<()> {
    // Keep all reservations on the loading thread. Split only at an owner
    // and balance by output size so aliases cannot create extra workers.
    if workers > 1 && pcm.len() >= 2 * MIN_SAMPLES {
        let first = &entries[0];
        let goal = pcm.len() / workers;
        let split = entries
            .iter()
            .enumerate()
            .skip(1)
            .filter(|(i, e)| e.owner == first.owner + *i as u32)
            .map(|(i, e)| (i, (e.start - first.start) as usize))
            .filter(|&(_, at)| at >= MIN_SAMPLES && pcm.len() - at >= MIN_SAMPLES)
            .min_by_key(|&(_, at)| at.abs_diff(goal));
        if let Some((row, at)) = split
            && let Ok(_scratch) = budgets.reserve(Pool::Temporary, WORKER)
        {
            let (prefix, tail) = pcm.split_at_mut(at);
            let result = std::thread::scope(|scope| {
                let earlier = std::thread::Builder::new()
                    .stack_size(STACK)
                    .spawn_scoped(scope, || decode_range(&entries[..row], rows, Some(prefix)))
                    .ok()?;
                let later = decode_parts(&entries[row..], rows, tail, workers - 1, budgets);
                // Both ranges finish. Report faults in directory order.
                Some(earlier.join().expect("sample decoder").and(later))
            });
            if let Some(result) = result {
                return result;
            }
        }
    }
    // A small or indivisible range, or an unavailable worker.
    decode_range(entries, rows, Some(pcm))
}

fn decode_range(entries: &[Entry], rows: &[u8], mut pcm: Option<&mut [i16]>) -> codec::Decoded<()> {
    let Some(first) = entries.first() else {
        return Ok(());
    };
    let mut decoder = codec::Streams::new()?;
    for (i, e) in entries.iter().enumerate() {
        if e.owner != first.owner + i as u32 {
            continue;
        }
        let start = (e.start - first.start) as usize;
        let n = e.format.pcm_len();
        let (_, stream) = decoder.open(&rows[e.encoded.start as usize..e.encoded.end as usize])?;
        qoa::read(
            stream,
            n,
            pcm.as_deref_mut().map(|p| &mut p[start..start + n]),
        )?;
    }
    Ok(())
}

#[test]
fn split_only_at_owners_and_release_each_worker() {
    // Repeat an independently seeded frame to cross the worker threshold
    // without a large fixture or a long encode in the test suite.
    let mut format = qoa::Format {
        rate: 48000,
        channels: 1,
        frames: 5120,
    };
    let mut raw = Vec::new();
    qoa::encode(
        format,
        |bytes| {
            raw.extend_from_slice(bytes);
            Ok(())
        },
        |pcm| {
            pcm.fill(1234);
            Ok(())
        },
    )
    .unwrap();
    let repeats = MIN_SAMPLES.div_ceil(format.pcm_len());
    let frame = raw[8..].to_vec();
    format.frames *= repeats as u32;
    raw[4..8].copy_from_slice(&format.frames.to_be_bytes());
    for _ in 1..repeats {
        raw.extend_from_slice(&frame);
    }
    let mut rows = Vec::new();
    codec::encode(&mut rows, &[&raw]).unwrap();
    let n = format.pcm_len();
    let first = Entry {
        name: [0; MAX_ID_BYTES],
        format,
        owner: 0,
        start: 0,
        encoded: 0..rows.len() as u32,
        range: 0..0,
    };
    let mut entries = vec![first; 4];
    entries[2].owner = 2;
    entries[2].start = n as u32;
    let mut pcm = vec![0; n * 2];
    for limit in [WORKER - 1, WORKER] {
        let budgets = Budgets::new(limit);
        pcm.fill(0);
        decode_parts(&entries, &rows, &mut pcm, 4, &budgets).unwrap();
        assert_eq!(budgets.usage(Pool::Temporary).peak, limit / WORKER * WORKER);
        assert_eq!(budgets.usage(Pool::Temporary).live, 0);
        assert_ne!(pcm[0], 0);
        assert_eq!(pcm[..n], pcm[n..]);
    }

    // The later owner fails immediately. An earlier owner's malformed
    // final block still takes precedence.
    let offset = rows.len();
    let last = raw.len() - frame.len();
    raw[last] = 0;
    codec::encode(&mut rows, &[&raw]).unwrap();
    entries[0].encoded = offset as u32..rows.len() as u32;
    entries[2].encoded = 0..1;
    let budgets = Budgets::new(WORKER);
    assert!(matches!(
        decode_parts(&entries, &rows, &mut pcm, 2, &budgets),
        Err(codec::DecodeError::Invalid(qoa::INVALID))
    ));
    assert_eq!(budgets.usage(Pool::Temporary).live, 0);
}
