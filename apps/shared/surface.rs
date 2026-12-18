//! Window and surface ownership for Console and Workshop.
use ax_core::cartridge::{
    StaticMesh,
    budget::{Budgets, Pool, Reservation},
};
use ax_graphics::{
    Geometry, Layers, Material, Mesh, MeshPipelines, MeshRenderer, Skinning, Surface,
    display::Display,
};
use glam::{Mat4, Vec3};
use std::{borrow::Borrow, sync::Arc, time::Duration};
use wgpu as w;
use winit::{event_loop::ActiveEventLoop, window::Window};

type Result<T> = std::result::Result<T, &'static str>;

pub const MAX_TRIANGLE_PIXELS: usize = 1 << 30;

// Quick upper bound assuming full view coverage by every triangle.
pub fn fits_frame(pixels: usize, triangles: usize, quads: usize) -> bool {
    triangles
        .saturating_add(quads.saturating_mul(2))
        .saturating_mul(pixels)
        <= MAX_TRIANGLE_PIXELS
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Stream<'a> {
    Geometry(usize, &'a [u8]),
    Layers([u32; 2], u32, &'a [u8]),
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

    fn owner(&self, key: Stream<'_>) -> usize {
        let i = self
            .entries
            .binary_search_by_key(&key, |e| e.0)
            .expect("indexed stream");
        self.entries[i].1
    }
}

#[test]
fn upload_directory_pressure() {
    use Pool::Temporary;
    let geometry = Stream::Geometry(12, &[0; 24]);
    let paint = Stream::Layers([1, 1], 1, &[255; 4]);
    let entries = || [(geometry, 0), (paint, 0), (geometry, 1), (paint, 1)].into_iter();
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
    assert_eq!((directory.owner(geometry), directory.owner(paint)), (0, 0));
    drop(directory);
    assert_eq!(budgets.usage(Temporary).live, 0);
}

/// The directory borrows admitted streams only during installation.
pub struct MeshUploads<'device, 'data, 'budget> {
    device: &'device w::Device,
    queue: &'device w::Queue,
    budgets: &'budget Budgets,
    usage: w::TextureUsages,
    skin: Skinning,
    pub pipelines: MeshPipelines<'device>,
    directory: Directory<'budget, 'data>,
    pub mesh_uploads: usize,
    pub image_uploads: usize,
    pub mesh_bytes: usize,
    pub image_bytes: usize,
    pub image_staging: usize,
}

impl<'d, 'data, 'b> MeshUploads<'d, 'data, 'b> {
    pub fn new<I>(
        device: &'d w::Device,
        queue: &'d w::Queue,
        budgets: &'b Budgets,
        usage: w::TextureUsages,
        skin: Skinning,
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
                    .map(|i| (Stream::Layers(i.size, i.layers, i.pixels), index));
                std::iter::once((geometry, index)).chain(layers)
            })
        })?;
        Ok(Self {
            device,
            queue,
            budgets,
            usage,
            skin,
            pipelines: MeshPipelines::new(device),
            directory,
            mesh_uploads: 0,
            image_uploads: 0,
            mesh_bytes: 0,
            image_bytes: 0,
            image_staging: 0,
        })
    }

    pub fn upload<'m>(
        &mut self,
        asset: &StaticMesh<'data>,
        index: usize,
        previous: impl Fn(usize) -> &'m Mesh,
    ) -> Result<(MeshRenderer, Mesh, Option<Reservation<'b>>)> {
        let skin = if asset.skin.is_some() {
            self.skin
        } else {
            Skinning::Static
        };
        let bytes = asset.geometry();
        let split = asset.vertices().len();
        let first = self.directory.owner(Stream::Geometry(split, bytes));
        let (geometry, upload_bytes) = if first == index {
            let (vertices, indices) = bytes.split_at(split);
            self.mesh_uploads += 1;
            self.mesh_bytes += bytes.len();
            (Geometry::Upload(vertices, indices), bytes.len())
        } else {
            (Geometry::Shared(previous(first)), 0)
        };
        let mut staging = 0;
        let images = if asset.material_back != 0 {
            Some(Layers::Shared(previous(index - asset.material_back)))
        } else if let Some(i) = asset.images {
            let first = self
                .directory
                .owner(Stream::Layers(i.size, i.layers, i.pixels));
            if first != index {
                Some(Layers::Shared(previous(first)))
            } else {
                let [width, height] = i.size;
                let limits = self.device.limits();
                if width.max(height) > limits.max_texture_dimension_2d
                    || i.layers > limits.max_texture_array_layers
                    || !self
                        .usage
                        .contains(w::TextureUsages::COPY_DST | w::TextureUsages::TEXTURE_BINDING)
                {
                    return Err("material_images");
                }
                let pitch = (width * 4).next_multiple_of(w::COPY_BYTES_PER_ROW_ALIGNMENT);
                staging = (pitch as usize)
                    .saturating_mul(height as usize)
                    .saturating_mul(i.layers as usize);
                self.image_uploads += 1;
                self.image_bytes += i.pixels.len();
                self.image_staging += staging;
                Some(Layers::Upload(
                    w::Extent3d {
                        width,
                        height,
                        depth_or_array_layers: i.layers,
                    },
                    i.pixels,
                ))
            }
        } else {
            None
        };
        let total = upload_bytes.saturating_add(staging);
        let upload = (total != 0)
            .then(|| self.budgets.reserve(Pool::Temporary, total))
            .transpose()
            .map_err(|_| "mesh_staging")?;
        let (renderer, mut mesh) = if asset.has_surface() {
            self.pipelines.surface(
                self.queue,
                geometry,
                images,
                asset.material.is_some_and(|m| m.linear),
                skin,
            )
        } else if asset.has_normals() {
            self.pipelines.smooth(geometry)
        } else {
            self.pipelines.positions(geometry, skin)
        };
        if let Some(m) = asset.material {
            let [r, g, b, opacity] = m.base;
            mesh.imported = Some((
                Material::new([r, g, b], m.roughness, m.metallic).ok_or("mesh_material")?,
                Surface {
                    opacity,
                    emission: if m.maps[1] != 0 { 1. } else { 0. },
                    flags: if m.double_sided {
                        Surface::DOUBLE_SIDED
                    } else {
                        Surface::FRONT_ONLY
                    },
                    maps: m.maps,
                    ..Default::default()
                },
            ));
        }
        Ok((renderer, mesh, upload))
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
    select_device(instance, surface, check, false, failed)
}

pub fn select_device(
    instance: &w::Instance,
    surface: Option<&w::Surface<'_>>,
    check: bool,
    software: bool,
    failed: impl Fn() + Clone + Send + Sync + 'static,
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
    let timestamps = w::Features::TIMESTAMP_QUERY | w::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS;
    // Each pass has one color target. Mesh reads a palette in the vertex
    // stage and factors in the fragment stage. Canvas reads texels in its
    // own fragment pass. No pass uses dynamic offsets or storage textures.
    // WebGPU's default counts can exclude a capable software adapter.
    let limits = w::Limits {
        max_color_attachments: 1,
        max_dynamic_storage_buffers_per_pipeline_layout: 0,
        max_storage_buffers_per_shader_stage: 1,
        max_storage_buffers_in_vertex_stage: 1,
        max_storage_buffers_in_fragment_stage: 1,
        max_storage_textures_per_shader_stage: 0,
        max_storage_textures_in_vertex_stage: 0,
        max_storage_textures_in_fragment_stage: 0,
        ..Default::default()
    };
    let mut request = w::DeviceDescriptor {
        required_limits: limits,
        ..Default::default()
    };
    if check && adapter.features().contains(timestamps) {
        request.required_features = timestamps;
    }
    let (device, queue) =
        pollster::block_on(adapter.request_device(&request)).map_err(|_| "device")?;
    let error = failed.clone();
    device.on_uncaptured_error(Arc::new(move |_| error()));
    device.set_device_lost_callback(move |_, _| failed());
    Ok((adapter, device, queue))
}

pub fn drain(device: &w::Device) -> Result<()> {
    device
        .poll(w::PollType::Wait {
            submission_index: None,
            timeout: Some(Duration::from_secs(5)),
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
