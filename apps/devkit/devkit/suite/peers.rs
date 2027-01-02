//! Stock Console loopback peers with an optional opaque parent relay.
mod compare;
mod relay;
#[cfg(test)]
mod tests;

use super::*;
use crate::roster::{local_seats, valid_owners};
use crate::{USAGE, tickets};
use ax_core::cartridge;
use compare::{
    Fingerprint, compare_cross, compare_stage_peers, compare_straight_peers, parse_fingerprints,
    validate_interrupted, validate_peer, validate_straight,
};
use relay::{LinkSettings, Relay, bind_proxy, bound_rows, proxy_rows};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs, io,
    path::Path,
    process::ExitStatus,
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

type ResultOf<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const POLL: Duration = Duration::from_millis(1);

fn cancelled(stop: &Path) -> bool {
    !matches!(stop.symlink_metadata(), Err(e) if e.kind() == io::ErrorKind::NotFound)
}

fn check_stop(stop: &Path) -> Result<(), Error> {
    if cancelled(stop) {
        return Err(Error::Stage("Peers cancelled by STOP.".into()));
    }
    Ok(())
}

fn reject_existing(dir: &Path) -> Result<(), Error> {
    match dir.symlink_metadata() {
        Ok(_) => Err(Error::Stage(
            "Output folder already exists. Choose a new name.".into(),
        )),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(Error::Stage(format!("Cannot inspect output folder: {e}"))),
    }
}

struct PeersOptions {
    suite: Option<String>,
    scenario: Option<String>,
    owners: Option<String>,
    delay_ms: Option<u64>,
    jitter_ms: Option<u64>,
    seed: Option<u64>,
    loss_at: Option<u16>,
    disconnect_at: Option<u16>,
}

impl PeersOptions {
    fn parse(options: &[std::ffi::OsString]) -> ResultOf<Self> {
        let mut parsed = Self {
            suite: None,
            scenario: None,
            owners: None,
            delay_ms: None,
            jitter_ms: None,
            seed: None,
            loss_at: None,
            disconnect_at: None,
        };
        let mut args = options.iter();
        let value = |args: &mut std::slice::Iter<'_, std::ffi::OsString>| -> ResultOf<String> {
            let text = args
                .next()
                .and_then(|s| s.to_str())
                .filter(|value| !value.starts_with("--"));
            Ok(text.map(str::to_owned).ok_or(USAGE)?)
        };
        let number =
            |text: String| -> ResultOf<u64> { Ok(text.parse::<u64>().map_err(|_| USAGE)?) };
        while let Some(arg) = args.next() {
            match arg.to_str() {
                Some("--suite") if parsed.suite.is_none() => parsed.suite = Some(value(&mut args)?),
                Some("--scenario") if parsed.scenario.is_none() => {
                    parsed.scenario = Some(value(&mut args)?)
                }
                Some("--owners") if parsed.owners.is_none() => {
                    parsed.owners = Some(value(&mut args)?)
                }
                Some("--delay-ms") if parsed.delay_ms.is_none() => {
                    parsed.delay_ms = Some(number(value(&mut args)?)?)
                }
                Some("--jitter-ms") if parsed.jitter_ms.is_none() => {
                    parsed.jitter_ms = Some(number(value(&mut args)?)?)
                }
                Some("--seed") if parsed.seed.is_none() => {
                    parsed.seed = Some(number(value(&mut args)?)?)
                }
                Some("--loss-at") if parsed.loss_at.is_none() => {
                    parsed.loss_at =
                        Some(number(value(&mut args)?)?.try_into().map_err(|_| USAGE)?);
                }
                Some("--disconnect-at") if parsed.disconnect_at.is_none() => {
                    parsed.disconnect_at =
                        Some(number(value(&mut args)?)?.try_into().map_err(|_| USAGE)?);
                }
                _ => return Err(USAGE.into()),
            }
        }
        if parsed.scenario.is_none() {
            return Err(USAGE.into());
        }
        if parsed.jitter_ms.is_some() != parsed.seed.is_some() {
            return Err(Box::new(Error::Stage(
                "Use --jitter-ms and --seed together.".into(),
            )));
        }
        if parsed.loss_at.is_some() && parsed.disconnect_at.is_some() {
            return Err(Box::new(Error::Stage(
                "Use either --loss-at or --disconnect-at.".into(),
            )));
        }
        let delay = parsed.delay_ms.unwrap_or(0);
        let jitter = parsed.jitter_ms.unwrap_or(0);
        let total = delay
            .checked_add(jitter)
            .ok_or_else(|| Error::Stage("Link delay is too large.".into()))?;
        let wait_ms = u64::try_from(launch::PEER_WAIT.as_millis()).unwrap_or(u64::MAX);
        if total >= wait_ms {
            return Err(Box::new(Error::Stage(format!(
                "--delay-ms plus --jitter-ms must be below the {wait_ms} ms peer wait timeout."
            ))));
        }
        Ok(parsed)
    }

    fn impaired(&self) -> bool {
        self.delay_ms.is_some()
            || self.jitter_ms.is_some()
            || self.loss_at.is_some()
            || self.disconnect_at.is_some()
    }

    fn link(&self, ticks: u16) -> Result<Option<LinkSettings>, Error> {
        if !self.impaired() {
            return Ok(None);
        }
        let link = LinkSettings {
            delay_ms: self.delay_ms.unwrap_or(0),
            jitter_ms: self.jitter_ms.unwrap_or(0),
            seed: self.seed,
            loss_at: self.loss_at,
            disconnect_at: self.disconnect_at,
        };
        for (name, tick) in [
            ("--loss-at", link.loss_at),
            ("--disconnect-at", link.disconnect_at),
        ] {
            if let Some(t) = tick
                && t >= ticks
            {
                return Err(Error::Stage(format!(
                    "{name} must name a zero-based tick before {ticks}."
                )));
            }
        }
        Ok(Some(link))
    }
}

struct Roster {
    owners: Vec<u8>,
    consoles: usize,
    slots: Vec<Vec<u8>>,
    limit: usize,
}

impl Roster {
    fn new(option: Option<&str>, slots: usize, limit: usize) -> Result<Self, Error> {
        if slots < 2 {
            return Err(Error::Stage(
                "Peers needs at least two player seats and two Consoles.".into(),
            ));
        }
        let owners = match option {
            Some(list) => {
                let words: Vec<_> = list.split(',').collect();
                if words.len() != slots {
                    return Err(Error::Stage(format!(
                        "--owners needs one Console number for each of the {slots} seats."
                    )));
                }
                let mut owners = Vec::with_capacity(slots);
                for word in words {
                    if word.is_empty()
                        || !word.bytes().all(|b| b.is_ascii_digit())
                        || (word.len() > 1 && word.starts_with('0'))
                    {
                        return Err(Error::Stage(
                            "--owners takes comma-separated Console numbers from zero.".into(),
                        ));
                    }
                    owners.push(word.parse::<u8>().map_err(|_| {
                        Error::Stage(
                            "--owners takes comma-separated Console numbers from zero.".into(),
                        )
                    })?);
                }
                owners
            }
            None => (0..slots as u8).collect(),
        };
        if !valid_owners(&owners, slots, limit) {
            return Err(Error::Stage(format!(
                "--owners needs dense Console numbers from zero, at least two Consoles and at most {limit} local seats per Console."
            )));
        }
        let consoles = usize::from(*owners.iter().max().unwrap()) + 1;
        let console_slots = (0..consoles as u8)
            .map(|owner| local_seats(&owners, owner))
            .collect();
        Ok(Self {
            owners,
            consoles,
            slots: console_slots,
            limit,
        })
    }

    fn owners_json(&self) -> Value {
        json!(
            self.owners
                .iter()
                .enumerate()
                .map(|(i, &owner)| (i as u8 + 1, owner))
                .collect::<Vec<_>>()
        )
    }

    fn owners_csv(&self) -> String {
        self.owners
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(",")
    }

    fn remotes(&self, owner: usize) -> Vec<u8> {
        (0..self.consoles as u8)
            .filter(|&id| usize::from(id) != owner)
            .collect()
    }
}

struct InputSlices {
    canonical: Vec<u8>,
    owner_bytes: Vec<Vec<u8>>,
    owner_hashes: Vec<String>,
}

impl InputSlices {
    fn build(canonical: Vec<u8>, roster: &Roster, ticks: u16) -> Result<Self, Error> {
        let stride = roster.owners.len() * Sample::BYTE_LEN;
        if canonical.len() != usize::from(ticks) * stride {
            return Err(Error::Stage(
                "Expanded scenario inputs have an unexpected byte length.".into(),
            ));
        }
        let mut owner_bytes = Vec::with_capacity(roster.consoles);
        let mut owner_hashes = Vec::with_capacity(roster.consoles);
        for slots in &roster.slots {
            let mut bytes = Vec::with_capacity(usize::from(ticks) * slots.len() * Sample::BYTE_LEN);
            for tick in 0..usize::from(ticks) {
                let row = &canonical[tick * stride..(tick + 1) * stride];
                for &slot in slots {
                    let start = (usize::from(slot) - 1) * Sample::BYTE_LEN;
                    bytes.extend_from_slice(&row[start..start + Sample::BYTE_LEN]);
                }
            }
            owner_hashes.push(hash(&bytes));
            owner_bytes.push(bytes);
        }
        Ok(Self {
            canonical,
            owner_bytes,
            owner_hashes,
        })
    }
}

#[derive(Clone)]
struct StagedFile {
    name: String,
    bytes: usize,
    sha256: String,
}

impl StagedFile {
    fn new(name: impl Into<String>, data: &[u8]) -> Self {
        Self {
            name: name.into(),
            bytes: data.len(),
            sha256: hash(data),
        }
    }
}

fn staged_json(file: &StagedFile) -> Value {
    json!({"path":file.name, "bytes":file.bytes, "sha256":file.sha256})
}

fn verify_files(dir: &Path, files: &[StagedFile]) -> Result<(), Error> {
    for file in files {
        let path = dir.join(&file.name);
        let label = Path::new(&file.name).display();
        let (size, actual) =
            cartridge::export::hash_input(&path, label, file.bytes).map_err(Error::Stage)?;
        if size != file.bytes as u64 || format!("{actual:x}") != file.sha256 {
            return Err(Error::Stage(format!(
                "{} changed during the peers run.",
                file.name
            )));
        }
    }
    Ok(())
}

struct InputFiles {
    canonical: StagedFile,
    owners: Vec<StagedFile>,
}

struct Expected {
    ticks: u16,
    seed: u16,
    rom: String,
    console: String,
    context: String,
    session: String,
    schema: String,
    canonical: String,
    owners: Vec<u8>,
    owner_hashes: Vec<String>,
    slots: Vec<Vec<u8>>,
    owners_json: Value,
    manifest: u16,
    exact: Option<Value>,
    observe: bool,
    unfinished: bool,
    expect_hash: Option<String>,
}

fn duration_ms(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

struct Sidecar {
    file: StagedFile,
    rows: Vec<Fingerprint>,
}

struct StraightRun {
    report: Value,
    file: StagedFile,
    status: ExitStatus,
    elapsed: Duration,
    plan: Option<StagedFile>,
    recording: Option<StagedFile>,
}

struct PeerRun {
    owner: usize,
    name: String,
    report: Value,
    file: StagedFile,
    sidecar: Sidecar,
    status: ExitStatus,
}

struct PeerStage {
    peers: Vec<PeerRun>,
    elapsed: Duration,
    relay: Option<Value>,
}

struct Group {
    consoles: Vec<Console>,
    reaped: Vec<bool>,
    statuses: Vec<Option<ExitStatus>>,
}

impl Group {
    fn new() -> Self {
        Self {
            consoles: Vec::new(),
            reaped: Vec::new(),
            statuses: Vec::new(),
        }
    }

    fn push(&mut self, console: Console) {
        self.consoles.push(console);
        self.reaped.push(false);
        self.statuses.push(None);
    }

    fn poll(&mut self) -> Result<bool, Error> {
        for (i, console) in self.consoles.iter_mut().enumerate() {
            if !self.reaped[i]
                && let Some(status) = console.try_wait()?
            {
                self.reaped[i] = true;
                self.statuses[i] = Some(status);
            }
        }
        Ok(self.reaped.iter().all(|&done| done))
    }

    fn terminate(&mut self) {
        for i in 0..self.consoles.len() {
            if self.reaped[i] {
                continue;
            }
            if let Ok(Some(status)) = self.consoles[i].try_wait() {
                self.reaped[i] = true;
                self.statuses[i] = Some(status);
                continue;
            }
            let _ = self.consoles[i].child.stdin.take();
            let _ = self.consoles[i].child.kill();
        }
        for i in 0..self.consoles.len() {
            if self.reaped[i] {
                continue;
            }
            let _ = self.consoles[i].child.stdin.take();
            if let Ok(status) = self.consoles[i].child.wait() {
                self.reaped[i] = true;
                self.statuses[i] = Some(status);
            }
        }
    }

    fn statuses(&self) -> Vec<ExitStatus> {
        self.statuses
            .iter()
            .map(|status| status.expect("console not reaped"))
            .collect()
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        self.terminate();
    }
}

fn ensure_new_output(dir: &Path, name: &str) -> Result<(), Error> {
    match dir.join(name).symlink_metadata() {
        Ok(_) => Err(Error::Stage(format!(
            "{name} already exists. Choose a new output folder."
        ))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(Error::Stage(format!("Cannot inspect {name}: {e}"))),
    }
}

fn read_report(dir: &Path, rel: &str) -> Result<(Value, StagedFile), Error> {
    let data = input(dir, rel, launch::REPORT_LIMIT)
        .map_err(|_| Error::Stage(format!("missing or unreadable Console receipt {rel}")))?;
    let report: Value = serde_json::from_slice(&data)
        .map_err(|_| Error::Stage(format!("malformed Console receipt {rel}")))?;
    if !report.is_object() {
        return Err(Error::Stage(format!(
            "malformed Console receipt {rel}: expected an object"
        )));
    }
    Ok((report, StagedFile::new(rel, &data)))
}

fn safe_text(value: Option<&str>) -> &str {
    value
        .filter(|text| !text.is_empty() && report_line(text))
        .unwrap_or("unknown")
}

fn exit_message(dir: &Path, name: &str, status: impl std::fmt::Display) -> String {
    let receipt = format!("{name}/report.json");
    let mut message = format!("{name} exited early with {status}");
    if let Ok(data) = input(dir, &receipt, launch::REPORT_LIMIT)
        && let Ok(report) = serde_json::from_slice::<Value>(&data)
    {
        let phase = safe_text(report["phase"].as_str());
        let reason = safe_text(report["reason"].as_str());
        let field = safe_text(report["field"].as_str());
        message.push_str(&format!(" in phase {phase}: {reason} ({field})"));
        if let Some(tick) = report["failed_tick"].as_i64() {
            message.push_str(&format!(" at tick {tick}"));
        }
    }
    message.push_str(&format!("; see {receipt} for details"));
    message
}

fn check_exit_rule(
    dir: &Path,
    group: &Group,
    names: &[String],
    fail_fast: bool,
    fault_expected: bool,
) -> Result<(), Error> {
    for (i, name) in names.iter().enumerate() {
        let Some(status) = group.statuses[i] else {
            continue;
        };
        if fault_expected && status.success() {
            return Err(Error::Stage(format!(
                "Injected fault did not interrupt {name}; see {name}/report.json for details."
            )));
        }
        if fail_fast && !status.success() {
            return Err(Error::Stage(exit_message(dir, name, status)));
        }
    }
    Ok(())
}

struct WaitRule {
    deadline: Instant,
    fail_fast: bool,
    fault_expected: bool,
}

fn wait_group(
    dir: &Path,
    group: &mut Group,
    mut relay: Option<&mut Relay>,
    names: &[String],
    rule: WaitRule,
    stop: &Path,
) -> Result<(), Error> {
    loop {
        check_stop(stop)?;
        if let Some(relay) = relay.as_deref_mut() {
            relay.pump()?;
        }
        let all = group.poll()?;
        if let Err(error) = check_exit_rule(dir, group, names, rule.fail_fast, rule.fault_expected)
        {
            group.terminate();
            return Err(error);
        }
        if all {
            return Ok(());
        }
        if Instant::now() >= rule.deadline {
            group.terminate();
            return Err(Error::Stage(
                "Peer consoles reached the aggregate deadline.".into(),
            ));
        }
        std::thread::sleep(POLL);
    }
}

fn read_straight_recording(
    dir: &Path,
    report: &Value,
    files: &mut Vec<StagedFile>,
) -> Result<StagedFile, Error> {
    let source = "straight/run.axr";
    let data = input(dir, source, launch::RECORDING_BYTES)?;
    let artifacts = report["artifacts"]
        .as_array()
        .ok_or_else(|| Error::Stage("Invalid Console recording".into()))?;
    if Value::Array(artifacts.clone())
        != json!([{"role":"recording","path":"run.axr","bytes":data.len(),"sha256":hash(&data),"complete":true}])
    {
        return Err(Error::Stage(format!("Invalid Console recording: {source}")));
    }
    let name = "straight.axr";
    examples::write(dir, name, &data).map_err(Error::Stage)?;
    let file = StagedFile::new(name, &data);
    files.push(file.clone());
    Ok(file)
}

fn run_straight(
    dir: &Path,
    expected: &Expected,
    plan: Option<&StagedFile>,
    stop: &Path,
    files: &mut Vec<StagedFile>,
) -> Result<StraightRun, Error> {
    ensure_new_output(dir, "straight")?;
    let ticks = expected.ticks.to_string();
    let mut args = vec![
        "run",
        "game.axrom",
        "--session",
        "session.json",
        "--ticks",
        &ticks,
        "--input-schema",
        "schema.json",
        "--inputs",
        "inputs.bin",
    ];
    if expected.expect_hash.is_some() {
        args.extend(["--expect", "expect.json"]);
    }
    if let Some(plan) = plan {
        args.extend(["--record", plan.name.as_str()]);
    }
    let started = Instant::now();
    let mut group = Group::new();
    group.push(spawn(dir, &args, "straight", Stdio::inherit())?);
    let names = vec!["straight".to_owned()];
    wait_group(
        dir,
        &mut group,
        None,
        &names,
        WaitRule {
            deadline: started + launch::timed_run_timeout(expected.ticks) + launch::COLLECT_GRACE,
            fail_fast: false,
            fault_expected: false,
        },
        stop,
    )?;
    let elapsed = started.elapsed();
    let status = group.statuses()[0];
    let (report, file) = read_report(dir, "straight/report.json")?;
    files.push(file.clone());
    drop(group);
    let recording = if plan.is_some() && matches!(status.code(), Some(0 | 1)) {
        Some(read_straight_recording(dir, &report, files)?)
    } else {
        None
    };
    Ok(StraightRun {
        report,
        file,
        status,
        elapsed,
        plan: plan.cloned(),
        recording,
    })
}

fn issue_tickets(roster: &Roster, rows: &[Vec<u8>]) -> Result<Vec<Vec<[u8; 44]>>, Error> {
    tickets::issue(&roster.owners, rows, false, |bytes| {
        getrandom::getrandom(bytes)
            .map_err(|_| Error::Stage("Cannot generate private peer tickets.".into()))
    })
}

fn provision(group: &mut Group, roster: &Roster, rows: &[Vec<u8>]) -> Result<(), Error> {
    let issued = issue_tickets(roster, rows)?;
    if issued.len() != roster.consoles
        || issued
            .iter()
            .any(|items| items.len() != roster.consoles - 1)
    {
        return Err(Error::Stage(
            "Private peer ticket count does not match the roster.".into(),
        ));
    }
    for (owner, console) in group.consoles.iter_mut().enumerate() {
        let mut bytes = Vec::with_capacity(issued[owner].len() * 44);
        for ticket in &issued[owner] {
            bytes.extend_from_slice(ticket);
        }
        console
            .provision(&bytes)
            .map_err(|_| Error::Stage("Cannot write private peer tickets.".into()))?;
        console.close_stdin();
    }
    Ok(())
}

fn await_bound(
    group: &mut Group,
    dir: &Path,
    names: &[String],
    remotes: usize,
    ticks: u16,
    started: Instant,
    stop: &Path,
) -> Result<Vec<Vec<u16>>, Error> {
    let expected_len = remotes * 2;
    let mut result: Vec<Option<Vec<u16>>> = vec![None; names.len()];
    let deadline = started + launch::timed_run_timeout(ticks) + launch::COLLECT_GRACE;
    loop {
        check_stop(stop)?;
        let mut all = true;
        for i in 0..names.len() {
            if result[i].is_some() {
                continue;
            }
            let rel = format!("{}/bound", names[i]);
            match dir.join(&rel).symlink_metadata() {
                Ok(meta) => {
                    if !launch::regular(&meta) {
                        return Err(Error::Stage(format!("{rel} is not a regular bound file.")));
                    }
                    let data = input(dir, &rel, expected_len).map_err(|_| {
                        Error::Stage(format!("{rel} must contain exactly {expected_len} bytes."))
                    })?;
                    if data.len() != expected_len {
                        return Err(Error::Stage(format!(
                            "{rel} has {} bytes, expected {expected_len}.",
                            data.len()
                        )));
                    }
                    let ports: Vec<u16> = data
                        .chunks_exact(2)
                        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                        .collect();
                    let unique: BTreeSet<_> = ports.iter().copied().collect();
                    if ports.contains(&0) || unique.len() != ports.len() {
                        return Err(Error::Stage(format!(
                            "{rel} contains an invalid bound port."
                        )));
                    }
                    result[i] = Some(ports);
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => all = false,
                Err(e) => {
                    return Err(Error::Stage(format!("Cannot inspect {rel}: {e}")));
                }
            }
        }
        if all {
            return Ok(result.into_iter().map(Option::unwrap).collect());
        }
        group.poll()?;
        for i in 0..names.len() {
            if result[i].is_none()
                && let Some(status) = group.statuses[i]
            {
                let name = &names[i];
                group.terminate();
                let detail = exit_message(dir, name, status);
                return Err(Error::Stage(format!(
                    "{detail}. It stopped before publishing exact bound ports."
                )));
            }
        }
        if Instant::now() >= deadline {
            group.terminate();
            return Err(Error::Stage(
                "Timed out waiting for all bound files.".into(),
            ));
        }
        std::thread::sleep(POLL);
    }
}

fn run_peer_stage(
    dir: &Path,
    prefix: &str,
    expected: &Expected,
    roster: &Roster,
    link: Option<LinkSettings>,
    stop: &Path,
    files: &mut Vec<StagedFile>,
) -> Result<PeerStage, Error> {
    let ticks = expected.ticks.to_string();
    let owners = roster.owners_csv();
    let names: Vec<String> = (0..roster.consoles)
        .map(|owner| format!("{prefix}-{owner}"))
        .collect();
    let mut group = Group::new();
    let started = Instant::now();
    for (owner, name) in names.iter().enumerate() {
        ensure_new_output(dir, name)?;
        let input_name = format!("inputs-{owner}.bin");
        let mut args = vec![
            "peer",
            "game.axrom",
            "--session",
            "session.json",
            "--ticks",
            &ticks,
            "--input-schema",
            "schema.json",
            "--inputs",
            &input_name,
            "--bind",
            "0",
            "--owners",
            &owners,
        ];
        if link.is_some() {
            args.push("--paced");
        }
        group.push(spawn_peer(dir, &args, name)?);
    }
    let bound = await_bound(
        &mut group,
        dir,
        &names,
        roster.consoles - 1,
        expected.ticks,
        started,
        stop,
    )?;
    let fault_expected = link.is_some_and(LinkSettings::faults);
    let mut relay = if let Some(settings) = link {
        let (proxy, proxy_ports) = bind_proxy(roster.consoles)?;
        let rows = proxy_rows(&proxy_ports, roster);
        provision(&mut group, roster, &rows)?;
        Some(Relay::new(proxy, bound, roster, settings, expected.ticks))
    } else {
        provision(&mut group, roster, &bound_rows(&bound))?;
        None
    };
    wait_group(
        dir,
        &mut group,
        relay.as_mut(),
        &names,
        WaitRule {
            deadline: started + launch::timed_run_timeout(expected.ticks) + launch::COLLECT_GRACE,
            fail_fast: !fault_expected,
            fault_expected,
        },
        stop,
    )?;
    let elapsed = started.elapsed();
    let relay_json = relay.take().map(|relay| {
        let summary = relay.summary();
        drop(relay);
        summary
    });
    let statuses = group.statuses();
    drop(group);
    let mut peers = Vec::with_capacity(names.len());
    let sidecar_cap =
        launch::PEER_TRACE_MAGIC.len() + usize::from(expected.ticks) * launch::PEER_TRACE_ROW;
    for (owner, name) in names.into_iter().enumerate() {
        let report_rel = format!("{name}/report.json");
        let (report, report_file) = read_report(dir, &report_rel)?;
        files.push(report_file.clone());
        let sidecar_rel = format!("{name}/{}", launch::PEER_TRACE);
        let sidecar_data = input(dir, &sidecar_rel, sidecar_cap).map_err(|_| {
            Error::Stage(format!("missing or unreadable trace sidecar {sidecar_rel}"))
        })?;
        let rows = parse_fingerprints(&sidecar_data, usize::from(expected.ticks))
            .map_err(|e| Error::Stage(format!("{sidecar_rel}: {e}")))?;
        let sidecar_file = StagedFile::new(sidecar_rel, &sidecar_data);
        files.push(sidecar_file.clone());
        peers.push(PeerRun {
            owner,
            name,
            report,
            file: report_file,
            sidecar: Sidecar {
                file: sidecar_file,
                rows,
            },
            status: statuses[owner],
        });
    }
    Ok(PeerStage {
        peers,
        elapsed,
        relay: relay_json,
    })
}

fn peer_evidence(peer: &PeerRun, expected: &Expected, input_file: &StagedFile) -> Value {
    let report = &peer.report;
    let peer_data = &report["peer"];
    let identity = &report["identity"];
    json!({
        "console": peer.owner,
        "slots": expected.slots[peer.owner],
        "input": staged_json(input_file),
        "report": staged_json(&peer.file),
        "sidecar": staged_json(&peer.sidecar.file),
        "exit": peer.status.code(),
        "status": report["status"],
        "phase": report["phase"],
        "reason": report["reason"],
        "field": report["field"],
        "failed_tick": report["failed_tick"],
        "partial": report["partial"],
        "initialized": report["initialized"],
        "agreed": peer_data["agreed"],
        "requested": report["requested"],
        "forward": report["forward"],
        "last_confirmed": report["last_confirmed"],
        "result": report["result"],
        "publications": peer_data["publications"],
        "confirmed_inputs_sha256": peer_data["confirmed_inputs_sha256"],
        "trace_sha256": peer_data["trace_sha256"],
        "hud_trace": peer_data["hud_trace"],
        "trace_rows": peer.sidecar.rows.len(),
        "confirmed_rows": peer_data["confirmed"].as_array().map_or(0, Vec::len),
        "console_elapsed_us": peer_data["elapsed_us"],
        "identity": {
            "rom_sha256": identity["rom_sha256"],
            "player_sha256": identity["player_sha256"],
            "context_sha256": identity["context_sha256"],
            "inputs_sha256": identity["inputs_sha256"],
        }
    })
}

fn stage_evidence(
    stage: &PeerStage,
    expected: &Expected,
    input_files: &[StagedFile],
    paced: bool,
    interrupted: bool,
) -> Value {
    let peers: Vec<_> = stage
        .peers
        .iter()
        .map(|peer| peer_evidence(peer, expected, &input_files[peer.owner]))
        .collect();
    json!({
        "stage": if interrupted { "interrupted" } else { "complete" },
        "outcome": if interrupted { "interrupted" } else { "complete" },
        "paced": paced,
        "elapsed_ms": duration_ms(stage.elapsed),
        "relay": stage.relay,
        "peers": peers,
    })
}

fn straight_evidence(stage: &StraightRun) -> Value {
    let report = &stage.report;
    let identity = &report["identity"];
    let mut evidence = json!({
        "stage": if report["status"] == "ok" { "complete" } else { "failed" },
        "outcome": report["status"],
        "report": staged_json(&stage.file),
        "elapsed_ms": duration_ms(stage.elapsed),
        "exit": stage.status.code(),
        "status": report["status"],
        "phase": report["phase"],
        "reason": report["reason"],
        "partial": report["partial"],
        "initialized": report["initialized"],
        "requested": report["requested"],
        "forward": report["forward"],
        "last_confirmed": report["last_confirmed"],
        "confirmed_inputs_sha256": report["confirmed_inputs_sha256"],
        "result": report["result"],
        "identity": {
            "rom_sha256": identity["rom_sha256"],
            "player_sha256": identity["player_sha256"],
            "context_sha256": identity["context_sha256"],
            "inputs_sha256": identity["inputs_sha256"],
        }
    });
    if let Some(plan) = &stage.plan {
        evidence["plan"] = staged_json(plan);
        evidence["schedule_sha256"] = identity
            .get("schedule_sha256")
            .cloned()
            .unwrap_or(Value::Null);
    }
    if let Some(recording) = &stage.recording {
        evidence["straight_recording"] = json!({
            "label": "straight",
            "role": "recording",
            "path": recording.name,
            "bytes": recording.bytes,
            "sha256": recording.sha256,
            "complete": true,
            "console_path": "straight/run.axr",
            "reproduce": format!("ax-console run game.axrom --replay {} --out reproduce-straight", recording.name),
        });
    }
    evidence
}

struct StagedOutput {
    rom: StagedFile,
    session: StagedFile,
    schema: StagedFile,
    inputs: InputFiles,
    expect_hash: Option<String>,
}

fn stage_output(
    root: &Path,
    tests: &Tests,
    case: &Case,
    inputs: &InputSlices,
    roster: &Roster,
    observe: bool,
    files: &mut Vec<StagedFile>,
) -> Result<StagedOutput, Error> {
    tests
        .build
        .publish(&root.join("game.axrom"))
        .map_err(Error::Publish)?;
    let rom = StagedFile::new("game.axrom", tests.build.bytes());
    files.push(rom.clone());
    let session = StagedFile::new("session.json", &tests.session);
    files.push(session.clone());
    examples::write(root, "schema.json", &tests.schema).map_err(Error::Stage)?;
    let schema = StagedFile::new("schema.json", &tests.schema);
    files.push(schema.clone());
    let expect_bytes = if observe {
        None
    } else {
        Some(serde_json::to_vec(&case.exact()).expect("expectation serializes"))
    };
    let expect_hash = if let Some(data) = &expect_bytes {
        examples::write(root, "expect.json", data).map_err(Error::Stage)?;
        let file = StagedFile::new("expect.json", data);
        let digest = file.sha256.clone();
        files.push(file);
        Some(digest)
    } else {
        None
    };
    examples::write(root, "inputs.bin", &inputs.canonical).map_err(Error::Stage)?;
    let canonical = StagedFile::new("inputs.bin", &inputs.canonical);
    files.push(canonical.clone());
    let mut owners = Vec::with_capacity(roster.consoles);
    for (owner, bytes) in inputs.owner_bytes.iter().enumerate() {
        let name = format!("inputs-{owner}.bin");
        examples::write(root, &name, bytes).map_err(Error::Stage)?;
        let file = StagedFile::new(name, bytes);
        files.push(file.clone());
        owners.push(file);
    }
    Ok(StagedOutput {
        rom,
        session,
        schema,
        inputs: InputFiles { canonical, owners },
        expect_hash,
    })
}

struct PassResults {
    straight: StraightRun,
    clean: PeerStage,
    impaired: Option<PeerStage>,
    straight_clean: Value,
    clean_peers: Value,
    straight_impaired: Option<Value>,
    clean_vs_impaired: Option<Value>,
    impaired_peers: Option<Value>,
    interrupted: bool,
}

struct PassRunner<'a> {
    root: &'a Path,
    expected: &'a mut Expected,
    roster: &'a Roster,
    link: Option<LinkSettings>,
    plan: Option<&'a StagedFile>,
    stop: &'a Path,
    files: &'a mut Vec<StagedFile>,
    tests: &'a Tests,
    cancel: &'a AtomicBool,
}

impl PassRunner<'_> {
    fn verify(&self, cancels: bool) -> Result<(), Error> {
        check_stop(self.stop)?;
        if cancels {
            self.tests.verify(self.cancel)?;
        }
        Ok(())
    }

    fn run(self) -> Result<PassResults, Error> {
        let straight = run_straight(self.root, self.expected, self.plan, self.stop, self.files)?;
        validate_straight(&straight, self.expected).map_err(Error::Stage)?;
        let context = straight.report["identity"]["context_sha256"]
            .as_str()
            .expect("validated context hash")
            .to_owned();
        self.expected.context = context;
        self.verify(true)?;
        let clean = run_peer_stage(
            self.root,
            "clean",
            self.expected,
            self.roster,
            None,
            self.stop,
            self.files,
        )?;
        for peer in &clean.peers {
            validate_peer(peer, self.expected, false, false).map_err(Error::Stage)?;
        }
        let clean_peers = compare_stage_peers(&clean.peers, false).map_err(Error::Stage)?;
        let straight_clean =
            compare_straight_peers(&straight, &clean.peers, self.expected).map_err(Error::Stage)?;
        self.verify(true)?;
        let mut impaired = None;
        let mut impaired_peers = None;
        let mut straight_impaired = None;
        let mut clean_vs_impaired = None;
        let mut interrupted = false;
        if let Some(settings) = self.link {
            let stage = run_peer_stage(
                self.root,
                "impaired",
                self.expected,
                self.roster,
                Some(settings),
                self.stop,
                self.files,
            )?;
            let faults = settings.faults();
            let relay = stage
                .relay
                .clone()
                .ok_or_else(|| Error::Stage("missing relay evidence".into()))?;
            if faults {
                for peer in &stage.peers {
                    validate_peer(peer, self.expected, true, true).map_err(Error::Stage)?;
                }
                validate_interrupted(&stage.peers, settings, &relay, self.expected.ticks)
                    .map_err(Error::Stage)?;
                impaired_peers =
                    Some(compare_stage_peers(&stage.peers, true).map_err(Error::Stage)?);
                clean_vs_impaired =
                    Some(compare_cross(&clean.peers, &stage.peers).map_err(Error::Stage)?);
                straight_impaired = Some(json!({
                    "outcome": "interrupted",
                    "full_result": false,
                    "expected": "partial",
                }));
                interrupted = true;
            } else {
                for peer in &stage.peers {
                    validate_peer(peer, self.expected, true, false).map_err(Error::Stage)?;
                }
                impaired_peers =
                    Some(compare_stage_peers(&stage.peers, false).map_err(Error::Stage)?);
                straight_impaired = Some(
                    compare_straight_peers(&straight, &stage.peers, self.expected)
                        .map_err(Error::Stage)?,
                );
                clean_vs_impaired =
                    Some(compare_cross(&clean.peers, &stage.peers).map_err(Error::Stage)?);
            }
            impaired = Some(stage);
        }
        Ok(PassResults {
            straight,
            clean,
            impaired,
            straight_clean,
            clean_peers,
            straight_impaired,
            clean_vs_impaired,
            impaired_peers,
            interrupted,
        })
    }
}

struct ReportData<'a> {
    opts: &'a PeersOptions,
    tests: &'a Tests,
    case: &'a Case,
    context: &'a ax_core::game::Context,
    staged: &'a StagedOutput,
    roster: &'a Roster,
    expected: &'a Expected,
    passes: &'a PassResults,
    devkit_hash: &'a str,
    console_hash: &'a str,
    total_ms: u64,
}

fn write_peers_report(
    root: &Path,
    folder: &str,
    out: &mut impl Write,
    data: ReportData<'_>,
) -> ResultOf<()> {
    let expected = data.expected;
    let passes = data.passes;
    let interrupted = passes.interrupted;
    let mut stages = serde_json::Map::new();
    stages.insert("straight".into(), straight_evidence(&passes.straight));
    stages.insert(
        "clean".into(),
        stage_evidence(
            &passes.clean,
            expected,
            &data.staged.inputs.owners,
            false,
            false,
        ),
    );
    if let Some(stage) = &passes.impaired {
        stages.insert(
            "impaired".into(),
            stage_evidence(
                stage,
                expected,
                &data.staged.inputs.owners,
                true,
                interrupted,
            ),
        );
    }
    let mut comparison = serde_json::Map::new();
    comparison.insert("straight_vs_clean".into(), passes.straight_clean.clone());
    comparison.insert("clean_peers".into(), passes.clean_peers.clone());
    if let Some(value) = &passes.straight_impaired {
        comparison.insert("straight_vs_impaired".into(), value.clone());
    }
    if let Some(value) = &passes.clean_vs_impaired {
        comparison.insert("clean_vs_impaired".into(), value.clone());
    }
    if let Some(value) = &passes.impaired_peers {
        comparison.insert("impaired_peers".into(), value.clone());
    }
    let expect_meta = if expected.observe {
        json!({"kind":"observed", "path":null, "sha256":null})
    } else if expected.exact.is_some() {
        json!({"kind":"exact", "path":"expect.json", "sha256":expected.expect_hash})
    } else {
        json!({"kind":"unfinished", "path":"expect.json", "sha256":expected.expect_hash})
    };
    let ownership = json!({
        "owners": data.roster.owners,
        "consoles": data.roster.consoles,
        "max_local_players": data.roster.limit,
        "seats": (0..data.roster.consoles).map(|i| json!({"console":i, "slots":data.roster.slots[i]})).collect::<Vec<_>>(),
    });
    let inputs_meta = json!({
        "canonical": staged_json(&data.staged.inputs.canonical),
        "owners": data.staged.inputs.owners.iter().enumerate().map(|(i,file)| {
            json!({"console":i, "slots":data.roster.slots[i], "file":staged_json(file)})
        }).collect::<Vec<_>>(),
    });
    let opts = data.opts;
    let report = json!({
        "version": 1,
        "scenario": data.case.name,
        "suite": data.tests.suite_file,
        "ticks": data.case.ticks,
        "seed": data.context.seed,
        "runtime": launch::RUNTIME,
        "hz": ax_core::scheduler::TICK_HZ,
        "devkit_sha256": data.devkit_hash,
        "console_sha256": data.console_hash,
        "rom": staged_json(&data.staged.rom),
        "session": {
            "file": staged_json(&data.staged.session),
            "mode": data.context.mode,
            "player_count": data.roster.owners.len(),
            "starting_saves": false,
        },
        "schema": staged_json(&data.staged.schema),
        "expect": expect_meta,
        "expected_result": expected.exact,
        "observe": expected.observe,
        "inputs": inputs_meta,
        "ownership": ownership,
        "settings": {
            "owners": data.roster.owners,
            "impaired": opts.impaired(),
            "paced_impaired": opts.impaired(),
            "delay_ms": opts.delay_ms.unwrap_or(0),
            "jitter_ms": opts.jitter_ms.unwrap_or(0),
            "seed": opts.seed,
            "loss_at": opts.loss_at,
            "disconnect_at": opts.disconnect_at,
        },
        "timing": {
            "elapsed_ms": data.total_ms,
            "straight_ms": duration_ms(passes.straight.elapsed),
            "clean_ms": duration_ms(passes.clean.elapsed),
            "impaired_ms": passes.impaired.as_ref().map_or(Value::Null, |stage| json!(duration_ms(stage.elapsed))),
        },
        "stages": Value::Object(stages),
        "comparison": Value::Object(comparison),
        "stage": if interrupted { "interrupted" } else { "complete" },
        "outcome": if interrupted { "interrupted" } else { "complete" },
    });
    let bytes = serde_json::to_vec(&report)
        .map_err(|e| Error::Stage(format!("cannot encode peers.json: {e}")))?;
    if bytes.len() > launch::REPORT_LIMIT {
        return Err(Error::Stage(format!(
            "peers.json is {} bytes, limit {}.",
            bytes.len(),
            launch::REPORT_LIMIT
        ))
        .into());
    }
    examples::write(root, "peers.json", &bytes).map_err(Error::Stage)?;
    let peers_file = StagedFile::new("peers.json", &bytes);
    verify_files(root, &[peers_file])?;
    writeln!(out, "Peers folder: {folder}")
        .map_err(|e| Error::Output(data.case.name.clone(), e))?;
    if let Some(plan) = &passes.straight.plan {
        writeln!(out, "Straight plan: {folder}/{}", plan.name)
            .map_err(|e| Error::Output(data.case.name.clone(), e))?;
    }
    if let Some(recording) = &passes.straight.recording {
        writeln!(out, "Straight recording: {folder}/{}", recording.name)
            .map_err(|e| Error::Output(data.case.name.clone(), e))?;
        writeln!(
            out,
            "Reproduce straight inside {folder}: ax-console run game.axrom --replay {} --out reproduce-straight",
            recording.name
        )
        .map_err(|e| Error::Output(data.case.name.clone(), e))?;
    }
    if interrupted {
        writeln!(out, "{} interrupted: {folder}/peers.json", data.case.name)
            .map_err(|e| Error::Output(data.case.name.clone(), e))?;
        return Err(Error::Stage(format!(
            "Injected fault interrupted the peers run. See {folder}/peers.json."
        ))
        .into());
    }
    writeln!(out, "{} passed: {folder}/peers.json", data.case.name)
        .map_err(|e| Error::Output(data.case.name.clone(), e))?;
    Ok(())
}

pub fn run(
    project: &Path,
    dir: &Path,
    options: &[std::ffi::OsString],
    out: &mut impl Write,
) -> ResultOf<()> {
    let total_started = Instant::now();
    let opts = PeersOptions::parse(options)?;
    reject_existing(dir)?;
    let suite_file = opts.suite.as_deref().unwrap_or(DEFAULT);
    let scenario = opts.scenario.as_deref().ok_or(USAGE)?;
    let tests = open(project, suite_file, Some(scenario), false, None)?;
    let index = tests
        .suite
        .scenarios
        .iter()
        .position(|Object(case)| case.name == scenario)
        .ok_or_else(|| Error::Stage(format!("scenario not found in {suite_file}: {scenario}")))?;
    let Object(case) = &tests.suite.scenarios[index];
    let Object(session) = serde_json::from_slice::<Object<launch::Session>>(&tests.session)
        .map_err(|e| Error::Stage(format!("session.json: {e}")))?;
    if session.starting_saves.iter().any(Option::is_some) {
        return Err(Error::Stage(
            "Peers does not accept starting saves. Use null starting_saves for every seat.".into(),
        )
        .into());
    }
    let (context, _saves) = session.into_start(tests.session.len()).map_err(|e| {
        Error::Stage(
            e.detail
                .unwrap_or_else(|| format!("invalid session field {}", e.field)),
        )
    })?;
    let slots = context.teams.len();
    case.check_players(suite_file, "session", slots as u64)?;
    let limit = cartridge::session_local_limit(tests.build.bytes(), &context).map_err(|error| {
        if error.is_session_error() {
            Error::Stage(format!("session.json: {error}"))
        } else {
            Error::Stage(format!("cannot admit cartridge: {error}"))
        }
    })?;
    let roster = Roster::new(opts.owners.as_deref(), slots, limit)?;
    let exact = case
        .exact()
        .map(|expect| expect.validate(&context, case.ticks))
        .transpose()
        .map_err(|rule| Error::Stage(format!("{suite_file}: {}: {rule}", case.name)))?
        .map(|result| serde_json::to_value(result).unwrap());
    let observe = case.observed();
    let unfinished = exact.is_none() && !observe;
    let link = opts.link(case.ticks)?;
    let straight_plan_bytes = if case.observations() {
        Some(case.plan_bytes(suite_file, None, launch::WINDOW)?)
    } else {
        None
    };
    let (canonical, _automatic_delay) = case.expand(
        suite_file,
        tests
            .build
            .actions()
            .ok_or_else(|| Error::Stage("ax.toml: declare actions to run peers".into()))?,
    )?;
    let inputs = InputSlices::build(canonical, &roster, case.ticks)?;
    let cancel = AtomicBool::new(false);
    let stop = dir.join("STOP");
    check_stop(&stop)?;
    tests.verify(&cancel)?;
    cartridge::check_packaged_size(tests.build.bytes())
        .map_err(|e| Error::Publish(e.to_string()))?;
    Job::stage_session(dir, &tests.session)?;
    let root = dir
        .canonicalize()
        .map_err(|e| Error::Stage(format!("Cannot locate peers folder: {e}")))?;
    let folder = dir.display().to_string();
    let stop = root.join("STOP");
    let console_path = executable()?;
    let binary =
        fs::File::open(&console_path).map_err(|_| Error::Stage("cannot open ax-console".into()))?;
    let console_hash = format!(
        "{:x}",
        launch::file_hash(binary).map_err(|_| Error::Stage("cannot hash ax-console".into()))?
    );
    let devkit_hash = format!(
        "{:x}",
        launch::current_hash().map_err(|_| Error::Stage("cannot hash ax-devkit".into()))?
    );
    let mut files = Vec::new();
    let staged = stage_output(&root, &tests, case, &inputs, &roster, observe, &mut files)?;
    let straight_plan = if let Some(data) = &straight_plan_bytes {
        examples::write(&root, "straight-plan.json", data).map_err(Error::Stage)?;
        let file = StagedFile::new("straight-plan.json", data);
        files.push(file.clone());
        Some(file)
    } else {
        None
    };
    let rom_hash = staged.rom.sha256.clone();
    let session_hash = staged.session.sha256.clone();
    let schema_hash = staged.schema.sha256.clone();
    verify_files(&root, &files)?;
    tests.verify(&cancel)?;
    check_stop(&stop)?;
    let mut expected = Expected {
        ticks: case.ticks,
        seed: context.seed,
        rom: rom_hash,
        console: console_hash.clone(),
        context: String::new(),
        session: session_hash,
        schema: schema_hash,
        canonical: staged.inputs.canonical.sha256.clone(),
        owners: roster.owners.clone(),
        owner_hashes: inputs.owner_hashes.clone(),
        slots: roster.slots.clone(),
        owners_json: roster.owners_json(),
        manifest: tests.build.manifest_version(),
        exact,
        observe,
        unfinished,
        expect_hash: staged.expect_hash.clone(),
    };
    let passes = PassRunner {
        root: &root,
        expected: &mut expected,
        roster: &roster,
        link,
        plan: straight_plan.as_ref(),
        stop: &stop,
        files: &mut files,
        tests: &tests,
        cancel: &cancel,
    }
    .run()?;
    check_stop(&stop)?;
    tests.verify(&cancel)?;
    verify_files(&root, &files)?;
    let total_ms = duration_ms(total_started.elapsed());
    write_peers_report(
        &root,
        &folder,
        out,
        ReportData {
            opts: &opts,
            tests: &tests,
            case,
            context: &context,
            staged: &staged,
            roster: &roster,
            expected: &expected,
            passes: &passes,
            devkit_hash: &devkit_hash,
            console_hash: &console_hash,
            total_ms,
        },
    )
}
