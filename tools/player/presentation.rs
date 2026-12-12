//! The Player's mesh sink. The VM has already returned value-only recordings;
//! neither the window nor a readback owns a tick, a callback or a guest handle.
use super::{Budgets, Failure, Result, Value, View, files, json};
use ax_bench::cartridge::{
    StaticMesh,
    budget::{Pool, Reservation},
};
use ax_graphics::{
    Blit, DEPTH, Draw, HDR, Lighting, Material, Mesh, MeshRenderer, Targets, attachment,
    display::Display, texture,
};
use glam::{Mat4, Vec3, camera::rh::proj::directx::orthographic};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use wgpu::{self as w, TextureUsages as U};
use winit::{
    application::ApplicationHandler,
    dpi::PhysicalSize,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    window::{Window, WindowId},
};

pub type Recording = (i32, Vec<View>);
const SIZES: [[u32; 2]; 2] = [[640, 256], [768, 320]];
const WAIT: Duration = Duration::from_secs(5);

fn unsupported(reason: &'static str) -> Failure {
    Failure::new(6, "unsupported", reason, "graphics").phase("presentation")
}
fn fault(reason: &'static str) -> Failure {
    Failure::host(reason, "graphics").phase("presentation")
}

pub fn usage(b: &Budgets) -> Value {
    let pool = |p| {
        let u = b.usage(p);
        json!({"live":u.live,"peak":u.peak})
    };
    json!({"resident":pool(Pool::Resident), "temporary":pool(Pool::Temporary), "planned_graphics":pool(Pool::PlannedGraphics)})
}

fn formats(output: w::TextureFormat, uses: impl Fn(w::TextureFormat) -> U) -> Result<()> {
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

// The borrow keeps the ROM's existing planned graphics and resident guards live.
struct Scene<'a> {
    asset: StaticMesh<'a>,
    budgets: &'a Budgets,
    device: w::Device,
    queue: w::Queue,
    failed: Arc<AtomicBool>,
    renderer: MeshRenderer,
    mesh: Mesh,
    upload: Option<Reservation<'a>>,
    blit: Blit,
    format: w::TextureFormat,
    report: Value,
    submissions: u64,
}

impl<'a> Scene<'a> {
    fn open(
        instance: &w::Instance,
        surface: Option<w::Surface<'static>>,
        asset: StaticMesh<'a>,
        budgets: &'a Budgets,
        check: bool,
    ) -> Result<(Self, Option<Display>)> {
        let adapter = pollster::block_on(instance.request_adapter(&w::RequestAdapterOptions {
            compatible_surface: surface.as_ref(),
            ..Default::default()
        }))
        .map_err(|_| unsupported("adapter"))?;
        let info = adapter.get_info();
        let timestamps =
            w::Features::TIMESTAMP_QUERY | w::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS;
        let mut request = w::DeviceDescriptor::default();
        if check && adapter.features().contains(timestamps) {
            request.required_features = timestamps;
        }
        let (device, queue) = pollster::block_on(adapter.request_device(&request))
            .map_err(|_| unsupported("device"))?;
        let failed = Arc::new(AtomicBool::new(false));
        let flag = failed.clone();
        device.on_uncaptured_error(Arc::new(move |_| flag.store(true, Ordering::Release)));
        let flag = failed.clone();
        device.set_device_lost_callback(move |_, _| flag.store(true, Ordering::Release));
        let display = surface
            .map(|s| {
                Display::from_device(&adapter, device.clone(), queue.clone(), s, SIZES[0], check)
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
        let bytes = asset.geometry();
        let upload = Some(
            budgets
                .reserve(Pool::Temporary, bytes.len())
                .map_err(|_| unsupported("mesh_staging"))?,
        );
        let (xyz, indices) = bytes.split_at(asset.positions().len() * 12);
        let begin = Instant::now();
        let (renderer, mesh) = MeshRenderer::positions(&device, xyz, indices);
        let blit = Blit::new(&device, format, true);
        let report = json!({"adapter": info.name, "backend":format!("{:?}",info.backend), "driver":info.driver, "driver_info":info.driver_info,
            "format":format!("{format:?}"), "depth":format!("{DEPTH:?}"), "hdr":format!("{HDR:?}"), "samples":1,
            "mesh_uploads":1, "mesh_bytes":bytes.len(), "upload_charges":usage(budgets), "setup_us":begin.elapsed().as_micros()});
        let scene = Self {
            asset,
            budgets,
            device,
            queue,
            failed,
            renderer,
            mesh,
            upload,
            blit,
            format,
            report,
            submissions: 0,
        };
        scene.drain()?;
        Ok((scene, display))
    }

    fn drain(&self) -> Result<()> {
        self.device
            .poll(w::PollType::Wait {
                submission_index: None,
                timeout: Some(WAIT),
            })
            .map_err(|_| fault("gpu_wait"))?;
        if self.failed.load(Ordering::Acquire) {
            return Err(fault("device_error"));
        }
        Ok(())
    }

    // Both sinks record exactly this sequence. Reuse the cleared scratch targets
    // across views, preserving only the previously blitted output rectangles.
    fn record_views(
        &self,
        encoder: &mut w::CommandEncoder,
        output: &w::TextureView,
        views: &[View],
        [span, height]: [u32; 2],
    ) -> Result<usize> {
        let device = &self.device;
        let target = Targets::new(device, [span, height]);
        let source = self.blit.source(device, &target.color);
        let aspect = span as f32 / height as f32;
        let eye = Vec3::Z * 4.;
        let clip = orthographic(-aspect, aspect, -1., 1., 0., 8.) * Mat4::from_translation(-eye);
        let mut indexed = 0;
        for (i, view) in views.iter().enumerate() {
            let mut draws = Vec::with_capacity(view.meshes.len());
            for &(xyz, rgb) in &view.meshes {
                let offset = Vec3::from(xyz);
                for bound in self.asset.bounds {
                    if !clip
                        .transform_point3(Vec3::from(bound) + offset)
                        .is_finite()
                    {
                        return Err(unsupported("transform_range"));
                    }
                }
                let color = [16, 8, 0].map(|shift| ((rgb >> shift) & 255u32) as f32 / 255.);
                let material = Material::new(color, 0.8, 0.).ok_or_else(|| fault("material"))?;
                draws.push(Draw::at(offset, material));
            }
            let light = Lighting {
                clip,
                eye,
                toward_light: Vec3::Z,
                lit: false,
            };
            indexed += self
                .renderer
                .render(device, encoder, &target, light, &self.mesh, &draws);
            let mut color = attachment(output, w::Color::BLACK);
            if i != 0 {
                color.ops.load = w::LoadOp::Load;
            }
            let mut pass = encoder.begin_render_pass(&w::RenderPassDescriptor {
                color_attachments: &[Some(color)],
                ..Default::default()
            });
            self.blit.draw(
                &mut pass,
                &source,
                [(i as u32 * span) as f32, 0., span as f32, height as f32],
            );
        }
        Ok(indexed)
    }

    fn frame(
        &mut self,
        (tick, views): &Recording,
        size: [u32; 2],
        surface: Option<(&Window, w::SurfaceTexture)>,
        proof: &mut Proof,
    ) -> Result<()> {
        let [width, height] = size;
        let count = views.len();
        if count == 0
            || width < count as u32
            || height == 0
            || width.max(height) > self.device.limits().max_texture_dimension_2d
        {
            return Err(unsupported("target_size"));
        }
        let span = width / count as u32;
        let pixels = span as usize * height as usize;
        let instances: usize = views.iter().map(|view| view.meshes.len()).sum();
        // Bound even adversarial overdraw (every triangle covers its entire view).
        let triangles = self.asset.indices().len() / 3;
        if triangles.saturating_mul(instances).saturating_mul(pixels) > 1 << 30 {
            return Err(unsupported("frame_work"));
        }
        let output = width as usize * height as usize * 4;
        let timed = proof.check
            && self
                .device
                .features()
                .contains(w::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS);
        let query_bytes = if timed { 16 } else { 0 };
        let staging = if proof.check { output + query_bytes } else { 0 };
        let dynamic = count * 96 + instances * size_of::<Draw>();
        let _graphics = self
            .budgets
            .reserve(
                Pool::PlannedGraphics,
                pixels * 12 + output + dynamic + query_bytes,
            )
            .map_err(|_| unsupported("frame_memory"))?;
        let _temp = self
            .budgets
            .reserve(Pool::Temporary, staging + 2 * dynamic)
            .map_err(|_| unsupported("frame_staging"))?;
        let device = &self.device;
        let owned;
        let image = if let Some((_, frame)) = &surface {
            &frame.texture
        } else {
            owned = texture(
                device,
                size,
                self.format,
                U::RENDER_ATTACHMENT | U::COPY_SRC,
            );
            &owned
        };
        let output_view = image.create_view(&Default::default());
        let mut encoder = device.create_command_encoder(&Default::default());
        let queries = timed.then(|| {
            let set = device.create_query_set(&w::QuerySetDescriptor {
                label: None,
                ty: w::QueryType::Timestamp,
                count: 2,
            });
            encoder.write_timestamp(&set, 0);
            set
        });
        let indexed = self.record_views(&mut encoder, &output_view, views, [span, height])?;
        let readback = proof.check.then(|| {
            // Both fixed check widths are multiples of the 256-byte row alignment.
            let buffer = device.create_buffer(&w::BufferDescriptor {
                label: None,
                size: staging as u64,
                usage: w::BufferUsages::COPY_DST | w::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            if let Some(set) = queries {
                encoder.write_timestamp(&set, 1);
                let resolve = device.create_buffer(&w::BufferDescriptor {
                    label: None,
                    size: 16,
                    usage: w::BufferUsages::QUERY_RESOLVE | w::BufferUsages::COPY_SRC,
                    mapped_at_creation: false,
                });
                encoder.resolve_query_set(&set, 0..2, &resolve, 0);
                encoder.copy_buffer_to_buffer(&resolve, 0, &buffer, output as u64, 16);
            }
            encoder.copy_texture_to_buffer(
                image.as_image_copy(),
                w::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: w::TexelCopyBufferLayout {
                        bytes_per_row: Some(width * 4),
                        ..Default::default()
                    },
                },
                image.size(),
            );
            buffer
        });
        let commands = encoder.finish();
        let begin = Instant::now();
        self.queue.submit([commands]);
        let submit_ns = begin.elapsed().as_nanos();
        self.submissions += 1;
        let presented = surface.is_some();
        if let Some((window, frame)) = surface {
            window.pre_present_notify();
            self.queue.present(frame);
        }
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        if let Some(buffer) = &readback {
            buffer.slice(..).map_async(w::MapMode::Read, move |s| {
                let _ = tx.send(s);
            });
        }
        self.drain()?;
        self.upload.take();
        let mut metrics = json!({"tick": tick, "size":size,"views":count,"instances":instances,"indexed_draws":indexed,"bind_groups":indexed+count,
            "submit_ns":submit_ns,"gpu_ns":null,"submission":self.submissions,"presented":presented,"frame_upload_bytes":dynamic,"charges":usage(self.budgets)});
        if let Some(buffer) = readback {
            rx.try_recv()
                .map_err(|_| fault("map_pending"))?
                .map_err(|_| fault("map_failed"))?;
            let data = buffer
                .slice(..)
                .get_mapped_range()
                .map_err(|_| fault("mapped_range"))?;
            let (pixels, times) = data.split_at(output);
            if timed {
                let start = u64::from_le_bytes(times[..8].try_into().unwrap());
                let end = u64::from_le_bytes(times[8..].try_into().unwrap());
                if end > start {
                    metrics["gpu_ns"] = json!(
                        ((end - start) as f64 * f64::from(self.queue.get_timestamp_period()))
                            .round() as u64
                    );
                }
            }
            let name = format!("frame-{}.raw", self.submissions);
            files::publish_bytes(proof.dir, &name, pixels).map_err(|_| fault("frame_write"))?;
            proof.artifacts.push(json!({"role":"mesh_check","path":name,"bytes":pixels.len(),"sha256":files::hash(pixels),"complete":true,"frame":metrics}));
            drop(data);
            buffer.unmap();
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

pub fn show(
    mode: &str,
    asset: StaticMesh,
    budgets: &Budgets,
    frames: &[Recording],
    dir: &Path,
    artifacts: &mut Vec<Value>,
) -> Result<Value> {
    let mut proof = Proof {
        check: mode != "window",
        dir,
        artifacts,
    };
    if mode == "check-texture" {
        let instance = w::Instance::new(w::InstanceDescriptor::new_without_display_handle());
        let (mut scene, _) = Scene::open(&instance, None, asset, budgets, true)?;
        for size in SIZES {
            for frame in frames {
                scene.frame(frame, size, None, &mut proof)?;
            }
        }
        return Ok(scene.report);
    }
    let events = EventLoop::new().map_err(|_| unsupported("event_loop"))?;
    let mut host = Host {
        asset: Some(asset),
        budgets,
        frames,
        proof,
        active: None,
        failure: None,
        resized: false,
        deadline: Instant::now() + Duration::from_secs(20),
    };
    events.run_app(&mut host).map_err(|_| fault("event_loop"))?;
    if let Some(e) = host.failure {
        return Err(e);
    }
    let (_, _, scene) = host.active.ok_or_else(|| fault("no_window"))?;
    scene.drain()?;
    if scene.submissions == 0
        || host.proof.check && scene.submissions != (SIZES.len() * frames.len()) as u64
    {
        return Err(fault("incomplete_presentation"));
    }
    let mut report = scene.report;
    report["resize_ack"] = json!(host.resized);
    Ok(report)
}

struct Host<'a> {
    asset: Option<StaticMesh<'a>>,
    budgets: &'a Budgets,
    frames: &'a [Recording],
    proof: Proof<'a>,
    active: Option<(Arc<Window>, Display, Scene<'a>)>,
    failure: Option<Failure>,
    resized: bool,
    deadline: Instant,
}

impl Host<'_> {
    fn start(&mut self, events: &ActiveEventLoop) -> Result<()> {
        let Some(asset) = self.asset.take() else {
            return Ok(());
        };
        let attrs = Window::default_attributes()
            .with_title("AX Player")
            .with_inner_size(PhysicalSize::<u32>::from(SIZES[0]));
        let window = Arc::new(
            events
                .create_window(attrs)
                .map_err(|_| unsupported("window"))?,
        );
        let instance = w::Instance::new(w::InstanceDescriptor::new_with_display_handle(Box::new(
            events.owned_display_handle(),
        )));
        let surface = instance
            .create_surface(window.clone())
            .map_err(|_| unsupported("surface"))?;
        let (scene, display) = Scene::open(
            &instance,
            Some(surface),
            asset,
            self.budgets,
            self.proof.check,
        )?;
        window.request_redraw();
        self.active = Some((window, display.ok_or_else(|| fault("surface"))?, scene));
        Ok(())
    }

    fn event(&mut self, events: &ActiveEventLoop, event: WindowEvent) -> Result<()> {
        let Some((window, display, scene)) = &mut self.active else {
            return Ok(());
        };
        let size: [u32; 2] = window.inner_size().into();
        let [width, height] = size;
        let drawable = width >= self.frames[0].1.len() as u32 && height != 0;
        if width.max(height) > scene.device.limits().max_texture_dimension_2d {
            return Err(unsupported("surface_size"));
        }
        match event {
            WindowEvent::CloseRequested => events.exit(),
            WindowEvent::Resized(s) if drawable => {
                display.resize(width, height);
                if scene.submissions == self.frames.len() as u64
                    && size == SIZES[1]
                    && s == PhysicalSize::from(size)
                {
                    self.resized = true;
                }
                window.request_redraw();
            }
            WindowEvent::Occluded(false) => window.request_redraw(),
            WindowEvent::RedrawRequested if drawable => {
                let n = scene.submissions as usize;
                let len = self.frames.len();
                if self.proof.check
                    && (n >= 2 * len || size != SIZES[n / len] || n >= len && !self.resized)
                {
                    return Ok(());
                }
                use w::CurrentSurfaceTexture as S;
                let (frame, suboptimal) = match display.surface.get_current_texture() {
                    S::Success(t) => (t, false),
                    S::Suboptimal(t) => (t, true),
                    S::Timeout => {
                        window.request_redraw();
                        return Ok(());
                    }
                    S::Outdated => {
                        display.resize(width, height);
                        window.request_redraw();
                        return Ok(());
                    }
                    S::Occluded => return Ok(()),
                    S::Lost => return Err(fault("surface_lost")),
                    S::Validation => return Err(fault("surface_validation")),
                };
                if frame.texture.width() != width || frame.texture.height() != height {
                    drop(frame);
                    display.resize(width, height);
                    window.request_redraw();
                    return Ok(());
                }
                scene.frame(
                    &self.frames[n % len],
                    size,
                    Some((window, frame)),
                    &mut self.proof,
                )?;
                if suboptimal {
                    display.resize(width, height);
                }
                if self.proof.check {
                    if n + 1 == 2 * len {
                        events.exit();
                    } else if n + 1 == len {
                        let _ = window.request_inner_size(PhysicalSize::<u32>::from(SIZES[1]));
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
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if let Err(e) = self.start(events) {
            self.failure = Some(e);
            events.exit();
        }
    }
    fn window_event(&mut self, events: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        if self.failure.is_none()
            && let Err(e) = self.event(events, event)
        {
            self.failure = Some(e);
            events.exit();
        }
    }
    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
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
#[ignore = "requires a Vulkan or DX12 adapter"]
fn retained_installation() {
    use super::{CartridgeSlot, Delivery, Game, ax_compile_worker};
    use Pool::{PlannedGraphics, Resident, Temporary};
    use ax_bench::{cartridge::export, game::Context};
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
    let root = std::env::temp_dir().join(format!("ax-retained-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let mut hashes = vec![];
    for pass in ["installed", "reloaded"] {
        slot.read_rom(build.bytes(), Some(&context)).unwrap();
        let rom = slot.installed().unwrap();
        let mut game = Game::from_rom(rom, &context, Delivery::OfflineReplay).unwrap();
        let recording = (-1, game.draw(&[Some(1), Some(2)]).unwrap());
        let (mut scene, _) = Scene::open(&instance, None, rom.mesh().unwrap(), &b, true).unwrap();
        let dir = root.join(pass);
        std::fs::create_dir(&dir).unwrap();
        let mut artifacts = vec![];
        let mut proof = Proof {
            check: true,
            dir: &dir,
            artifacts: &mut artifacts,
        };
        scene.frame(&recording, SIZES[0], None, &mut proof).unwrap();
        if pass == "installed" {
            // The old ROM cannot be unloaded while its GPU scene borrows it.
            // Stage the replacement privately under the very same host ledger.
            let resident = b.usage(Resident).live;
            let mut candidate = CartridgeSlot::new(&b);
            candidate.read_rom(build.bytes(), Some(&context)).unwrap();
            assert_eq!(b.usage(PlannedGraphics).live, 216);
            let pressure = b.reserve(Temporary, (32 << 20) - 107).unwrap();
            let replacement = candidate.installed().unwrap().mesh().unwrap();
            assert!(
                matches!(Scene::open(&instance,None,replacement,&b,true),Err(e) if e.reason=="mesh_staging")
            );
            drop(pressure);
            candidate.unload();
            assert_eq!(b.usage(Resident).live, resident);
            assert_eq!(b.usage(PlannedGraphics).live, 108);
            assert_eq!(b.usage(Temporary).live, 0);
            let pressure = b.reserve(PlannedGraphics, (128 << 20) - 108).unwrap();
            assert_eq!(
                scene
                    .frame(&recording, SIZES[0], None, &mut proof)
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
            scene.frame(&recording, SIZES[0], None, &mut proof).unwrap();
        }
        hashes.extend(artifacts.into_iter().map(|a| a["sha256"].clone()));
        drop(scene);
        drop(game);
        slot.unload();
        for pool in [Resident, Temporary, PlannedGraphics] {
            assert_eq!(b.usage(pool).live, 0);
        }
        println!("{pass}: {}", usage(&b));
    }
    assert_eq!(hashes.len(), 3);
    assert!(hashes.iter().all(|hash| hash == &hashes[0]));
    println!(
        "before rejection / after rejection / fresh load: {}",
        hashes[0]
    );
    std::fs::remove_dir_all(root).unwrap();
}
