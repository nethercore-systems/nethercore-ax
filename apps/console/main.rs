//! No arguments or one ROM open System. `run` without --frames and `draw` remain device-free.
#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

mod audio;
#[cfg(windows)]
#[path = "../shared/builds/mod.rs"]
pub mod builds;
mod clip;
#[cfg(test)]
mod compile_tests;
mod desktop;
mod direct;
mod files;
mod input;
#[path = "../shared/launch.rs"]
mod launch;
mod launcher;
mod link;
#[cfg(windows)]
mod local;
mod presentation;
mod replay;
#[path = "../shared/rows.rs"]
mod rows;
#[path = "../shared/surface.rs"]
mod surface;
#[cfg(windows)]
mod video;

use ax_core::{
    InputSession, Sample,
    cartridge::{
        MAX_PACKAGED_BYTES,
        budget::{Budgets, CartridgeSlot, OwnedReservation, Pool, Reservation},
    },
    game::{
        Checkpoint, CheckpointPolicy, Delivery, Diagnostics, Fault, Game, MatchResult, Screen,
        View, Work,
    },
    host::Stop,
    input::ActionSchema,
    scheduler::{RUN_TIMEOUT as TIMEOUT, TICK_HZ, tick_deadline_ns},
};
use ggrs::{Frame, GgrsError, GgrsRequest, Message, NonBlockingSocket, PlayerType};
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    env,
    io::Write,
    process::ExitCode,
    time::{Duration, Instant},
};

use launch::{LIVE_TICKS, SCRIPT_TICKS, WINDOW, timed_run_timeout};
const MAX_STALLS: u64 = 32;

// Preserve the short-run allowance. Longer scripts get room for one complete
// set of corrections, without changing the prediction window or stall guard.
fn work_limit(ticks: u16) -> u32 {
    (2 * u32::from(ticks)).max(8192)
}

type Result<T> = std::result::Result<T, Failure>;
enum Render<'a, 'b> {
    Smoke(&'a [Option<u8>], &'a Budgets),
    Probe(&'a mut dyn FnMut(&mut Game) -> Result<()>),
    Texture(&'a mut replay::Boundaries),
    Playback(&'a mut presentation::Desktop<'b>, &'a [Option<u8>]),
}

#[derive(Serialize, Debug)]
struct Failure {
    exit: u8,
    status: &'static str,
    reason: &'static str,
    field: String,
    phase: &'static str,
    failed_tick: Option<Frame>,
    detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    game_line: Option<u32>,
    #[serde(skip)]
    installing_scene: bool,
}

impl Failure {
    fn new(exit: u8, status: &'static str, reason: &'static str, field: &'static str) -> Self {
        Self {
            exit,
            status,
            reason,
            field: field.into(),
            phase: "admission",
            failed_tick: None,
            detail: None,
            game_line: None,
            installing_scene: false,
        }
    }
    fn input(reason: &'static str, field: &'static str) -> Self {
        Self::new(2, "invalid_input", reason, field)
    }
    fn rom(reason: &'static str, field: &'static str) -> Self {
        Self::new(3, "invalid_rom", reason, field)
    }
    fn host(reason: &'static str, field: &'static str) -> Self {
        Self::new(5, "host_fault", reason, field)
    }
    fn at(mut self, tick: Frame) -> Self {
        self.failed_tick = Some(tick);
        self
    }
    fn detail(mut self, message: String) -> Self {
        self.detail = Some(message);
        self
    }
    // Match only failures produced by this Game. Never attach a previous
    // call site to a device, input or network failure.
    fn game_diagnostic(&self, capture: &Diagnostics) -> Option<(Option<u32>, String)> {
        match (self.status, self.reason) {
            ("guest_fault", "guest_error" | "work_budget" | "memory_budget")
            | ("host_fault", "watchdog")
            | ("invalid_rom", "invalid_source") => capture.take(),
            _ => None,
        }
    }
    fn phase(mut self, phase: &'static str) -> Self {
        self.phase = phase;
        self
    }
}

impl From<Fault> for Failure {
    fn from(error: Fault) -> Self {
        match error {
            Fault::Compiler => Self::host("compiler_stopped", "entry").phase("compile"),
            Fault::RecordingMemory => Self::host("recording_memory", "graphics"),
            Fault::TargetSize => presentation::unsupported("target_size"),
            Fault::Callback(name) => Self::rom("missing_callback", name).phase("load"),
            Fault::Invalid(_) => Self::rom("invalid_source", "entry").phase("compile"),
            Fault::Host(_) => Self::host("session_failed", "game"),
            Fault::Guest(phase, stop) => {
                let reason = match stop {
                    Some(Stop::HostTimeout) => return Self::host("watchdog", "game").phase(phase),
                    Some(Stop::Cancelled) => return Self::host("cancelled", "game").phase(phase),
                    Some(Stop::Work) => "work_budget",
                    Some(Stop::Memory) => "memory_budget",
                    None => "guest_error",
                };
                Self::new(4, "guest_fault", reason, "entry").phase(phase)
            }
        }
    }
}

#[derive(Default, Serialize)]
struct Run<'a> {
    #[serde(skip)]
    paired: bool,
    #[serde(skip)]
    diagnostics: Diagnostics,
    identity: Value,
    limits: Value,
    requested: Option<u16>,
    initialized: bool,
    forward: Frame,
    last_confirmed: Option<Frame>,
    attempts: u32,
    #[serde(flatten)]
    work: Work,
    result: Option<MatchResult>,
    first_difference: Option<Value>,
    #[serde(skip)]
    boundaries: Option<Vec<(Frame, Option<Frame>)>>,
    #[serde(skip)]
    sender: Option<replay::Sender>,
    #[serde(skip)]
    pending: Option<Pending>,
    #[serde(skip_serializing_if = "Option::is_none")]
    branch: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    inspection: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    trace_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    confirmed_inputs_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    replay_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    peer: Option<direct::Receipt>,
    #[serde(skip_serializing_if = "Option::is_none")]
    views: Option<Vec<View>>,
    // The receipt owns the vectors until after serialization. Drop them first.
    #[serde(skip)]
    view_charge: Option<OwnedReservation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    graphics: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    shader: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    capture: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    clip: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    audio: Option<Value>,
    #[serde(skip)]
    pictures: Option<presentation::Capture<'a>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    artifacts: Vec<Value>,
}

enum Pending {
    Replay(std::sync::Arc<Vec<u8>>),
    Recording(Box<replay::Recording>),
}

// Audio, pixels and replay checks finish in different phases. Keep the first
// failed tick, retaining the existing diagnostic when two checks tie.
fn note_difference(first: &mut Option<Value>, tick: Frame, detail: impl FnOnce() -> Value) -> bool {
    if first
        .as_ref()
        .is_some_and(|d| d["tick"].as_i64().unwrap() <= i64::from(tick))
    {
        return false;
    }
    let mut value = detail();
    value["tick"] = tick.into();
    *first = Some(value);
    true
}

#[test]
fn combined_failures_follow_the_timeline_in_either_order() {
    for pixel in [-1, 0, 2] {
        let mut first = None;
        note_difference(&mut first, 1, || json!({"audio":"cue","frame":400}));
        note_difference(&mut first, pixel, || json!({"view":"slot:1"}));
        let first = first.unwrap();
        assert_eq!(first["tick"], pixel.min(1));
        assert_eq!(first.get("audio").is_some(), pixel > 1);
    }
}

// GGRS requires a transport even for an entirely local roster.
struct LocalOnly;
enum Feed<'a, 'b> {
    Script {
        samples: &'a [Sample],
        source: &'b ActionSchema,
        slots: usize,
        paced: bool,
    },
    #[cfg(windows)]
    Desktop(
        &'a mut presentation::Desktop<'b>,
        &'a ActionSchema,
        &'a [Option<u8>],
    ),
}
impl NonBlockingSocket<u8> for LocalOnly {
    fn send_to(&mut self, _: &Message, _: &u8) {}
    fn receive_all_messages(&mut self) -> Vec<(u8, Message)> {
        Vec::new()
    }
}

fn local_history(
    schema: &ActionSchema,
    slots: usize,
    window: usize,
) -> Result<InputSession<Checkpoint>> {
    InputSession::new(
        &vec![PlayerType::Local; slots],
        window,
        schema.clone(),
        LocalOnly,
    )
    .map_err(|_| Failure::host("session_failed", "game"))
}

#[cfg(test)]
fn recorded_bytes(views: &Vec<View>) -> usize {
    views.capacity() * size_of::<View>() + views.iter().map(View::payload_bytes).sum::<usize>()
}

#[cfg(test)]
fn reserve_views(budgets: &Budgets, count: usize) -> Result<OwnedReservation> {
    budgets
        .hold_temporary(count * View::RECORDING_BYTES)
        .map_err(|_| Fault::RecordingMemory.into())
}

impl<'a> Run<'a> {
    fn fresh(paired: bool, limits: Value) -> Self {
        Self {
            paired,
            diagnostics: if paired {
                Diagnostics::default()
            } else {
                Diagnostics::limits_only()
            },
            limits,
            ..Self::default()
        }
    }

    fn execute(
        &mut self,
        args: &[&str],
        dir: &std::path::Path,
        budgets: &'a Budgets,
    ) -> Result<()> {
        if args.first() == Some(&"branch") {
            return self.branch(args, dir, budgets);
        }
        if args.first() == Some(&"peer") {
            return direct::execute(self, args, dir, budgets);
        }
        let [
            mode @ ("run" | "draw" | "window" | "check-window" | "check-texture"),
            path,
            words @ ..,
        ] = args
        else {
            return Err(usage("Start with a command and a ROM file name."));
        };
        let mut options = Options::new(words);
        let run = *mode == "run";
        let window = *mode == "window";
        let audio_arg = if run { options.value("--audio")? } else { None };
        let frames_file = if run {
            options.value("--frames")?
        } else {
            None
        };
        let clip_file = if run { options.value("--clip")? } else { None };
        let ffmpeg_arg = if run {
            options.value("--ffmpeg")?
        } else {
            None
        };
        let clip_requested = clip_file.is_some();
        let check_draw = run && options.flag("--check-draw")?;
        if check_draw && frames_file.is_some() {
            return Err(usage("Choose either --check-draw or --frames."));
        }
        let listen = run && options.flag("--listen")?;
        let mute = (run || window) && options.flag("--mute")?;
        let route = match (listen, mute, audio_arg) {
            (true, false, None) => Some(audio::Route::Live),
            (false, true, None) => Some(audio::Route::Muted),
            (false, false, _) => None,
            _ => return Err(usage("Choose only one of --listen, --mute and --audio.")),
        };
        let mut recording = None;
        let split = window && options.flag("--split-kbm")?;
        let max_ticks = if split { LIVE_TICKS } else { SCRIPT_TICKS };
        self.limits["ticks"] = json!(max_ticks);
        let script = run || window && !split;
        let replay = if script {
            options.value("--replay")?
        } else {
            None
        };
        let plan = if script && replay.is_none() {
            options.value("--record")?
        } else {
            None
        };
        let playback = window && (replay.is_some() || plan.is_some());
        let view = matches!(*mode, "draw" | "check-texture");
        let spectator = (view || playback) && options.flag("--spectator")?;
        let preview = if view || playback {
            options.value("--local-slots")?
        } else {
            None
        };
        if spectator && preview.is_some() {
            return Err(usage("Choose either --spectator or --local-slots."));
        }
        let explicit_pacing = (run || replay.is_none()) && options.flag("--paced")?;
        if clip_requested != ffmpeg_arg.is_some() {
            return Err(usage("Use --clip and --ffmpeg together."));
        }
        if clip_requested {
            if frames_file.is_some() || check_draw {
                return Err(usage("Choose --clip without --frames or --check-draw."));
            }
            if replay.is_none() {
                return Err(usage("--clip requires --replay FILE.axr."));
            }
            if explicit_pacing {
                return Err(usage("--clip runs offline. Omit --paced."));
            }
            if listen || mute {
                return Err(usage(
                    "--clip exports explicit audio or silence without --listen or --mute.",
                ));
            }
        }
        let mut ffmpeg = match ffmpeg_arg {
            Some(arg) => Some(clip::validate_tool(arg)?),
            None => None,
        };
        let mut pending = self.pending.take();
        let (session, ticks) = if matches!(&pending, Some(Pending::Recording(_))) {
            if replay.is_some() {
                return Err(usage("Unexpected branch input state."));
            }
            let Some(Pending::Recording(rec)) = pending.take() else {
                unreachable!();
            };
            let rec = *rec;
            let ticks = rec.ticks();
            recording = Some(rec);
            ("", ticks)
        } else if let Some(file) = replay {
            let inspect = if run {
                options.pair("--inspect", "--watch")?
            } else {
                None
            };
            options.finish()?;
            let rec = match pending.take() {
                Some(Pending::Replay(bytes)) => replay::Recording::read_bytes(bytes, inspect)?,
                None => replay::Recording::read(file, inspect)?,
                Some(Pending::Recording(_)) => unreachable!(),
            };
            if explicit_pacing && !rec.paced() {
                return Err(usage("This recording runs at full speed. Omit --paced."));
            }
            let ticks = rec.ticks();
            recording = Some(rec);
            ("", ticks)
        } else {
            if pending.is_some() {
                return Err(usage("Unexpected branch input state."));
            }
            let session = options.required("--session")?;
            let ticks = options
                .required("--ticks")?
                .parse::<u16>()
                .ok()
                .filter(|n| (1..=max_ticks).contains(n))
                .ok_or_else(|| Failure::input("tick_range", "ticks"))?;
            (session, ticks)
        };
        self.requested = Some(ticks);
        self.limits["attempts"] = json!(work_limit(ticks));
        self.limits["updates"] = json!(work_limit(ticks));
        self.limits["consecutive_stalls"] = json!(MAX_STALLS);
        let expect_file = if run || playback {
            options.value("--expect")?
        } else {
            None
        };
        let fit = view && options.flag("--fit")?;
        let size = if view && let Some(wh) = options.value("--size")? {
            let invalid = || usage("Use positive dimensions such as --size 960x540.");
            let (w, h) = wh.split_once('x').ok_or_else(invalid)?;
            let dim = |s: &str| s.parse::<u32>().ok().filter(|&n| n > 0).ok_or_else(invalid);
            Some([dim(w)?, dim(h)?])
        } else {
            None
        };
        let neutral = options.flag("--neutral")?;
        let (schema_file, sample_file) = options.pair("--input-schema", "--inputs")?.unzip();
        options.finish()?;
        let sources = [split, neutral, schema_file.is_some(), recording.is_some()];
        if sources.into_iter().filter(|&chosen| chosen).count() != 1 {
            return Err(usage(
                "Choose one input source. Use --neutral or supply --input-schema and --inputs for a script.",
            ));
        }
        if split && explicit_pacing {
            return Err(usage(
                "--split-kbm already runs at real time. Omit --paced.",
            ));
        }
        #[cfg(not(windows))]
        if split {
            return Err(Failure::new(6, "unsupported", "split_kbm", "inputs"));
        }
        let paced =
            split || explicit_pacing || recording.as_ref().is_some_and(replay::Recording::paced);
        if route == Some(audio::Route::Live) && !paced {
            return Err(Failure::input("listen_requires_pacing", "audio"));
        }
        if let Some(plan) = plan {
            recording = Some(replay::Recording::new(
                ticks,
                paced,
                session,
                schema_file
                    .ok_or_else(|| usage("--record requires --input-schema and --inputs."))?,
                expect_file,
                plan,
            )?);
        }
        let expected_bytes = match &recording {
            Some(rec) => rec.expect().map(<[u8]>::to_vec),
            None => expect_file
                .map(|name| files::bytes(name, "expect", input::JSON_LIMIT))
                .transpose()?,
        };
        let expectation = expected_bytes
            .map(|bytes| {
                // No --expect leaves the result unchecked. A file containing
                // null asserts no finish through the last confirmed tick.
                serde_json::from_slice::<Option<launch::Object<launch::Expect>>>(&bytes)
                    .map(|e| (e.map(|launch::Object(e)| e), files::hash(&bytes)))
                    .map_err(|_| Failure::input("invalid_json", "expect"))
            })
            .transpose()?;
        let window = match &recording {
            Some(rec) => rec.window()?,
            None => WINDOW,
        };
        self.identity = json!({
            "player_sha256": format!("{:x}", launch::current_hash().map_err(|_| Failure::host("hash_failed", "console"))?),
            "runtime": launch::RUNTIME, "hz": TICK_HZ, "paced": paced,
            "prediction_window": window, "input_delay": launch::INPUT_DELAY, "roster": "local",
            "required": ["cpu_game"], "effective": ["cpu_game"], "neutral": !split && sample_file.is_none() && recording.is_none()
        });
        if *mode == "draw" {
            self.identity["required"] = json!(["cpu_game", "draw_rects"]);
        }
        let (context, saves) = match &recording {
            Some(rec) => input::game_start(rec.session())?,
            None => {
                let bytes = files::bytes(session, "session", launch::SESSION_LIMIT)?;
                if *mode == "run" {
                    self.identity["session_file_sha256"] = json!(files::hash(&bytes));
                }
                input::game_start(&bytes)?
            }
        };
        self.identity["effective"] = self.identity["required"].clone();
        let slots = context.teams.len();
        let mut clip_request = if let Some(file) = clip_file {
            Some(clip::Request::read(file, ticks, slots)?)
        } else {
            None
        };
        let mut clip_audio = None;
        if let Some(request) = &clip_request
            && let Some(arg) = audio_arg
        {
            let plan = audio::Plan::read(arg, ticks, slots, self)?;
            if plan.start != request.clip.start || plan.end != request.clip.end {
                return Err(Failure::input("invalid_audio", "audio").detail(format!(
                    "Audio interval {}..{} must match the clip interval {}..{}.",
                    plan.start, plan.end, request.clip.start, request.clip.end
                )));
            }
            clip_audio = Some(plan);
        }
        let wanted = if let Some((expected, hash)) = expectation {
            self.identity["expect_sha256"] = json!(hash);
            Some(
                expected
                    .map(|e| e.validate(&context, ticks))
                    .transpose()
                    .map_err(|_| Failure::input("invalid_expectation", "expect"))?,
            )
        } else {
            None
        };
        let mut slot = CartridgeSlot::new(budgets);
        let mut reader = files::Hashed(files::open(path, "rom")?, Sha256::new());
        let admission = slot.read_rom(&mut reader, Some(&context));
        if admission.is_ok()
            || admission
                .as_ref()
                .is_err_and(|e| e.is_session_error() || e.shader_issue().is_some())
        {
            self.identity["rom_sha256"] = json!(format!("{:x}", reader.1.finalize()));
        }
        admission.map_err(|e| {
            let error = if e.is_session_error() {
                Failure::input("context_mismatch", "session")
            } else if e.shader_issue().is_some() {
                if e.is_host_error() {
                    Failure::host("shader_workspace", "rom")
                } else {
                    Failure::rom("shader_admission", "rom")
                }
            } else if e.is_host_error() {
                Failure::host("read_failed", "rom")
            } else {
                Failure::rom("admission", "rom")
            };
            self.shader = e.shader_issue().map(|issue| json!(issue));
            error.detail(e.to_string())
        })?;
        if let Some(expected) = recording.as_ref().and_then(replay::Recording::source_rom) {
            replay::qualify_rom(expected, self.identity["rom_sha256"].as_str().unwrap_or(""))?;
        }
        let rom = slot.installed().unwrap();
        if let Some((jobs, work)) = rom.generation_usage() {
            self.limits["generation"] = json!({"jobs": jobs, "work": work});
        }
        let context = rom.resolve_params(&context);
        self.identity["context_sha256"] = json!(input::context_hash(&context, &saves));
        let cart = rom
            .actions()
            .map_err(|_| Failure::host("read_failed", "actions"))?
            .ok_or_else(|| Failure::rom("missing_schema", "actions"))?;
        self.identity["format"] = json!({"envelope": rom.envelope_version(), "manifest": rom.manifest_version(), "contract": rom.contract_version(), "sample_bytes": Sample::BYTE_LEN});
        let graphics = !matches!(*mode, "run" | "draw");
        let renderer = if rom.mesh().is_some() {
            "unlit_mesh"
        } else {
            "canvas"
        };
        // Playback is a consumer of the original CPU recording. Its display
        // and local cameras belong in the graphics receipt, outside the identity.
        if graphics && !playback {
            self.identity["required"] = json!(["cpu_game", renderer, mode]);
        }
        if let Some(mesh) = rom.mesh() {
            self.identity["mesh"] = json!({
                "id": mesh.id, "vertices": mesh.positions().len(), "indices": mesh.indices().len(),
                "bounds": mesh.bounds, "geometry_sha256": files::hash(mesh.geometry())
            });
        }
        self.identity["rules_sha256"] = json!(files::hash(rom.source().as_bytes()));
        self.identity["actions_sha256"] = json!(files::hash(
            &serde_json::to_vec(cart.declarations()).unwrap()
        ));
        self.identity["seed"] = json!(context.seed);
        self.identity["slots"] = json!(slots);
        let source = match &recording {
            Some(rec) => Some(input::schema_bytes(rec.schema(), &cart)?),
            None => schema_file
                .map(|file| {
                    let bytes = files::bytes(file, "input_schema", input::JSON_LIMIT)?;
                    if *mode == "run" {
                        self.identity["schema_file_sha256"] = json!(files::hash(&bytes));
                    }
                    input::schema_bytes(&bytes, &cart)
                })
                .transpose()?,
        };
        let source = source.as_ref().unwrap_or(&cart);
        #[cfg(windows)]
        let local = if split {
            let limit = rom
                .local_player_limit(&context.mode, &cart)
                .map_err(|_| Failure::host("read_failed", "modes"))?;
            if slots > limit {
                return Err(input::local_capacity(limit));
            }
            self.identity["required"] = json!(["cpu_game", renderer, "window", "split_kbm"]);
            Some(local::Seats::local(&cart, slots, ticks)?)
        } else {
            None
        };
        let samples = if split {
            Vec::new()
        } else {
            let (samples, hash) = match recording.as_mut().and_then(|r| r.inputs.take()) {
                Some((file, start)) => {
                    // Hash the same bytes we play. Keep the capture index outside the CPU identity.
                    if frames_file.is_some() || clip_requested {
                        self.replay_sha256 = Some(files::hash(&file));
                    }
                    input::decode(&file[start..], &cart, source, slots, ticks)?
                }
                None => input::samples(sample_file, &cart, source, slots, ticks)?,
            };
            self.identity["inputs_sha256"] = json!(hash);
            samples
        };
        let scheduled = if let Some(rec) = &recording {
            self.boundaries = Some(Vec::new());
            rec.prepare(&mut self.identity, slots, source, window)?
        } else {
            None
        };
        let mut history = if let Some((receiver, sender)) = scheduled {
            self.sender = Some(sender);
            receiver
        } else {
            local_history(&cart, slots, window)?
        };
        let seats = if spectator {
            if !playback {
                self.identity["spectator"] = json!(true);
            }
            vec![None]
        } else if let Some(list) = preview {
            // Preview one Console's layout with the whole recorded input row.
            // Do not change who supplies inputs or the replay identity.
            let seats = input::local_slots(list, slots)?;
            if !playback {
                self.identity["local_slots"] = json!(seats);
            }
            seats.into_iter().map(Some).collect()
        } else {
            // A scheduled input only changes delivery. Preview one display,
            // while device capture and the first-screen check need every seat.
            let count = if split || check_draw {
                slots
            } else {
                slots.min(input::GAMEPADS)
            };
            let ids = 1..=count as u8;
            if view && count < slots {
                self.identity["local_slots"] = json!(ids.clone().collect::<Vec<_>>());
            }
            ids.map(Some).collect()
        };
        let delivery = if split {
            Delivery::Live
        } else {
            Delivery::OfflineReplay
        };
        // Confirmed pictures borrow rollback history. Only the current VM
        // image needs separate restore space, outside the audio and GPU pools.
        let memory = Budgets::new(Game::HEAP_BYTES);
        if let Some(file) = frames_file {
            self.pictures = Some(presentation::Capture::read(
                file, ticks, slots, rom, budgets, self,
            )?);
        }
        if let Some(request) = clip_request.take() {
            let ffmpeg = ffmpeg
                .take()
                .ok_or_else(|| usage("Use --clip and --ffmpeg together."))?;
            self.pictures = Some(presentation::Capture::read_clip(
                request.clip,
                request.plan,
                request.sha256,
                ffmpeg,
                audio_arg.is_some(),
                budgets,
                self,
            )?);
        }
        let texture = *mode == "check-texture";
        let restore = if check_draw || self.pictures.is_some() || texture {
            Some(
                memory
                    .reserve(Pool::Temporary, Game::HEAP_BYTES)
                    .map_err(|_| Failure::input("capture_memory", "frames"))?,
            )
        } else {
            None
        };
        let mut game = Game::from_rom_with_saves(
            rom,
            &context,
            delivery,
            &ax_core::save_slot::starting_values(&saves),
            Some(self.diagnostics.clone()),
        )?;
        drop(saves);
        self.initialized = true;
        if run || playback {
            game.trace_inputs()?;
        }
        if let Some(rec) = &recording {
            rec.watch(&mut game)?;
        }
        if let Some(capture) = &mut self.pictures {
            capture.start(&mut game)?;
        }
        let check_window = *mode == "check-window";
        let mut saved = replay::Boundaries::default();
        let mut screen = Screen::new(size.unwrap_or(Screen::HEADLESS.size));
        if fit {
            screen.scale = ax_graphics::canvas::Scale::Fit;
        }
        let probes = presentation::CHECK_SIZES.map(|size| Screen { size, ..screen });
        let screens = if (check_window || texture) && size.is_none() {
            probes.as_slice()
        } else {
            std::slice::from_ref(&screen)
        };
        // Only the native check replays the original recordings on the same device.
        let capacity = if check_window {
            screens.len() * usize::from(ticks.min(2))
        } else {
            usize::from(graphics)
        };
        let generation = graphics.then(presentation::Generation::default);
        let mut frames = Vec::with_capacity(capacity);
        let mut record = |game: &mut Game| {
            let generation = generation.as_ref().expect("graphics check");
            for &screen in screens {
                frames.push(generation.draw(game, &seats, screen, budgets)?);
            }
            Ok(())
        };
        let listener = seats.first().copied().flatten();
        if !split && !playback {
            let plan = if clip_requested {
                clip_audio.take()
            } else {
                audio_arg
                    .map(|arg| audio::Plan::read(arg, ticks, slots, self))
                    .transpose()?
            };
            let mut sound = audio::Output::new(
                rom.audio(),
                budgets,
                plan.as_ref().and_then(|p| p.slot).or(listener),
                match route {
                    Some(audio::Route::Live) if self.sender.is_some() => {
                        audio::Route::Network(window)
                    }
                    _ => route.unwrap_or(audio::Route::Silent),
                },
            )?;
            if let Some(plan) = plan {
                sound
                    .as_mut()
                    .ok_or_else(|| Failure::input("no_samples", "audio"))?
                    .record(plan, self)?;
            }
            // A recording's clock needn't slow down media export. An explicit
            // --paced request or live listener still needs the real clock.
            let offline = !explicit_pacing
                && (audio_arg.is_some()
                    || (replay.is_some() && (frames_file.is_some() || clip_requested) && !listen));
            self.drive(
                &mut game,
                ticks,
                &mut history,
                Feed::Script {
                    samples: &samples,
                    source,
                    slots,
                    paced: paced && !offline,
                },
                if check_draw {
                    Some(Render::Smoke(&seats, budgets))
                } else if texture {
                    Some(Render::Texture(&mut saved))
                } else {
                    check_window.then_some(Render::Probe(&mut record))
                },
                sound.as_mut(),
            )?;
            if let Some(output) = sound {
                output.drain();
                output.finish(dir, self)?;
            }
        }
        if check_window {
            record(&mut game)?;
        }
        if let Some(capture) = self.pictures.take() {
            drop(restore);
            let (_, mut art) = slot.take_media().unwrap();
            capture.show(&mut art, budgets, dir, self)?;
        } else if *mode == "draw" {
            self.draw_receipt(budgets, &mut game, &seats, screen)?;
        } else if let Some(generation) = generation {
            if check_window {
                // Both ticks at the first size precede the second size.
                frames.sort_unstable_by_key(|frame| frame.order());
                presentation::check_mesh(rom, &frames)?;
            } else {
                // Reuse one recording at the actual drawable size.
                frames.push(generation.pending());
            }
            let (_bank, mut art) = slot.take_media().unwrap();
            let graphics = if split || playback {
                let mut artifacts = Vec::new();
                #[cfg(windows)]
                if let Some(input) = &local {
                    game.set_binding_labels(input.labels(&(1..=slots as u8).collect::<Vec<_>>()));
                }
                let mut desktop = presentation::Desktop::open(
                    &mut art,
                    budgets,
                    generation,
                    &mut frames,
                    dir,
                    &mut artifacts,
                    #[cfg(windows)]
                    local,
                )?;
                let mut sound = audio::Output::new(
                    &_bank,
                    budgets,
                    listener,
                    route.unwrap_or(if playback {
                        audio::Route::Playback
                    } else {
                        audio::Route::Live
                    }),
                )?;
                desktop.set_audio(sound.as_ref());
                let driven = if playback {
                    self.drive(
                        &mut game,
                        ticks,
                        &mut history,
                        Feed::Script {
                            samples: &samples,
                            source,
                            slots,
                            paced: false,
                        },
                        Some(Render::Playback(&mut desktop, &seats)),
                        sound.as_mut(),
                    )
                } else {
                    #[cfg(not(windows))]
                    unreachable!("split input rejected at admission");
                    #[cfg(windows)]
                    self.drive(
                        &mut game,
                        ticks,
                        &mut history,
                        Feed::Desktop(&mut desktop, source, &seats),
                        None,
                        sound.as_mut(),
                    )
                };
                if let Some(output) = sound {
                    if playback && driven.is_ok() {
                        output.drain();
                    }
                    output.finish(dir, self)?;
                }
                if playback {
                    driven?;
                    desktop.finish_playback(&seats)?
                } else {
                    #[cfg(not(windows))]
                    unreachable!("split input rejected at admission");
                    #[cfg(windows)]
                    {
                        // Keep observed capabilities even if a later update or draw failed.
                        if desktop.used_standard() {
                            self.identity["required"][1] = json!("standard_mesh");
                        }
                        if desktop.is_active() {
                            self.identity["effective"] = self.identity["required"].clone();
                        }
                        driven?;
                        let (report, seats) = desktop.finish()?;
                        seats.publish(dir, &mut artifacts, &mut self.identity)?;
                        self.artifacts = artifacts;
                        report
                    }
                }
            } else {
                use presentation::Output;
                let output = match *mode {
                    "check-texture" => Output::Texture {
                        game: &mut game,
                        saved: &saved,
                        seats: &seats,
                        screens,
                    },
                    "check-window" => Output::CheckWindow,
                    "window" => Output::Window(&mut game, &seats),
                    _ => unreachable!(),
                };
                let report = presentation::show(
                    output,
                    &mut art,
                    budgets,
                    generation,
                    &mut frames,
                    dir,
                    &mut self.artifacts,
                );
                if frames.iter().any(|f| f.used_standard) {
                    self.identity["required"][1] = json!("standard_mesh");
                }
                let report = report?;
                self.identity["effective"] = self.identity["required"].clone();
                report
            };
            drop(frames);
            self.graphics = Some(graphics);
        }
        self.result = game.confirmed_result().cloned();
        self.confirmed_inputs_sha256 = game
            .confirmed_inputs_sha256()
            .map(|bytes| files::hex(&bytes));
        if let Some(rec) = recording {
            rec.finish(self, &game, &samples, dir)?;
        }
        // A draw can outlive the ROM slot. The Game keeps its model directory
        // charged until the last use, including recording finalization.
        drop(game);
        if let Some(graphics) = &mut self.graphics {
            graphics["unloaded"] = presentation::usage(budgets);
        }
        if let Some(wanted) = wanted
            && self.result != wanted
        {
            let tick = self
                .result
                .iter()
                .chain(&wanted)
                .map(|r| r.tick)
                .min()
                .expect("different results include at least one finish");
            if note_difference(&mut self.first_difference, tick, || {
                json!({
                    "expected": wanted.as_ref().filter(|r| r.tick == tick),
                    "actual": self.result.as_ref().filter(|r| r.tick == tick)
                })
            }) {
                return Err(Failure::new(1, "mismatch", "result_mismatch", "result")
                    .phase("complete")
                    .at(tick));
            }
        }
        if let Some(diff) = &self.first_difference {
            let (reason, field) = if diff.get("audio").is_some() {
                ("audio_mismatch", "audio")
            } else if diff.get("view").is_some() {
                ("pixel_mismatch", "frames")
            } else {
                ("trace_mismatch", "recording")
            };
            return Err(Failure::new(1, "mismatch", reason, field)
                .phase("complete")
                .at(diff["tick"].as_i64().unwrap() as Frame));
        }
        Ok(())
    }

    fn branch(&mut self, args: &[&str], dir: &std::path::Path, budgets: &'a Budgets) -> Result<()> {
        let ["branch", path, words @ ..] = args else {
            return Err(usage("Start with branch and a ROM file name."));
        };
        let mut options = Options::new(words);
        let base = options.required("--replay")?;
        let track = options.required("--replace")?;
        options.finish()?;
        let bytes = std::sync::Arc::new(files::bytes(base, "replay", launch::RECORDING_BYTES)?);
        let mut verify = Run::fresh(self.paired, self.limits.clone());
        verify.pending = Some(Pending::Replay(std::sync::Arc::clone(&bytes)));
        if let Err(error) = verify.execute(&["run", path, "--replay", base], dir, budgets) {
            *self = verify;
            return Err(error);
        }
        let slots = verify.identity["slots"]
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .ok_or_else(|| Failure::host("session_failed", "identity"))?;
        let source_rom = verify.identity["rom_sha256"]
            .as_str()
            .ok_or_else(|| Failure::host("hash_failed", "rom"))?
            .to_owned();
        drop(verify);
        let (recording, report) = replay::prepare_branch(bytes, track, slots, source_rom)?;
        self.branch = Some(report);
        self.pending = Some(Pending::Recording(Box::new(recording)));
        self.execute(&["run", path], dir, budgets)
    }

    fn draw_receipt(
        &mut self,
        budgets: &'a Budgets,
        game: &mut Game,
        seats: &[Option<u8>],
        screen: Screen,
    ) -> Result<()> {
        let (views, charge) = game.record_at(seats, screen, budgets)?;
        self.limits["draw_work"] = json!(views.iter().map(|v| v.work_units).collect::<Vec<_>>());
        self.views = Some(views);
        self.view_charge = Some(charge);
        Ok(())
    }

    fn drive(
        &mut self,
        game: &mut Game,
        ticks: u16,
        history: &mut InputSession<Checkpoint>,
        mut feed: Feed<'_, '_>,
        mut render: Option<Render<'_, '_>>,
        mut sound: Option<&mut audio::Output<'_>>,
    ) -> Result<()> {
        let origin = Instant::now();
        let paused = std::cell::Cell::new(Duration::ZERO);
        let elapsed = || origin.elapsed().saturating_sub(paused.get());
        let limit_per_run = work_limit(ticks);
        let playback = matches!(render, Some(Render::Playback(..)));
        // Probe records the current state. Texture, smoke, playback and
        // requested captures can ask for an earlier corrected picture.
        if self.pictures.is_none() && matches!(render, None | Some(Render::Probe(_))) {
            game.set_checkpoint_policy(CheckpointPolicy::RollbackOnly);
        }
        let mut saved = replay::Boundaries::default();
        let timeout = timed_run_timeout(ticks);
        self.limits["timeout_seconds"] = json!(timeout.as_secs());
        let mut updates = 0;
        let mut stalled = 0;
        let fail = |reason, frame| {
            let failure = Failure::host(reason, "game").phase("update").at(frame);
            if reason == "watchdog" {
                failure.detail(format!(
                    "Total drive time {:.3} s reached the {} s limit for the whole run.",
                    elapsed().as_secs_f64(),
                    timeout.as_secs(),
                ))
            } else {
                failure
            }
        };
        while self.forward < i32::from(ticks) {
            let due = match &mut feed {
                #[cfg(windows)]
                Feed::Desktop(desktop, _, slots) => {
                    if self.paired && pipe_bytes(&std::io::stdin()).is_none() {
                        return Err(Failure::host("window_closed", "window"));
                    }
                    let due = desktop.pump(game, slots)?;
                    paused.set(desktop.paused_for());
                    due
                }
                Feed::Script { paced: true, .. } => Some(elapsed()),
                Feed::Script { paced: false, .. } => Some(Duration::MAX),
            };
            if elapsed() >= timeout {
                return Err(fail("watchdog", self.forward));
            }
            let Some(due) = due else { continue };
            let first = self.last_confirmed.map_or(0, |tick| tick + 1);
            let before = self.work.stalls;
            let mut limit = None;
            // Stop at the first confirmation before its history can be recycled.
            let smoke = matches!(render, Some(Render::Smoke(..)));
            let keep_history = smoke || playback || self.pictures.is_some();
            let left = ticks - self.forward as u16;
            let dispatch = game.dispatch_audio(
                due,
                if smoke || self.boundaries.is_some() || self.pictures.is_some() {
                    1
                } else if render.is_some() && left > 1 {
                    left - 1
                } else {
                    left
                }
                .min(8),
                |frame| {
                    let mut abort = |reason: &'static str| {
                        limit = Some(reason);
                        Err(GgrsError::InvalidRequest {
                            info: reason.into(),
                        })
                    };
                    if elapsed() >= timeout {
                        return abort("watchdog");
                    }
                    if self.attempts == limit_per_run {
                        return abort("attempt_limit");
                    }
                    self.attempts += 1;
                    let batch = match &mut feed {
                        Feed::Script {
                            samples,
                            slots,
                            source,
                            ..
                        } => {
                            let i = frame as usize * *slots;
                            match &mut self.sender {
                                Some(sender) => sender.step(
                                    history,
                                    frame,
                                    self.attempts - 1,
                                    source,
                                    samples,
                                    *slots,
                                )?,
                                None => history.step(frame, source, &samples[i..i + *slots])?,
                            }
                        }
                        #[cfg(windows)]
                        Feed::Desktop(desktop, source, _) => {
                            history.step(frame, source, desktop.seats().row(frame)?)?
                        }
                    };
                    if keep_history {
                        saved.remember(first, &batch.0);
                    } else if let Some(Render::Texture(probe)) = &mut render {
                        // The last advance saves the penultimate image even
                        // when that tick was confirmed in an earlier dispatch.
                        probe.remember((i32::from(ticks) - 2).max(0), &batch.0);
                    }
                    updates += batch
                        .0
                        .iter()
                        .filter(|r| matches!(r, GgrsRequest::AdvanceFrame { .. }))
                        .count();
                    if updates > limit_per_run as usize {
                        return abort("update_limit");
                    }
                    Ok(batch)
                },
                |_| {},
                |tick| {
                    if let Some(output) = sound.as_mut() {
                        output.tick(tick)
                    }
                },
            );
            // A failed resimulation leaves the VM cursor behind completed forward work.
            self.forward = self.forward.max(game.frame());
            self.last_confirmed = game.last_confirmed();
            self.work = game.work();
            if let Some(reason) = limit {
                return Err(fail(reason, self.forward));
            }
            let ran = dispatch.map_err(|e| Failure::from(e).phase("update").at(game.frame()))?;
            if let Some(capture) = &mut self.pictures {
                capture.drain(game, &saved)?;
            }
            if let Some(rows) = &mut self.boundaries
                && rows.len() < self.attempts as usize
            {
                rows.push((self.forward, self.last_confirmed));
            }
            // Read only fully corrected images, including a confirmation-only
            // step. A subsequent dispatch can recycle these GGRS cells.
            if let Some(Render::Smoke(slots, budgets)) = &render
                && self.last_confirmed.is_some()
            {
                // Reuse the same confirmed image for every couch. Drop each
                // recording before drawing the next display.
                self.limits["draw_groups"] = json!([]);
                let groups = self.limits["draw_groups"].as_array_mut().unwrap();
                for group in slots.chunks(input::GAMEPADS) {
                    let draw = saved.record(game, 0, group, Screen::HEADLESS, budgets);
                    groups.push(json!({
                        "slots": group,
                        "views": draw.as_ref().ok().map(|(views, _)| views.len()),
                    }));
                    drop(draw.map_err(|e| e.at(0))?);
                }
                self.limits["draw_tick"] = json!(0);
                render = None;
            }
            if let Some(Render::Playback(desktop, slots)) = &mut render {
                for tick in first..=self.last_confirmed.unwrap_or(-1) {
                    let last = tick + 1 == i32::from(ticks);
                    desktop.present(game, &saved, slots, tick, last)?;
                    // A correction can queue the first 18 blocks before the
                    // first picture. Start from the picture clock instead.
                    // 50 ms covers the measured 40 ms surface startup hitch.
                    if tick == i32::from(TICK_HZ / 20)
                        && let Some(output) = &sound
                    {
                        output.start_playback();
                    }
                }
            }
            if ran > 0 {
                stalled = 0;
                if self.forward == i32::from(ticks) - 1
                    && let Some(Render::Probe(record)) = &mut render
                {
                    record(game)?;
                }
            }
            stalled += self.work.stalls - before;
            if stalled >= MAX_STALLS {
                return Err(fail("stall_limit", self.forward));
            }
            // Desktop already waits in the event pump, which must stay responsive
            // to input and pipe closure. Stalls and overdue frames need no timer.
            if ran == 0 && matches!(feed, Feed::Script { paced: true, .. }) {
                let wait = tick_wait(self.forward, elapsed());
                if !wait.is_zero() {
                    std::thread::sleep(wait);
                }
            }
        }
        if self.last_confirmed != Some(i32::from(ticks) - 1) {
            return Err(fail(
                "unconfirmed",
                self.last_confirmed.map_or(0, |t| t + 1),
            ));
        }
        // The last pump can dispatch a whole burst after creating the window.
        // Paint that final boundary even for a one-tick play or a late resize.
        #[cfg(windows)]
        if let Feed::Desktop(desktop, _, slots) = &mut feed {
            desktop.pump(game, slots)?;
        }
        Ok(())
    }
}

fn tick_wait(frame: Frame, elapsed: Duration) -> Duration {
    Duration::from_nanos(tick_deadline_ns(frame as u32)).saturating_sub(elapsed)
}

#[test]
fn wait_only_for_future_work() {
    let ns = Duration::from_nanos;
    assert_eq!(tick_wait(0, ns(8_333_333)), ns(1));
    assert_eq!(tick_wait(0, ns(8_333_334)), Duration::ZERO);
    let late = Duration::from_millis(25);
    assert_eq!(tick_wait(1, late), Duration::ZERO);
    assert_eq!(tick_wait(2, late), Duration::ZERO);
    assert_eq!(tick_wait(3, late), ns(8_333_334));
}

// Split once at option boundaries, before removing anything. A missing value
// cannot take the next flag or a stray word from another option. Only names
// supplied by the caller below are safe to include in diagnostics.
struct Options<'a>(Vec<&'a [&'a str]>);

fn usage(message: impl Into<String>) -> Failure {
    Failure::input("usage", "arguments").detail(message.into())
}

impl<'a> Options<'a> {
    fn new(words: &'a [&'a str]) -> Self {
        Self(words.chunk_by(|_, word| !word.starts_with("--")).collect())
    }

    fn take(&mut self, key: &'static str) -> Result<Option<&'a [&'a str]>> {
        let Some(i) = self.0.iter().position(|group| group[0] == key) else {
            return Ok(None);
        };
        let group = self.0.swap_remove(i);
        if self.0.iter().any(|other| other[0] == key) {
            return Err(usage(format!("Supply {key} only once.")));
        }
        Ok(Some(&group[1..]))
    }

    fn flag(&mut self, key: &'static str) -> Result<bool> {
        match self.take(key)? {
            None => Ok(false),
            Some([]) => Ok(true),
            _ => Err(usage(format!("{key} takes no value."))),
        }
    }

    fn value(&mut self, key: &'static str) -> Result<Option<&'a str>> {
        match self.take(key)? {
            None => Ok(None),
            Some([value]) => Ok(Some(*value)),
            _ => Err(usage(format!("Supply one value after {key}."))),
        }
    }

    fn required(&mut self, key: &'static str) -> Result<&'a str> {
        self.value(key)?
            .ok_or_else(|| usage(format!("Supply {key} and its value.")))
    }

    fn pair(&mut self, a: &'static str, b: &'static str) -> Result<Option<(&'a str, &'a str)>> {
        match (self.value(a)?, self.value(b)?) {
            (Some(x), Some(y)) => Ok(Some((x, y))),
            (None, None) => Ok(None),
            _ => Err(usage(format!("Use {a} and {b} together."))),
        }
    }

    fn finish(&self) -> Result<()> {
        if !self.0.is_empty() {
            return Err(usage("Unexpected argument or option for this command."));
        }
        Ok(())
    }
}

fn command(args: &[std::ffi::OsString]) -> Result<()> {
    // A LAN address list can be longer than a filename. Files enforce
    // launch::leaf at the point of use, and peer lists follow the roster.
    let args = args
        .iter()
        .map(|a| a.to_str().ok_or_else(|| usage("Use UTF-8 arguments.")))
        .collect::<Result<Vec<_>>>()?;
    let [args @ .., _output @ ("--out" | launch::DEVKIT_OUT), name] = args.as_slice() else {
        return Err(usage("End the command with --out NEW_DIR."));
    };
    #[cfg(windows)]
    if *_output == launch::DEVKIT_OUT {
        use std::io::Read;
        let mut ready = [0];
        if std::io::stdin().read_exact(&mut ready).is_err() || ready != [1] {
            return Err(Failure::input("usage", "arguments"));
        }
    }
    // Bound the requested combination before creating an output directory.
    // A fully scripted command through --paced takes 11 words before --out.
    let limit = match args {
        ["run", ..] => {
            let input = if args.contains(&"--frames") {
                17
            } else if args.contains(&"--record") {
                15
            } else {
                13
            };
            let audio = if args.contains(&"--audio") {
                2
            } else {
                usize::from(args.contains(&"--listen") || args.contains(&"--mute"))
            };
            let clip = 2 * usize::from(args.contains(&"--clip"))
                + 2 * usize::from(args.contains(&"--ffmpeg"));
            input + audio + clip + usize::from(args.contains(&"--check-draw"))
        }
        ["draw" | "check-texture", ..] => 16,
        ["peer", ..] => {
            15 + 2 * usize::from(args.contains(&"--local-slots") || args.contains(&"--owners"))
                + 2 * usize::from(
                    args.contains(&"--advertise")
                        || args.contains(&"--lan-join") && args.contains(&"--lan-host"),
                )
                + usize::from(args.contains(&"--mute"))
        }
        ["window", ..] => {
            13 + 2 * usize::from(args.contains(&"--expect"))
                + usize::from(args.contains(&"--mute"))
                + 2 * usize::from(args.contains(&"--local-slots") || args.contains(&"--spectator"))
        }
        _ => 13,
    };
    if args.len() > limit || args.contains(&"--out") || args.contains(&launch::DEVKIT_OUT) {
        return Err(usage("Use each option once and end with --out NEW_DIR."));
    }
    let started = Instant::now();
    let dir = files::create_output(name)?;
    let budgets = Budgets::console();
    let mut run = Run::fresh(
        *_output == launch::DEVKIT_OUT,
        json!({"ticks": LIVE_TICKS,
            "vm_heap_bytes": Game::HEAP_BYTES, "base_work": Game::BASE_WORK,
            "startup_work": Game::STARTUP_WORK,
            "work_per_update": Game::UPDATE_WORK, "work_per_view": Game::DRAW_WORK,
            "call_timeout_seconds": Game::WATCHDOG.as_secs(), "gpu_wait_seconds": surface::GPU_WAIT.as_secs(),
            "rom_bytes": MAX_PACKAGED_BYTES, "compiler_input_bytes": Game::COMPILER_INPUT,
            "compiler_process_bytes": Game::COMPILER_BYTES, "compiler_cpu_seconds": Game::COMPILER_SECONDS,
            "compiler_timeout_seconds": Game::COMPILER_TIMEOUT.as_secs(), "compiler_reply_bytes": Game::COMPILER_REPLY,
            "json_bytes_each": input::JSON_LIMIT, "session_bytes_with_saves": launch::SESSION_LIMIT, "report_bytes": files::REPORT_LIMIT, "timeout_seconds": TIMEOUT.as_secs()}),
    );
    let mut result = if *_output == launch::DEVKIT_OUT && args == ["open", "game.axrom"] {
        // Only System selects a session and starts Game. Closing it is not a game result.
        run.identity = json!({"application":"Console"});
        if desktop::open(desktop::Start::Preview("game.axrom".into())) == ExitCode::SUCCESS {
            Ok(())
        } else {
            Err(Failure::host("desktop_failed", "Console"))
        }
    } else {
        run.execute(args, dir, &budgets)
    };
    if let Err(failure) = &mut result
        && let Some((line, cause)) = failure.game_diagnostic(&run.diagnostics)
    {
        failure.game_line = line;
        failure.detail.get_or_insert(cause);
    }
    if let Some(load) = run.diagnostics.load_usage() {
        run.limits["load"] = json!(load);
    }
    if let Some(costs) = run.diagnostics.draw_usage() {
        run.limits["draw_breakdown"] = json!(costs);
    }
    let (work, scratch) = run.diagnostics.update_peaks();
    if work != 0 {
        run.limits["peak_update_work"] = json!(work);
        run.limits["query_scratch"] = json!({"peak":scratch,"budget":Game::QUERY_BYTES});
    }
    if let Some(bytes) = run.diagnostics.update_luau_peak() {
        run.limits["peak_update_luau_bytes"] = json!(bytes);
    }
    if let Some(clip) = run.clip.as_mut().and_then(Value::as_object_mut) {
        let elapsed = started.elapsed().as_secs_f64();
        clip.insert(
            "elapsed_seconds".into(),
            json!((elapsed * 1_000_000.0).round() / 1_000_000.0),
        );
    }
    let partial = result.as_ref().is_err_and(|e| e.exit != 1);
    if partial {
        run.result = None;
    }
    let mut report = json!({
        "version": 1, "partial": partial, "artifacts": [],
    });
    let status = match &result {
        Ok(()) => {
            json!({"exit": 0, "status": "ok", "phase": "complete", "reason": null, "field": null, "failed_tick": null})
        }
        Err(failure) => json!(failure),
    };
    for fields in [json!(run), status] {
        report
            .as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
    }
    files::publish(dir, &serde_json::to_vec(&report).unwrap())
        .map_err(|e| Failure::host("publish_failed", "out").detail(e.to_string()))?;
    result
}

const VIEW_ARGS: &str = " ROM --session FILE --ticks N INPUT [--paced] [--spectator | --local-slots LIST] [--size WxH] [--fit] --out NEW_DIR";
const VIEW_HELP: &str = "INPUT is --neutral or --input-schema FILE --inputs FILE.
Preview the first four seats by default. Use --local-slots 1,3 to select seats. Supply all players' inputs.
Try --size 1001x607. Use --fit for fractional scaling instead of the default integer fit.
Draw edge markers before ax.canvas and fitted labels after it.
Use ax.canvas(w,h, \"uniform\") for equal HUD scales across local views.";

const USAGE: launch::Usage = launch::Usage {
    header: "usage: ax-console [FILE.axrom | COMMAND]
  No arguments or FILE.axrom    Open the launcher (offline play on Windows)
  -h, --help                    Show this help or use COMMAND --help
  --version                     Show runtime and executable SHA-256",
    commands: &[
        ("run", &[
            " ROM --session FILE --ticks N INPUT [--paced] [--expect FILE] [--record PLAN] [--check-draw | --frames FILE] [AUDIO] --out NEW_DIR",
            " ROM --replay FILE.axr [--paced] [--inspect AT --watch NAME] [--check-draw | --frames FILE] [AUDIO] --out NEW_DIR",
            " ROM --replay FILE.axr --clip PLAN --ffmpeg EXE [--audio START..END | --audio PLAN.toml] --out NEW_DIR",
        ], "INPUT is --neutral or --input-schema FILE --inputs FILE. Recording needs scripted inputs.
Use --check-draw to check the first confirmed screen without a GPU, or --frames FILE for Vulkan pictures.
--clip exports confirmed ticks as MP4 using the absolute --ffmpeg executable and existing mix.wav when --audio matches the clip interval.
AT is initial or confirmed:T.
AUDIO is --audio START..END, --audio PLAN.toml, --mute or --listen with paced playback.
For --replay, add --paced to export media on the recorded clock of a paced run."),
        ("draw", &[VIEW_ARGS], VIEW_HELP),
        ("window", &[
            " ROM --session FILE --ticks N INPUT [--paced] [--mute] --out NEW_DIR",
            " ROM --replay FILE.axr [--spectator | --local-slots LIST] [--mute] --out NEW_DIR",
            " ROM --session FILE --ticks N SCRIPT --record PLAN [--paced] [--expect FILE] [--spectator | --local-slots LIST] [--mute] --out NEW_DIR",
        ], "INPUT is --neutral, SCRIPT or --split-kbm on Windows. SCRIPT is --input-schema FILE --inputs FILE.
Use --split-kbm without --paced. F6 pauses live play (Ctrl+F6 if bound).
F10 toggles canvas scaling and F11 toggles fullscreen."),
        ("check-window", &[" ROM --session FILE --ticks N INPUT [--paced] --out NEW_DIR"],
         "INPUT is --neutral or --input-schema FILE --inputs FILE."),
        ("check-texture", &[VIEW_ARGS], VIEW_HELP),
        ("peer", &[
            " ROM --session FILE --ticks N SCRIPT LINK [SEATS] [--paced | --late T] [--no-draw | --check-slow | --check-texture | --window [--mute]] --out NEW_DIR",
            " ROM --session FILE --live [--ticks N] LINK [SEATS] [--mute] --out NEW_DIR",
            " --receive ROM_SHA256 --owner N --ticks N SCRIPT [--paced | --late T] --out NEW_DIR",
            " --receive ROM_SHA256 --owner N --live [--ticks N] [--mute] --out NEW_DIR",
        ],
         "Requires a trusted parent. SCRIPT is --input-schema FILE --inputs FILE.
LINK is --bind PORT for loopback. On a private LAN use --lan-join HOST_IP,...
for lower owners and --lan-host LOCAL_IP:PORT,GUEST_IP,... for higher owners.
List private IPv4 addresses in owner order. With two Consoles either may host.
To send the game, replace LINK and SEATS with --share LOCAL_IP --owners LIST.
Default to private IPv4. Add --advertise IP:PORT or [IPV6]:PORT to use one
reachable TCP port for all traffic. Use a specific local IP on the host.
Forward the length-prefixed invite from host stdout to each guest's stdin by
private pipe. Never log it. Guests use --receive with the expected ROM digest
and --owner with their assigned nonzero Console number. No guest ROM is needed.
SEATS is --local-slots LIST or --owners LIST. Supply local seats in ascending order.
For three or more Consoles use the same list everywhere, e.g. --owners 0,0,1,2.
On Windows, --window shows a recording. Use --live instead of SCRIPT for local
controls at 120 ticks/s. In invited rooms press F8 when ready. Esc leaves the match."),
        ("branch", &[
            " ROM --replay FILE.axr --replace TRACK.json --out NEW_DIR",
        ], "Verify BASE.axr through the run --replay path, keep the parent file unchanged
and write a fresh straight local recording with one seat replaced from a fork tick.
TRACK.json is version 1 with slot, from, held and optional changes and axes.
The report branch object labels the authored pass and records both digests."),
    ],
    guide: "
Keep COMMAND and ROM first and --out NEW_DIR last. Other options can go in any order.
INPUT is --neutral or SCRIPT. SCRIPT is --input-schema FILE --inputs FILE.
With --replay or --record, window plays confirmed motion and sound at 120 ticks/s.
It closes at the end. Esc stops early. F9 toggles sound. --record also saves run.axr.
With only SCRIPT or --neutral, window shows the final state until you close it.
--paced spaces the updates. Use window --split-kbm [--mute] on Windows for live play.
AUDIO is --audio START..END or --audio PLAN.toml for mix.wav and cues.tsv,
--mute for silent play or --listen for paced playback on the default device.
Try --audio 0..15 for the first 15 ticks. A numeric range takes precedence
over a file of the same name. Audio capture never opens a device.
See limits.audio.max_capture_ticks in report.json for this run's audio capacity.
For a soundtrack and a checked rematch, try ax-devkit copy cue band,
then ax-devkit test band --scenario encore. Open case-0/mix.wav.
Recording requires SCRIPT. AT is initial or confirmed:T (zero-based tick).
--watch uses a recorded name (e.g. score.2). An unknown name lists the choices.
To add one, update replay.watches and checks in tests.json and record again.
Use the original Console executable and ROM for --replay.
--check-draw checks the first confirmed screen without a GPU. --frames selects offscreen Vulkan frames.
--clip encodes a confirmed tick interval as MP4 from raw RGBA readback using the selected --ffmpeg executable.
--clip needs --replay, a matching explicit audio interval or video-only silence, and runs offline without --paced.
branch keeps every other seat sample and every sample before the fork bit for bit.
Its TRACK.json uses [tick,mask] changes after from and [tick,action,value] axes at or after from.
Base watches are kept. The new plan has no inherited schedule, checks or properties.
draw and check-texture --local-slots 1,3 preview this screen. Supply every player's inputs.
peer --local-slots 1,3 sends only seats 1 and 3. Supply those two inputs per tick, in order.
draw uses a 1920x1080 target by default without a GPU. Use --size WxH for a different size.
check-texture --size checks final display pixels at that size. --fit allows fractional canvas scaling.
Peer requires a private invite or a provisioned loopback or LAN session.",
};

#[cfg(windows)]
fn pipe_bytes(pipe: &impl std::os::windows::io::AsRawHandle) -> Option<u32> {
    use std::ptr::null_mut;
    use windows_sys::Win32::System::Pipes::PeekNamedPipe;
    let mut bytes = 0;
    // SAFETY: live borrowed handle, no data read; a closed writer cancels the operation.
    (unsafe {
        PeekNamedPipe(
            pipe.as_raw_handle(),
            null_mut(),
            0,
            null_mut(),
            &mut bytes,
            null_mut(),
        )
    } != 0)
        .then_some(bytes)
}

#[cfg(windows)]
const JOIN_PLAYER: &str = "--join-player";

fn main() -> ExitCode {
    ax_core::game::init_compiler();
    // Keep one argument past the longest command so trailing input fails.
    let args: Vec<_> = env::args_os().skip(1).take(23).collect();
    #[cfg(windows)]
    if args == [JOIN_PLAYER] {
        return desktop::open(desktop::Start::Join);
    }
    if let Some(path) = launcher::route(&args) {
        return desktop::open(desktop::Start::Standalone(path));
    }
    let result = if let Some(info) = launch::cli_info(&args, USAGE) {
        info.map_err(|_| {
            if args[0] == "--version" {
                Failure::host("info_failed", "console")
            } else {
                Failure::host("write_failed", "stdout")
            }
        })
    } else {
        #[cfg(windows)]
        launch::attach_cli(false);
        command(&args)
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            let mut err = std::io::stderr().lock();
            let _ = writeln!(
                err,
                "Nethercore AX Console: {}: {} ({})",
                e.status, e.reason, e.field
            );
            if let Some(detail) = e.detail
                && (matches!(
                    e.reason,
                    "usage"
                        | "shader_admission"
                        | "shader_workspace"
                        | "publish_failed"
                        | "adapter"
                        | "software_adapter"
                        | "device"
                        | "too_large"
                        | "gpu_wait"
                        | "device_error"
                        | "audio_memory"
                        | "tracker_decode"
                        | "invalid_capture"
                        | "invalid_tool"
                        | "tool_unavailable"
                        | "encoder_failed"
                        | "encoder_timeout"
                        | "invalid_roster"
                        | "local_capacity"
                        | "unsafe_path"
                ) || launch::replay_diagnostic(e.reason)
                    || (e.reason == "watchdog"
                        || e.reason == "memory_budget" && e.phase == "load"
                        || e.reason == "work_budget" && matches!(e.phase, "load" | "init"))
                        && matches!(args.as_slice(), [.., flag, _] if flag == "--out")
                    || e.reason == "work_budget" && matches!(e.phase, "draw" | "update"))
            {
                let _ = writeln!(err, "{detail}");
            }
            match e.reason {
                "usage" => {
                    let _ = writeln!(err, "Run ax-console --help for syntax.");
                }
                "unsafe_path" if e.field == "out" => {
                    let _ = writeln!(
                        err,
                        "Give --out a new bare folder name in the current directory."
                    );
                }
                "unsafe_path" => {
                    let _ = writeln!(
                        err,
                        "Use a regular file with a bare file name in the current directory. Omit ./ and subfolders."
                    );
                }
                "tick_range" => {
                    let _ = writeln!(
                        err,
                        "Use --ticks 1-{SCRIPT_TICKS} for scripts or 1-{LIVE_TICKS} for live play at {TICK_HZ} Hz. For longer Windows play, open the ROM in the launcher."
                    );
                }
                _ => {}
            }
            ExitCode::from(e.exit)
        }
    }
}

#[test]
fn ax_compile_worker() {
    ax_core::game::init_test_compiler(compile_tests::probe);
}

#[cfg(test)]
fn pickup<'a>(slot: &mut CartridgeSlot<'a, ax_core::cartridge::Rom<'a>>) -> Game {
    ax_compile_worker();
    let build = ax_core::cartridge::export::build(std::path::Path::new("examples/pickup")).unwrap();
    let context = ax_core::game::Context {
        version: 1,
        mode: "pickup-duel".into(),
        teams: vec![Some(1), Some(2)],
        seed: 2,
        params: [("spawn_distance".into(), 2)].into(),
    };
    slot.read_rom(build.bytes(), Some(&context)).unwrap();
    Game::from_rom(slot.installed().unwrap(), &context, Delivery::OfflineReplay).unwrap()
}

#[test]
fn draw_receipt_reserves_both_vectors() {
    let budgets = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&budgets);
    let mut game = pickup(&mut slot);
    let seats = [Some(1), Some(2)];
    // Pickup records five rectangles and two meshes per camera.
    let actual =
        size_of::<View>() + 5 * size_of::<[i32; 5]>() + 2 * size_of::<ax_core::game::MeshDraw>();
    let bytes = actual + View::RECORDING_BYTES;
    let pressure = budgets
        .reserve(Pool::Temporary, (32 << 20) - bytes)
        .unwrap();
    let one = budgets.reserve(Pool::Temporary, 1).unwrap();
    let mut run = Run::default();
    let result = run.draw_receipt(&budgets, &mut game, &seats, Screen::HEADLESS);
    println!("need={bytes}, available={}, result={result:?}", bytes - 1);
    assert_eq!(result.unwrap_err().reason, "recording_memory");
    // Leave one byte too little for the first camera. Even an invalid seat
    // must be rejected before entering Game with insufficient capacity.
    let first = budgets
        .reserve(Pool::Temporary, actual - size_of::<View>())
        .unwrap();
    let invalid = [Some(1), Some(3)];
    assert_eq!(
        run.draw_receipt(&budgets, &mut game, &invalid, Screen::HEADLESS)
            .unwrap_err()
            .reason,
        "recording_memory"
    );
    assert!(run.views.is_none());
    drop(first);
    drop(one);
    assert_eq!(
        run.draw_receipt(&budgets, &mut game, &invalid, Screen::HEADLESS)
            .unwrap_err()
            .reason,
        "session_failed"
    );
    run.draw_receipt(&budgets, &mut game, &seats, Screen::HEADLESS)
        .unwrap();
    drop(pressure);
    let views = run.views.as_ref().unwrap();
    let payload = recorded_bytes(views);
    assert_eq!(payload, seats.len() * actual);
    assert!(payload < bytes);
    let receipt = json!(run);
    assert_eq!(receipt["views"].as_array().unwrap().len(), 2);
    assert!(receipt["views"][0].get("meshes").is_none());
    assert!(receipt["views"][0].get("hud").is_none());
    assert_eq!(budgets.usage(Pool::Temporary).live, payload);
    drop(run);
    assert_eq!(budgets.usage(Pool::Temporary).live, 0);
    println!("receipt held {payload} bytes through serialization, released to zero");

    // The graphics path overlaps only one worst-case camera with the
    // completed camera. Reject the second one cleanly and retry at exact fit.
    let pressure = budgets
        .reserve(Pool::Temporary, (32 << 20) - bytes)
        .unwrap();
    let one = budgets.reserve(Pool::Temporary, 1).unwrap();
    let generation = presentation::Generation::default();
    let draw = |game: &mut Game| generation.draw(game, &seats, Screen::HEADLESS, &budgets);
    assert_eq!(draw(&mut game).err().unwrap().reason, "recording_memory");
    assert_eq!(budgets.remaining(Pool::Temporary), bytes - 1);
    drop(one);
    let frame = draw(&mut game).unwrap();
    drop(pressure);
    assert_eq!(frame.retained_bytes(), payload);
    assert_eq!(budgets.usage(Pool::Temporary).live, payload);
    drop(frame);
    assert_eq!(budgets.usage(Pool::Temporary).live, 0);
}

#[test]
fn unsynchronized_session_stops_without_advancing() {
    ax_compile_worker();
    use ax_core::{
        cartridge::{Layout, Manifest, Mode},
        game::Context,
        input::ActionSchema,
    };
    let manifest = Manifest {
        contract_version: 1,
        modes: &[Mode {
            id: "test",
            layouts: &[Layout {
                players: 2,
                team_sizes: &[],
            }],
        }],
        expected_match_duration: None,
    };
    let context = Context {
        version: 1,
        mode: "test".into(),
        teams: vec![None; 2],
        seed: 0,
        params: Default::default(),
    };
    let entry =
        "local function f() end; return {init=f,update=function() error('advanced') end,draw=f}";
    let mut game = Game::start(&manifest, context, entry, Delivery::OfflineReplay).unwrap();
    let schema = ActionSchema::new(&[]).unwrap();
    let mut history = InputSession::new(
        &[PlayerType::Local, PlayerType::Remote(1)],
        WINDOW,
        schema.clone(),
        LocalOnly,
    )
    .unwrap();
    let mut run = Run::default();
    let error = run
        .drive(
            &mut game,
            1,
            &mut history,
            Feed::Script {
                samples: &[Sample::default()],
                source: &schema,
                slots: 1,
                paced: false,
            },
            None,
            None,
        )
        .unwrap_err();
    assert_eq!(
        (error.exit, error.reason, error.failed_tick),
        (5, "stall_limit", Some(0))
    );
    assert_eq!((run.attempts, run.work.stalls), (32, 32));
    assert_eq!(
        (run.forward, run.last_confirmed, run.result),
        (0, None, None)
    );
}
