//! Structural admission only. Never resolve sample names or interpret effects.
use super::{reader::inflate, valid_id};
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
pub(super) fn directory<'a>(data: &mut &'a [u8], mut visit: impl FnMut(&'a str, u8)) -> Check<u8> {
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
        visit(id, index);
    }
    if unique == 0 {
        return Err("empty tracker directory");
    }
    Ok(unique)
}

pub(super) fn contains(mut block: &[u8], name: &str) -> bool {
    let mut found = false;
    directory(&mut block, |id, _| found |= id == name).is_ok() && found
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

// Borrow the validated native slices once per catalog, including aliases.
pub(super) fn entries(mut data: &[u8]) -> impl ExactSizeIterator<Item = Entry<'_>> {
    let (count, mut rows) = data.split_first().map_or((0, &[][..]), |(&n, b)| (n, b));
    let mut payloads: Payloads = [&[]; 255];
    if count != 0 {
        let unique = directory(&mut data, |_, _| {}).expect("validated tracker directory");
        for body in &mut payloads[..usize::from(unique)] {
            let n = HEADER + long(data, 0);
            *body = take(&mut data, n).unwrap();
        }
    }
    (0..count).map(move |_| {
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

// Only admitted orders can reach Game. A terminal marker is not a position.
pub(super) fn orders_len(kind: &str, data: &[u8]) -> u32 {
    match kind {
        "MOD" => u32::from(data[950]),
        "XM" => word(data, 64) as u32,
        "IT" | "S3M" => {
            let start = if kind == "IT" { 192 } else { 96 };
            let orders = &data[start..start + word(data, 32)];
            orders.strip_suffix(&[255]).unwrap_or(orders).len() as u32
        }
        _ => unreachable!("validated tracker type"),
    }
}

// Digest and block, plus IT's per-channel mask and field history. The reader
// already charges the shared non-wrapping inflater separately.
type Payloads<'a> = [&'a [u8]; u8::MAX as usize];
pub(super) const SCRATCH: usize = size_of::<Sha256>() + 64 + 64 * 2 + size_of::<Payloads>();

/// First pass checks all framing without expansion. Second pass writes directly
/// into the reserved installation and checks each native slice independently.
pub(super) fn scan(block: &[u8], mesh: &[&str], mut output: Option<&mut [u8]>) -> Check<usize> {
    let (mut data, digest) = block
        .split_last_chunk::<32>()
        .ok_or("missing tracker digest")?;
    if output.is_none() && Sha256::digest(data)[..] != *digest {
        return Err("tracker checksum mismatch");
    }
    let mut conflict = false;
    let count = directory(&mut data, |id, _| {
        conflict |= mesh.binary_search(&id).is_ok()
    })?;
    if conflict {
        return Err("duplicate mesh and tracker ID");
    }
    let mut total = block.len() - 32 - data.len();
    if let Some(out) = &mut output {
        out.split_off_mut(..total)
            .unwrap()
            .copy_from_slice(&block[..total]);
    }
    let mut payloads: Payloads = [&[]; u8::MAX as usize];
    let payloads = &mut payloads[..usize::from(count)];
    for payload in &mut *payloads {
        let h = take(&mut data, 8)?;
        let n = long(h, 0);
        let input = take(&mut data, long(h, 4))?;
        if n == 0 || input.is_empty() {
            return Err("empty tracker stream");
        }
        total = total
            .checked_add(HEADER)
            .and_then(|v| v.checked_add(n))
            .ok_or("tracker size overflow")?;
        if let Some(out) = &mut output {
            let header = out.split_off_mut(..HEADER).unwrap();
            header[..8].copy_from_slice(h);
            let native = out.split_off_mut(..n).unwrap();
            inflate(input, native)?;
            header[8] = identify(native)? as u8;
            *payload = native;
        }
    }
    end(data)?;
    if output.is_some() && count > 1 {
        // Compare borrowed native slices, not potentially different zlib streams.
        // Group by length first to avoid scanning unequal-sized prefixes.
        payloads.sort_unstable_by_key(|p| (p.len(), *p));
        if payloads.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err("duplicate tracker payload; share one index");
        }
    }
    Ok(total)
}

type Format = (&'static str, usize, &'static [u8], fn(&[u8]) -> Check);
const FORMATS: [Format; 4] = [
    ("IT", 0, b"IMPM", it),
    ("XM", 0, b"Extended Module: ", xm),
    ("S3M", 44, b"SCRM", s3m),
    ("MOD", 1080, b"M.K.", protracker),
];

pub(super) fn validate(data: &[u8]) -> Check<&'static str> {
    identify(data).map(|i| FORMATS[i].0)
}

fn identify(data: &[u8]) -> Check<usize> {
    // Signatures can fall in another format's title or sample bytes.
    let mut error = None;
    for (i, &(_, at, magic, check)) in FORMATS.iter().enumerate() {
        if data.get(at..at + magic.len()) == Some(magic) {
            match check(data) {
                Ok(()) => return Ok(i),
                Err(reason) => {
                    error.get_or_insert(reason);
                }
            }
        }
    }
    Err(error.unwrap_or("expected self-contained M.K. MOD, S3M, XM 1.04 or IT sample module"))
}

fn protracker(mut data: &[u8]) -> Check {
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
    for cell in take(&mut data, (1 + usize::from(last)) * 1024)?.chunks_exact(4) {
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

fn orders(list: &[u8], patterns: usize) -> Check {
    let list = list.strip_suffix(&[255]).unwrap_or(list);
    if list.is_empty() || list.iter().any(|&n| n >= 254 || n as usize >= patterns) {
        return Err("invalid tracker order reference");
    }
    Ok(())
}

// Pointer formats: require disjoint, forward sections in table order. Skip
// only alignment zeros; a pointer cannot redirect parsing into earlier data.
fn seek(data: &mut &[u8], size: usize, offset: usize) -> Check {
    let gap = offset
        .checked_sub(size - data.len())
        .ok_or("overlapping tracker sections")?;
    if gap > 15 || take(data, gap)?.iter().any(|&v| v != 0) {
        return Err("unsupported tracker padding or pointer");
    }
    Ok(())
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
    if h[28..30] != [26, 16]
        || word(h, 42) != 2
        || n > 256
        || !(1..=99).contains(&s)
        || !(1..=254).contains(&p)
        || h[48] > 64
        || h[49] == 0
        || h[50] < 32
        || h[53] == 252
        || word(h, 62) != 0
        || h[64..].iter().any(|&v| v > 15 && v != 255)
    {
        return Err("expected S3M PCM channels, unsigned samples and default panning");
    }
    orders(take(&mut data, n)?, p)?;
    let instruments = take(&mut data, 2 * s)?;
    let patterns = take(&mut data, 2 * p)?;
    let headers = || instruments.chunks_exact(2).map(|b| word(b, 0) * 16);
    for at in headers() {
        seek(&mut data, file.len(), at)?;
        let a = take(&mut data, 80)?;
        if a[0] != 1
            || &a[76..] != b"SCRS"
            || a[28] > 64
            || a[30] != 0
            || a[31] > 1
            || long(a, 32) == 0
        {
            return Err("expected embedded S3M mono 8-bit PCM");
        }
        sample(long(a, 16), long(a, 20), long(a, 24), a[31] == 1)?;
    }
    for b in patterns.chunks_exact(2) {
        seek(&mut data, file.len(), word(b, 0) * 16)?;
        let len = word(take(&mut data, 2)?, 0);
        let mut pat = take(
            &mut data,
            len.checked_sub(2).ok_or("invalid S3M pattern size")?,
        )?;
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
    for at in headers() {
        let a = &file[at..at + 80];
        seek(
            &mut data,
            file.len(),
            (word(a, 14) + (usize::from(a[13]) << 16)) * 16,
        )?;
        take(&mut data, long(a, 16))?;
    }
    end(data)
}

fn xm(mut data: &[u8]) -> Check {
    let h = take(&mut data, 336)?;
    let (n, c, p, i) = (word(h, 64), word(h, 68), word(h, 70), word(h, 72));
    if h[37] != 26
        || word(h, 58) != 0x104
        || long(h, 60) != 276
        || !(1..=256).contains(&n)
        || word(h, 66) >= n
        || !(2..=32).contains(&c)
        || c % 2 != 0
        || !(1..=256).contains(&p)
        || !(1..=128).contains(&i)
        || word(h, 74) > 1
        || !(1..=31).contains(&word(h, 76))
        || !(32..=255).contains(&word(h, 78))
        || h[80..80 + n].iter().any(|&v| v as usize >= p)
    {
        return Err("invalid XM 1.04 header or orders");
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
    for _ in 0..i {
        let a = take(&mut data, 263)?;
        let count = word(a, 27);
        if long(a, 0) != 263
            || !(1..=16).contains(&count)
            || long(a, 29) != 40
            || a[33..129].iter().any(|&v| v as usize >= count)
            || a[225..235].iter().any(|&v| v != 0)
            || a[241..].iter().any(|&v| v != 0)
        {
            return Err("expected sampled XM instrument without envelopes or MIDI");
        }
        for s in take(&mut data, count * 40)?.chunks_exact(40) {
            let len = long(s, 0);
            let start = long(s, 4);
            let stop = start.checked_add(long(s, 8)).ok_or("XM loop overflow")?;
            if s[12] > 64 || s[14] > 2 || s[17] != 0 {
                return Err("expected XM mono 8-bit delta samples");
            }
            sample(len, start, stop, s[14] != 0)?;
            take(&mut data, len)?;
        }
    }
    end(data)
}

fn it(mut data: &[u8]) -> Check {
    let file = data;
    let h = take(&mut data, 192)?;
    let (n, s, p) = (word(h, 32), word(h, 36), word(h, 38));
    if n > 256
        || word(h, 34) != 0
        || !(1..=99).contains(&s)
        || !(1..=200).contains(&p)
        || !(0x200..=0x214).contains(&word(h, 42))
        || word(h, 44) & !0x39 != 0
        || word(h, 46) != 0
        || h[48] > 128
        || h[49] > 128
        || h[50] == 0
        || h[51] < 32
        || word(h, 54) != 0
        || long(h, 56) != 0
        || h[64..128].iter().any(|&v| !matches!(v & 127, 0..=64 | 100))
        || h[128..].iter().any(|&v| v > 64)
    {
        return Err("expected IT 2.x sample mode without extensions");
    }
    orders(take(&mut data, n)?, p)?;
    let samples = take(&mut data, 4 * s)?;
    let patterns = take(&mut data, 4 * p)?;
    let headers = || samples.chunks_exact(4).map(|b| long(b, 0));
    for at in headers() {
        seek(&mut data, file.len(), at)?;
        let a = take(&mut data, 80)?;
        if &a[..4] != b"IMPS"
            || a[17] > 64
            || !matches!(a[18], 1 | 17)
            || a[19] > 64
            || a[46] != 1
            || a[47] & 127 > 64
            || long(a, 60) == 0
        {
            return Err("expected embedded IT signed mono 8-bit PCM");
        }
        sample(long(a, 48), long(a, 52), long(a, 56), a[18] == 17)?;
    }
    for b in patterns.chunks_exact(4) {
        seek(&mut data, file.len(), long(b, 0))?;
        let a = take(&mut data, 8)?;
        let rows = word(a, 2);
        if !(32..=200).contains(&rows) || long(a, 4) != 0 {
            return Err("invalid IT pattern header");
        }
        let mut pat = take(&mut data, word(a, 0))?;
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
                if m & 2 != 0 && byte(&mut pat)? as usize > s {
                    return Err("invalid IT sample index");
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
    for at in headers() {
        let a = &file[at..at + 80];
        seek(&mut data, file.len(), long(a, 72))?;
        take(&mut data, long(a, 48))?;
    }
    end(data)
}
