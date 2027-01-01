//! Retain one fault outside the checkpoint arena. Only paired developer
//! runs inspect the guest stack or its error string.
use super::{CStr, Fault, Game, Meter, Rc, State, Stop, arena::LoadHeap, ffi};
use crate::collision::game::Refusal;
use std::cell::{Cell, RefCell};

#[derive(Clone, Default, serde::Serialize)]
struct DrawWork {
    fixed: u32,
    luau: u32,
    model: u32,
    mesh: u32,
    rect: u32,
    light: u32,
    #[serde(skip_serializing_if = "is_zero")]
    shader: u32,
    binding: u32,
    project: u32,
    sprite: u32,
    text: u32,
    remaining: u32,
    complete: bool,
}

// Report only phases we reached. Setup can fail before the arena exists.
#[derive(Clone, Copy, Default, serde::Serialize)]
struct Load {
    setup_work: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    setup_required: Option<usize>,
    total_work: u32,
    remaining_work: u32,
    #[serde(flatten)]
    heap: Option<LoadHeap>,
    #[serde(flatten)]
    module: Option<Module>,
    #[serde(flatten)]
    init: Option<Init>,
}

impl Load {
    fn at(remaining_work: u32) -> Self {
        Self {
            total_work: Game::STARTUP_WORK - remaining_work,
            remaining_work,
            ..Self::default()
        }
    }

    fn advance(&mut self, meter: &Meter) -> u32 {
        let spent = self.remaining_work - meter.remaining();
        self.remaining_work = meter.remaining();
        self.total_work += spent;
        spent
    }
}

#[derive(Clone, Copy, serde::Serialize)]
struct Module {
    model_nodes: usize,
    module_work: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    luau_bytes: Option<usize>,
}

#[derive(Clone, Copy, serde::Serialize)]
struct Init {
    init_work: u32,
    init_heap_peak_bytes: usize,
}

#[derive(Default, PartialEq)]
enum Audience {
    #[default]
    Creator,
    Player,
    Limits,
}

#[derive(Clone, Copy)]
struct Site {
    line: u32,
    via_ax: bool,
}

#[derive(Default)]
struct Capture {
    audience: Audience,
    update_peaks: Cell<(u32, usize)>,
    update_luau_peak: Cell<Option<usize>>,
    draws: RefCell<Vec<DrawWork>>,
    load: Cell<Option<Load>>,
    work: Cell<Option<Charge>>,
    draw_fault: Cell<Option<String>>,
    draw_error: Cell<*const std::ffi::c_void>,
    site: Cell<Option<Site>>,
    memory: Cell<bool>,
    last: Cell<Option<(Option<u32>, String)>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum DrawCall {
    Camera,
    Model,
    SamplePose,
    Mesh,
    Rect,
    Light,
    Shader,
    Binding,
    Project,
    Sprite,
    Text,
    TextAdvance,
    TextSize,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}
enum Operation {
    Draw(DrawCall, i64),
    Query {
        requests: usize,
        targets: Option<usize>,
        refused: Option<Refusal>,
    },
}

struct Charge {
    operation: Operation,
    cost: u32,
    remaining: u32,
}

unsafe fn record(l: State, operation: Operation, cost: u32, remaining: u32) {
    if let Some(capture) = unsafe { ffi::lua_getthreaddata(l).cast::<Capture>().as_ref() } {
        if let Operation::Draw(name, _) = operation
            && cost <= remaining
            && let Some(view) = capture.draws.borrow_mut().last_mut()
        {
            let units = match name {
                DrawCall::Camera => &mut view.fixed,
                DrawCall::Model | DrawCall::SamplePose => &mut view.model,
                DrawCall::Mesh => &mut view.mesh,
                DrawCall::Rect => &mut view.rect,
                DrawCall::Light => &mut view.light,
                DrawCall::Shader => &mut view.shader,
                DrawCall::Binding => &mut view.binding,
                DrawCall::Project => &mut view.project,
                DrawCall::Sprite => &mut view.sprite,
                DrawCall::Text | DrawCall::TextAdvance | DrawCall::TextSize => &mut view.text,
            };
            *units += cost;
        }
        capture.work.set(Some(Charge {
            operation,
            cost,
            remaining,
        }));
    }
}

pub(super) unsafe fn draw_row(l: State, call: DrawCall, row: i64, cost: u32, remaining: u32) {
    unsafe { record(l, Operation::Draw(call, row), cost, remaining) }
}

pub(super) unsafe fn luau_bytes(l: State) -> usize {
    unsafe {
        1024 * ffi::lua_gc(l, ffi::LUA_GCCOUNT, 0) as usize
            + ffi::lua_gc(l, ffi::LUA_GCCOUNTB, 0) as usize
    }
}

// Build the same fixed string as luaL_error. Keep its identity only for this
// dispatch so a caught draw error cannot supply detail for a later fault.
unsafe fn raise_draw_error(l: State, message: &CStr) -> ! {
    unsafe {
        ffi::luaL_where(l, 1);
        ffi::lua_pushstring(l, message.as_ptr());
        ffi::lua_concat(l, 2);
        if let Some(capture) = ffi::lua_getthreaddata(l).cast::<Capture>().as_ref() {
            capture.draw_error.set(ffi::lua_topointer(l, -1));
            if capture.audience == Audience::Limits {
                location(l);
            }
        }
        ffi::lua_error(l)
    }
}

// Only the trusted wrapper supplies these image dimensions. Never echo a
// guest table or exception in a standalone Console diagnostic.
pub(super) unsafe fn source_fault(l: State) -> ! {
    unsafe {
        if let Some(capture) = ffi::lua_getthreaddata(l).cast::<Capture>().as_ref() {
            let top = ffi::lua_gettop(l);
            capture.draw_fault.set(Some(if top >= 3 {
                let size = |i| {
                    format!(
                        "{}x{}",
                        ffi::lua_tonumber(l, i),
                        ffi::lua_tonumber(l, i + 1)
                    )
                };
                let mut detail = format!(
                    "ax.mesh source needs {{x,y,width,height}} in whole pixels inside {}",
                    size(2)
                );
                if top > 3 {
                    detail.push_str(" for the selected maps. Image layers");
                    for i in (4..top).step_by(2) {
                        detail.push_str(&format!(" {}={}", (i - 2) / 2, size(i)));
                    }
                }
                detail
            } else {
                "ax.mesh source requires a single mapped primitive".into()
            }));
        }
        raise_draw_error(l, c"invalid mesh source")
    }
}

pub(super) unsafe fn light_limit(l: State, kind: &str, count: usize, limit: usize) -> ! {
    unsafe {
        if let Some(capture) = ffi::lua_getthreaddata(l).cast::<Capture>().as_ref() {
            capture.draw_fault.set(Some(format!(
                "ax.light: {kind} light {count} exceeds {limit} per view{}",
                if kind == "local" {
                    " (points and spots combined)"
                } else {
                    ""
                },
            )));
        }
        raise_draw_error(l, c"too many lights")
    }
}

// The trusted model wrapper reports the rejected control directly. Standalone
// Console must never surface an arbitrary guest exception as a diagnostic.
pub(super) unsafe fn model_fault(l: State, kind: &str) -> ! {
    unsafe {
        if let Some(capture) = ffi::lua_getthreaddata(l).cast::<Capture>().as_ref() {
            if capture.audience == Audience::Player {
                capture.draw_fault.set(Some(
                    match kind {
                        "clip" => "Check the animation clip used by this model.",
                        "visible" => "The model's visibility must be true or false.",
                        "skinned_nodes" => "This skin cannot override individual nodes.",
                        _ => "Check the material or image used by this mesh.",
                    }
                    .into(),
                ));
                raise_draw_error(l, c"invalid model binding")
            }
            let label = |index| {
                if kind == "material" && ffi::lua_type(l, index) == ffi::LUA_TNUMBER {
                    return ffi::lua_tonumber(l, index).to_string();
                }
                if ffi::lua_type(l, index) != ffi::LUA_TSTRING {
                    return "<non-string>".to_owned();
                }
                let mut len = 0;
                let p = ffi::lua_tolstring(l, index, &mut len);
                let bytes = std::slice::from_raw_parts(p.cast(), len.min(56));
                // A model label can reach the player. Never interpret it as a ratio.
                if bytes.contains(&b'/') || bytes.contains(&b'\\') {
                    return PATH_OMITTED.into();
                }
                single_line(&String::from_utf8_lossy(bytes), len > bytes.len())
            };
            let message = match kind {
                "saved_material" => format!(
                    "{} on '{}' needs the original record.material from a placement of this mesh.",
                    label(3),
                    label(2)
                ),
                "map" => {
                    // The role comes from the wrapper. Never echo guest strings
                    // or call a guest formatter for a malformed layer number.
                    let value = if ffi::lua_type(l, 4) == ffi::LUA_TNUMBER {
                        format!("{:?}", ffi::lua_tonumber(l, 4))
                    } else {
                        "<non-number>".into()
                    };
                    let value = value.strip_suffix(".0").unwrap_or(&value);
                    let layers = ffi::lua_tointeger(l, 5).min(65535);
                    let why = if ffi::lua_tointeger(l, 6) > 1 {
                        "Each part owns its image layers. Keep the imported finish or use a solid color.".into()
                    } else if layers == 0 {
                        "This mesh has no image layers. Use a solid color or import a textured mesh.".into()
                    } else {
                        format!(
                            "Select a whole image layer from 1 to {layers}. See images.layers in ax-devkit inspect rom."
                        )
                    };
                    format!(
                        "ax.mesh on '{}' received {}={value}. {why}",
                        label(2),
                        label(3)
                    )
                }
                "visible" => format!(
                    "ax.model expects a boolean 'visible' option on '{}'.",
                    label(2)
                ),
                "skinned_nodes" => format!(
                    "ax.model rejects 'nodes' on skin '{}'. Use visible=false to hide the body or ax.sample_pose to edit joints.",
                    label(2)
                ),
                _ => {
                    let reason = if ffi::lua_isnil(l, 4) != 0 {
                        "unknown"
                    } else if ffi::lua_tointeger(l, 4) == 0 {
                        "ambiguous"
                    } else if kind == "material" {
                        "two controls for"
                    } else {
                        "two clocks for"
                    };
                    let caller = match ffi::lua_tointeger(l, 5) {
                        1 => "ax.mesh",
                        2 => "ax.sample_pose",
                        _ => "ax.model",
                    };
                    let path = if kind == "clip" {
                        "clips.bindings"
                    } else {
                        "materials.names"
                    };
                    format!(
                        "{caller}: {reason} {kind} '{}' on '{}'. See {path} in ax-devkit inspect rom.",
                        label(3),
                        label(2)
                    )
                }
            };
            capture.draw_fault.set(Some(message));
        }
        raise_draw_error(l, c"invalid model binding")
    }
}

impl Charge {
    fn message(self) -> String {
        let Self {
            operation,
            cost,
            remaining,
        } = self;
        match operation {
            Operation::Draw(call, row) => {
                let max = Game::DRAW_WORK;
                let (call, list) = match call {
                    DrawCall::Camera => ("camera", "fog setting"),
                    DrawCall::Model => ("model", "model"),
                    DrawCall::SamplePose => ("sample_pose", "sample before mesh"),
                    DrawCall::Mesh => ("mesh", "mesh"),
                    DrawCall::Rect => ("rect", "rect"),
                    DrawCall::Light => ("light", "light"),
                    DrawCall::Shader => ("shader", "parameter"),
                    DrawCall::Binding => ("binding", "control"),
                    DrawCall::Project => ("project", "point"),
                    DrawCall::Sprite => ("sprite", "HUD quad"),
                    DrawCall::Text => ("text", "HUD quad"),
                    DrawCall::TextAdvance => ("text", "character"),
                    DrawCall::TextSize => ("text_size", "character"),
                };
                if remaining < cost {
                    format!(
                        "ax.{call}: {list} {row} needs {cost} work units, {remaining} of {max} left"
                    )
                } else {
                    format!(
                        "draw exhausted {max} work units after charging ax.{call} for {list} {row} ({cost} units)"
                    )
                }
            }
            Operation::Query {
                requests, targets, ..
            } => {
                let max = Game::UPDATE_WORK;
                let query = match targets {
                    Some(n) => format!("ax.query (requests {requests}, targets {n})"),
                    None => format!("ax.query header (requests {requests})"),
                };
                if remaining < cost {
                    format!("{query} needs at least {cost} work units, {remaining} of {max} left")
                } else {
                    format!(
                        "update exhausted {max} work units after {query} used {cost}, leaving {}",
                        remaining - cost
                    )
                }
            }
        }
    }
}

/// Host-owned sink shared with one Game, including its load and init phases.
#[derive(Clone, Default)]
pub struct Diagnostics(Rc<Capture>);

impl Diagnostics {
    /// Only report measurements from the host's work meter.
    pub fn limits_only() -> Self {
        Self(Rc::new(Capture {
            audience: Audience::Limits,
            ..Default::default()
        }))
    }

    /// For a shareable desktop report. Capture linked entry lines and AX
    /// explanations, never guest exceptions, names or project paths.
    pub fn player() -> Self {
        Self(Rc::new(Capture {
            audience: Audience::Player,
            ..Default::default()
        }))
    }

    pub(in crate::game) fn is_player(&self) -> bool {
        self.0.audience == Audience::Player
    }

    pub(in crate::game) fn invalid_source(&self, reason: &str) {
        let line = reason
            .split_once(':')
            .and_then(|(line, _)| line.parse::<u32>().ok())
            .filter(|&n| n != 0);
        self.0
            .last
            .set(Some((line, "Luau could not compile this entry.".into())));
    }

    pub(super) fn setup_refused(
        &self,
        available: u32,
        required: usize,
        catalog: usize,
        scene: usize,
    ) {
        let load = Load {
            setup_required: Some(required),
            ..Load::at(available)
        };
        self.0.load.set(Some(load));
        let detail = format!(
            "Load needs {required} setup units before Game code, including {catalog} for assets and {scene} for scene records. Generation used {}, leaving {available} of {} shared startup units.",
            load.total_work,
            Game::STARTUP_WORK
        );
        self.0.last.set(Some((None, detail)));
    }

    pub(super) fn setup(&self, meter: &Meter, setup_work: usize) {
        self.0.load.set(Some(Load {
            setup_work,
            ..Load::at(meter.remaining())
        }));
    }

    pub(super) unsafe fn loaded(
        &self,
        l: State,
        complete: bool,
        model_nodes: usize,
        meter: &Meter,
        heap: LoadHeap,
    ) {
        // Only a successful module load completed the collection.
        let luau_bytes = complete.then(|| unsafe { luau_bytes(l) });
        let mut load = self.0.load.get().expect("module follows setup");
        load.heap = Some(heap);
        load.module = Some(Module {
            model_nodes,
            module_work: load.advance(meter),
            luau_bytes,
        });
        self.0.load.set(Some(load));
    }

    pub(super) fn initialized(&self, meter: &Meter, heap: LoadHeap) {
        let mut load = self.0.load.get().expect("init follows module load");
        load.init = Some(Init {
            init_work: load.advance(meter),
            init_heap_peak_bytes: heap.heap_peak_bytes,
        });
        self.0.load.set(Some(load));
    }

    /// Startup work by phase and peak arena occupancy including transient blocks.
    pub fn load_usage(&self) -> Option<impl serde::Serialize> {
        self.0.load.get()
    }

    pub(super) fn begin_view(&self, index: usize, fixed: u32) {
        let mut draws = self.0.draws.borrow_mut();
        draws.truncate(index);
        draws.push(DrawWork {
            fixed,
            ..Default::default()
        });
    }

    pub(super) fn layout_mismatch(&self) {
        self.0.last.set(Some((
            None,
            "Use the same ax.view layout for all local views.".into(),
        )));
    }

    pub(super) fn finish_view(&self, remaining: u32, complete: bool) {
        let mut draws = self.0.draws.borrow_mut();
        let v = draws.last_mut().unwrap();
        v.remaining = remaining;
        v.complete = complete;
        let native = v.fixed
            + v.model
            + v.mesh
            + v.rect
            + v.light
            + v.shader
            + v.binding
            + v.project
            + v.sprite
            + v.text;
        v.luau = (Game::DRAW_WORK - remaining).saturating_sub(native);
    }

    /// Latest frame in submission order, including a refused view. The
    /// attempted row in a refusal is not charged when it does not fit.
    pub fn draw_usage(&self) -> Option<impl serde::Serialize> {
        let draws = self.0.draws.borrow();
        (!draws.is_empty()).then(|| draws.clone())
    }

    /// Includes allocation failures before the first Game instruction.
    pub(super) fn load_failure(&self, fault: &Fault, nodes: usize, heap: Option<LoadHeap>) {
        let mut load = self.0.load.get().expect("load follows setup");
        load.heap = heap;
        self.0.load.set(Some(load));
        let Fault::Guest("load", Some(Stop::Memory)) = fault else {
            return;
        };
        let mut detail = String::from("Game heap full during load.");
        if let Some(heap) = heap {
            if let Some(r) = heap.refusal {
                detail.push_str(&format!(
                    " Requested {} bytes with {} free.",
                    r.requested_bytes,
                    Game::HEAP_BYTES - r.used_bytes
                ));
            }
            detail.push_str(&format!(
                " Peak {} of {} bytes.",
                heap.heap_peak_bytes,
                Game::HEAP_BYTES
            ));
        }
        if nodes > 0 {
            detail.push_str(&format!(" The cartridge has {nodes} model nodes."));
        }
        self.0.last.set(Some((None, detail)));
    }

    // Called before the current phase is added to the receipt, including
    // when init cannot even reserve its one native unit.
    pub(super) fn work_stop(&self, phase: &str, line: Option<u32>, meter: &Meter) {
        let detail = match self.0.work.take() {
            Some(charge) => charge.message(),
            None if matches!(phase, "load" | "init") => {
                let load = self.0.load.get().expect("startup follows setup");
                let current = load.remaining_work - meter.remaining();
                let setup = load.setup_work;
                let previous = load.module.map_or(0, |m| m.module_work);
                let generation = load.total_work - setup as u32 - previous;
                let (stage, charges) = match phase {
                    "init" if current == 0 => {
                        ("init", format!("module {previous}, init needs 1 to start"))
                    }
                    "init" => ("init", format!("module {previous}, init {current}")),
                    _ => ("module", format!("module {current}")),
                };
                format!(
                    "Game {stage} stopped with {} of {} shared startup units left. Generation {generation}, setup {setup}, {charges}. Reduce the largest cost.",
                    meter.remaining(),
                    Game::STARTUP_WORK
                )
            }
            None if self.is_player() && line.is_some() => {
                "The script ran out of work units here.".into()
            }
            None => return self.0.last.set(None),
        };
        self.0.last.set(Some((line, detail)));
    }

    pub(crate) unsafe fn query(
        l: State,
        requests: usize,
        targets: Option<usize>,
        cost: u32,
        remaining: u32,
        refused: Option<Refusal>,
    ) {
        unsafe {
            record(
                l,
                Operation::Query {
                    requests,
                    targets,
                    refused,
                },
                cost,
                remaining,
            )
        }
    }

    /// Independent maxima of charged work and query scratch in any update,
    /// including repeated and failed updates. Never part of a Game snapshot.
    pub fn update_peaks(&self) -> (u32, usize) {
        self.0.update_peaks.get()
    }

    /// Largest post-collection Luau bytes after a completed update, including repeats.
    pub fn update_luau_peak(&self) -> Option<usize> {
        self.0.update_luau_peak.get()
    }

    pub(super) fn record_update_luau(&self, bytes: usize) {
        let peak = self.0.update_luau_peak.get();
        self.0
            .update_luau_peak
            .set(Some(peak.map_or(bytes, |peak| peak.max(bytes))));
    }

    /// One-based line in the linked Game chunk, when available, and a short cause.
    pub fn take(&self) -> Option<(Option<u32>, String)> {
        self.0.last.take()
    }

    pub(super) unsafe fn attach(&self, l: State) {
        // Vm retains the Rc until after lua_close, including across restores.
        unsafe { ffi::lua_setthreaddata(l, Rc::as_ptr(&self.0).cast_mut().cast()) }
    }

    pub(super) fn take_memory(&self) -> bool {
        self.0.memory.take()
    }

    pub(super) unsafe fn finish(
        &self,
        l: State,
        failed: bool,
        stop: Option<Stop>,
        phase: &str,
        meter: &Meter,
        deadline: std::time::Instant,
    ) {
        if phase == "update" {
            let (work, bytes) = self.update_peaks();
            self.0.update_peaks.set((
                work.max(Game::UPDATE_WORK - meter.remaining()),
                bytes.max(meter.query_used()),
            ));
        }
        let error = self.0.draw_error.take();
        let draw_fault = self.0.draw_fault.take().filter(|_| {
            failed
                && stop.is_none()
                && !error.is_null()
                && unsafe { ffi::lua_topointer(l, -1) == error }
        });
        let site = self.0.site.take();
        let line = site
            .map(|s| s.line)
            .filter(|_| self.0.audience != Audience::Limits || draw_fault.is_some());
        if stop == Some(Stop::Work) {
            return self.work_stop(phase, line, meter);
        }
        let work = self.0.work.take();
        if stop == Some(Stop::HostTimeout) {
            // Host timing only. Never blame a line sampled during a slow call.
            let elapsed = Game::WATCHDOG + deadline.elapsed();
            self.0.last.set(Some((
                None,
                format!(
                    "Game {phase} took {:.3} s (callback limit {} s).",
                    elapsed.as_secs_f64(),
                    Game::WATCHDOG.as_secs(),
                ),
            )));
            return;
        }
        self.0.last.set(None);
        if self.is_player() && stop == Some(Stop::Memory) && line.is_some() {
            self.0
                .last
                .set(Some((line, "Luau could not allocate more memory.".into())));
        }
        if failed && stop.is_none() {
            let mut message = if let Some(message) = draw_fault {
                message
            } else if self.0.audience == Audience::Limits {
                String::new()
            } else if self.is_player() {
                if site.is_some_and(|s| s.via_ax) {
                    "An AX call failed. Check its arguments and timing.".into()
                } else if unsafe { ffi::lua_type(l, -1) } == ffi::LUA_TSTRING {
                    "The game raised an unhandled Luau error.".into()
                } else {
                    "The game raised an error without a text message.".into()
                }
            } else {
                // Inspect only a raw string. No tostring, metamethod or guest code.
                unsafe {
                    if ffi::lua_type(l, -1) == ffi::LUA_TSTRING {
                        let mut len = 0;
                        let p = ffi::lua_tolstring(l, -1, &mut len);
                        let bytes = std::slice::from_raw_parts(p.cast(), len.min(512));
                        cause(bytes, bytes.len() < len)
                    } else {
                        "non-string Game error".into()
                    }
                }
            };
            // A refusal is recoverable. Only describe the latest query if a
            // guest error followed it in the same call, never a later retry.
            if let Some(Operation::Query {
                requests,
                targets,
                refused: Some(refusal),
            }) = work.map(|charge| charge.operation)
            {
                let note = match refusal {
                    Refusal::Scratch(bytes) => format!(
                        "last ax.query (requests {requests}, targets {}) needs {bytes} scratch bytes, limit {}",
                        targets.unwrap_or_default(),
                        Game::QUERY_BYTES
                    ),
                    Refusal::Field(row, "targets") if row > 1 => format!(
                        "last native ax.query row {row}.targets must reuse the same table as row 1. Use ax.query_group to supply targets once"
                    ),
                    Refusal::Field(row, field) => {
                        let at = format!("row {row}.{field}");
                        if message.contains(&at) {
                            String::new()
                        } else {
                            format!("last native ax.query {at}")
                        }
                    }
                };
                if !note.is_empty() && !message.is_empty() {
                    message.truncate(message.floor_char_boundary(250 - note.len()));
                    message.push_str(". ");
                }
                message.push_str(&note);
            }
            if !message.is_empty() {
                self.0.last.set(Some((line, message)));
            }
        }
    }
}

const PATH_OMITTED: &str = "Game error (path omitted)";

fn cause(bytes: &[u8], truncated: bool) -> String {
    let message = String::from_utf8_lossy(bytes);
    // Luau prepends the source of its error. The trusted callsite below
    // determines location, including when an AX wrapper raised the error.
    let text = [r#"[string "game"]:"#, r#"[string "authority"]:"#]
        .iter()
        .find_map(|prefix| {
            let (line, rest) = message.strip_prefix(prefix)?.split_once(": ")?;
            line.parse::<u32>().ok().map(|_| rest)
        })
        .unwrap_or(&message);
    // Treat a whole numeric token like 25/100 as a ratio. A clipped
    // token could have a path suffix outside the byte limit.
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if text.contains('\\')
        || text.split_ascii_whitespace().any(|word| {
            word.split_once('/')
                .is_some_and(|(a, b)| truncated || !digits(a) || !digits(b))
        })
    {
        return PATH_OMITTED.into();
    }
    single_line(text, truncated)
}

fn single_line(text: &str, truncated: bool) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if out.len() + c.len_utf8() > 240 {
            out.push_str(" [truncated]");
            return out;
        }
        if c.is_control() || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}') {
            out.push(' ');
        } else {
            out.push(c);
        }
    }
    if truncated {
        out.push_str(" [truncated]");
    }
    if out.trim().is_empty() {
        "Game error".into()
    } else {
        out
    }
}

#[test]
fn local_text_is_bounded_and_single_line() {
    assert_eq!(cause(b"bad\n\0\x1bvalue", false), "bad   value");
    assert_eq!(
        cause(b"fault C:\\private\\file", false),
        "Game error (path omitted)"
    );
    assert_eq!(
        cause(b"/home/name/file", false),
        "Game error (path omitted)"
    );
    assert_eq!(cause(b"\xff", false), "\u{fffd}");
    assert_eq!(cause("x\u{202e}y".as_bytes(), false), "x y");
    let long = format!("{}\u{2603}", "a".repeat(239));
    assert_eq!(
        cause(long.as_bytes(), false),
        format!("{} [truncated]", "a".repeat(239))
    );
}

#[test]
fn only_complete_numeric_ratios_pass_the_developer_path_filter() {
    assert_eq!(
        cause(br#"[string "game"]:2: HP 25/100 MP 3/12"#, false),
        "HP 25/100 MP 3/12"
    );
    for path in [
        "25/",
        "/100",
        "a25/100",
        "25/100.txt",
        "2/4/8",
        "25\\100",
        "HP 25/100 ./log",
        "C:1/2",
    ] {
        assert_eq!(cause(path.as_bytes(), false), PATH_OMITTED);
    }
    assert_eq!(cause(b"25/100", true), PATH_OMITTED);
}

// Called by Luau before it unwinds the failing stack. Do not allocate or
// change the error object, especially when the original fault was memory.
unsafe extern "C-unwind" fn location(l: State) -> i32 {
    unsafe {
        let capture = &*ffi::lua_getthreaddata(l).cast::<Capture>();
        let mut via_ax = false;
        for depth in 1..ffi::lua_stackdepth(l) {
            let mut frame: ffi::lua_Debug = std::mem::zeroed();
            if ffi::lua_getinfo(l, depth, c"sl".as_ptr(), &mut frame) == 0 || frame.source.is_null()
            {
                continue;
            }
            let source = CStr::from_ptr(frame.source);
            via_ax |= source == c"authority";
            if source == c"game" && frame.currentline > 0 {
                capture.site.set(Some(Site {
                    line: frame.currentline as u32,
                    via_ax,
                }));
                break;
            }
        }
    }
    1
}

pub(super) unsafe fn install(l: State) {
    unsafe {
        // Reserve identical heap and stack space in both launch modes.
        ffi::lua_pushcfunction(l, location);
        ffi::lua_rawsetfield(l, ffi::LUA_REGISTRYINDEX, c"ax.location".as_ptr());
    }
}

/// Keep the outer cpcall for setup and allocation errors. Only the actual
/// guest boundary needs the pre-unwind callsite.
pub(super) unsafe fn guest_call(l: State, nargs: i32, results: i32) {
    unsafe {
        let capture = ffi::lua_getthreaddata(l).cast::<Capture>();
        let function = ffi::lua_gettop(l) - nargs;
        ffi::lua_rawgetfield(l, ffi::LUA_REGISTRYINDEX, c"ax.location".as_ptr());
        ffi::lua_insert(l, function);
        if capture.is_null() || (*capture).audience == Audience::Limits {
            ffi::lua_call(l, nargs, results);
        } else {
            let status = ffi::lua_pcall(l, nargs, results, function);
            if status != ffi::LUA_OK {
                (*capture).memory.set(status == ffi::LUA_ERRMEM);
                ffi::lua_error(l);
            }
        }
        ffi::lua_remove(l, function);
    }
}
