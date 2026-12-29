//! Window and surface ownership for Console and Workshop.
use ax_core::cartridge::{
    ImageScope, ImageView, Images, StaticMesh,
    budget::{Budgets, Pool, Reservation},
};
use ax_graphics::{
    Geometry, ImageViews, Layers, Material, Mesh, MeshLayout, MeshOrder, MeshPipelines,
    MeshRenderer, Skinning, Surface,
    canvas::{self, Bitmap},
    display::Display,
};
use glam::{Mat4, Vec3};
use std::{borrow::Borrow, rc::Rc, sync::Arc, time::Duration};
use wgpu as w;
use winit::{event_loop::ActiveEventLoop, window::Window};

mod coverage;
pub use coverage::Footprint;

pub struct Uploaded<'a> {
    pub renderer: MeshRenderer,
    pub weighted: bool,
    /// The first upload of these vertex and index streams, shared by all aliases.
    pub geometry_owner: usize,
    pub mesh: Mesh,
    pub footprint: Footprint<'a>,
    image_alpha: Option<Rc<LayerAlpha<'a>>>,
}

// A Game may use any one-based layer as base_map. Scan the pixels once,
// when their owner uploads them. Finishes sharing the image share the answer.
struct LayerAlpha<'a> {
    layers: Vec<bool>,
    _charge: Reservation<'a>,
}

impl Uploaded<'_> {
    /// Use the same vertex alpha classification for coverage and ordering.
    /// Interpolating even a constant one can yield a value just below one.
    pub fn draw_surface(&self, mut paint: Surface) -> Surface {
        if paint.flags & Surface::VERTEX_COLOR != 0 && !self.footprint.vertex_alpha() {
            paint.flags |= Surface::OPAQUE_VERTICES;
        }
        paint
    }

    pub fn order(
        &self,
        surface: Surface,
        clip: Mat4,
        offset: Vec3,
        basis: glam::Mat3,
        pose: &[[f32; 16]],
    ) -> Result<MeshOrder> {
        let alpha = surface.opacity < 1.
            || surface.flags & Surface::ADDITIVE != 0
            || (self.footprint.vertex_alpha() && surface.flags & Surface::VERTEX_COLOR != 0)
            || (surface.maps[0] != 0
                && self.image_alpha.as_ref().is_some_and(|map| {
                    map.layers.get(surface.maps[0] as usize - 1) == Some(&true)
                }));
        let blended = alpha && surface.flags & Surface::MASK == 0;
        let transmission = surface.transmits();
        let depth = if blended || transmission {
            self.footprint.depth(clip, offset, basis, pose)?
        } else {
            0.
        };
        Ok(MeshOrder {
            depth,
            blended,
            transmission,
            texture_indices: self.mesh.texture_indices(surface),
        })
    }
}

type Result<T> = std::result::Result<T, &'static str>;

/// Check the actual device allocation before using a target. Validation
/// and device loss still follow the normal failure callback.
pub fn allocate<T>(device: &w::Device, make: impl FnOnce() -> T) -> Result<T> {
    let scope = device.push_error_scope(w::ErrorFilter::OutOfMemory);
    let resource = make();
    match pollster::block_on(scope.pop()) {
        None => Ok(resource),
        Some(_) => Err("target_memory"),
    }
}

pub fn targets(
    device: &w::Device,
    size: [u32; 2],
    readback: bool,
    glass: bool,
) -> Result<ax_graphics::Targets> {
    scene_targets(device, size, readback, glass, 1)
}

pub fn scene_targets(
    device: &w::Device,
    size: [u32; 2],
    readback: bool,
    glass: bool,
    samples: u32,
) -> Result<ax_graphics::Targets> {
    use ax_graphics::Targets;
    allocate(device, || {
        Targets::textures(device, size, readback, glass, samples)
    })
    .map(Targets::from_textures)
}

// The game supplies the quads. Scaling them to a physical display also
// needs column/row indices on the CPU, in upload staging and on the GPU.
pub fn hud_frame<'a>(
    device: &w::Device,
    budgets: &'a Budgets,
    count: usize,
    texels: usize,
) -> Result<(canvas::Frame, [Reservation<'a>; 2])> {
    let plan = budgets
        .reserve(Pool::Temporary, count * canvas::Frame::CPU_PER_QUAD)
        .map_err(|_| "frame_staging")?;
    let bytes = texels.saturating_mul(size_of::<u32>());
    if bytes > device.limits().max_storage_buffer_binding_size as usize {
        return Err("bitmap_staging");
    }
    let lookup = budgets
        .reserve(Pool::Display, bytes * 3)
        .map_err(|_| "bitmap_staging")?;
    let frame = canvas::Frame::with_texels(count, texels).ok_or("bitmap_staging")?;
    Ok((frame, [plan, lookup]))
}

pub fn hud_upload<'a>(
    device: &w::Device,
    frame: &'a canvas::Frame,
) -> Result<canvas::Uploaded<'a>> {
    frame.upload(|desc| {
        if desc.size > device.limits().max_buffer_size {
            return Err("bitmap_staging");
        }
        allocate(device, || device.create_buffer(&desc))
    })
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Stream<'a> {
    Geometry(usize, &'a [u8]),
    Layers(Images<'a>),
}

/// Sort by stream, then by declaration index. The first exact match already
/// owns the buffers when we upload in declaration order. No hash or scratch
/// allocation is needed for sorting or comparing two streams.
struct Directory<'b, 'a> {
    entries: Vec<(Stream<'a>, usize)>,
    _charge: Reservation<'b>,
}

impl<'b, 'a> Directory<'b, 'a> {
    fn new<I>(budgets: &'b Budgets, streams: impl Fn() -> I) -> Result<Self>
    where
        I: Iterator<Item = (Stream<'a>, usize)>,
    {
        let count = streams().count();
        let bytes = count
            .checked_mul(size_of::<(Stream<'_>, usize)>())
            .ok_or("mesh_staging")?;
        let charge = budgets
            .reserve(Pool::Temporary, bytes)
            .map_err(|_| "mesh_staging")?;
        let mut entries = Vec::new();
        entries
            .try_reserve_exact(count)
            .map_err(|_| "mesh_staging")?;
        entries.extend(streams());
        entries.sort_unstable();
        entries.dedup_by_key(|e| e.0);
        Ok(Self {
            entries,
            _charge: charge,
        })
    }

    fn owner(&self, index: usize, key: Stream<'_>) -> usize {
        let i = self
            .entries
            .binary_search_by(|&(stream, first)| {
                // Each part declares one geometry and at most one layer set.
                // Skip comparing a potentially large upload to itself.
                if first == index && std::mem::discriminant(&stream) == std::mem::discriminant(&key)
                {
                    std::cmp::Ordering::Equal
                } else {
                    stream.cmp(&key)
                }
            })
            .expect("indexed stream");
        self.entries[i].1
    }
}

#[test]
fn upload_directory_pressure() {
    use Pool::Temporary;
    let geometry = Stream::Geometry(12, &[0; 24]);
    let other = Stream::Geometry(24, &[0; 24]);
    let copy = [0; 24];
    let alias = Stream::Geometry(12, &copy);
    let changed = Stream::Geometry(12, &[1; 24]);
    let entries = || [(geometry, 0), (other, 1), (alias, 2), (changed, 3)].into_iter();
    let bytes = 4 * size_of::<(Stream<'_>, usize)>();
    let budgets = Budgets::new(bytes);
    let one = budgets.reserve(Temporary, 1).unwrap();
    assert_eq!(
        Directory::new(&budgets, entries).err(),
        Some("mesh_staging")
    );
    assert_eq!(budgets.usage(Temporary).live, 1);
    drop(one);
    let directory = Directory::new(&budgets, entries).unwrap();
    assert_eq!(budgets.usage(Temporary).live, bytes);
    assert_eq!(directory.entries.capacity(), 4);
    for ((stream, index), owner) in entries().zip([0, 1, 0, 3]) {
        assert_eq!(directory.owner(index, stream), owner);
    }
    drop(directory);
    assert_eq!(budgets.usage(Temporary).live, 0);
}

pub fn pitch(width: u32) -> usize {
    (width as usize * 4).next_multiple_of(w::COPY_BYTES_PER_ROW_ALIGNMENT as usize)
}

/// Retain one staging reservation through the last drain. Only transfers
/// that exceed the available window need an intermediate submission.
pub struct Staging<'d, 'b> {
    device: &'d w::Device,
    queue: &'d w::Queue,
    charge: Reservation<'b>,
    capacity: usize,
    pending: usize,
}

impl<'d, 'b> Staging<'d, 'b> {
    pub fn new(
        device: &'d w::Device,
        queue: &'d w::Queue,
        budgets: &'b Budgets,
        minimum: usize,
        total: usize,
    ) -> Option<Self> {
        let capacity = total.min(budgets.remaining(Pool::Temporary));
        if capacity < minimum {
            return None;
        }
        let charge = budgets.reserve(Pool::Temporary, capacity).ok()?;
        Some(Self {
            device,
            queue,
            charge,
            capacity,
            pending: 0,
        })
    }

    pub fn for_bitmap<'a>(
        device: &'d w::Device,
        queue: &'d w::Queue,
        budgets: &'b Budgets,
        atlases: impl IntoIterator<Item = canvas::Atlas<'a>>,
    ) -> Result<Self> {
        let mut minimum = canvas::STAGING_BYTES;
        let mut total = minimum;
        for atlas in atlases {
            let [width, height] = atlas.size;
            let row = pitch(width);
            minimum = minimum.max(row);
            total += row * height as usize;
        }
        Self::new(device, queue, budgets, minimum, total).ok_or("bitmap_staging")
    }

    pub fn bitmap<'a>(
        &mut self,
        format: w::TextureFormat,
        atlases: impl IntoIterator<Item = canvas::Atlas<'a>, IntoIter: ExactSizeIterator>,
    ) -> Result<Bitmap> {
        Bitmap::upload(self.device, format, atlases, |image, pixels| {
            self.write_level(image, 0, pixels).map(drop)
        })
    }

    /// Transfers queued for the next submission remain charged until completion.
    pub fn into_charge(self) -> Reservation<'b> {
        self.charge
    }

    /// Standalone installations can outlive a skipped or deferred redraw.
    pub fn install_bitmap<'a>(
        self,
        format: w::TextureFormat,
        atlases: impl IntoIterator<Item = canvas::Atlas<'a>, IntoIter: ExactSizeIterator>,
    ) -> Result<Bitmap> {
        self.install_canvas(format, atlases, false)
    }

    pub fn install_canvas<'a>(
        mut self,
        format: w::TextureFormat,
        atlases: impl IntoIterator<Item = canvas::Atlas<'a>, IntoIter: ExactSizeIterator>,
        effects: bool,
    ) -> Result<Bitmap> {
        let bitmap = self.stage_canvas(format, atlases, effects)?;
        self.queue.submit([]);
        drain(self.device)?;
        Ok(bitmap)
    }

    pub fn stage_canvas<'a>(
        &mut self,
        format: w::TextureFormat,
        atlases: impl IntoIterator<Item = canvas::Atlas<'a>, IntoIter: ExactSizeIterator>,
        effects: bool,
    ) -> Result<Bitmap> {
        if !effects {
            return self.bitmap(format, atlases);
        }
        Bitmap::upload_with_effects(self.device, format, atlases, true, |image, pixels| {
            self.write_level(image, 0, pixels).map(drop)
        })
    }

    fn window(&self, cooperative: bool) -> usize {
        // Pace large Workshop copies without dividing ordinary images or
        // rejecting an indivisible buffer or row larger than a turn.
        if cooperative {
            self.capacity.min(16 << 20)
        } else {
            self.capacity
        }
    }

    async fn stage(&mut self, bytes: usize, turns: Option<&'b Budgets>) -> Result<()> {
        debug_assert!(bytes <= self.capacity);
        let window = self.window(turns.is_some());
        if self.pending != 0 && bytes > window.saturating_sub(self.pending) {
            self.queue.submit([]);
            drain(self.device)?;
            self.pending = 0;
            if let Some(budgets) = turns {
                // Only suspend at a drained boundary. The previous preview
                // can redraw using this scratch, or Stop can drop us here.
                self.charge.shrink_to(0);
                next_turn().await;
                self.charge = budgets
                    .reserve(Pool::Temporary, self.capacity)
                    .map_err(|_| "mesh_staging")?;
            }
        }
        self.pending += bytes;
        Ok(())
    }

    pub fn write_level(&mut self, image: &w::Texture, level: u32, pixels: &[u8]) -> Result<usize> {
        immediate(self.transfer(image, level, pixels, &mut [], None))
    }

    async fn transfer(
        &mut self,
        image: &w::Texture,
        level: u32,
        pixels: &[u8],
        alpha: &mut [bool],
        turns: Option<&'b Budgets>,
    ) -> Result<usize> {
        let mut size = image.size();
        size.width = (size.width >> level).max(1);
        size.height = (size.height >> level).max(1);
        let mut dest = image.as_image_copy();
        dest.mip_level = level;
        let stride = size.width * 4;
        let pitch = pitch(size.width);
        let layout = w::TexelCopyBufferLayout {
            bytes_per_row: Some(stride),
            rows_per_image: Some(size.height),
            ..Default::default()
        };
        let bytes = pitch * size.height as usize * size.depth_or_array_layers as usize;
        // Keep a single write when the whole array fits. Otherwise scan
        // and copy the same bands of whole rows in each layer.
        let window = self.window(turns.is_some()).max(pitch);
        let depth = if bytes <= window {
            size.depth_or_array_layers as usize
        } else {
            1
        };
        let layer = stride as usize * size.height as usize;
        let rows = window / pitch;
        for (z, plane) in pixels.chunks_exact(layer * depth).enumerate() {
            for (i, band) in plane.chunks(rows * stride as usize).enumerate() {
                let height = band.len() / (stride as usize * depth);
                self.stage(pitch * height * depth, turns).await?;
                for (flag, slice) in alpha
                    .iter_mut()
                    .skip(z)
                    .zip(band.chunks_exact(band.len() / depth))
                {
                    *flag = *flag || slice[3..].iter().step_by(4).any(|&a| a != 255);
                }
                dest.origin.y = (i * rows) as u32;
                dest.origin.z = z as u32;
                self.queue.write_texture(
                    dest,
                    band,
                    layout,
                    w::Extent3d {
                        width: size.width,
                        height: height as u32,
                        depth_or_array_layers: depth as u32,
                    },
                );
            }
        }
        Ok(bytes)
    }
}

// The synchronous path never yields. Avoid allocating a waiter per mesh,
// atlas or environment mip in Console.
pub fn immediate<F: Future>(work: F) -> F::Output {
    use std::task::{Context, Poll, Waker};
    let Poll::Ready(value) = std::pin::pin!(work).poll(&mut Context::from_waker(Waker::noop()))
    else {
        unreachable!("synchronous transfer yielded")
    };
    value
}

/// A cooperative placement is polled once per window turn.
pub async fn next_turn() {
    let mut resumed = false;
    std::future::poll_fn(|cx| {
        if std::mem::replace(&mut resumed, true) {
            std::task::Poll::Ready(())
        } else {
            cx.waker().wake_by_ref();
            std::task::Poll::Pending
        }
    })
    .await
}

/// The directory borrows admitted streams only during installation.
pub struct MeshUploads<'device, 'data, 'budget> {
    budgets: &'budget Budgets,
    staging: Staging<'device, 'budget>,
    skin: Skinning,
    pub pipelines: MeshPipelines<'device>,
    directory: Directory<'budget, 'data>,
    scope: &'data ImageScope<'data>,
    pub mesh_uploads: usize,
    pub image_uploads: usize,
    pub mesh_bytes: usize,
    pub image_bytes: usize,
    pub image_staging: usize,
}

fn skinning(mesh: &StaticMesh<'_>, skin: Skinning) -> Skinning {
    if mesh.has_weights() {
        skin
    } else {
        Skinning::Static
    }
}

fn filters(mesh: &StaticMesh<'_>) -> [bool; 2] {
    mesh.material
        .map_or([false; 2], |m| [m.linear, m.min_linear.unwrap_or(m.linear)])
}

impl<'d, 'data, 'b> MeshUploads<'d, 'data, 'b> {
    pub fn new<I>(
        device: &'d w::Device,
        queue: &'d w::Queue,
        budgets: &'b Budgets,
        usage: w::TextureUsages,
        skin: Skinning,
        scope: &'data ImageScope<'data>,
        assets: impl Fn() -> I,
    ) -> Result<Self>
    where
        I: Iterator,
        I::Item: Borrow<StaticMesh<'data>>,
    {
        let directory = Directory::new(budgets, || {
            assets().enumerate().flat_map(|(index, asset)| {
                let mesh = asset.borrow();
                let geometry = Stream::Geometry(mesh.vertices().len(), mesh.geometry());
                let layers = mesh
                    .images
                    .filter(|_| mesh.material_back == 0)
                    .map(|i| (Stream::Layers(i), index));
                std::iter::once((geometry, index)).chain(layers)
            })
        })?;
        // A geometry stream is one buffer pair. A texture can be copied a
        // row at a time. Admit both before creating any GPU resources.
        let mut required = 0;
        let limits = device.limits();
        let mut total = 0usize;
        for &(key, index) in &directory.entries {
            match key {
                Stream::Geometry(_, bytes) => {
                    required = required.max(bytes.len());
                    total = total.saturating_add(bytes.len());
                }
                Stream::Layers(images) => {
                    for view in images.views(scope, index) {
                        let ImageView::Upload([width, height], layers, _) = view else {
                            continue;
                        };
                        if width.max(height) > limits.max_texture_dimension_2d
                            || layers > limits.max_texture_array_layers
                            || !usage.contains(
                                w::TextureUsages::COPY_DST | w::TextureUsages::TEXTURE_BINDING,
                            )
                        {
                            return Err("material_images");
                        }
                        let pitch = pitch(width);
                        required = required.max(pitch);
                        total = total.saturating_add(pitch * height as usize * layers as usize);
                    }
                }
            }
        }
        // Only imported materials can transmit. Include every finish before
        // uploading the first mesh, even if that mesh itself is opaque.
        let mut glass = std::collections::BTreeSet::new();
        let mut uniforms = 0;
        for asset in assets() {
            let mesh = asset.borrow();
            let Some(m) = mesh.material else { continue };
            let authored = m.needs_uniform();
            uniforms += usize::from(authored);
            if m.transmission.is_some() {
                glass.insert(if mesh.has_surface() {
                    MeshLayout::surface(
                        mesh.images.is_some(),
                        filters(mesh),
                        authored,
                        skinning(mesh, skin),
                    )
                } else {
                    MeshLayout::smooth(authored)
                });
            }
        }
        if uniforms != 0 {
            required += size_of::<ax_graphics::MaterialUniform>();
            total += uniforms * size_of::<ax_graphics::MaterialUniform>();
        }
        let staging =
            Staging::new(device, queue, budgets, required, total).ok_or("mesh_staging")?;
        Ok(Self {
            budgets,
            staging,
            skin,
            pipelines: MeshPipelines::for_installation(device, glass),
            directory,
            scope,
            mesh_uploads: 0,
            image_uploads: 0,
            mesh_bytes: 0,
            image_bytes: 0,
            image_staging: 0,
        })
    }

    // Unmapping initialized vertex and index buffers also queues copies.
    // Submit them before the host drains and releases the staging charge.
    pub fn submit(self) -> Reservation<'b> {
        if self.staging.pending != 0 {
            self.staging.queue.submit([]);
        }
        self.staging.into_charge()
    }

    pub fn upload<'m>(
        &mut self,
        asset: &StaticMesh<'data>,
        index: usize,
        previous: impl Fn(usize) -> &'m Uploaded<'b>,
    ) -> Result<Uploaded<'b>>
    where
        'b: 'm,
    {
        immediate(self.upload_part(asset, index, previous, false))
    }

    pub async fn upload_part<'m>(
        &mut self,
        asset: &StaticMesh<'data>,
        index: usize,
        previous: impl Fn(usize) -> &'m Uploaded<'b>,
        cooperative: bool,
    ) -> Result<Uploaded<'b>>
    where
        'b: 'm,
    {
        let turns = cooperative.then_some(self.budgets);
        let skin = skinning(asset, self.skin);
        let bytes = asset.geometry();
        let split = asset.vertices().len();
        let first = self.directory.owner(index, Stream::Geometry(split, bytes));
        let shared = (first != index).then(|| previous(first));
        let footprint = Footprint::new(
            self.budgets,
            asset,
            skin,
            shared.map(|part| &part.footprint),
        )?;
        let (geometry, upload_bytes) = if let Some(part) = shared {
            (Geometry::Shared(&part.mesh), 0)
        } else {
            let (vertices, indices) = bytes.split_at(split);
            self.mesh_uploads += 1;
            self.mesh_bytes += bytes.len();
            (Geometry::Upload(vertices, indices), bytes.len())
        };
        let mut image_alpha = None;
        let images = if let Some(i) = asset.images {
            let first = if asset.material_back != 0 {
                index - asset.material_back
            } else if let Some(owner) = i.whole_source(self.scope)
                && previous(owner).mesh.image_layers() == i.layers
            {
                owner
            } else {
                self.directory.owner(index, Stream::Layers(i))
            };
            if first != index {
                let owner = previous(first);
                image_alpha.clone_from(&owner.image_alpha);
                Some(Layers::Shared(&owner.mesh))
            } else {
                let textures = i.view_count();
                let charge = self
                    .budgets
                    .reserve(
                        Pool::Resident,
                        size_of::<LayerAlpha>()
                            + 4 * size_of::<usize>()
                            + i.layers as usize
                            + textures * size_of::<ImageViews>(),
                    )
                    .map_err(|_| "mesh_resident")?;
                let mut layers = Vec::with_capacity(i.layers as usize);
                let mut views: Vec<ImageViews> = Vec::with_capacity(textures);
                for view in i.views(self.scope, index) {
                    let ([width, height], depth, pixels) = match view {
                        ImageView::Shared(part, layer) => {
                            if part == index {
                                // An isolated preview first imported this external layer here.
                                layers.push(layers[layer]);
                                views.push(views[layer].clone());
                            } else {
                                let owner = previous(part);
                                layers.push(
                                    owner
                                        .image_alpha
                                        .as_ref()
                                        .expect("validated image owner")
                                        .layers[layer],
                                );
                                views.push(owner.mesh.image_layer(layer));
                            }
                            continue;
                        }
                        ImageView::Upload(size, depth, pixels) => (size, depth, pixels),
                    };
                    self.image_bytes += pixels.len();
                    let start = layers.len();
                    layers.resize(start + depth as usize, false);
                    // Stop before queuing writes against a failed allocation.
                    let texture = allocate(self.staging.device, || {
                        self.pipelines.material_image(w::Extent3d {
                            width,
                            height,
                            depth_or_array_layers: depth,
                        })
                    })
                    .map_err(|_| "material_images")?;
                    self.image_staging += self
                        .staging
                        .transfer(&texture, 0, pixels, &mut layers[start..], turns)
                        .await?;
                    views.push(ImageViews::new(texture));
                    self.image_uploads += 1;
                }
                image_alpha = Some(Rc::new(LayerAlpha {
                    layers,
                    _charge: charge,
                }));
                Some(Layers::Views(views))
            }
        } else {
            None
        };
        let uniform = asset.material.and_then(|m| m.uniform());
        self.staging
            .stage(
                upload_bytes + uniform.as_ref().map_or(0, size_of_val),
                turns,
            )
            .await?;
        let (renderer, mut mesh) = if asset.has_surface() {
            self.pipelines
                .surface(geometry, images, filters(asset), uniform.as_ref(), skin)
        } else if asset.has_normals() {
            self.pipelines.smooth(geometry, uniform.as_ref())
        } else {
            self.pipelines.positions(geometry, skin)
        };
        if let Some(m) = asset.material {
            let [r, g, b, opacity] = m.base;
            let mut flags = if m.double_sided {
                Surface::DOUBLE_SIDED
            } else {
                Surface::FRONT_ONLY
            };
            // An unpainted surface has white rows, the identity multiplier.
            if asset.has_surface() {
                flags |= Surface::VERTEX_COLOR;
            }
            if m.alpha_cutoff.is_some() {
                flags |= Surface::MASK;
            }
            if m.unlit {
                flags |= Surface::UNLIT;
            }
            if uniform.is_some() {
                flags |= Surface::AUTHORED;
            }
            let mut surface = Surface {
                opacity,
                alpha_cutoff: m.alpha_cutoff.unwrap_or_default(),
                flags,
                maps: m.maps.map(|id| id as u16),
                emissive: m.emissive,
                ..Default::default()
            };
            surface.set_extra_maps(
                m.transmission.map_or(0., |t| t.factor),
                m.transmission.map_or(0, |t| t.map),
                m.occlusion_map.unwrap_or(0),
            );
            mesh.imported = Some((
                Material::new([r, g, b], m.roughness, m.metallic).ok_or("mesh_material")?,
                surface,
            ));
        }
        Ok(Uploaded {
            weighted: asset.has_weights(),
            geometry_owner: shared.map_or(index, |part| part.geometry_owner),
            renderer,
            mesh,
            footprint,
            image_alpha,
        })
    }
}

pub fn pose_bounds(bounds: [[f32; 3]; 2], pose: &[[f32; 16]]) -> Result<[[f32; 3]; 2]> {
    // Bound every product and partial sum, including weight rounding.
    let [lo, hi] = bounds.map(Vec3::from);
    let extent = lo.abs().max(hi.abs()).extend(1.);
    let mut radius = Vec3::ZERO;
    for joint in pose {
        let m = Mat4::from_cols_array(joint);
        let limit = (m.abs() * extent).truncate() * 1.00001;
        if !limit.is_finite() {
            return Err("pose_range");
        }
        radius = radius.max(limit);
    }
    Ok([(-radius).to_array(), radius.to_array()])
}

pub fn create(
    events: &ActiveEventLoop,
    window: Arc<Window>,
    check: bool,
) -> Result<(w::Instance, w::Surface<'static>)> {
    let mut desc =
        w::InstanceDescriptor::new_with_display_handle(Box::new(events.owned_display_handle()));
    if check {
        desc.backends = desc.backends.with_env();
    }
    let instance = w::Instance::new(desc);
    let surface = instance.create_surface(window).map_err(|_| "surface")?;
    Ok((instance, surface))
}

pub fn device(
    instance: &w::Instance,
    surface: Option<&w::Surface<'_>>,
    check: bool,
    failed: impl Fn() + Clone + Send + Sync + 'static,
) -> Result<(w::Adapter, w::Device, w::Queue)> {
    select_device(instance, surface, check, false, move |_| failed())
}

pub fn select_device(
    instance: &w::Instance,
    surface: Option<&w::Surface<'_>>,
    check: bool,
    software: bool,
    failed: impl Fn(&'static str) + Clone + Send + Sync + 'static,
) -> Result<(w::Adapter, w::Device, w::Queue)> {
    select_scene_device(instance, surface, check, software, 1, failed)
}

pub fn select_scene_device(
    instance: &w::Instance,
    surface: Option<&w::Surface<'_>>,
    check: bool,
    software: bool,
    samples: u32,
    failed: impl Fn(&'static str) + Clone + Send + Sync + 'static,
) -> Result<(w::Adapter, w::Device, w::Queue)> {
    let adapter = pollster::block_on(instance.request_adapter(&w::RequestAdapterOptions {
        force_fallback_adapter: software,
        compatible_surface: surface,
        ..Default::default()
    }))
    .map_err(|_| "adapter")?;
    if software && adapter.get_info().device_type != w::DeviceType::Cpu {
        return Err("software_adapter");
    }
    open_adapter(adapter, check, samples, failed)
}

pub fn limits() -> w::Limits {
    // Each pass has one color target. Mesh reads palettes in the vertex
    // stage and local lights in the fragment stage. Canvas reads texels
    // in its own fragment stage. No pass uses
    // dynamic offsets or storage textures.
    // WebGPU's default counts can exclude a capable software adapter.
    w::Limits {
        max_color_attachments: 1,
        max_dynamic_storage_buffers_per_pipeline_layout: 0,
        max_storage_buffers_per_shader_stage: 1,
        max_storage_buffers_in_vertex_stage: 1,
        max_storage_buffers_in_fragment_stage: 1,
        max_storage_textures_per_shader_stage: 0,
        max_storage_textures_in_vertex_stage: 0,
        max_storage_textures_in_fragment_stage: 0,
        ..Default::default()
    }
}

// Check the chosen device, never reorder adapters to obtain an optional mode.
// WebGPU's standard counts are 1 and 4. A native 2x needs the format feature
// both on the adapter and on the device we request.
pub fn scene_samples(adapter: &w::Adapter, requested: u32) -> u32 {
    use ax_graphics::{DEPTH, HDR};
    if requested == 1 {
        return 1;
    }
    let hdr = adapter.get_texture_format_features(HDR).flags;
    let depth = adapter.get_texture_format_features(DEPTH).flags;
    let native = adapter
        .features()
        .contains(w::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES);
    supported_samples(requested, native, hdr, depth)
}

fn supported_samples(
    requested: u32,
    native: bool,
    hdr: w::TextureFormatFeatureFlags,
    depth: w::TextureFormatFeatureFlags,
) -> u32 {
    if (requested == 4 || (requested == 2 && native))
        && hdr.contains(w::TextureFormatFeatureFlags::MULTISAMPLE_RESOLVE)
        && hdr.sample_count_supported(requested)
        && depth.sample_count_supported(requested)
    {
        requested
    } else {
        1
    }
}

#[test]
fn scene_sampling_needs_color_depth_and_resolve() {
    use w::TextureFormatFeatureFlags as Flags;
    let depth = Flags::MULTISAMPLE_X2 | Flags::MULTISAMPLE_X4;
    let color = depth | Flags::MULTISAMPLE_RESOLVE;
    assert_eq!(supported_samples(4, false, color, depth), 4);
    assert_eq!(supported_samples(2, true, color, depth), 2);
    assert_eq!(supported_samples(2, false, color, depth), 1);
    assert_eq!(supported_samples(4, true, depth, depth), 1);
    assert_eq!(supported_samples(4, true, color, Flags::MULTISAMPLE_X2), 1);
    assert_eq!(
        supported_samples(2, true, color - Flags::MULTISAMPLE_X2, depth),
        1
    );
}

pub fn open_adapter(
    adapter: w::Adapter,
    timing: bool,
    samples: u32,
    failed: impl Fn(&'static str) + Clone + Send + Sync + 'static,
) -> Result<(w::Adapter, w::Device, w::Queue)> {
    let timestamps = w::Features::TIMESTAMP_QUERY | w::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS;
    let mut request = w::DeviceDescriptor {
        required_limits: limits(),
        ..Default::default()
    };
    if timing && adapter.features().contains(timestamps) {
        request.required_features = timestamps;
    }
    if scene_samples(&adapter, samples) == 2 {
        request.required_features |= w::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES;
    }
    let (device, queue) =
        pollster::block_on(adapter.request_device(&request)).map_err(|_| "device")?;
    let error = failed.clone();
    // Backend messages can contain arbitrary labels and paths. Only forward
    // the category, even when an error is followed by loss of the device.
    device.on_uncaptured_error(Arc::new(move |cause| {
        error(match cause {
            w::Error::OutOfMemory { .. } => "GPU out of memory",
            w::Error::Validation { .. } => "GPU validation error",
            w::Error::Internal { .. } => "Internal GPU error",
        })
    }));
    device.set_device_lost_callback(move |_, _| failed("GPU device lost"));
    Ok((adapter, device, queue))
}

pub const GPU_WAIT: Duration = Duration::from_secs(5);

pub fn drain(device: &w::Device) -> Result<()> {
    device
        .poll(w::PollType::Wait {
            submission_index: None,
            timeout: Some(GPU_WAIT),
        })
        .map_err(|_| "gpu_wait")?;
    Ok(())
}

// A configured surface outlives a redraw. Drop the display before its charge.
pub struct Native<'a> {
    pub display: Display,
    pub output: Option<([u32; 2], Reservation<'a>)>,
    pub reconfigure: bool,
    #[cfg(all(test, windows))]
    pub acquisitions: usize,
}

impl<'a> Native<'a> {
    pub fn new(display: Display) -> Self {
        Self {
            display,
            output: None,
            reconfigure: false,
            #[cfg(all(test, windows))]
            acquisitions: 0,
        }
    }

    pub fn acquire(
        &mut self,
        window: &Window,
        size: [u32; 2],
        budgets: &'a Budgets,
    ) -> Result<Option<w::SurfaceTexture>> {
        use w::CurrentSurfaceTexture as S;
        // Account for one output image. The platform owns the swapchain
        // length. Hold the old size through reconfiguration on a resize.
        let replacement = (self.output.as_ref().map(|c| c.0) != Some(size))
            .then(|| budgets.reserve(Pool::Display, size[0] as usize * size[1] as usize * 4))
            .transpose()
            .map_err(|_| "target_size")?;
        if replacement.is_some() || self.reconfigure {
            let device = self.display.device.clone();
            self.reconfigure = true;
            allocate(&device, || self.display.resize(size[0], size[1]))?;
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
            S::Lost => return Err("surface_lost"),
            S::Validation => return Err("surface_validation"),
        };
        if [frame.texture.width(), frame.texture.height()] != size {
            self.reconfigure = true;
            window.request_redraw();
            return Ok(None);
        }
        Ok(Some(frame))
    }
}
