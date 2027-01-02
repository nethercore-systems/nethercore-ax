//! One Game. A socket-free GGRS input producer supplies the scheduled seat;
//! only the receiving session owns gameplay checkpoints and confirmation.
use super::*;
use ggrs::SessionState;
use serde::Deserialize;
use std::{path::Path, sync::Arc};

use launch::{
    Predicate, Property, RECORDING_BYTES, RECORDING_HEADER as HEADER, Rule,
    events::{Authored, ValueAtTick, expand},
    watch_label,
};

// Index the GGRS cells by post-update tick. A correction replaces each
// affected save before we read it. These are handles, never extra VM copies.
#[derive(Default)]
pub(super) struct Boundaries {
    cells: [Option<ggrs::GameStateCell<Checkpoint>>; ax_core::MAX_PREDICTION + 1],
}

pub(super) type Picture = (Vec<View>, OwnedReservation);

impl Boundaries {
    pub fn remember(&mut self, first: Frame, requests: &[GgrsRequest<ax_core::Ax<Checkpoint>>]) {
        for request in requests {
            if let GgrsRequest::SaveGameState { cell, frame } = request
                && *frame > first
            {
                self.cells[(*frame - 1) as usize % self.cells.len()] = Some(cell.clone());
            }
        }
    }

    pub fn record(
        &self,
        game: &mut Game,
        tick: Frame,
        slots: &[Option<u8>],
        screen: Screen,
        budgets: &Budgets,
    ) -> Result<Picture> {
        let failed = |fault| Failure::from(fault).at(tick);
        if tick + 1 == game.frame() {
            return game.record_at(slots, screen, budgets).map_err(failed);
        }
        let image = self.cells[tick as usize % self.cells.len()]
            .as_ref()
            .and_then(|cell| cell.data())
            .ok_or_else(|| Failure::host("peer_checkpoint", "game"))?;
        game.record_confirmed_at(tick, &image, slots, screen, budgets)
            .map_err(failed)
    }
}

pub struct Sender {
    session: InputSession<()>,
    link: link::Link,
    seat: usize,
    arrivals: Vec<u32>,
}
impl Sender {
    pub fn step(
        &mut self,
        receiver: &mut InputSession<Checkpoint>,
        frame: Frame,
        attempt: u32,
        source: &ActionSchema,
        samples: &[Sample],
        slots: usize,
    ) -> std::result::Result<ax_core::Step<Checkpoint>, GgrsError> {
        let invalid = || GgrsError::InvalidRequest {
            info: "scheduled delivery failed".into(),
        };
        let mut tick = self.session.tick();
        while self.arrivals.get(tick as usize) == Some(&attempt) {
            if tick > frame || self.link.overflow() {
                return Err(invalid());
            }
            let sample = samples[tick as usize * slots + self.seat];
            let (requests, _) = self.session.step(tick, source, &[sample])?;
            // The producer has no Game state; acknowledge its own GGRS saves.
            for request in requests {
                if let GgrsRequest::SaveGameState { cell, frame } = request {
                    cell.save(frame, Some(()), None);
                }
            }
            if self.session.tick() != tick + 1 {
                return Err(invalid());
            }
            tick += 1;
        }
        let i = frame as usize * slots;
        let mut row = samples[i..i + slots].to_vec();
        row.remove(self.seat);
        let batch = receiver.step(frame, source, &row)?;
        if self.link.overflow() {
            return Err(invalid());
        }
        Ok(batch)
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Header {
    version: u16,
    ticks: u16,
    paced: bool,
    session: String,
    schema: String,
    expect: Option<String>,
    plan: launch::Plan,
    // Preserve canonical mesh decimals without changing JSON parsing for importers.
    identity: Option<Box<serde_json::value::RawValue>>,
    rows: Vec<Vec<i32>>,
    boundaries: Vec<(Frame, Option<Frame>)>,
    work: Value,
    result: Value,
}

pub struct Recording {
    header: Header,
    // Retain the original buffer only through admission. The input stream
    // starts just after the header and can occupy nearly 44 MiB.
    pub inputs: Option<(Arc<Vec<u8>>, usize)>,
    inspect: Option<(usize, usize)>,
    columns: Vec<usize>,
    // Confirmed rows through the tick before a branch fork, verified from BASE.
    prefix: Option<Vec<Vec<i32>>>,
    // A branch pass must admit the same ROM bytes that verified BASE.
    source_rom: Option<String>,
}

type ParsedHeader = (Header, usize, Vec<usize>, Option<(usize, usize)>);

fn valid_work(work: &Value, ticks: u16) -> bool {
    work.as_object().is_some_and(|w| w.len() == 4)
        && ["restores", "max_depth", "resimulated", "stalls"]
            .iter()
            .all(|k| {
                work[*k]
                    .as_u64()
                    .is_some_and(|v| v <= u64::from(work_limit(ticks)))
            })
}

use crate::launch::frames::boundary;

fn invalid() -> Failure {
    Failure::input("invalid_recording", "replay")
}
fn text(name: &str, field: &'static str, cap: usize) -> Result<String> {
    String::from_utf8(files::bytes(name, field, cap)?)
        .map_err(|_| Failure::input("invalid_json", field))
}

impl Header {
    fn watch_error(&self, tick: Frame, j: usize, error: ax_core::game::WatchError) -> Failure {
        use ax_core::game::WatchError::*;
        let (key, index) = &self.plan.watches[j];
        let name = index.map_or_else(|| key.to_owned(), |i| format!("{key}[{i}]"));
        let why = match error {
            Missing => "is missing",
            ExpectedTable => "needs a table for this lookup",
            NotNumber => "is not a number",
            NotI32 => "is not a signed 32-bit integer",
        };
        let at = if tick < 0 {
            "init".into()
        } else {
            format!("tick {tick}")
        };
        Failure::input("missing_integer_watch", "watch")
            .phase("observe")
            .at(tick)
            .detail(format!(
                "Watch {} (sample.{name}) {why} at {at}. Watches need signed 32-bit integers after init and every update, even between checks.",
                j + 1
            ))
    }

    fn check_observations(&self) -> Result<Vec<usize>> {
        launch::check_observations(
            &self.plan.watches,
            &self.plan.checks,
            &self.plan.properties,
            self.ticks,
        )
        .map_err(|e| Failure::input("invalid_schedule", "schedule").detail(e))
    }
}

impl Recording {
    pub fn read(file: &str, options: Option<(&str, &str)>) -> Result<Self> {
        let bytes = files::bytes(file, "replay", RECORDING_BYTES)?;
        Self::read_bytes(Arc::new(bytes), options)
    }

    pub(super) fn read_bytes(bytes: Arc<Vec<u8>>, options: Option<(&str, &str)>) -> Result<Self> {
        let (header, end, columns, inspect) = Self::parse_header(&bytes, options)?;
        Ok(Self {
            header,
            columns,
            inputs: Some((bytes, end + 1)),
            inspect,
            prefix: None,
            source_rom: None,
        })
    }

    fn parse_header(bytes: &[u8], options: Option<(&str, &str)>) -> Result<ParsedHeader> {
        let end = bytes
            .iter()
            .take(HEADER + 1)
            .position(|&b| b == b'\n')
            .ok_or_else(invalid)?;
        let h: Header = input::parse(&bytes[..end], "replay")?;
        if h.identity.is_none() {
            return Err(Failure::input("unknown_identity", "identity")
                .detail("This recording has no replay identity. Record again.".into()));
        }
        let n = usize::from(h.ticks);
        if h.version != 1
            || serde_json::to_vec(&h.result).unwrap().len() > 2048
            || !h.result.is_null() && h.result["tick"].as_u64().is_none_or(|t| t >= n as u64)
            || !valid_work(&h.work, h.ticks)
            || !(1..=SCRIPT_TICKS).contains(&h.ticks)
            || h.session.len() > launch::SESSION_LIMIT
            || h.schema.len() > input::JSON_LIMIT
            || h.expect
                .as_ref()
                .is_some_and(|s| s.len() > input::JSON_LIMIT)
            || h.rows.len() != if h.plan.watches.is_empty() { 0 } else { n + 1 }
            || h.rows.iter().any(|r| r.len() != h.plan.watches.len())
            || !(n..=work_limit(h.ticks) as usize).contains(&h.boundaries.len())
            || h.boundaries.last() != Some(&(n as Frame, Some(n as Frame - 1)))
            || serde_json::to_vec(&h).unwrap() != bytes[..end]
        {
            return Err(invalid());
        }
        let mut prev = (0, None);
        for &(forward, confirmed) in &h.boundaries {
            if !(prev.0..=prev.0 + 1).contains(&forward)
                || confirmed < prev.1
                || confirmed.is_some_and(|t| t < 0 || t >= forward)
            {
                return Err(invalid());
            }
            prev = (forward, confirmed);
        }
        let columns = h.check_observations()?;
        let inspect = match options {
            None => None,
            Some((at, name)) => {
                let row = (boundary(at, h.ticks).ok_or_else(invalid)? + 1) as usize;
                let names: Vec<_> = h
                    .plan
                    .watches
                    .iter()
                    .map(|(key, i)| watch_label(key, *i))
                    .collect();
                let column = names.iter().position(|s| s == name).ok_or_else(|| {
                    Failure::input("unknown_watch", "watch").detail(format!(
                        "Recorded watches are {}. To inspect another value, add it to replay.watches, update the checks and record again.",
                        names.join(", ")
                    ))
                })?;
                Some((row, column))
            }
        };
        Ok((h, end, columns, inspect))
    }

    pub fn new(
        ticks: u16,
        paced: bool,
        session: &str,
        schema: &str,
        expect: Option<&str>,
        plan: &str,
    ) -> Result<Self> {
        let header = Header {
            version: 1,
            ticks,
            paced,
            session: text(session, "session", launch::SESSION_LIMIT)?,
            schema: text(schema, "input_schema", input::JSON_LIMIT)?,
            expect: expect
                .map(|n| text(n, "expect", input::JSON_LIMIT))
                .transpose()?,
            plan: input::parse(
                &files::bytes(plan, "schedule", launch::REPLAY_PLAN_BYTES)?,
                "schedule",
            )?,
            identity: None,
            rows: vec![],
            boundaries: vec![],
            work: Value::Null,
            result: Value::Null,
        };
        let columns = header.check_observations()?;
        Ok(Self {
            header,
            columns,
            inputs: None,
            inspect: None,
            prefix: None,
            source_rom: None,
        })
    }

    pub(super) fn source_rom(&self) -> Option<&str> {
        self.source_rom.as_deref()
    }
    pub fn ticks(&self) -> u16 {
        self.header.ticks
    }
    pub fn paced(&self) -> bool {
        self.header.paced
    }
    pub fn session(&self) -> &[u8] {
        self.header.session.as_bytes()
    }
    pub fn schema(&self) -> &[u8] {
        self.header.schema.as_bytes()
    }
    pub fn expect(&self) -> Option<&[u8]> {
        self.header.expect.as_deref().map(str::as_bytes)
    }
    pub fn watch(&self, game: &mut Game) -> Result<()> {
        if !self.header.plan.watches.is_empty() {
            game.watch(self.header.plan.watches.clone())?;
        }
        Ok(())
    }
    pub fn window(&self) -> Result<usize> {
        let window = self.header.plan.prediction_window.unwrap_or(WINDOW);
        if !launch::REPLAY_WINDOWS.contains(&window) {
            return Err(Failure::input("invalid_schedule", "prediction_window"));
        }
        Ok(window)
    }
    pub fn prepare(
        &self,
        id: &mut Value,
        slots: usize,
        source: &ActionSchema,
        window: usize,
    ) -> Result<Option<(InputSession<Checkpoint>, Sender)>> {
        let p = &self.header.plan;
        let n = self.ticks();
        let schedule = serde_json::to_vec(p).unwrap();
        if p.version != 1
            || schedule.len() > launch::REPLAY_PLAN_BYTES
            || p.expected_work.as_ref().is_some_and(|w| !valid_work(w, n))
            || match p.remote {
                None => !p.arrivals.is_empty(),
                Some(slot) => {
                    slots < 2
                        || !(1..=slots).contains(&usize::from(slot))
                        || p.arrivals.len() != usize::from(n)
                        || !p.arrivals.is_sorted()
                        || p.arrivals
                            .iter()
                            .enumerate()
                            .any(|(t, &a)| a < t as u32 || a >= work_limit(n))
                }
            }
        {
            return Err(Failure::input("invalid_schedule", "schedule"));
        }
        id["schedule_sha256"] = json!(files::hash(&schedule));
        id["session_file_sha256"] = json!(files::hash(self.session()));
        id["schema_file_sha256"] = json!(files::hash(self.schema()));
        if let Some(slot) = p.remote {
            id["roster"] = json!({"remote":slot});
        }
        if let Some(recorded) = &self.header.identity {
            let canonical = serde_json::to_string(id).unwrap();
            if recorded.get() != canonical {
                // Decode both sides the same way for diagnostics, including mesh decimals.
                // Equivalent values in a noncanonical spelling must still be refused.
                let current = serde_json::from_str(&canonical).unwrap();
                let actual = serde_json::from_str(recorded.get()).map_err(|_| invalid())?;
                launch::compare_identity(&current, &actual)
                    .map_err(|r| identity_error(r, &current, &actual))?;
                return Err(invalid());
            }
        }
        let Some(slot) = p.remote else {
            return Ok(None);
        };
        let seat = usize::from(slot - 1);
        let link = link::Link::new(256);
        let mut roster = vec![PlayerType::Local; slots];
        roster[seat] = PlayerType::Remote(1);
        let failed = |_| Failure::host("session_failed", "schedule");
        let mut receiver =
            InputSession::new(&roster, window, source.clone(), link.port(0)).map_err(failed)?;
        roster.fill(PlayerType::Remote(0));
        roster[seat] = PlayerType::Local;
        let mut session =
            InputSession::new(&roster, window, source.clone(), link.port(1)).map_err(failed)?;
        let start = Instant::now();
        while (
            receiver.poll().map_err(failed)?,
            session.poll().map_err(failed)?,
        ) != (SessionState::Running, SessionState::Running)
        {
            if start.elapsed() >= Duration::from_secs(5) || link.overflow() {
                return Err(Failure::host("sync_timeout", "schedule"));
            }
        }
        let sender = Sender {
            session,
            link,
            seat,
            arrivals: p.arrivals.clone(),
        };
        Ok(Some((receiver, sender)))
    }

    pub fn finish(
        mut self,
        run: &mut Run<'_>,
        game: &Game,
        samples: &[Sample],
        dir: &Path,
    ) -> Result<()> {
        let prefix = self.prefix.take();
        let h = &mut self.header;
        let replay = h.identity.is_some();
        let boundaries = run.boundaries.take().ok_or_else(invalid)?;
        let mut rows = Vec::with_capacity(game.confirmed_rows().len());
        let mut checks = h.plan.checks.iter().peekable();
        if !h.plan.watches.is_empty() && game.confirmed_rows().len() != usize::from(h.ticks) + 1 {
            return Err(Failure::host("incomplete_observations", "watch").phase("observe"));
        }
        for (i, row) in game.confirmed_rows().iter().enumerate() {
            if row.len() != h.plan.watches.len() {
                return Err(Failure::host("incomplete_observations", "watch").phase("observe"));
            }
            let row = row
                .iter()
                .copied()
                .enumerate()
                .map(|(j, value)| value.map_err(|e| h.watch_error(i as Frame - 1, j, e)))
                .collect::<Result<Vec<_>>>()?;
            let expected = checks
                .next_if(|(t, _)| usize::from(*t) + 1 == i)
                .map(|(_, r)| r);
            for wanted in [h.rows.get(i), expected].into_iter().flatten() {
                if let Some(j) = row.iter().zip(wanted).position(|(a, b)| a != b) {
                    let (key, index) = &h.plan.watches[j];
                    note_difference(
                        &mut run.first_difference,
                        i as Frame - 1,
                        || json!({"watch":watch_label(key,*index),"expected":wanted[j],"actual":row[j]}),
                    );
                }
            }
            rows.push(row);
        }
        // Correction replaces provisional rows. Check this final sequence once
        // and keep the earliest mismatch across watches and exact checks.
        for (j, (launch::Object(p), column)) in
            h.plan.properties.iter().zip(self.columns).enumerate()
        {
            if let Some((tick, actual)) = violation(p, &rows, column) {
                note_difference(&mut run.first_difference, Frame::from(tick), || {
                    json!({
                        "watch": p.watch, "property": j, "actual": actual,
                        "expected": {"from": p.from, "through": p.through, "rule": p.rule, "value": p.value}
                    })
                });
            }
        }
        if !rows.is_empty() {
            run.trace_sha256 = Some(files::hash(&serde_json::to_vec(&rows).unwrap()));
        }
        if let Some((i, j)) = self.inspect {
            let (key, index) = &h.plan.watches[j];
            run.inspection = Some(
                json!({"tick":i as Frame-1,"watch":watch_label(key,*index),"value":rows[i][j],"result":run.result.as_ref().filter(|r| r.tick < i as Frame)}),
            );
        }
        if let Some(prefix) = &prefix
            && rows.get(..prefix.len()) != Some(prefix.as_slice())
        {
            return Err(Failure::host("prefix_mismatch", "recording")
                .phase("observe")
                .detail(
                    "The confirmed rows before the fork differ from the verified parent recording."
                        .into(),
                ));
        }
        let mut difference = |tick: Frame, expected: Value, actual: Value| {
            note_difference(
                &mut run.first_difference,
                tick,
                || json!({"expected":expected,"actual":actual}),
            );
        };
        if replay {
            if let Some(i) = (0..boundaries.len().max(h.boundaries.len()))
                .find(|&i| boundaries.get(i) != h.boundaries.get(i))
            {
                let tick = i
                    .checked_sub(1)
                    .map_or(0, |j| boundaries[j].0)
                    .min(run.forward - 1);
                difference(
                    tick,
                    json!({"attempt":i,"boundary":h.boundaries.get(i)}),
                    json!({"attempt":i,"boundary":boundaries.get(i)}),
                );
            }
            if h.result != json!(run.result) {
                let tick = h.result["tick"]
                    .as_i64()
                    .map_or(run.forward, |t| t as Frame)
                    .min(run.result.as_ref().map_or(run.forward, |r| r.tick));
                difference(tick, h.result.clone(), json!(run.result));
            }
        }
        // Keep the author's assertion separate from what actually happened.
        let work = json!(run.work);
        for expected in h.plan.expected_work.iter().chain(replay.then_some(&h.work)) {
            if *expected != work {
                difference(run.forward - 1, expected.clone(), work.clone());
            }
        }
        if !replay {
            h.identity = Some(serde_json::value::to_raw_value(&run.identity).unwrap());
            h.rows = rows;
            h.boundaries = boundaries;
            h.work = work;
            h.result = json!(run.result);
            let mut bytes = serde_json::to_vec(h).unwrap();
            if bytes.len() > HEADER
                || bytes.len() + 1 + samples.len() * Sample::BYTE_LEN > RECORDING_BYTES
            {
                return Err(Failure::host("recording_limit", "record"));
            }
            bytes.reserve_exact(1 + samples.len() * Sample::BYTE_LEN);
            bytes.push(b'\n');
            for sample in samples {
                bytes.extend(sample.to_le_bytes());
            }
            files::publish_bytes(dir, "run.axr", &bytes)
                .map_err(|e| Failure::host("publish_failed", "record").detail(e.to_string()))?;
            run.artifacts.push(json!({"role":"recording","path":"run.axr","bytes":bytes.len(),"sha256":files::hash(&bytes),"complete":true}));
        }
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Replacement {
    version: u16,
    slot: u8,
    from: u16,
    held: u64,
    #[serde(default)]
    changes: Vec<(u16, u64)>,
    #[serde(default)]
    axes: Vec<(u16, String, ValueAtTick)>,
}

fn track_error(message: impl Into<String>) -> Failure {
    let mut message = message.into();
    const LIMIT: usize = 1024;
    if message.len() > LIMIT {
        let mut end = LIMIT;
        while !message.is_char_boundary(end) {
            end -= 1;
        }
        message.truncate(end);
    }
    Failure::input("invalid_schedule", "replace").detail(message)
}

fn track_mask(schema: &ActionSchema, mask: u64, field: &str) -> Result<()> {
    schema
        .bind(Sample {
            buttons: ax_core::input::DigitalSample {
                held: mask,
                ..Default::default()
            },
            ..Default::default()
        })
        .map(|_| ())
        .map_err(|_| track_error(format!("replace.{field} uses an undeclared button bit")))
}

/// Admit a replacement track against the already verified parent bytes. The
/// returned recording runs straight from init through the ordinary local path.
pub(super) fn prepare_branch(
    bytes: Arc<Vec<u8>>,
    track_file: &str,
    slots: usize,
    source_rom: String,
) -> Result<(Recording, Value)> {
    let parent_hash = files::hash(&bytes[..]);
    let (base, end, _, _) = Recording::parse_header(&bytes, None)?;
    let ticks = base.ticks;
    let paced = base.paced;
    let watches = base.plan.watches;
    let base_rows = base.rows;
    let session = base.session;
    let schema_text = base.schema;
    let start = end + 1;
    let base_inputs = &bytes[start..];
    let schema = input::declared_schema(schema_text.as_bytes())?;

    let track_bytes = files::bytes(track_file, "replace", launch::REPLAY_PLAN_BYTES)?;
    let track_hash = files::hash(&track_bytes);
    let launch::Object(replacement): launch::Object<Replacement> =
        input::parse(&track_bytes, "replace")?;
    let Replacement {
        version,
        slot,
        from,
        held,
        changes,
        axes,
    } = replacement;
    if version != 1 {
        return Err(track_error(format!("replace.version is {version}, use 1")));
    }
    if !(1..=slots).contains(&usize::from(slot)) {
        return Err(track_error(format!(
            "replace.slot must name a seat from 1 through {slots}"
        )));
    }
    if from >= ticks {
        return Err(track_error(format!(
            "replace.from must be a tick from 0 through {}",
            ticks.saturating_sub(1)
        )));
    }
    let seat = usize::from(slot - 1);
    track_mask(&schema, held, "held")?;
    let mut mapped_changes = Vec::with_capacity(changes.len());
    for (i, &(tick, mask)) in changes.iter().enumerate() {
        track_mask(&schema, mask, &format!("changes[{i}]"))?;
        mapped_changes.push((tick, vec![mask]));
    }
    let stride = slots.checked_mul(Sample::BYTE_LEN).ok_or_else(invalid)?;
    let expected_len = usize::from(ticks).checked_mul(stride).ok_or_else(invalid)?;
    if base_inputs.len() != expected_len || expected_len + 1 > RECORDING_BYTES {
        return Err(invalid());
    }
    let previous = if from == 0 {
        0
    } else {
        let at = ((usize::from(from) - 1) * slots + seat) * Sample::BYTE_LEN;
        let sample: [u8; Sample::BYTE_LEN] = base_inputs[at..at + Sample::BYTE_LEN]
            .try_into()
            .map_err(|_| invalid())?;
        schema
            .decode_tick(&schema, 1, &[sample])
            .map_err(|e| Failure::input("invalid_sample", "inputs").detail(e.to_string()))?[0]
            .buttons
            .held
    };
    // Verification dropped its Arc. Reuse the admitted file buffer in place,
    // sliding its input samples over the old header without a second allocation.
    let mut new_inputs = Arc::try_unwrap(bytes).unwrap_or_else(|bytes| bytes[start..].to_vec());
    if new_inputs.len() > expected_len {
        new_inputs.copy_within(start..start + expected_len, 0);
        new_inputs.truncate(expected_len);
    }
    let mapped_axes: Vec<_> = axes
        .into_iter()
        .map(|(tick, name, value)| (tick, 1, name, value))
        .collect();
    expand(
        &Authored {
            ticks,
            start: from,
            slots: 1,
            initial_held: std::slice::from_ref(&held),
            previous_held: std::slice::from_ref(&previous),
            changes: &mapped_changes,
            axes: &mapped_axes,
            action_source: "the recording schema",
        },
        &schema,
        |span, row| {
            let sample = row[0];
            for tick in span {
                let at = usize::from(tick) * stride + seat * Sample::BYTE_LEN;
                new_inputs[at..at + Sample::BYTE_LEN].copy_from_slice(&sample.to_le_bytes());
            }
        },
    )
    .map_err(|error| track_error(format!("replace: {error}")))?;

    let prefix = if base_rows.is_empty() {
        None
    } else {
        Some(base_rows[..=usize::from(from)].to_vec())
    };
    let plan = launch::Plan {
        version: 1,
        watches,
        checks: Vec::new(),
        properties: Vec::new(),
        remote: None,
        arrivals: Vec::new(),
        prediction_window: None,
        expected_work: None,
    };
    let header = Header {
        version: 1,
        ticks,
        paced,
        session,
        schema: schema_text,
        expect: None,
        plan,
        identity: None,
        rows: Vec::new(),
        boundaries: Vec::new(),
        work: Value::Null,
        result: Value::Null,
    };
    let columns = header.check_observations()?;
    let report = json!({
        "label": "authored",
        "parent_sha256": parent_hash,
        "track_sha256": track_hash,
        "slot": slot,
        "from": from,
    });
    Ok((
        Recording {
            header,
            inputs: Some((Arc::new(new_inputs), 0)),
            inspect: None,
            columns,
            prefix,
            source_rom: Some(source_rom),
        },
        report,
    ))
}

pub(super) fn qualify_rom(expected: &str, admitted: &str) -> Result<()> {
    if expected == admitted {
        return Ok(());
    }
    Err(Failure::input("changed_rom", "rom").detail(format!(
        "The cartridge changed after the source recording was verified. Verified rom_sha256 {expected}, admitted {admitted}."
    )))
}

// Use only host-defined field names. A tape can supply arbitrary strings or objects.
fn identity_error(reason: &'static str, current: &Value, recorded: &Value) -> Failure {
    let mut fields = Vec::new();
    for (key, now) in current.as_object().unwrap() {
        let old = &recorded[key];
        if old == now {
            continue;
        }
        fields.push(if old.is_null() {
            format!("{key} missing")
        } else if key.ends_with("_sha256")
            && let Some(hash) = now.as_str()
        {
            let was = old
                .as_str()
                .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                .unwrap_or("invalid");
            format!("{key} recorded {was}, current {hash}")
        } else if (old.is_number() || old.is_boolean()) && (now.is_number() || now.is_boolean()) {
            format!("{key} recorded {old}, current {now}")
        } else {
            format!("{key} differs")
        });
    }
    if fields.is_empty() {
        fields.push("unexpected recorded fields".into());
    }
    Failure::input(reason, "identity").detail(format!(
        "Replay identity differs. {}. Use the original Console executable and ROM or record again.",
        fields.join(". ")
    ))
}

// Row zero is the observation after init. Each later row follows its
// confirmed tick, so even a window starting at zero has a predecessor.
fn violation(p: &Property, rows: &[Vec<i32>], column: usize) -> Option<(u16, i32)> {
    let is_match = |v: i32| match p.value {
        Predicate::Equal(expected) => v == expected,
        Predicate::Range([lo, hi]) => lo <= v && v <= hi,
    };

    match p.rule {
        Rule::Always | Rule::Never => {
            let wanted = matches!(p.rule, Rule::Always);
            for t in p.from..=p.through {
                let value = rows[usize::from(t) + 1][column];
                if is_match(value) != wanted {
                    return Some((t, value));
                }
            }
            None
        }
        Rule::Eventually => {
            for t in p.from..=p.through {
                let idx = usize::from(t) + 1;
                let value = rows[idx][column];
                if is_match(value) {
                    return None;
                }
            }
            Some((p.through, rows[usize::from(p.through) + 1][column]))
        }
        Rule::Enter(n) => {
            let target = i32::from(n);
            let mut count = 0i32;
            for t in p.from..=p.through {
                let idx = usize::from(t) + 1;
                let previous = rows[idx - 1][column];
                let current = rows[idx][column];
                if !is_match(previous) && is_match(current) {
                    count += 1;
                    if count > target {
                        return Some((t, count));
                    }
                }
            }
            (count != target).then_some((p.through, count))
        }
    }
}

#[test]
fn branch_requires_the_verified_rom_bytes() {
    assert!(qualify_rom("abc", "abc").is_ok());
    let error = qualify_rom("abc", "def").unwrap_err();
    assert_eq!(
        (error.exit, error.status, error.reason, error.field.as_str()),
        (2, "invalid_input", "changed_rom", "rom")
    );
    let detail = error.detail.unwrap();
    assert!(detail.contains("Verified rom_sha256 abc, admitted def"));
}
