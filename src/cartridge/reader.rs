//! ADR 0004 development envelope 1, manifest schema 1. No compiler or guest here.
use super::{
    Layout, MATCH_CONTRACT_VERSION, MAX_ID_BYTES, MAX_LAYOUTS, MAX_MODES, MAX_PACKAGED_BYTES, Mode,
    budget::{Budgets, CartridgeSlot, Pool, Reservation},
    check_packaged_size, valid_counts, valid_id, valid_sizes,
};
use crate::{game::Context, input::MAX_SLOTS};
use std::{fmt, io::Read, time::Duration};

const HEADER: usize = 16;
const ACQUISITION: usize = MAX_PACKAGED_BYTES + 1;
const MAX_MANIFEST: usize = 9 + MAX_MODES * (MAX_ID_BYTES + 2 + MAX_LAYOUTS * (2 + MAX_SLOTS));
type Prefix = (u16, u16, u8, u16, u16);
// One mode view, the session's three slot arrays and the largest singleton decoder.
// No collection decoder, set, or scratch proportional to a wire count.
fn scratch() -> usize {
    size_of::<[Layout; MAX_LAYOUTS]>()
        + 3 * MAX_SLOTS
        + size_of::<<Prefix as bitcode::Decode>::Decoder>()
            .max(size_of::<<(&str, u8) as bitcode::Decode>::Decoder>())
}

#[derive(Debug, PartialEq, Eq)]
pub struct RomError(usize, &'static str, &'static str);

impl fmt::Display for RomError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ROM @{}: {}; {}", self.0, self.1, self.2)
    }
}
impl std::error::Error for RomError {}

fn invalid(at: usize, cause: &'static str) -> RomError {
    RomError(at, cause, "re-export")
}
fn temporary(_: Pool) -> RomError {
    RomError(0, "temporary budget exceeded", "free scratch and retry")
}
const ALLOCATION: RomError = RomError(0, "allocation failed", "free memory and retry");

/// Immutable compiler input, not proof of valid syntax or permission to execute.
/// Retain compact declarations, borrowing one decoded mode at a time on demand.
pub struct Rom<'a> {
    manifest: Vec<u8>,
    source: String,
    duration: Option<Duration>,
    budgets: &'a Budgets,
    _resident: Reservation<'a>,
}

impl Rom<'_> {
    pub fn source(&self) -> &str {
        &self.source
    }
    pub fn contract_version(&self) -> u16 {
        MATCH_CONTRACT_VERSION
    }
    pub fn expected_match_duration(&self) -> Option<Duration> {
        self.duration
    }

    pub fn visit_modes(&self, visit: impl FnMut(Mode<'_>)) -> Result<(), RomError> {
        let _scratch = self
            .budgets
            .reserve(Pool::Temporary, scratch())
            .map_err(temporary)?;
        scan(&self.manifest, visit)?;
        Ok(())
    }
}

impl<'a> CartridgeSlot<'a, Rom<'a>> {
    /// Read from the beginning of a complete stream. Omit the session for inspection.
    pub fn read_rom(
        &mut self,
        input: impl Read,
        session: Option<&Context>,
    ) -> Result<(), RomError> {
        self.replace(|budgets| {
            // Charge the staging allocation, not file metadata or claimed section lengths.
            let _staging = budgets
                .reserve(Pool::Temporary, ACQUISITION)
                .map_err(temporary)?;
            let bytes = acquire(input)?;
            check_packaged_size(&bytes).map_err(|_| {
                RomError(
                    MAX_PACKAGED_BYTES,
                    "exceeds 16777216 bytes",
                    "reduce the package",
                )
            })?;
            let (manifest, entry) = sections(&bytes)?;
            let _scratch = budgets
                .reserve(Pool::Temporary, scratch())
                .map_err(temporary)?;
            let mut selected = None;
            let duration = scan(manifest, |mode| {
                if let Some(ctx) = session
                    && ctx.mode == mode.id
                {
                    selected = Some(ctx.check_mode(MATCH_CONTRACT_VERSION, Some(&mode)));
                }
            })?;
            if let Some(ctx) = session {
                selected
                    .unwrap_or_else(|| ctx.check_mode(MATCH_CONTRACT_VERSION, None))
                    .map_err(|cause| RomError(HEADER, cause, "choose a supported session"))?;
            }
            let start = bytes.len() - entry.len();
            let source = std::str::from_utf8(entry)
                .map_err(|e| invalid(start + e.valid_up_to(), "expected UTF-8 Luau source"))?;
            // Luau bytecode can be valid UTF-8. Versions overlapping whitespace
            // are followed by a control byte. Never auto-detect at launch.
            let first = entry.iter().find(|&&b| !matches!(b, 9..=13 | b' '));
            if entry.contains(&0) || first.is_some_and(u8::is_ascii_control) {
                return Err(invalid(start, "expected text source, not bytecode"));
            }

            // M + S is exactly the checked body length. Both are byte allocations;
            // the stored entry expands 1:1 and there is no GPU allocation.
            let resident = budgets
                .reserve(Pool::Resident, bytes.len() - HEADER)
                .map_err(|_| {
                    RomError(HEADER, "resident budget exceeded", "free assets and retry")
                })?;
            let mut declarations = Vec::new();
            declarations
                .try_reserve_exact(manifest.len())
                .map_err(|_| ALLOCATION)?;
            declarations.extend_from_slice(manifest);
            let mut text = String::new();
            text.try_reserve_exact(source.len())
                .map_err(|_| ALLOCATION)?;
            text.push_str(source);
            debug_assert_eq!(
                declarations.capacity() + text.capacity(),
                bytes.len() - HEADER
            );
            Ok(Rom {
                manifest: declarations,
                source: text,
                duration,
                budgets,
                _resident: resident,
            })
        })
    }
}

// Pass only a bounded slice to Read, never a growable Vec. Initialize in blocks
// so a short or malformed input doesn't require touching the full ceiling.
fn acquire(mut input: impl Read) -> Result<Vec<u8>, RomError> {
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(ACQUISITION)
        .map_err(|_| ALLOCATION)?;
    let mut used = 0;
    while used < ACQUISITION {
        if used == bytes.len() {
            bytes.resize((used + 64 * 1024).min(ACQUISITION), 0);
        }
        match input.read(&mut bytes[used..]) {
            Ok(0) => break,
            Ok(n) => used += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return Err(RomError(used, "read failed", "retry with a complete file")),
        }
    }
    bytes.truncate(used);
    debug_assert_eq!(bytes.capacity(), ACQUISITION);
    Ok(bytes)
}

fn sections(bytes: &[u8]) -> Result<(&[u8], &[u8]), RomError> {
    let (header, body) = bytes
        .split_at_checked(HEADER)
        .ok_or(invalid(0, "truncated header"))?;
    if &header[..4] != b"AXCR" {
        return Err(invalid(0, "expected AXCR"));
    }
    if header[4..6] != 1u16.to_le_bytes() {
        return Err(invalid(4, "unsupported envelope"));
    }
    if header[6..8] != 1u16.to_le_bytes() {
        return Err(invalid(6, "unsupported schema"));
    }
    let length = |at| {
        let word = u32::from_le_bytes(header[at..at + 4].try_into().unwrap());
        usize::try_from(word).map_err(|_| invalid(at, "length overflow"))
    };
    let m = length(8)?;
    if !(14..=MAX_MANIFEST).contains(&m) {
        return Err(invalid(8, "invalid manifest length"));
    }
    let s = length(12)?;
    if s == 0 || m.checked_add(s) != Some(body.len()) {
        return Err(invalid(12, "source length must fill the remaining file"));
    }
    Ok(body.split_at(m))
}

struct Records<'a> {
    rest: &'a [u8],
    at: usize,
}
impl<'a> Records<'a> {
    fn record<T: bitcode::Decode<'a>>(&mut self, len: usize) -> Result<T, RomError> {
        let (record, rest) = self
            .rest
            .split_at_checked(len)
            .ok_or(invalid(self.at, "truncated record"))?;
        let value =
            bitcode::decode(record).map_err(|_| invalid(self.at, "invalid bitcode record"))?;
        self.rest = rest;
        self.at += len;
        Ok(value)
    }
}

fn scan(bytes: &[u8], mut visit: impl FnMut(Mode<'_>)) -> Result<Option<Duration>, RomError> {
    let mut r = Records {
        rest: bytes,
        at: HEADER,
    };
    let (version, n, tag, lo, hi): Prefix = r.record(9)?;
    if version != MATCH_CONTRACT_VERSION {
        return Err(invalid(16, "unsupported match contract"));
    }
    let n = usize::from(n);
    if !(1..=MAX_MODES).contains(&n) || n > r.rest.len() / 5 {
        return Err(invalid(18, "invalid mode count or insufficient records"));
    }
    let duration = match tag {
        0 if lo == 0 && hi == 0 => None,
        1 => Some(Duration::from_secs(u64::from(lo) | (u64::from(hi) << 16))),
        _ => return Err(invalid(20, "invalid duration tag or words")),
    };
    let mut previous_id = None;
    let mut layouts = [Layout {
        players: 0,
        team_sizes: &[],
    }; MAX_LAYOUTS];
    for _ in 0..n {
        let at = r.at;
        let k = usize::from(*r.rest.first().ok_or(invalid(at, "missing mode"))?);
        if !(1..=MAX_ID_BYTES).contains(&k) {
            return Err(invalid(at, "expected 1-32 mode ID bytes"));
        }
        let (id, count): (&str, u8) = r.record(k + 2)?;
        if !valid_id(id) {
            return Err(invalid(at + 1, "invalid mode ID"));
        }
        if previous_id >= Some(id) {
            return Err(invalid(at, "expected strictly increasing mode IDs"));
        }
        previous_id = Some(id);
        let count = usize::from(count);
        if !(1..=MAX_LAYOUTS).contains(&count) {
            return Err(invalid(r.at - 1, "expected 1-64 layouts"));
        }
        if count > r.rest.len() / 2 {
            return Err(invalid(r.at, "missing layouts"));
        }
        let mut previous = None;
        for layout in &mut layouts[..count] {
            let at = r.at;
            let (players, teams): (u8, u8) = r.record(2)?;
            let teams = usize::from(teams);
            if !valid_counts(players, teams) {
                return Err(invalid(at, "invalid player or team count"));
            }
            let sizes = r
                .rest
                .get(..teams)
                .ok_or(invalid(r.at, "missing team sizes"))?;
            // Each singleton u8 is its own byte on this pin; borrow that same slice.
            for &size in sizes {
                if r.record::<u8>(1)? != size {
                    return Err(invalid(at, "invalid team encoding"));
                }
            }
            if !sizes.is_sorted() || !valid_sizes(players, sizes) {
                return Err(invalid(
                    at,
                    "expected positive sorted sizes totaling players",
                ));
            }
            if previous >= Some((players, sizes)) {
                return Err(invalid(at, "expected strictly increasing layouts"));
            }
            previous = Some((players, sizes));
            *layout = Layout {
                players,
                team_sizes: sizes,
            };
        }
        visit(Mode {
            id,
            layouts: &layouts[..count],
        });
    }
    if !r.rest.is_empty() {
        return Err(invalid(r.at, "trailing manifest data"));
    }
    Ok(duration)
}
