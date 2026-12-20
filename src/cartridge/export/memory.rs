//! Import jobs share the host with the editor, drivers and other applications.
//! This is a local scheduling decision, never an input to the cartridge or Game.

/// Leave half of currently available memory for the rest of the system. The
/// worker installs an OS limit as well. Individual reads still have to succeed.
pub fn import_memory() -> Option<usize> {
    let bytes = available()? / 2;
    #[cfg(target_os = "linux")]
    let bytes = bytes.min(address_limit()?);
    Some(bytes.min(isize::MAX as u64 - 1) as usize)
}

// The worker's ceiling applies to the entire process. In a constrained
// process the executable, shared libraries and prior assets already occupy
// some of that address space before we start preparing the next asset.
pub(super) fn workspace() -> usize {
    let bytes = import_memory().unwrap_or(128 << 20);
    #[cfg(target_os = "linux")]
    if let Some(limit) = address_limit().filter(|&n| n != libc::RLIM_INFINITY) {
        let mapped = proc_bytes("/proc/self/status", "VmSize:").unwrap_or(limit);
        return bytes.min(limit.saturating_sub(mapped) as usize);
    }
    bytes
}

#[cfg(target_os = "linux")]
fn address_limit() -> Option<u64> {
    let mut inherited = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: the output points to a live rlimit with the platform layout.
    (unsafe { libc::getrlimit(libc::RLIMIT_AS, &mut inherited) } == 0).then_some(inherited.rlim_cur)
}

#[cfg(target_os = "linux")]
fn proc_bytes(path: &str, key: &str) -> Option<u64> {
    let info = std::fs::read_to_string(path).ok()?;
    info.lines()
        .find_map(|s| s.strip_prefix(key))?
        .split_whitespace()
        .next()?
        .parse::<u64>()
        .ok()?
        .checked_mul(1024)
}

#[cfg(windows)]
fn available() -> Option<u64> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: status has the required size and is writable for the call.
    (unsafe { GlobalMemoryStatusEx(&mut status) } != 0).then(|| {
        status
            .ullAvailPhys
            .min(status.ullAvailPageFile)
            .min(status.ullAvailVirtual)
    })
}

#[cfg(target_os = "linux")]
fn available() -> Option<u64> {
    use std::{fs::read_to_string, path::Path};

    let mut free = proc_bytes("/proc/meminfo", "MemAvailable:")?;
    // In containers /proc/meminfo can describe the host. Respect finite
    // cgroup v2 ceilings on the current group and its visible parents.
    let base = Path::new("/sys/fs/cgroup");
    let groups = read_to_string("/proc/self/cgroup").unwrap_or_default();
    let path = groups
        .lines()
        .find_map(|s| s.strip_prefix("0::/"))
        .unwrap_or("");
    let mut group = base.to_owned();
    for component in Path::new(path).components() {
        if let std::path::Component::Normal(name) = component {
            group.push(name);
        }
    }
    for dir in group.ancestors().take_while(|p| p.starts_with(base)) {
        let field = |name: &str| {
            read_to_string(dir.join(name))
                .ok()?
                .trim()
                .parse::<u64>()
                .ok()
        };
        if let (Some(limit), Some(current)) = (field("memory.max"), field("memory.current")) {
            // Ordinary file cache can otherwise make a second import look
            // impossible as soon as the first one has filled the cgroup.
            let inactive = read_to_string(dir.join("memory.stat"))
                .ok()
                .and_then(|stat| {
                    stat.lines()
                        .find_map(|line| line.strip_prefix("inactive_file ")?.parse::<u64>().ok())
                })
                .unwrap_or(0);
            free = free.min(limit.saturating_sub(current.saturating_sub(inactive)));
        }
    }
    Some(free)
}

#[cfg(not(any(windows, target_os = "linux")))]
fn available() -> Option<u64> {
    None
}
