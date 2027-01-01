use crate::{devkit::INPUT_BYTES, rows, surface};
pub(crate) mod import;
mod projects;
mod rom;
mod source;
#[cfg(test)]
mod tests;
use ax_core::cartridge::export::{
    SourceLimits,
    document::{Grant, Opening, Project, Save},
};
use ax_core::{
    cartridge::budget::{Budgets, Pool, Reservation},
    host::{HostVm, charge_native},
};
use ax_graphics::{
    Blit, Draw, Material, MeshOrder, MeshPass, MeshView, Surface, Targets, ViewLayers,
};
use ax_graphics::{
    attachment,
    canvas::{self, Bitmap, Canvas, Frame, Quad},
    display::Display,
};
use glam::{Affine3A, Mat3, Mat4, Vec3, camera::rh::proj::directx::orthographic};
use mlua::{ErrorContext, Function, LuaString, Table};
use std::{
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::Instant,
};
use wgpu as w;
use winit::{
    application::ApplicationHandler,
    dpi::PhysicalSize,
    event::{ElementState, MouseButton, WindowEvent},
    event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy},
    keyboard::{Key, NamedKey},
    window::{Window, WindowId},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

struct App {
    destination: Option<import::Destination>,
    published: Option<(PathBuf, [u8; 32])>,
    rom: Option<rom::Inspection>,
    entry: Option<Rc<String>>,
    play: Option<projects::Preview>,
    worker: Option<projects::Worker>,
    tests: projects::Panel,
    handler: Function,
    vm: HostVm,
    _lease: Option<Grant>,
    project: Option<Rc<Project>>,
    state: Table,
}

fn camera([_, _, width, height]: [f32; 4], angle: f32, zoom: f32, high: bool) -> Mat4 {
    let half = width / height * zoom;
    orthographic(-half, half, -zoom, zoom, 0., 2000.)
        * Mat4::from_translation(-Vec3::Z * 1000.)
        * Mat4::from_rotation_x(if high {
            std::f32::consts::FRAC_PI_2
        } else {
            0.22
        })
        * Mat4::from_rotation_y(angle)
}

// The Editor also reserves document and dispatch work within its 10,000 units.
const SOURCES: SourceLimits = SourceLimits {
    input_bytes: INPUT_BYTES,
    code_bytes: ax_core::game::Game::COMPILER_INPUT,
    // Buffered files use the current host grant. WAV is read incrementally.
    extra_media: usize::MAX,
    artwork_bytes: usize::MAX,
    pcm_bytes: usize::MAX,
};

impl App {
    fn start(root: Option<&Path>) -> Result<Self> {
        let project = root
            .map(|p| {
                Project::open_with_sources(p, SOURCES, 2 << 20)
                    .map(Rc::new)
                    .map_err(|e| e.detail)
            })
            .transpose()?;
        Self::bind(project)
    }

    fn opened<'a, T>(
        job: &mut Opening<'a, T>,
        place: impl AsyncFnOnce(ax_core::cartridge::MeshAsset<'_>) -> std::result::Result<T, String>
        + 'a,
    ) -> Result<Option<(Self, Vec<T>)>> {
        let Some((project, assets)) = job.poll(place).map_err(|e| e.detail)? else {
            return Ok(None);
        };
        Ok(Some((Self::bind(Some(Rc::new(project)))?, assets)))
    }

    fn bind(project: Option<Rc<Project>>) -> Result<Self> {
        let (vm, lease) = if let Some(p) = &project {
            let (vm, grant) = p.workshop()?;
            (vm, Some(grant))
        } else {
            (Project::editor()?, None)
        };

        let binding = vm.run(|lua| {
            let env = lua.globals();
            let widgets: Table = lua
                .load(include_str!("../../shared/widgets.luau"))
                .set_environment(lua.create_table()?)
                .eval()?;
            let state = lua.create_table()?;
            state.set("folderLimit", crate::launch::IDENTIFIER_BYTES)?;

            let p = project.clone();
            let preview = lua.create_function(move |lua, src: LuaString| {
                let p = p
                    .as_ref()
                    .ok_or_else(|| mlua::Error::runtime("No project"))?;
                p.charge_source(lua, &src)?;
                let worlds = lua.create_table()?;
                let mut result = Ok(());
                if let Err(e) = p.preview(&src.to_str()?, |id, w| {
                    if result.is_ok() {
                        result = lua.create_sequence_from(w).and_then(|v| worlds.set(id, v));
                    }
                }) {
                    return Ok((None, Some(e.detail)));
                }
                result?;
                Ok((Some(worlds), None))
            })?;
            let p = project.clone();
            let replace = lua.create_function(
                move |lua,
                      (src, id, prop, key, v, axis): (
                    LuaString,
                    Option<LuaString>,
                    bool,
                    LuaString,
                    LuaString,
                    Option<usize>,
                )| {
                    let p = p
                        .as_ref()
                        .ok_or_else(|| mlua::Error::runtime("No project"))?;
                    p.charge_source(lua, &src)?;
                    let id = id.as_ref().map(LuaString::to_str).transpose()?;
                    Ok(
                        match source::replace(
                            &src.to_str()?,
                            id.as_deref(),
                            prop,
                            &key.to_str()?,
                            &v.to_str()?,
                            axis,
                        ) {
                            Ok(s) => (Some(s), None),
                            Err(e) => (None, Some(e)),
                        },
                    )
                },
            )?;
            let quote = lua.create_function(|lua, s: LuaString| {
                charge_native(lua, 1)?;
                Ok(source::quote(&s.to_str()?))
            })?;
            let number = lua.create_function(|lua, s: LuaString| {
                charge_native(lua, 1)?;
                Ok(Project::number(&s.to_str()?))
            })?;
            let project_point =
                lua.create_function(
                    |lua,
                     (view, angle, zoom, high, x, y, z): (
                        [f32; 4],
                        f32,
                        f32,
                        bool,
                        f32,
                        f32,
                        f32,
                    )| {
                        charge_native(lua, 1)?;
                        let p =
                            camera(view, angle, zoom, high).transform_point3(Vec3::new(x, y, z));
                        Ok((
                            view[0] + (1. + p.x) * view[2] * 0.5,
                            view[1] + (1. - p.y) * view[3] * 0.5,
                        ))
                    },
                )?;
            let projects: Function = lua
                .load(include_str!("projects.luau"))
                .set_environment(env.clone())
                .eval()?;
            let factory: Function = lua
                .load(include_str!("main.luau"))
                .set_environment(env)
                .eval()?;
            let handler: Function = factory.call((
                widgets,
                state.clone(),
                preview,
                replace,
                quote,
                number,
                project_point,
                projects::catalog(lua)?,
                projects,
                project
                    .as_ref()
                    .map(|p| p.initial_catalog(lua))
                    .transpose()?,
            ))?;
            Ok((handler, state))
        });
        let (handler, state) = binding.map_err(|error| {
            if error.downcast_ref::<ax_core::host::Stop>() == Some(&ax_core::host::Stop::Work) {
                error.context("ax.toml: reduce the asset list or scene complexity and retry")
            } else {
                error
            }
        })?;
        if let Some(warning) = project.as_ref().and_then(|p| p.opening_warning()) {
            state.set("message", warning)?;
        }
        Ok(Self {
            play: None,
            worker: None,
            tests: Default::default(),
            destination: None,
            published: None,
            rom: None,
            entry: None,
            handler,
            vm,
            _lease: lease,
            project,
            state,
        })
    }

    fn request_save(&self, slot: &mut Option<Save>) -> Result<()> {
        let request = self.state.get::<String>("request")?;
        self.state.set("request", mlua::Nil)?;
        if request == "cancelSave" {
            slot.take();
            return self.complete_operation("cancelled", None);
        }
        let lease = self._lease.as_ref().ok_or("Project closed")?;
        if request == "checkEdit" {
            *slot = Some(lease.take_edit().ok_or("Missing edit check")?);
            return Ok(());
        }
        let revision = self.state.get::<String>("saving")?;
        match lease.save(&revision) {
            Ok(save) => *slot = Some(save),
            Err(e) => self.complete_operation("checked", Some(&e.detail))?,
        }
        Ok(())
    }

    fn complete_operation(&self, event: &str, message: Option<&str>) -> Result<()> {
        self.vm
            .run(|_| self.handler.call::<()>((event, message, 0, 0, 0, 0)))?;
        Ok(())
    }

    fn poll_save(&self, slot: &mut Option<Save>) -> Result<bool> {
        let Some(save) = slot else { return Ok(false) };
        let error = match save.poll() {
            Ok(false) => return Ok(false),
            Ok(true) => None,
            Err(e) => Some(e.detail),
        };
        slot.take();
        self.complete_operation("checked", error.as_deref())?;
        Ok(true)
    }

    #[cfg(test)]
    fn dispatch(
        &self,
        event: &str,
        key: &str,
        point: [f64; 2],
        size: [u32; 2],
    ) -> Result<Vec<Quad>> {
        let budgets = Budgets::new(32 << 20);
        let rows = self.deliver(event, key, point, size, &budgets)?.0;
        if matches!(
            self.state.get::<Option<String>>("request")?.as_deref(),
            Some("save" | "checkEdit")
        ) {
            let mut save = None;
            self.request_save(&mut save)?;
            while save.is_some() && !self.poll_save(&mut save)? {
                std::thread::yield_now();
            }
        }
        Ok(rows)
    }

    fn deliver<'a>(
        &self,
        event: &str,
        key: &str,
        [x, y]: [f64; 2],
        [width, height]: [u32; 2],
        budgets: &'a Budgets,
    ) -> Result<(Vec<Quad>, Option<Reservation<'a>>)> {
        let start = Instant::now();
        let mut charge = None;
        let (quads, bytes) = self.vm.run(|lua| {
            let before = lua.used_memory();
            let rows: Table = self.handler.call((event, key, x, y, width, height))?;
            let out = if event == "paint" {
                let (out, reservation) = rows::paint(rows, budgets)?;
                charge = Some(reservation);
                out
            } else {
                Vec::new()
            };
            Ok((out, lua.used_memory().saturating_sub(before)))
        })?;
        if std::env::var_os("AX_WORKSHOP_TRACE").is_some() {
            eprintln!(
                "{event} {width}x{height} {} quads {bytes} VM growth {:?} activations={}",
                quads.len(),
                start.elapsed(),
                self.state.get::<u32>("activations")?
            );
        }
        Ok((quads, charge))
    }

    fn restart(&mut self) -> Result<()> {
        // Never replay an event: its transaction may already have succeeded.
        let fresh = Self::bind(self.project.clone())?;
        fresh.state.set(
            "message",
            "Editor restarted. Check your changes before saving.",
        )?;
        self.replace_editor(fresh)
    }

    // A new editor VM for the same project must not close its live Console.
    fn replace_editor(&mut self, mut fresh: Self) -> Result<()> {
        if self.play.is_some() && self.state.get::<bool>("playtesting")? {
            fresh.state.set("playtesting", true)?;
            fresh.play = self.play.take();
        }
        *self = fresh;
        Ok(())
    }
}

struct Fit {
    center: Vec3,
    radius: f32,
    extent: Vec3,
}

impl Fit {
    fn new([lo, hi]: [[f32; 3]; 2]) -> Self {
        let (lo, hi) = (Vec3::from(lo), Vec3::from(hi));
        let center = lo * 0.5 + hi * 0.5;
        let radius = (hi.as_dvec3() - center.as_dvec3()).length() as f32;
        Self {
            center,
            radius,
            extent: lo.abs().max(hi.abs()),
        }
    }

    fn transform(&self, view: Mat4) -> Option<Mat4> {
        let clip = view
            * Mat4::from_scale(Vec3::splat(1. / self.radius))
            * Mat4::from_translation(-self.center);
        // Bound products before cancellation, including intermediate poses.
        (clip.is_finite() && (clip.abs() * self.extent.extend(1.)).is_finite()).then_some(clip)
    }
}

struct Placement<'a> {
    parts: Vec<(surface::Uploaded<'a>, Reservation<'a>)>,
    groups: Vec<ax_core::cartridge::Placement>,
    _group_memory: Reservation<'a>,
    count: usize,
    fit: Fit,
}

fn staging_bytes(count: usize) -> usize {
    count.saturating_mul(
        size_of::<Draw>() + size_of::<Surface>() + size_of::<(usize, usize, MeshOrder)>(),
    )
}

fn placement<'a>(
    device: &w::Device,
    queue: &w::Queue,
    usage: w::TextureUsages,
    budgets: &'a Budgets,
    asset: &ax_core::cartridge::MeshAsset<'_>,
    skin: ax_graphics::Skinning,
) -> std::result::Result<Placement<'a>, String> {
    surface::immediate(place_model(
        device, queue, usage, budgets, asset, skin, false,
    ))
}

async fn place_model<'a>(
    device: &w::Device,
    queue: &w::Queue,
    usage: w::TextureUsages,
    budgets: &'a Budgets,
    asset: &ax_core::cartridge::MeshAsset<'_>,
    skin: ax_graphics::Skinning,
    cooperative: bool,
) -> std::result::Result<Placement<'a>, String> {
    let mut lo = Vec3::splat(f32::INFINITY);
    let mut hi = Vec3::splat(f32::NEG_INFINITY);
    let mut count = 0;
    // Cache each referenced mesh's bounds once even if many nodes share it.
    let mut bounds = vec![None; asset.parts.len()];
    let placements = asset.placements();
    // A group always needs at least one instance. Refuse an unrenderable
    // preview before expanding a compact directory into editor transforms.
    if staging_bytes(placements.len()) > budgets.remaining(Pool::Temporary) {
        return Err("mesh_staging".into());
    }
    let memory = budgets
        .reserve(
            Pool::Resident,
            placements.len() * size_of::<ax_core::cartridge::Placement>(),
        )
        .map_err(|_| "placement budget")?;
    let mut groups = Vec::new();
    groups
        .try_reserve_exact(placements.len())
        .map_err(|_| "placement allocation")?;
    groups.extend(placements);
    if groups.iter().any(|g| g.joint.is_some()) {
        let rig = asset.parts[0].skin.ok_or("Missing attachment rig")?;
        let _pose = budgets
            .reserve(Pool::Resident, rig.joint_count() * 64)
            .map_err(|_| "pose budget")?;
        let mut rest = vec![[0.; 16]; rig.joint_count()];
        rig.sample(None, &mut rest)?;
        for group in &mut groups {
            if let Some(joint) = group.joint {
                group.world =
                    Affine3A::from_mat4(Mat4::from_cols_array(&rest[joint])).to_cols_array();
            }
        }
    }
    for group in &groups {
        let (a, b) = *bounds[group.parts.start].get_or_insert_with(|| {
            asset.parts[group.parts.clone()].iter().fold(
                (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
                |(min, max), part| {
                    (
                        min.min(Vec3::from(part.bounds[0])),
                        max.max(Vec3::from(part.bounds[1])),
                    )
                },
            )
        });
        let world = Affine3A::from_cols_array(&group.world);
        for x in [a.x, b.x] {
            for y in [a.y, b.y] {
                for z in [a.z, b.z] {
                    let p = world.transform_point3(Vec3::new(x, y, z));
                    lo = lo.min(p);
                    hi = hi.max(p);
                }
            }
        }
        count += group.parts.len();
    }
    let fit = Fit::new([lo.to_array(), hi.to_array()]);
    let mut parts: Vec<(surface::Uploaded<'a>, Reservation<'a>)> =
        Vec::with_capacity(asset.parts.len());
    let mut uploads =
        surface::MeshUploads::new(device, queue, budgets, usage, skin, &asset.images, || {
            asset.parts.iter()
        })?;
    let prepared = async {
        for mesh in &asset.parts {
            // Editor views coexist while Refresh prepares a replacement. The
            // cartridge is admitted separately, against a fresh Console budget.
            let external = mesh
                .images
                .filter(|_| mesh.material_back == 0)
                .map_or(0, |i| asset.images.extra_bytes(i, parts.len()));
            let charge = budgets
                .reserve(Pool::Display, mesh.planned_graphics() + external)
                .map_err(|_| "Viewport asset size overflow")?;
            let previous = |i: usize| &parts[i].0;
            let oom = "Insufficient device memory for the viewport";
            let part = if cooperative {
                // Never keep an error scope open across another window redraw.
                let mut part =
                    std::pin::pin!(uploads.upload_part(mesh, parts.len(), previous, true));
                std::future::poll_fn(|cx| {
                    surface::allocate(device, || part.as_mut().poll(cx))
                        .unwrap_or(std::task::Poll::Ready(Err(oom)))
                })
                .await?
            } else {
                surface::allocate(device, || uploads.upload(mesh, parts.len(), previous))
                    .map_err(|_| oom)??
            };
            parts.push((part, charge));
        }
        Ok::<_, &'static str>(())
    }
    .await;
    // On a refused replacement, retire queued writes before releasing
    // their scratch and returning to the last usable preview.
    let _stage = uploads.submit();
    surface::drain(device).map_err(|e| e.to_string())?;
    prepared?;
    Ok(Placement {
        parts,
        groups,
        _group_memory: memory,
        fit,
        count,
    })
}

enum Wake {
    Mesh,
    DeviceFailed,
}

struct Screen<'a> {
    events: EventLoopProxy<Wake>,
    opening: Option<(String, Opening<'a, Placement<'a>>)>,
    save: Option<Save>,
    import: Option<import::Import<'a, Placement<'a>>>,
    window: Arc<Window>,
    title: String,
    deferred: bool,
    native: surface::Native<'a>,
    bitmap: Bitmap,
    compare: Option<(Bitmap, Reservation<'a>)>,
    _atlas: Reservation<'a>,
    pointer: [f64; 2],
    app: App,
    assets: Vec<Placement<'a>>,
    model: Option<rom::Model<'a>>,
    image_usage: w::TextureUsages,
    blit: Blit,
    shift: bool,
}

impl<'a> Screen<'a> {
    fn open(
        events: &ActiveEventLoop,
        wake: EventLoopProxy<Wake>,
        budgets: &'a Budgets,
    ) -> Result<Self> {
        let window = Arc::new(
            events.create_window(
                Window::default_attributes()
                    .with_title("Nethercore AX DevKit")
                    .with_inner_size(PhysicalSize::new(1152, 768))
                    .with_min_inner_size(PhysicalSize::new(560, 540)),
            )?,
        );
        let (instance, surface) = surface::create(events, window.clone(), false)?;
        let errors = wake.clone();
        let (adapter, device, queue) =
            surface::device(&instance, Some(&surface), false, move || {
                let _ = errors.send_event(Wake::DeviceFailed);
            })?;
        let display = Display::unconfigured(
            &adapter,
            device,
            queue,
            surface,
            window.inner_size().into(),
            false,
        )?;
        let atlas = budgets
            .reserve(Pool::PlannedGraphics, canvas::TEXTURE_BYTES)
            .map_err(|_| "atlas memory")?;
        let upload = surface::Staging::for_bitmap(&display.device, &display.queue, budgets, [])
            .map_err(|_| "upload memory")?;
        let bitmap = upload.install_bitmap(display.format(), [])?;
        window.request_redraw();
        let blit = Blit::new(&display.device, display.format(), true);
        let mut screen = Self {
            events: wake,
            opening: None,
            import: None,
            save: None,
            window,
            title: "Nethercore AX DevKit".into(),
            deferred: false,
            native: surface::Native::new(display),
            bitmap,
            compare: None,
            _atlas: atlas,
            pointer: [-1.; 2],
            app: App::start(None)?,
            assets: Vec::new(),
            model: None,
            image_usage: adapter
                .get_texture_format_features(w::TextureFormat::Rgba8Unorm)
                .allowed_usages,
            blit,
            shift: false,
        };
        if Path::new("ax.toml").is_file() {
            screen.load(Path::new("."), budgets)?;
        }
        Ok(screen)
    }

    fn rom_drop(path: &Path) -> bool {
        path.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("axrom"))
            && !path.is_dir()
    }

    fn preview(&mut self, path: Option<&Path>, budgets: &'a Budgets) -> Result<()> {
        self.model = None;
        let d = &self.native.display;
        self.model = self.app.preview(path, |m| {
            rom::Model::load(&d.device, &d.queue, self.image_usage, budgets, m)
        })?;
        Ok(())
    }

    fn load(&mut self, path: &Path, budgets: &'a Budgets) -> Result<()> {
        if self.opening.is_some() || self.save.is_some() || self.import.is_some() {
            self.app
                .state
                .set("message", "Finish or cancel the current operation first.")?;
            self.window.request_redraw();
            return Ok(());
        }
        if Self::rom_drop(path) {
            let s = self.app.state.clone();
            if self.app.busy()
                || s.get::<bool>("typing")?
                || s.get::<Option<String>>("panel")?.as_deref() == Some("export")
            {
                s.set("message", "Finish or cancel the current operation first.")?;
            } else {
                self.app.tests = Default::default();
                self.preview(Some(path), budgets)?;
            }
            self.window.request_redraw();
            return Ok(());
        }
        let open = || -> Result<_> {
            if self.app.busy() {
                return Err("Stop the current run before opening another project".into());
            }
            if self.app.state.get::<bool>("dirty")? || self.app.state.get::<bool>("typing")? {
                return Err("Save changes before opening another project".into());
            }
            let root = if path.file_name().is_some_and(|n| n == "ax.toml") && !path.is_dir() {
                path.parent().ok_or("Invalid project folder")?
            } else {
                path
            };
            let events = self.events.clone();
            Opening::start(root, SOURCES, 2 << 20, move || {
                let _ = events.send_event(Wake::Mesh);
            })
            .map_err(|e| e.detail.into())
        };
        match open() {
            Ok(job) => {
                self.app.state.set("capture", mlua::Nil)?;
                self.app.state.set("opening", true)?;
                self.opening = Some((format!("Nethercore AX DevKit — {}", path.display()), job));
            }
            Err(e) => {
                self.app.state.set("message", e.to_string())?;
            }
        }
        self.window.request_redraw();
        Ok(())
    }

    fn poll_work(&mut self, budgets: &'a Budgets, admission: &Budgets) -> Result<()> {
        let d = &self.native.display;
        let (device, queue, usage) = (d.device.clone(), d.queue.clone(), self.image_usage);
        let place = async move |mesh: ax_core::cartridge::MeshAsset<'_>| {
            place_model(
                &device,
                &queue,
                usage,
                budgets,
                &mesh,
                ax_graphics::Skinning::BindPose,
                true,
            )
            .await
        };
        if let Some((title, job)) = &mut self.opening {
            match App::opened(job, place) {
                Ok(None) => return Ok(()),
                Ok(Some((app, assets))) => {
                    // A pinned byte count can follow a dropped comparison copy.
                    app.state
                        .set("sizePin", self.app.state.get::<Option<usize>>("sizePin")?)?;
                    (self.app, self.assets) = (app, assets);
                    self.model = None;
                    self.compare = None;
                    self.title = std::mem::take(title);
                    self.window.set_title(&self.title);
                }
                Err(e) => {
                    self.app.state.set("opening", mlua::Nil)?;
                    self.app.state.set("capture", mlua::Nil)?;
                    self.app.state.set("message", e.to_string())?;
                }
            }
            self.opening = None;
            self.window.request_redraw();
            return Ok(());
        }
        let changed = self
            .app
            .poll_import(&mut self.import, &mut self.assets, admission, place)?;
        match self.app.poll_save(&mut self.save) {
            Ok(done) if done || changed => self.window.request_redraw(),
            Ok(_) => (),
            Err(_) => {
                self.restart_editor()?;
                self.window.request_redraw();
                return Ok(());
            }
        }
        if self.app.poll()? {
            self.compare = None;
            self.window.request_redraw();
        }
        Ok(())
    }

    // A deferred edit refreshes the same Luau document as an immediate one.
    // Recover from a stopped callback in either place without replaying it.
    fn restart_editor(&mut self) -> Result<()> {
        self.opening.take();
        self.import.take();
        self.save.take();
        self.app.restart()?;
        self.model = None;
        self.deferred = true;
        self.window
            .set_title("Nethercore AX DevKit — Editor restarted. Resize to continue.");
        Ok(())
    }

    // Cursor position feeds the next click. Only the scene drag consumes motion.
    fn pointer_move(app: &App, pointer: &mut [f64; 2], position: [f64; 2]) -> Result<bool> {
        *pointer = position;
        let capture = app.state.raw_get::<mlua::Value>("capture")?;
        Ok(matches!(capture, mlua::Value::String(id) if id == "drag"))
    }

    fn event(
        &mut self,
        events: &ActiveEventLoop,
        event: WindowEvent,
        budgets: &'a Budgets,
        imports: &'a Budgets,
    ) -> Result<()> {
        let mut text = String::new();
        let kind = match event {
            WindowEvent::Destroyed => {
                events.exit();
                return Ok(());
            }
            WindowEvent::CloseRequested => "close",
            WindowEvent::DroppedFile(path) => return self.load(&path, budgets),
            WindowEvent::ModifiersChanged(m) => {
                self.shift = m.state().shift_key();
                return Ok(());
            }
            WindowEvent::Resized(_) => {
                self.native.reconfigure = true;
                "resize"
            }
            WindowEvent::Focused(false) => {
                self.shift = false;
                self.pointer = [-1.; 2];
                "blur"
            }
            WindowEvent::KeyboardInput { .. } | WindowEvent::MouseInput { .. }
                if !self.window.has_focus() =>
            {
                return Ok(());
            }
            WindowEvent::Focused(true)
            | WindowEvent::Occluded(false)
            | WindowEvent::ScaleFactorChanged { .. } => "focus",
            WindowEvent::CursorMoved { position, .. } => {
                if !Self::pointer_move(&self.app, &mut self.pointer, position.into())? {
                    return Ok(());
                }
                "move"
            }
            WindowEvent::MouseInput {
                button: MouseButton::Left,
                state,
                ..
            } => {
                if state.is_pressed() {
                    "down"
                } else {
                    "up"
                }
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } if event.state == ElementState::Pressed && !event.repeat => match event.logical_key {
                Key::Named(NamedKey::Enter) => "Enter",
                Key::Named(NamedKey::ArrowDown) => "Down",
                Key::Named(NamedKey::ArrowUp) => "Up",
                Key::Named(NamedKey::Tab) => {
                    if self.shift {
                        "Back"
                    } else {
                        "Tab"
                    }
                }
                Key::Named(NamedKey::Escape) => "Escape",
                Key::Named(NamedKey::Backspace) => "Backspace",
                _ => {
                    let Some(s) = event.text else { return Ok(()) };
                    text = s.to_string();
                    "text"
                }
            },
            WindowEvent::RedrawRequested => "paint",
            _ => return Ok(()),
        };
        let size @ [width, height]: [u32; 2] = self.window.inner_size().into();
        if size.contains(&0) && !matches!(kind, "close" | "blur") {
            return Ok(());
        }
        // Do not activate controls against the last, differently sized image.
        if self.deferred && !matches!(kind, "paint" | "resize" | "blur" | "close") {
            return Ok(());
        }
        let (quads, _quad_charge) = match self.app.deliver(kind, &text, self.pointer, size, budgets)
        {
            Ok(output) => output,
            Err(_) => {
                self.restart_editor()?;
                if kind != "paint" {
                    self.window.request_redraw();
                }
                return Ok(());
            }
        };
        if kind == "close" && self.app.state.get::<bool>("close")? {
            events.exit();
            return Ok(());
        }
        if kind != "paint" {
            if !self.app.state.get::<bool>("romName")? {
                self.model = None;
                self.app.rom = None;
            }
            match self.app.state.get::<Option<String>>("request")?.as_deref() {
                Some("cancelOpen") => {
                    self.app.state.set("request", mlua::Nil)?;
                    if let Some((_, job)) = &mut self.opening {
                        job.cancel();
                    }
                }
                Some("save" | "checkEdit" | "cancelSave") => {
                    self.app.request_save(&mut self.save)?
                }
                Some("romMesh") => self.preview(None, budgets)?,
                Some("refresh" | "cancelImport" | "export" | "replace" | "cancelExport") => {
                    self.app.request_import(
                        &mut self.import,
                        imports,
                        &std::env::current_exe()?,
                        Path::new("."),
                    )?
                }
                _ => match self.app.serve(Path::new(".")) {
                    Ok(Some(path)) => return self.load(&path, budgets),
                    Ok(None) => (),
                    Err(e) => self.app.state.set("message", e.to_string())?,
                },
            }
            self.window.request_redraw();
            return Ok(());
        }
        if size.contains(&0) || self.window.is_minimized() == Some(true) {
            return Ok(());
        }
        let mut defer = || {
            self.deferred = true;
            self.window
                .set_title("Nethercore AX DevKit — Window too large. Resize to continue.")
        };
        if width.max(height) > self.native.display.device.limits().max_texture_dimension_2d {
            defer();
            return Ok(());
        }
        let picture = self
            .app
            .tests
            .comparison
            .as_ref()
            .zip(self.app.state.get::<Option<[i32; 4]>>("frameBox")?);
        let extra = picture.map_or(0, |(image, _)| image.quad_count());
        let canvas = Canvas::new([0, 0, width, height], None);
        let texels = canvas.texels(&quads)
            + picture.map_or(0, |(image, _)| Frame::texel_capacity(image.sprite(), size));
        let count = quads.len() + extra;
        let Ok((mut ui, _plan)) =
            surface::hud_frame(&self.native.display.device, budgets, count, texels)
        else {
            defer();
            return Ok(());
        };
        ui.view(size, canvas, &quads);
        if let Some((image, rect)) = picture {
            if self.compare.is_none() {
                let display = &self.native.display;
                let atlases = image.atlases();
                let bytes = atlases.clone().map(|a| a.pixels.len()).sum::<usize>();
                let (Ok(memory), Ok(staging)) = (
                    budgets.reserve(Pool::PlannedGraphics, bytes + canvas::TEXTURE_BYTES),
                    surface::Staging::for_bitmap(
                        &display.device,
                        &display.queue,
                        budgets,
                        atlases.clone(),
                    ),
                ) else {
                    self.app.state.set("comparing", false)?;
                    self.app.state.set(
                        "message",
                        "Frame too large to display. See the test folder.",
                    )?;
                    self.window.request_redraw();
                    return Ok(());
                };
                self.compare = Some((staging.install_bitmap(display.format(), atlases)?, memory));
            }
            image.draw(&mut ui, size, rect);
        } else if self.opening.is_none() {
            self.compare = None;
        }
        let bytes = ui.planned_bytes();
        let (Ok(_gpu), Ok(_upload)) = (
            budgets.reserve(Pool::PlannedGraphics, bytes),
            budgets.reserve(Pool::Temporary, bytes),
        ) else {
            defer();
            return Ok(());
        };
        let Some(frame) = self.native.acquire(&self.window, size, budgets)? else {
            return Ok(());
        };
        let Ok(ui) = surface::hud_upload(&self.native.display.device, &ui) else {
            defer();
            return Ok(());
        };
        let display = &self.native.display;
        let view = frame.texture.create_view(&Default::default());
        let mut encoder = display.device.create_command_encoder(&Default::default());

        drop(encoder.begin_render_pass(&w::RenderPassDescriptor {
            color_attachments: &[Some(attachment(
                &view,
                w::Color {
                    r: 0.006,
                    g: 0.012,
                    b: 0.023,
                    a: 1.,
                },
            ))],
            ..Default::default()
        }));
        let show_scene = (self.model.is_some() || !self.assets.is_empty())
            && self.app.state.get::<bool>("view")?;
        let scene_charge = if show_scene {
            self.app.viewport(
                &display.device,
                &mut encoder,
                &view,
                (&self.blit, &self.assets, self.model.as_ref()),
                size,
                budgets,
            )?
        } else {
            None
        };
        if show_scene
            && scene_charge.is_none()
            && self.model.is_some()
            && self.app.play.is_none()
            && self.app.state.get::<bool>("showMesh")?
        {
            self.app.state.set("showMesh", false)?;
            self.app.state.set(
                "message",
                "Preview unavailable at this size. Resize and try again.",
            )?;
            self.window.request_redraw();
        }
        self.compare
            .as_ref()
            .map_or(&self.bitmap, |pair| &pair.0)
            .draw(&display.device, &mut encoder, &view, &ui);
        display.queue.submit([encoder.finish()]);
        self.window.pre_present_notify();
        display.queue.present(frame);
        surface::drain(&display.device)?;
        if self.deferred {
            self.deferred = false;
            self.window.set_title(&self.title);
        }
        drop(scene_charge);
        Ok(())
    }
}

impl App {
    fn preview_target<T>(
        budgets: &Budgets,
        mut size: [u32; 2],
        buffers: usize,
        glass: bool,
        try_make: impl Fn([u32; 2]) -> Option<T>,
    ) -> Option<(T, [Reservation<'_>; 2])> {
        let draw = budgets
            .reserve(Pool::PlannedGraphics, MeshPass::VIEW_BYTES + buffers)
            .ok()?;
        while !size.contains(&0) {
            let pixels = size[0] as usize * size[1] as usize;
            let display = budgets
                .reserve(Pool::Display, pixels * Targets::bytes_per_pixel(glass))
                .ok()?;
            if let Some(target) = try_make(size) {
                return Some((target, [draw, display]));
            }
            size = size.map(|n| n / 2);
        }
        None
    }

    fn viewport<'a>(
        &self,
        device: &w::Device,
        encoder: &mut w::CommandEncoder,
        view: &w::TextureView,
        (blit, assets, model): (&Blit, &[Placement<'_>], Option<&rom::Model<'_>>),
        [width, height]: [u32; 2],
        budgets: &'a Budgets,
    ) -> Result<Option<[Reservation<'a>; 2]>> {
        let s = &self.state;
        let rect: [f32; 4] = s.get("view")?;
        let [x, y, w, h] = rect;
        if w > 0. && h > 0. && x + w <= width as f32 && y + h <= height as f32 {
            let asset = s.get::<bool>("assets")?;
            let overhead = model.is_none() && s.get::<bool>("high")? && !asset;
            let aspect = (h / w).max(1.);
            let zoom = s.get::<f32>("zoom")?;
            let angle = s.get(if model.is_some() { "orbit" } else { "angle" })?;
            let scale = if model.is_some() {
                1.15 * aspect
            } else if asset {
                zoom * aspect
            } else {
                zoom
            };
            let mut clip = camera(rect, angle, scale, overhead);
            let items = s.get::<Table>("draws")?;
            let lookup = |item: &Table| -> Result<usize> {
                let i = item
                    .get::<usize>(4)?
                    .checked_sub(1)
                    .ok_or("Invalid mesh index")?;
                if i >= assets.len() {
                    return Err("Missing project mesh".into());
                }
                Ok(i)
            };
            let mut count = model.map_or(0, |m| m.placement.count);
            for item in items.clone().sequence_values::<Table>() {
                count = count.saturating_add(assets[lookup(&item?)?].count);
            }
            let pose = if let Some(m) = model {
                let Some(fitted) = m.placement.fit.transform(clip) else {
                    return Ok(None);
                };
                clip = fitted;
                m.poses
                    .get(s.get::<usize>("pose")?)
                    .map(Vec::as_slice)
                    .unwrap_or_default()
            } else {
                &[][..]
            };
            let buffers = count
                .saturating_mul(size_of::<Draw>() + size_of::<Surface>())
                .saturating_add(size_of_val(pose));
            let staging = staging_bytes(count).saturating_add(size_of_val(pose));
            let Ok(_staging) = budgets.reserve(Pool::Temporary, staging) else {
                return Ok(None);
            };
            let mut draws = Vec::with_capacity(count);
            let mut factors = Vec::with_capacity(count);
            let mut indices = Vec::with_capacity(count);
            let assets = if let Some(model) = model {
                std::slice::from_ref(&model.placement)
            } else {
                assets
            };
            let layer = if model.is_some() {
                s.get::<u16>("layer")?
            } else {
                0
            };
            let mut layers = ViewLayers::default();
            let mut emit = |index: usize, base: Mat4, rgb: Option<u32>, selected: bool| {
                let placement = &assets[index];
                for group in &placement.groups {
                    let local = group
                        .joint
                        .and_then(|j| pose.get(j))
                        .map(Mat4::from_cols_array)
                        .unwrap_or_else(|| Mat4::from(Affine3A::from_cols_array(&group.world)));
                    let world = base * local;
                    let pose = if group.joint.is_some() { &[][..] } else { pose };
                    if !(clip * world).is_finite() {
                        continue;
                    }
                    for part in group.parts.clone() {
                        let uploaded = &placement.parts[part].0;
                        let mesh = &uploaded.mesh;
                        let origin = world.w_axis.truncate();
                        let (mut draw, surface) = if layer != 0 {
                            (
                                Draw::at(origin, Material::new([1.; 3], 0.8, 0.).unwrap()),
                                Surface {
                                    maps: [layer, 0, 0, 0],
                                    ..Default::default()
                                },
                            )
                        } else if model.is_some() {
                            let (material, mut factors) = mesh.material();
                            if mesh.imported.is_none() {
                                factors.flags = Surface::VERTEX_COLOR;
                            }
                            (Draw::at(origin, material), factors)
                        } else if let Some((mat, factors)) =
                            mesh.imported.filter(|_| asset || rgb.is_none())
                        {
                            (Draw::at(origin, mat), factors)
                        } else if let Some(rgb) = rgb {
                            (
                                Draw::at(origin, Material::new(Draw::rgb24(rgb), 0.8, 0.).unwrap()),
                                Surface::default(),
                            )
                        } else {
                            let color = if selected {
                                [1., 0.55, 0.08]
                            } else {
                                [0.15, 0.65, 0.9]
                            };
                            (Draw::unlit(origin, color), Surface::default())
                        };
                        let basis = Mat3::from_mat4(world);
                        uploaded
                            .footprint
                            .project(clip, origin, basis, pose, None)
                            .ok()?;
                        let order = uploaded.order(surface, clip, origin, basis, pose).ok()?;
                        layers.include(order);
                        indices.push((index, part, order));
                        draw.basis = basis.to_cols_array();
                        draws.push(draw);
                        factors.push(uploaded.draw_surface(surface));
                    }
                }
                Some(())
            };
            if model.is_some() {
                if emit(0, Mat4::IDENTITY, None, false).is_none() {
                    return Ok(None);
                }
            } else {
                for item in items.sequence_values::<Table>() {
                    let item = item?;
                    let index = lookup(&item)?;
                    let base = if asset {
                        let Some(world) = assets[index].fit.transform(Mat4::IDENTITY) else {
                            return Ok(None);
                        };
                        world
                    } else {
                        Mat4::from(Affine3A::from_cols_array(&item.get(1)?))
                    };
                    if emit(
                        index,
                        base,
                        item.get(3)?,
                        item.get::<Option<bool>>(2)?.unwrap_or_default(),
                    )
                    .is_none()
                    {
                        return Ok(None);
                    }
                }
            }
            if draws.is_empty() {
                return Ok(None);
            }
            let Ok(_layers) =
                budgets.reserve(Pool::Temporary, layers.queued * MeshPass::LAYER_BYTES)
            else {
                return Ok(None);
            };
            let glass = layers.transmitting != 0;
            let Some((target, charge)) =
                Self::preview_target(budgets, [w as u32, h as u32], buffers, glass, |size| {
                    surface::targets(device, size, false, glass).ok()
                })
            else {
                return Ok(None);
            };
            let mesh_view = MeshView {
                clip,
                eye: if overhead { Vec3::Y } else { Vec3::Z },
                lights: ax_graphics::Lights::daylight(if asset || model.is_some() {
                    // Keep the key light above the viewer as the asset turns.
                    Mat3::from_rotation_y(-angle)
                } else {
                    Mat3::IDENTITY
                }),
                lit: true,
            };
            let mut start = 0;
            MeshPass::forward(
                device,
                encoder,
                &target,
                mesh_view,
                layers,
                |pass| -> Result<()> {
                    for batch in indices.chunk_by(|&(a, i, a_order), &(b, j, b_order)| {
                        let left = &assets[a].parts[i].0;
                        let right = &assets[b].parts[j].0;
                        (pose.is_empty() || (!left.weighted && !right.weighted))
                            && a_order == b_order
                            && left.renderer == right.renderer
                            && left.mesh.same_bindings(&right.mesh)
                    }) {
                        let (id, part, order) = batch[0];
                        let part = &assets[id].parts[part].0;
                        let pose = if part.weighted { pose } else { &[][..] };
                        let end = start + batch.len();
                        pass.draw(
                            &part.renderer,
                            &part.mesh,
                            (&draws[start..end], pose, &factors[start..end]),
                            order,
                        );
                        start = end;
                    }
                    Ok(())
                },
            )?;
            let source = blit.source(device, &target.color);
            let mut color = attachment(view, w::Color::BLACK);
            color.ops.load = w::LoadOp::Load;
            let mut pass = encoder.begin_render_pass(&w::RenderPassDescriptor {
                color_attachments: &[Some(color)],
                ..Default::default()
            });
            blit.draw(&mut pass, &source, rect);
            return Ok(Some(charge));
        }
        Ok(None)
    }
}

struct Host<'a> {
    budgets: &'a Budgets,
    admission: Budgets,
    imports: &'a Budgets,
    wake: EventLoopProxy<Wake>,
    screen: Option<Screen<'a>>,
    result: Result<()>,
}

impl ApplicationHandler<Wake> for Host<'_> {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.screen.is_none() && !events.exiting() {
            match Screen::open(events, self.wake.clone(), self.budgets) {
                Ok(screen) => self.screen = Some(screen),
                Err(e) => {
                    self.result = Err(e);
                    events.exit()
                }
            }
        }
    }
    fn user_event(&mut self, events: &ActiveEventLoop, event: Wake) {
        // Mesh notifications wake about_to_wait, which owns all job commits.
        if matches!(event, Wake::DeviceFailed) && !events.exiting() {
            self.result = Err("graphics device failed".into());
            events.exit()
        }
    }
    fn window_event(&mut self, events: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if let Some(screen) = &mut self.screen
            && !events.exiting()
            && screen.window.id() == id
            && let Err(e) = screen.event(events, event, self.budgets, self.imports)
        {
            self.result = Err(e);
            events.exit();
        }
    }
    fn exiting(&mut self, _: &ActiveEventLoop) {
        self.screen.take();
    }

    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        use winit::event_loop::ControlFlow;
        if let Some(screen) = &mut self.screen
            && (screen.app.busy()
                || screen.import.is_some()
                || screen.save.is_some()
                || screen.opening.is_some())
            && !events.exiting()
        {
            if let Err(error) = screen.poll_work(self.budgets, &self.admission) {
                self.result = Err(error);
                events.exit();
                return;
            }
            // The next turn can continue the upload or place another model.
            // Polling a child or a source check still sleeps between checks.
            if screen
                .import
                .as_ref()
                .is_some_and(import::Import::uploading)
                || screen
                    .opening
                    .as_ref()
                    .is_some_and(|(_, job)| job.uploading())
            {
                events.set_control_flow(ControlFlow::Poll);
            } else {
                let delay = if screen.save.is_some()
                    || screen.opening.is_some()
                    || screen
                        .import
                        .as_ref()
                        .is_some_and(import::Import::finalizing)
                {
                    8
                } else {
                    50
                };
                events.set_control_flow(ControlFlow::wait_duration(
                    std::time::Duration::from_millis(delay),
                ));
            }
        } else {
            events.set_control_flow(ControlFlow::Wait);
        }
    }
}

pub fn run() -> Result<()> {
    let events = EventLoop::<Wake>::with_user_event().build()?;
    let budgets = Budgets::new(32 << 20);
    let mut host = Host {
        budgets: &budgets,
        admission: Budgets::new(32 << 20),
        imports: &Budgets::new(import::JOB),
        wake: events.create_proxy(),
        screen: None,
        result: Ok(()),
    };
    events.run_app(&mut host)?;
    host.result
}

#[test]
fn resize_activate_restart() -> Result<()> {
    for draws in [0, 1, 8] {
        let app = App::start(None)?;
        let send = |event| app.dispatch(event, "", [620., 20.], [720, 600]);
        app.dispatch("resize", "", [0.; 2], [1152, 768])?;
        send("resize")?;
        let initial = send("paint")?;
        for event in ["down", "blur", "up"] {
            send(event)?;
        }
        assert_eq!(initial, send("paint")?);
        assert_eq!(app.state.get::<u32>("activations")?, 0);
        send("down")?;
        for _ in 0..draws {
            send("paint")?;
        }
        send("up")?;
        let changed = send("paint")?;
        assert_ne!(initial, changed);
        for _ in 0..draws {
            assert_eq!(changed, send("paint")?);
        }
        assert_eq!(app.state.get::<u32>("activations")?, 1);
        send("Enter")?;
        assert_eq!(app.state.get::<u32>("activations")?, 2);
        assert_eq!(initial, send("paint")?);
        send("down")?;
        send("close")?;
        assert!(app.state.get::<bool>("close")?);
        drop(app);
        let fresh = App::start(None)?;
        fresh.dispatch("up", "", [620., 20.], [720, 600])?;
        assert_eq!(
            initial,
            fresh.dispatch("paint", "", [620., 20.], [720, 600])?
        );
    }
    Ok(())
}
