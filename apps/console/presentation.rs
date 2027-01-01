//! The Console's mesh and bitmap sink. The VM has already returned value-only recordings;
//! neither the window nor a readback owns a tick, a callback or a guest handle.
mod capture;
mod effects;
#[cfg(windows)]
mod monitor;
mod screen;
mod shadows;
mod surfaces;
#[cfg(any(windows, test))]
mod timer;
use super::surface::{self, Native};
use super::{Budgets, Failure, Result, Value, View, files, json};
pub(crate) use capture::Capture;
#[cfg(test)]
mod bitmap;
#[cfg(all(test, windows))]
mod bloom;
#[cfg(test)]
mod pose;
#[cfg(test)]
mod shaders;
use ax_core::cartridge::{
    Artwork, Rom, Skin,
    budget::{OwnedReservation, Pool, Reservation},
};
use ax_core::game::{MeshDraw, Motion, Screen, Viewports};
use ax_core::input::MAX_SLOTS;
use ax_graphics::{
    Blit, Clusters, DEPTH, Draw, HDR, Material, MeshOrder, MeshPass, MeshStats, MeshStreams,
    MeshView, Surface, Targets, ViewLayers, attachment,
    canvas::{self, Bitmap, Canvas, Scale},
    display::Display,
    sky, texture,
};
use glam::{Mat4, Vec2, Vec3};
use std::{
    path::Path,
    sync::{Arc, OnceLock, Weak},
    time::{Duration, Instant},
};
use wgpu::{self as w, TextureUsages as U};
use winit::{
    application::ApplicationHandler,
    dpi::PhysicalSize,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    window::{Fullscreen, Window, WindowId},
};

// One owner per installation. Neither a pending recording nor a device
// callback can keep it alive or address the next device in the same slot.
#[derive(Default)]
pub struct Generation(Arc<OnceLock<&'static str>>);

pub struct Recording {
    tick: i32,
    predicted: bool,
    screen: Screen,
    pub(super) used_standard: bool,
    views: Vec<View>,
    charge: Option<OwnedReservation>,
    owner: Weak<OnceLock<&'static str>>,
}

// Admission and encoding must use the very same camera and sampled pose.
struct PreparedViews<'a> {
    views: &'a [View],
    cameras: [(Vec3, Mat4); MAX_SLOTS],
    clusters: [Option<Clusters>; MAX_SLOTS],
    cluster_build: Duration,
    palettes: Vec<[f32; 16]>,
    commands: Vec<Command<'a>>,
    layers: [ViewLayers; MAX_SLOTS],
}

fn append_pose(
    skin: Skin<'_>,
    source: usize,
    draw: &MeshDraw,
    joints: &[[f32; 16]],
    palettes: &mut Vec<[f32; 16]>,
    last: &mut Option<(usize, u8, Option<u32>)>,
) -> Result<()> {
    let offset = palettes.len();
    let joint_count = skin.joint_count();
    let (clip, seconds) = match draw.motion {
        Motion::Rest => (0, None),
        Motion::Clip(clip, t) => (clip, Some(t)),
        Motion::Joints { start, count } => {
            // Explicit rows belong to this view, even at an identical offset.
            *last = None;
            let start = start as usize;
            let matrices = joints
                .get(start..start + count as usize)
                .filter(|m| m.len() == joint_count)
                .ok_or_else(|| unsupported("pose_range"))?;
            palettes.extend_from_slice(matrices);
            return skin
                .apply_binds(&mut palettes[offset..])
                .map_err(|_| unsupported("pose_range"));
        }
    };
    // A repeated sample still owns its own consecutive upload slice.
    let key = (source, clip, seconds.map(f32::to_bits));
    if *last == Some(key) {
        palettes.extend_from_within(offset - joint_count..);
    } else {
        palettes.resize(offset + joint_count, [0.; 16]);
        skin.sample_clip(clip.into(), seconds, &mut palettes[offset..])
            .map_err(|_| unsupported("pose_range"))?;
        *last = Some(key);
    }
    Ok(())
}

impl Recording {
    #[cfg(test)]
    pub(super) fn retained_bytes(&self) -> usize {
        super::recorded_bytes(&self.views)
    }

    pub(super) fn order(&self) -> ([u32; 2], i32) {
        (self.screen.size, self.tick)
    }

    fn refresh(
        &mut self,
        game: &mut super::Game,
        seats: &[Option<u8>],
        screen: Screen,
        budgets: &Budgets,
    ) -> Result<bool> {
        let tick = game.frame() - 1;
        self.replace(tick, screen, || {
            game.record_at(seats, screen, budgets).map_err(Into::into)
        })
    }

    #[cfg(windows)]
    fn refresh_live(
        &mut self,
        game: &mut super::Game,
        slots: &[Option<u8>],
        screen: Screen,
        scene: &Scene<'_>,
    ) -> Result<bool> {
        let begin = Instant::now();
        let changed = self.refresh(game, slots, screen, scene.budgets)?;
        if changed && let Some(monitor) = &scene.monitor {
            monitor.counters.draw(begin.elapsed());
        }
        Ok(changed)
    }

    #[cfg(windows)]
    pub(super) fn draw_peer(
        &mut self,
        game: &mut super::Game,
        saved: &super::replay::Boundaries,
        seats: &[Option<u8>],
        screen: Screen,
        budgets: &Budgets,
    ) -> Result<()> {
        let tick = self.tick;
        self.replace(tick, screen, || {
            saved.record(game, tick, seats, screen, budgets)
        })?;
        Ok(())
    }

    fn replace(
        &mut self,
        tick: i32,
        screen: Screen,
        draw: impl FnOnce() -> Result<super::replay::Picture>,
    ) -> Result<bool> {
        if !self.views.is_empty() && self.tick == tick && self.screen == screen {
            return Ok(false);
        }
        // A resize replaces the recording. Never charge or retain both.
        self.views = Vec::new();
        self.charge = None;
        let (views, charge) = draw().map_err(|e| if tick < 0 { e } else { e.at(tick) })?;
        self.views = views;
        self.charge = Some(charge);
        self.used_standard |= self.uses_standard();
        self.tick = tick;
        self.screen = screen;
        Ok(true)
    }

    pub(super) fn draws_mesh(&self) -> bool {
        self.views.iter().any(|view| !view.meshes.is_empty())
    }

    fn check_mesh(&self, has_mesh: bool) -> Result<()> {
        if !has_mesh && self.draws_mesh() {
            return Err(Failure::rom("missing_mesh", "mesh")
                .phase("presentation")
                .at(self.tick));
        }
        Ok(())
    }

    fn uses_standard(&self) -> bool {
        self.views
            .iter()
            .any(|v| has_sky(v) || v.meshes.iter().any(MeshDraw::is_standard))
    }

    fn standard_draws(&self) -> usize {
        self.views
            .iter()
            .flat_map(|v| &v.meshes)
            .filter(|m| m.is_standard())
            .count()
    }
}

fn has_sky(view: &View) -> bool {
    view.lights
        .as_ref()
        .and_then(ax_graphics::Lights::sky_index)
        .is_some()
}

impl Generation {
    pub(super) fn draw(
        &self,
        game: &mut super::Game,
        seats: &[Option<u8>],
        screen: Screen,
        budgets: &Budgets,
    ) -> Result<Recording> {
        let mut frame = self.pending();
        frame.refresh(game, seats, screen, budgets)?;
        Ok(frame)
    }

    pub(super) fn pending(&self) -> Recording {
        self.record(-1, Vec::new())
    }

    fn record(&self, tick: i32, views: Vec<View>) -> Recording {
        Recording {
            tick,
            predicted: false,
            screen: Screen::HEADLESS,
            used_standard: false,
            views,
            charge: None,
            owner: Arc::downgrade(&self.0),
        }
    }

    fn failure_callback(&self) -> impl Fn(&'static str) + Clone + Send + Sync + 'static {
        let owner = Arc::downgrade(&self.0);
        move |cause| {
            if let Some(first) = owner.upgrade() {
                let _ = first.set(cause);
            }
        }
    }

    fn check_device(&self, report: &Value, submissions: Option<u64>) -> Result<()> {
        if let Some(cause) = self.0.get() {
            let adapter = adapter_label(report);
            // A callback can arrive late. Report progress at the drain
            // without blaming a particular draw for the device failure.
            let detail = match submissions {
                None => format!("{cause} during installation on {adapter}."),
                Some(count) => {
                    format!("{cause} during presentation on {adapter} (submitted frames {count}).")
                }
            };
            return Err(Failure {
                installing_scene: submissions.is_none(),
                ..fault("device_error").detail(detail)
            });
        }
        Ok(())
    }
}

fn adapter_label(report: &Value) -> String {
    let field = |key: &str| report[key].as_str().unwrap_or("unknown");
    // Only a bounded printable device name goes to the CLI and Workshop.
    let adapter: String = field("adapter")
        .chars()
        .take(96)
        .filter(|c| c.is_ascii_graphic() || *c == ' ')
        .collect();
    format!(
        "{} {} adapter {adapter}",
        field("backend"),
        field("device_type")
    )
}
pub(super) const CHECK_SIZES: [[u32; 2]; 2] = [[640, 256], [768, 320]];

// Leave space for the desktop and window frame. Fullscreen and subsequent
// resizes follow the drawable size, with no fixed aspect or resolution.
pub(super) fn play_size(monitor: Option<PhysicalSize<u32>>) -> [u32; 2] {
    let Some(size) = monitor else {
        return [1280, 720];
    };
    let unit = ((size.width / 16).min(size.height / 9) * 5 / 6).clamp(1, 120);
    [16 * unit, 9 * unit]
}

fn has_overrides(view: &View) -> bool {
    view.meshes
        .iter()
        .any(|m| m.rgb.is_none() || m.color_surface() != Surface::default())
}

struct Command<'a> {
    draw: &'a MeshDraw,
    // The entire palette already fits a u32-sized storage binding.
    palette_start: u32,
    camera: bool,
    // One bit per retained shadow projection in this view.
    casters: u8,
    // Sum of projected caster rectangles, in 1/1024 map units.
    caster_area: u16,
    coverage: [Vec2; 2],
    order: MeshOrder,
}

impl Command<'_> {
    fn pose<'a>(&self, palettes: &'a [[f32; 16]], count: usize) -> &'a [[f32; 16]] {
        &palettes[self.palette_start as usize..][..count]
    }

    fn overlaps(&self, other: &Self) -> bool {
        let [lo, hi] = self.coverage;
        let [a, b] = other.coverage;
        lo.cmple(b).all() && a.cmple(hi).all()
    }
}

pub(super) fn unsupported(reason: &'static str) -> Failure {
    if reason == "gpu_wait" {
        return fault(reason);
    }
    Failure::new(6, "unsupported", reason, "graphics").phase("presentation")
}
fn fault(reason: &'static str) -> Failure {
    let error = Failure::host(reason, "graphics").phase("presentation");
    if reason == "gpu_wait" {
        return error.detail(format!(
            "GPU wait failed. Limit {} s per wait.",
            surface::GPU_WAIT.as_secs()
        ));
    }
    error
}

pub fn usage(b: &Budgets) -> Value {
    let pool = |p| {
        let u = b.usage(p);
        json!({"live":u.live,"peak":u.peak})
    };
    json!({"resident":pool(Pool::Resident), "temporary":pool(Pool::Temporary),
        "planned_graphics":pool(Pool::PlannedGraphics), "display":pool(Pool::Display)})
}

// One completion per buffer. Polling is bounded by surface::drain; never
// block again on a canceled, lost or undelivered callback.
type Completion = std::sync::mpsc::Receiver<std::result::Result<(), w::BufferAsyncError>>;
fn map_readback(buffer: &w::Buffer) -> Completion {
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    buffer.slice(..).map_async(w::MapMode::Read, move |s| {
        let _ = tx.send(s);
    });
    rx
}
fn map_ready(rx: Completion) -> Result<()> {
    rx.try_recv()
        .map_err(|_| fault("map_pending"))?
        .map_err(|_| fault("map_failed"))
}

pub(crate) fn formats(
    output: w::TextureFormat,
    uses: impl Fn(w::TextureFormat) -> U,
) -> Result<()> {
    if !matches!(
        output,
        w::TextureFormat::Bgra8UnormSrgb | w::TextureFormat::Rgba8UnormSrgb
    ) || !uses(output).contains(U::RENDER_ATTACHMENT)
    {
        return Err(unsupported("output_format"));
    }
    if !uses(HDR).contains(U::RENDER_ATTACHMENT | U::TEXTURE_BINDING) {
        return Err(unsupported("hdr_format"));
    }
    if !uses(DEPTH).contains(U::RENDER_ATTACHMENT) {
        return Err(unsupported("depth_format"));
    }
    Ok(())
}

// Hold only the GPU binding, pose link and playback metadata after upload.
struct Retained<'a> {
    skin: Option<Skin<'a>>,
    skin_part: Option<u32>,
    // Several finishes may share this primitive. Equal vertex bytes alone
    // do not imply equal animation or bind data.
    source: usize,
    part: surface::Uploaded<'a>,
}

impl<'a> Retained<'a> {
    fn joints(&self) -> usize {
        self.skin
            .filter(|_| self.part.weighted)
            .map_or(0, |s| s.joint_count())
    }

    // One motion per submission, even when the first primitive is a prop
    // or occurs more than once. Both planning and recording walk VM order.
    fn placement(&self, next: &mut usize) -> Result<(Option<Skin<'a>>, Option<usize>)> {
        let Some(skin) = self.skin else {
            return Ok((None, None));
        };
        let count = skin.placements().len();
        if count == 0 {
            let first = self.skin_part.unwrap_or(0) == 0;
            return Ok((first.then_some(skin), None));
        }
        let first = *next == 0;
        let (_, joint) = skin
            .placement(*next)
            .filter(|(part, _)| self.skin_part == Some(*part as u32))
            .ok_or_else(|| fault("rig_placement"))?;
        *next += 1;
        if *next == count {
            *next = 0;
        }
        Ok((first.then_some(skin), joint))
    }

    fn transform(
        &self,
        draw: &MeshDraw,
        palettes: &[[f32; 16]],
        start: usize,
    ) -> (Vec3, glam::Mat3) {
        let origin = Vec3::from(draw.offset);
        let basis = glam::Mat3::from_cols_array(&draw.basis);
        if self.skin.is_some() && !self.part.weighted {
            let joint = Mat4::from_cols_array(&palettes[start]);
            (
                origin + basis * joint.w_axis.truncate(),
                basis * glam::Mat3::from_mat4(joint),
            )
        } else {
            (origin, basis)
        }
    }

    fn compatible(&self, other: &Self) -> bool {
        // A shared pose spans separate material draws, even for aliased geometry.
        self.part.geometry_owner == other.part.geometry_owner
            && self.skin_part.is_none()
            && other.skin_part.is_none()
            && self.part.renderer == other.part.renderer
            && self.joints() == other.joints()
            && self.part.mesh.same_bindings(&other.part.mesh)
    }
}

enum Target {
    Standard,
    #[cfg(windows)]
    Live(crate::video::Live),
    CheckTexture,
    Display,
    Capture(capture::Request),
}

impl Target {
    fn samples(&self) -> u32 {
        match self {
            #[cfg(windows)]
            Self::Live(live) => live.settings.msaa as u32,
            _ => 1,
        }
    }

    fn blit(&self, device: &w::Device, format: w::TextureFormat) -> Blit {
        match self {
            #[cfg(windows)]
            Self::Live(live) if live.settings.bloom => Blit::bloom(device, format),
            _ => Blit::new(device, format, true),
        }
    }
}

// Supported pipelines last for the installation. A target allocation
// refusal only demotes this display size, so a resize can recover.
#[derive(Clone, Copy)]
struct Sampling {
    requested: u32,
    supported: u32,
    pressure: Option<[u32; 2]>,
}

impl Sampling {
    fn try_single(&mut self, display: [u32; 2], reason: &str) -> bool {
        if self.actual() == 1 || !matches!(reason, "target_memory" | "bitmap_staging") {
            return false;
        }
        self.pressure = Some(display);
        true
    }

    fn actual(self) -> u32 {
        if self.pressure.is_some() {
            1
        } else {
            self.supported
        }
    }

    fn fallback(self) -> Option<&'static str> {
        if self.pressure.is_some() {
            Some("display memory")
        } else if self.supported != self.requested {
            Some("unsupported on GPU")
        } else {
            None
        }
    }
}

// Interactive frames reuse one color/depth pair and, when downsampling,
// the intermediate output. Offscreen and readback targets are frame-local.
struct Attachments<'a> {
    size: [u32; 2],
    display: [u32; 2],
    layout: Viewports,
    regions: Option<w::Buffer>,
    scene: Targets,
    shadows: Option<shadows::Targets<'a>>,
    screen: screen::Scratch<'a>,
    image: Option<w::Texture>,
    _memory: Reservation<'a>,
}

struct ViewTargets<'f, 'a> {
    output: &'f w::TextureView,
    scene: &'f mut Targets,
    shadows: &'f shadows::Frame<'f, 'a>,
    screens: &'f screen::Frame<'a>,
    surfaces: &'f mut surfaces::Frame<'a>,
    hdr_output: Option<&'f w::TextureView>,
}

fn region_buffer(
    device: &w::Device,
    display: [u32; 2],
    size: [u32; 2],
    layout: Viewports,
) -> Result<w::Buffer> {
    const STRIDE: usize = Blit::REGION_BYTES;
    let buffer = surface::allocate(device, || {
        device.create_buffer(&w::BufferDescriptor {
            label: Some("per-view display and source edges"),
            size: (layout.count * STRIDE) as u64,
            usage: w::BufferUsages::VERTEX,
            mapped_at_creation: true,
        })
    })
    .map_err(unsupported)?;
    {
        let mut data = buffer
            .get_mapped_range_mut(..)
            .map_err(|_| unsupported("target_memory"))?;
        for i in 0..layout.count {
            let edges = |extent: [u32; 2]| {
                let [x, y, w, h] = layout.rect(extent, i);
                let [width, height] = extent.map(|v| v as f32);
                [
                    x as f32 / width,
                    y as f32 / height,
                    (x + w) as f32 / width,
                    (y + h) as f32 / height,
                ]
            };
            let values = [edges(display), edges(size)];
            let bytes = values.map(|row| row.map(f32::to_ne_bytes));
            data.slice(i * STRIDE..(i + 1) * STRIDE)
                .copy_from_slice(bytes.as_flattened().as_flattened());
        }
    }
    buffer.unmap();
    Ok(buffer)
}

fn upload_skies(
    art: &Artwork,
    device: &w::Device,
    queue: &w::Queue,
    budgets: &Budgets,
    maps: &mut Vec<w::TextureView>,
) -> Result<(usize, usize)> {
    let mut minimum = 0;
    let mut total = 0;
    for (_, side, _, owner) in art.sky_layers() {
        if owner.is_some() {
            continue;
        }
        if side > device.limits().max_texture_dimension_2d {
            return Err(unsupported("sky_dimensions"));
        }
        minimum = minimum.max(surface::pitch(side));
        for level in 0..side.ilog2() - 1 {
            let width = side >> level;
            total += 6 * surface::pitch(width) * width as usize;
        }
    }
    if total == 0 {
        return Ok((0, 0));
    }
    let mut staging = surface::Staging::new(device, queue, budgets, minimum, total)
        .ok_or_else(|| unsupported("sky_staging"))?;
    let mut bytes = 0;
    for (_, side, mut pixels, owner) in art.sky_layers() {
        if let Some(earlier) = owner {
            maps.push(maps[earlier].clone());
            continue;
        }
        let levels = side.ilog2() - 1;
        let image = surface::allocate(device, || sky::texture(device, side, levels))
            .map_err(unsupported)?;
        bytes += pixels.len();
        for level in 0..levels {
            let width = (side >> level) as usize;
            let faces = pixels
                .split_off(..6 * width * width * 4)
                .expect("admitted cube level");
            staging
                .write_level(&image, level, faces)
                .map_err(unsupported)?;
        }
        debug_assert!(pixels.is_empty());
        maps.push(sky::cube(&image));
    }
    queue.submit([]);
    surface::drain(device).map_err(fault)?;
    Ok((bytes, total))
}

// System text sits on the final surface, outside the cartridge's HUD,
// split views and recorded output. Borrow the installed
// font when available. A game with no HUD needs it only while waiting.
#[cfg(windows)]
struct Prompt {
    text: &'static str,
    players: Vec<canvas::Quad>,
    footer: [i32; 4],
}

#[cfg(windows)]
impl Prompt {
    fn new(text: &'static str, roster: &[String], local: &[u8], route: &str) -> Self {
        let mut rows = vec![];
        let columns = if roster.len() > 8 { 2 } else { 1 };
        let w = if columns == 1 { 320 } else { 384 };
        let x = (400 - w) / 2;
        let lines = roster.len().min(8) as i32;
        let y = 106 - 9 * lines;
        crate::rows::line(
            &mut rows,
            &format!("Players    {route}     > Your seats"),
            [x, y - 20, w, 20],
            0x122c44ff,
        );
        for (i, name) in roster.iter().enumerate() {
            let slot = i as u8 + 1;
            let here = local.contains(&slot);
            let who = if here { ">" } else { " " };
            let label = format!("{who} P{slot}  {name}");
            let rect = [
                x + (i as i32 / 8) * 192,
                y + (i as i32 % 8) * 18,
                w / columns,
                18,
            ];
            crate::rows::line(
                &mut rows,
                &label,
                rect,
                if here { 0x165546ff } else { 0x182e45ff },
            );
        }
        Self {
            text,
            players: rows,
            footer: [x, y + lines * 18 + 6, w, 24],
        }
    }
}

#[cfg(windows)]
enum Panel<'a> {
    Controls(&'a [canvas::Quad]),
    Message(&'a Prompt),
    Monitor(&'a [canvas::Quad]),
}

#[cfg(windows)]
#[derive(Default)]
struct Overlay<'a> {
    font: Option<(Bitmap, Reservation<'a>)>,
    monitor: Option<MonitorImage<'a>>,
}

#[cfg(windows)]
struct MonitorImage<'a> {
    size: [u32; 2],
    data: canvas::Uploaded<'static>,
    _memory: Reservation<'a>,
}

#[cfg(windows)]
struct OverlayFrame<'a> {
    _draw: [Reservation<'a>; 3],
    _font_upload: Option<Reservation<'a>>,
}

#[cfg(windows)]
impl<'a> Overlay<'a> {
    fn prepare_monitor(
        &mut self,
        monitor: &mut monitor::Monitor,
        now: Instant,
        notice: Option<&'static str>,
    ) {
        if monitor.prepare(now, notice) {
            self.monitor = None;
        }
    }

    fn draw(
        &mut self,
        panel: Panel,
        (device, queue): (&w::Device, &w::Queue),
        encoder: &mut w::CommandEncoder,
        target: &w::Texture,
        installed: Option<&Bitmap>,
        budgets: &'a Budgets,
    ) -> Result<Option<OverlayFrame<'a>>> {
        let display = [target.width(), target.height()];
        let mut paint = |data: &canvas::Uploaded<'_>, font: &Option<(Bitmap, Reservation<'_>)>| {
            let bitmap = installed.unwrap_or_else(|| &font.as_ref().unwrap().0);
            let view = target.create_view(&Default::default());
            bitmap.draw(device, encoder, &view, data);
        };
        let monitor = matches!(panel, Panel::Monitor(_));
        if monitor
            && let Some(saved) = &self.monitor
            && saved.size == display
        {
            paint(&saved.data, &self.font);
            return Ok(None);
        }
        self.monitor = None;
        let viewport = [0, 0, display[0], display[1]];
        let mut message;
        let (grid, quads) = match panel {
            Panel::Controls(rows) => (crate::desktop::canvas(display), rows),
            Panel::Message(p) => {
                message = p.players.clone();
                crate::rows::line(&mut message, p.text, p.footer, 0x10263bff);
                (Canvas::new(viewport, Some([400, 225])), message.as_slice())
            }
            Panel::Monitor(rows) => (Canvas::scaled(viewport, Some([960, 540]), Scale::Fit), rows),
        };
        let texels = grid.texels(quads);
        let (mut ui, [mut vertices, mut lookup]) =
            surface::hud_frame(device, budgets, quads.len(), texels).map_err(unsupported)?;
        ui.view(display, grid, quads);
        let mut charge = budgets
            .reserve(Pool::Display, 2 * ui.planned_bytes())
            .map_err(|_| unsupported("target_memory"))?;
        // A game with no HUD may need a font for its first prompt or F3.
        // Admit the whole panel first, then use the game's normal submission.
        let font = if installed.is_none() && self.font.is_none() {
            let memory = budgets
                .reserve(Pool::Display, 2 * canvas::TEXTURE_BYTES)
                .map_err(|_| unsupported("target_memory"))?;
            let staging =
                surface::Staging::for_bitmap(device, queue, budgets, []).map_err(unsupported)?;
            Some((memory, staging))
        } else {
            None
        };
        let memory = if monitor {
            // Move only the retained ranges and GPU bytes to the host
            // display. Staging stays charged through submission as usual.
            let ranges = quads.len() * canvas::Frame::BATCH_BYTES;
            vertices.shrink_to(quads.len() * canvas::Frame::CPU_PER_QUAD - ranges);
            lookup.shrink_to(3 * texels * size_of::<u32>() - ui.texel_bytes());
            charge.shrink_to(2 * ui.planned_bytes() - ui.bytes());
            Some(
                budgets
                    .reserve(Pool::Display, ranges + ui.bytes() + ui.texel_bytes())
                    .map_err(|_| unsupported("target_memory"))?,
            )
        } else {
            None
        };
        let data = ui
            .into_uploaded(|ui| surface::hud_upload(device, ui))
            .map_err(unsupported)?;
        let mut upload = None;
        if let Some((memory, mut staging)) = font {
            let bitmap = staging.bitmap(target.format(), []).map_err(fault)?;
            self.font = Some((bitmap, memory));
            upload = Some(staging.into_charge());
        }
        paint(&data, &self.font);
        if let Some(memory) = memory {
            self.monitor = Some(MonitorImage {
                size: display,
                data,
                _memory: memory,
            });
        }
        Ok(Some(OverlayFrame {
            _draw: [vertices, lookup, charge],
            _font_upload: upload,
        }))
    }
}

// wgpu retains submitted resources. Keep their budget reservations until
// the GPU completes, even when the CPU has moved on to the next tick.
#[cfg(windows)]
struct Submitted<'a> {
    tick: i32,
    _dynamic: [Reservation<'a>; 2],
    _hud: [Reservation<'a>; 2],
    _bitmap: Option<Reservation<'a>>,
    _shadows: Option<(Reservation<'a>, Reservation<'a>)>,
    _screens: screen::Frame<'a>,
    _surfaces: surfaces::Frame<'a>,
    _overlay: Option<OverlayFrame<'a>>,
}

pub(super) struct Scene<'a> {
    #[cfg(windows)]
    art: &'a Artwork,
    #[cfg(windows)]
    menu: Option<Box<crate::launcher::Playing>>,
    #[cfg(windows)]
    menu_rows: Option<(Vec<canvas::Quad>, Reservation<'a>)>,
    #[cfg(windows)]
    hint: Option<Instant>,
    #[cfg(windows)]
    submitted: Option<Submitted<'a>>,
    #[cfg(windows)]
    recording_room: Option<usize>,
    #[cfg(windows)]
    prompt: Option<Prompt>,
    #[cfg(windows)]
    mouse_notice: Option<Prompt>,
    #[cfg(windows)]
    overlay: Overlay<'a>,
    #[cfg(windows)]
    monitor: Option<monitor::Monitor>,
    generation: Generation,
    assets: Vec<Retained<'a>>,
    atlases: Vec<canvas::AtlasInfo>,
    skies: Vec<w::TextureView>,
    sky_renderer: Option<sky::Renderer>,
    _image_directory: Reservation<'a>,
    budgets: &'a Budgets,
    device: w::Device,
    queue: w::Queue,
    bitmap: Option<(Bitmap, Reservation<'a>, Reservation<'a>)>,
    effects: effects::Installed<'a>,
    blit: Blit,
    sampling: Sampling,
    upscale: Option<Blit>,
    attachments: Option<Attachments<'a>>,
    format: w::TextureFormat,
    hdr_copy: bool,
    display_only: bool,
    scale: Scale,
    capture: Option<capture::Request>,
    report: Value,
    submissions: u64,
    resize_deferred: bool,
    #[cfg(test)]
    capture_work: [usize; 2], // readback layouts, completion channels
    origin: Instant,
}

impl<'a> Scene<'a> {
    #[cfg(windows)]
    fn present_pointer(
        &mut self,
        seats: &mut super::local::Seats,
        window: &Arc<Window>,
        views: &[View],
    ) {
        // Keep the notice visible even in fullscreen, separate from ready-up.
        let pointer = seats.present_pointer(window, views);
        let hint = self.menu.is_some()
            && self.menu_rows.is_none()
            && self.hint.get_or_insert_with(Instant::now).elapsed() < Duration::from_secs(4);
        let text = pointer.or_else(|| {
            (hint && self.monitor.as_ref().is_none_or(|m| m.quads.is_empty()))
                .then(|| seats.menu_hint())
        });
        if let Some(text) = text {
            self.mouse_notice
                .get_or_insert_with(|| Prompt {
                    text,
                    players: vec![],
                    footer: [50, 12, 300, 24],
                })
                .text = text;
        } else {
            self.mouse_notice = None;
        }
    }

    pub(super) fn offscreen(
        asset: &'a mut Artwork,
        budgets: &'a Budgets,
        generation: Generation,
    ) -> Result<Self> {
        Self::offscreen_target(asset, budgets, generation, Target::Standard)
    }

    fn offscreen_target(
        asset: &'a mut Artwork,
        budgets: &'a Budgets,
        generation: Generation,
        target: Target,
    ) -> Result<Self> {
        #[cfg(test)]
        crate::compile_tests::device_boundary();
        let mut desc = w::InstanceDescriptor::new_without_display_handle();
        desc.backends = desc.backends.with_env();
        let instance = w::Instance::new(desc);
        Self::open_target(&instance, None, asset, budgets, true, generation, target)
            .map(|(scene, _)| scene)
    }

    // Consume the sample synchronously. Only the diagnostic rectangle projection
    // survives the drain, never a queue of replayable predicted commands.
    pub(super) fn check_views(
        &mut self,
        tick: i32,
        predicted: bool,
        views: Vec<View>,
        dir: &Path,
        artifacts: &mut Vec<Value>,
    ) -> Result<Vec<View>> {
        let mut frame = self.generation.record(tick, views);
        frame.predicted = predicted;
        self.frame(
            &frame,
            CHECK_SIZES[0],
            None,
            &mut Proof {
                check: true,
                dir,
                artifacts,
            },
        )?;
        Ok(frame.views)
    }

    pub(super) fn finish(self) -> Value {
        self.report
    }

    #[cfg(test)]
    fn open(
        instance: &w::Instance,
        surface: Option<w::Surface<'static>>,
        rom: &'a mut Artwork,
        budgets: &'a Budgets,
        check: bool,
        generation: Generation,
    ) -> Result<(Self, Option<Display>)> {
        Self::open_target(
            instance,
            surface,
            rom,
            budgets,
            check,
            generation,
            Target::Standard,
        )
    }

    fn open_target(
        instance: &w::Instance,
        surface: Option<w::Surface<'static>>,
        rom: &'a mut Artwork,
        budgets: &'a Budgets,
        check: bool,
        generation: Generation,
        target: Target,
    ) -> Result<(Self, Option<Display>)> {
        if rom.uploaded() {
            return Err(fault("stale_installation"));
        }
        let observe = matches!(target, Target::CheckTexture);
        let display_only = matches!(target, Target::Display);
        let requested = target.samples();
        let selected = match (&target, surface.as_ref()) {
            #[cfg(windows)]
            (Target::Live(live), Some(window)) => crate::video::open(
                instance,
                window,
                &live.settings,
                generation.failure_callback(),
            ),
            _ => surface::select_scene_device(
                instance,
                surface.as_ref(),
                check,
                matches!(&target, Target::Capture(request) if request.software()),
                requested,
                generation.failure_callback(),
            ),
        };
        let (adapter, device, queue) = selected.map_err(|reason| {
            let mut error = unsupported(reason);
            if let Target::Capture(request) = &target
                && let Some(hint) = request.adapter_help(reason)
            {
                error.detail = Some(format!("{}. {hint}", request.resources(0)));
            }
            error
        })?;
        let info = adapter.get_info();
        let samples = surface::scene_samples(&adapter, requested);
        let sampling = Sampling {
            requested,
            supported: samples,
            pressure: None,
        };
        #[cfg(windows)]
        let monitor = match &target {
            Target::Live(live) if surface.is_some() => {
                Some(monitor::Monitor::new(live, &info, &device, &queue))
            }
            _ => None,
        };
        let display = surface
            .map(|s| {
                Display::unconfigured(&adapter, device.clone(), queue.clone(), s, [1, 1], check)
                    .map_err(unsupported)
            })
            .transpose()?;
        let format = display
            .as_ref()
            .map_or(w::TextureFormat::Bgra8UnormSrgb, Display::format);
        let uses = |f| adapter.get_texture_format_features(f).allowed_usages;
        formats(format, uses)?;
        if check && !uses(format).contains(U::COPY_SRC) {
            return Err(unsupported("output_copy"));
        }

        let sky_names = rom.sky_names().count();
        let sky_count = rom.sky_layers().filter(|row| row.3.is_none()).count();
        let before = if observe
            && info.backend == w::Backend::Vulkan
            && (rom.mesh().is_some() || sky_count != 0)
        {
            mesh_allocations(&device, 0, 0, 0)
        } else {
            None
        };
        let begin = Instant::now();
        let decoded = rom.upload_bytes();
        let count = rom.atlases().len();
        let originals = rom.mesh_count();
        let extra = rom.material_view_count();
        let directory = budgets
            .reserve(
                Pool::Resident,
                count * (size_of::<canvas::AtlasInfo>() + size_of::<w::BindGroup>())
                    + extra * size_of::<Retained>()
                    + sky_names * size_of::<w::TextureView>(),
            )
            .map_err(|_| unsupported("bitmap_resident"))?;
        let mut skies = Vec::new();
        skies
            .try_reserve_exact(sky_names)
            .map_err(|_| unsupported("sky_resident"))?;
        let (sky_bytes, sky_staging) = upload_skies(rom, &device, &queue, budgets, &mut skies)?;
        let mut assets: Vec<Retained<'_>> = Vec::new();
        assets
            .try_reserve_exact(originals + extra)
            .map_err(|_| unsupported("mesh_staging"))?;
        let images = ax_core::cartridge::ImageScope::default();
        let mut uploads = surface::MeshUploads::new(
            &device,
            &queue,
            budgets,
            uses(w::TextureFormat::Rgba8Unorm),
            ax_graphics::Skinning::Animated,
            &images,
            || rom.draw_meshes().map(|(_, mesh, _)| mesh),
        )
        .map_err(unsupported)?;
        uploads.pipelines = uploads.pipelines.with_samples(samples);
        for (source, mut asset, opaque) in rom.draw_meshes() {
            if opaque {
                // Coverage uses >= in the color and shadow passes. The zero
                // threshold accepts even fully transparent shared texels.
                asset
                    .material
                    .as_mut()
                    .expect("saved material")
                    .alpha_cutoff = Some(0.);
            }
            let part = uploads
                .upload(&asset, assets.len(), |i| &assets[i].part)
                .map_err(unsupported)?;
            assets.push(Retained {
                part,
                skin_part: asset.skin_part.map(|part| part as u32),
                source,
                skin: None,
            });
        }
        let sky_renderer = (!skies.is_empty()).then(|| uploads.pipelines.sky_renderer());
        let mut atlases = Vec::new();
        atlases
            .try_reserve_exact(count)
            .map_err(|_| unsupported("bitmap_resident"))?;
        for atlas in rom.atlases() {
            let [w, h] = atlas.size;
            if w.max(h) > device.limits().max_texture_dimension_2d {
                return Err(unsupported("atlas_dimensions"));
            }
            atlases.push(atlas.info());
        }
        let blit = target.blit(&device, format);
        #[cfg(windows)]
        let (menu, target) = match target {
            Target::Live(live) => (live.menu, Target::Standard),
            other => (None, other),
        };
        let capture = match target {
            Target::Capture(request) => Some(request),
            _ => None,
        };
        let color_pipelines = uploads.pipelines.variant_count() * (1 + usize::from(samples > 1));
        let mut report = json!({"adapter": info.name,"device_type":format!("{:?}",info.device_type), "backend":format!("{:?}",info.backend), "driver":info.driver, "driver_info":info.driver_info,
            "format":format!("{format:?}"), "depth":format!("{DEPTH:?}"), "hdr":format!("{HDR:?}"), "samples":samples,
            "image_bytes":uploads.image_bytes, "image_staging":uploads.image_staging, "image_uploads":uploads.image_uploads,
            "mesh_assets":assets.len(), "mesh_pipelines":color_pipelines, "blend_pipelines":color_pipelines,
            "shadow_pipelines":uploads.pipelines.variant_count(),
            "mesh_uploads":uploads.mesh_uploads, "mesh_bytes":uploads.mesh_bytes, "upload_charges":usage(budgets), "setup_us":begin.elapsed().as_micros()});
        if requested > 1 {
            report["requested_samples"] = json!(requested);
            report["sample_fallback"] = json!(sampling.fallback());
        }
        if uploads.pipelines.material_bytes() != 0 {
            report["material_bytes"] = json!(uploads.pipelines.material_bytes());
        }
        if sky_count != 0 {
            report["skies"] = json!({"uploads":sky_count,"bytes":sky_bytes,"staging":sky_staging});
        }
        if let Some(before) = before
            && let Some(pending) = mesh_allocations(
                &device,
                uploads.mesh_uploads,
                uploads.image_uploads,
                sky_count,
            )
        {
            report["mesh_allocations"] = json!({"before":before, "pending":pending});
        }
        let staging = uploads.submit();
        surface::drain(&device).map_err(fault)?;
        drop(staging);
        // Keep the ordinary bitmap's existing reservation ahead of optional
        // bindings. Games without atlases still upload on their first HUD.
        let bitmap = if atlases.is_empty() {
            None
        } else {
            let resident = budgets
                .reserve(Pool::Resident, canvas::TEXTURE_BYTES)
                .map_err(|_| unsupported("bitmap_resident"))?;
            let graphics = budgets
                .reserve(Pool::PlannedGraphics, canvas::TEXTURE_BYTES)
                .map_err(|_| unsupported("frame_memory"))?;
            Some((resident, graphics))
        };
        let effects = effects::Installed::open(
            rom,
            budgets,
            &device,
            &info,
            format,
            uses(format).contains(U::TEXTURE_BINDING),
            &mut report,
        );
        let bitmap = if let Some((resident, graphics)) = bitmap {
            let bitmap = surface::Staging::for_bitmap(&device, &queue, budgets, rom.atlases())
                .map_err(unsupported)?
                .install_canvas(format, rom.atlases(), effects.active())
                .map_err(fault)?;
            Some((bitmap, resident, graphics))
        } else {
            None
        };
        generation.check_device(&report, None)?;
        rom.finish_upload();
        report["cpu_artwork"] =
            json!({"decoded":decoded,"retained":rom.upload_bytes(),"atlases_uploaded":count});
        for (retained, skin) in assets.iter_mut().zip(rom.playback_skins()) {
            retained.skin = skin;
        }
        for i in originals..assets.len() {
            assets[i].skin = assets[assets[i].source].skin;
        }
        let scene = Self {
            #[cfg(windows)]
            art: rom,
            #[cfg(windows)]
            menu,
            #[cfg(windows)]
            menu_rows: None,
            #[cfg(windows)]
            hint: None,
            #[cfg(windows)]
            submitted: None,
            #[cfg(windows)]
            recording_room: None,
            #[cfg(windows)]
            prompt: None,
            #[cfg(windows)]
            mouse_notice: None,
            #[cfg(windows)]
            overlay: Overlay::default(),
            #[cfg(windows)]
            monitor,
            atlases,
            skies,
            sky_renderer,
            _image_directory: directory,
            assets,
            budgets,
            device,
            queue,
            generation,
            bitmap,
            effects,
            capture,
            hdr_copy: uses(HDR).contains(U::COPY_SRC),
            display_only,
            scale: Scale::Integer,
            blit,
            sampling,
            upscale: None,
            attachments: None,
            format,
            report,
            submissions: 0,
            resize_deferred: false,
            #[cfg(test)]
            capture_work: [0; 2],
            origin: Instant::now(),
        };
        Ok((scene, display))
    }

    fn drain(&self) -> Result<()> {
        let start = Instant::now();
        surface::drain(&self.device).map_err(|reason| {
            Failure::host(reason, "graphics")
                .phase("presentation")
                .detail(format!(
                    "GPU wait failed after {} ms (limit {} s per wait) on {}.",
                    start.elapsed().as_millis(),
                    surface::GPU_WAIT.as_secs(),
                    adapter_label(&self.report)
                ))
        })?;
        self.generation
            .check_device(&self.report, Some(self.submissions))
    }

    fn compatible(&self, a: &Command<'_>, b: &Command<'_>) -> bool {
        let first = &self.assets[a.draw.asset];
        a.order == b.order
            && a.draw.shader() == b.draw.shader()
            // Clipping can leave a gap even between aliases. Never merge a
            // shared pose into its neighbor: other parts use its exact slice.
            && (!first.part.weighted
                || (first.skin_part.is_none()
                    && a.palette_start as usize + first.joints() == b.palette_start as usize))
            && (a.draw.asset == b.draw.asset || first.compatible(&self.assets[b.draw.asset]))
    }

    fn prepare_views<'v>(
        &self,
        views: &'v [View],
        size: [u32; 2],
        display: [u32; 2],
        palette_bytes: usize,
    ) -> Result<PreparedViews<'v>> {
        let mut cameras = [(Vec3::ZERO, Mat4::IDENTITY); MAX_SLOTS];
        let mut clusters = std::array::from_fn(|_| None);
        let mut cluster_build = Duration::ZERO;
        let mut layers = [ViewLayers::default(); MAX_SLOTS];
        let mut palettes = Vec::with_capacity(palette_bytes / 64);
        let mut last_pose = None;
        let mut commands: Vec<Command<'v>> =
            Vec::with_capacity(views.iter().map(|v| v.meshes.len()).sum());
        let layout = Viewports::for_views(views);
        for (i, view) in views.iter().enumerate() {
            let [_, _, width, height] = layout.rect(size, i);
            let [_, _, w, h] = layout.rect(display, i);
            cameras[i] = View::camera_transform(view.camera, [w, h])
                .ok_or_else(|| unsupported("camera_range"))?;
            if !view.meshes.is_empty() && !view.local_lights.is_empty() {
                let [.., near, far] = view.camera.unwrap_or(View::DEFAULT_CAMERA);
                let start = Instant::now();
                clusters[i] = Some(Clusters::new(
                    &view.local_lights,
                    cameras[i].1,
                    [width, height],
                    near,
                    far,
                ));
                cluster_build += start.elapsed();
            }
            let start = commands.len();
            let mut next = 0;
            let mut seen = [0u64; 64];
            for draw in &view.meshes {
                let retained = &self.assets[draw.asset];
                let (sample, joint) = retained.placement(&mut next)?;
                if let Some(skin) = sample {
                    append_pose(
                        skin,
                        retained.source,
                        draw,
                        &view.joints,
                        &mut palettes,
                        &mut last_pose,
                    )?;
                }
                let palette_start = palettes.len() - retained.skin.map_or(0, |s| s.joint_count())
                    + joint.unwrap_or(0);
                let pose = &palettes[palette_start..][..retained.joints()];
                let (origin, basis) = retained.transform(draw, &palettes, palette_start);
                let (camera, coverage) = retained
                    .part
                    .footprint
                    .project(
                        cameras[i].1,
                        origin,
                        basis,
                        pose,
                        (draw.shader().is_some()
                            || (view.meshes.len() > 2 && retained.skin.is_none()))
                        .then_some([width, height]),
                    )
                    .map_err(unsupported)?;

                // Join the most recent compatible run only if every crossed
                // draw is disjoint. Never cross a pose (palette order), a
                // view boundary, or a potential depth tie.
                let command = Command {
                    draw,
                    camera,
                    casters: 0,
                    caster_area: 0,
                    palette_start: palette_start as u32,
                    coverage,
                    order: retained
                        .part
                        .order(
                            if draw.rgb.is_none() {
                                retained.part.mesh.material().1
                            } else {
                                draw.color_surface()
                            },
                            cameras[i].1,
                            origin,
                            basis,
                            pose,
                        )
                        .map_err(unsupported)?,
                };
                layers[i].include(command.order);
                let mut slot = commands.len();
                // A first use cannot join a run. Aliases share an upload owner.
                // If two owners share a bit, fall back to the normal scan.
                let bucket = retained.part.geometry_owner % (64 * seen.len());
                let bit = 1u64 << (bucket % 64);
                let word = &mut seen[bucket / 64];
                let repeated = *word & bit != 0;
                *word |= bit;
                if repeated && retained.skin.is_none() {
                    for j in (start..commands.len()).rev() {
                        let prev = &commands[j];
                        if self.compatible(prev, &command) {
                            slot = j + 1;
                            break;
                        }
                        // Opaque paint runs first, then layers by depth.
                        // A depth tie keeps solids ahead of blended draws.
                        if self.assets[prev.draw.asset].skin.is_some()
                            || (prev.order.blended == command.order.blended
                                && prev.overlaps(&command))
                        {
                            break;
                        }
                    }
                }
                commands.insert(slot, command);
            }
            if layers[i].transmitting != 0 && layers[i].blended != 0 {
                let rows = &mut commands[start..];
                // The first sorted pane sets the backdrop copy boundary for
                // every pane. Even a clipped one can exclude intervening
                // blended layers from the copy used by a visible pane.
                if rows.iter().any(|c| c.camera && c.order.transmission) {
                    for row in rows {
                        row.camera |= row.order.transmission;
                    }
                }
            }
        }
        Ok(PreparedViews {
            views,
            cameras,
            clusters,
            cluster_build,
            palettes,
            commands,
            layers,
        })
    }

    fn instances(
        &self,
        commands: &mut [Command<'_>],
        palettes: &[[f32; 16]],
        extended: bool,
        depth: bool,
    ) -> Result<(Vec<Draw>, Vec<Surface>)> {
        let mut draws = Vec::with_capacity(commands.len());
        let mut surfaces = Vec::with_capacity(if extended { commands.len() } else { 0 });
        for i in 0..commands.len() {
            let command = &commands[i];
            let upload = command.camera || (depth && command.casters != 0);
            let draw = command.draw;
            let retained = &self.assets[draw.asset];
            let (offset, basis) =
                retained.transform(draw, palettes, command.palette_start as usize);
            let s = draw.color_surface();
            if !s.glow.is_finite() || s.glow < 0. {
                return Err(fault("material"));
            }
            let mut placed = if let Some(rgb) = draw.rgb {
                let color = Draw::rgb24(rgb);
                if extended {
                    if !(0.0..=1.).contains(&s.opacity)
                        || !(0.0..=1.).contains(&s.ao)
                        || s.flags & !(Surface::VERTEX_COLOR | Surface::ADDITIVE) != 0
                        || !s.emissive.into_iter().all(|v| v.is_finite() && v >= 0.)
                        || s.maps
                            .into_iter()
                            .any(|id| u32::from(id) > retained.part.mesh.image_layers())
                    {
                        return Err(fault("material"));
                    }
                    if upload {
                        surfaces.push(retained.part.draw_surface(s));
                    }
                }
                if let Some([rough, metal, spec]) = draw.standard {
                    let material = Material::standard(color, rough, metal, spec)
                        .ok_or_else(|| fault("material"))?;
                    Draw::at(offset, material)
                } else {
                    Draw::unlit(offset, color)
                }
            } else {
                if !upload {
                    continue;
                }
                let (mut material, mut surface) = retained.part.mesh.material();
                if let Some(factors) = draw.factors {
                    material = material.tinted(factors.tint);
                    surface.emissive = surface.emissive.map(|v| v * factors.emission_scale);
                }
                surface.glow = s.glow;
                surface.source = s.source;
                surfaces.push(retained.part.draw_surface(surface));
                Draw::at(offset, material)
            };
            // Preserve material validation above and the sampled palette
            // addresses. Compact only the GPU stream, in submission order.
            if upload {
                if draws.len() != i {
                    commands.swap(i, draws.len());
                }
                placed.basis = basis.to_cols_array();
                draws.push(placed);
            }
        }
        Ok((draws, surfaces))
    }

    // Both sinks record exactly this sequence. Reuse the cleared scratch targets
    // across views, preserving only the previously blitted output rectangles.
    fn record_views(
        &self,
        encoder: &mut w::CommandEncoder,
        targets: ViewTargets<'_, 'a>,
        plan: &mut PreparedViews<'_>,
        size: [u32; 2],
        mesh_queries: Option<&w::QuerySet>,
        hdr: Option<(&w::Buffer, u32)>,
    ) -> Result<MeshStats> {
        let device = &self.device;
        let ViewTargets {
            output,
            scene: target,
            shadows,
            screens,
            surfaces: effects,
            hdr_output,
        } = targets;
        let views = plan.views;
        let mut commands = plan.commands.as_mut_slice();
        let layout = Viewports::for_views(views);
        let [span, rows] = layout.extent(size);
        let source = self.blit.source(device, &target.color);
        let processed = hdr_output.map(|image| self.blit.source(device, image));
        let mut stats = MeshStats::default();
        for (i, view) in views.iter().enumerate() {
            let [left, top, visible, height] = layout.rect(size, i);
            target.viewport = [visible, height];
            let (eye, clip) = plan.cameras[i];
            let extended = has_overrides(view);
            if let Some(set) = mesh_queries {
                encoder.write_timestamp(set, 1 + 2 * i as u32);
            }
            let mesh_view = MeshView {
                clip,
                eye,
                lights: view
                    .lights
                    .unwrap_or_else(|| ax_graphics::Lights::daylight(glam::Mat3::IDENTITY)),
                lit: true,
            };
            let (recorded, rest) = commands.split_at_mut(view.meshes.len());
            commands = rest;
            let shadow = shadows.view(i);
            let depth = shadow.is_some() && shadows.needs_depth(i);
            let mut streams = MeshStreams::default();
            let (draws, surfaces) = self.instances(recorded, &plan.palettes, extended, depth)?;
            let visible_commands = &recorded[..draws.len()];
            if plan.layers[i].queued != 0 {
                plan.layers[i] = ViewLayers::default();
                for cmd in visible_commands.iter().filter(|c| c.camera) {
                    plan.layers[i].include(cmd.order);
                }
            }
            streams.upload(device, &draws, &surfaces);
            let groups =
                || visible_commands.chunk_by(|a, b| a.camera == b.camera && self.compatible(a, b));
            let start = effects.len();
            if !view.effects.surfaces.is_empty() {
                effects.prepare(
                    self,
                    i,
                    mesh_view,
                    (target.samples(), depth),
                    groups(),
                    view,
                );
            }
            let mut hooks = effects.bindings(start).peekable();
            let mut batches = groups().enumerate().map(|(index, batch)| {
                let first = &self.assets[batch[0].draw.asset];
                let poses = batch[0].pose(&plan.palettes, first.joints() * batch.len());
                streams
                    .batch(
                        device,
                        &first.part.renderer,
                        &first.part.mesh,
                        (batch.len(), poses),
                        batch[0].order,
                    )
                    .with_effect(
                        hooks
                            .next_if(|(key, _)| *key == index)
                            .map(|(_, draw)| draw),
                    )
            });
            // Stream ordinary draws directly. Only retain GPU buffer handles
            // when we need to replay the same batches from the lights.
            let mut retained = Vec::new();
            if let Some((maps, lights)) = shadow
                && shadows.needs_depth(i)
            {
                retained.reserve_exact(visible_commands.len());
                retained.extend(batches.by_ref());
                for (layer, &projection) in lights.projections().iter().enumerate() {
                    let mut pass = MeshPass::shadow(device, encoder, maps, layer, projection);
                    shadows::submit(&mut pass, &retained, visible_commands, layer);
                    stats += pass.finish();
                }
            }
            let selected = mesh_view.lights.sky_index();
            stats += MeshPass::forward(
                device,
                encoder,
                target,
                mesh_view,
                plan.layers[i],
                |pass| -> Result<()> {
                    if let Some(index) = selected {
                        let map = self.skies.get(index).ok_or_else(|| fault("unknown_sky"))?;
                        pass.sky(self.sky_renderer.as_ref().expect("uploaded sky"), map);
                    }
                    if !visible_commands.is_empty() {
                        pass.lighting(plan.clusters[i].as_ref(), shadow, view.fog);
                    }
                    let mut rows = visible_commands;
                    for batch in retained.into_iter().chain(batches) {
                        if rows[0].camera {
                            pass.submit(&batch);
                        }
                        rows = &rows[batch.instance_count()..];
                    }
                    Ok(())
                },
            )?;
            stats += streams.finish();
            if let Some(set) = mesh_queries {
                encoder.write_timestamp(set, 2 + 2 * i as u32);
            }
            // Forward (including glass) has completed its final resolve. The
            // effect reads only that finished image and writes fresh pixels.
            let (image, tone_input) = if let Some(draw) = screens.hdr(i) {
                let dest = hdr_output.expect("admitted HDR stage");
                let mut pass = encoder.begin_render_pass(&w::RenderPassDescriptor {
                    label: Some("AX HDR effect"),
                    color_attachments: &[Some(attachment(dest, w::Color::BLACK))],
                    ..Default::default()
                });
                draw.draw(device, &mut pass, &target.color);
                (dest, processed.as_ref().unwrap())
            } else {
                (&target.color, &source)
            };
            // Copy before the next view clears this same scene attachment.
            if let Some((buffer, stride)) = hdr {
                let color = image.texture();
                encoder.copy_texture_to_buffer(
                    color.as_image_copy(),
                    w::TexelCopyBufferInfo {
                        buffer,
                        layout: w::TexelCopyBufferLayout {
                            offset: i as u64 * u64::from(color.height()) * u64::from(stride),
                            bytes_per_row: Some(stride),
                            ..Default::default()
                        },
                    },
                    color.size(),
                );
            }
            let mut color = attachment(output, w::Color::BLACK);
            if i != 0 {
                color.ops.load = w::LoadOp::Load;
            }
            let mut pass = encoder.begin_render_pass(&w::RenderPassDescriptor {
                color_attachments: &[Some(color)],
                ..Default::default()
            });
            // Blit one-to-one. Crop unused edges of the shared scratch.
            pass.set_scissor_rect(left, top, visible, height);
            self.blit.draw(
                &mut pass,
                tone_input,
                [left as f32, top as f32, span as f32, rows as f32],
            );
        }
        Ok(stats)
    }

    fn reports_frames(&self) -> bool {
        #[cfg(windows)]
        if self.monitor.is_some() {
            return false;
        }
        true
    }

    #[cfg(windows)]
    fn retire(&mut self) -> Result<Duration> {
        let Some(submitted) = self.submitted.take() else {
            return Ok(Duration::ZERO);
        };
        let start = Instant::now();
        self.drain().map_err(|e| e.at(submitted.tick))?;
        Ok(start.elapsed())
    }

    fn frame(
        &mut self,
        frame: &Recording,
        display: [u32; 2],
        mut native: Option<(&Window, &mut Native<'a>)>,
        proof: &mut Proof,
    ) -> Result<()> {
        if !frame.owner.ptr_eq(&Arc::downgrade(&self.generation.0)) {
            return Err(fault("stale_recording").at(frame.tick));
        }
        // Retire before allocating or resizing the next frame. A previous
        // submission must never change admission or shadow quality.
        #[cfg(windows)]
        let prior_wait = self.retire()?;
        // Only interactive presentation may reduce resolution. The recorded
        // Game views, cameras and input geometry stay at the requested size.
        let interactive = native.is_some() && !proof.check;
        self.sampling.pressure = self.sampling.pressure.filter(|&size| size == display);
        let mut divisor = 1;
        let mut fallback = None;
        let before = self.submissions;
        loop {
            let sink = native.as_mut().map(|(window, n)| (*window, &mut **n));
            match self
                .render(
                    frame,
                    display,
                    divisor,
                    sink,
                    proof,
                    #[cfg(windows)]
                    prior_wait,
                )
                .map_err(|e| e.at(frame.tick))
            {
                Ok(()) => {
                    if self.submissions == before {
                        return Ok(());
                    }
                    self.resize_deferred = false;
                    #[cfg(windows)]
                    if let Some(monitor) = &mut self.monitor {
                        monitor.resolution_fallback = fallback;
                        monitor.sampling = Some(self.sampling);
                    }
                    if self.reports_frames()
                        && let Some(reason) = fallback
                    {
                        let last = &mut self.report["last_frame"];
                        last["fallback_reason"] = json!(reason);
                        self.report["last_fallback"] = json!({
                            "submission": self.submissions, "tick": frame.tick, "reason": reason,
                            "size": display, "render_size": display.map(|v| v.div_ceil(divisor)),
                        });
                    }
                    return Ok(());
                }
                Err(err) if interactive => {
                    // Discard optional display storage before reducing the
                    // game's resolution on a tight device.
                    #[cfg(windows)]
                    if err.reason == "target_memory" && self.overlay.monitor.take().is_some() {
                        continue;
                    }
                    if self.sampling.try_single(display, err.reason) {
                        continue;
                    }
                    let smaller = display.map(|v| v.div_ceil(divisor * 2));
                    if matches!(err.reason, "bitmap_staging" | "target_memory")
                        && Viewports::for_views(&frame.views).fits(smaller)
                        && smaller != display.map(|v| v.div_ceil(divisor))
                    {
                        fallback = Some(err.reason);
                        divisor *= 2;
                        continue;
                    }
                    // One redraw per submitted picture. A continuing drag
                    // can change size before every redraw.
                    if let Some((window, surface)) = native.as_ref()
                        && before != 0
                        && !self.resize_deferred
                        && (surface.reconfigure
                            || surface
                                .output
                                .as_ref()
                                .is_some_and(|(old, _)| *old != display))
                        && matches!(
                            err.reason,
                            "frame_memory" | "bitmap_staging" | "target_memory"
                        )
                    {
                        self.resize_deferred = true;
                        window.request_redraw();
                        if self.reports_frames() {
                            self.report["refused_resize"] = json!(display);
                            self.report["refused_tick"] = json!(frame.tick);
                            self.report["resize_reason"] = json!(err.reason);
                            self.report["refused_work"] = json!(err.detail);
                        }
                        return Ok(());
                    }
                    return Err(err);
                }
                Err(err) => return Err(err),
            }
        }
    }

    fn render(
        &mut self,
        frame: &Recording,
        display: [u32; 2],
        divisor: u32,
        native: Option<(&Window, &mut Native<'a>)>,
        proof: &mut Proof,
        #[cfg(windows)] prior_wait: Duration,
    ) -> Result<()> {
        let views = &frame.views;
        #[cfg(windows)]
        let rendering = Instant::now();
        let presentation_ns = self.origin.elapsed().as_nanos();
        let size @ [width, height] = display.map(|v| v.div_ceil(divisor));
        let layout = Viewports::for_views(views);
        let count = layout.count;
        if count == 0
            || count > MAX_SLOTS
            || !layout.fits(size)
            || display[0].max(display[1]) > self.device.limits().max_texture_dimension_2d
        {
            return Err(unsupported("target_size"));
        }
        let [span, rows] = layout.extent(size);
        let pixels = span as usize * rows as usize;
        let instances: usize = views.iter().map(|view| view.meshes.len()).sum();
        let quads: usize = views.iter().map(|v| v.hud.len()).sum();
        let mut palette_bytes = 0usize;
        let mut view_uploads = 0;
        let mut sky_views = 0;
        let mut streams = 0;
        let mut largest_stream = 0;
        if instances != 0 && self.assets.is_empty() {
            return Err(Failure::rom("missing_mesh", "mesh").phase("presentation"));
        }
        for view in views {
            if has_sky(view) {
                sky_views += 1;
                view_uploads += usize::from(view.meshes.is_empty());
            }
            let bytes = view.meshes.len()
                * (size_of::<Draw>() + usize::from(has_overrides(view)) * size_of::<Surface>());
            streams += bytes;
            largest_stream = largest_stream.max(bytes);
            let mut stride = None;
            let mut next = 0;
            for d in &view.meshes {
                let retained = self
                    .assets
                    .get(d.asset)
                    .ok_or_else(|| fault("unknown_mesh"))?;
                let joints = retained.joints();
                if stride.replace(joints) != Some(joints) {
                    view_uploads += 1;
                }
                if let (Some(skin), _) = retained.placement(&mut next)? {
                    palette_bytes += skin.joint_count() * 64;
                }
            }
        }
        // One ordered HUD, including all views and both pixel and fitted ranges.
        let effects::Hud {
            frame: hud,
            effects,
            ledger,
            _plan,
            _bindings,
        } = self.hud(frame, display, size, layout, quads)?;
        let output = width as usize * height as usize * 4;
        let (standard, stride, padded, packing) = if proof.check {
            #[cfg(test)]
            {
                self.capture_work[0] += 1;
            }
            let stride = (width * 4).next_multiple_of(w::COPY_BYTES_PER_ROW_ALIGNMENT);
            let padded = stride as usize * height as usize;
            let packing = self
                .capture
                .as_ref()
                .map_or(0, |request| output + capture::png_limit(request.size));
            (frame.standard_draws(), stride, padded, packing)
        } else {
            (0, 0, 0, 0)
        };
        let (hdr_stride, hdr_bytes) = if proof.check
            && self.capture.as_ref().map_or(
                !self.display_only
                    && (standard != 0
                        || sky_views != 0
                        || views.iter().any(|v| {
                            v.effects
                                .screen
                                .iter()
                                .any(|e| e.stage == ax_core::cartridge::shader::ScreenStage::Hdr)
                        })),
                |r| r.texture.is_some(),
            ) {
            if !self.hdr_copy {
                return Err(unsupported("hdr_copy"));
            }
            let pitch = (span * 8).next_multiple_of(w::COPY_BYTES_PER_ROW_ALIGNMENT);
            (pitch, count * rows as usize * pitch as usize)
        } else {
            (0, 0)
        };
        let timed = self.capture.is_none()
            && proof.check
            && self
                .device
                .features()
                .contains(w::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS);
        let (mesh_queries, query_count, query_bytes) = if timed {
            let mesh = if palette_bytes != 0 || standard != 0 || sky_views != 0 {
                2 * count as u32
            } else {
                0
            };
            let total = 2 + mesh + u32::from(hud.bytes() != 0);
            (mesh, total, total as usize * 8)
        } else {
            (0, 0, 0)
        };
        let indices = self.capture.as_ref().and_then(|r| r.buffer.as_ref());
        let staging =
            hdr_bytes + padded + query_bytes + indices.map_or(0, |(_, _, len)| *len as usize);
        if palette_bytes > self.device.limits().max_storage_buffer_binding_size as usize {
            return Err(unsupported("palette_binding"));
        }
        let cluster_bytes: usize = views
            .iter()
            .filter(|v| !v.meshes.is_empty())
            .map(|v| Clusters::bytes(v.local_lights.len()))
            .sum();
        let shared = palette_bytes + cluster_bytes + view_uploads * MeshPass::VIEW_BYTES;
        let scene_bytes = shared + streams;
        let dynamic = scene_bytes + hud.planned_bytes();
        let reserve = |bytes| {
            self.budgets
                .reserve(Pool::PlannedGraphics, bytes)
                .map_err(|_| unsupported("frame_memory"))
        };
        let _graphics = reserve(dynamic)?;
        let temporary = shared + largest_stream + dynamic + instances * size_of::<Command<'_>>();
        let _temp = self
            .budgets
            // GPU staging, commands and palettes span the whole frame.
            // Only the CPU instance arrays are scoped to one view.
            .reserve(Pool::Temporary, temporary)
            .map_err(|_| {
                unsupported("frame_staging").detail(format!(
                    "Frame commands and uploads need {temporary} temporary bytes. {} available.",
                    self.budgets.remaining(Pool::Temporary)
                ))
            })?;
        // Admit the complete first upload before acquiring even a native target.
        let install = hud.planned_bytes() != 0 && self.bitmap.is_none();
        let charges = if install {
            let resident = self
                .budgets
                .reserve(Pool::Resident, canvas::TEXTURE_BYTES)
                .map_err(|_| unsupported("bitmap_resident"))?;
            let texture = reserve(canvas::TEXTURE_BYTES)?;
            Some((resident, texture))
        } else {
            None
        };
        let mut upload = install
            .then(|| surface::Staging::for_bitmap(&self.device, &self.queue, self.budgets, []))
            .transpose()
            .map_err(unsupported)?;
        let limit = self.device.limits().max_buffer_size;
        if staging as u64 > limit {
            return Err(unsupported("frame_staging").detail(format!(
                "Frame readback needs {staging} bytes. The device limit is {limit} bytes."
            )));
        }
        let begin = Instant::now();
        let mut plan = self.prepare_views(views, size, display, palette_bytes)?;
        // The forward pass releases its queued layers before the next view.
        let layers = plan.layers.iter().map(|l| l.queued).max().unwrap();
        let glass = plan.layers.iter().any(|l| l.transmitting != 0);
        let layer_bytes = layers * MeshPass::LAYER_BYTES;
        let _layers = self
            .budgets
            .reserve(Pool::Temporary, layer_bytes)
            .map_err(|_| {
                unsupported("frame_staging").detail(format!(
                    "Queued layers need {layer_bytes} temporary bytes. {} available.",
                    self.budgets.remaining(Pool::Temporary)
                ))
            })?;
        let mut mesh_plan_ns = begin.elapsed().as_nanos();
        let device = &self.device;
        // Allocate before acquiring the surface. Rejected attempts release
        // everything here without submitting, installing a HUD or ticking Game.
        let keep = native.is_some() && !proof.check;
        let intermediate = native.is_none() || divisor != 1;
        let display_bytes = |bytes| {
            self.budgets
                .reserve(Pool::Display, bytes)
                .map_err(|_| unsupported("target_size"))
        };
        let _capture = display_bytes(staging + packing + query_bytes)?;
        let samples = self.sampling.actual();
        // Drop incompatible attachments before allocating replacements.
        let reuse = self.attachments.take().filter(|a| {
            keep && a.size == size
                && a.display == display
                && a.layout == layout
                && a.scene.samples() == samples
                && (!glass || a.scene.has_backdrop())
        });
        let mut attachments = if let Some(a) = reuse {
            a
        } else {
            let edges = usize::from(divisor != 1) * count * Blit::REGION_BYTES;
            let memory = display_bytes(
                pixels * Targets::scene_bytes_per_pixel(glass, samples)
                    + usize::from(intermediate) * output
                    + edges,
            )?;
            let scene = if samples == 1 {
                surface::targets(device, [span, rows], hdr_bytes != 0, glass)
            } else {
                surface::scene_targets(device, [span, rows], hdr_bytes != 0, glass, samples)
            }
            .map_err(unsupported)?;
            let image = intermediate
                .then(|| {
                    let usage = if native.is_none() {
                        U::COPY_SRC
                    } else {
                        U::TEXTURE_BINDING
                    };
                    surface::allocate(device, || {
                        texture(device, size, self.format, U::RENDER_ATTACHMENT | usage)
                    })
                })
                .transpose()
                .map_err(unsupported)?;
            Attachments {
                size,
                display,
                layout,
                regions: None,
                scene,
                shadows: None,
                screen: screen::Scratch::default(),
                image,
                _memory: memory,
            }
        };
        attachments.screen.retain_requested(views);
        let readback = proof
            .check
            .then(|| {
                surface::allocate(device, || {
                    device.create_buffer(&w::BufferDescriptor {
                        label: None,
                        size: staging as u64,
                        usage: w::BufferUsages::COPY_DST | w::BufferUsages::MAP_READ,
                        mapped_at_creation: false,
                    })
                })
            })
            .transpose()
            .map_err(unsupported)?;
        let begin = Instant::now();
        let mut shadows = self.prepare_shadows(&mut plan, &mut attachments.shadows);
        mesh_plan_ns += begin.elapsed().as_nanos();
        #[cfg(windows)]
        let acquiring = Instant::now();
        let surface = if let Some((window, native)) = native {
            let Some(frame) = native
                .acquire(window, display, self.budgets)
                .map_err(fault)?
            else {
                return Ok(());
            };
            Some((window, frame))
        } else {
            None
        };
        #[cfg(windows)]
        let acquire = acquiring.elapsed();
        // Unmapping an initialized wgpu buffer queues a staging copy.
        // Skip all such uploads when the surface isn't ready to present.
        let hud_data = surface::hud_upload(device, &hud).map_err(unsupported)?;
        if divisor != 1 && attachments.regions.is_none() {
            attachments.regions = Some(region_buffer(device, display, size, layout)?);
        }
        let screens = self.screens(
            &mut attachments.screen,
            size,
            layout,
            views,
            ledger,
            hdr_bytes != 0,
        );
        let image = attachments
            .image
            .as_ref()
            .unwrap_or_else(|| &surface.as_ref().unwrap().1.texture);
        let output_view = image.create_view(&Default::default());
        let game_view = attachments.screen.display().unwrap_or(&output_view);
        let mut surfaces = surfaces::Frame::new(self.budgets, views, size, frame.tick);
        let mut encoder = device.create_command_encoder(&Default::default());
        #[cfg(windows)]
        if let Some(monitor) = &mut self.monitor {
            self.overlay.prepare_monitor(
                monitor,
                Instant::now(),
                self.mouse_notice.as_ref().map(|n| n.text),
            );
            monitor.begin(&mut encoder, self.submissions);
        }
        let queries = timed.then(|| {
            let set = device.create_query_set(&w::QuerySetDescriptor {
                label: None,
                ty: w::QueryType::Timestamp,
                count: query_count,
            });
            encoder.write_timestamp(&set, 0);
            set
        });
        let begin = Instant::now();
        let stats = self.record_views(
            &mut encoder,
            ViewTargets {
                output: game_view,
                scene: &mut attachments.scene,
                shadows: &shadows,
                screens: &screens,
                surfaces: &mut surfaces,
                hdr_output: attachments.screen.hdr(),
            },
            &mut plan,
            size,
            queries.as_ref().filter(|_| mesh_queries != 0),
            readback
                .as_ref()
                .filter(|_| hdr_bytes != 0)
                .map(|b| (b, hdr_stride)),
        )?;
        debug_assert!(stats.view_uploads <= view_uploads + shadows.uploads);
        debug_assert!(stats.upload_bytes <= scene_bytes + shadows.bytes);
        debug_assert!(stats.shadow_bytes <= shadows.bytes);
        if keep {
            shadows.remember(views, self.budgets);
        }
        let mesh_encode_ns = begin.elapsed().as_nanos();
        if let (Some((resident, graphics)), Some(upload)) = (charges, &mut upload) {
            self.bitmap = Some((
                upload
                    .stage_canvas(self.format, [], self.effects.active())
                    .map_err(fault)?,
                resident,
                graphics,
            ));
        }
        if let Some(set) = &queries
            && hud.bytes() != 0
        {
            encoder.write_timestamp(set, query_count - 2);
        }
        let begin = Instant::now();
        let batches = self.bitmap.as_ref().map_or(0, |(bitmap, _, _)| {
            bitmap.draw(device, &mut encoder, game_view, &hud_data)
        });
        if let Some(input) = attachments.screen.display() {
            self.display_effects(&mut encoder, &screens, layout, size, input, &output_view);
        }
        if let (Some(edges), Some((_, frame))) = (&attachments.regions, &surface) {
            let blit = self
                .upscale
                .get_or_insert_with(|| Blit::regions(device, self.format));
            let source = blit.source(device, &output_view);
            let view = frame.texture.create_view(&Default::default());
            let mut pass = encoder.begin_render_pass(&w::RenderPassDescriptor {
                color_attachments: &[Some(attachment(&view, w::Color::BLACK))],
                ..Default::default()
            });
            blit.draw_regions(&mut pass, &source, edges);
        }
        #[cfg(windows)]
        let _prompt = if let (Some(panel), Some((_, frame))) = (
            self.prompt
                .as_ref()
                .map(Panel::Message)
                .or_else(|| self.menu_rows.as_ref().map(|(q, _)| Panel::Controls(q)))
                .or_else(|| {
                    self.monitor
                        .as_ref()
                        .filter(|m| {
                            !m.quads.is_empty()
                                && (self.mouse_notice.is_none() || m.shows_connection())
                        })
                        .map(|m| Panel::Monitor(&m.quads))
                })
                .or_else(|| self.mouse_notice.as_ref().map(Panel::Message)),
            &surface,
        ) {
            let optional = matches!(panel, Panel::Monitor(_));
            let mut draw = |panel: Panel<'_>| {
                self.overlay.draw(
                    panel,
                    (device, &self.queue),
                    &mut encoder,
                    &frame.texture,
                    self.bitmap.as_ref().map(|(b, ..)| b),
                    self.budgets,
                )
            };
            match draw(panel) {
                Ok(guards) => guards,
                // Stats are optional. Never refuse a playable game or lower
                // its resolution to make room for the monitor.
                Err(e) if optional && e.status == "unsupported" => self
                    .mouse_notice
                    .as_ref()
                    .map(|notice| draw(Panel::Message(notice)))
                    .transpose()?
                    .flatten(),
                Err(e) => return Err(e),
            }
        } else {
            None
        };
        let encode_ns = begin.elapsed().as_nanos();
        if let Some(buffer) = &readback {
            if let Some(set) = queries {
                encoder.write_timestamp(&set, query_count - 1);
                let resolve = device.create_buffer(&w::BufferDescriptor {
                    label: None,
                    size: query_bytes as u64,
                    usage: w::BufferUsages::QUERY_RESOLVE | w::BufferUsages::COPY_SRC,
                    mapped_at_creation: false,
                });
                encoder.resolve_query_set(&set, 0..query_count, &resolve, 0);
                encoder.copy_buffer_to_buffer(
                    &resolve,
                    0,
                    buffer,
                    (hdr_bytes + padded) as u64,
                    query_bytes as u64,
                );
            }
            if let Some((_, offset, len)) = indices {
                let mesh = self.assets.first().ok_or_else(|| fault("indices"))?;
                encoder.copy_buffer_to_buffer(
                    mesh.part.mesh.index_buffer(),
                    *offset,
                    buffer,
                    (hdr_bytes + padded) as u64,
                    *len,
                );
            }
            encoder.copy_texture_to_buffer(
                image.as_image_copy(),
                w::TexelCopyBufferInfo {
                    buffer,
                    layout: w::TexelCopyBufferLayout {
                        offset: hdr_bytes as u64,
                        bytes_per_row: Some(stride),
                        ..Default::default()
                    },
                },
                image.size(),
            );
        }
        #[cfg(windows)]
        if let Some(monitor) = &self.monitor {
            monitor.resolve(&mut encoder);
        }
        let commands = encoder.finish();
        #[cfg(windows)]
        let cpu = rendering.elapsed().saturating_sub(acquire);
        let begin = Instant::now();
        self.queue.submit([commands]);
        let submit = begin.elapsed();
        let submit_ns = submit.as_nanos();
        self.submissions += 1;
        let presented = surface.is_some();
        #[cfg(windows)]
        let presenting = Instant::now();
        if let Some((window, frame)) = surface {
            window.pre_present_notify();
            self.queue.present(frame);
        }
        #[cfg(windows)]
        let now = Instant::now();
        #[cfg(windows)]
        if let Some(monitor) = &mut self.monitor {
            monitor.submitted();
        }
        let pending = readback.map(|buffer| {
            #[cfg(test)]
            {
                self.capture_work[1] += 1;
            }
            let rx = map_readback(&buffer);
            (buffer, rx)
        });
        #[cfg(windows)]
        let overlap = keep
            && self.monitor.is_some()
            && self
                .recording_room
                .is_some_and(|bytes| self.budgets.remaining(Pool::Temporary) >= bytes);
        #[cfg(not(windows))]
        let overlap = false;
        #[cfg(windows)]
        let waiting = Instant::now();
        if !overlap {
            self.drain()?;
        }
        // Only diagnostics consume a frame receipt. Interactive play keeps
        // numeric observations, never a JSON tree or copied pixel data.
        #[cfg(windows)]
        if let Some(monitor) = &mut self.monitor {
            if overlap {
                self.submitted = Some(Submitted {
                    tick: frame.tick,
                    _dynamic: [_graphics, _temp],
                    _hud: _plan,
                    _bitmap: upload.map(surface::Staging::into_charge),
                    _shadows: shadows.charges,
                    _screens: screens,
                    _surfaces: surfaces,
                    _overlay: _prompt,
                });
            }
            monitor.finish(
                now,
                monitor::Rendering {
                    size: display,
                    internal: size,
                    instances,
                    draws: stats.draws,
                    views: count,
                    cpu,
                    acquire,
                    submit,
                    present: now.duration_since(presenting),
                    wait: prior_wait + waiting.elapsed(),
                },
            );
            if keep {
                self.attachments = Some(attachments);
            }
            return Ok(());
        }
        // Report installation on the first frame, including transfers that
        // needed intermediate submissions before the scene was ready.
        let mesh_upload = self.submissions == 1 && !self.assets.is_empty();
        let glass_views = plan.layers.iter().filter(|l| l.transmitting != 0).count();
        let mut metrics = json!({"tick":frame.tick, "predicted":frame.predicted, "presentation_ns":presentation_ns,
            "canvas_scale": if self.scale == Scale::Fit { "fit" } else { "integer" },
            "draw_work":views.iter().map(|v| v.work_units).collect::<Vec<_>>(),
            "mesh_upload":mesh_upload,"palette_bytes":stats.palette_bytes,"mesh_plan_ns":mesh_plan_ns, "mesh_encode_ns":mesh_encode_ns,
            "uploaded_instances":stats.uploaded_instances,"shadow_draws":stats.shadow_draws,
            "mesh_batches":stats.batches, "instance_buffers":stats.instance_buffers, "palette_buffers":stats.palette_buffers,
            "size":display,"render_size":size,"views":count,"instances":instances,"mesh_passes":count+shadows.passes+glass_views,"blended_instances":&plan.layers.map(|l|l.blended)[..count],"pipeline_binds":stats.pipeline_binds,"view_uploads":stats.view_uploads,"indexed_draws":stats.draws,"bind_groups":stats.bind_groups+count+hud.bind_groups()+screens.bind_groups+surfaces.bind_groups+usize::from(divisor!=1),
            "submit_ns":submit_ns,"gpu_ns":null,"submission":self.submissions,"presented":presented,"frame_upload_bytes":stats.upload_bytes+hud.bytes()+hud.texel_bytes()+screens.uploaded+surfaces.uploaded,"charges":usage(self.budgets)});
        screens.report(&mut metrics);
        surfaces.report(&mut metrics, &self.effects);
        if glass {
            metrics["transmission"] = json!({"instances":&plan.layers.map(|l|l.transmitting)[..count],"passes":glass_views,"backdrop_bytes":pixels*8});
        }
        if sky_views != 0 {
            metrics["sky_draws"] = json!(sky_views);
        }
        if shadows.requested != 0 {
            metrics["shadows"] = shadows.report(count, stats.shadow_bytes);
        }
        drop(shadows);
        if proof.check && cluster_bytes != 0 {
            let usage = views
                .iter()
                .enumerate()
                .map(|(i, view)| {
                    let (entries, peak) = plan.clusters[i]
                        .as_ref()
                        .map_or((0, 0), Clusters::occupancy);
                    json!({"local":view.local_lights.len(), "assignments":entries, "peak":peak})
                })
                .collect::<Vec<_>>();
            metrics["clusters"] = json!({"bytes":stats.cluster_bytes, "build_ns":plan.cluster_build.as_nanos(), "views":usage});
        }
        if quads != 0 {
            metrics["hud"] = json!({"batches":batches,"instance_bytes":hud.bytes(),"planned_bytes":hud.planned_bytes(),"texture_upload":install,
                "texture_bytes":if self.bitmap.is_some() {canvas::TEXTURE_BYTES + self.atlases.iter().map(|a| a.size[0] as usize * a.size[1] as usize * 4).sum::<usize>()} else {0},
                "missing_sprite":hud.missing_sprite,"missing_font":hud.missing_font,"invalid_region":hud.invalid_region,
                "encode_ns":encode_ns,"gpu_ns":null});
            if let Some(effects) = effects {
                metrics["hud"]["effects"] = json!(effects);
            }
        }
        if let Some((buffer, rx)) = pending {
            map_ready(rx)?;
            let data = buffer
                .slice(..)
                .get_mapped_range()
                .map_err(|_| fault("mapped_range"))?;
            let (hdr, display) = data.split_at(hdr_bytes);
            let (pixels, times) = display.split_at(padded);
            if let Some(request) = &self.capture {
                request.publish(
                    proof,
                    (frame, self.submissions),
                    (hdr, pixels, times),
                    [stride, hdr_stride],
                    &mut self.report,
                )?;
                drop(data);
                buffer.unmap();
                self.report["last_frame"] = metrics;
                return Ok(());
            }
            if !hdr.is_empty() {
                let name = format!("frame-{}.rgba16f", self.submissions);
                files::publish_bytes(proof.dir, &name, hdr).map_err(|_| fault("frame_write"))?;
                metrics["standard_draws"] = json!(standard);
                let mut samples = [0usize; 9];
                for draw in views
                    .iter()
                    .flat_map(|v| &v.meshes)
                    .filter(|d| d.is_standard())
                {
                    let slots = if draw.rgb.is_none() {
                        self.assets[draw.asset].part.mesh.assigned_maps()
                    } else {
                        draw.color_surface().assigned_maps()
                    };
                    samples[slots] += 1;
                }
                // Always show the core slots, then any assigned extension maps.
                let bins = samples.iter().rposition(|&n| n > 0).unwrap_or(0).max(4) + 1;
                metrics["draws_by_map_count"] = json!(&samples[..bins]);
                metrics["hdr"] = json!({"path":name,"bytes":hdr.len(),"stride":hdr_stride,"sha256":files::hash(hdr)});
            }
            if timed {
                let stamp =
                    |i: u32| u64::from_le_bytes(times[8 * i as usize..][..8].try_into().unwrap());
                let duration = |from, to| {
                    let (start, end) = (stamp(from), stamp(to));
                    (end > start).then(|| {
                        ((end - start) as f64 * f64::from(self.queue.get_timestamp_period()))
                            .round() as u64
                    })
                };
                metrics["gpu_ns"] = json!(duration(0, query_count - 1));
                if mesh_queries != 0 {
                    metrics["mesh_pass_ns"] = json!(
                        (1..=mesh_queries)
                            .step_by(2)
                            .map(|i| duration(i, i + 1))
                            .collect::<Vec<_>>()
                    );
                }
                if batches != 0 {
                    metrics["hud"]["gpu_ns"] = json!(duration(query_count - 2, query_count - 1));
                }
            }
            // Write directly from the mapping. A padded 4K row must not
            // require another display-sized buffer just to omit its tail.
            use sha2::{Digest, Sha256};
            let mut hash = Sha256::new();
            let rows = pixels
                .chunks_exact(stride as usize)
                .map(|row| &row[..width as usize * 4])
                .inspect(|row| hash.update(row));
            let name = format!("frame-{}.raw", self.submissions);
            files::publish_parts(proof.dir, &name, rows).map_err(|_| fault("frame_write"))?;
            proof.artifacts.push(json!({"role":"mesh_check","path":name,"bytes":output,"sha256":format!("{:x}", hash.finalize()),"complete":true,"frame":metrics}));
            drop(data);
            buffer.unmap();
        }
        if keep {
            self.attachments = Some(attachments);
        }
        self.report["last_frame"] = metrics;
        Ok(())
    }
}

struct Proof<'a> {
    check: bool,
    dir: &'a Path,
    artifacts: &'a mut Vec<Value>,
}

// Keep uploaded assets and their placeholder separate from staging and frame targets.
fn mesh_allocations(
    device: &w::Device,
    meshes: usize,
    textures: usize,
    skies: usize,
) -> Option<Value> {
    let report = device.generate_allocator_report()?;
    let mut vertices = (0usize, 0u64);
    let mut indices = (0usize, 0u64);
    let mut images = (0usize, 0u64);
    let mut cubes = (0usize, 0u64);
    let mut placeholder = (0usize, 0u64);
    for allocation in report.allocations {
        let totals = match allocation.name.as_str() {
            "mesh vertices" => &mut vertices,
            "mesh indices" => &mut indices,
            "mesh images" => &mut images,
            "sky" => &mut cubes,
            "empty sky" => &mut placeholder,
            _ => continue,
        };
        if allocation.size == 0 {
            return None;
        }
        totals.0 += 1;
        totals.1 += allocation.size;
    }
    // A backend that strips labels cannot establish release. Keep excess counts visible.
    if vertices.0 < meshes || indices.0 < meshes || images.0 < textures || cubes.0 < skies {
        return None;
    }
    Some(
        json!({"vertices": vertices, "indices": indices, "images": images, "skies": cubes, "sky_placeholder": placeholder}),
    )
}

pub enum Output<'a> {
    Window(&'a mut super::Game, &'a [Option<u8>]),
    CheckWindow,
    Texture {
        game: &'a mut super::Game,
        saved: &'a super::replay::Boundaries,
        seats: &'a [Option<u8>],
        screens: &'a [Screen],
    },
}

pub(super) fn check_mesh(asset: &Artwork, frames: &[Recording]) -> Result<()> {
    let has_mesh = asset.mesh().is_some();
    frames
        .iter()
        .try_for_each(|frame| frame.check_mesh(has_mesh))
}

pub fn show(
    output: Output<'_>,
    asset: &mut Artwork,
    budgets: &Budgets,
    generation: Generation,
    frames: &mut [Recording],
    dir: &Path,
    artifacts: &mut Vec<Value>,
) -> Result<Value> {
    let mut proof = Proof {
        check: !matches!(output, Output::Window(..)),
        dir,
        artifacts,
    };
    if let Output::Texture {
        game,
        saved,
        seats,
        screens,
    } = output
    {
        // A requested display size needs only final pixels. Keep the default
        // pair of sizes and its additional HDR and allocation checks intact.
        let target = if screens.len() == 1 {
            Target::Display
        } else {
            Target::CheckTexture
        };
        let end = game.frame();
        let mut checks = screens
            .iter()
            .flat_map(|&screen| ((end - 2).max(0)..end).map(move |tick| (screen, tick)));
        let has_mesh = asset.mesh().is_some();
        let mut draw = |frame: &mut Recording, (screen, tick)| {
            frame.replace(tick, screen, || {
                saved.record(game, tick, seats, screen, budgets)
            })?;
            frame.check_mesh(has_mesh)
        };
        // Draw once per requested picture, reusing the same recording. If
        // setup fails or the device rejects a frame, finish the pending Game
        // checks without the GPU and keep the host failure for a valid Game.
        let frame = &mut frames[0];
        draw(frame, checks.next().expect("at least one texture check"))?;
        let mut scene = Scene::offscreen_target(asset, budgets, generation, target);
        let mut observe = false;
        if let Ok(active) = &mut scene {
            active.scale = frame.screen.scale;
            observe = active.report.get("mesh_allocations").is_some();
        }
        let sample = |scene: &Scene<'_>| {
            let images = scene.report["image_uploads"].as_u64()? as usize;
            let meshes = scene.report["mesh_uploads"].as_u64()? as usize;
            let skies = scene.report["skies"]["uploads"]
                .as_u64()
                .unwrap_or_default() as usize;
            mesh_allocations(&scene.device, meshes, images, skies)
        };
        loop {
            if let Ok(active) = &mut scene {
                match active.frame(frame, frame.screen.size, None, &mut proof) {
                    Err(error) if error.reason == "device_error" => scene = Err(error),
                    Err(error) => return Err(error),
                    Ok(()) if observe && active.submissions == 1 => {
                        active.report["mesh_allocations"]["first"] = json!(sample(active));
                    }
                    Ok(()) => {}
                }
            }
            let Some(check) = checks.next() else { break };
            draw(frame, check)?;
        }
        let mut scene = scene?;
        if observe {
            scene.report["mesh_allocations"]["last"] = json!(sample(&scene));
            scene.assets.clear();
            scene.skies.clear();
            scene.drain()?;
            scene.report["mesh_allocations"]["after"] =
                json!(mesh_allocations(&scene.device, 0, 0, 0));
        }
        return Ok(scene.report);
    }
    #[cfg(test)]
    crate::compile_tests::device_boundary();
    let mut host = Host::new(asset, budgets, generation, frames, proof);
    if let Output::Window(game, seats) = output {
        host.preview = Some((game, seats));
    }
    let Ok(events) = EventLoop::new() else {
        // Preserve a missing-mesh diagnosis without attributing faults at
        // a hypothetical display size to the game.
        if let Some((asset, _)) = &host.asset
            && asset.mesh().is_none()
            && let Some((game, seats)) = &mut host.preview
            && host.frames[0]
                .refresh(game, seats, Screen::HEADLESS, budgets)
                .is_ok()
        {
            check_mesh(asset, host.frames)?;
        }
        return Err(unsupported("event_loop"));
    };
    events.run_app(&mut host).map_err(|_| fault("event_loop"))?;
    finish(host)
}

fn finish(mut host: Host<'_>) -> Result<Value> {
    let frames = host.frames;
    if let Some(e) = host.failure {
        return Err(e);
    }
    let (_, native, mut scene) = host.active.ok_or_else(|| fault("no_window"))?;
    scene.drain()?;
    if scene.submissions == 0 || host.proof.check && scene.submissions != frames.len() as u64 {
        return Err(fault("incomplete_presentation"));
    }
    drop(native);
    // Replay the exact same recordings on the same device, without another
    // callback, upload, or surface acquisition. Only the bounded check does this.
    if host.proof.check && frames.iter().any(Recording::uses_standard) {
        for frame in frames.iter() {
            scene.frame(frame, frame.screen.size, None, &mut host.proof)?;
        }
    }
    let mut report = scene.report;
    report["resize_ack"] = json!(host.resized);
    Ok(report)
}

#[cfg(windows)]
mod offline;
#[cfg(windows)]
pub use offline::play;
#[cfg(windows)]
pub(crate) use offline::{Peer, WindowWork, peer};

#[cfg(windows)]
fn inspection_origin(presented: Instant, tick: i32) -> Instant {
    presented + Duration::from_millis(500)
        - Duration::from_nanos(crate::tick_deadline_ns(tick as u32))
}

// The committed frame stays in Host.frames[0]. A correction is the only
// additional recording that must precede it, within the existing view charge.
#[cfg(windows)]
#[derive(Default)]
struct PeerDisplay {
    correction: Option<Recording>,
    required: bool,
    retry: Option<(Instant, Instant)>,
    occluded: bool,
}

#[cfg(windows)]
impl PeerDisplay {
    // A shared camera can split on the next tick. At most the corrected
    // picture and the current one coexist, each with a view per local seat.
    fn max_views(seats: usize) -> usize {
        2 * seats
    }

    fn visible(&self, size: [u32; 2], minimized: Option<bool>) -> bool {
        !self.occluded && !size.contains(&0) && minimized != Some(true)
    }
    fn redraw_allowed(&self, size: [u32; 2], minimized: Option<bool>) -> bool {
        !self.required && self.visible(size, minimized)
    }

    // A hidden first prompt can hear from the room but cannot signal Loaded.
    // After a visible refusal the original submission deadline still applies.
    fn wait_for_prompt(&self, peer: &mut Peer<'_>, visible: bool) -> Result<bool> {
        if visible || self.retry.is_some() || peer.ready_route.is_none() {
            return Ok(false);
        }
        (peer.step)(super::direct::PeerFrame::Controls(false))?;
        Ok(true)
    }

    fn finished(&self, current: &Recording, end_frame: Option<i32>) -> bool {
        !self.required && Some(current.tick + 1) == end_frame
    }

    // A later tick can supersede this request before the OS asks for paint.
    // Only refresh records player views, from the latest committed state.
    fn advance(
        &mut self,
        generation: &Generation,
        current: &mut Recording,
        screen: Screen,
        (tick, inspection, draw): (i32, super::direct::Inspection, offline::Paint),
    ) -> bool {
        use super::direct::Inspection;
        let pending = |tick| Recording {
            screen,
            ..generation.record(tick, Vec::new())
        };
        *current = pending(tick);
        current.predicted = inspection == Inspection::Predicted;
        self.correction = (inspection == Inspection::Corrected).then(|| pending(tick - 1));
        self.required = draw == offline::Paint::Required;
        draw == offline::Paint::Request
    }

    // Repaint at the same boundary. Retain prediction flags, retry deadline
    // and correction order, without feeding a second input to either peer.
    fn refresh(
        &mut self,
        current: &mut Recording,
        peer: &mut Peer<'_>,
        screen: Screen,
    ) -> Result<()> {
        if !current.views.is_empty() && current.screen == screen {
            return Ok(());
        }
        // Release both charges before resizing the first of a pair.
        current.views = Vec::new();
        current.charge = None;
        for frame in self.correction.iter_mut().chain([current]) {
            (peer.step)(super::direct::PeerFrame::Redraw(frame, screen))?;
            if frame.views.is_empty() || frame.screen != screen {
                return Err(fault("incomplete_presentation"));
            }
            peer.work.recordings += 1;
            peer.work.draws += frame.views.len() as u64;
        }
        Ok(())
    }

    // A refused resize or transient acquire is Ok without a submission. Keep
    // both frames in order; retry from AboutToWait, not a second input step.
    fn submit<'a>(
        &mut self,
        scene: &mut Scene<'a>,
        current: &Recording,
        now: Instant,
        mut present: impl FnMut(&mut Scene<'a>, &Recording) -> Result<()>,
    ) -> Result<Option<Instant>> {
        if let Some((next, end)) = self.retry {
            if now >= end {
                return Err(fault("presentation_timeout"));
            }
            if now < next {
                return Ok(Some(next));
            }
        }
        loop {
            let before = scene.submissions;
            present(scene, self.correction.as_ref().unwrap_or(current))?;
            if before == scene.submissions {
                // One shared budget for both views, shorter than the peer's
                // receive timeout. A coalesced redraw cannot disarm the timer.
                let end = self
                    .retry
                    .map_or(now + Duration::from_secs(1), |(_, end)| end);
                let next = (now + Duration::from_nanos(crate::tick_deadline_ns(1))).min(end);
                self.retry = Some((next, end));
                return Ok(Some(next));
            }
            if self.correction.take().is_none() {
                self.required = false;
                self.retry = None;
                return Ok(None);
            }
        }
    }
}

struct Host<'a> {
    preview: Option<(&'a mut super::Game, &'a [Option<u8>])>,
    #[cfg(windows)]
    offline: Option<offline::Offline<'a>>,
    #[cfg(windows)]
    live: Option<crate::video::Live>,
    playback: bool,
    sound: Option<crate::audio::Playback>,
    #[cfg(windows)]
    peer: Option<Peer<'a>>,
    #[cfg(windows)]
    last_pad_tick: Option<u64>,
    #[cfg(windows)]
    display: PeerDisplay,
    asset: Option<(&'a mut Artwork, Generation)>,
    budgets: &'a Budgets,
    frames: &'a mut [Recording],
    #[cfg(windows)]
    local: Option<(Instant, super::local::Seats)>,
    #[cfg(windows)]
    pause: offline::Pause,
    proof: Proof<'a>,
    active: Option<(Arc<Window>, Native<'a>, Scene<'a>)>,
    failure: Option<Failure>,
    resized: bool,
    deadline: Instant,
}

impl<'a> Host<'a> {
    fn new(
        asset: &'a mut Artwork,
        budgets: &'a Budgets,
        generation: Generation,
        frames: &'a mut [Recording],
        proof: Proof<'a>,
    ) -> Self {
        Self {
            preview: None,
            asset: Some((asset, generation)),
            budgets,
            frames,
            proof,
            #[cfg(windows)]
            local: None,
            #[cfg(windows)]
            pause: offline::Pause::default(),
            #[cfg(windows)]
            offline: None,
            #[cfg(windows)]
            live: None,
            playback: false,
            sound: None,
            #[cfg(windows)]
            peer: None,
            #[cfg(windows)]
            last_pad_tick: None,
            #[cfg(windows)]
            display: PeerDisplay::default(),
            active: None,
            failure: None,
            resized: false,
            deadline: Instant::now() + Duration::from_secs(20),
        }
    }

    fn start(&mut self, events: &ActiveEventLoop) -> Result<()> {
        let Some((asset, generation)) = self.asset.take() else {
            return Ok(());
        };
        let attrs = Window::default_attributes()
            .with_active(!self.proof.check && !cfg!(test))
            .with_title(if self.playback {
                "Nethercore AX Console | Replay | F9 sound | Esc stop"
            } else {
                "Nethercore AX Console"
            });
        #[cfg(windows)]
        let attrs = if let Some((_, seats)) = &mut self.local {
            seats.title_change(
                self.peer.is_some(),
                self.peer.as_ref().is_some_and(|p| p.ready_route.is_some()),
            );
            // winit already registers focused raw input. Registering again here
            // reports attached devices as new hotplugs just after first focus.
            attrs
                .with_active(self.offline.is_some())
                .with_title(if let Some(p) = &self.peer {
                    if let Some(route) = p.ready_route {
                        seats.ready_title(p.slots, route)
                    } else {
                        seats.peer_title(p.slots, !p.samples.is_empty())
                    }
                } else {
                    seats.title()
                })
        } else {
            attrs
        };
        let window = if self.proof.check {
            events.create_window(attrs.with_inner_size(PhysicalSize::<u32>::from(CHECK_SIZES[0])))
        } else {
            #[cfg(windows)]
            {
                crate::video::play_window(events, attrs, self.live.as_ref())
            }
            #[cfg(not(windows))]
            {
                let size = play_size(events.primary_monitor().map(|monitor| monitor.size()));
                events.create_window(attrs.with_inner_size(PhysicalSize::<u32>::from(size)))
            }
        }
        .map_err(|_| unsupported("window"))?;
        let window = Arc::new(window);
        let size: [u32; 2] = window.inner_size().into();
        if !size.contains(&0)
            && let Some((game, seats)) = &mut self.preview
        {
            self.frames[0].refresh(game, seats, Screen::new(size), self.budgets)?;
            check_mesh(asset, self.frames)?;
        }
        #[cfg(windows)]
        let result = if let Some(live) = &self.live
            && !self.proof.check
        {
            crate::video::attach(events, window.clone(), live.instance.as_ref())
        } else {
            surface::create(events, window.clone(), self.proof.check)
        };
        #[cfg(not(windows))]
        let result = surface::create(events, window.clone(), self.proof.check);
        let (instance, surface) = result.map_err(unsupported)?;
        let target = Target::Standard;
        #[cfg(windows)]
        let target = self.live.take().map_or(target, Target::Live);
        let (scene, display) = Scene::open_target(
            &instance,
            Some(surface),
            asset,
            self.budgets,
            self.proof.check,
            generation,
            target,
        )?;
        window.request_redraw();
        let native = Native::new(display.ok_or_else(|| fault("surface"))?);
        self.active = Some((window, native, scene));
        #[cfg(windows)]
        if let Some((origin, seats)) = &mut self.local {
            let scene = &mut self.active.as_mut().unwrap().2;
            scene.recording_room = self
                .offline
                .as_ref()
                .map(|o| o.locals.len())
                .or_else(|| {
                    self.peer
                        .as_ref()
                        .map(|p| PeerDisplay::max_views(p.slots.len()))
                })
                .map(|views| views * View::RECORDING_BYTES);
            if let Some(peer) = &self.peer
                && let Some(route) = peer.ready_route
            {
                scene.prompt = Some(Prompt::new(
                    seats.ready_prompt(),
                    peer.roster,
                    peer.slots,
                    route,
                ));
            }
            // Start input and simulation together, after creating the window
            // and uploading the scene. Startup is never overdue gameplay.
            *origin = Instant::now();
            if self.peer.is_some() {
                events.set_control_flow(ControlFlow::Poll);
            }
        }
        Ok(())
    }

    #[cfg(windows)]
    fn peer_tick(&mut self, events: &ActiveEventLoop) -> Result<()> {
        let Some((window, native, scene)) = &mut self.active else {
            return Ok(());
        };
        let (origin, seats) = self.local.as_mut().unwrap();
        let peer = self.peer.as_mut().unwrap();
        let current = &mut self.frames[0];
        let wait_for_controls =
            || ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(16));
        if !self.display.required
            && let Some(route) = peer.ready_route
            && let Some(prompt) = &mut scene.prompt
        {
            let ready = seats.controls_ready()?;
            (peer.step)(super::direct::PeerFrame::Controls(ready))?;
            let Some(start) = peer.realign.take() else {
                if prompt.text != seats.ready_prompt() {
                    prompt.text = seats.ready_prompt();
                    window.request_redraw();
                }
                if seats.title_change(true, true) {
                    window.set_title(&seats.ready_title(peer.slots, route));
                }
                events.set_control_flow(wait_for_controls());
                return Ok(());
            };
            *origin = start;
            seats.begin_match()?;
            scene.prompt = None;
            seats.title_change(true, false);
            window.set_title(&seats.peer_title(peer.slots, false));
        }
        let deadline = |origin: Instant, tick: i32| {
            origin + Duration::from_nanos(crate::tick_deadline_ns(tick as u32))
        };
        let batch = if self.display.required {
            None
        } else {
            let tick = current.tick + 1;
            let due = deadline(*origin, tick);
            if Instant::now() < due {
                events.set_control_flow(ControlFlow::WaitUntil(due));
                return Ok(());
            }
            let waiting = scene
                .monitor
                .as_ref()
                .is_some_and(monitor::Monitor::waiting);
            let batch = peer.advance(tick, origin.elapsed(), seats, &mut self.last_pad_tick)?;
            let changed = scene
                .monitor
                .as_mut()
                .is_some_and(|m| m.wait_changed(waiting));
            let Some(batch) = batch else {
                if changed
                    && self
                        .display
                        .visible(window.inner_size().into(), window.is_minimized())
                {
                    window.request_redraw();
                }
                events.set_control_flow(ControlFlow::WaitUntil(
                    Instant::now() + Duration::from_millis(1),
                ));
                return Ok(());
            };
            if let Some(start) = peer.realign.take() {
                *origin = start;
                self.last_pad_tick = None;
                seats.realign();
            }
            Some(batch)
        };
        let size = window.inner_size().into();
        let visible = self.display.visible(size, window.is_minimized());
        let screen = if visible {
            Screen {
                size,
                scale: scene.scale,
            }
        } else {
            current.screen
        };
        if let Some(batch) = batch {
            let redraw = self
                .display
                .advance(&scene.generation, current, screen, batch);
            if redraw && visible {
                if peer.samples.is_empty() && seats.title_change(true, false) {
                    window.set_title(&seats.peer_title(peer.slots, false));
                }
                window.request_redraw();
            }
        }
        if self.display.required {
            if scene.prompt.is_some() && self.display.wait_for_prompt(peer, visible)? {
                events.set_control_flow(wait_for_controls());
                return Ok(());
            }
            self.display.refresh(current, peer, screen)?;
            if let Some(next) =
                self.display
                    .submit(scene, current, Instant::now(), |scene, frame| {
                        if visible {
                            scene.frame(frame, size, Some((window, native)), &mut self.proof)?;
                        }
                        Ok(())
                    })?
            {
                events.set_control_flow(ControlFlow::WaitUntil(next));
                return Ok(());
            }
            if current.predicted && !peer.samples.is_empty() {
                *origin = inspection_origin(Instant::now(), current.tick);
            }
            // Apply only the current live view, never a correction replay.
            if visible && peer.samples.is_empty() && scene.prompt.is_none() && !current.predicted {
                scene.present_pointer(seats, window, &current.views);
            }
        }
        if self.display.finished(current, peer.end_frame) {
            events.exit();
        } else {
            // Use the clock after any realignment. An overdue deadline
            // gives the next catch-up burst an immediate turn.
            events.set_control_flow(ControlFlow::WaitUntil(deadline(*origin, current.tick + 1)));
        }
        Ok(())
    }

    #[cfg(windows)]
    fn system_event(&mut self, event: &WindowEvent) -> Result<bool> {
        use winit::keyboard::{KeyCode, PhysicalKey};
        let (Some((window, _, scene)), Some((origin, seats))) = (&mut self.active, &mut self.local)
        else {
            return Ok(false);
        };
        let key = match event {
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } if window.has_focus() && event.state.is_pressed() && !event.repeat => {
                Some(event.physical_key)
            }
            _ => None,
        };
        let toggle = self.peer.is_none()
            && matches!(key, Some(PhysicalKey::Code(code @ (KeyCode::F6 | KeyCode::Pause))) if seats.system_shortcut(code));

        // Live DevKit tests have a bounded event pump and no launcher VM.
        let Some(menu) = &mut scene.menu else {
            let paused = self.pause.active();
            if !(toggle || paused && key == Some(PhysicalKey::Code(KeyCode::Escape))) {
                return Ok(false);
            }
            let wall = Instant::now();
            let now = self
                .pause
                .input_time(wall)
                .duration_since(*origin)
                .as_nanos() as u64;
            if paused {
                seats.resume(now, None)?;
                scene.prompt = None;
            } else {
                seats.open_menu(now)?;
                scene.prompt = Some(Prompt {
                    text: "Paused    Esc to resume",
                    players: vec![],
                    footer: [50, 188, 300, 24],
                });
            }
            self.pause.set(!paused, origin, wall, self.sound.as_ref());
            window.request_redraw();
            return Ok(true);
        };

        let open = !menu.active()
            && (toggle
                || key == Some(PhysicalKey::Code(KeyCode::F1))
                    && seats.system_shortcut(KeyCode::F1));
        if scene.prompt.is_some() || !(open || menu.active()) {
            return Ok(false);
        }
        let wall = Instant::now();
        let now = self
            .pause
            .input_time(wall)
            .duration_since(*origin)
            .as_nanos() as u64;
        if open {
            seats.open_menu(now)?;
            menu.open(seats, self.peer.as_ref().map(|p| p.slots), scene.art)?;
        }
        if menu.event(
            event,
            window.has_focus(),
            window.inner_size().into(),
            scene.art,
        )? || open
        {
            self.pause
                .set(menu.paused(), origin, wall, self.sound.as_ref());
            scene.menu_rows = None;
            if menu.active() {
                scene.menu_rows = Some(menu.paint(self.budgets, scene.art)?);
            } else if seats.resume(now, Some(menu.profile()))? {
                if let Some(peer) = &mut self.peer {
                    (peer.step)(super::direct::PeerFrame::Labels(seats.labels(peer.slots)))?;
                } else if let Some(offline) = &mut self.offline {
                    let slots: Vec<_> = offline.locals.iter().flatten().copied().collect();
                    offline.game.set_binding_labels(seats.labels(&slots));
                }
            }
            window.request_redraw();
        }
        Ok(matches!(
            event,
            WindowEvent::KeyboardInput { .. }
                | WindowEvent::MouseInput { .. }
                | WindowEvent::Focused(_)
        ))
    }

    fn event(&mut self, events: &ActiveEventLoop, event: WindowEvent) -> Result<()> {
        #[cfg(windows)]
        if !self.proof.check && self.system_event(&event)? {
            return Ok(());
        }
        let Some((window, native, scene)) = &mut self.active else {
            return Ok(());
        };
        if !self.proof.check
            && let WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } = &event
            && window.has_focus()
            && event.state.is_pressed()
            && !event.repeat
        {
            use winit::keyboard::KeyCode;
            if self.playback && event.physical_key == KeyCode::Escape {
                events.exit();
                return Ok(());
            }
            #[cfg(windows)]
            if let Some(monitor) = &mut scene.monitor
                && let winit::keyboard::PhysicalKey::Code(code @ (KeyCode::F3 | KeyCode::F4)) =
                    event.physical_key
                && let Some((_, seats)) = &self.local
                && seats.system_shortcut(code)
            {
                if code == KeyCode::F3 {
                    monitor.cycle();
                    window.request_redraw();
                } else {
                    monitor.copy();
                    if monitor.waiting() {
                        window.request_redraw();
                    }
                }
                return Ok(());
            }
            if event.physical_key == KeyCode::F9
                && let Some(sound) = &self.sound
            {
                sound.toggle();
                return Ok(());
            }
            if event.physical_key == KeyCode::F11 {
                window.set_fullscreen(
                    window
                        .fullscreen()
                        .is_none()
                        .then_some(Fullscreen::Borderless(None)),
                );
                return Ok(());
            }
            if event.physical_key == KeyCode::F10 {
                scene.scale = match scene.scale {
                    Scale::Integer => Scale::Fit,
                    Scale::Fit => Scale::Integer,
                };
                window.request_redraw();
                return Ok(());
            }
            #[cfg(windows)]
            if self.local.is_some()
                && (event.physical_key == KeyCode::Escape
                    || (event.physical_key == KeyCode::F5 && self.offline.is_some()))
            {
                if let Some(offline) = &mut self.offline {
                    offline.reset = event.physical_key == KeyCode::F5;
                }
                events.exit();
                return Ok(());
            }
        }
        #[cfg(windows)]
        if self
            .peer
            .as_ref()
            .is_none_or(|peer| peer.samples.is_empty())
            && let Some((origin, seats)) = &mut self.local
        {
            seats.window(
                (!self.pause.active()).then(|| origin.elapsed().as_nanos() as u64),
                &event,
                scene.prompt.is_some(),
            )?;
        }
        let size: [u32; 2] = window.inner_size().into();
        let [width, height] = size;
        let drawable = Viewports::for_views(&self.frames[0].views).fits(size);
        if width.max(height) > scene.device.limits().max_texture_dimension_2d {
            return Err(unsupported("surface_size"));
        }
        match event {
            WindowEvent::CloseRequested => events.exit(),
            WindowEvent::Resized(s) if drawable => {
                native.reconfigure = true;
                // Acknowledge a current, changed client size. Initial and
                // same-size notifications are common on Windows. Only the
                // regression sequence cares which submission preceded it.
                self.resized |= s == PhysicalSize::from(size)
                    && if self.proof.check {
                        scene.submissions == (self.frames.len() / CHECK_SIZES.len()) as u64
                            && size == CHECK_SIZES[1]
                    } else {
                        native.output.as_ref().is_some_and(|(old, _)| *old != size)
                    };
                window.request_redraw();
            }
            #[cfg(windows)]
            WindowEvent::Occluded(hidden) if self.local.is_some() => {
                self.display.occluded = hidden;
                if !hidden {
                    window.request_redraw();
                }
            }
            WindowEvent::Occluded(false) => window.request_redraw(),
            // Independent redraws may refresh an ordinary frame, never bypass
            // an unsubmitted correction to display its following frame.
            #[cfg(windows)]
            WindowEvent::RedrawRequested
                if self.local.is_some()
                    && !self.display.redraw_allowed(size, window.is_minimized()) => {}
            // A timed replay owns the confirmed cell only until the next
            // dispatch. Submit it synchronously at its presentation boundary.
            WindowEvent::RedrawRequested if self.playback => {}
            WindowEvent::RedrawRequested if drawable => {
                let n = scene.submissions as usize;
                let len = self.frames.len() / CHECK_SIZES.len();
                let index = if self.proof.check { n } else { 0 };
                if self.proof.check
                    && (n >= self.frames.len()
                        || size != self.frames[n].screen.size
                        || n >= len && !self.resized)
                {
                    return Ok(());
                }
                let frame = &mut self.frames[index];
                let screen = Screen {
                    size,
                    scale: scene.scale,
                };
                if let Some((game, seats)) = &mut self.preview {
                    frame.refresh(game, seats, screen, self.budgets)?;
                }
                #[cfg(windows)]
                if let Some(offline) = &mut self.offline {
                    frame.refresh_live(&mut offline.game, &offline.locals, screen, scene)?;
                } else if let Some(peer) = &mut self.peer {
                    self.display.refresh(frame, peer, screen)?;
                    if !Viewports::for_views(&frame.views).fits(size) {
                        return Ok(());
                    }
                } else if self.local.is_some() && (frame.views.is_empty() || frame.screen != screen)
                {
                    // The bounded desktop pump borrows Game outside this event.
                    // It refreshes the recording before the next submission.
                    return Ok(());
                }
                scene.frame(frame, size, Some((window, native)), &mut self.proof)?;
                #[cfg(windows)]
                if scene.submissions != n as u64
                    && scene.prompt.is_none()
                    && !frame.predicted
                    && !self.playback
                    && self
                        .peer
                        .as_ref()
                        .is_none_or(|peer| peer.samples.is_empty())
                    && let Some((_, seats)) = &mut self.local
                {
                    scene.present_pointer(seats, window, &frame.views);
                }
                if self.proof.check && scene.submissions != n as u64 {
                    if n + 1 == self.frames.len() {
                        events.exit();
                    } else if n + 1 == len {
                        let _ =
                            window.request_inner_size(PhysicalSize::<u32>::from(CHECK_SIZES[1]));
                    } else {
                        window.request_redraw();
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
}

impl ApplicationHandler for Host<'_> {
    #[cfg(windows)]
    fn exiting(&mut self, _: &ActiveEventLoop) {
        if let Some((_, seats)) = &mut self.local {
            seats.release_pointer();
        }
    }

    #[cfg(windows)]
    fn device_event(
        &mut self,
        events: &ActiveEventLoop,
        id: winit::event::DeviceId,
        event: winit::event::DeviceEvent,
    ) {
        if !events.exiting()
            && self.failure.is_none()
            && let Some((origin, seats)) = &mut self.local
            && self
                .peer
                .as_ref()
                .is_none_or(|peer| peer.samples.is_empty())
            // Hotplug still arrives while System owns input. Its timestamp
            // must never jump past the first event after resume.
            && let Err(e) = seats.device(
                self.pause.input_time(Instant::now())
                    .duration_since(*origin).as_nanos() as u64,
                id, event)
        {
            self.failure = Some(e);
            events.exit();
        }
    }
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if let Err(e) = self.start(events) {
            self.failure = Some(e);
            events.exit();
        }
    }
    fn window_event(&mut self, events: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if !events.exiting()
            && self.active.as_ref().is_some_and(|a| a.0.id() == id)
            && self.failure.is_none()
            && let Err(e) = self.event(events, event)
        {
            self.failure = Some(e);
            events.exit();
        }
    }
    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        #[cfg(windows)]
        if !events.exiting()
            && let Some((window, _, scene)) = &mut self.active
            && let Some(menu) = &mut scene.menu
            && menu.active()
            && window.has_focus()
            && let Some((_, seats)) = &self.local
            && menu.poll(seats)
        {
            scene.menu_rows = None;
            match menu.paint(self.budgets, scene.art) {
                Ok(rows) => scene.menu_rows = Some(rows),
                Err(e) => {
                    self.failure = Some(e);
                    events.exit();
                    return;
                }
            }
            window.request_redraw();
        }
        #[cfg(windows)]
        if !events.exiting() && self.peer.is_some() {
            if let Err(e) = self.peer_tick(events) {
                self.failure = Some(e);
                events.exit();
            }
            return;
        }
        #[cfg(windows)]
        if !events.exiting()
            && let Some(offline) = &mut self.offline
            && let Some((origin, seats)) = &mut self.local
            && let Some((window, _, scene)) = &self.active
        {
            if self.pause.active() {
                events.set_control_flow(ControlFlow::Wait);
                return;
            }
            let begin = Instant::now();
            let tick = offline.game.frame();
            let before = offline.game.work();
            let wait = match offline.advance(begin.duration_since(*origin), seats) {
                Ok(wait) => wait,
                Err(e) => {
                    self.failure = Some(e);
                    events.exit();
                    return;
                }
            };
            events.set_control_flow(ControlFlow::WaitUntil(begin + wait));
            let ran = offline.game.frame() - tick;
            if let Some(monitor) = &scene.monitor
                && (ran > 0 || offline.game.work().stalls != before.stalls)
            {
                monitor
                    .counters
                    .update(begin.elapsed(), ran, before, offline.game.work());
            }
            if ran > 0 {
                if seats.title_change(false, false) {
                    window.set_title(&seats.title());
                }
                if self
                    .display
                    .visible(window.inner_size().into(), window.is_minimized())
                {
                    window.request_redraw();
                }
            }
        }
        if self.proof.check {
            if Instant::now() >= self.deadline {
                self.failure = Some(fault("presentation_timeout"));
                events.exit();
            } else {
                events.set_control_flow(ControlFlow::WaitUntil(self.deadline));
            }
        }
    }
}

// A bounded window uses the same event loop for live input and replay.
// Only live play opens input devices. Playback advances on confirmed ticks.
pub struct Desktop<'a> {
    host: Host<'a>,
    events: EventLoop<()>,
    first_present: Option<Instant>,
}

impl<'a> Desktop<'a> {
    pub fn open(
        asset: &'a mut Artwork,
        budgets: &'a Budgets,
        generation: Generation,
        frames: &'a mut [Recording],
        dir: &'a Path,
        artifacts: &'a mut Vec<Value>,
        #[cfg(windows)] local: Option<super::local::Seats>,
    ) -> Result<Self> {
        #[cfg(test)]
        crate::compile_tests::device_boundary();
        let events = EventLoop::new().map_err(|_| unsupported("event_loop"))?;
        let mut host = Host::new(
            asset,
            budgets,
            generation,
            frames,
            Proof {
                check: false,
                dir,
                artifacts,
            },
        );
        #[cfg(windows)]
        {
            host.local = local.map(|seats| (Instant::now(), seats));
        }
        #[cfg(windows)]
        let playback = host.local.is_none();
        #[cfg(not(windows))]
        let playback = true;
        host.playback = playback;
        let mut desktop = Self {
            host,
            events,
            first_present: None,
        };
        if playback {
            while desktop.host.active.is_none() {
                desktop.poll(Duration::from_millis(1))?;
                if Instant::now() >= desktop.host.deadline {
                    return Err(fault("presentation_timeout"));
                }
            }
        }
        Ok(desktop)
    }

    pub fn set_audio(&mut self, sound: Option<&crate::audio::Output<'_>>) {
        self.host.sound = sound.and_then(crate::audio::Output::playback);
    }

    fn poll(&mut self, timeout: Duration) -> Result<()> {
        use winit::platform::pump_events::{EventLoopExtPumpEvents, PumpStatus};
        if let PumpStatus::Exit(_) = self.events.pump_app_events(Some(timeout), &mut self.host) {
            return Err(self
                .host
                .failure
                .take()
                .unwrap_or_else(|| fault("window_closed")));
        }
        Ok(())
    }

    // Stall and correction attempts have no duration on the recorded timeline.
    // Let a slower display sample the latest due tick, never a prediction.
    pub fn present(
        &mut self,
        game: &mut super::Game,
        saved: &super::replay::Boundaries,
        slots: &[Option<u8>],
        tick: i32,
        last: bool,
    ) -> Result<()> {
        if let Some(origin) = self.first_present {
            loop {
                let wait = super::tick_wait(tick - 1, origin.elapsed());
                self.poll(wait)?;
                if super::tick_wait(tick - 1, origin.elapsed()).is_zero() {
                    break;
                }
            }
            if !last && super::tick_wait(tick, origin.elapsed()).is_zero() {
                return Ok(());
            }
        }
        let start = Instant::now();
        loop {
            let host = &mut self.host;
            let (window, native, scene) = host.active.as_mut().unwrap();
            let size: [u32; 2] = window.inner_size().into();
            let current = &mut host.frames[0];
            if !size.contains(&0)
                && window.is_minimized() != Some(true)
                && Viewports::for_views(&current.views).fits(size)
            {
                let screen = Screen {
                    size,
                    scale: scene.scale,
                };
                current.replace(tick, screen, || {
                    saved.record(game, tick, slots, screen, host.budgets)
                })?;
                let before = scene.submissions;
                scene.frame(current, size, Some((window, native)), &mut host.proof)?;
                if scene.submissions != before {
                    self.first_present.get_or_insert_with(Instant::now);
                    return Ok(());
                }
            }
            // Intermediate frames can be coalesced. A successful run must
            // actually submit the first and final confirmed boundaries.
            if tick != 0 && !last {
                return Ok(());
            }
            if start.elapsed() >= Duration::from_secs(1) {
                return Err(fault("incomplete_presentation").at(tick));
            }
            self.poll(Duration::from_millis(8))?;
        }
    }

    pub fn finish_playback(self, slots: &[Option<u8>]) -> Result<Value> {
        let elapsed = self
            .first_present
            .ok_or_else(|| fault("incomplete_presentation"))?
            .elapsed();
        let mut report = finish(self.host)?;
        report["playback"] = json!({
            "local_slots":slots.iter().flatten().collect::<Vec<_>>(),
            "first_tick":0, "elapsed_us":elapsed.as_micros(),
        });
        Ok(report)
    }
}

#[cfg(windows)]
impl Desktop<'_> {
    pub fn seats(&mut self) -> &mut super::local::Seats {
        &mut self.host.local.as_mut().unwrap().1
    }

    pub fn is_active(&self) -> bool {
        self.host.active.is_some()
    }

    pub fn used_standard(&self) -> bool {
        self.host.frames[0].used_standard
    }

    pub fn paused_for(&self) -> Duration {
        self.host.pause.duration(Instant::now())
    }

    pub fn pump(
        &mut self,
        game: &mut super::Game,
        slots: &[Option<u8>],
    ) -> Result<Option<Duration>> {
        let host = &mut self.host;
        let (origin, seats) = host.local.as_mut().unwrap();
        if let Some((window, _, scene)) = &host.active {
            let frame = &mut host.frames[0];
            let size = window.inner_size().into();
            if host.display.visible(size, window.is_minimized()) {
                let screen = Screen {
                    size,
                    scale: scene.scale,
                };
                if frame.refresh_live(game, slots, screen, scene)? {
                    window.request_redraw();
                }
            } else {
                // A restore event can paint inside the pump, before we borrow
                // Game again. Never submit the pre-minimize picture then.
                frame.views = Vec::new();
                frame.charge = None;
            }
            if seats.title_change(false, false) {
                window.set_title(&seats.title());
            }
        }
        // While stopped keep servicing the window and the parent's pipe.
        let wait = if host.pause.active() {
            Duration::from_millis(50)
        } else {
            super::tick_wait(game.frame(), origin.elapsed())
        };
        self.poll(wait)?;
        if self.host.pause.active() {
            return Ok(None);
        }
        if self.host.active.is_none() {
            return Ok(Some(Duration::ZERO));
        }
        let (origin, seats) = self.host.local.as_mut().unwrap();
        let elapsed = origin.elapsed();
        if super::tick_wait(game.frame(), elapsed).is_zero() {
            seats.poll_pads(elapsed.as_nanos() as u64)?;
        }
        Ok(Some(elapsed))
    }

    pub fn finish(mut self) -> Result<(Value, super::local::Seats)> {
        let (_, mut seats) = self.host.local.take().unwrap();
        seats.release_pointer();
        Ok((finish(self.host)?, seats))
    }
}

#[test]
fn play_starts_at_sixteen_by_nine_with_room_for_window_borders() {
    for (display, expected) in [
        ([1920, 1080], [1600, 900]),
        ([3840, 2160], [1920, 1080]),
        ([1080, 1920], [880, 495]),
        ([2560, 1080], [1600, 900]),
    ] {
        assert_eq!(play_size(Some(display.into())), expected);
    }
    assert_eq!(play_size(None), [1280, 720]);
}

#[test]
fn device_failure_keeps_the_first_category_and_capture_context() {
    let generation = Generation::default();
    let failed = generation.failure_callback();
    failed("GPU validation error");
    failed("GPU device lost");
    let info = json!({
        "backend":"Dx12", "device_type":"Cpu", "driver":"private",
        "adapter":format!("test\n\t{}private", "x".repeat(96))
    });
    let error = generation.check_device(&info, None).unwrap_err();
    let error = capture::failure(error, 1, "slot:2: display");
    assert_eq!(
        (error.exit, error.reason, error.failed_tick),
        (5, "device_error", Some(1))
    );
    let detail = error.detail.unwrap();
    assert!(
        detail.starts_with("GPU validation error during installation on Dx12 Cpu adapter test")
    );
    assert!(detail.ends_with("slot:2: display"));
    assert!(!detail.contains("private"));
    assert!(detail.bytes().all(|b| b.is_ascii_graphic() || b == b' '));
    let detail = generation
        .check_device(&info, Some(4))
        .unwrap_err()
        .detail
        .unwrap();
    assert!(detail.starts_with("GPU validation error during presentation on Dx12 Cpu adapter "));
    assert!(detail.ends_with("(submitted frames 4)."));
    assert!(!detail.contains("private"));
}

#[test]
fn unsupported_attachments() {
    let output = w::TextureFormat::Bgra8UnormSrgb;
    for (missing, reason) in [
        (output, "output_format"),
        (HDR, "hdr_format"),
        (DEPTH, "depth_format"),
    ] {
        let error =
            formats(output, |f| if f == missing { U::empty() } else { U::all() }).unwrap_err();
        assert_eq!((error.exit, error.reason), (6, reason));
    }
}

#[test]
#[cfg(windows)]
#[ignore = "requires a Windows desktop and GPU"]
fn surface_admission() {
    use Pool::PlannedGraphics;
    use winit::platform::windows::EventLoopBuilderExtWindows;
    let b = Budgets::new(32 << 20);
    let mut slot = super::CartridgeSlot::new(&b);
    let mut game = super::pickup(&mut slot);
    let (_, mut art) = slot.take_media().unwrap();
    let seats = [Some(1), Some(2)];
    let generation = Generation::default();
    let mut frames = CHECK_SIZES.map(|size| {
        generation
            .draw(&mut game, &seats, Screen::new(size), &b)
            .unwrap()
    });
    struct Probe<'a>(Host<'a>, bool);
    impl ApplicationHandler for Probe<'_> {
        fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent) {}
        fn resumed(&mut self, events: &ActiveEventLoop) {
            events.exit();
            let host = &mut self.0;
            let b = host.budgets;
            // Two view uniforms, each with two 18-float draws (including basis).
            const DRAWS: usize = 2 * (MeshPass::VIEW_BYTES + 2 * 18 * 4);
            // Leave one byte less than the game's dynamic draws.
            let pressure = b
                .reserve(PlannedGraphics, b.remaining(PlannedGraphics) - DRAWS + 1)
                .unwrap();
            // Exercise admission at the two exact sizes used by this check.
            host.proof.check = true;
            host.start(events).unwrap();
            host.proof.check = false;
            let configured = |host: &Host<'_>| {
                host.active
                    .as_ref()
                    .unwrap()
                    .1
                    .display
                    .surface
                    .get_configuration()
                    .map(|c| [c.width, c.height])
            };
            let result = host.event(events, WindowEvent::RedrawRequested);
            println!("initial: {result:?}, configuration={:?}", configured(host));
            assert_eq!(result.unwrap_err().reason, "frame_memory");
            assert_eq!(configured(host), None);
            assert_eq!(host.active.as_ref().unwrap().1.acquisitions, 0);
            drop(pressure);
            // Both streams stay staged, but only one view's CPU array
            // is live at a time. Refuse one byte short and retry exactly.
            let staging = DRAWS
                + 2 * MeshPass::VIEW_BYTES
                + 2 * size_of::<Draw>()
                + 4 * size_of::<Command<'_>>();
            let pressure = b
                .reserve(Pool::Temporary, b.remaining(Pool::Temporary) - staging)
                .unwrap();
            let one = b.reserve(Pool::Temporary, 1).unwrap();
            let error = host
                .event(events, WindowEvent::RedrawRequested)
                .unwrap_err();
            assert_eq!(error.reason, "frame_staging");
            assert_eq!(configured(host), None);
            assert_eq!(host.active.as_ref().unwrap().1.acquisitions, 0);
            drop(one);
            assert_eq!(b.usage(PlannedGraphics).live, 108);
            host.event(events, WindowEvent::RedrawRequested).unwrap();
            drop(pressure);
            assert_eq!(configured(host), Some(CHECK_SIZES[0]));
            let frame = &host.active.as_ref().unwrap().2.report["last_frame"];
            assert_eq!(frame["charges"]["planned_graphics"]["live"], 108 + DRAWS);
            assert_eq!(frame["charges"]["display"]["live"], 640 * 256 * 10);
            assert_eq!(b.usage(PlannedGraphics).live, 108);
            assert_eq!(b.usage(Pool::Display).live, 640 * 256 * 10);
            let window = host.active.as_ref().unwrap().0.clone();
            host.event(events, WindowEvent::Resized(window.inner_size()))
                .unwrap();
            assert!(!host.resized);
            let size = PhysicalSize::<u32>::from(CHECK_SIZES[1]);
            let _ = window.request_inner_size(size);
            assert_eq!(window.inner_size(), size);
            // Resize, then force a same-size reconfiguration. Neither may
            // touch the surface under pressure; both must recover in place.
            // At the exact game boundary, resize and reconfigure have
            // the same cost even while both display images are live.
            for (i, previous) in CHECK_SIZES.into_iter().enumerate() {
                let live = b.usage(PlannedGraphics).live;
                let pressure = b
                    .reserve(PlannedGraphics, b.remaining(PlannedGraphics) - DRAWS)
                    .unwrap();
                host.event(events, WindowEvent::Resized(size)).unwrap();
                assert!(host.resized);
                if i == 0 {
                    let one = b.reserve(PlannedGraphics, 1).unwrap();
                    assert_eq!(host.active.as_ref().unwrap().2.capture_work, [0, 0]);
                    host.proof.check = true;
                    let err = host
                        .event(events, WindowEvent::RedrawRequested)
                        .unwrap_err();
                    assert_eq!((err.exit, err.reason), (6, "frame_memory"));
                    host.proof.check = false;
                    // Only the check planned readback; refusal created no channel.
                    assert_eq!(host.active.as_ref().unwrap().2.capture_work, [1, 0]);
                    let temp = b
                        .reserve(Pool::Temporary, b.remaining(Pool::Temporary))
                        .unwrap();
                    drop(one);
                    let err = host
                        .event(events, WindowEvent::RedrawRequested)
                        .unwrap_err();
                    // The check used its second, already recorded size. A live
                    // resize first needs space to replace the original commands.
                    assert_eq!((err.exit, err.reason), (5, "recording_memory"));
                    assert!(host.frames[0].views.is_empty());
                    assert_eq!(host.active.as_ref().unwrap().1.acquisitions, 1);
                    drop(temp);
                    let (game, seats) = host.preview.as_mut().unwrap();
                    host.frames[0]
                        .refresh(game, seats, Screen::new(CHECK_SIZES[1]), b)
                        .unwrap();
                    let temp = b
                        .reserve(Pool::Temporary, b.remaining(Pool::Temporary))
                        .unwrap();
                    let err = host
                        .event(events, WindowEvent::RedrawRequested)
                        .unwrap_err();
                    assert_eq!((err.exit, err.reason), (6, "frame_staging"));
                    drop(temp);
                    assert!(
                        host.active
                            .as_ref()
                            .unwrap()
                            .2
                            .report
                            .get("refused_resize")
                            .is_none()
                    );
                }
                let one = b.reserve(PlannedGraphics, 1).unwrap();
                host.event(events, WindowEvent::RedrawRequested).unwrap();
                let (_, native, scene) = host.active.as_ref().unwrap();
                assert_eq!(configured(host), Some(previous));
                assert!(native.reconfigure);
                assert_eq!(native.acquisitions, i + 1);
                assert_eq!(scene.submissions, (i + 1) as u64);
                assert_eq!(scene.report["refused_resize"], json!(CHECK_SIZES[1]));
                assert_eq!(scene.report["refused_tick"], host.frames[0].tick);
                assert_eq!(scene.report["resize_reason"], "frame_memory");
                drop(one);
                host.event(events, WindowEvent::RedrawRequested).unwrap();
                drop(pressure);
                let (_, native, scene) = host.active.as_ref().unwrap();
                assert_eq!(configured(host), Some(CHECK_SIZES[1]));
                assert_eq!(native.acquisitions, i + 2);
                assert_eq!(scene.submissions, (i + 2) as u64);
                assert_eq!(b.usage(PlannedGraphics).live, 108);
                assert_eq!(b.usage(Pool::Display).live, 768 * 320 * 10);
                assert_eq!(b.usage(Pool::Display).peak, 640 * 256 * 4 + 768 * 320 * 10);
                println!(
                    "retry {i}: old={live}, need={DRAWS}, acquisitions={}, submissions={}, live={}",
                    native.acquisitions,
                    scene.submissions,
                    b.usage(PlannedGraphics).live
                );
            }
            // Refuse the same scene at a fixed size, both with and without
            // live stats. The caller must see the fault even without JSON.
            for monitored in [false, true] {
                let (_, native, scene) = host.active.as_mut().unwrap();
                assert!(!native.reconfigure);
                scene.monitor = monitored.then(monitor::Monitor::default);
                let before = scene.submissions;
                let pressure = b
                    .reserve(PlannedGraphics, b.remaining(PlannedGraphics) - DRAWS + 1)
                    .unwrap();
                for _ in 0..2 {
                    let err = host
                        .event(events, WindowEvent::RedrawRequested)
                        .unwrap_err();
                    assert_eq!((err.exit, err.reason), (6, "frame_memory"));
                    assert_eq!(host.active.as_ref().unwrap().2.submissions, before);
                }
                drop(pressure);
                host.event(events, WindowEvent::RedrawRequested).unwrap();
                assert_eq!(host.active.as_ref().unwrap().2.submissions, before + 1);
            }
            // This cartridge has no HUD. In the live path a tight frame
            // may skip stats, then install the font on a normal submission.
            let (_, _, scene) = host.active.as_mut().unwrap();
            assert!(scene.bitmap.is_none() && scene.overlay.font.is_none());
            let prior = scene.report.clone();
            let before = scene.submissions;
            let mut monitor = monitor::Monitor::default();
            monitor.cycle();
            monitor.finish(Instant::now(), monitor::Rendering::default());
            scene.monitor = Some(monitor);
            scene.recording_room = Some(2 * View::RECORDING_BYTES);
            let pressure = b
                .reserve(Pool::Temporary, b.remaining(Pool::Temporary) - staging)
                .unwrap();
            host.event(events, WindowEvent::RedrawRequested).unwrap();
            let scene = &host.active.as_ref().unwrap().2;
            assert_eq!(scene.submissions, before + 1);
            assert!(scene.overlay.font.is_none());
            assert!(scene.submitted.is_none());
            drop(pressure);
            let available = b.remaining(Pool::Temporary);
            host.event(events, WindowEvent::RedrawRequested).unwrap();
            let scene = &host.active.as_ref().unwrap().2;
            assert!(scene.overlay.font.is_some());
            assert_eq!(scene.submissions, before + 2);
            assert!(scene.submitted.is_some());
            assert!(b.remaining(Pool::Temporary) < available);
            // The next frame fits only after the last submission retires.
            let rest = b
                .reserve(PlannedGraphics, b.remaining(PlannedGraphics))
                .unwrap();
            host.event(events, WindowEvent::RedrawRequested).unwrap();
            let scene = &mut host.active.as_mut().unwrap().2;
            assert_eq!(scene.submissions, before + 3);
            assert!(scene.submitted.is_some());
            assert_eq!(scene.report, prior);
            scene.retire().unwrap();
            assert_eq!(scene.retire().unwrap(), Duration::ZERO);
            assert_eq!(b.remaining(Pool::Temporary), available);
            drop(rest);
            // With two split cameras, leave room for both pictures of a
            // correction while the GPU still owns this frame's upload.
            scene.monitor = Some(monitor::Monitor::default());
            let pair = PeerDisplay::max_views(2) * View::RECORDING_BYTES;
            scene.recording_room = Some(pair);
            for short in [1, 0] {
                let pressure = b
                    .reserve(Pool::Temporary, available - staging - pair + short)
                    .unwrap();
                host.event(events, WindowEvent::RedrawRequested).unwrap();
                let scene = &mut host.active.as_mut().unwrap().2;
                assert_eq!(scene.submitted.is_some(), short == 0);
                if short == 0 {
                    assert_eq!(b.remaining(Pool::Temporary), 4 * View::RECORDING_BYTES);
                }
                scene.retire().unwrap();
                drop(pressure);
                assert_eq!(b.remaining(Pool::Temporary), available);
            }

            // Keep one picture through a refusal, even if every redraw
            // requests a new size. Only a submission restores the retry.
            let drag = [CHECK_SIZES[0], [704, 288], CHECK_SIZES[0]];
            for (monitored, attempts) in [(false, drag), (true, drag), (true, [CHECK_SIZES[1]; 3])]
            {
                let (_, native, scene) = host.active.as_mut().unwrap();
                scene.monitor = monitored.then(monitor::Monitor::default);
                let counts = (native.acquisitions, scene.submissions);
                let pressure = b
                    .reserve(PlannedGraphics, b.remaining(PlannedGraphics) - DRAWS + 1)
                    .unwrap();
                for (i, changed) in attempts.into_iter().enumerate() {
                    let next = PhysicalSize::<u32>::from(changed);
                    let _ = window.request_inner_size(next);
                    assert_eq!(window.inner_size(), next);
                    host.event(events, WindowEvent::Resized(next)).unwrap();
                    let result = host.event(events, WindowEvent::RedrawRequested);
                    if i == 0 {
                        result.unwrap();
                    } else {
                        let err = result.unwrap_err();
                        assert_eq!((err.exit, err.reason), (6, "frame_memory"));
                        assert_eq!(err.failed_tick, Some(host.frames[0].tick));
                    }
                    assert_eq!(configured(host), Some(CHECK_SIZES[1]));
                    let (_, native, scene) = host.active.as_ref().unwrap();
                    assert_eq!((native.acquisitions, scene.submissions), counts);
                }
                drop(pressure);
                let _ = window.request_inner_size(size);
                host.event(events, WindowEvent::Resized(size)).unwrap();
                host.event(events, WindowEvent::RedrawRequested).unwrap();
                let (_, native, scene) = host.active.as_mut().unwrap();
                assert_eq!(native.acquisitions, counts.0 + 1);
                assert_eq!(scene.submissions, counts.1 + 1);
                scene.retire().unwrap();
            }
            self.1 = true;
        }
    }
    let mut artifacts = Vec::new();
    let proof = Proof {
        check: false,
        dir: Path::new("."),
        artifacts: &mut artifacts,
    };
    let mut host = Host::new(&mut art, &b, generation, &mut frames, proof);
    host.preview = Some((&mut game, &seats));
    host.deadline = Instant::now() + Duration::from_secs(5);
    let mut probe = Probe(host, false);
    EventLoop::builder()
        .with_any_thread(true)
        .build()
        .unwrap()
        .run_app(&mut probe)
        .unwrap();
    assert!(probe.1, "surface admission probe did not complete");
    let scene = &probe.0.active.as_ref().unwrap().2;
    assert_eq!(scene.capture_work, [1, 0]);
    drop(probe);
    assert_eq!(b.usage(Pool::Display).live, 0);
    assert_eq!(b.usage(PlannedGraphics).live, 108);
    drop(art);
    assert_eq!(b.usage(PlannedGraphics).live, 0);
}

#[test]
#[ignore = "requires a Vulkan or DX12 adapter"]
fn retained_installation() {
    use super::{CartridgeSlot, Delivery, Game, ax_compile_worker};
    use Pool::{PlannedGraphics, Resident, Temporary};
    use ax_core::{cartridge::export, game::Context};
    ax_compile_worker();
    let context = Context {
        version: 1,
        mode: "pickup-duel".into(),
        teams: vec![Some(1), Some(2)],
        seed: 2,
        params: [("spawn_distance".into(), 2)].into(),
    };
    let build = export::build(Path::new("examples/pickup")).unwrap();
    let b = Budgets::new(32 << 20);
    let instance = w::Instance::new(w::InstanceDescriptor::new_without_display_handle());
    let mut slot = CartridgeSlot::new(&b);
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path();
    let mut hashes = vec![];
    type DelayedError = Box<dyn Fn(&'static str)>;
    let mut retired: Option<(Recording, DelayedError)> = None;
    for pass in ["installed", "reloaded", "again"] {
        slot.read_rom(build.bytes(), Some(&context)).unwrap();
        let rom = slot.installed().unwrap();
        let mut game = Game::from_rom(rom, &context, Delivery::OfflineReplay).unwrap();
        let generation = Generation::default();
        let recording = generation.record(-1, game.draw(&[Some(1), Some(2)]).unwrap());
        let (_, mut art) = slot.take_media().unwrap();
        let (mut scene, _) = Scene::open(&instance, None, &mut art, &b, true, generation).unwrap();
        let payload = &scene.report["cpu_artwork"];
        assert!(payload["decoded"].as_u64().unwrap() > 0);
        assert_eq!(payload["retained"], 0);
        let dir = root.join(pass);
        std::fs::create_dir(&dir).unwrap();
        let mut artifacts = vec![];
        let mut proof = Proof {
            check: true,
            dir: &dir,
            artifacts: &mut artifacts,
        };
        if let Some((stale, complete)) = retired.take() {
            // A queued draw and a delayed device error both target the old
            // generation, even on a byte-identical reload into the same slot.
            complete("GPU device lost");
            assert!(stale.owner.upgrade().is_none());
            let err = scene
                .frame(&stale, CHECK_SIZES[0], None, &mut proof)
                .unwrap_err();
            assert_eq!(err.reason, "stale_recording");
            assert_eq!(scene.submissions, 0);
            scene.drain().unwrap();
        }
        scene
            .frame(&recording, CHECK_SIZES[0], None, &mut proof)
            .unwrap();
        assert_eq!(scene.capture_work, [1, 1]);
        if pass == "installed" {
            // The previous installation stays playable during the attempt.
            // Stage the replacement privately under the very same host ledger.
            let resident = b.usage(Resident).live;
            let mut candidate = CartridgeSlot::new(&b);
            candidate.read_rom(build.bytes(), Some(&context)).unwrap();
            assert_eq!(b.usage(PlannedGraphics).live, 216);
            let pressure = b.reserve(Temporary, (32 << 20) - 107).unwrap();
            let (_, mut replacement) = candidate.take_media().unwrap();
            let attempt = Generation::default();
            let pending = Arc::downgrade(&attempt.0);
            let complete = attempt.failure_callback();
            assert!(
                matches!(Scene::open(&instance,None,&mut replacement,&b,true,attempt),Err(e) if e.reason=="mesh_staging")
            );
            complete("GPU device lost");
            assert!(pending.upgrade().is_none());
            drop(pressure);
            drop(replacement);
            assert_eq!(b.usage(Resident).live, resident);
            assert_eq!(b.usage(PlannedGraphics).live, 108);
            assert_eq!(b.usage(Temporary).live, 0);
            let pressure = b
                .reserve(PlannedGraphics, b.remaining(PlannedGraphics))
                .unwrap();
            assert_eq!(
                scene
                    .frame(&recording, CHECK_SIZES[0], None, &mut proof)
                    .unwrap_err()
                    .reason,
                "frame_memory"
            );
            drop(pressure);
            for size in [[0, 256], [640, 0], [1, 256]] {
                assert_eq!(
                    scene
                        .frame(&recording, size, None, &mut proof)
                        .unwrap_err()
                        .reason,
                    "target_size"
                );
            }
            assert_eq!(scene.submissions, 1);
            scene
                .frame(&recording, CHECK_SIZES[0], None, &mut proof)
                .unwrap();
            // A lit frame needs a second mapped region, but no geometry upload.
            let _charge = super::reserve_views(&b, 2).unwrap();
            let mut lit = scene
                .generation
                .record(-1, game.draw(&[Some(1), Some(2)]).unwrap());
            // Clipping cannot turn an invalid material into a valid frame.
            let offset = lit.views[0].meshes[0].offset;
            lit.views[0].meshes[0].offset[0] = 50.;
            lit.views[0].meshes[0].standard = Some([0.5, 0., f32::NAN]);
            assert_eq!(
                scene
                    .frame(&lit, CHECK_SIZES[0], None, &mut proof)
                    .unwrap_err()
                    .reason,
                "material"
            );
            lit.views[0].meshes[0].offset = offset;
            lit.views[0].meshes[0].standard = Some([0.5, 0., 1.]);
            let copy = scene.hdr_copy;
            scene.hdr_copy = false;
            assert_eq!(
                scene
                    .frame(&lit, CHECK_SIZES[0], None, &mut proof)
                    .unwrap_err()
                    .reason,
                "hdr_copy"
            );
            scene.hdr_copy = copy;
            let pressure = b.reserve(Temporary, b.remaining(Temporary)).unwrap();
            assert_eq!(
                scene
                    .frame(&lit, CHECK_SIZES[0], None, &mut proof)
                    .unwrap_err()
                    .reason,
                "frame_staging"
            );
            drop(pressure);
            assert_eq!(scene.submissions, 2);
            // The original tight staging allowance now fits. Both HDR and
            // display readback belong to the host, even with padded rows.
            let _pressure = b
                .reserve(Temporary, b.remaining(Temporary) - 640 * 256 * 4 - 1024)
                .unwrap();
            scene.frame(&lit, CHECK_SIZES[0], None, &mut proof).unwrap();
            let check = proof.artifacts.pop().unwrap();
            assert_eq!(check["frame"]["mesh_upload"], false);
            assert_ne!(check["sha256"], proof.artifacts[0]["sha256"]);
            // Each 322-pixel HDR view keeps its row padding; display rows do not.
            scene.frame(&lit, [644, 256], None, &mut proof).unwrap();
            let padded = proof.artifacts.pop().unwrap();
            assert_eq!(padded["bytes"], 644 * 256 * 4);
            assert_eq!(padded["frame"]["hdr"]["stride"], 2816);
            assert_eq!(padded["frame"]["hdr"]["bytes"], 2 * 256 * 2816);
            println!("aligned: {check}\npadded: {padded}");
            drop(_pressure);

            // Allow the regular frame but no extra light buffer. The
            // shadowed recording must remain playable and recover unchanged.
            lit.views[0].lights = Some(ax_graphics::Lights::direct(Vec3::Y));
            scene.frame(&lit, CHECK_SIZES[0], None, &mut proof).unwrap();
            let plain = proof.artifacts.pop().unwrap();
            let bytes = plain["frame"]["charges"]["planned_graphics"]["live"]
                .as_u64()
                .unwrap() as usize;
            lit.views[0].shadows[0] = Some(ax_graphics::ShadowLight::Directional(0));
            let allowance = bytes - b.usage(PlannedGraphics).live;
            let pressure = b
                .reserve(PlannedGraphics, b.remaining(PlannedGraphics) - allowance)
                .unwrap();
            scene.frame(&lit, CHECK_SIZES[0], None, &mut proof).unwrap();
            let limited = proof.artifacts.pop().unwrap();
            assert_eq!(limited["frame"]["shadows"]["fallback"], "frame_memory");
            assert_eq!(limited["sha256"], plain["sha256"]);
            drop(pressure);
            scene.frame(&lit, CHECK_SIZES[0], None, &mut proof).unwrap();
            let restored = proof.artifacts.pop().unwrap();
            assert_eq!(restored["frame"]["shadows"]["passes"], 1);
            assert_eq!(restored["frame"]["shadows"]["side"], 1024);

            // Seat two can request a lamp whose near plane underflows.
            // Its fallback must leave seat one's sun and both colors intact.
            lit.views[1].lights = Some(ax_graphics::Lights::direct(Vec3::Y));
            for (range, outer, x) in [(1e-35, 0.5, 0.), (3., 1e-19, 1e21)] {
                // The second matrix is finite, but its product with the
                // distant object overflows. Neither case is work pressure.
                lit.views[1].meshes[0].offset[0] = x;
                lit.views[1].local_lights = vec![ax_graphics::LocalLight::new(
                    Vec3::Y,
                    range,
                    Vec3::ZERO,
                    -Vec3::Y,
                    0.,
                    outer,
                )];
                lit.views[1].shadows[0] = None;
                scene.frame(&lit, CHECK_SIZES[0], None, &mut proof).unwrap();
                let reference = proof.artifacts.pop().unwrap();
                lit.views[1].shadows[0] = Some(ax_graphics::ShadowLight::Spot(0));
                scene.frame(&lit, CHECK_SIZES[0], None, &mut proof).unwrap();
                let isolated = proof.artifacts.pop().unwrap();
                assert_eq!(isolated["frame"]["shadows"]["fallback"], "projection");
                assert_eq!(isolated["frame"]["shadows"]["passes"], 1);
                assert_eq!(isolated["sha256"], reference["sha256"]);
            }

            // Neither projector sees the center token. Each sees only its
            // own side, including two separated ranges in the first light.
            let view = &mut lit.views[0];
            let token = view.meshes[0];
            view.meshes = [0., -4., 4., -4., 15.]
                .map(|x| MeshDraw {
                    offset: [x, 0., 0.],
                    ..token
                })
                .to_vec();
            view.local_lights = [-4., 4.]
                .map(|x| {
                    ax_graphics::LocalLight::new(
                        Vec3::new(x, 0., 4.),
                        10.,
                        Vec3::ONE,
                        -Vec3::Z,
                        0.,
                        0.35,
                    )
                })
                .to_vec();
            view.shadows[0] = Some(ax_graphics::ShadowLight::Spot(0));
            view.shadows[1] = Some(ax_graphics::ShadowLight::Spot(1));
            // Both cameras build the clusters. Only the first needs them on the GPU.
            lit.views[1].meshes = vec![lit.views[0].meshes[4]];
            lit.views[1].local_lights = lit.views[0].local_lights.clone();
            scene.frame(&lit, CHECK_SIZES[0], None, &mut proof).unwrap();
            let split = proof.artifacts.pop().unwrap();
            let frame = &split["frame"];
            assert_eq!(frame["shadows"]["passes"], 2);
            assert_eq!(frame["clusters"]["views"][1]["local"], 2);
            assert_eq!(frame["clusters"]["bytes"], Clusters::bytes(2));
            assert_eq!(frame["instances"], 6);
            assert_eq!(frame["uploaded_instances"], 4);
            assert_eq!(frame["shadow_draws"], 3);
            assert_eq!(frame["indexed_draws"], 4);

            // With no visible receiver the same offscreen casters consume
            // no per-frame mesh buffers. Both cameras still clear.
            lit.views[0].meshes[0].offset[0] = 15.;
            scene.frame(&lit, CHECK_SIZES[0], None, &mut proof).unwrap();
            let hidden = proof.artifacts.pop().unwrap();
            let frame = &hidden["frame"];
            assert_eq!(frame["instance_buffers"], 0);
            assert_eq!(frame["indexed_draws"], 0);
            assert_eq!(frame["view_uploads"], 0);
            assert_eq!(frame["shadows"]["passes"], 0);
            assert_eq!(frame["clusters"]["bytes"], 0);
            assert_eq!(
                frame["clusters"]["views"],
                split["frame"]["clusters"]["views"]
            );
            assert_eq!(frame["frame_upload_bytes"], 0);
            lit.views[0].meshes.clear();
            lit.views[1].meshes.clear();
            scene.frame(&lit, CHECK_SIZES[0], None, &mut proof).unwrap();
            let empty = proof.artifacts.pop().unwrap();
            assert_eq!(hidden["sha256"], empty["sha256"]);
            assert_eq!(b.usage(Temporary).live, 2 * View::RECORDING_BYTES);
            assert_eq!(b.usage(Pool::Display).live, 0);
        }
        retired = Some((recording, Box::new(scene.generation.failure_callback())));
        if pass == "again" {
            let request: capture::Request =
                serde_json::from_str(include_str!("../../examples/frames/frames.json")).unwrap();
            let verify = |err: Failure, reason| {
                let e = capture::failure(err, 1, &request.resources(0));
                assert_eq!(
                    (e.exit, e.phase, e.reason, e.failed_tick),
                    (5, "presentation", reason, Some(1))
                );
                let detail = e.detail.unwrap();
                let resources = "slot:2: display, scene, indices";
                if reason == "device_error" {
                    assert!(detail.starts_with("GPU device lost during presentation on "));
                    assert!(detail.ends_with(resources));
                } else {
                    assert_eq!(detail, resources);
                }
            };
            // Cancel a real pending read rather than substituting mapped bytes.
            let staging = scene.device.create_buffer(&w::BufferDescriptor {
                label: None,
                size: 8,
                usage: w::BufferUsages::MAP_READ | w::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let pending = map_readback(&staging);
            staging.unmap();
            scene.drain().unwrap();
            verify(map_ready(pending).unwrap_err(), "map_failed");
            let retry = map_readback(&staging);
            scene.drain().unwrap();
            map_ready(retry).unwrap();
            staging.unmap();
            // An error from the active generation, unlike a retired one, is fatal.
            scene.generation.failure_callback()("GPU device lost");
            verify(scene.drain().unwrap_err(), "device_error");
        }
        hashes.extend(artifacts.into_iter().map(|a| a["sha256"].clone()));
        drop(scene);
        drop(game);
        assert!(matches!(
            Scene::open(&instance, None, &mut art, &b, true, Generation::default()),
            Err(e) if e.reason == "stale_installation"
        ));
        drop(art);
        for pool in [Resident, Temporary, PlannedGraphics, Pool::Display] {
            assert_eq!(b.usage(pool).live, 0);
        }
        println!("{pass}: {}", usage(&b));
    }
    assert_eq!(hashes.len(), 4);
    assert!(hashes.iter().all(|hash| hash == &hashes[0]));
    println!(
        "before rejection / after rejection / fresh load: {}",
        hashes[0]
    );
}
