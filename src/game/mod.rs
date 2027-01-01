//! Fixed authority and independent read-only views for an admitted Game entry.
//! The caller owns input history, presentation cadence and output devices.
mod audio;
mod compile;
#[cfg(test)]
#[allow(dead_code)]
#[path = "../../tests/support/conformance.rs"]
pub(crate) mod conformance;
mod contract;
#[cfg(test)]
mod draw_tests;
pub(crate) mod source;
mod vm;
pub(crate) use compile::{
    DIAGNOSTIC_CHARS, compile_generator, inspect_recipes, prepare_recipes, validate_entry,
};
pub use compile::{init_compiler, init_test_compiler, limit_worker};
pub use source::check_source;

use crate::{
    Step,
    cartridge::{
        Manifest,
        budget::{Budgets, OwnedReservation},
        scene::Scene,
    },
    host::Stop,
    save_slot,
    scheduler::FixedClock,
};
pub use audio::{AudioTick, Sound};
use ax_graphics::canvas::Scale;
pub use contract::{Context, Outcome, OutcomeKind};
use ggrs::{Frame, GgrsError, GgrsRequest, InputStatus};
use sha2::{Digest, Sha256};
use std::time::Duration;
pub use vm::Diagnostics;
use vm::{Image, Vm};

pub(crate) fn compiler() -> mlua::chunk::Compiler {
    mlua::chunk::Compiler::new()
        .set_optimization_level(0)
        .set_debug_level(1)
}

#[derive(Debug)]
pub enum Fault {
    Compiler,
    TargetSize,
    RecordingMemory,
    Invalid(String),
    Callback(&'static str),
    Guest(&'static str, Option<Stop>),
    Host(String),
}

impl From<&str> for Fault {
    fn from(reason: &str) -> Self {
        Self::Host(reason.into())
    }
}

impl From<Fault> for String {
    fn from(fault: Fault) -> Self {
        match fault {
            Fault::Compiler => "Game compiler stopped".into(),
            Fault::RecordingMemory => "insufficient temporary memory for draw commands".into(),
            Fault::TargetSize => "no drawable pixels for this view".into(),
            Fault::Invalid(s) | Fault::Host(s) => s,
            Fault::Callback(name) => format!("missing or non-callable callback: {name}"),
            Fault::Guest(_, Some(stop)) => stop.to_string(),
            Fault::Guest(phase, None) => format!("Game error during {phase}"),
        }
    }
}

/// A copied observation may be replaced by a correction before confirmation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WatchError {
    Missing,
    ExpectedTable,
    NotNumber,
    NotI32,
}

/// Host work is never rewound with a checkpoint.
#[derive(Clone, Copy, Default, Debug, serde::Serialize)]
pub struct Work {
    pub restores: u64,
    pub max_depth: Frame,
    pub resimulated: u64,
    pub stalls: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct MatchResult {
    pub tick: Frame,
    pub outcome: Outcome,
}

pub struct Checkpoint {
    frame: Frame,
    image: Image,
    inputs: Option<Sha256>,
    candidate: Option<MatchResult>,
}

/// Local consumers of the images GGRS asks us to save before each tick.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CheckpointPolicy {
    /// Keep corrected images for callers of `Game::record_confirmed_at`.
    #[default]
    Redraw,
    /// Only the current image and future rollback targets are needed.
    RollbackOnly,
}

impl CheckpointPolicy {
    /// `confirmed` is the final tick confirmed by this input batch. Its
    /// post-update image (frame confirmed + 1) can still be a rollback target.
    pub fn retains(self, frame: Frame, confirmed: Frame) -> bool {
        self == Self::Redraw || frame > confirmed
    }
}

/// Presentation input for a single draw. Never part of a session or checkpoint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Screen {
    pub size: [u32; 2],
    pub scale: Scale,
}

impl Screen {
    pub const HEADLESS: Self = Self::new([1920, 1080]);

    pub const fn new(size: [u32; 2]) -> Self {
        Self {
            size,
            scale: Scale::Integer,
        }
    }
}

/// One partition for Game dimensions, scene projection, HUD clipping and display.
/// The slots fill the cells left to right, then top to bottom.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Viewports {
    pub count: usize,
    columns: u32,
    rows: u32,
}

impl Viewports {
    pub fn new(count: usize, grid: bool) -> Self {
        let n = count.max(1) as u32;
        let columns = if grid { (n - 1).isqrt() + 1 } else { n };
        Self {
            count,
            columns,
            rows: n.div_ceil(columns),
        }
    }

    pub fn for_views(views: &[View]) -> Self {
        Self::new(views.len(), views.first().is_some_and(|v| v.grid))
    }

    pub fn fits(self, [w, h]: [u32; 2]) -> bool {
        w >= self.columns && h >= self.rows
    }

    /// Every local view has at least this many pixels, including in a partial row.
    pub fn minimum(self, [w, h]: [u32; 2]) -> [u32; 2] {
        [w / self.columns, h / self.rows]
    }

    /// Largest cell, including odd final pixels. Reuse one attachment for all views.
    pub fn extent(self, [w, h]: [u32; 2]) -> [u32; 2] {
        [w.div_ceil(self.columns), h.div_ceil(self.rows)]
    }

    pub fn rect(self, [w, h]: [u32; 2], index: usize) -> [u32; 4] {
        let span = |i: u32, size: u32, parts: u32| {
            let edge = |j: u32| (u64::from(j) * u64::from(size) / u64::from(parts)) as u32;
            (edge(i), edge(i + 1) - edge(i))
        };
        let i = index as u32;
        let (left, width) = span(i % self.columns, w, self.columns);
        let (top, height) = span(i / self.columns, h, self.rows);
        [left, top, width, height]
    }
}

/// A simple clip is sampled at presentation. An edited pose was already
/// composed in draw, so it refers to a range of this view's joint matrices.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Motion {
    Rest,
    Clip(u8, f32),
    Joints { start: u32, count: u32 },
}

/// Per-instance multipliers on the imported base and emission.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MaterialFactors {
    pub tint: u32,
    pub emission_scale: f32,
    /// Snapshot shared by all primitives in this edited slot. A u16 index
    /// fits the draw work limit without widening ordinary mesh commands.
    pub shader: Option<u16>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshDraw {
    pub asset: usize,
    pub basis: [f32; 9],
    pub offset: [f32; 3],
    /// An omitted material uses the imported surface, resolved only at presentation.
    pub rgb: Option<u32>,
    pub factors: Option<MaterialFactors>,
    pub motion: Motion,
    /// Perceptual roughness, metallic, dielectric specular; absent for unlit.
    pub standard: Option<[f32; 3]>,
    pub surface: ax_graphics::Surface,
}

impl MeshDraw {
    pub fn shader(&self) -> Option<usize> {
        self.factors?.shader.map(usize::from)
    }

    // Use a spare flag in the recording rather than widening every draw.
    // This placement control never reaches the GPU material.
    const NO_CAST: u32 = 32;

    pub fn casts_shadow(&self) -> bool {
        self.surface.flags & Self::NO_CAST == 0
    }

    pub fn color_surface(&self) -> ax_graphics::Surface {
        let mut surface = self.surface;
        surface.flags &= !Self::NO_CAST;
        surface
    }

    pub fn is_standard(&self) -> bool {
        self.rgb.is_none() || self.standard.is_some()
    }
}

/// A request for the local play window. No device state enters Game.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MouseMode {
    #[default]
    Free,
    Confined,
    Captured,
}

impl MouseMode {
    /// There is one desktop pointer. Use the first view with a request.
    pub fn requested(views: &[View]) -> Self {
        views.iter().find_map(|v| v.mouse_mode).unwrap_or_default()
    }
}

/// A text call and a sprite both name a range in the original HUD. Values
/// are copied at submission so changing a material cannot alter earlier runs.
#[derive(Debug, PartialEq)]
pub struct ShaderRun {
    pub quads: std::ops::Range<usize>,
    pub shader: usize,
    pub edits: std::ops::Range<usize>,
}

#[derive(Debug, PartialEq)]
pub struct SurfaceEffect {
    pub shader: usize,
    pub edits: std::ops::Range<usize>,
}

#[derive(Debug, PartialEq)]
pub struct ScreenEffect {
    pub stage: crate::cartridge::shader::ScreenStage,
    pub shader: usize,
    pub edits: std::ops::Range<usize>,
}

#[derive(Default, Debug, PartialEq)]
pub struct ShaderRuns {
    pub runs: Vec<ShaderRun>,
    pub surfaces: Vec<SurfaceEffect>,
    pub screen: Vec<ScreenEffect>,
    pub edits: Vec<crate::cartridge::shader::Edit>,
}

impl ShaderRuns {
    fn bytes(&self) -> usize {
        self.runs.capacity() * size_of::<ShaderRun>()
            + self.surfaces.capacity() * size_of::<SurfaceEffect>()
            + self.screen.capacity() * size_of::<ScreenEffect>()
            + self.edits.capacity() * size_of::<crate::cartridge::shader::Edit>()
    }
}

/// One frame-local recording. Spectators and shared screens have no seat.
#[derive(Debug, PartialEq, serde::Serialize)]
pub struct View {
    #[serde(skip)]
    pub mouse_mode: Option<MouseMode>,
    /// Successful draw, including native submissions and Luau interrupts.
    #[serde(skip)]
    pub work_units: u32,
    /// Eye, target, signed vertical FOV (negative for ortho extent), near, far.
    #[serde(skip)]
    pub camera: Option<[f32; 9]>,
    #[serde(skip)]
    pub fog: Option<ax_graphics::Fog>,
    #[serde(skip)]
    pub lights: Option<ax_graphics::Lights>,
    #[serde(skip)]
    pub local_lights: Vec<ax_graphics::LocalLight>,
    #[serde(skip)]
    pub shadows: [Option<ax_graphics::ShadowLight>; ax_graphics::SHADOW_LIMIT],
    pub slot: Option<u8>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub shared: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub grid: bool,
    /// Filled rectangles in painter order: view-local x, y, width, height, RGB24.
    pub rects: Vec<[i32; 5]>,
    /// Translation in metres, linear RGB24 and optional seconds for the resolved clip.
    /// The CPU draw receipt remains a rectangle-only projection.
    #[serde(skip)]
    pub meshes: Vec<MeshDraw>,
    /// Model-space transforms before inverse binds, in submission order.
    #[serde(skip)]
    pub joints: Vec<[f32; 16]>,
    #[serde(skip)]
    pub canvas: Option<[u32; 2]>,
    /// HUD quads before ax.canvas use view pixels. The rest use the fitted canvas.
    #[serde(skip)]
    pub canvas_start: u32,
    /// Fit the logical HUD to the smallest cell, keeping the full camera viewport.
    #[serde(skip)]
    pub uniform_canvas: bool,
    #[serde(skip)]
    pub hud: Vec<ax_graphics::canvas::Quad>,
    #[serde(skip)]
    pub effects: ShaderRuns,
}

impl View {
    pub const DEFAULT_CAMERA: [f32; 9] = [0., 0., 4., 0., 0., 0., -2., 0., 8.];

    /// The renderer and Game's draw-time projection use the same display
    /// rectangle, even when the GPU renders a smaller backing texture.
    pub fn camera_transform(
        camera: Option<[f32; 9]>,
        [width, height]: [u32; 2],
    ) -> Option<(glam::Vec3, glam::Mat4)> {
        use glam::{
            Vec3,
            camera::rh::{
                proj::directx::{orthographic, perspective},
                view::look_at_mat4,
            },
        };
        let aspect = width as f32 / height as f32;
        let [x, y, z, tx, ty, tz, v, near, far] = camera.unwrap_or(Self::DEFAULT_CAMERA);
        let eye = Vec3::new(x, y, z);
        let target = Vec3::new(tx, ty, tz);
        if camera.is_some()
            && (near <= 0.
                || far <= near
                || v == 0.
                || v >= std::f32::consts::PI
                || (target - eye).cross(Vec3::Y).try_normalize().is_none())
        {
            return None;
        }
        let projection = if v > 0. {
            perspective(v, aspect, near, far)
        } else {
            let half = -v * 0.5;
            orthographic(-half * aspect, half * aspect, -half, half, near, far)
        };
        let clip = projection * look_at_mat4(eye, target, Vec3::Y);
        clip.is_finite().then_some((eye, clip))
    }

    /// Maximum number of rectangles retained in the CPU projection.
    pub const RECT_LIMIT: usize = 32;
    const RECT_FIELDS: usize = 5;
    pub(crate) const MESH_FIELDS: usize = 26;
    const LIGHT_FIELDS: usize = 5;
    const LOCAL_LIGHT_FIELDS: usize = 11;
    // A direct canvas command costs one native append, like a model part.
    // Its bounds are checked on the original call, without a Luau row.
    const HUD_QUAD: usize = 4;

    // A prepared placement walks each node and emits its primitives in
    // one pass. ax.model also publishes a 12-number transform per node.
    const REST_PART: u32 = 2;
    pub(crate) fn rest_work(nodes: usize, instances: u64, publish: bool) -> u64 {
        let nodes = nodes as u64;
        1 + instances.max(nodes) * u64::from(Self::REST_PART) + if publish { nodes * 3 } else { 0 }
    }

    pub(crate) const MODEL_CHANNEL: u32 = 1;
    pub(crate) const MODEL_EDIT: u32 = 1;
    pub(crate) const MODEL_PART: u32 = 4;
    pub(crate) fn pose_work(joints: usize, sample_clip: bool, channels: usize) -> u32 {
        1 + joints as u32 * (6 + u32::from(sample_clip)) + channels as u32 * Self::MODEL_CHANNEL
    }

    /// Payload owned by the recording, in addition to the View itself.
    pub fn payload_bytes(&self) -> usize {
        self.rects.capacity() * size_of::<[i32; 5]>()
            + self.local_lights.capacity() * size_of::<ax_graphics::LocalLight>()
            + self.meshes.capacity() * size_of::<MeshDraw>()
            + self.joints.capacity() * size_of::<[f32; 16]>()
            + self.hud.capacity() * size_of::<ax_graphics::canvas::Quad>()
            + self.effects.bytes()
    }

    /// Reserve for the densest possible mix at the work limit, even
    /// across retained frames. Check actual native capacity on submission.
    pub const RECORDING_BYTES: usize = {
        let costs = [
            (size_of::<[i32; 5]>(), Self::RECT_FIELDS + 1),
            (size_of::<MeshDraw>(), Self::MESH_FIELDS + 1),
            (
                size_of::<ax_graphics::LocalLight>(),
                Self::LOCAL_LIGHT_FIELDS + 1,
            ),
            (size_of::<MeshDraw>(), Self::REST_PART as usize),
            (size_of::<[f32; 16]>(), 6),
            (size_of::<ax_graphics::canvas::Quad>(), Self::HUD_QUAD),
            (size_of::<ShaderRun>(), Self::HUD_QUAD),
            (size_of::<SurfaceEffect>(), Self::HUD_QUAD),
            (size_of::<ScreenEffect>(), Self::HUD_QUAD),
            (size_of::<crate::cartridge::shader::Edit>(), Self::HUD_QUAD),
        ];
        let mut maximum = 0;
        let mut i = 0;
        while i < costs.len() {
            let (bytes, units) = costs[i];
            let limit = bytes * Game::DRAW_WORK as usize / units;
            if limit > maximum {
                maximum = limit;
            }
            i += 1;
        }
        size_of::<Self>() + maximum
    };
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
    Live,
    OfflineReplay,
}

/// One confirmed request. Slots are one-based. Only a host with an explicit
/// local profile binding may persist it. None clears, Some(vec![]) saves zero bytes.
#[derive(Debug, PartialEq, Eq)]
pub struct ConfirmedSave {
    pub tick: Frame,
    pub slot: u8,
    pub bytes: Option<Vec<u8>>,
}

#[derive(Default)]
struct SaveRow {
    tick: Frame,
    requests: Vec<ConfirmedSave>,
}

struct Authority {
    sounds: audio::Pending,
    // At most one payload per slot per unconfirmed tick. Like audio, a
    // correction rewrites every row through the prior forward boundary.
    saves: [SaveRow; audio::WINDOW],
    watches: Vec<(String, Option<u8>)>,
    rows: Vec<Vec<Result<i32, WatchError>>>,
    slots: usize,
    frame: Frame,
    confirmed: Frame,
    checkpoints: CheckpointPolicy,
    work: Work,
    // Input receipts follow the same checkpoints as the updates. Restoring one
    // discards all subsequently predicted samples without a second input ring.
    inputs: Option<Sha256>,
    candidate: Option<MatchResult>,
    final_result: Option<MatchResult>,
}

/// Local display text only. The host resolves device mappings before play.
/// No binding or device ID is part of a simulation image.
pub trait BindingLabels {
    fn label(&self, slot: u8, action: &str, index: usize) -> Option<&str>;
}

pub struct Game {
    clock: FixedClock,
    state: Authority,
    delivery: Delivery,
    vm: Option<Vm>,
}

impl Game {
    pub fn set_binding_labels(&mut self, labels: std::rc::Rc<dyn BindingLabels>) {
        if let Some(vm) = &mut self.vm {
            vm.set_binding_labels(labels);
        }
    }

    // Current development profile, also reported by the Console.
    // Keep the compiler pipe independent of decoded asset capacity. The
    // reader charges the expanded source together with every other asset.
    pub const COMPILER_INPUT: usize = 128 << 20;
    pub const COMPILER_BYTES: usize = 128 << 20;
    pub const COMPILER_REPLY: usize = 4 << 20;
    pub const COMPILER_SECONDS: u64 = 1;
    pub const COMPILER_TIMEOUT: Duration = Duration::from_secs(5);
    pub const HEAP_BYTES: usize = 8 << 20;
    /// One initial observation, then one row per update in the offline recording.
    pub const MAX_WATCH_TICKS: u16 = u16::MAX;
    /// One load covers generated materials, native setup, the linked module and init.
    pub const STARTUP_WORK: u32 = 25_096_000;
    /// Diagnostic observation and the size of each model preparation batch.
    pub const BASE_WORK: u32 = 10_000;
    pub const UPDATE_WORK: u32 = 25_000;
    pub const DRAW_WORK: u32 = 40_000;
    pub const QUERY_BYTES: usize = crate::host::QUERY_BYTES;
    pub const WATCHDOG: Duration = crate::host::FIXTURE_WATCHDOG;

    /// `entry` is admitted compiler input, not untrusted bytecode or a packaged ROM.
    /// Requires the executable to call [`init_compiler`] first in `main`.
    pub fn start(
        manifest: &Manifest<'_>,
        context: Context,
        entry: &str,
        delivery: Delivery,
    ) -> Result<Self, String> {
        contract::validate(manifest, &context)?;

        Self::launch(&context, entry, delivery, None, None, None, &[]).map_err(Into::into)
    }

    /// Borrow the reader's validated mode views without rebuilding an owned manifest.
    /// Requires the executable to call [`init_compiler`] first in `main`.
    pub fn from_rom(
        rom: &crate::cartridge::Rom<'_>,
        context: &Context,
        delivery: Delivery,
    ) -> Result<Self, Fault> {
        Self::from_rom_with_diagnostics(rom, context, delivery, None)
    }

    /// A host can collect a local creator diagnostic or a shareable player report.
    /// Game cannot request, inspect or checkpoint this channel.
    pub fn from_rom_with_diagnostics(
        rom: &crate::cartridge::Rom<'_>,
        context: &Context,
        delivery: Delivery,
        diagnostics: Option<Diagnostics>,
    ) -> Result<Self, Fault> {
        Self::open(rom, context, delivery, diagnostics, &[])
    }

    /// Admit one borrowed starting value per player before allocating the VM.
    /// This is simulation data only, including on diskless replay.
    pub fn from_rom_with_saves(
        rom: &crate::cartridge::Rom<'_>,
        context: &Context,
        delivery: Delivery,
        starts: &[Option<(u32, &[u8])>],
        diagnostics: Option<Diagnostics>,
    ) -> Result<Self, Fault> {
        save_slot::check_starting_saves(
            context.teams.len(),
            starts,
            save_slot::VERSION,
            save_slot::SLOT_BYTES,
            save_slot::SESSION_BYTES,
        )
        .map_err(|e| Fault::Invalid(format!("invalid starting saves: {e:?}")))?;
        Self::open(rom, context, delivery, diagnostics, starts)
    }

    fn open(
        rom: &crate::cartridge::Rom<'_>,
        context: &Context,
        delivery: Delivery,
        diagnostics: Option<Diagnostics>,
        starts: &[Option<(u32, &[u8])>],
    ) -> Result<Self, Fault> {
        let context = rom.resolve_params(context);
        let mut selected = context.check_mode(rom.contract_version(), None);
        rom.visit_modes(|mode| {
            if mode.id == context.mode {
                selected = context.check_mode(rom.contract_version(), Some(&mode));
            }
        })
        .map_err(|e| Fault::Host(e.to_string()))?;
        selected.map_err(|message| Fault::Invalid(message.into()))?;

        let scene = rom.scene().map_err(|e| Fault::Host(e.to_string()))?;
        Self::launch(
            &context,
            rom.source(),
            delivery,
            scene.as_ref(),
            Some(rom),
            diagnostics,
            starts,
        )
    }

    fn launch(
        context: &Context,
        entry: &str,
        delivery: Delivery,
        scene: Option<&Scene<'_>>,
        rom: Option<&crate::cartridge::Rom<'_>>,
        diagnostics: Option<Diagnostics>,
        starts: &[Option<(u32, &[u8])>],
    ) -> Result<Self, Fault> {
        // The installed, verified stacks include the original work on cache hits.
        let generation = rom
            .and_then(|r| r.generation_usage())
            .map_or(0, |(_, work)| work);
        Ok(Self {
            clock: FixedClock::default(),
            state: Authority {
                sounds: audio::Pending::new(rom)?,
                saves: Default::default(),
                watches: Vec::new(),
                rows: Vec::new(),
                slots: context.teams.len(),
                frame: 0,
                confirmed: -1,
                checkpoints: CheckpointPolicy::default(),
                work: Work::default(),
                inputs: None,
                candidate: None,
                final_result: None,
            },
            delivery,
            vm: Some(Vm::new(
                entry,
                context,
                scene,
                rom,
                diagnostics,
                starts,
                generation,
            )?),
        })
    }

    /// Opt in before tick zero. Row zero is init, row t+1 is post-update t.
    pub fn watch(&mut self, names: Vec<(String, Option<u8>)>) -> Result<(), Fault> {
        if self.delivery != Delivery::OfflineReplay
            || self.frame() != 0
            || !self.state.rows.is_empty()
            || names.is_empty()
            || names
                .iter()
                .any(|(key, i)| !(1..=64).contains(&key.len()) || *i == Some(0))
        {
            return Err("invalid watches".into());
        }
        let vm = self.vm.as_mut().ok_or("Game instance stopped")?;
        self.state.rows.push(vm.observe(&names)?);
        self.state.watches = names;
        Ok(())
    }

    /// Select before dispatch. Switching back cannot recover discarded images.
    pub fn set_checkpoint_policy(&mut self, policy: CheckpointPolicy) {
        self.state.checkpoints = policy;
    }

    /// Start a host-side input receipt before the first update.
    pub fn trace_inputs(&mut self) -> Result<(), Fault> {
        if self.frame() != 0 {
            return Err("input trace must start before play".into());
        }
        self.state.inputs = Some(Sha256::new());
        Ok(())
    }

    /// Canonical tick-major samples consumed by Game, only at a fully
    /// confirmed boundary. Includes every seat, independent of locality.
    pub fn confirmed_inputs_sha256(&self) -> Option<[u8; 32]> {
        if self.state.frame != self.state.confirmed + 1 {
            return None;
        }
        Some(self.state.inputs.as_ref()?.clone().finalize().into())
    }

    pub fn confirmed_rows(&self) -> &[Vec<Result<i32, WatchError>>] {
        let end = (self.state.confirmed + 2) as usize;
        &self.state.rows[..end.min(self.state.rows.len())]
    }

    /// Next logical tick. A stall or a correction-only batch does not consume it.
    pub fn frame(&self) -> Frame {
        self.state.frame
    }
    pub fn confirmed_result(&self) -> Option<&MatchResult> {
        self.state.final_result.as_ref()
    }

    pub fn last_confirmed(&self) -> Option<Frame> {
        (self.state.confirmed >= 0).then_some(self.state.confirmed)
    }
    pub fn work(&self) -> Work {
        self.state.work
    }

    /// Present the current boundary, never an intermediate replay step. Each
    /// view starts from the same image. Supply the local slots in screen
    /// order, or [None] for a spectator. A shared screen needs one call.
    pub fn draw(&mut self, slots: &[Option<u8>]) -> Result<Vec<View>, Fault> {
        self.draw_at(slots, Screen::HEADLESS)
    }

    pub fn draw_at(&mut self, slots: &[Option<u8>], screen: Screen) -> Result<Vec<View>, Fault> {
        self.draw_views(slots, screen, None, None)
    }

    /// Keep the actual commands charged until the host releases the frame.
    /// Only the camera being drawn can still fill its work allowance.
    pub fn record_at(
        &mut self,
        slots: &[Option<u8>],
        screen: Screen,
        budgets: &Budgets,
    ) -> Result<(Vec<View>, OwnedReservation), Fault> {
        self.record_image(slots, screen, budgets, None)
    }

    /// Record the same local camera set after correction, including shared
    /// screens. Only the exact confirmed post-update image is eligible.
    pub fn record_confirmed_at(
        &mut self,
        tick: Frame,
        checkpoint: &Checkpoint,
        slots: &[Option<u8>],
        screen: Screen,
        budgets: &Budgets,
    ) -> Result<(Vec<View>, OwnedReservation), Fault> {
        // GGRS reuses its history cells. Only the exact confirmed boundary is safe.
        if tick < 0 || tick > self.state.confirmed || checkpoint.frame != tick + 1 {
            return Err("expected confirmed boundary".into());
        }
        self.record_image(slots, screen, budgets, Some(&checkpoint.image))
    }

    fn record_image(
        &mut self,
        slots: &[Option<u8>],
        screen: Screen,
        budgets: &Budgets,
        image: Option<&Image>,
    ) -> Result<(Vec<View>, OwnedReservation), Fault> {
        // Reserve the vector and first camera before Game receives the request.
        let count = slots.len().min(crate::input::MAX_SLOTS);
        let first = if count == 0 {
            0
        } else {
            View::RECORDING_BYTES + (count - 1) * size_of::<View>()
        };
        let mut charge = budgets
            .hold_temporary(first)
            .map_err(|_| Fault::RecordingMemory)?;
        let views = self.draw_views(slots, screen, Some((budgets, &mut charge)), image)?;
        Ok((views, charge))
    }

    fn draw_views(
        &mut self,
        slots: &[Option<u8>],
        screen: Screen,
        mut recording: Option<(&Budgets, &mut OwnedReservation)>,
        confirmed: Option<&Image>,
    ) -> Result<Vec<View>, Fault> {
        let vm = self.vm.as_mut().ok_or("Game instance stopped")?;
        if slots.is_empty() {
            return Ok(Vec::new());
        }
        let mut locals = [0; crate::input::MAX_SLOTS];
        let count = if slots == [None] { 0 } else { slots.len() };
        let locals = locals.get_mut(..count).ok_or("invalid local views")?;
        for (i, &slot) in slots.iter().take(count).enumerate() {
            let s = slot.ok_or("invalid local views")?;
            if !(1..=self.state.slots).contains(&usize::from(s)) || locals[..i].contains(&s) {
                return Err("invalid local views".into());
            }
            locals[i] = s;
        }
        let mut retained = slots.len() * size_of::<View>();
        let image = vm.save();
        let mut views: Vec<View> = Vec::with_capacity(slots.len());
        for (i, &slot) in slots.iter().enumerate() {
            if i > 0
                && let Some((budgets, charge)) = &mut recording
            {
                budgets
                    .extend_temporary(charge, View::RECORDING_BYTES - size_of::<View>())
                    .map_err(|_| Fault::RecordingMemory)?;
            }
            if let Some(past) = confirmed {
                vm.restore(past).map_err(Fault::Host)?;
            }
            let result = vm.draw(slot, locals, screen, &views);
            vm.restore(&image).map_err(Fault::Host)?;
            if let Err(error @ Fault::Guest(_, Some(Stop::HostTimeout))) = result {
                self.vm = None;
                return Err(error);
            }
            let view = result?;
            if let Some((_, charge)) = &mut recording {
                retained += view.payload_bytes();
                charge.shrink_to(retained);
            }
            let shared = view.shared;
            views.push(view);
            if shared {
                break;
            }
        }
        Ok(views)
    }

    /// Supply one `InputSession::step` batch per due forward tick. Live results leave
    /// only after the entire batch succeeds. Offline replay exposes them locally only.
    pub fn dispatch(
        &mut self,
        elapsed: Duration,
        budget: u16,
        supply: impl FnMut(Frame) -> Result<Step<Checkpoint>, GgrsError>,
        publish: impl FnMut(&MatchResult),
    ) -> Result<u16, String> {
        self.dispatch_checked(elapsed, budget, supply, publish)
            .map_err(Into::into)
    }

    pub fn dispatch_checked(
        &mut self,
        elapsed: Duration,
        budget: u16,
        supply: impl FnMut(Frame) -> Result<Step<Checkpoint>, GgrsError>,
        publish: impl FnMut(&MatchResult),
    ) -> Result<u16, Fault> {
        self.dispatch_audio(elapsed, budget, supply, publish, |_| {})
    }

    /// Emit ordered audio after each successful input batch, even when
    /// correction confirms older ticks without a new forward update.
    pub fn dispatch_audio(
        &mut self,
        elapsed: Duration,
        budget: u16,
        supply: impl FnMut(Frame) -> Result<Step<Checkpoint>, GgrsError>,
        publish: impl FnMut(&MatchResult),
        present: impl FnMut(AudioTick<'_>),
    ) -> Result<u16, Fault> {
        self.dispatch_effects(elapsed, budget, supply, publish, present, |_| {})
    }

    /// Collect confirmed save requests outside the VM. The receiver
    /// checks ownership and handles storage errors without feeding them back
    /// into gameplay. Replay never calls either publication callback.
    pub fn dispatch_effects(
        &mut self,
        elapsed: Duration,
        budget: u16,
        mut supply: impl FnMut(Frame) -> Result<Step<Checkpoint>, GgrsError>,
        mut publish: impl FnMut(&MatchResult),
        mut present: impl FnMut(AudioTick<'_>),
        mut save: impl FnMut(ConfirmedSave),
    ) -> Result<u16, Fault> {
        let vm = self.vm.as_mut().ok_or("Game instance stopped")?;
        let result = self.clock.try_run_due(elapsed, budget, |tick| {
            let frame = self.state.frame;
            debug_assert_eq!(frame as u64, tick);
            let step = match supply(frame) {
                Ok(step) => step,
                Err(GgrsError::NotSynchronized | GgrsError::PredictionThreshold) => {
                    self.state.work.stalls += 1;
                    return Ok(false);
                }
                Err(err) => return Err(Fault::Host(err.to_string())),
            };
            let repeated = self.state.work.resimulated;
            let confirmed = self.state.confirmed;
            if let Some(result) = self.state.apply(vm, step)?
                && self.delivery == Delivery::Live
            {
                publish(result);
            }
            for tick in confirmed + 1..=self.state.confirmed {
                let row = &mut self.state.saves[tick as usize % audio::WINDOW];
                // Even a supplied frontier older than the input window
                // cannot release an unconfirmed request in the same cell.
                if row.tick == tick {
                    for request in row.requests.drain(..) {
                        if self.delivery == Delivery::Live {
                            save(request);
                        }
                    }
                }
                self.state
                    .sounds
                    .confirm(tick, self.state.frame, &mut present);
            }
            if self.state.frame == frame
                && repeated == self.state.work.resimulated
                && confirmed == self.state.confirmed
            {
                self.state.work.stalls += 1;
            }
            Ok(self.state.frame > frame)
        });
        if result.is_err() {
            self.vm = None;
        }
        result
    }
}

impl Authority {
    fn apply(
        &mut self,
        vm: &mut Vm,
        (requests, confirmed): Step<Checkpoint>,
    ) -> Result<Option<&MatchResult>, Fault> {
        let forward = self.frame;
        if confirmed < self.confirmed {
            return Err("regressing confirmation".into());
        }
        for request in requests {
            match request {
                GgrsRequest::SaveGameState { cell, frame } => {
                    if frame != self.frame {
                        return Err("save frame mismatch".into());
                    }
                    // GGRS loads before replaying. Use the new frontier only to
                    // decide which copies survive this batch, never for loading
                    // or publishing. Clear a superseded prediction even on a skip.
                    let snapshot = self
                        .checkpoints
                        .retains(frame, confirmed)
                        .then(|| Checkpoint {
                            frame,
                            image: vm.save(),
                            inputs: self.inputs.clone(),
                            candidate: self.candidate.clone(),
                        });
                    cell.save(frame, snapshot, None);
                }
                GgrsRequest::LoadGameState { cell, frame } => {
                    if frame <= self.confirmed || frame > self.frame {
                        return Err("load outside unconfirmed history".into());
                    }
                    let snapshot = cell.data().ok_or("missing checkpoint")?;
                    if snapshot.frame != frame {
                        return Err("load frame mismatch".into());
                    }
                    vm.restore(&snapshot.image).map_err(Fault::Host)?;
                    self.work.restores += 1;
                    self.work.max_depth = self.work.max_depth.max(self.frame - frame);
                    self.frame = frame;
                    self.rows.truncate(frame as usize + 1);
                    self.inputs = snapshot.inputs.clone();
                    self.candidate = snapshot.candidate.clone();
                }
                GgrsRequest::AdvanceFrame { inputs } => {
                    if self.frame > forward {
                        return Err("more than one forward tick in step".into());
                    }
                    if inputs.len() != self.slots
                        || inputs.iter().any(|(_, s)| *s == InputStatus::Disconnected)
                    {
                        return Err("invalid input roster or session lost".into());
                    }
                    let next = self.frame.checked_add(1).ok_or("tick overflow")?;
                    let samples = inputs.into_iter().map(|(s, _)| s).collect::<Vec<_>>();
                    let sounds = self.sounds.begin(self.frame, self.confirmed)?;
                    let saves = &mut self.saves[self.frame as usize % audio::WINDOW];
                    if !saves.requests.is_empty() && saves.tick != self.frame {
                        return Err("unconfirmed save outside the input window".into());
                    }
                    saves.tick = self.frame;
                    saves.requests.clear();
                    if let Some(outcome) = vm.update(&samples, sounds, saves)?
                        && self.candidate.is_none()
                    {
                        self.candidate = Some(MatchResult {
                            tick: self.frame,
                            outcome,
                        });
                    }
                    if !self.watches.is_empty() {
                        if self.rows.len() > usize::from(Game::MAX_WATCH_TICKS) {
                            return Err("watch history full".into());
                        }
                        self.rows.push(vm.observe(&self.watches)?);
                    }
                    // Commit input history only with a completed tick.
                    if let Some(inputs) = &mut self.inputs {
                        for sample in &samples {
                            inputs.update(sample.to_le_bytes());
                        }
                    }
                    self.work.resimulated += u64::from(self.frame < forward);
                    self.frame = next;
                }
            }
        }
        if self.frame < forward || confirmed >= self.frame {
            return Err("incomplete replay or confirmation beyond simulation".into());
        }
        self.confirmed = confirmed;
        if self.final_result.is_none()
            && let Some(candidate) = &self.candidate
            && candidate.tick <= confirmed
        {
            self.final_result = Some(candidate.clone());
            return Ok(self.final_result.as_ref());
        }
        Ok(None)
    }
}
