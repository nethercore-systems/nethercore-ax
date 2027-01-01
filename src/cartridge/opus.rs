//! Borrowed 48 kHz Opus packet views. No decoder state or file handles.
use super::{tracker, valid_id};
use sha2::{Digest, Sha256};
use std::ops::Range;

type Check<T> = Result<T, &'static str>;
pub(super) const SCRATCH: usize = 255 * (32 + 4) + size_of::<Sha256>() + 256;
/// Frames per encoded packet on the 48 kHz playback timeline.
pub const STEP: u32 = 960;

pub(super) fn packet(data: &[u8], channels: u8) -> Check<()> {
    // RFC 6716 table 2: one nonempty 20 ms frame, no channel switching.
    if !(2..=1276).contains(&data.len())
        || data[0] & 3 != 0
        || (data[0] >> 2 & 1) + 1 != channels
        || !matches!(data[0] >> 3, 1 | 5 | 9 | 13 | 15 | 19 | 23 | 27 | 31)
    {
        return Err("expected a single 20 ms Opus frame matching the declared channels");
    }
    Ok(())
}

fn take<'a>(bytes: &mut &'a [u8], n: usize) -> Check<&'a [u8]> {
    bytes.split_off(..n).ok_or("truncated Opus record")
}
fn word(bytes: &[u8]) -> u32 {
    u32::from_le_bytes(bytes[..4].try_into().unwrap())
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
#[repr(u8)]
pub enum Usage {
    Music = 1,
    Dialogue,
    Ambience,
}

#[derive(Clone, Debug)]
pub struct Stream<'a> {
    pub usage: Usage,
    pub loop_frames: Option<Range<u32>>,
    pub channels: u8,
    pub pre_skip: u16,
    pub frames: u32,
    offsets: &'a [u8],
    data: &'a [u8],
}

impl<'a> Stream<'a> {
    pub fn packet_count(&self) -> usize {
        self.offsets.len() / 4 - 1
    }
    pub fn packet(&self, index: usize) -> Option<&'a [u8]> {
        if index >= self.packet_count() {
            return None;
        }
        let pair = &self.offsets[index * 4..];
        self.data
            .get(word(pair) as usize..word(&pair[4..]) as usize)
    }
    /// First packet for a fresh decoder and frames to discard from that packet's
    /// start. RFC 7845 §4.6: roll back 80 ms, or start at BOS for early seeks.
    pub fn seek(&self, frame: u32) -> Option<(usize, u32)> {
        if frame >= self.frames {
            return None;
        }
        let target = frame.checked_add(u32::from(self.pre_skip))?;
        let first = if frame < 3840 {
            0
        } else {
            (target - 3840) / STEP
        };
        Some((first as usize, target - first * STEP))
    }
}

fn row<'a>(bytes: &mut &'a [u8]) -> Check<(&'a str, usize, Usage, Range<u32>)> {
    let len = take(bytes, 1)?[0];
    let id = std::str::from_utf8(take(bytes, len.into())?).map_err(|_| "invalid stream ID")?;
    let fields = take(bytes, 10)?;
    let usage = match fields[1] {
        1 => Usage::Music,
        2 => Usage::Dialogue,
        3 => Usage::Ambience,
        _ => return Err("invalid stream usage"),
    };
    Ok((
        id,
        fields[0] as usize,
        usage,
        word(&fields[2..])..word(&fields[6..]),
    ))
}

fn payload<'a>(bytes: &mut &'a [u8]) -> Check<&'a [u8]> {
    let len = word(take(bytes, 4)?) as usize;
    take(bytes, len)
}
fn view(mut bytes: &[u8], usage: Usage, range: Range<u32>) -> Check<Stream<'_>> {
    let header = take(&mut bytes, 11)?;
    let count = word(&header[7..]);
    let size = count
        .checked_add(1)
        .and_then(|n| n.checked_mul(4))
        .ok_or("invalid Opus index size")?;
    let offsets = take(&mut bytes, size as usize)?;
    Ok(Stream {
        usage,
        loop_frames: (range != (0..0)).then_some(range),
        channels: header[0],
        pre_skip: u16::from_le_bytes([header[1], header[2]]),
        frames: word(&header[3..]),
        offsets,
        data: bytes,
    })
}

pub(super) fn directory<'a>(
    bytes: &mut &'a [u8],
    mut visit: impl FnMut(&'a str, usize, Usage, Range<u32>, usize),
) -> Check<()> {
    let count = take(bytes, 1)?[0];
    for _ in 0..count {
        let before = bytes.len();
        let (id, index, usage, range) = row(bytes)?;
        visit(id, index, usage, range, before - bytes.len());
    }
    Ok(())
}

pub(super) const DELTA: &[u8; 4] = b"AXO1";

pub(super) enum Index {
    Lengths,
    Offsets,
}

// Walk only physical payloads. Directory aliases keep their own usage
// and loop bounds. The normal admission checks run on cumulative offsets.
pub(super) fn convert(bank: &mut [u8], to: Index) -> Check<()> {
    let mut tail = &bank[..];
    let mut owners = 0;
    directory(&mut tail, |_, idx, _, _, _| {
        owners += usize::from(idx == owners)
    })?;
    let mut at = bank.len() - tail.len();
    for _ in 0..owners {
        let mut tail = &bank[at..];
        let stream = view(payload(&mut tail)?, Usage::Music, 0..0)?;
        at = bank.len() - tail.len();
        let end = at - stream.data.len();
        let start = end - stream.offsets.len();
        let mut previous = 0u32;
        for item in bank[start..end].chunks_exact_mut(4) {
            let value = word(item);
            let (out, next) = match to {
                Index::Lengths => (
                    value.checked_sub(previous).ok_or("invalid Opus offset")?,
                    value,
                ),
                Index::Offsets => {
                    let sum = previous.checked_add(value).ok_or("Opus index overflow")?;
                    (sum, sum)
                }
            };
            item.copy_from_slice(&out.to_le_bytes());
            previous = next;
        }
    }
    if at != bank.len() {
        return Err("trailing Opus bytes");
    }
    Ok(())
}

pub(super) struct Entry<'a> {
    pub id: &'a str,
    pub stream: Stream<'a>,
    pub alias: Option<&'a str>,
    pub stored: usize,
}

// The validated directory precedes the payloads, in first-use order. Keep only
// borrowed slices while walking it. Aliases can set their own usage and loop.
pub(super) fn entries(mut bytes: &[u8]) -> impl ExactSizeIterator<Item = Entry<'_>> {
    let (count, mut rows) = bytes.split_first().map_or((0, &[][..]), |(&n, b)| (n, b));
    if count != 0 {
        directory(&mut bytes, |_, _, _, _, _| {}).expect("validated stream directory");
    }
    let mut owners = [None; 255];
    (0..count).map(move |_| {
        let start = rows.len();
        let (id, index, usage, range) = row(&mut rows).expect("validated stream row");
        let mut stored = start - rows.len();
        let (body, alias) = if let Some((owner, body)) = owners[index] {
            (body, Some(owner))
        } else {
            let body = payload(&mut bytes).expect("validated stream payload");
            stored += 4 + body.len();
            owners[index] = Some((id, body));
            (body, None)
        };
        Entry {
            id,
            alias,
            stored,
            stream: view(body, usage, range).expect("validated Opus index"),
        }
    })
}

pub(super) fn validate(mut bytes: &[u8], mesh: &[&str], trackers: &tracker::Plan<'_>) -> Check<()> {
    let mut names = trackers.names().peekable();
    let count = take(&mut bytes, 1)?[0];
    if count == 0 {
        return Err("empty stream directory");
    }
    let mut ends = [0u32; 255];
    let mut previous = "";
    let mut unique = 0;
    for _ in 0..count {
        let (id, index, _, range) = row(&mut bytes)?;
        // Both tables have ascending IDs. Visit each tracker at most once.
        while names.next_if(|name| *name < id).is_some() {}
        if !valid_id(id)
            || id <= previous
            || index > unique
            || mesh.binary_search(&id).is_ok()
            || names.peek() == Some(&id)
        {
            return Err("invalid or duplicate stream ID or index");
        }
        previous = id;
        unique += usize::from(index == unique);
        if range != (0..0) && range.is_empty() {
            return Err("invalid stream loop");
        }
        ends[index] = ends[index].max(range.end);
    }
    let mut seen = [[0u8; 32]; 255];
    for i in 0..unique {
        let body = payload(&mut bytes)?;
        let hash: [u8; 32] = Sha256::digest(body).into();
        if seen[..i].contains(&hash) {
            return Err("duplicate Opus payload; share one index");
        }
        seen[i] = hash;
        let s = view(body, Usage::Music, 0..0)?;
        let end = u64::from(s.frames) + u64::from(s.pre_skip);
        if s.frames == 0
            || end > u64::from(u32::MAX)
            || s.pre_skip >= 960
            || ends[i] > s.frames
            || end.div_ceil(960) != s.packet_count() as u64
            || word(s.offsets) != 0
            || word(s.offsets.last_chunk::<4>().unwrap()) as usize != s.data.len()
        {
            return Err("invalid Opus duration, loop or index");
        }
        for n in 0..s.packet_count() {
            packet(s.packet(n).ok_or("invalid Opus packet offset")?, s.channels)?;
        }
    }
    if !bytes.is_empty() {
        return Err("trailing Opus bytes");
    }
    Ok(())
}
