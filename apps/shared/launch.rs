//! Shared by DevKit and the standalone Console.
#[path = "events.rs"]
pub mod events;
#[path = "frames.rs"]
pub mod frames;
#[path = "mix.rs"]
pub mod mix;
#[path = "session.rs"]
mod session;
pub use ax_core::INPUT_DELAY;
use ax_core::scheduler::{RUN_TIMEOUT, TICK_HZ};
use serde::Deserialize;
pub use session::{SESSION_LIMIT, Session};
use sha2::{Digest, Sha256};
use std::{ffi::OsString, fs, io, io::Write, path::Path, time::Duration};

// Derived structs also accept positional sequences. Ask Serde for a map
// without collecting it into a Value, which would discard duplicate keys.
#[derive(Clone, serde::Serialize)]
#[serde(transparent)]
pub struct Object<T>(pub T);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Object<T> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Named<T>(std::marker::PhantomData<T>);
        impl<'de, T: Deserialize<'de>> serde::de::Visitor<'de> for Named<T> {
            type Value = Object<T>;

            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a JSON object with named fields")
            }

            fn visit_map<M: serde::de::MapAccess<'de>>(
                self,
                map: M,
            ) -> Result<Self::Value, M::Error> {
                T::deserialize(serde::de::value::MapAccessDeserializer::new(map)).map(Object)
            }
        }
        d.deserialize_map(Named(std::marker::PhantomData))
    }
}

pub use ax_core::input::GAMEPADS;
pub const JSON_LIMIT: usize = 16 << 10;
/// Picture requests and mix plans share the Workshop file allowance.
pub const INPUT_BYTES: usize = 256 << 10;
// A full script can add 65,535 arrival indices to the editable checks.
// The header covers watches and attempt boundaries. The complete 16-seat
// input stream occupies just under 44 MiB.
pub const REPLAY_PLAN_BYTES: usize = 768 << 10;
pub const RECORDING_HEADER: usize = 10 << 20;
pub const RECORDING_BYTES: usize = 54 << 20;
pub const CUES: usize = 16384;
pub const CUE_BYTES: usize = 64;
pub const MIX_RATE: u32 = 48_000;
pub const MIX_FRAMES: usize = MIX_RATE as usize / TICK_HZ as usize;
const _: () = assert!(MIX_RATE.is_multiple_of(TICK_HZ as u32));
pub const LIVE_TICKS: u16 = 4096;
pub const SCRIPT_TICKS: u16 = ax_core::game::Game::MAX_WATCH_TICKS;
pub const PLAY_TICKS: u16 = 3600;
pub const REPORT_LIMIT: usize = 64 << 10;
pub const PEER_WAIT: Duration = Duration::from_secs(5);
pub const PEER_SYNC: Duration = Duration::from_secs(2);
pub const PEER_TRACE: &str = "peer-trace.bin";
pub const PEER_TRACE_MAGIC: &[u8; 8] = b"AXPTR1\0\0";
pub const PEER_TRACE_ROW: usize = 64;
// Used by DevKit's process collection; Console shares this module unchanged.
#[allow(dead_code)]
pub const COLLECT_GRACE: Duration = Duration::from_secs(15);

pub const RUNTIME: &str = "Luau 748 / O0 / debug 1";
// Default for live play and existing version 1 recordings.
pub const WINDOW: usize = 3;
// The scheduled input producer must advance before its peer supplies this
// tick. With a window of one, GGRS stalls even on consecutive on-time rows.
pub const REPLAY_WINDOWS: std::ops::RangeInclusive<usize> = 2..=ax_core::MAX_PREDICTION;

/// Allow the same match length at any playback speed. Short runs retain
/// the original watchdog. Longer runs also get the extra ticks at 120 Hz.
pub fn timed_run_timeout(ticks: u16) -> Duration {
    let extra = ticks.saturating_sub(LIVE_TICKS).div_ceil(TICK_HZ);
    RUN_TIMEOUT + Duration::from_secs(u64::from(extra))
}

pub fn file_hash(file: impl io::Read) -> io::Result<sha2::digest::Output<Sha256>> {
    let mut reader = ax_core::peer::Hashed(file, Sha256::new());
    io::copy(&mut reader, &mut io::sink())?;
    Ok(reader.1.finalize())
}

pub fn bytes_hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub fn current_hash() -> io::Result<sha2::digest::Output<Sha256>> {
    // Cache only the running image. Leave a failed read retryable.
    static HASH: std::sync::Mutex<Option<sha2::digest::Output<Sha256>>> =
        std::sync::Mutex::new(None);
    let mut cache = HASH
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(hash) = *cache {
        return Ok(hash);
    }
    #[cfg(target_os = "linux")]
    let exe = fs::File::open("/proc/self/exe")?;
    #[cfg(not(target_os = "linux"))]
    let exe = fs::File::open(std::env::current_exe()?)?;
    let hash = file_hash(exe)?;
    *cache = Some(hash);
    Ok(hash)
}

/// One set of command forms feeds both the command index and focused help.
#[derive(Debug)]
pub struct Usage {
    pub header: &'static str,
    pub commands: &'static [(&'static str, &'static [&'static str], &'static str)],
    pub guide: &'static str,
}

impl std::fmt::Display for Usage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(f, "{}", self.header)?;
        for (command, forms, hint) in self.commands {
            for form in *forms {
                write!(f, "  {command}{form}")?;
                if !hint.contains('\n') {
                    write!(f, "  {hint}")?;
                }
                writeln!(f)?;
            }
        }
        f.write_str(self.guide)
    }
}

impl std::error::Error for Usage {}

/// Both standalone tools describe the same handoff, even without a checkout.
pub fn cli_info(args: &[OsString], usage: Usage) -> Option<io::Result<()>> {
    let (command, flag) = match args {
        [flag] => (None, flag),
        [cmd, flag] => (Some(cmd), flag),
        [cmd, kind, flag] if cmd == "inspect" && kind == "rom" => (Some(cmd), flag),
        _ => return None,
    };
    let version = match flag.to_str()? {
        "--version" if command.is_none() => true,
        "-h" | "--help" => false,
        _ => return None,
    };
    let topic = match command {
        Some(cmd) => Some(usage.commands.iter().find(|(name, _, _)| cmd == name)?),
        None => None,
    };
    #[cfg(windows)]
    attach_cli(true);
    let mut out = io::stdout().lock();
    if let Some((command, forms, hint)) = topic {
        return Some(
            forms
                .iter()
                .try_for_each(|form| {
                    writeln!(out, "usage: {} {command}{form}", env!("CARGO_BIN_NAME"))
                })
                .and_then(|_| writeln!(out, "{hint}")),
        );
    }
    if version {
        return Some(current_hash().and_then(|hash| {
            writeln!(
                out,
                "{} {RUNTIME}, {TICK_HZ} Hz, SHA-256 {hash:x}",
                env!("CARGO_BIN_NAME")
            )
        }));
    }
    Some(writeln!(
        out,
        "{usage}

Quick start with both tools on PATH in a writable folder
In PowerShell append | Out-Host to each AX command to wait for it to finish.
  ax-devkit copy pickup p
  ax-devkit check p stage
  cd stage
  ax-console run game.axrom --session session.json --ticks 1 --neutral --out first

Console runs use bare file names in the current folder. Use session.json
without ./ or subfolders. Give --out a new folder name for every run.
Use regular files. Names start with an ASCII letter or digit and may include
dots, underscores, hyphens and interior spaces. Quote names with spaces,
like \"Dusk ROAD.axrom\". Use 1-{IDENTIFIER_BYTES} bytes, no final dot or space, and no device names.

Console --ticks accepts 1-{SCRIPT_TICKS} for scripted runs and peer recordings at {TICK_HZ} Hz.
Timed --split-kbm accepts 1-{LIVE_TICKS}. DevKit play stops after {PLAY_TICKS} ticks
({} seconds of game time). Windows live play uses the declared actions
and local seats. For a timed window on Windows, run this from stage
  ax-console window game.axrom --session session.json --ticks {PLAY_TICKS} --split-kbm --out live

For longer Windows play, run ax-console game.axrom and choose Play locally.
The ROM is the only game file needed. Controls start on focus. Release any
held controls before playing. For 1-5 buttons alone use Space,
E, Q, F, R (P1) and right, left, middle, side mouse buttons (P2). Otherwise
P1 shares keyboard/mouse. WASD and arrows drive the first two vectors.
Standard gamepads fill remaining seats first. Scalars need a pad per seat.
Choose Controls in the launcher for bindings. F8 reconnects missing devices.
In an invited multiplayer room, press F8 when ready to start.
F11 toggles fullscreen. F10 alternates integer and fractional scaling
for games that use a logical canvas. The 3D scene uses native pixels.

Frame capture uses Vulkan. The software-vulkan profile in frames.json
requires a CPU Vulkan adapter such as Mesa Lavapipe. The vulkan profile
also allows a GPU. Check available devices with vulkaninfo if installed.
Run the same scenario without capture to check simulation separately.

Offline help is available via ax-console --help and ax-devkit --help.",
        PLAY_TICKS / TICK_HZ
    ))
}

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub version: u16,
    pub watches: Vec<(String, Option<u8>)>,
    pub checks: Vec<(u16, Vec<i32>)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub properties: Vec<Object<Property>>,
    pub remote: Option<u8>,
    pub arrivals: Vec<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prediction_window: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_work: Option<serde_json::Value>,
}

/// A closed set of assertions on an existing integer watch. The Console
/// evaluates them on confirmed observations, including when replayed.
#[derive(Clone, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Property {
    pub watch: String,
    #[serde(default)]
    pub from: u16,
    pub through: u16,
    pub value: Predicate,
    pub rule: Rule,
}

#[derive(Clone, Copy, serde::Deserialize, serde::Serialize)]
#[serde(
    untagged,
    expecting = "a signed 32-bit integer or an inclusive [low, high] pair"
)]
pub enum Predicate {
    Equal(i32),
    Range([i32; 2]),
}

#[derive(Clone, Copy, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Rule {
    Always,
    Eventually,
    Never,
    Enter(u16),
}

pub fn watch_label(key: &str, index: Option<u8>) -> String {
    index.map_or_else(|| key.to_owned(), |i| format!("{key}.{i}"))
}

/// Diagnostics built from validated names and host data, shared with Workshop.
pub fn replay_diagnostic(reason: &str) -> bool {
    matches!(
        reason,
        "unknown_watch"
            | "missing_integer_watch"
            | "invalid_schedule"
            | "identity_mismatch"
            | "unknown_identity"
    )
}

/// Validate the editable suite and the standalone plan with the same field paths.
/// Only validated watch names may appear in diagnostics. Resolve each property
/// to its input column once, before running the game.
pub fn check_observations(
    watches: &[(String, Option<u8>)],
    checks: &[(u16, Vec<i32>)],
    properties: &[Object<Property>],
    ticks: u16,
) -> Result<Vec<usize>, String> {
    if watches.is_empty() && !checks.is_empty() {
        return Err("checks need at least one watch".into());
    }
    // Even a single digit plus its separator takes two bytes per value in
    // every recorded row, including init. Reject impossible histories early.
    if watches.len() > RECORDING_HEADER / 2 / (usize::from(ticks) + 1) {
        return Err("watch history cannot fit in the recording header".into());
    }
    let mut seen = std::collections::BTreeMap::new();
    for (j, (key, index)) in watches.iter().enumerate() {
        if !(1..=64).contains(&key.len())
            || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return Err(format!(
                "watches[{j}][0] needs 1-64 ASCII letters, digits or underscores"
            ));
        }
        if *index == Some(0) {
            return Err(format!("watches[{j}][1] must be null or 1-255"));
        }
        if seen.insert(watch_label(key, *index), j).is_some() {
            return Err(format!("watches[{j}] duplicates an earlier watch"));
        }
    }
    for (j, (tick, row)) in checks.iter().enumerate() {
        if *tick >= ticks {
            return Err(format!(
                "checks[{j}][0] is {tick}. Use a tick from 0 through {}",
                ticks.saturating_sub(1)
            ));
        }
        if j != 0 && *tick <= checks[j - 1].0 {
            return Err(format!(
                "checks[{j}][0] must be later than tick {}",
                checks[j - 1].0
            ));
        }
        if row.len() != watches.len() {
            return Err(format!(
                "checks[{j}][1] needs one value per watch (expected {}, got {})",
                watches.len(),
                row.len()
            ));
        }
    }
    // Overlapping intervals can reuse a column. Bound their combined
    // work by the same number of observations as a full recording.
    let mut left = RECORDING_HEADER / 2;
    let mut columns = Vec::with_capacity(properties.len());
    for (j, Object(p)) in properties.iter().enumerate() {
        let Some(&column) = seen.get(&p.watch) else {
            return Err(format!(
                "properties[{j}].watch needs a declared watch such as score.2"
            ));
        };
        if p.from > p.through || p.through >= ticks {
            return Err(format!(
                "properties[{j}] needs 0 <= from <= through < {ticks}"
            ));
        }
        if matches!(p.value, Predicate::Range([low, high]) if low > high) {
            return Err(format!("properties[{j}].value needs low <= high"));
        }
        let span = usize::from(p.through - p.from) + 1;
        left = left.checked_sub(span).ok_or_else(|| format!(
            "properties[{j}] exceeds the total of {} observed ticks. Shorten or split the intervals.", RECORDING_HEADER / 2
        ))?;
        columns.push(column);
    }
    Ok(columns)
}

/// Compare against independently reconstructed provenance, not a trace or a version label.
pub fn compare_identity(
    expected: &serde_json::Value,
    actual: &serde_json::Value,
) -> Result<(), &'static str> {
    let Some(fields) = expected.as_object() else {
        return Err("unknown_identity");
    };
    if fields.is_empty()
        || fields
            .get("format")
            .is_some_and(|f| f["contract"].is_null() || actual["format"]["contract"].is_null())
        || fields
            .iter()
            .any(|(k, v)| v.is_null() || actual[k].is_null())
    {
        return Err("unknown_identity");
    }
    if actual != expected {
        return Err("identity_mismatch");
    }
    Ok(())
}

#[test]
fn incomplete_receipts_are_not_simulation_differences() {
    use serde_json::json;
    let id = json!({"player_sha256":"a","rules_sha256":"b","rom_sha256":"c","format":{"contract":1},"actions_sha256":"d","context_sha256":"e","inputs_sha256":"f"});
    assert_eq!(compare_identity(&id, &id), Ok(()));
    for key in id.as_object().unwrap().keys() {
        let mut changed = id.clone();
        changed[key] = json!("other");
        if key == "format" {
            changed[key] = json!({"contract":2});
        }
        assert_eq!(compare_identity(&id, &changed), Err("identity_mismatch"));
        changed.as_object_mut().unwrap().remove(key);
        assert_eq!(compare_identity(&id, &changed), Err("unknown_identity"));
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Expect {
    pub version: u16,
    pub seed: u16,
    pub tick: u16,
    // A null expectation means "still playing". A null field inside a
    // result is a mistake, so keep it distinct from an omitted key.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    teams: Option<bool>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    winners: Option<Vec<u8>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    scores: Option<Vec<i32>>,
}

pub(crate) fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

impl Expect {
    pub fn validate(
        &self,
        session: &ax_core::game::Context,
        ticks: u16,
    ) -> Result<ax_core::game::MatchResult, String> {
        if self.version != 1 {
            return Err(format!("expect.version is {}, use 1", self.version));
        }
        if self.seed != session.seed {
            return Err(format!(
                "expect.seed is {}, use the session seed {}",
                self.seed, session.seed
            ));
        }
        if self.tick >= ticks {
            return Err(format!(
                "expect.tick is {}, use a tick in 0..{ticks}",
                self.tick
            ));
        }
        self.result(session.teams.len(), Some(&session.teams))
    }

    // A suite knows the number of seats before a session is selected.
    // The final check uses its actual team IDs, which need not be consecutive.
    pub fn result(
        &self,
        slots: usize,
        teams: Option<&[Option<u8>]>,
    ) -> Result<ax_core::game::MatchResult, String> {
        use ax_core::game::{MatchResult, Outcome, OutcomeKind};
        let outcome = match (&self.scores, &self.winners, self.teams) {
            (Some(scores), None, None) => {
                if scores.len() != slots {
                    return Err(format!(
                        "expect.scores has {} entries, supply one for each of {slots} seats",
                        scores.len()
                    ));
                }
                Outcome {
                    kind: OutcomeKind::Scores,
                    teams: false,
                    values: (1u8..).zip(scores.iter().copied()).collect(),
                }
            }
            (None, Some(ids), None | Some(true)) => {
                let by_team = self.teams.is_some();
                let mut values = std::collections::BTreeMap::new();
                if ids.is_empty() {
                    return Err("expect.winners needs at least one ID".into());
                }
                if ids.len() > slots {
                    return Err(format!(
                        "expect.winners has more IDs than the {slots} seats"
                    ));
                }
                for &id in ids {
                    let known = if by_team {
                        teams.is_none_or(|row| row.contains(&Some(id)))
                    } else {
                        usize::from(id) <= slots
                    };
                    if id == 0 || !known {
                        let kind = if by_team { "team" } else { "seat" };
                        return Err(format!("expect.winners contains unknown {kind} {id}"));
                    }
                    if values.insert(id, 1).is_some() {
                        return Err(format!("expect.winners repeats ID {id}"));
                    }
                }
                Outcome {
                    kind: OutcomeKind::Winners,
                    teams: by_team,
                    values,
                }
            }
            _ => {
                return Err(
                    "use expect.scores or expect.winners. Add teams:true only for team winners"
                        .into(),
                );
            }
        };
        Ok(MatchResult {
            tick: self.tick.into(),
            outcome,
        })
    }
}

// Private output switch, not a credential. Older Consoles require literal
// --out and will refuse this before creating a receipt or admitting Game.
pub const DEVKIT_OUT: &str = concat!("--devkit-out=", env!("AX_BUILD_PAIR"));

#[cfg(windows)]
pub fn attach_cli(uses_stdout: bool) {
    use windows_sys::Win32::{
        Storage::FileSystem::{FILE_TYPE_UNKNOWN, GetFileType},
        System::Console::{
            ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE,
            STD_OUTPUT_HANDLE, SetStdHandle,
        },
    };
    // SAFETY: single-threaded startup. Attachment can replace all three handles.
    unsafe {
        let streams = [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE].map(|id| {
            let handle = GetStdHandle(id);
            (id, handle, GetFileType(handle) != FILE_TYPE_UNKNOWN)
        });
        if streams[2].2 && (!uses_stdout || streams[1].2) {
            return;
        }
        if AttachConsole(ATTACH_PARENT_PROCESS) != 0 {
            for (id, handle, valid) in streams {
                if valid {
                    SetStdHandle(id, handle);
                }
            }
        }
    }
}

/// Bounded reads stop at limit + 1. A short read or a changed file may give only a lower bound.
pub fn input_size(metadata: io::Result<fs::Metadata>, read: usize) -> String {
    metadata
        .ok()
        .filter(|m| regular(m) && m.len() >= read as u64)
        .map_or_else(|| format!("at least {read}"), |m| m.len().to_string())
}

pub fn regular(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return false; // reparse point
        }
    }
    meta.is_file()
}

pub const IDENTIFIER_BYTES: usize = 128;

pub fn check_name(name: &str, allow_spaces: bool) -> Result<(), &'static str> {
    if !(1..=IDENTIFIER_BYTES).contains(&name.len()) {
        return Err("use 1-128 bytes");
    }
    if !name.as_bytes()[0].is_ascii_alphanumeric() {
        return Err("start with an ASCII letter or digit");
    }
    if name.ends_with('.') {
        return Err("do not end with a dot");
    }
    if allow_spaces && name.ends_with(' ') {
        return Err("do not end with a space");
    }
    if !name
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b) || (allow_spaces && b == b' '))
    {
        return Err(if allow_spaces {
            "use ASCII letters, digits or . _ - and interior spaces"
        } else {
            "use ASCII letters, digits or . _ -"
        });
    }
    Ok(())
}

// Portable leaf names only, including on Unix. Exclude Win32 devices and streams.
pub fn leaf(name: &str) -> Result<(), &'static str> {
    check_name(name, true)?;
    if ax_core::cartridge::device_name(name) {
        return Err("reserved device name; choose another name");
    }
    Ok(())
}

pub fn create(name: &Path) -> io::Result<&Path> {
    let builder = &mut fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(name)?;
    Ok(name)
}
