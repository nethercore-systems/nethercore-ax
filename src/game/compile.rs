//! Luau's compiler has neither a VM allocator nor an interrupt hook. Run it in
//! a disposable copy of this host, never a program selected by PATH or the ROM.
use super::{Fault, Game, compiler};
use sha2::{Digest, Sha256};
use std::{
    env,
    io::{self, Read, Write},
    process::{self, Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

const CHILD: &str = "ax_compile_worker";
const MARKER: &str = "AX_COMPILER_CHILD";
const SYNTAX: i32 = 73;
const STOPPED: i32 = 5;

#[cfg(target_os = "linux")]
fn install() -> Option<()> {
    for (resource, limit) in [
        (libc::RLIMIT_AS, Game::COMPILER_BYTES as libc::rlim_t),
        (libc::RLIMIT_CPU, Game::COMPILER_SECONDS as libc::rlim_t),
        (libc::RLIMIT_CORE, 0),
    ] {
        let bounds = libc::rlimit {
            rlim_cur: limit,
            rlim_max: limit,
        };
        // Only the disposable compiler process; both bounds are set together.
        if unsafe { libc::setrlimit(resource, &bounds) } != 0 {
            return None;
        }
    }
    Some(())
}

#[cfg(windows)]
fn install() -> Option<std::os::windows::io::OwnedHandle> {
    use std::{
        os::windows::io::{FromRawHandle, OwnedHandle},
        ptr,
    };
    use windows_sys::Win32::System::{JobObjects::*, Threading::GetCurrentProcess};
    let limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION {
        BasicLimitInformation: JOBOBJECT_BASIC_LIMIT_INFORMATION {
            LimitFlags: JOB_OBJECT_LIMIT_JOB_TIME | JOB_OBJECT_LIMIT_PROCESS_MEMORY,
            PerJobUserTimeLimit: Game::COMPILER_SECONDS as i64 * 10_000_000,
            ..Default::default()
        },
        ProcessMemoryLimit: Game::COMPILER_BYTES,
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
fn install() -> Option<()> {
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

/// Host entry point. Also called by an identically named test in each host
/// harness so Game tests re-exec their own image, not a sibling executable.
#[doc(hidden)]
pub fn compiler_worker(probe: fn(&str, &mlua::chunk::Compiler)) {
    if env::var_os(MARKER).is_none() || !env::args_os().skip(1).eq(["--exact", CHILD]) {
        return;
    }
    let Some(_limits) = install() else {
        process::exit(STOPPED);
    };
    let mut source = String::new();
    if io::stdin()
        .take(Game::COMPILER_INPUT as u64 + 1)
        .read_to_string(&mut source)
        .is_err()
        || source.len() > Game::COMPILER_INPUT
    {
        process::exit(STOPPED);
    }
    let compiler = compiler();
    let Ok(wrapper) = compiler.compile(include_str!("authority.luau")) else {
        process::exit(STOPPED)
    };
    probe(&source, &compiler);
    let Ok(guest) = compiler.compile(&source) else {
        process::exit(SYNTAX)
    };
    // Only this child writes the private reply pipe. stdout belongs to libtest.
    // Frame both chunks together; never interpret diagnostics as bytecode.
    let mut reply = (wrapper.len() as u32).to_le_bytes().to_vec();
    reply.extend(wrapper);
    reply.extend(guest);
    reply.extend(Sha256::digest(&reply));
    if reply.len() > Game::COMPILER_REPLY || io::stderr().write_all(&reply).is_err() {
        process::exit(STOPPED);
    }
    process::exit(0);
}

pub(super) fn compile(source: &str) -> Result<(Vec<u8>, Vec<u8>), Fault> {
    // A host missing the worker entry point must never recursively launch itself.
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
        .args(["--exact", CHILD])
        .env(MARKER, "1")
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
            let mut reply = Vec::new();
            let sent = input.write_all(source.as_bytes());
            drop(input);
            let read = output
                .take(Game::COMPILER_REPLY as u64 + 1)
                .read_to_end(&mut reply);
            let _ = tx.send(sent.and(read).map(|_| reply));
        });
        let reply = sender.ok().and_then(|_| {
            loop {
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
            (Some(SYNTAX), Some(r)) if r.is_empty() => {
                Err(Fault::Invalid("invalid Game source".into()))
            }
            (Some(0), Some(r)) => Ok(r),
            _ => Err(Fault::Compiler),
        }
    })?;
    let (data, digest) = reply.split_at(reply.len().saturating_sub(32));
    if data.len() < 6 || Sha256::digest(data)[..] != *digest {
        return Err(Fault::Compiler);
    }
    let n = u32::from_le_bytes(data[..4].try_into().unwrap()) as usize;
    if n == 0 || n >= data.len() - 4 {
        return Err(Fault::Compiler);
    }
    let (wrapper, guest) = data[4..].split_at(n);
    Ok((wrapper.to_vec(), guest.to_vec()))
}
