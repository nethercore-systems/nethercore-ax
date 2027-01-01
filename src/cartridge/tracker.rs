//! Structural admission only. Never resolve sample names or interpret effects.
use super::{codec, valid_id};
use sha2::{Digest, Sha256};

type Check<T = ()> = Result<T, &'static str>;

fn take<'a>(data: &mut &'a [u8], n: usize) -> Check<&'a [u8]> {
    data.split_off(..n).ok_or("truncated tracker data")
}
fn byte(data: &mut &[u8]) -> Check<u8> {
    Ok(take(data, 1)?[0])
}
fn word(b: &[u8], i: usize) -> usize {
    u16::from_le_bytes(b[i..i + 2].try_into().unwrap()) as usize
}
fn long(b: &[u8], i: usize) -> usize {
    u32::from_le_bytes(b[i..i + 4].try_into().unwrap()) as usize
}
fn end(data: &[u8]) -> Check {
    if data.is_empty() {
        Ok(())
    } else {
        Err("trailing tracker data")
    }
}

fn row<'a>(data: &mut &'a [u8]) -> Check<(&'a str, u8)> {
    let n = byte(data)?;
    let id = std::str::from_utf8(take(data, n.into())?).map_err(|_| "invalid tracker ID")?;
    Ok((id, byte(data)?))
}

// IDs in byte order, indices assigned at first use. The resident copy keeps
// the directory and length-prefixed native bytes, never a second alias copy.
fn directory(data: &mut &[u8], mesh: &[&str]) -> Check<u8> {
    let mut conflict = false;
    let count = byte(data)?;
    let mut previous = "";
    let mut unique = 0;
    for _ in 0..count {
        let (id, index) = row(data)?;
        if !valid_id(id) || id <= previous || index > unique {
            return Err("invalid tracker directory");
        }
        previous = id;
        unique += u8::from(index == unique);
        conflict |= mesh.binary_search(&id).is_ok();
    }
    if unique == 0 {
        return Err("empty tracker directory");
    }
    if conflict {
        return Err("duplicate mesh and tracker ID");
    }
    Ok(unique)
}

// Keep the two validated length words and one format byte with each native
// payload. Playback and inspection need no parallel metadata allocation.
pub(super) const HEADER: usize = 9;

pub(super) struct Entry<'a> {
    pub id: &'a str,
    pub index: usize,
    pub format: &'static str,
    pub stored: usize,
    pub bytes: &'a [u8],
}

// The native payloads follow the checked directory. Remember its end so
// catalog lookups never need another validation pass.
#[derive(Default)]
pub(super) struct Modules {
    pub bytes: Vec<u8>,
    directory_len: usize,
}

impl Modules {
    pub fn count(&self) -> usize {
        usize::from(self.bytes.first().copied().unwrap_or_default())
    }

    pub fn entries(&self) -> impl ExactSizeIterator<Item = Entry<'_>> {
        let (prefix, mut data) = self.bytes.split_at(self.directory_len);
        let mut rows = prefix.get(1..).unwrap_or_default();
        let mut payloads: Payloads = [&[]; 255];
        for body in &mut payloads {
            if data.is_empty() {
                break;
            }
            let n = HEADER + long(data, 0);
            *body = take(&mut data, n).unwrap();
        }
        (0..self.count()).map(move |_| {
            let (id, index) = row(&mut rows).expect("validated tracker row");
            let index = usize::from(index);
            let body = payloads[index];
            Entry {
                id,
                index,
                format: FORMATS[usize::from(body[8])].0,
                stored: long(body, 4),
                bytes: &body[HEADER..],
            }
        })
    }
}

// Use the same playable range for admission and Game seeks.
pub(super) fn orders_len(kind: &str, data: &[u8]) -> u32 {
    match kind {
        "MOD" => u32::from(data[950]),
        "XM" => word(data, 64) as u32,
        "IT" | "S3M" => {
            let (start, count) = if kind == "IT" { (192, 38) } else { (96, 36) };
            orders(&data[start..start + word(data, 32)], word(data, count))
                .expect("validated tracker orders")
        }
        _ => unreachable!("validated tracker type"),
    }
}

type Payloads<'a> = [&'a [u8]; u8::MAX as usize];
pub(super) const SCRATCH: usize = size_of::<Sha256>() + 64 + size_of::<Payloads>();

// decode drops its Zstd context before identify borrows the result. Even
// IT's section table, channel history and largest compressed block fit in
// the same temporary reservation. The directory stays live across both.
const _: () = assert!(size_of::<Sections>() + 2 * 64 + ax_tracker::IT_SCRATCH <= codec::SCRATCH);

// A zero native size cannot denote an independent module. AXT1 groups
// inflate into the same length + cost + format + native slots as before.
pub(super) const GROUP: &[u8; 4] = b"AXT1";
pub(super) const GROUP_LIMIT: usize = 8 << 20;
pub(super) const BAND: usize = 128 << 10;
const _: () = assert!(BAND <= codec::SCRATCH);
const INVALID: &str = "invalid packed tracker group";

pub(super) struct Group<'a> {
    pub count: usize,
    expanded: usize,
    frame: &'a [u8],
    predicted: bool,
}

impl<'a> Group<'a> {
    pub fn read(input: &'a [u8]) -> Check<Self> {
        let mut frame = input.strip_prefix(GROUP).ok_or(INVALID)?;
        let count = usize::from(byte(&mut frame)?);
        let predicted = match byte(&mut frame)? {
            0 if count > 1 => false,
            1 if count > 0 => true,
            _ => return Err(INVALID),
        };
        let expanded = codec::expanded(frame)?;
        if !(count * (HEADER + 1)..=GROUP_LIMIT).contains(&expanded) {
            return Err(INVALID);
        }
        Ok(Self {
            count,
            expanded,
            frame,
            predicted,
        })
    }

    // The decoder, inverse and native format checks borrow the same
    // scratch allowance in sequence. No second module bank is needed.
    pub fn decode(&self, mut out: &mut [u8]) -> codec::Decoded<()> {
        codec::decode(self.frame, out)?;
        let mut scratch = Vec::new();
        if self.predicted {
            let n = BAND.min(out.len());
            scratch.try_reserve_exact(n)?;
            scratch.resize(n, 0);
        }
        for i in 0..self.count {
            let header = out.split_off_mut(..HEADER).ok_or(INVALID)?;
            let n = long(header, 0);
            if n == 0 || header[4..] != [0; 5] {
                return Err(INVALID.into());
            }
            if i == 0 {
                header[4..8].copy_from_slice(&(self.frame.len() as u32).to_le_bytes());
            }
            let data = out.split_off_mut(..n).ok_or(INVALID)?;
            if self.predicted {
                for band in data.chunks_mut(BAND) {
                    let even = band.len() & !1;
                    scratch[..even].copy_from_slice(&band[..even]);
                    codec::delta::restore(&scratch[..even], 2, &mut band[..even]);
                }
            }
        }
        end(out)?;
        Ok(())
    }
}

/// Keep the checked directory separate from the framed payloads. Other
/// catalogs can compare sorted IDs without rechecking every tracker row.
#[derive(Default)]
pub(super) struct Plan<'a> {
    directory: &'a [u8],
    frames: &'a [u8],
    owners: u8,
    pub len: usize,
}

impl<'a> Plan<'a> {
    pub fn read(block: &'a [u8], mesh: &[&str]) -> Check<Self> {
        let (body, digest) = block
            .split_last_chunk::<32>()
            .ok_or("missing tracker digest")?;
        if Sha256::digest(body)[..] != *digest {
            return Err("tracker checksum mismatch");
        }
        let mut frames = body;
        let owners = directory(&mut frames, mesh)?;
        let directory = &body[..body.len() - frames.len()];
        let mut len = directory.len();
        let mut data = frames;
        let mut left = usize::from(owners);
        while left != 0 {
            let frame = Frame::read(&mut data)?;
            left = left.checked_sub(frame.count).ok_or(INVALID)?;
            len = len.checked_add(frame.size).ok_or("tracker size overflow")?;
        }
        end(data)?;
        Ok(Self {
            directory,
            frames,
            owners,
            len,
        })
    }

    pub fn names(&self) -> impl Iterator<Item = &'a str> {
        let mut rows = self.directory.get(1..).unwrap_or_default();
        std::iter::from_fn(move || {
            (!rows.is_empty()).then(|| row(&mut rows).expect("checked tracker row").0)
        })
    }

    pub fn decode(self) -> codec::Decoded<Modules> {
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(self.len)?;
        bytes.resize(self.len, 0);
        let mut out = bytes.as_mut_slice();
        out.split_off_mut(..self.directory.len())
            .unwrap()
            .copy_from_slice(self.directory);
        let mut data = self.frames;
        let count = self.owners;
        let mut payloads: Payloads = [&[]; u8::MAX as usize];
        let payloads = &mut payloads[..usize::from(count)];
        let mut todo = &mut payloads[..];
        while !todo.is_empty() {
            let frame = Frame::read(&mut data)?;
            let slots = todo.split_off_mut(..frame.count).ok_or(INVALID)?;
            let mut block = out.split_off_mut(..frame.size).ok_or(INVALID)?;
            if let Some(g) = frame.group {
                g.decode(block)?;
            } else {
                block[..8].copy_from_slice(frame.header);
                codec::decode(frame.input, &mut block[HEADER..])?;
            }
            for payload in slots {
                let header = block.split_off_mut(..HEADER).ok_or(INVALID)?;
                let native = block.split_off_mut(..long(header, 0)).ok_or(INVALID)?;
                header[8] = identify(native)? as u8;
                *payload = native;
            }
            end(block)?;
        }
        // Compare native slices, not potentially different Zstd frames.
        payloads.sort_unstable_by_key(|p| (p.len(), *p));
        if payloads.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err("duplicate tracker payload; share one index".into());
        }
        Ok(Modules {
            bytes,
            directory_len: self.directory.len(),
        })
    }
}

// The size pass and direct decode borrow the same packet layout. No retained
// table of per-packet offsets is needed between them.
struct Frame<'a> {
    header: &'a [u8],
    input: &'a [u8],
    group: Option<Group<'a>>,
    count: usize,
    size: usize,
}

impl<'a> Frame<'a> {
    fn read(data: &mut &'a [u8]) -> Check<Self> {
        let header = take(data, 8)?;
        let n = long(header, 0);
        let input = take(data, long(header, 4))?;
        if input.is_empty() {
            return Err("empty tracker stream");
        }
        let group = if n == 0 {
            Some(Group::read(input)?)
        } else {
            None
        };
        let (count, size) = match &group {
            Some(g) => (g.count, g.expanded),
            None => (1, n.checked_add(HEADER).ok_or("tracker size overflow")?),
        };
        Ok(Self {
            header,
            input,
            group,
            count,
            size,
        })
    }
}

type Format = (&'static str, fn(&[u8]) -> Option<Check>);
const FORMATS: [Format; 4] = [
    ("IT", |b| b.starts_with(b"IMPM").then(|| it(b))),
    ("XM", |b| b.starts_with(b"Extended Module: ").then(|| xm(b))),
    ("S3M", |b| (b.get(44..48) == Some(b"SCRM")).then(|| s3m(b))),
    ("MOD", |b| {
        mod_channels(b).map(|channels| protracker(b, channels))
    }),
];

pub(super) fn validate(data: &[u8]) -> Check<&'static str> {
    identify(data).map(|i| FORMATS[i].0)
}

fn identify(data: &[u8]) -> Check<usize> {
    // Signatures can fall in another format's title or sample bytes.
    let mut error = None;
    for (i, &(_, check)) in FORMATS.iter().enumerate() {
        if let Some(result) = check(data) {
            match result {
                Ok(()) => return Ok(i),
                Err(reason) => {
                    error.get_or_insert(reason);
                }
            }
        }
    }
    Err(error.unwrap_or("expected self-contained MOD, S3M, XM 1.04 or IT module"))
}

// Match the pinned core player's numeric tags, not the full build's format list.
fn mod_channels(data: &[u8]) -> Option<usize> {
    let count = match data.get(1080..1084)? {
        b"M.K." => 4,
        [n @ b'1'..=b'9', b'C', b'H', b'N'] => n - b'0',
        [a @ b'0'..=b'9', b @ b'0'..=b'9', b'C', b'H'] => 10 * (a - b'0') + (b - b'0'),
        _ => return None,
    };
    (1..=32).contains(&count).then_some(count.into())
}

fn protracker(mut data: &[u8], channels: usize) -> Check {
    let h = take(&mut data, 1084)?;
    let orders = h[950] as usize;
    if !(1..=128).contains(&orders) || (h[951] != 127 && h[951] as usize >= orders) {
        return Err("invalid MOD order count");
    }
    let last = *h[952..952 + orders].iter().max().unwrap();
    if last >= 128 {
        return Err("invalid MOD pattern");
    }
    let mut samples = 0;
    for s in h[20..950].chunks_exact(30) {
        let words = |i| usize::from(u16::from_be_bytes([s[i], s[i + 1]]));
        let len = words(22);
        if s[24] > 15
            || s[25] > 64
            || words(26) > len
            || (words(28) > 1 && words(26) + words(28) > len)
        {
            return Err("invalid MOD sample or loop");
        }
        samples += len * 2;
    }
    if samples == 0 {
        return Err("MOD needs embedded samples");
    }
    for cell in take(&mut data, (1 + usize::from(last)) * 64 * channels * 4)?.chunks_exact(4) {
        if cell[0] & 0xf0 > 0x10 {
            return Err("invalid MOD sample index");
        }
    }
    for s in h[20..950].chunks_exact(30) {
        let len = usize::from(u16::from_be_bytes([s[22], s[23]])) * 2;
        if take(&mut data, len)?.starts_with(b"ADPCM") {
            return Err("expected uncompressed MOD samples");
        }
    }
    end(data)
}

fn orders(list: &[u8], patterns: usize) -> Check<u32> {
    let list = list.strip_suffix(&[255]).unwrap_or(list);
    // libxmp skips missing patterns. A trailing unused slot (as in its own
    // test.it) is harmless, but a gap would make Game seek across a hole.
    let len = list
        .iter()
        .take_while(|&&n| n < 254 && usize::from(n) < patterns)
        .count();
    if len == 0
        || list[len..]
            .iter()
            .any(|&n| n >= 254 || usize::from(n) < patterns)
    {
        return Err("invalid tracker order reference");
    }
    Ok(len as u32)
}

// Pointers are in playback order, which can differ from file order. Bound
// the total payload while parsing, then check overlaps and gaps in one pass.
// IT can have a message and 255 each of instruments, sample headers, sample
// payloads and patterns. S3M uses fewer ranges.
const SECTIONS: usize = 1 + 4 * 255;

struct Sections<'a> {
    file: &'a [u8],
    ranges: [(u32, u32); SECTIONS],
    count: usize,
    start: usize,
    remaining: usize,
}

impl<'a> Sections<'a> {
    fn new(file: &'a [u8], body: &[u8]) -> Self {
        Self {
            file,
            ranges: [(0, 0); SECTIONS],
            count: 0,
            start: file.len() - body.len(),
            remaining: body.len(),
        }
    }

    fn part(&mut self, at: usize, len: usize) -> Check<&'a [u8]> {
        let bytes = self
            .file
            .get(at..)
            .and_then(|tail| tail.get(..len))
            .ok_or("truncated tracker section")?;
        self.remaining = self
            .remaining
            .checked_sub(len)
            .ok_or("overlapping tracker sections")?;
        self.ranges[self.count] = (
            at as u32,
            (at + len).try_into().map_err(|_| "tracker size overflow")?,
        );
        self.count += 1;
        Ok(bytes)
    }

    fn finish(&mut self) -> Check {
        let mut last = self.start;
        let ranges = &mut self.ranges[..self.count];
        ranges.sort_unstable();
        for &(start, stop) in ranges.iter() {
            let pad = self
                .file
                .get(last..start as usize)
                .ok_or("overlapping tracker sections")?;
            if pad.iter().any(|&b| b != 0) {
                return Err("unsupported tracker padding");
            }
            last = stop as usize;
        }
        end(&self.file[last..])
    }
}

fn valid_range(start: u8, end: u8, points: u8) -> bool {
    start <= end && end < points
}

fn sample_width(flags: u8, wide: u8, stereo: u8) -> usize {
    let bytes = if flags & wide != 0 { 2 } else { 1 };
    let channels = if flags & stereo != 0 { 2 } else { 1 };
    bytes * channels
}

fn sample(len: usize, start: usize, stop: usize, looping: bool) -> Check {
    if len == 0 || (looping && !(start < stop && stop <= len)) {
        return Err("invalid embedded sample length or loop");
    }
    Ok(())
}

fn s3m(mut data: &[u8]) -> Check {
    let file = data;
    let h = take(&mut data, 96)?;
    let (n, s, p) = (word(h, 32), word(h, 34), word(h, 36));
    // libxmp checks the declared length before reading the end marker.
    if n > 255 {
        return Err("S3M player supports at most 255 orders including the end marker");
    }
    if h[28..30] != [26, 16]
        || !matches!(word(h, 42), 1 | 2)
        || !(1..=255).contains(&s)
        || !(1..=255).contains(&p)
        || h[48] > 64
        || h[49] == 0
        || h[50] < 32
        || word(h, 62) != 0
        || h[64..].iter().any(|&v| v > 15 && v != 255)
    {
        return Err("invalid S3M PCM header or channels");
    }
    orders(take(&mut data, n)?, p)?;
    let instruments = take(&mut data, 2 * s)?;
    let patterns = take(&mut data, 2 * p)?;
    if h[53] == 0xfc {
        take(&mut data, 32)?; // Optional default channel panning.
    }
    let mut layout = Sections::new(file, data);
    for b in instruments.chunks_exact(2) {
        let a = layout.part(word(b, 0) * 16, 80)?;
        if a[0] != 1
            || &a[76..] != b"SCRS"
            || a[28] > 64
            || a[30] != 0
            || a[31] & !7 != 0
            || long(a, 32) == 0
        {
            return Err("expected embedded S3M PCM");
        }
        let frames = long(a, 16);
        sample(frames, long(a, 20), long(a, 24), a[31] & 1 != 0)?;
        let offset = (word(a, 14) + (usize::from(a[13]) << 16)) * 16;
        let stride = sample_width(a[31], 4, 2);
        layout.part(
            offset,
            frames
                .checked_mul(stride)
                .ok_or("S3M sample size overflow")?,
        )?;
    }
    for b in patterns.chunks_exact(2) {
        let at = word(b, 0) * 16;
        if at == 0 {
            continue; // Empty pattern.
        }
        let size = word(file.get(at..at + 2).ok_or("truncated S3M pattern")?, 0);
        let mut pat = layout
            .part(at, size)?
            .get(2..)
            .ok_or("invalid S3M pattern size")?;
        for _ in 0..64 {
            loop {
                let token = byte(&mut pat)?;
                if token == 0 {
                    break;
                }
                if token < 32 || h[64 + usize::from(token & 31)] == 255 {
                    return Err("invalid S3M channel");
                }
                if token & 32 != 0 {
                    let note = byte(&mut pat)?;
                    if (note < 254 && (note & 15 > 11 || note > 0x9b))
                        || byte(&mut pat)? as usize > s
                    {
                        return Err("invalid S3M note or instrument");
                    }
                }
                if token & 64 != 0 && byte(&mut pat)? > 64 {
                    return Err("invalid S3M volume");
                }
                if token & 128 != 0 {
                    take(&mut pat, 2)?;
                }
            }
        }
        end(pat)?;
    }
    layout.finish()
}

fn xm(mut data: &[u8]) -> Check {
    let h = take(&mut data, 80)?;
    let size = long(h, 60);
    let (n, c, p, i) = (word(h, 64), word(h, 68), word(h, 70), word(h, 72));
    if h[37] != 26
        || word(h, 58) != 0x104
        || !(1..=256).contains(&n)
        || !(20 + n..=276).contains(&size)
        || word(h, 66) >= n
        || !(1..=64).contains(&c)
        || !(1..=256).contains(&p)
        || !(1..=255).contains(&i)
        || word(h, 74) > 1
        || !(1..=31).contains(&word(h, 76))
        || !(32..=1000).contains(&word(h, 78))
    {
        return Err("invalid XM 1.04 header");
    }
    let list = take(&mut data, size - 20)?;
    if list[..n].iter().any(|&v| v as usize >= p) {
        return Err("invalid XM order reference");
    }
    for _ in 0..p {
        let a = take(&mut data, 9)?;
        let rows = word(a, 5);
        if long(a, 0) != 9 || a[4] != 0 || !(1..=256).contains(&rows) {
            return Err("invalid XM pattern header");
        }
        let mut pat = take(&mut data, word(a, 7))?;
        if pat.is_empty() {
            continue;
        }
        for _ in 0..rows * c {
            let b = byte(&mut pat)?;
            if b >= 0xa0 {
                return Err("invalid XM field mask");
            }
            let mut cell = [0; 5];
            if b < 128 {
                cell[0] = b;
                cell[1..].copy_from_slice(take(&mut pat, 4)?);
            } else {
                for (k, v) in cell.iter_mut().enumerate() {
                    if b & (1 << k) != 0 {
                        *v = byte(&mut pat)?;
                    }
                }
            }
            if cell[0] > 97 || cell[1] as usize > i {
                return Err("invalid XM note or instrument");
            }
        }
        end(pat)?;
    }
    let mut sampled = false;
    for _ in 0..i {
        let size = long(data.get(..4).ok_or("truncated XM instrument")?, 0);
        let a = take(&mut data, size)?;
        if size < 29 || a.get(241).is_some_and(|&midi| midi != 0) {
            return Err("expected XM instrument without MIDI");
        }
        let count = word(a, 27);
        if count == 0 {
            continue;
        }
        sampled = true;
        if size < 241
            || count > 32
            || long(a, 29) != 40
            || a[33..129].iter().any(|&v| v as usize >= count)
        {
            return Err("invalid XM sample map");
        }
        for j in 0..2 {
            let points = a[225 + j];
            let flags = a[233 + j];
            let start = 227 + j * 3;
            if points > 12
                || (flags & 2 != 0 && a[start] >= points)
                || (flags & 4 != 0 && !valid_range(a[start + 1], a[start + 2], points))
            {
                return Err("invalid XM envelope");
            }
        }
        for s in take(&mut data, count * 40)?.chunks_exact(40) {
            let len = long(s, 0);
            let start = long(s, 4);
            let stop = start.checked_add(long(s, 8)).ok_or("XM loop overflow")?;
            let kind = s[14];
            let looping = kind & 3 != 0;
            let stride = sample_width(kind, 16, 32);
            if s[12] > 64
                || kind & !0x33 != 0
                || kind & 3 == 3
                || s[17] != 0
                || !len.is_multiple_of(stride)
                || (looping && (!start.is_multiple_of(stride) || !stop.is_multiple_of(stride)))
            {
                return Err("invalid XM delta sample");
            }
            sample(len, start, stop, looping)?;
            take(&mut data, len)?;
        }
    }
    if !sampled {
        return Err("XM needs embedded samples");
    }
    // The core player stops at the last sample. Keep OpenMPT's optional
    // properties in the source bytes without interpreting them.
    if data.starts_with(b"XTPM") {
        return Ok(());
    }
    end(data)
}

fn it_instrument(a: &[u8], samples: usize) -> Check {
    if &a[..4] != b"IMPI"
        || a[60] != 0 // MIDI output channel
        || a[64..304]
            .chunks_exact(2)
            .any(|key| key[1] as usize > samples)
    {
        return Err("invalid IT instrument or sample map");
    }
    for env in a[304..550].chunks_exact(82) {
        if env[1] > 25
            || (env[0] & 2 != 0 && !valid_range(env[2], env[3], env[1]))
            || (env[0] & 4 != 0 && !valid_range(env[4], env[5], env[1]))
        {
            return Err("invalid IT envelope");
        }
    }
    Ok(())
}

fn it(mut data: &[u8]) -> Check {
    let file = data;
    let h = take(&mut data, 192)?;
    let (n, i, s, p) = (word(h, 32), word(h, 34), word(h, 36), word(h, 38));
    let instruments = word(h, 44) & 4 != 0;
    let special = word(h, 46);
    let message = word(h, 54);
    if n > 256
        || i > 255
        || (instruments && i == 0)
        || !(1..=255).contains(&s)
        || !(1..=255).contains(&p)
        || !(0x200..=0x215).contains(&word(h, 42))
        || word(h, 44) & !0x7d != 0 // MIDI wheel flag is inert in the core player.
        || special & !7 != 0
        || h[48] > 128
        || h[49] > 128
        || h[50] == 0
        || h[51] < 32
        || (special & 1 == 0 && message != 0)
        || h[64..128].iter().any(|&v| !matches!(v & 127, 0..=64 | 100))
        || h[128..].iter().any(|&v| v > 64)
    {
        return Err("invalid IT 2.x header or unsupported extensions");
    }
    orders(take(&mut data, n)?, p)?;
    let pointers = take(&mut data, 4 * i)?;
    let samples = take(&mut data, 4 * s)?;
    let patterns = take(&mut data, 4 * p)?;
    if special & 2 != 0 {
        let edits = word(take(&mut data, 2)?, 0);
        take(&mut data, edits * 8)?;
    }
    let mut layout = Sections::new(file, data);
    if message != 0 {
        layout.part(long(h, 56), message)?;
    }
    for b in pointers.chunks_exact(4) {
        it_instrument(layout.part(long(b, 0), 554)?, s)?;
    }
    // Limit total expansion before asking the pinned decoder to walk any
    // compressed blocks. The player also charges patterns and voices at load.
    let mut remaining = super::budget::RESIDENT_BYTES;
    for b in samples.chunks_exact(4) {
        let a = layout.part(long(b, 0), 80)?;
        let flags = a[18];
        let compressed = flags & 8 != 0;
        // Signed PCM and IT 2.15's extra delta pass. Never follow external samples.
        let allowed = if compressed { 0x05 } else { 0x01 };
        if &a[..4] != b"IMPS"
            || a[17] > 64
            || flags & 1 == 0
            || a[19] > 64
            || a[46] & !allowed != 0
            || a[47] & 127 > 64
            || long(a, 60) == 0
        {
            return Err("expected embedded IT PCM or IT compressed samples");
        }
        let frames = long(a, 48);
        sample(frames, long(a, 52), long(a, 56), flags & 16 != 0)?;
        sample(frames, long(a, 64), long(a, 68), flags & 32 != 0)?;
        let at = long(a, 72);
        let decoded = frames
            .checked_mul(sample_width(flags, 2, 4))
            .ok_or("IT sample size overflow")?;
        remaining = remaining
            .checked_sub(decoded)
            .ok_or("IT samples exceed resident memory")?;
        let size = if compressed {
            let tail = file.get(at..).ok_or("invalid IT sample pointer")?;
            ax_tracker::it_sample_size(tail, frames, flags, a[46])
                .ok_or("invalid IT compressed sample")?
        } else {
            decoded
        };
        layout.part(at, size)?;
    }
    let instruments_or_samples = if instruments { i } else { s };
    for b in patterns.chunks_exact(4) {
        let at = long(b, 0);
        if at == 0 {
            continue;
        }
        let size = word(
            file.get(at..)
                .filter(|s| s.len() >= 2)
                .ok_or("truncated IT pattern")?,
            0,
        );
        let (a, mut pat) = layout.part(at, 8 + size)?.split_at(8);
        let rows = word(a, 2);
        if !(1..=1024).contains(&rows) || long(a, 4) != 0 {
            return Err("invalid IT pattern header");
        }
        let mut masks = [0u8; 64];
        let mut seen = [0u8; 64];
        for _ in 0..rows {
            loop {
                let token = byte(&mut pat)?;
                if token == 0 {
                    break;
                }
                let channel = usize::from(token & 127);
                if !(1..=64).contains(&channel) {
                    return Err("invalid IT channel");
                }
                let k = channel - 1;
                if token & 128 != 0 {
                    masks[k] = byte(&mut pat)?;
                }
                let m = masks[k];
                if m == 0 || (m >> 4) & !seen[k] != 0 || (m >> 4) & m != 0 {
                    return Err("invalid IT pattern mask");
                }
                seen[k] |= m & 15;
                if m & 1 != 0 && !matches!(byte(&mut pat)?, 0..=119 | 253..=255) {
                    return Err("invalid IT note");
                }
                if m & 2 != 0 && byte(&mut pat)? as usize > instruments_or_samples {
                    return Err("invalid IT instrument or sample index");
                }
                if m & 4 != 0 {
                    byte(&mut pat)?;
                }
                if m & 8 != 0 {
                    take(&mut pat, 2)?;
                }
            }
        }
        end(pat)?;
    }
    layout.finish()
}
