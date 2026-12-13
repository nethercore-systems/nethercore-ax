//! The Player's mesh and bitmap sink. The VM has already returned value-only recordings;
//! neither the window nor a readback owns a tick, a callback or a guest handle.
use super::{Budgets, Failure, Result, Value, View, files, json};
#[cfg(test)]
mod bitmap;
#[cfg(test)]
mod pose;
use ax_bench::cartridge::{
    StaticMesh,
    budget::{Pool, Reservation},
};
use ax_graphics::{
    Blit, DEPTH, Draw, HDR, Lighting, Material, Mesh, MeshRenderer, Surface, Targets, attachment,
    canvas::{self, Bitmap, Canvas},
    display::Display,
    texture,
};
use glam::{Mat4, Vec3, camera::rh::proj::directx::orthographic};
use std::{
    path::Path,
    sync::{
        Arc, Weak,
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

// One owner per installation. Neither a pending recording nor a device
// callback can keep it alive or address the next device in the same slot.
#[derive(Default)]
pub struct Generation(Arc<AtomicBool>);

pub struct Recording {
    tick: i32,
    predicted: bool,
    views: Vec<View>,
    owner: Weak<AtomicBool>,
}

impl Recording {
    pub(super) fn standard_draws(&self) -> usize {
        self.views
            .iter()
            .flat_map(|v| &v.meshes)
            .filter(|m| m.standard.is_some())
            .count()
    }
}

impl Generation {
    pub fn record(&self, tick: i32, views: Vec<View>) -> Recording {
        Recording {
            tick,
            predicted: false,
            views,
            owner: Arc::downgrade(&self.0),
        }
    }

    fn failure_callback(&self) -> impl Fn() + Send + Sync + 'static {
        let owner = Arc::downgrade(&self.0);
        move || {
            if let Some(flag) = owner.upgrade() {
                flag.store(true, Ordering::Release);
            }
        }
    }
}
const SIZES: [[u32; 2]; 2] = [[640, 256], [768, 320]];
const WAIT: Duration = Duration::from_secs(5);

fn has_overrides(view: &View) -> bool {
    view.meshes.iter().any(|m| m.surface != Surface::default())
}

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

// A configured surface outlives a redraw. Drop the display before its charge.
struct Native<'a> {
    display: Display,
    output: Option<([u32; 2], Reservation<'a>)>,
    reconfigure: bool,
    #[cfg(all(test, windows))]
    acquisitions: usize,
}

impl<'a> Native<'a> {
    fn acquire(
        &mut self,
        window: &Window,
        size: [u32; 2],
        replacement: Option<Reservation<'a>>,
    ) -> Result<Option<w::SurfaceTexture>> {
        use w::CurrentSurfaceTexture as S;
        if replacement.is_some() || self.reconfigure {
            self.display.resize(size[0], size[1]);
            if let Some(charge) = replacement {
                self.output = Some((size, charge));
            }
            self.reconfigure = false;
        }
        #[cfg(all(test, windows))]
        {
            self.acquisitions += 1;
        }
        let frame = match self.display.surface.get_current_texture() {
            S::Success(t) => t,
            S::Suboptimal(t) => {
                self.reconfigure = true;
                t
            }
            status @ (S::Timeout | S::Outdated) => {
                self.reconfigure = matches!(status, S::Outdated);
                window.request_redraw();
                return Ok(None);
            }
            S::Occluded => return Ok(None),
            S::Lost => return Err(fault("surface_lost")),
            S::Validation => return Err(fault("surface_validation")),
        };
        if [frame.texture.width(), frame.texture.height()] != size {
            self.reconfigure = true;
            window.request_redraw();
            return Ok(None);
        }
        Ok(Some(frame))
    }
}

// The borrow keeps the ROM's existing planned graphics and resident guards live.
pub(super) struct Scene<'a> {
    generation: Generation,
    asset: StaticMesh<'a>,
    budgets: &'a Budgets,
    device: w::Device,
    queue: w::Queue,
    renderer: MeshRenderer,
    mesh: Mesh,
    bitmap: Option<(Bitmap, Reservation<'a>, Reservation<'a>)>,
    upload: Option<Reservation<'a>>,
    blit: Blit,
    format: w::TextureFormat,
    hdr_copy: bool,
    report: Value,
    submissions: u64,
    #[cfg(test)]
    capture_work: [usize; 2], // readback layouts, completion channels
    origin: Instant,
}

impl<'a> Scene<'a> {
    pub(super) fn offscreen(
        asset: StaticMesh<'a>,
        budgets: &'a Budgets,
        generation: Generation,
    ) -> Result<Self> {
        let mut desc = w::InstanceDescriptor::new_without_display_handle();
        desc.backends = desc.backends.with_env();
        let instance = w::Instance::new(desc);
        Self::open(&instance, None, asset, budgets, true, generation).map(|(scene, _)| scene)
    }

    // Consume the sample synchronously. Only the diagnostic rectangle projection
    // survives the drain, never a queue of replayable predicted commands.
    pub(super) fn check_view(
        &mut self,
        tick: i32,
        predicted: bool,
        view: View,
        dir: &Path,
        artifacts: &mut Vec<Value>,
    ) -> Result<Vec<[i32; 5]>> {
        let mut frame = self.generation.record(tick, vec![view]);
        frame.predicted = predicted;
        self.frame(
            &frame,
            SIZES[0],
            None,
            &mut Proof {
                check: true,
                dir,
                artifacts,
            },
        )?;
        Ok(frame.views.remove(0).rects)
    }

    pub(super) fn finish(self) -> Value {
        self.report
    }

    fn open(
        instance: &w::Instance,
        surface: Option<w::Surface<'static>>,
        asset: StaticMesh<'a>,
        budgets: &'a Budgets,
        check: bool,
        generation: Generation,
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
        let failed = generation.failure_callback();
        device.on_uncaptured_error(Arc::new(move |_| failed()));
        let lost = generation.failure_callback();
        device.set_device_lost_callback(move |_, _| lost());
        let display = surface
            .map(|s| {
                Display::unconfigured(&adapter, device.clone(), queue.clone(), s, SIZES[0], check)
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
        let mut image_staging = 0;
        let images = if let Some(i) = asset.images {
            let [width, height] = i.size;
            if width.max(height) > device.limits().max_texture_dimension_2d
                || i.layers > device.limits().max_texture_array_layers
                || !uses(w::TextureFormat::Rgba8Unorm).contains(U::COPY_DST | U::TEXTURE_BINDING)
            {
                return Err(unsupported("material_images"));
            }
            let pitch = (width * 4).next_multiple_of(w::COPY_BYTES_PER_ROW_ALIGNMENT);
            image_staging = (pitch as usize)
                .saturating_mul(height as usize)
                .saturating_mul(i.layers as usize);
            Some((
                w::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: i.layers,
                },
                i.pixels,
            ))
        } else {
            None
        };
        let upload = Some(
            budgets
                .reserve(Pool::Temporary, bytes.len().saturating_add(image_staging))
                .map_err(|_| unsupported("mesh_staging"))?,
        );
        let (vertices, indices) = bytes.split_at(asset.vertices().len());
        let begin = Instant::now();
        let (renderer, mesh) = if asset.skin.is_some() {
            MeshRenderer::skinned(&device, vertices, indices)
        } else if asset.has_surface() {
            MeshRenderer::surface(&device, &queue, vertices, indices, images)
        } else if asset.has_normals() {
            MeshRenderer::smooth(&device, vertices, indices)
        } else {
            MeshRenderer::positions(&device, vertices, indices)
        };
        let blit = Blit::new(&device, format, true);
        let report = json!({"adapter": info.name, "backend":format!("{:?}",info.backend), "driver":info.driver, "driver_info":info.driver_info,
            "format":format!("{format:?}"), "depth":format!("{DEPTH:?}"), "hdr":format!("{HDR:?}"), "samples":1,
            "image_bytes":asset.images.map_or(0, |i| i.pixels.len()), "image_staging":image_staging,
            "mesh_uploads":1, "mesh_bytes":bytes.len(), "upload_charges":usage(budgets), "setup_us":begin.elapsed().as_micros()});
        let scene = Self {
            asset,
            budgets,
            device,
            queue,
            generation,
            renderer,
            mesh,
            bitmap: None,
            upload,
            hdr_copy: uses(HDR).contains(U::COPY_SRC),
            blit,
            format,
            report,
            submissions: 0,
            #[cfg(test)]
            capture_work: [0; 2],
            origin: Instant::now(),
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
        if self.generation.0.load(Ordering::Acquire) {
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
        mesh_queries: Option<&w::QuerySet>,
        hdr: Option<(&w::Buffer, u32)>,
    ) -> Result<usize> {
        let device = &self.device;
        let target = Targets::with_readback(device, [span, height], hdr.is_some());
        let source = self.blit.source(device, &target.color);
        let aspect = span as f32 / height as f32;
        let eye = Vec3::Z * 4.;
        let clip = orthographic(-aspect, aspect, -1., 1., 0., 8.) * Mat4::from_translation(-eye);
        let mut indexed = 0;
        for (i, view) in views.iter().enumerate() {
            let mut draws = Vec::with_capacity(view.meshes.len());
            let extended = has_overrides(view);
            let mut surfaces = Vec::with_capacity(if extended { view.meshes.len() } else { 0 });
            let joints = self.asset.skin.map_or(0, |skin| skin.joint_count());
            let mut palettes = vec![[0.; 16]; joints * view.meshes.len()];
            for (instance, draw) in view.meshes.iter().enumerate() {
                let offset = Vec3::from(draw.offset);
                let mut bounds = self.asset.bounds;
                if let Some(skin) = self.asset.skin {
                    let pose = &mut palettes[instance * joints..][..joints];
                    skin.sample_clip(draw.clip.into(), draw.seconds, pose)
                        .map_err(|_| unsupported("pose_range"))?;
                    // Bound every product and partial sum, not just two opposite
                    // corners after rotation. Allow for weight rounding as well.
                    let [lo, hi] = bounds.map(Vec3::from);
                    let extent = lo.abs().max(hi.abs()).extend(1.);
                    let mut radius = Vec3::ZERO;
                    for joint in pose {
                        let m = Mat4::from_cols_array(joint);
                        let limit = (m.abs() * extent).truncate() * 1.00001;
                        if !limit.is_finite() {
                            return Err(unsupported("pose_range"));
                        }
                        radius = radius.max(limit);
                    }
                    bounds = [(-radius).to_array(), radius.to_array()];
                }
                for bound in bounds {
                    if !clip
                        .transform_point3(Vec3::from(bound) + offset)
                        .is_finite()
                    {
                        return Err(unsupported("transform_range"));
                    }
                }
                let color = [16, 8, 0].map(|shift| ((draw.rgb >> shift) & 255u32) as f32 / 255.);
                if extended {
                    let s = draw.surface;
                    if !(0.0..=1.).contains(&s.opacity)
                        || !(0.0..=1.).contains(&s.ao)
                        || !s.emission.is_finite()
                        || s.emission < 0.
                        || s.vertex_color > 1
                        || s.maps
                            .into_iter()
                            .any(|id| id > self.asset.images.map_or(0, |i| i.layers))
                    {
                        return Err(fault("material"));
                    }
                    surfaces.push(s);
                }
                draws.push(if let Some([rough, metal, spec]) = draw.standard {
                    let material = Material::standard(color, rough, metal, spec)
                        .ok_or_else(|| fault("material"))?;
                    Draw::at(offset, material)
                } else {
                    Draw::unlit(offset, color)
                });
            }
            let light = Lighting {
                clip,
                eye,
                toward_light: Vec3::new(3., 0., 4.),
                lit: true,
            };
            if let Some(set) = mesh_queries {
                encoder.write_timestamp(set, 1 + 2 * i as u32);
            }
            indexed += self.renderer.render_instances(
                device,
                encoder,
                &target,
                light,
                &self.mesh,
                (&draws, &palettes, &surfaces),
            );
            if let Some(set) = mesh_queries {
                encoder.write_timestamp(set, 2 + 2 * i as u32);
            }
            // Copy before the next view clears this same scene attachment.
            if let Some((buffer, stride)) = hdr {
                let color = target.color.texture();
                encoder.copy_texture_to_buffer(
                    color.as_image_copy(),
                    w::TexelCopyBufferInfo {
                        buffer,
                        layout: w::TexelCopyBufferLayout {
                            offset: i as u64 * u64::from(height) * u64::from(stride),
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
        frame: &Recording,
        size: [u32; 2],
        native: Option<(&Window, &mut Native<'a>)>,
        proof: &mut Proof,
    ) -> Result<()> {
        if !frame.owner.ptr_eq(&Arc::downgrade(&self.generation.0)) {
            return Err(fault("stale_recording"));
        }
        let views = &frame.views;
        let presentation_ns = self.origin.elapsed().as_nanos();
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
        let quads: usize = views.iter().map(|v| v.hud.len()).sum();
        // Bound even adversarial overdraw (every triangle covers its entire view).
        let triangles = self.asset.indices().len() / 3;
        let work = triangles
            .saturating_mul(instances)
            .saturating_add(2 * quads);
        if work.saturating_mul(pixels) > 1 << 30 {
            return Err(unsupported("frame_work"));
        }
        let _plan = self
            .budgets
            .reserve(Pool::Temporary, quads * canvas::Frame::CPU_PER_QUAD)
            .map_err(|_| unsupported("frame_staging"))?;
        let mut hud = canvas::Frame::new(quads);
        for (i, view) in views.iter().enumerate() {
            let canvas = Canvas::new([i as u32 * span, 0, span, height], view.canvas);
            hud.view(size, canvas, &view.hud);
        }
        let output = width as usize * height as usize * 4;
        let (standard, stride, padded, packing) = if proof.check {
            #[cfg(test)]
            {
                self.capture_work[0] += 1;
            }
            let stride = (width * 4).next_multiple_of(w::COPY_BYTES_PER_ROW_ALIGNMENT);
            let padded = stride as usize * height as usize;
            let packing = if padded != output { output } else { 0 };
            (frame.standard_draws(), stride, padded, packing)
        } else {
            (0, 0, 0, 0)
        };
        let (hdr_stride, hdr_bytes) = if standard != 0 {
            if !self.hdr_copy {
                return Err(unsupported("hdr_copy"));
            }
            let pitch = (span * 8).next_multiple_of(w::COPY_BYTES_PER_ROW_ALIGNMENT);
            (pitch, count * height as usize * pitch as usize)
        } else {
            (0, 0)
        };
        let timed = proof.check
            && self
                .device
                .features()
                .contains(w::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS);
        let (mesh_queries, query_count, query_bytes) = if timed {
            let mesh = if self.asset.skin.is_some() || standard != 0 {
                2 * count as u32
            } else {
                0
            };
            let total = 2 + mesh + u32::from(hud.bytes() != 0);
            (mesh, total, total as usize * 8)
        } else {
            (0, 0, 0)
        };
        let staging = hdr_bytes + padded + query_bytes;
        let joint_bytes = self.asset.skin.map_or(0, |s| s.joint_count() * 64);
        if views.iter().any(|v| {
            v.meshes.len().saturating_mul(joint_bytes)
                > self.device.limits().max_storage_buffer_binding_size as usize
        }) {
            return Err(unsupported("palette_binding"));
        }
        let palette_bytes = instances
            .checked_mul(joint_bytes)
            .ok_or_else(|| unsupported("frame_memory"))?;
        let surface_bytes: usize = views
            .iter()
            .filter(|v| has_overrides(v))
            .map(|v| v.meshes.len() * size_of::<Surface>())
            .sum();
        let scene_bytes = palette_bytes
            .saturating_add(count * 96 + instances * size_of::<Draw>() + surface_bytes);
        let dynamic = scene_bytes.saturating_add(hud.bytes());
        let reserve = |bytes| {
            self.budgets
                .reserve(Pool::PlannedGraphics, bytes)
                .map_err(|_| unsupported("frame_memory"))
        };
        let _graphics = reserve(dynamic.saturating_add(pixels * 12 + query_bytes))?;
        // Keep the old output charged until configure replaces it. Reusing the
        // same size (including an outdated surface) needs no second charge.
        let current = native.as_ref().and_then(|(_, n)| n.output.as_ref());
        let replacement = (current.map(|c| c.0) != Some(size))
            .then(|| reserve(output))
            .transpose()?;
        let _temp = self
            .budgets
            // Scene CPU data, all dynamic uploads and readback. HUD CPU capacity
            // (including skipped commands) is already charged by the frame plan.
            .reserve(Pool::Temporary, staging + packing + scene_bytes + dynamic)
            .map_err(|_| unsupported("frame_staging"))?;
        // Admit the complete first upload before acquiring even a native target.
        let install = hud.bytes() != 0 && self.bitmap.is_none();
        let charges = if install {
            let resident = self
                .budgets
                .reserve(Pool::Resident, canvas::TEXTURE_BYTES)
                .map_err(|_| unsupported("bitmap_resident"))?;
            Some((resident, reserve(canvas::TEXTURE_BYTES)?))
        } else {
            None
        };
        let _upload = self
            .budgets
            .reserve(
                Pool::Temporary,
                if install { canvas::STAGING_BYTES } else { 0 },
            )
            .map_err(|_| unsupported("bitmap_staging"))?;
        let surface = if let Some((window, native)) = native {
            let Some(frame) = native.acquire(window, size, replacement)? else {
                return Ok(());
            };
            Some((window, frame))
        } else {
            None
        };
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
                count: query_count,
            });
            encoder.write_timestamp(&set, 0);
            set
        });
        let readback = proof.check.then(|| {
            device.create_buffer(&w::BufferDescriptor {
                label: None,
                size: staging as u64,
                usage: w::BufferUsages::COPY_DST | w::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            })
        });
        let begin = Instant::now();
        let indexed = self.record_views(
            &mut encoder,
            &output_view,
            views,
            [span, height],
            queries.as_ref().filter(|_| mesh_queries != 0),
            readback
                .as_ref()
                .filter(|_| hdr_bytes != 0)
                .map(|b| (b, hdr_stride)),
        )?;
        let mesh_encode_ns = begin.elapsed().as_nanos();
        if let Some((resident, graphics)) = charges {
            self.bitmap = Some((
                Bitmap::upload(device, &self.queue, self.format),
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
            bitmap.draw(device, &mut encoder, &output_view, &hud)
        });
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
        let pending = readback.map(|buffer| {
            let (tx, rx) = std::sync::mpsc::sync_channel(1);
            #[cfg(test)]
            {
                self.capture_work[1] += 1;
            }
            buffer.slice(..).map_async(w::MapMode::Read, move |s| {
                let _ = tx.send(s);
            });
            (buffer, rx)
        });
        self.drain()?;
        let mesh_upload = self.upload.take().is_some();
        let mut metrics = json!({"tick":frame.tick, "predicted":frame.predicted, "presentation_ns":presentation_ns,
            "mesh_upload":mesh_upload,"palette_bytes":palette_bytes,"mesh_encode_ns":mesh_encode_ns,
            "size":size,"views":count,"instances":instances,"indexed_draws":indexed,"bind_groups":indexed+count+batches,
            "submit_ns":submit_ns,"gpu_ns":null,"submission":self.submissions,"presented":presented,"frame_upload_bytes":dynamic,"charges":usage(self.budgets)});
        if quads != 0 {
            metrics["hud"] = json!({"batches":batches,"instance_bytes":hud.bytes(),"texture_upload":install,
                "texture_bytes":if self.bitmap.is_some() {canvas::TEXTURE_BYTES} else {0},
                "missing_sprite":hud.missing_sprite,"missing_font":hud.missing_font,"invalid_region":hud.invalid_region,
                "encode_ns":encode_ns,"gpu_ns":null});
        }
        if let Some((buffer, rx)) = pending {
            rx.try_recv()
                .map_err(|_| fault("map_pending"))?
                .map_err(|_| fault("map_failed"))?;
            let data = buffer
                .slice(..)
                .get_mapped_range()
                .map_err(|_| fault("mapped_range"))?;
            let (hdr, display) = data.split_at(hdr_bytes);
            let (pixels, times) = display.split_at(padded);
            if !hdr.is_empty() {
                let name = format!("frame-{}.rgba16f", self.submissions);
                files::publish_bytes(proof.dir, &name, hdr).map_err(|_| fault("frame_write"))?;
                metrics["standard_draws"] = json!(standard);
                let mut samples = [0usize; 4];
                for draw in views
                    .iter()
                    .flat_map(|v| &v.meshes)
                    .filter(|d| d.standard.is_some())
                {
                    samples[draw.surface.maps.iter().filter(|&&id| id != 0).count()] += 1;
                }
                metrics["draws_by_map_count"] = json!(samples);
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
            let mut packed = Vec::with_capacity(packing);
            let pixels = if packing != 0 {
                for row in pixels.chunks_exact(stride as usize) {
                    packed.extend_from_slice(&row[..width as usize * 4]);
                }
                &packed[..]
            } else {
                pixels
            };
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
    generation: Generation,
    frames: &mut [Recording],
    dir: &Path,
    artifacts: &mut Vec<Value>,
) -> Result<Value> {
    let mut proof = Proof {
        check: mode != "window",
        dir,
        artifacts,
    };
    if mode == "check-texture" {
        let mut scene = Scene::offscreen(asset, budgets, generation)?;
        for size in SIZES {
            for frame in frames.iter() {
                scene.frame(frame, size, None, &mut proof)?;
            }
        }
        return Ok(scene.report);
    }
    let events = EventLoop::new().map_err(|_| unsupported("event_loop"))?;
    let mut host = Host::new(asset, budgets, generation, frames, proof);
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
    if scene.submissions == 0
        || host.proof.check && scene.submissions != (SIZES.len() * frames.len()) as u64
    {
        return Err(fault("incomplete_presentation"));
    }
    drop(native);
    // Replay the exact same recordings on the same device, without another
    // callback, upload, or surface acquisition. Only the bounded check does this.
    if host.proof.check && frames.iter().any(|f| f.standard_draws() != 0) {
        for size in SIZES {
            for frame in frames.iter() {
                scene.frame(frame, size, None, &mut host.proof)?;
            }
        }
    }
    let mut report = scene.report;
    report["resize_ack"] = json!(host.resized);
    Ok(report)
}

struct Host<'a> {
    asset: Option<(StaticMesh<'a>, Generation)>,
    budgets: &'a Budgets,
    frames: &'a mut [Recording],
    #[cfg(windows)]
    local: Option<(Instant, super::local::Seats)>,
    proof: Proof<'a>,
    active: Option<(Arc<Window>, Native<'a>, Scene<'a>)>,
    failure: Option<Failure>,
    resized: bool,
    deadline: Instant,
}

impl<'a> Host<'a> {
    fn new(
        asset: StaticMesh<'a>,
        budgets: &'a Budgets,
        generation: Generation,
        frames: &'a mut [Recording],
        proof: Proof<'a>,
    ) -> Self {
        Self {
            asset: Some((asset, generation)),
            budgets,
            frames,
            proof,
            #[cfg(windows)]
            local: None,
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
            .with_title("AX Player")
            .with_inner_size(PhysicalSize::<u32>::from(SIZES[0]));
        #[cfg(windows)]
        let attrs = if let Some((_, seats)) = &self.local {
            events.listen_device_events(winit::event_loop::DeviceEvents::WhenFocused);
            attrs.with_active(false).with_title(seats.title())
        } else {
            attrs
        };
        let window = Arc::new(
            events
                .create_window(attrs)
                .map_err(|_| unsupported("window"))?,
        );
        let mut desc =
            w::InstanceDescriptor::new_with_display_handle(Box::new(events.owned_display_handle()));
        if self.proof.check {
            desc.backends = desc.backends.with_env();
        }
        let instance = w::Instance::new(desc);
        let surface = instance
            .create_surface(window.clone())
            .map_err(|_| unsupported("surface"))?;
        let (scene, display) = Scene::open(
            &instance,
            Some(surface),
            asset,
            self.budgets,
            self.proof.check,
            generation,
        )?;
        window.request_redraw();
        let native = Native {
            display: display.ok_or_else(|| fault("surface"))?,
            output: None,
            reconfigure: false,
            #[cfg(all(test, windows))]
            acquisitions: 0,
        };
        self.active = Some((window, native, scene));
        Ok(())
    }

    fn event(&mut self, events: &ActiveEventLoop, event: WindowEvent) -> Result<()> {
        let Some((window, native, scene)) = &mut self.active else {
            return Ok(());
        };
        #[cfg(windows)]
        if let Some((origin, seats)) = &mut self.local {
            seats.window(origin.elapsed().as_nanos() as u64, &event)?;
        }
        let size: [u32; 2] = window.inner_size().into();
        let [width, height] = size;
        let drawable = width >= self.frames[0].views.len() as u32 && height != 0;
        if width.max(height) > scene.device.limits().max_texture_dimension_2d {
            return Err(unsupported("surface_size"));
        }
        match event {
            WindowEvent::CloseRequested => events.exit(),
            WindowEvent::Resized(s) if drawable => {
                native.reconfigure = true;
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
                if let Err(e) = scene.frame(
                    &self.frames[n % len],
                    size,
                    Some((window, native)),
                    &mut self.proof,
                ) {
                    // An interactive resize can recover on the next size event.
                    // Never skip a required check frame or an initial failure.
                    if !self.proof.check && n != 0 && e.reason == "frame_memory" {
                        scene.report["refused_resize"] = json!(size);
                        return Ok(());
                    }
                    return Err(e);
                }
                if self.proof.check && scene.submissions != n as u64 {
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
    #[cfg(windows)]
    fn device_event(
        &mut self,
        events: &ActiveEventLoop,
        id: winit::event::DeviceId,
        event: winit::event::DeviceEvent,
    ) {
        if self.failure.is_none()
            && let Some((origin, seats)) = &mut self.local
            && let Err(e) = seats.device(origin.elapsed().as_nanos() as u64, id, event)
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

// Pump the same surface from the Player's bounded drive loop. Winit still
// handles redraws synchronously; neither redraw nor input advances a tick.
#[cfg(windows)]
pub struct Desktop<'a> {
    host: Host<'a>,
    events: EventLoop<()>,
    pub used_standard: bool,
}

#[cfg(windows)]
impl<'a> Desktop<'a> {
    pub fn open(
        asset: StaticMesh<'a>,
        budgets: &'a Budgets,
        generation: Generation,
        frames: &'a mut [Recording],
        dir: &'a Path,
        artifacts: &'a mut Vec<Value>,
        seats: super::local::Seats,
    ) -> Result<Self> {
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
        host.local = Some((Instant::now(), seats));
        Ok(Self {
            host,
            events,
            used_standard: false,
        })
    }

    pub fn seats(&mut self) -> &mut super::local::Seats {
        &mut self.host.local.as_mut().unwrap().1
    }

    pub fn is_active(&self) -> bool {
        self.host.active.is_some()
    }

    pub fn pump(&mut self, game: &mut super::Game, origin: Instant) -> Result<()> {
        use winit::platform::pump_events::{EventLoopExtPumpEvents, PumpStatus};
        let host = &mut self.host;
        let local = host.local.as_mut().unwrap();
        local.0 = origin;
        let current = &mut host.frames[0];
        let tick = game.frame() - 1;
        if current.tick != tick
            && let Some((window, _, scene)) = &host.active
        {
            // Release the previous recording before filling the one reserved slot.
            drop(std::mem::take(&mut current.views));
            let views = game
                .draw(&[Some(1), Some(2)])
                .map_err(|e| Failure::from(e).at(tick))?;
            *current = scene.generation.record(tick, views);
            self.used_standard = self.used_standard || current.standard_draws() != 0;
            window.set_title(&local.1.title());
            window.request_redraw();
        }
        if let PumpStatus::Exit(_) = self
            .events
            .pump_app_events(Some(Duration::from_millis(1)), host)
        {
            return Err(host
                .failure
                .take()
                .unwrap_or_else(|| fault("window_closed")));
        }
        Ok(())
    }

    pub fn finish(mut self) -> Result<(Value, super::local::Seats)> {
        let (_, seats) = self.host.local.take().unwrap();
        Ok((finish(self.host)?, seats))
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
#[cfg(windows)]
#[ignore = "requires a Windows desktop and GPU"]
fn surface_admission() {
    use Pool::PlannedGraphics;
    use winit::platform::windows::EventLoopBuilderExtWindows;
    let b = Budgets::new(32 << 20);
    let mut slot = super::CartridgeSlot::new(&b);
    let mut game = super::pickup(&mut slot);
    let rom = slot.installed().unwrap();
    let _recording = super::reserve_views(&b, 2).unwrap();
    let generation = Generation::default();
    let mut frames = [generation.record(-1, game.draw(&[Some(1), Some(2)]).unwrap())];
    struct Probe<'a>(Host<'a>, bool);
    impl ApplicationHandler for Probe<'_> {
        fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent) {}
        fn resumed(&mut self, events: &ActiveEventLoop) {
            events.exit();
            let host = &mut self.0;
            let b = host.budgets;
            // Leave one byte less than scratch + output + dynamic draws.
            let pressure = b
                .reserve(
                    PlannedGraphics,
                    (128 << 20) - 108 - 640 * 256 * 10 - 336 + 1,
                )
                .unwrap();
            host.start(events).unwrap();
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
            let pressure = b
                .reserve(Pool::Temporary, (32 << 20) - b.usage(Pool::Temporary).live)
                .unwrap();
            let error = host
                .event(events, WindowEvent::RedrawRequested)
                .unwrap_err();
            assert_eq!(error.reason, "frame_staging");
            assert_eq!(configured(host), None);
            assert_eq!(host.active.as_ref().unwrap().1.acquisitions, 0);
            drop(pressure);
            assert_eq!(b.usage(PlannedGraphics).live, 108);
            host.event(events, WindowEvent::RedrawRequested).unwrap();
            assert_eq!(configured(host), Some(SIZES[0]));
            let frame = &host.active.as_ref().unwrap().2.report["last_frame"];
            assert_eq!(
                frame["charges"]["planned_graphics"]["live"],
                108 + 640 * 256 * 10 + 336
            );
            assert_eq!(b.usage(PlannedGraphics).live, 108 + 640 * 256 * 4);
            let window = host.active.as_ref().unwrap().0.clone();
            let size = PhysicalSize::<u32>::from(SIZES[1]);
            let _ = window.request_inner_size(size);
            assert_eq!(window.inner_size(), size);
            // Resize, then force a same-size reconfiguration. Neither may
            // touch the surface under pressure; both must recover in place.
            for (i, extra) in [768 * 320 * 10 + 336, 768 * 320 * 6 + 336]
                .into_iter()
                .enumerate()
            {
                let live = b.usage(PlannedGraphics).live;
                let pressure = b
                    .reserve(PlannedGraphics, (128 << 20) - live - extra)
                    .unwrap();
                let one = b.reserve(PlannedGraphics, 1).unwrap();
                host.event(events, WindowEvent::Resized(size)).unwrap();
                host.event(events, WindowEvent::RedrawRequested).unwrap();
                let (_, native, scene) = host.active.as_ref().unwrap();
                assert_eq!(configured(host), Some(SIZES[i]));
                assert!(native.reconfigure);
                assert_eq!(native.acquisitions, i + 1);
                assert_eq!(scene.submissions, (i + 1) as u64);
                assert_eq!(scene.report["refused_resize"], json!(SIZES[1]));
                drop(one);
                host.event(events, WindowEvent::RedrawRequested).unwrap();
                drop(pressure);
                let (_, native, scene) = host.active.as_ref().unwrap();
                assert_eq!(configured(host), Some(SIZES[1]));
                assert_eq!(native.acquisitions, i + 2);
                assert_eq!(scene.submissions, (i + 2) as u64);
                assert_eq!(b.usage(PlannedGraphics).live, 108 + 768 * 320 * 4);
                println!(
                    "retry {i}: old={live}, need={extra}, acquisitions={}, submissions={}, live={}",
                    native.acquisitions,
                    scene.submissions,
                    b.usage(PlannedGraphics).live
                );
            }
            self.1 = true;
        }
    }
    let mut probe = Probe(
        Host {
            asset: Some((rom.mesh().unwrap(), generation)),
            budgets: &b,
            frames: &mut frames,
            local: None,
            proof: Proof {
                check: false,
                dir: Path::new("."),
                artifacts: &mut vec![],
            },
            active: None,
            failure: None,
            resized: false,
            deadline: Instant::now() + WAIT,
        },
        false,
    );
    EventLoop::builder()
        .with_any_thread(true)
        .build()
        .unwrap()
        .run_app(&mut probe)
        .unwrap();
    assert!(probe.1, "surface admission probe did not complete");
    let scene = &probe.0.active.as_ref().unwrap().2;
    assert_eq!(scene.capture_work, [0, 0]);
    drop(probe);
    assert_eq!(b.usage(PlannedGraphics).live, 108);
    slot.unload();
    assert_eq!(b.usage(PlannedGraphics).live, 0);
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
    let mut retired: Option<(Recording, Box<dyn Fn()>)> = None;
    for pass in ["installed", "reloaded", "again"] {
        slot.read_rom(build.bytes(), Some(&context)).unwrap();
        let rom = slot.installed().unwrap();
        let mut game = Game::from_rom(rom, &context, Delivery::OfflineReplay).unwrap();
        let generation = Generation::default();
        let recording = generation.record(-1, game.draw(&[Some(1), Some(2)]).unwrap());
        let (mut scene, _) =
            Scene::open(&instance, None, rom.mesh().unwrap(), &b, true, generation).unwrap();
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
            complete();
            assert!(stale.owner.upgrade().is_none());
            let err = scene.frame(&stale, SIZES[0], None, &mut proof).unwrap_err();
            assert_eq!(err.reason, "stale_recording");
            assert_eq!(scene.submissions, 0);
            scene.drain().unwrap();
        }
        scene.frame(&recording, SIZES[0], None, &mut proof).unwrap();
        assert_eq!(scene.capture_work, [1, 1]);
        if pass == "installed" {
            // The old ROM cannot be unloaded while its GPU scene borrows it.
            // Stage the replacement privately under the very same host ledger.
            let resident = b.usage(Resident).live;
            let mut candidate = CartridgeSlot::new(&b);
            candidate.read_rom(build.bytes(), Some(&context)).unwrap();
            assert_eq!(b.usage(PlannedGraphics).live, 216);
            let pressure = b.reserve(Temporary, (32 << 20) - 107).unwrap();
            let replacement = candidate.installed().unwrap().mesh().unwrap();
            let attempt = Generation::default();
            let pending = Arc::downgrade(&attempt.0);
            let complete = attempt.failure_callback();
            assert!(
                matches!(Scene::open(&instance,None,replacement,&b,true,attempt),Err(e) if e.reason=="mesh_staging")
            );
            complete();
            assert!(pending.upgrade().is_none());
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
            // A lit frame needs a second mapped region, but no geometry upload.
            let _charge = super::reserve_views(&b, 2).unwrap();
            let mut lit = scene
                .generation
                .record(-1, game.draw(&[Some(1), Some(2)]).unwrap());
            lit.views[0].meshes[0].standard = Some([0.5, 0., f32::NAN]);
            assert_eq!(
                scene
                    .frame(&lit, SIZES[0], None, &mut proof)
                    .unwrap_err()
                    .reason,
                "material"
            );
            lit.views[0].meshes[0].standard = Some([0.5, 0., 1.]);
            let copy = scene.hdr_copy;
            scene.hdr_copy = false;
            assert_eq!(
                scene
                    .frame(&lit, SIZES[0], None, &mut proof)
                    .unwrap_err()
                    .reason,
                "hdr_copy"
            );
            scene.hdr_copy = copy;
            let pressure = b
                .reserve(
                    Temporary,
                    (32 << 20) - b.usage(Temporary).live - 640 * 256 * 4 - 1024,
                )
                .unwrap();
            assert_eq!(
                scene
                    .frame(&lit, SIZES[0], None, &mut proof)
                    .unwrap_err()
                    .reason,
                "frame_staging"
            );
            drop(pressure);
            assert_eq!(scene.submissions, 2);
            scene.frame(&lit, SIZES[0], None, &mut proof).unwrap();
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
            assert_eq!(b.usage(Temporary).live, 2 * View::RECORDING_BYTES);
        }
        retired = Some((recording, Box::new(scene.generation.failure_callback())));
        if pass == "again" {
            // Positive control: an error from the current device does trip it.
            scene.generation.failure_callback()();
            assert_eq!(scene.drain().unwrap_err().reason, "device_error");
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
    assert_eq!(hashes.len(), 4);
    assert!(hashes.iter().all(|hash| hash == &hashes[0]));
    println!(
        "before rejection / after rejection / fresh load: {}",
        hashes[0]
    );
    println!("retained frames: {}", root.display());
}

#[test]
#[ignore = "requires a Vulkan or DX12 adapter"]
fn visual_deformation() {
    use ax_bench::collision::ray_box_distance;
    use std::fs;
    let dir = std::env::temp_dir().join(format!("ax-deform-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let b = Budgets::new(32 << 20);
    let mut slot = super::CartridgeSlot::new(&b);
    let mut game = super::pickup(&mut slot);
    let asset = slot.installed().unwrap().mesh().unwrap();
    let mut scene = Scene::offscreen(asset, &b, Generation::default()).unwrap();
    let _view = super::reserve_views(&b, 1).unwrap();
    let mut frames = vec![];
    // Explicit proxy, independent of visual vertices. The upper probe must
    // miss if someone incorrectly shrinks the proxy along with the mesh.
    let rays = |top| {
        [0.5625, 0.875].map(|y| {
            ray_box_distance(
                [-0.25, y, 4.],
                [0., 0., -1.],
                8.,
                [-0.75, -0.75, 1.],
                [0.25, top, 1.25],
            )
            .unwrap()
        })
    };
    assert_eq!(rays(0.375), [None, None]);
    let geometry = scene.asset.geometry();
    let (xyz, indices) = geometry.split_at(scene.asset.positions().len() * 12);
    let _copy = b
        .reserve(Pool::Temporary, xyz.len() + geometry.len())
        .unwrap();
    let _gpu = b.reserve(Pool::PlannedGraphics, geometry.len()).unwrap();
    let mut shortened = xyz.to_vec();
    shortened[4..8].copy_from_slice(&0.375_f32.to_le_bytes());
    let (_, mut other) = MeshRenderer::positions(&scene.device, &shortened, indices);
    for i in 0..3 {
        if i != 0 {
            std::mem::swap(&mut scene.mesh, &mut other);
        }
        let view = game.draw(&[None]).unwrap().remove(0);
        let markers = scene
            .check_view(-1, false, view, &dir, &mut frames)
            .unwrap();
        assert_eq!(markers[0][0], 80); // Seed 2: pickup at the origin.
        let pixels = fs::read(dir.join(format!("frame-{}.raw", i + 1))).unwrap();
        let at = |y: usize| &pixels[(640 * y + 288) * 4..][..4];
        assert_eq!(at(128), &[188, 188, 0, 255]);
        assert_eq!(at(56), if i == 1 { at(0) } else { at(128) });
        assert_ne!(at(0), at(128));
        let hits = rays(0.75);
        assert_eq!(hits, [Some(2.75), None]);
        println!("frame={} upper={:?} hit/miss={hits:?}", i + 1, at(56));
    }
    assert_ne!(frames[0]["sha256"], frames[1]["sha256"]);
    assert_eq!(frames[0]["sha256"], frames[2]["sha256"]);
    println!("deformation frames: {}", dir.display());
}
