//! Luau's compiler has neither a VM allocator nor an interrupt hook. Run it in
//! a disposable copy of this host, never a program selected by PATH or the ROM.
use super::{Fault, Game, compiler};
use sha2::{Digest, Sha256};
use std::{
    env,
    io::{self, Read, Write},
    process::{self, Command, Stdio},
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

// Only the executable's bootstrap can opt this process into self-launch.
static WORKER_ARGS: OnceLock<&[&str]> = OnceLock::new();
const MARKER: &str = "AX_COMPILER_CHILD";
const PLAY: &str = "1";
const EXPORT: &str = "export";
const GENERATOR: &str = "generator";
const RECIPES: &str = "recipes";
const PREPARE: &str = "prepare";
const SYNTAX: i32 = 73;
const STOPPED: i32 = 5;
pub(crate) const DIAGNOSTIC_CHARS: usize = 200;
// The wrapper length is bounded by the 4 MiB reply. A flagged reply
// includes a u16 byte length and optional hierarchy reads before the chunks.
const HAS_READS: u32 = 1 << 31;

#[cfg(target_os = "linux")]
pub fn limit_worker(seconds: u64, memory_bytes: usize) -> Option<()> {
    for (resource, limit) in [
        (libc::RLIMIT_AS, memory_bytes as libc::rlim_t),
        (libc::RLIMIT_CPU, seconds as libc::rlim_t),
        (libc::RLIMIT_CORE, 0),
    ] {
        let bounds = libc::rlimit {
            rlim_cur: limit,
            rlim_max: limit,
        };
        // Only the disposable worker process; both bounds are set together.
        if unsafe { libc::setrlimit(resource, &bounds) } != 0 {
            return None;
        }
    }
    Some(())
}

#[cfg(windows)]
pub fn limit_worker(
    seconds: u64,
    memory_bytes: usize,
) -> Option<std::os::windows::io::OwnedHandle> {
    use std::{
        os::windows::io::{FromRawHandle, OwnedHandle},
        ptr,
    };
    use windows_sys::Win32::System::{JobObjects::*, Threading::GetCurrentProcess};
    let limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION {
        BasicLimitInformation: JOBOBJECT_BASIC_LIMIT_INFORMATION {
            LimitFlags: JOB_OBJECT_LIMIT_JOB_TIME | JOB_OBJECT_LIMIT_PROCESS_MEMORY,
            PerJobUserTimeLimit: seconds as i64 * 10_000_000,
            ..Default::default()
        },
        ProcessMemoryLimit: memory_bytes,
        ..Default::default()
    };
    // One unnamed, non-inheritable job. Keep it open through both compiles.
    unsafe {
        let job = CreateJobObjectW(ptr::null(), ptr::null());
        if job.is_null() {
            return None;
        }
        let owner = OwnedHandle::from_raw_handle(job);
        (SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            ptr::from_ref(&limits).cast(),
            size_of_val(&limits) as u32,
        ) != 0
            && AssignProcessToJobObject(job, GetCurrentProcess()) != 0)
            .then_some(owner)
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
pub fn limit_worker(_: u64, _: usize) -> Option<()> {
    None
}

// Job time is checked only periodically. Sample all worker threads while
// compiling and check once more at EOF, including kernel time and startup.
#[cfg(windows)]
fn within_cpu_limit(child: &process::Child) -> bool {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::{Foundation::FILETIME, System::Threading::GetProcessTimes};
    let [mut start, mut end, mut kernel, mut user] = [FILETIME::default(); 4];
    // The child owns this process handle; all four outputs are distinct.
    let ok = unsafe {
        GetProcessTimes(
            child.as_raw_handle(),
            &mut start,
            &mut end,
            &mut kernel,
            &mut user,
        )
    };
    let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    ok != 0 && ticks(kernel).saturating_add(ticks(user)) < Game::COMPILER_SECONDS * 10_000_000
}

/// Call first in the executable's `main`, before argument parsing or application
/// setup. Opts this process into bounded compilation for [`Game::start`] and
/// [`Game::from_rom`]. In a compiler child this handles the request and exits
/// without returning to the application. Keep the executable trusted and stable.
pub fn init_compiler() {
    bootstrap(&["--ax-compile-worker"], |_, _| {});
}

// Libtest owns main. Each Game test opts in explicitly; the child runs only
// the matching root test, with any quota probe inside the same OS limits.
#[doc(hidden)]
pub fn init_test_compiler(probe: fn(&str, &mlua::chunk::Compiler)) {
    bootstrap(&["--exact", "ax_compile_worker"], probe);
}

fn bootstrap(args: &'static [&'static str], probe: fn(&str, &mlua::chunk::Compiler)) {
    if env::var_os(MARKER).is_none() || !env::args_os().skip(1).eq(args.iter().copied()) {
        WORKER_ARGS.get_or_init(|| args);
        return;
    }
    let Some(_limits) = limit_worker(Game::COMPILER_SECONDS, Game::COMPILER_BYTES) else {
        process::exit(STOPPED);
    };
    let mut source = Vec::new();
    if io::stdin()
        .take(Game::COMPILER_INPUT as u64 + 1)
        .read_to_end(&mut source)
        .is_err()
        || source.len() > Game::COMPILER_INPUT
    {
        process::exit(STOPPED);
    }
    let mode = env::var_os(MARKER).unwrap();
    let result = if mode == RECIPES || mode == PREPARE {
        // One bounded child for the entire set, including import parsing.
        // Never load or run a project chunk while inspecting a cartridge.
        let Ok(grants) = super::source::Grants::texture() else {
            process::exit(STOPPED);
        };
        crate::cartridge::export::check_recipes(&source, mode == PREPARE, |s| {
            match chunks(s, probe, true, Some(&grants)) {
                Ok(c) => Ok((c.wrapper, c.guest)),
                Err(Fault::Invalid(why)) => Err(why),
                Err(_) => process::exit(STOPPED),
            }
        })
        .map_err(|why| diagnostic(&why))
    } else {
        let Ok(text) = str::from_utf8(&source) else {
            process::exit(STOPPED);
        };
        chunks(text, probe, mode == GENERATOR, None).map(frame)
    };
    let mut reply = match result {
        Ok(reply) => reply,
        Err(Fault::Invalid(message)) => {
            // A diagnostic is never a successful reply. Only the authoring
            // host exposes it, with the corresponding local source location.
            if (mode == EXPORT || mode == GENERATOR || mode == RECIPES || mode == PREPARE)
                && io::stderr().write_all(message.as_bytes()).is_err()
            {
                process::exit(STOPPED);
            }
            process::exit(SYNTAX);
        }
        Err(_) => process::exit(STOPPED),
    };
    // Only this child writes the private reply pipe. stdout belongs to libtest.
    if reply.len() + 32 > Game::COMPILER_REPLY {
        process::exit(STOPPED);
    }
    reply.extend(Sha256::digest(&reply));
    if io::stderr().write_all(&reply).is_err() {
        process::exit(STOPPED);
    }
    process::exit(0);
}

fn frame(
    Chunks {
        wrapper,
        guest,
        reads,
    }: Chunks,
) -> Vec<u8> {
    // Frame both chunks together; never interpret diagnostics as bytecode.
    let mut size = wrapper.len() as u32;
    if !reads.is_empty() {
        size |= HAS_READS;
    }
    let mut reply = size.to_le_bytes().to_vec();
    if !reads.is_empty() {
        reply.extend((reads.len() as u16).to_le_bytes());
        reply.extend(reads);
    }
    reply.extend(wrapper);
    reply.extend(guest);
    reply
}

pub(super) struct Chunks {
    pub wrapper: Vec<u8>,
    pub guest: Vec<u8>,
    pub reads: Vec<u8>,
}

fn diagnostic(message: &str) -> Fault {
    Fault::Invalid(
        message
            .chars()
            .filter(|c| !c.is_control())
            .take(DIAGNOSTIC_CHARS)
            .collect(),
    )
}

fn chunks(
    source: &str,
    probe: fn(&str, &mlua::chunk::Compiler),
    generator: bool,
    grants: Option<&super::source::Grants>,
) -> Result<Chunks, Fault> {
    let compiler = compiler();
    let mut reads = if generator {
        Vec::new()
    } else {
        vec![0; (source.len() + 1).min(u16::MAX as usize)]
    };
    probe(source, &compiler);
    use super::source::Rejection;
    let mut lengths = super::source::Lengths::default();
    let status = super::source::parse_with_reads(
        source,
        &mut [],
        &mut reads,
        generator,
        Some(&mut lengths),
        grants,
    );
    match &status {
        Err(Rejection::Stopped) => return Err(Fault::Compiler),
        Err(e @ Rejection::Policy(..)) => return Err(Fault::Invalid(e.to_string())),
        // Ask Luau for a detailed syntax error only for text.
        Err(Rejection::Syntax(_))
            if crate::cartridge::check_text(source.as_bytes(), 0).is_err() =>
        {
            return Err(Fault::Invalid("1: expected Game text".into()));
        }
        _ => {}
    }
    // Keep both chunks in the isolated compiler. Only Game chunks using
    // length return a factory. The binding stays outside user globals.
    let authority;
    let wrapper = if generator {
        crate::cartridge::generation::DRIVER
    } else {
        authority = format!(
            "local bindLength = {}; {}",
            lengths.active(),
            include_str!("authority.luau")
        );
        &authority
    };
    let wrapper = compiler.compile(wrapper).map_err(|_| Fault::Compiler)?;
    let adjusted = lengths.lower(source).ok_or(Fault::Compiler)?;
    let guest = compiler
        .compile(adjusted.as_bytes())
        .map_err(|error| match error {
            mlua::Error::SyntaxError { message, .. } => diagnostic(&message),
            _ => Fault::Compiler,
        })?;
    let (_, used) = status.map_err(|error| Fault::Invalid(error.to_string()))?;
    // Both chunks, a u32 wrapper length and the SHA-256 trailer.
    let size = 4 + wrapper.len() + guest.len() + 32;
    if size > Game::COMPILER_REPLY {
        return Err(Fault::Compiler);
    }
    reads.truncate(if size + 2 + used <= Game::COMPILER_REPLY {
        used
    } else {
        0
    });
    Ok(Chunks {
        wrapper,
        guest,
        reads,
    })
}

/// DevKit validates the exact entry before publication without executing it.
/// The Workshop import worker is already isolated. Trusted library builders
/// that never opted into host re-entry also compile in their calling process.
pub(crate) fn validate_entry(source: &str) -> Result<usize, String> {
    let result = if WORKER_ARGS.get().is_some() {
        worker(source, EXPORT, None)
    } else {
        chunks(source, |_, _| {}, false, None)
    };
    match result {
        Ok(chunks) => Ok(chunks.guest.len()),
        Err(Fault::Invalid(message)) => Err(message),
        _ => Err(
            "1: Game compiler stopped. Check host resources and simplify the linked entry.".into(),
        ),
    }
}

pub(super) fn compile(
    source: &str,
    diagnostics: Option<&super::Diagnostics>,
) -> Result<Chunks, Fault> {
    let Some(report) = diagnostics.filter(|d| d.is_player()) else {
        return worker(source, PLAY, None);
    };
    // Use the same isolated Luau compiler and bounded diagnostic as export.
    // Only the numeric location can cross into the player's report.
    match worker(source, EXPORT, None) {
        Err(Fault::Invalid(reason)) => {
            report.invalid_source(&reason);
            Err(Fault::Invalid("invalid Game source".into()))
        }
        other => other,
    }
}

#[test]
fn compiled_chunks_match_independent_compiler() {
    let source = include_str!("../../tests/fixtures/conformance/arithmetic_closure.luau");
    let compiled = chunks(source, |_, _| {}, false, None).unwrap();
    let reference = mlua::chunk::Compiler::new()
        .set_optimization_level(0)
        .set_debug_level(1);
    let wrapper = format!(
        "local bindLength = false; {}",
        include_str!("authority.luau")
    );
    let expected_wrapper = reference.compile(wrapper).unwrap();
    let expected_guest = reference.compile(source).unwrap();
    for (name, actual, expected) in [
        ("Game wrapper", &compiled.wrapper, &expected_wrapper),
        ("guest", &compiled.guest, &expected_guest),
    ] {
        assert!(
            actual == expected,
            "{name} differs at byte {} ({} vs {} bytes)",
            actual
                .iter()
                .zip(expected)
                .take_while(|(a, b)| a == b)
                .count(),
            actual.len(),
            expected.len()
        );
    }
    let optimized = mlua::chunk::Compiler::new()
        .set_optimization_level(2)
        .set_debug_level(1)
        .compile(source)
        .unwrap();
    assert!(
        compiled.guest != optimized,
        "guest witness must differ at O2"
    );
}

#[test]
fn player_compile_failure_keeps_only_the_linked_line() {
    crate::ax_compile_worker();
    let report = super::Diagnostics::player();
    assert!(matches!(
        compile("local ok = 1\nlocal = 'PRIVATE'\n", Some(&report)),
        Err(Fault::Invalid(ref s)) if s == "invalid Game source"
    ));
    assert_eq!(
        report.take(),
        Some((Some(2), "Luau could not compile this entry.".into()))
    );
    compile("return 1", Some(&report)).unwrap();
    assert!(report.take().is_none());
}

pub(crate) fn compile_generator(
    source: &str,
    cancel: &AtomicBool,
) -> Result<(Vec<u8>, Vec<u8>), Fault> {
    worker(source, GENERATOR, Some(cancel)).map(|result| (result.wrapper, result.guest))
}

pub(crate) fn inspect_recipes(data: &[u8]) -> Result<Vec<u8>, Fault> {
    exchange(data, RECIPES, None)
}

pub(crate) fn prepare_recipes(data: &[u8]) -> Result<Vec<u8>, Fault> {
    exchange(data, PREPARE, None)
}

fn exchange(source: &[u8], mode: &str, cancel: Option<&AtomicBool>) -> Result<Vec<u8>, Fault> {
    let args = WORKER_ARGS
        .get()
        .ok_or("call game::init_compiler first in main")?;
    if env::var_os(MARKER).is_some() {
        return Err(Fault::Compiler);
    }
    if source.len() > Game::COMPILER_INPUT {
        return Err(Fault::Invalid("compiler input limit".into()));
    }
    #[cfg(target_os = "linux")]
    let image = "/proc/self/exe";
    #[cfg(not(target_os = "linux"))]
    let image = env::current_exe().map_err(|_| Fault::Compiler)?;
    let mut child = Command::new(image)
        .args(*args)
        .env(MARKER, mode)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| Fault::Compiler)?;
    let mut input = child.stdin.take().unwrap();
    let output = child.stderr.take().unwrap();
    // Include blocked pipe I/O in the deadline. Kill before joining the sender,
    // and reap the child on every path before constructing a VM.
    let started = Instant::now();
    let reply = thread::scope(|scope| {
        let (tx, rx) = mpsc::channel();
        let sender = thread::Builder::new().spawn_scoped(scope, move || {
            let mut reply = if mode == GENERATOR || mode == PREPARE {
                Vec::with_capacity(Game::COMPILER_REPLY + 1)
            } else {
                Vec::new()
            };
            let sent = input.write_all(source);
            drop(input);
            let read = output
                .take(Game::COMPILER_REPLY as u64 + 1)
                .read_to_end(&mut reply);
            let _ = tx.send(sent.and(read).map(|_| reply));
        });
        let reply = sender.ok().and_then(|_| {
            loop {
                if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
                    return None;
                }
                let remaining = Game::COMPILER_TIMEOUT.checked_sub(started.elapsed())?;
                let received = rx.recv_timeout(remaining.min(Duration::from_millis(10)));
                #[cfg(windows)]
                if !within_cpu_limit(&child) {
                    return None;
                }
                match received {
                    Ok(result) => return result.ok().filter(|r| r.len() <= Game::COMPILER_REPLY),
                    Err(mpsc::RecvTimeoutError::Disconnected) => return None,
                    Err(mpsc::RecvTimeoutError::Timeout) => (),
                }
            }
        });
        if reply.is_none() {
            let _ = child.kill();
        }
        let status = child.wait().map_err(|_| Fault::Compiler)?;
        match (status.code(), reply) {
            (Some(SYNTAX), Some(r)) if mode == PLAY && r.is_empty() => {
                Err(Fault::Invalid("invalid Game source".into()))
            }
            (Some(SYNTAX), Some(r)) if mode != PLAY && r.len() <= 4 * DIAGNOSTIC_CHARS => {
                // A retained message must not keep the entire compiler pipe buffer.
                let text = str::from_utf8(&r).map_err(|_| Fault::Compiler)?;
                Err(Fault::Invalid(text.to_owned()))
            }
            (Some(0), Some(r)) => Ok(r),
            _ => Err(Fault::Compiler),
        }
    })?;
    let (data, digest) = reply.split_at(reply.len().saturating_sub(32));
    if Sha256::digest(data)[..] != *digest {
        return Err(Fault::Compiler);
    }
    let len = data.len();
    let mut reply = reply;
    reply.truncate(len);
    Ok(reply)
}

fn worker(source: &str, mode: &str, cancel: Option<&AtomicBool>) -> Result<Chunks, Fault> {
    let data = exchange(source.as_bytes(), mode, cancel)?;
    if data.len() < 6 {
        return Err(Fault::Compiler);
    }
    let size = u32::from_le_bytes(data[..4].try_into().unwrap());
    let (reads, chunks) = if size & HAS_READS != 0 {
        let len = u16::from_le_bytes(data[4..6].try_into().unwrap()) as usize;
        let (reads, chunks) = data[6..].split_at_checked(len).ok_or(Fault::Compiler)?;
        if reads.first() != Some(&0) || reads.last() != Some(&0) {
            return Err(Fault::Compiler);
        }
        (reads, chunks)
    } else {
        (&[][..], &data[4..])
    };
    let n = (size & !HAS_READS) as usize;
    if n == 0 || n >= chunks.len() || (mode == GENERATOR && !reads.is_empty()) {
        return Err(Fault::Compiler);
    }
    let (wrapper, guest) = chunks.split_at(n);
    Ok(Chunks {
        wrapper: wrapper.to_vec(),
        guest: guest.to_vec(),
        reads: reads.to_vec(),
    })
}
