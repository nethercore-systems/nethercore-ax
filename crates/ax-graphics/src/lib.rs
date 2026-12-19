//! Host-owned forward rendering and display composition. No cartridge GPU API.
pub mod canvas;
mod clusters;
pub use clusters::{Clusters, LOCAL_LIGHT_LIMIT, LocalLight};
pub mod display;
use bytemuck::{Pod, Zeroable, cast_slice};
use glam::{Mat4, Vec3};
use wgpu::{self as w, util::DeviceExt};

pub const HDR: w::TextureFormat = w::TextureFormat::Rgba16Float;
pub const DEPTH: w::TextureFormat = w::TextureFormat::Depth24Plus;

pub fn texture(
    device: &w::Device,
    size: [u32; 2],
    format: w::TextureFormat,
    usage: w::TextureUsages,
) -> w::Texture {
    device.create_texture(&w::TextureDescriptor {
        label: None,
        size: w::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: w::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}
fn buffer(device: &w::Device, label: &str, contents: &[u8], usage: w::BufferUsages) -> w::Buffer {
    device.create_buffer_init(&w::util::BufferInitDescriptor {
        label: Some(label),
        contents,
        usage,
    })
}

pub struct Mesh {
    vertices: w::Buffer,
    indices: w::Buffer,
    count: u32,
    images: Option<w::TextureView>,
    filtered: Option<(w::TextureView, w::Sampler)>,
    pub imported: Option<(Material, Surface)>,
}

/// Raw vertex and index data can be shared independently of materials.
pub enum Geometry<'a> {
    Upload(&'a [u8], &'a [u8]),
    Shared(&'a Mesh),
}

pub enum Layers<'a> {
    Uploaded(w::Texture),
    Shared(&'a Mesh),
}

impl Mesh {
    pub fn material(&self) -> (Material, Surface) {
        self.imported
            .unwrap_or_else(|| (Material::new([1.; 3], 0.8, 0.).unwrap(), Surface::default()))
    }
    pub fn triangles(&self, instances: usize) -> usize {
        (self.count as usize / 3).saturating_mul(instances)
    }

    /// Diagnostic source for bounded copies of the uploaded index stream.
    pub fn index_buffer(&self) -> &w::Buffer {
        &self.indices
    }

    // Material factors are instance data. Geometry, images and vertex
    // interpretation must agree before two commands can share a draw.
    pub fn same_bindings(&self, other: &Self) -> bool {
        self.vertices == other.vertices
            && self.indices == other.indices
            && self.images == other.images
    }

    fn buffers(device: &w::Device, geometry: Geometry<'_>) -> Self {
        let (vertices, indices, count) = match geometry {
            Geometry::Upload(vertices, indices) => (
                buffer(device, "mesh vertices", vertices, w::BufferUsages::VERTEX),
                buffer(
                    device,
                    "mesh indices",
                    indices,
                    w::BufferUsages::INDEX | w::BufferUsages::COPY_SRC,
                ),
                u32::try_from(indices.len() / 4).unwrap(),
            ),
            Geometry::Shared(mesh) => (mesh.vertices.clone(), mesh.indices.clone(), mesh.count),
        };
        Self {
            vertices,
            indices,
            count,
            images: None,
            filtered: None,
            imported: None,
        }
    }
}
/// Additional values copied at submission. Map IDs are one-based, zero is absent.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct Surface {
    pub opacity: f32,
    pub ao: f32,
    /// Extra light proportional to the painted surface, controlled by Game.
    pub glow: f32,
    pub alpha_cutoff: f32,
    pub maps: [u32; 4],
    pub flags: u32,
    /// Authored linear light, independent of base color and vertex tint.
    pub emissive: [f32; 3],
}

impl Surface {
    pub const VERTEX_COLOR: u32 = 1;
    pub const FRONT_ONLY: u32 = 2;
    pub const DOUBLE_SIDED: u32 = 4;
    pub const MASK: u32 = 8;
}

impl Default for Surface {
    fn default() -> Self {
        Self {
            opacity: 1.,
            ao: 1.,
            ..Self::zeroed()
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Material {
    base: [f32; 3],
    roughness: f32,
    metallic: f32,
    specular: f32,
}
impl Material {
    pub fn tinted(mut self, rgb: u32) -> Self {
        for (channel, factor) in self.base.iter_mut().zip(Draw::rgb24(rgb)) {
            *channel *= factor;
        }
        self
    }

    pub fn new(base: [f32; 3], roughness: f32, metallic: f32) -> Option<Self> {
        Self::standard(base, roughness, metallic, 1.)
    }
    pub fn standard(base: [f32; 3], roughness: f32, metallic: f32, specular: f32) -> Option<Self> {
        base.into_iter()
            .chain([roughness, metallic, specular])
            .all(|v| (0.0..=1.0).contains(&v))
            .then_some(Self {
                base,
                roughness,
                metallic,
                specular,
            })
    }
}
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Draw {
    offset_rough: [f32; 4],
    base_metal: [f32; 4],
    specular: f32,
    pub basis: [f32; 9],
}
impl Draw {
    pub fn offset(&self) -> Vec3 {
        Vec3::from_slice(&self.offset_rough)
    }

    pub fn rgb24(rgb: u32) -> [f32; 3] {
        [16, 8, 0].map(|shift| ((rgb >> shift) & 255u32) as f32 / 255.)
    }

    pub fn unlit(offset: Vec3, base: [f32; 3]) -> Self {
        Self {
            offset_rough: offset.extend(0.).to_array(),
            base_metal: Vec3::from(base).extend(0.).to_array(),
            specular: -1.,
            basis: glam::Mat3::IDENTITY.to_cols_array(),
        }
    }
    pub fn at(offset: Vec3, material: Material) -> Self {
        Self {
            specular: material.specular,
            basis: glam::Mat3::IDENTITY.to_cols_array(),
            offset_rough: offset.extend(material.roughness).to_array(),
            base_metal: Vec3::from(material.base)
                .extend(material.metallic)
                .to_array(),
        }
    }
}

fn pipeline(
    device: &w::Device,
    shader: &w::ShaderModule,
    entries: (&str, &str),
    target: w::ColorTargetState,
    buffers: &[Option<w::VertexBufferLayout>],
    depth_stencil: Option<w::DepthStencilState>,
) -> w::RenderPipeline {
    let (vertex, fragment) = entries;
    device.create_render_pipeline(&w::RenderPipelineDescriptor {
        label: Some(fragment),
        layout: None,
        vertex: w::VertexState {
            module: shader,
            entry_point: Some(vertex),
            compilation_options: Default::default(),
            buffers,
        },
        primitive: w::PrimitiveState::default(),
        depth_stencil,
        multisample: Default::default(),
        fragment: Some(w::FragmentState {
            module: shader,
            entry_point: Some(fragment),
            compilation_options: Default::default(),
            targets: &[Some(target)],
        }),
        multiview_mask: None,
        cache: None,
    })
}
fn bind(
    device: &w::Device,
    pipeline: &w::RenderPipeline,
    group: u32,
    resource: w::BindingResource,
) -> w::BindGroup {
    device.create_bind_group(&w::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(group),
        entries: &[w::BindGroupEntry {
            binding: 0,
            resource,
        }],
    })
}
pub struct Targets {
    /// Active extent at the top left of the shared color and depth attachments.
    pub viewport: [u32; 2],
    pub color: w::TextureView,
    depth: w::TextureView,
}
impl Targets {
    const BACKGROUND: w::Color = w::Color {
        r: 0.024,
        g: 0.031,
        b: 0.044,
        a: 1.0,
    };

    pub fn new(device: &w::Device, size: [u32; 2]) -> Self {
        Self::from_textures(Self::textures(device, size, false))
    }
    /// Let the host check allocation before creating views on either image.
    pub fn textures(device: &w::Device, size: [u32; 2], copy: bool) -> [w::Texture; 2] {
        use w::TextureUsages as U;
        let mut usage = U::RENDER_ATTACHMENT | U::TEXTURE_BINDING;
        if copy {
            usage |= U::COPY_SRC;
        }
        [
            texture(device, size, HDR, usage),
            texture(device, size, DEPTH, U::RENDER_ATTACHMENT),
        ]
    }
    pub fn from_textures([color, depth]: [w::Texture; 2]) -> Self {
        Self {
            viewport: [color.width(), color.height()],
            color: color.create_view(&Default::default()),
            depth: depth.create_view(&Default::default()),
        }
    }
}
// The development profile keeps the small global list in the view uniform.
// Local lights have different, spatial selection semantics.
pub const DIRECTIONAL_LIMIT: usize = 4;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
struct Directional {
    toward: [f32; 3],
    _pad: u32,
    radiance: [f32; 3],
    _pad2: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct Lights {
    ambient: [f32; 3],
    count: u32,
    suns: [Directional; DIRECTIONAL_LIMIT],
}

impl Lights {
    pub fn direct(toward: Vec3) -> Self {
        let mut lights = Self::default();
        lights.add_directional(toward, Vec3::splat(3.5)).unwrap();
        lights
    }

    pub fn daylight(rotation: glam::Mat3) -> Self {
        // Keep the forms of opposite faces readable as the camera turns.
        let mut lights = Self::direct(rotation * Vec3::new(2., 6., 4.));
        lights
            .add_directional(
                rotation * Vec3::new(-4., 2., -0.5),
                Vec3::new(0.68, 0.76, 0.9),
            )
            .unwrap();
        lights.ambient = [0.10, 0.12, 0.15];
        lights
    }

    pub fn add_ambient(&mut self, color: Vec3) {
        self.ambient = (Vec3::from(self.ambient) + color).to_array();
    }

    pub fn add_directional(&mut self, toward: Vec3, radiance: Vec3) -> Option<()> {
        let sun = self.suns.get_mut(self.count as usize)?;
        sun.toward = toward.try_normalize()?.to_array();
        sun.radiance = radiance.to_array();
        self.count += 1;
        Some(())
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Frame {
    clip: [f32; 16],
    eye: [f32; 3],
    joints: u32,
    mode: u32,
    local_words: u32,
    _pad: [u32; 2],
    lights: Lights,
}

pub struct MeshView {
    pub clip: Mat4,
    pub eye: Vec3,
    pub lights: Lights,
    pub lit: bool,
}
/// A project preview can read the bind pose directly, skipping joint attributes.
#[derive(Clone, Copy)]
pub enum Skinning {
    Static,
    BindPose,
    Animated,
}

#[derive(Clone, PartialEq)]
pub struct MeshRenderer(w::RenderPipeline);

/// An installation's variants all use the same shader and target formats.
/// The selected entry points and stride uniquely determine the vertex layout.
pub struct MeshPipelines<'a> {
    device: &'a w::Device,
    shader: Option<w::ShaderModule>,
    variants: std::collections::BTreeMap<(&'static str, &'static str, u64), MeshRenderer>,
}

impl<'a> MeshPipelines<'a> {
    pub fn new(device: &'a w::Device) -> Self {
        Self {
            device,
            shader: None,
            variants: Default::default(),
        }
    }

    pub fn variant_count(&self) -> usize {
        self.variants.len()
    }

    /// XYZ or XYZ followed by four joint indices and weights.
    pub fn positions(&mut self, geometry: Geometry<'_>, skin: Skinning) -> (MeshRenderer, Mesh) {
        let attributes = w::vertex_attr_array![0=>Float32x3,4=>Uint32x4,5=>Float32x4];
        let renderer = match skin {
            Skinning::Static => {
                self.with_layout(("position_only", "fragment"), 12, &attributes[..1])
            }
            Skinning::BindPose => {
                self.with_layout(("position_only", "fragment"), 44, &attributes[..1])
            }
            Skinning::Animated => self.with_layout(("skinned", "fragment"), 44, &attributes),
        };
        (renderer, Mesh::buffers(self.device, geometry))
    }
    /// Little-endian XYZ and normal, with u32 triangle indices.
    pub fn smooth(&mut self, geometry: Geometry<'_>) -> (MeshRenderer, Mesh) {
        const STRIDE: usize = 24;
        let renderer = self.with_layout(
            ("vertex", "fragment"),
            STRIDE as u64,
            &w::vertex_attr_array![0=>Float32x3,1=>Float32x3],
        );
        (renderer, Mesh::buffers(self.device, geometry))
    }
    /// One retained array. The host can fill it in several bounded transfers.
    pub fn material_image(&self, size: w::Extent3d) -> w::Texture {
        self.device.create_texture(&w::TextureDescriptor {
            label: Some("mesh images"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: w::TextureDimension::D2,
            format: w::TextureFormat::Rgba8Unorm,
            usage: w::TextureUsages::TEXTURE_BINDING | w::TextureUsages::COPY_DST,
            view_formats: &[w::TextureFormat::Rgba8UnormSrgb],
            texture_binding_view_dimension: None,
        })
    }

    /// Admitted XYZ, normal, UV, signed tangent, linear color and optional RGBA8 layers.
    pub fn surface(
        &mut self,
        geometry: Geometry<'_>,
        images: Option<Layers<'_>>,
        linear: bool,
        skin: Skinning,
    ) -> (MeshRenderer, Mesh) {
        let device = self.device;
        let mut mesh = Mesh::buffers(device, geometry);
        mesh.images = images.map(|source| match source {
            Layers::Shared(m) => {
                if linear {
                    mesh.filtered.clone_from(&m.filtered);
                }
                m.images.clone().expect("shared image layers")
            }
            Layers::Uploaded(image) => image.create_view(&w::TextureViewDescriptor {
                dimension: Some(w::TextureViewDimension::D2Array),
                ..Default::default()
            }),
        });
        let fragment = if let Some(view) = &mesh.images {
            if linear {
                // Hardware filters base RGB in linear space. The data maps
                // read the same allocation through the original UNORM view.
                mesh.filtered.get_or_insert_with(|| {
                    let color = view.texture().create_view(&w::TextureViewDescriptor {
                        dimension: Some(w::TextureViewDimension::D2Array),
                        format: Some(w::TextureFormat::Rgba8UnormSrgb),
                        ..Default::default()
                    });
                    let sampler = device.create_sampler(&w::SamplerDescriptor {
                        address_mode_u: w::AddressMode::Repeat,
                        address_mode_v: w::AddressMode::Repeat,
                        mag_filter: w::FilterMode::Linear,
                        min_filter: w::FilterMode::Linear,
                        ..Default::default()
                    });
                    (color, sampler)
                });
                "filtered"
            } else {
                "mapped"
            }
        } else {
            "fragment"
        };
        let attributes = w::vertex_attr_array![0=>Float32x3,1=>Float32x3,7=>Float32x2,8=>Float32x4,9=>Float32x4,4=>Uint32x4,5=>Float32x4];
        let renderer = match skin {
            Skinning::Static => self.with_layout(("surface", fragment), 64, &attributes[..5]),
            Skinning::BindPose => self.with_layout(("surface", fragment), 96, &attributes[..5]),
            Skinning::Animated => self.with_layout(("skinned_surface", fragment), 96, &attributes),
        };
        (renderer, mesh)
    }
    fn with_layout(
        &mut self,
        entries: (&'static str, &'static str),
        array_stride: u64,
        attributes: &[w::VertexAttribute],
    ) -> MeshRenderer {
        let device = self.device;
        let shader = self
            .shader
            .get_or_insert_with(|| device.create_shader_module(w::include_wgsl!("mesh.wgsl")));
        let variant = self.variants.entry((entries.0, entries.1, array_stride));
        let create = || {
            let instance = w::vertex_attr_array![
                2=>Float32x4, 3=>Float32x4, 6=>Float32,
                10=>Float32x3, 11=>Float32x3, 12=>Float32x3
            ];
            // Read flags and the three emissive float bits as a single
            // attribute to stay within 16 locations even for a skinned mesh.
            let factors = w::vertex_attr_array![13=>Float32x4, 14=>Uint32x4, 15=>Uint32x4];
            MeshRenderer(pipeline(
                device,
                shader,
                entries,
                w::ColorTargetState {
                    format: HDR,
                    blend: Some(w::BlendState {
                        color: w::BlendState::ALPHA_BLENDING.color,
                        alpha: w::BlendComponent::REPLACE,
                    }),
                    write_mask: w::ColorWrites::ALL,
                },
                &[
                    w::VertexBufferLayout {
                        array_stride,
                        step_mode: w::VertexStepMode::Vertex,
                        attributes,
                    },
                    w::VertexBufferLayout {
                        array_stride: size_of::<Draw>() as u64,
                        step_mode: w::VertexStepMode::Instance,
                        attributes: &instance,
                    },
                    w::VertexBufferLayout {
                        array_stride: size_of::<Surface>() as u64,
                        step_mode: w::VertexStepMode::Instance,
                        attributes: &factors,
                    },
                ]
                .map(Some),
                Some(w::DepthStencilState {
                    format: DEPTH,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(w::CompareFunction::Less),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
            ))
        };
        variant.or_insert_with(create).clone()
    }
}

impl MeshRenderer {
    pub fn smooth(device: &w::Device, vertices: &[u8], indices: &[u8]) -> (Self, Mesh) {
        assert!(vertices.len().is_multiple_of(24) && indices.len().is_multiple_of(12));
        MeshPipelines::new(device).smooth(Geometry::Upload(vertices, indices))
    }

    /// Returns the number of indexed batches recorded (one bind group each).
    pub fn render(
        &self,
        device: &w::Device,
        encoder: &mut w::CommandEncoder,
        target: &Targets,
        view: MeshView,
        mesh: &Mesh,
        draws: &[Draw],
    ) -> usize {
        let mut pass = MeshPass::new(device, encoder, target, view);
        pass.draw(self, mesh, (draws, &[], &[]));
        pass.draws
    }
}

/// One forward pass per view. Only the instance data and its bindings
/// change between batches. Clear the attachments once and discard depth at the end.
pub struct MeshPass<'a> {
    pass: w::RenderPass<'a>,
    device: &'a w::Device,
    pipeline: Option<&'a MeshRenderer>,
    frame: Frame,
    uniform: Option<w::Buffer>,
    clusters: Option<w::Buffer>,
    palette: Option<(&'a [[f32; 16]], w::Buffer)>,
    pub draws: usize,
    pub pipeline_binds: usize,
    pub view_uploads: usize,
}

impl<'a> MeshPass<'a> {
    pub const VIEW_BYTES: usize = size_of::<Frame>();

    pub fn new(
        device: &'a w::Device,
        encoder: &'a mut w::CommandEncoder,
        target: &Targets,
        view: MeshView,
    ) -> Self {
        let mut pass = encoder.begin_render_pass(&w::RenderPassDescriptor {
            label: Some("AX forward"),
            color_attachments: &[Some(attachment(&target.color, Targets::BACKGROUND))],
            depth_stencil_attachment: Some(w::RenderPassDepthStencilAttachment {
                view: &target.depth,
                depth_ops: Some(w::Operations {
                    load: w::LoadOp::Clear(1.0),
                    store: w::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        let [w, h] = target.viewport;
        pass.set_viewport(0., 0., w as f32, h as f32, 0., 1.);
        let frame = Frame {
            clip: view.clip.to_cols_array(),
            eye: view.eye.to_array(),
            joints: 0,
            mode: u32::from(view.lit),
            local_words: 0,
            _pad: [0; 2],
            lights: view.lights,
        };
        Self {
            pass,
            device,
            pipeline: None,
            frame,
            uniform: None,
            clusters: None,
            palette: None,
            draws: 0,
            pipeline_binds: 0,
            view_uploads: 0,
        }
    }

    /// Upload once per view, independent of pipeline or palette switches.
    pub fn local_lights(&mut self, clusters: &Clusters) {
        debug_assert_eq!(self.draws, 0);
        self.frame.local_words = clusters.words;
        self.clusters = Some(buffer(
            self.device,
            "local lights and cluster masks",
            cast_slice(&clusters.data),
            w::BufferUsages::STORAGE,
        ));
    }

    /// Palettes are contiguous per instance, in draw order. A change in
    /// joint stride or surface mode is the only change to the view uniform.
    pub fn draw(
        &mut self,
        renderer: &'a MeshRenderer,
        mesh: &Mesh,
        (draws, palettes, surfaces): (&[Draw], &'a [[f32; 16]], &[Surface]),
    ) {
        if draws.is_empty() {
            return;
        }
        debug_assert!(palettes.len().is_multiple_of(draws.len()));
        debug_assert!(surfaces.is_empty() || surfaces.len() == draws.len());
        let device = self.device;
        let stride = (palettes.len() / draws.len()) as u32;
        let mode = if self.frame.mode == 0 {
            0
        } else if surfaces.is_empty() {
            1
        } else {
            2
        };
        if self.frame.joints != stride || self.frame.mode != mode {
            self.frame.joints = stride;
            self.frame.mode = mode;
            self.uniform = None;
        }
        let uniform = self.uniform.get_or_insert_with(|| {
            self.view_uploads += 1;
            buffer(
                device,
                "view and light",
                bytemuck::bytes_of(&self.frame),
                w::BufferUsages::UNIFORM | w::BufferUsages::STORAGE,
            )
        });
        let extra = (!surfaces.is_empty()).then(|| {
            buffer(
                device,
                "surface factors",
                cast_slice(surfaces),
                w::BufferUsages::VERTEX,
            )
        });
        let entry = |binding, resource| w::BindGroupEntry { binding, resource };
        let mut entries: [_; 6] = std::array::from_fn(|_| entry(0, uniform.as_entire_binding()));
        // A daylight-only view never reads the storage binding. Alias the
        // read-only uniform instead of allocating a dummy grid per pass.
        entries[1] = entry(
            5,
            self.clusters
                .as_ref()
                .unwrap_or(uniform)
                .as_entire_binding(),
        );
        let mut count = 2;
        if let Some(images) = &mesh.images {
            entries[count] = entry(2, w::BindingResource::TextureView(images));
            count += 1;
        }
        if let Some((color, sampler)) = &mesh.filtered {
            entries[count] = entry(3, w::BindingResource::TextureView(color));
            entries[count + 1] = entry(4, w::BindingResource::Sampler(sampler));
            count += 2;
        }
        if !palettes.is_empty() {
            // All parts borrow the same immutable palette for the pass lifetime.
            if self
                .palette
                .as_ref()
                .is_none_or(|(last, _)| !std::ptr::eq(*last, palettes))
            {
                self.palette = Some((
                    palettes,
                    buffer(
                        device,
                        "joint palettes",
                        cast_slice(palettes),
                        w::BufferUsages::STORAGE,
                    ),
                ));
            }
            let (_, poses) = self.palette.as_ref().unwrap();
            entries[count] = entry(1, poses.as_entire_binding());
            count += 1;
        }
        let group = device.create_bind_group(&w::BindGroupDescriptor {
            label: Some("mesh view"),
            layout: &renderer.0.get_bind_group_layout(0),
            entries: &entries[..count],
        });
        let instances = buffer(
            device,
            "frame-local draws",
            cast_slice(draws),
            w::BufferUsages::VERTEX,
        );
        let pass = &mut self.pass;
        if self.pipeline != Some(renderer) {
            pass.set_pipeline(&renderer.0);
            self.pipeline = Some(renderer);
            self.pipeline_binds += 1;
        }
        pass.set_bind_group(0, &group, &[]);
        pass.set_vertex_buffer(0, mesh.vertices.slice(..));
        pass.set_vertex_buffer(1, instances.slice(..));
        // The default mode ignores these attributes. Reuse the larger draw
        // stream to satisfy the vertex layout without uploading defaults.
        const { assert!(size_of::<Draw>() >= size_of::<Surface>()) };
        pass.set_vertex_buffer(2, extra.as_ref().unwrap_or(&instances).slice(..));
        pass.set_index_buffer(mesh.indices.slice(..), w::IndexFormat::Uint32);
        pass.draw_indexed(0..mesh.count, 0, 0..draws.len().try_into().unwrap());
        self.draws += 1;
    }
}
pub fn attachment(view: &w::TextureView, clear: w::Color) -> w::RenderPassColorAttachment<'_> {
    w::RenderPassColorAttachment {
        view,
        depth_slice: None,
        resolve_target: None,
        ops: w::Operations {
            load: w::LoadOp::Clear(clear),
            store: w::StoreOp::Store,
        },
    }
}
/// Present a linear HDR scene or a display-referred UI image to an sRGB surface.
pub struct Blit(w::RenderPipeline);
impl Blit {
    pub fn new(device: &w::Device, format: w::TextureFormat, tone_map: bool) -> Self {
        let shader = device.create_shader_module(w::include_wgsl!("blit.wgsl"));
        Self(pipeline(
            device,
            &shader,
            ("vertex", if tone_map { "tonemap" } else { "display" }),
            format.into(),
            &[],
            None,
        ))
    }
    /// Two normalized rectangles (left, top, right, bottom), display then source.
    pub const REGION_BYTES: usize = size_of::<[[f32; 4]; 2]>();
    pub fn regions(device: &w::Device, format: w::TextureFormat) -> Self {
        let shader = device.create_shader_module(w::include_wgsl!("blit.wgsl"));
        Self(pipeline(
            device,
            &shader,
            ("region", "display"),
            format.into(),
            &[Some(w::VertexBufferLayout {
                array_stride: Self::REGION_BYTES as u64,
                step_mode: w::VertexStepMode::Instance,
                attributes: &w::vertex_attr_array![0 => Float32x4, 1 => Float32x4],
            })],
            None,
        ))
    }
    pub fn draw_regions(&self, pass: &mut w::RenderPass, source: &w::BindGroup, edges: &w::Buffer) {
        pass.set_pipeline(&self.0);
        pass.set_bind_group(0, source, &[]);
        pass.set_vertex_buffer(0, edges.slice(..));
        pass.draw(0..6, 0..(edges.size() / Self::REGION_BYTES as u64) as u32);
    }
    pub fn source(&self, device: &w::Device, image: &w::TextureView) -> w::BindGroup {
        bind(device, &self.0, 0, w::BindingResource::TextureView(image))
    }
    pub fn draw(&self, pass: &mut w::RenderPass, source: &w::BindGroup, rect: [f32; 4]) {
        let [x, y, w, h] = rect;
        pass.set_viewport(x, y, w, h, 0., 1.);
        pass.set_pipeline(&self.0);
        pass.set_bind_group(0, source, &[]);
        pass.draw(0..3, 0..1);
    }
}
