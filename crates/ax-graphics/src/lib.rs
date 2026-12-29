//! Host-owned forward rendering and display composition. No cartridge GPU API.
pub mod canvas;
mod clusters;
pub mod screen;
mod shadows;
pub mod sky;
pub mod surface;
pub use clusters::{Clusters, LOCAL_LIGHT_LIMIT, LocalLight};
pub use shadows::{SHADOW_LIMIT, ShadowLight, ShadowMaps, ShadowProjection, ShadowViews};
pub mod display;
use bytemuck::{Pod, Zeroable, cast_slice};
use glam::{Mat4, Vec3};
use std::sync::Arc;
use wgpu::{self as w, util::DeviceExt};

pub const HDR: w::TextureFormat = w::TextureFormat::Rgba16Float;
pub const DEPTH: w::TextureFormat = w::TextureFormat::Depth24Plus;

pub fn texture(
    device: &w::Device,
    size: [u32; 2],
    format: w::TextureFormat,
    usage: w::TextureUsages,
) -> w::Texture {
    sampled_texture(device, size, format, usage, 1)
}

fn sampled_texture(
    device: &w::Device,
    size: [u32; 2],
    format: w::TextureFormat,
    usage: w::TextureUsages,
    sample_count: u32,
) -> w::Texture {
    device.create_texture(&w::TextureDescriptor {
        label: None,
        size: w::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count,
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
    images: Option<SurfaceImages>,
    uniform: Option<MaterialBinding>,
    pub imported: Option<(Material, Surface)>,
}

// Retain map selections with the binding. The host releases the
// source material and pixels once the installation is ready.
#[derive(PartialEq)]
struct MaterialBinding {
    buffer: w::Buffer,
    specular: [u32; 2],
}

// The sampler belongs to the finish. Two draws can instance together
// only when both texture views and the sampling rules agree.
#[derive(PartialEq)]
struct SurfaceImages {
    // One array for equal sizes or one single-layer view per native grid.
    views: Arc<[ImageViews]>,
    sampler: w::Sampler,
    filtered: bool,
}

/// Both interpretations of one physical RGBA8 grid or array. A material
/// can borrow a single slice of a previously uploaded array.
#[derive(Clone, PartialEq)]
pub struct ImageViews {
    layers: u32,
    data: w::TextureView,
    color: w::TextureView,
}

impl ImageViews {
    pub fn new(image: w::Texture) -> Self {
        Self::range(&image, 0, image.depth_or_array_layers())
    }

    fn range(image: &w::Texture, first: u32, layers: u32) -> Self {
        let view = |format| {
            image.create_view(&w::TextureViewDescriptor {
                dimension: Some(w::TextureViewDimension::D2Array),
                base_array_layer: first,
                array_layer_count: Some(layers),
                format,
                ..Default::default()
            })
        };
        Self {
            layers,
            data: view(None),
            color: view(Some(w::TextureFormat::Rgba8UnormSrgb)),
        }
    }
}

/// Raw vertex and index data can be shared independently of materials.
pub enum Geometry<'a> {
    Upload(&'a [u8], &'a [u8]),
    Shared(&'a Mesh),
}

pub enum Layers<'a> {
    Views(Vec<ImageViews>),
    Shared(&'a Mesh),
}

impl Mesh {
    pub fn material(&self) -> (Material, Surface) {
        self.imported
            .unwrap_or_else(|| (Material::new([1.; 3], 0.8, 0.).unwrap(), Surface::default()))
    }
    /// The bound array includes layers shared from another finish.
    pub fn assigned_maps(&self) -> usize {
        self.material().1.assigned_maps()
            + self.uniform.as_ref().map_or(0, |u| {
                u.specular.into_iter().filter(|&layer| layer != 0).count()
            })
    }

    pub fn image_layers(&self) -> u32 {
        self.images.as_ref().map_or(0, |images| {
            if images.views.len() == 1 {
                images.views[0].layers
            } else {
                images.views.len() as u32
            }
        })
    }

    pub fn image_layer(&self, layer: usize) -> ImageViews {
        let views = &self.images.as_ref().expect("validated image owner").views;
        if views.len() == 1 && views[0].layers > 1 {
            ImageViews::range(views[0].data.texture(), layer as u32, 1)
        } else {
            views[layer].clone()
        }
    }

    // A single array can select any layer per instance. Separate views need
    // a binding change only when a draw selects another physical texture.
    pub fn texture_indices(&self, surface: Surface) -> [u8; 6] {
        if self.images.as_ref().is_none_or(|i| i.views.len() == 1) {
            return [0; 6];
        }
        let [base, orm, normal, emissive] = surface.maps.map(|id| id as u8);
        [
            base,
            orm,
            normal,
            emissive,
            surface.glass(),
            surface.occlusion(),
        ]
        .map(|id| id.saturating_sub(1))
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
            && self.uniform == other.uniform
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
            uniform: None,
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
    // Two pairs per Uint32 lane in mesh.wgsl, sharing one vertex location.
    pub maps: [u16; 4],
    /// Top-left pixel x, y, width, height. All zeros keep the authored UVs.
    pub source: [u16; 4],
    pub flags: u32,
    /// Authored linear light, independent of base color and vertex tint.
    pub emissive: [f32; 3],
}

impl Surface {
    pub const VERTEX_COLOR: u32 = 1;
    pub const FRONT_ONLY: u32 = 2;
    pub const DOUBLE_SIDED: u32 = 4;
    pub const MASK: u32 = 8;
    pub const ADDITIVE: u32 = 16;
    /// The draw uses this mesh's authored coordinates and reflectance.
    pub const AUTHORED: u32 = 32;
    pub const UNLIT: u32 = 64;
    /// The selected geometry has unit alpha at every vertex.
    pub const OPAQUE_VERTICES: u32 = 128;

    // Low byte is the mode, then two material layer IDs (at most eight),
    // then the UNORM16 transmission weight. No extra vertex location.
    pub fn set_extra_maps(&mut self, transmission: f32, glass: u32, occlusion: u32) {
        self.flags = (self.flags & 255)
            | (glass << 8)
            | (occlusion << 12)
            | (((transmission * 65535.).round() as u32) << 16);
    }

    fn glass(self) -> u8 {
        ((self.flags >> 8) & 15) as u8
    }
    fn occlusion(self) -> u8 {
        ((self.flags >> 12) & 15) as u8
    }

    /// Logical texture slots, including transmission even on a shared layer.
    pub fn assigned_maps(self) -> usize {
        self.maps.into_iter().filter(|&id| id != 0).count()
            + usize::from(self.glass() != 0)
            + usize::from(self.occlusion() != 0)
    }

    pub fn transmits(self) -> bool {
        self.flags >> 16 != 0
    }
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
    target: impl Into<Option<w::ColorTargetState>>,
    buffers: &[Option<w::VertexBufferLayout>],
    depth_stencil: Option<w::DepthStencilState>,
) -> w::RenderPipeline {
    specialized_pipeline(
        device,
        shader,
        entries,
        target,
        buffers,
        depth_stencil,
        (&[], 1),
    )
}

fn specialized_pipeline(
    device: &w::Device,
    shader: &w::ShaderModule,
    entries: (&str, &str),
    target: impl Into<Option<w::ColorTargetState>>,
    buffers: &[Option<w::VertexBufferLayout>],
    depth_stencil: Option<w::DepthStencilState>,
    (constants, count): (&[(&str, f64)], u32),
) -> w::RenderPipeline {
    let (vertex, fragment) = entries;
    let targets = [target.into()];
    device.create_render_pipeline(&w::RenderPipelineDescriptor {
        label: Some(fragment),
        layout: None,
        vertex: w::VertexState {
            module: shader,
            entry_point: Some(vertex),
            compilation_options: w::PipelineCompilationOptions {
                // Only the depth pass uses light-relative vertices.
                constants: if targets[0].is_none() {
                    &[("casting", 1.)]
                } else {
                    &[]
                },
                ..Default::default()
            },
            buffers,
        },
        primitive: w::PrimitiveState::default(),
        depth_stencil,
        multisample: w::MultisampleState {
            count,
            ..Default::default()
        },
        fragment: Some(w::FragmentState {
            module: shader,
            entry_point: Some(fragment),
            compilation_options: w::PipelineCompilationOptions {
                constants,
                ..Default::default()
            },
            targets: if targets[0].is_some() { &targets } else { &[] },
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
    multisample: Option<w::TextureView>,
    depth: w::TextureView,
    backdrop: Option<w::TextureView>,
}

pub struct SceneTextures {
    color: w::Texture,
    multisample: Option<w::Texture>,
    depth: w::Texture,
    backdrop: Option<w::Texture>,
}

impl Targets {
    const BACKGROUND: w::Color = w::Color {
        r: 0.024,
        g: 0.031,
        b: 0.044,
        a: 1.0,
    };

    pub fn new(device: &w::Device, size: [u32; 2]) -> Self {
        Self::from_textures(Self::textures(device, size, false, false, 1))
    }
    pub fn has_backdrop(&self) -> bool {
        self.backdrop.is_some()
    }
    pub fn samples(&self) -> u32 {
        self.depth.texture().sample_count()
    }

    pub fn bytes_per_pixel(glass: bool) -> usize {
        Self::scene_bytes_per_pixel(glass, 1)
    }

    /// HDR and depth per sample, plus one resolve and an optional glass copy.
    pub fn scene_bytes_per_pixel(glass: bool, samples: u32) -> usize {
        12 * samples as usize + 8 * usize::from(samples > 1) + 8 * usize::from(glass)
    }
    /// Let the host check allocation before creating views on these images.
    pub fn textures(
        device: &w::Device,
        size: [u32; 2],
        copy: bool,
        glass: bool,
        samples: u32,
    ) -> SceneTextures {
        use w::TextureUsages as U;
        let mut usage = U::RENDER_ATTACHMENT | U::TEXTURE_BINDING;
        if copy || glass {
            usage |= U::COPY_SRC;
        }
        let attachment =
            |format| sampled_texture(device, size, format, U::RENDER_ATTACHMENT, samples);
        SceneTextures {
            color: texture(device, size, HDR, usage),
            multisample: (samples > 1).then(|| attachment(HDR)),
            depth: attachment(DEPTH),
            backdrop: glass.then(|| texture(device, size, HDR, U::COPY_DST | U::TEXTURE_BINDING)),
        }
    }
    pub fn from_textures(
        SceneTextures {
            color,
            multisample,
            depth,
            backdrop,
        }: SceneTextures,
    ) -> Self {
        Self {
            viewport: [color.width(), color.height()],
            color: color.create_view(&Default::default()),
            multisample: multisample.map(|t| t.create_view(&Default::default())),
            depth: depth.create_view(&Default::default()),
            backdrop: backdrop.map(|t| t.create_view(&Default::default())),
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
    sky_rgb: [f32; 3],
    sky_id: u32,
    sky_rotation: [f32; 2],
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

    pub fn sky(&mut self, index: usize, yaw: f32, radiance: Vec3) {
        self.sky_rgb = radiance.to_array();
        self.sky_id = index as u32 + 1;
        let (s, c) = yaw.sin_cos();
        self.sky_rotation = [s, c];
    }

    pub fn sky_index(&self) -> Option<usize> {
        self.sky_id.checked_sub(1).map(|i| i as usize)
    }

    pub fn add_ambient(&mut self, color: Vec3) {
        self.ambient = (Vec3::from(self.ambient) + color).to_array();
    }

    pub fn directional_count(&self) -> usize {
        self.count as usize
    }

    pub fn add_directional(&mut self, toward: Vec3, radiance: Vec3) -> Option<usize> {
        let index = self.count as usize;
        let sun = self.suns.get_mut(index)?;
        sun.toward = toward.try_normalize()?.to_array();
        sun.radiance = radiance.to_array();
        self.count += 1;
        Some(index)
    }
}

/// Linear RGB24 and the clear and fully obscured distances in metres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fog {
    pub color: u32,
    pub start: f32,
    pub finish: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Frame {
    clip: [f32; 16],
    eye: [f32; 3],
    joints: u32,
    mode: u32,
    local_words: u32,
    shadow_start: u32,
    viewport: u32,
    fog_range: [f32; 2],
    sky_rotation: [f32; 2],
    ambient: [f32; 3],
    count: u32,
    sky_rgb: [f32; 3],
    // The shader only needs sky presence. Keep it in bit zero and the
    // linear fog color in the upper 24 bits, away from both loop bounds.
    sky_fog: u32,
    suns: [Directional; DIRECTIONAL_LIMIT],
}

#[derive(Clone, Copy)]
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

// Only a window requesting supported MSAA needs a second pipeline. Keep
// the native 1x path available across allocation failures and resizes.
#[derive(PartialEq)]
struct ScenePipeline {
    single: w::RenderPipeline,
    multi: Option<w::RenderPipeline>,
}

impl ScenePipeline {
    fn new(samples: u32, make: impl Fn(u32) -> w::RenderPipeline) -> Self {
        Self {
            single: make(1),
            multi: (samples > 1).then(|| make(samples)),
        }
    }

    fn get(&self, multisampled: bool) -> &w::RenderPipeline {
        if multisampled {
            self.multi.as_ref().expect("installed MSAA pipeline")
        } else {
            &self.single
        }
    }
}

#[derive(Clone, PartialEq)]
pub struct MeshRenderer {
    layout: MeshLayout,
    color: Arc<[ScenePipeline; 2]>,
    caster: w::RenderPipeline,
    bindings: ForwardBindings,
}

#[derive(Clone, PartialEq)]
struct ForwardBindings {
    unshadowed: w::TextureView,
    compare: w::Sampler,
    empty_sky: w::TextureView,
    empty_scene: w::TextureView,
    linear: w::Sampler,
}

// Keep one forward layout across views. Missing maps bind tiny unread defaults.
fn program(device: &w::Device) -> (w::ShaderModule, ForwardBindings) {
    let shader = device.create_shader_module(w::ShaderModuleDescriptor {
        label: Some("mesh.wgsl"),
        source: w::ShaderSource::Wgsl(concat!(include_str!("mesh.wgsl"), include_str!("surface/standard.wgsl"),
            "\nconst ax_painted = false;\nfn ax_paint(s: MeshVertex, p: Paint) -> Paint { return p; }\n"
        ).into()),
    });
    let unshadowed = ShadowMaps::array(&ShadowMaps::texture(device, 1, 1));
    let compare = device.create_sampler(&w::SamplerDescriptor {
        compare: Some(w::CompareFunction::LessEqual),
        min_filter: w::FilterMode::Linear,
        mag_filter: w::FilterMode::Linear,
        ..Default::default()
    });
    let empty = sky::texture(device, 1, 1);
    let empty_sky = sky::cube(&empty);
    let empty_scene = empty.create_view(&w::TextureViewDescriptor {
        dimension: Some(w::TextureViewDimension::D2),
        array_layer_count: Some(1),
        ..Default::default()
    });
    let linear = device.create_sampler(&w::SamplerDescriptor {
        min_filter: w::FilterMode::Linear,
        mag_filter: w::FilterMode::Linear,
        mipmap_filter: w::MipmapFilterMode::Linear,
        ..Default::default()
    });
    (
        shader,
        ForwardBindings {
            unshadowed,
            compare,
            empty_sky,
            empty_scene,
            linear,
        },
    )
}

/// Optional immutable material data. Keep the ordinary draw record unchanged.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct MaterialUniform {
    pub uv: [[[f32; 4]; 2]; 8],
    pub specular: [f32; 4],
    pub specular_maps: [u32; 2],
    pub normal_scale: f32,
    pub occlusion_strength: f32,
}

/// Shader entry points and vertex stride shared by all meshes of a layout.
#[derive(Clone, Copy, Eq, PartialEq, Ord, PartialOrd)]
pub struct MeshLayout(&'static str, &'static str, u64);

impl MeshLayout {
    pub fn smooth(authored: bool) -> Self {
        let fragment = if authored {
            "authored_solid"
        } else {
            "fragment"
        };
        Self("vertex", fragment, 24)
    }

    pub fn surface(images: bool, linear: [bool; 2], authored: bool, skin: Skinning) -> Self {
        let fragment = match (images, authored, linear == [false; 2]) {
            (false, false, _) => "fragment",
            (false, true, _) => "authored_solid",
            (true, false, true) => "nearest",
            (true, false, false) => "mapped",
            (true, true, true) => "nearest_uv",
            (true, true, false) => "mapped_uv",
        };
        match skin {
            Skinning::Static => Self("textured", fragment, 64),
            Skinning::BindPose => Self("textured", fragment, 96),
            Skinning::Animated => Self("skinned_surface", fragment, 96),
        }
    }
}

/// An installation's variants all use the same shader and target formats.
pub struct MeshPipelines<'a> {
    device: &'a w::Device,
    samples: u32,
    shader: Option<(w::ShaderModule, ForwardBindings)>,
    samplers: std::collections::BTreeMap<[bool; 2], w::Sampler>,
    materials: std::collections::BTreeMap<[[u32; 4]; 18], w::Buffer>,
    variants: std::collections::BTreeMap<MeshLayout, MeshRenderer>,
    glass: Option<std::collections::BTreeSet<MeshLayout>>,
}

impl<'a> MeshPipelines<'a> {
    pub fn new(device: &'a w::Device) -> Self {
        Self {
            device,
            samples: 1,
            shader: None,
            samplers: Default::default(),
            materials: Default::default(),
            variants: Default::default(),
            glass: None,
        }
    }

    /// Install one pipeline set per layout, including glass if any of its
    /// materials can transmit. Standalone callers of new retain dynamic use.
    pub fn for_installation(
        device: &'a w::Device,
        glass: std::collections::BTreeSet<MeshLayout>,
    ) -> Self {
        Self {
            glass: Some(glass),
            ..Self::new(device)
        }
    }

    pub fn variant_count(&self) -> usize {
        self.variants.len()
    }

    pub fn with_samples(mut self, samples: u32) -> Self {
        assert!(self.variants.is_empty());
        self.samples = samples;
        self
    }

    pub fn material_bytes(&self) -> usize {
        self.materials.len() * size_of::<MaterialUniform>()
    }

    fn uniform(&mut self, data: &MaterialUniform) -> MaterialBinding {
        let buffer = self
            .materials
            .entry(bytemuck::cast(*data))
            .or_insert_with(|| {
                buffer(
                    self.device,
                    "mesh material",
                    bytemuck::bytes_of(data),
                    w::BufferUsages::UNIFORM,
                )
            })
            .clone();
        MaterialBinding {
            buffer,
            specular: data.specular_maps,
        }
    }

    /// XYZ or XYZ followed by four joint indices and weights.
    pub fn positions(&mut self, geometry: Geometry<'_>, skin: Skinning) -> (MeshRenderer, Mesh) {
        let layout = match skin {
            Skinning::Static => MeshLayout("position_only", "fragment", 12),
            Skinning::BindPose => MeshLayout("position_only", "fragment", 44),
            Skinning::Animated => MeshLayout("skinned", "fragment", 44),
        };
        (
            self.with_layout(layout),
            Mesh::buffers(self.device, geometry),
        )
    }
    /// Little-endian XYZ and normal, with u32 triangle indices.
    pub fn smooth(
        &mut self,
        geometry: Geometry<'_>,
        data: Option<&MaterialUniform>,
    ) -> (MeshRenderer, Mesh) {
        let mut mesh = Mesh::buffers(self.device, geometry);
        mesh.uniform = data.map(|m| self.uniform(m));
        let renderer = self.with_layout(MeshLayout::smooth(data.is_some()));
        (renderer, mesh)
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
        linear: [bool; 2],
        material: Option<&MaterialUniform>,
        skin: Skinning,
    ) -> (MeshRenderer, Mesh) {
        let device = self.device;
        let mut mesh = Mesh::buffers(device, geometry);
        mesh.uniform = material.map(|m| self.uniform(m));
        mesh.images = images.map(|source| {
            let views = match source {
                Layers::Shared(m) => {
                    Arc::clone(&m.images.as_ref().expect("shared image layers").views)
                }
                Layers::Views(views) => views.into(),
            };
            let sampler = self.samplers.entry(linear).or_insert_with(|| {
                let [mag_filter, min_filter] = linear.map(|smooth| {
                    if smooth {
                        w::FilterMode::Linear
                    } else {
                        w::FilterMode::Nearest
                    }
                });
                device.create_sampler(&w::SamplerDescriptor {
                    address_mode_u: w::AddressMode::Repeat,
                    address_mode_v: w::AddressMode::Repeat,
                    mag_filter,
                    min_filter,
                    ..Default::default()
                })
            });
            SurfaceImages {
                views,
                filtered: linear != [false; 2],
                sampler: sampler.clone(),
            }
        });
        let layout = MeshLayout::surface(mesh.images.is_some(), linear, material.is_some(), skin);
        (self.with_layout(layout), mesh)
    }

    fn with_layout(&mut self, layout: MeshLayout) -> MeshRenderer {
        let device = self.device;
        let (shader, bindings) = self.shader.get_or_insert_with(|| program(device));
        self.variants
            .entry(layout)
            .or_insert_with(|| {
                let glass = self.glass.as_ref().is_none_or(|set| set.contains(&layout));
                let color = [false, true].map(|blend| {
                    ScenePipeline::new(self.samples, |samples| {
                        layout.pipeline(device, shader, glass, Some((samples, blend)), false)
                    })
                });
                MeshRenderer {
                    layout,
                    color: Arc::new(color),
                    caster: layout.pipeline(device, shader, glass, None, false),
                    bindings: bindings.clone(),
                }
            })
            .clone()
    }
}

impl MeshLayout {
    // All ordinary and specialized draws read identical geometry and instance
    // streams. Only the fragment entry, blend, depth and sample state vary.
    fn pipeline(
        self,
        device: &w::Device,
        shader: &w::ShaderModule,
        glass: bool,
        color: Option<(u32, bool)>,
        custom: bool,
    ) -> w::RenderPipeline {
        let Self(vertex, fragment, array_stride) = self;
        let constants = if glass {
            &[][..]
        } else {
            &[("allows_transmission", 0.)][..]
        };
        let position = w::vertex_attr_array![0=>Float32x3,4=>Uint32x4,5=>Float32x4];
        let full = w::vertex_attr_array![0=>Float32x3,1=>Float32x3,7=>Float32x2,8=>Float32x4,9=>Float32x4,4=>Uint32x4,5=>Float32x4];
        let attributes = match vertex {
            "position_only" => &position[..1],
            "skinned" => &position[..],
            "vertex" => &full[..2],
            "textured" => &full[..5],
            "skinned_surface" => &full[..],
            _ => unreachable!(),
        };
        let instance = w::vertex_attr_array![
            2=>Float32x4, 3=>Float32x4, 6=>Float32,
            10=>Float32x3, 11=>Float32x3, 12=>Float32x3
        ];
        // Read flags and the three emissive float bits as a single
        // attribute to stay within 16 locations even for a skinned mesh.
        let factors = w::vertex_attr_array![13=>Float32x4, 14=>Uint32x4, 15=>Uint32x4];
        let buffers = [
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
        .map(Some);
        let mut depth = w::DepthStencilState {
            format: DEPTH,
            depth_write_enabled: Some(true),
            depth_compare: Some(w::CompareFunction::Less),
            stencil: Default::default(),
            bias: Default::default(),
        };
        if let Some((samples, blended)) = color {
            depth.depth_write_enabled = Some(!blended);
            return specialized_pipeline(
                device,
                shader,
                (vertex, fragment),
                w::ColorTargetState {
                    format: HDR,
                    blend: blended.then_some(w::BlendState {
                        color: w::BlendState::PREMULTIPLIED_ALPHA_BLENDING.color,
                        alpha: w::BlendComponent::REPLACE,
                    }),
                    write_mask: w::ColorWrites::ALL,
                },
                &buffers,
                Some(depth),
                (constants, samples),
            );
        }
        depth.bias = w::DepthBiasState {
            constant: 2,
            slope_scale: 1.5,
            clamp: 0.,
        };
        let cast = match (fragment, custom) {
            ("fragment" | "authored_solid", false) => "cast_solid",
            ("nearest" | "mapped", false) => "cast_mapped",
            ("nearest_uv" | "mapped_uv", false) => "cast_uv",
            ("fragment", true) => "ax_solid",
            ("authored_solid", true) => "ax_authored",
            ("nearest", true) => "ax_nearest",
            ("mapped", true) => "ax_mapped",
            ("nearest_uv", true) => "ax_nearest_uv",
            ("mapped_uv", true) => "ax_mapped_uv",
            _ => unreachable!(),
        };
        specialized_pipeline(
            device,
            shader,
            (vertex, cast),
            None,
            &buffers,
            Some(depth),
            (constants, 1),
        )
    }
}

impl MeshRenderer {
    pub fn smooth(device: &w::Device, vertices: &[u8], indices: &[u8]) -> (Self, Mesh) {
        assert!(vertices.len().is_multiple_of(24) && indices.len().is_multiple_of(12));
        MeshPipelines::new(device).smooth(Geometry::Upload(vertices, indices), None)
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
        let mut pass = MeshPass::color(device, encoder, target, view, ViewLayers::default(), false);
        pass.draw(self, mesh, (draws, &[], &[]), MeshOrder::default());
        pass.finish().draws
    }
}

/// Coverage determines depth writes. Transmission independently requires
/// the scene behind the draw, even when coverage is fully opaque.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MeshOrder {
    pub depth: f64,
    pub blended: bool,
    pub transmission: bool,
    pub texture_indices: [u8; 6],
}

impl MeshOrder {
    fn queued(self) -> bool {
        self.transmission || self.blended
    }
}

#[derive(Clone, Copy, Default)]
pub struct ViewLayers {
    pub blended: usize,
    pub transmitting: usize,
    pub queued: usize,
}

impl ViewLayers {
    pub fn include(&mut self, order: MeshOrder) {
        self.blended += usize::from(order.blended);
        self.transmitting += usize::from(order.transmission);
        self.queued += usize::from(order.queued());
    }
}

/// Upload one view once, even when several lights and the viewer need it.
/// Consecutive parts of one model share the exact same sampled palette.
#[derive(Default)]
pub struct MeshStreams<'a> {
    draws: Option<w::Buffer>,
    surfaces: Option<w::Buffer>,
    remaining: std::ops::Range<u32>,
    stats: MeshStats,
    palette: Option<(&'a [[f32; 16]], w::Buffer)>,
}

#[derive(Clone)]
pub struct MeshBatch<'a> {
    order: MeshOrder,
    renderer: &'a MeshRenderer,
    mesh: &'a Mesh,
    effect: Option<&'a surface::Draw>,
    draws: w::Buffer,
    surfaces: Option<w::Buffer>,
    palette: Option<w::Buffer>,
    stride: u32,
    first: u32,
    count: u32,
}

impl<'a> MeshBatch<'a> {
    pub fn with_effect(mut self, effect: Option<&'a surface::Draw>) -> Self {
        self.effect = effect;
        self
    }

    fn color_pipeline(&self, multisampled: bool) -> &'a w::RenderPipeline {
        if let Some(color) = self.effect.and_then(|e| e.color.as_ref()) {
            return &color.pipeline;
        }
        self.renderer.color[usize::from(self.order.blended)].get(multisampled)
    }

    pub fn instance_count(&self) -> usize {
        self.count as usize
    }
}

impl<'a> MeshStreams<'a> {
    /// Upload the instances in submission order. Each batch takes its own
    /// contiguous slice so instance indices stay local to the joint palette.
    pub fn upload(&mut self, device: &w::Device, draws: &[Draw], surfaces: &[Surface]) {
        assert!(surfaces.is_empty() || surfaces.len() == draws.len());
        let vertices = |label, bytes: &[u8]| {
            (!bytes.is_empty()).then(|| buffer(device, label, bytes, w::BufferUsages::VERTEX))
        };
        self.draws = vertices("frame-local draws", cast_slice(draws));
        self.surfaces = vertices("surface factors", cast_slice(surfaces));
        self.remaining = 0..draws.len().try_into().unwrap();
        self.stats.uploaded_instances += draws.len();
        self.stats.upload_bytes += size_of_val(draws) + size_of_val(surfaces);
        self.stats.instance_buffers +=
            usize::from(self.draws.is_some()) + usize::from(self.surfaces.is_some());
    }

    pub fn batch<'m>(
        &mut self,
        device: &w::Device,
        renderer: &'m MeshRenderer,
        mesh: &'m Mesh,
        (instances, palettes): (usize, &'a [[f32; 16]]),
        order: MeshOrder,
    ) -> MeshBatch<'m> {
        assert!(instances != 0 && instances <= self.remaining.len());
        let first = self.remaining.start;
        let count = instances as u32;
        self.remaining.start += count;
        self.stats.batches += 1;
        debug_assert!(palettes.len().is_multiple_of(instances));
        let palette = (!palettes.is_empty()).then(|| {
            if self
                .palette
                .as_ref()
                .is_none_or(|(last, _)| !std::ptr::eq(*last, palettes))
            {
                self.stats.palette_buffers += 1;
                self.stats.palette_bytes += size_of_val(palettes);
                self.stats.upload_bytes += size_of_val(palettes);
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
            self.palette.as_ref().unwrap().1.clone()
        });
        MeshBatch {
            order,
            renderer,
            mesh,
            effect: None,
            palette,
            stride: (palettes.len() / instances) as u32,
            first,
            count,
            draws: self.draws.as_ref().unwrap().clone(),
            surfaces: self.surfaces.clone(),
        }
    }

    pub fn finish(self) -> MeshStats {
        debug_assert!(self.remaining.is_empty());
        self.stats
    }
}

// The view, lights, sky and shadow maps are fixed for a pass. Geometry
// and instance addresses are vertex bindings and can change independently.
#[derive(PartialEq)]
struct MeshBindings<'a> {
    pipeline: &'a w::RenderPipeline,
    images: Option<&'a SurfaceImages>,
    indices: [u8; 6],
    material: Option<&'a MaterialBinding>,
    transmission: bool,
    palette: Option<w::Buffer>,
}

// Prepare bindings in upload order, even when a transparent part needs to
// draw much later than the other parts sharing its animation palette.
struct Layer<'a> {
    sequence: usize,
    batch: MeshBatch<'a>,
    group: w::BindGroup,
}

#[derive(Default)]
pub struct MeshStats {
    pub uploaded_instances: usize,
    pub upload_bytes: usize,
    pub cluster_bytes: usize,
    pub palette_bytes: usize,
    pub shadow_bytes: usize,
    pub shadow_draws: usize,
    pub batches: usize,
    pub instance_buffers: usize,
    pub palette_buffers: usize,
    pub draws: usize,
    pub bind_groups: usize,
    pub pipeline_binds: usize,
    pub view_uploads: usize,
}

impl std::ops::AddAssign for MeshStats {
    fn add_assign(&mut self, pass: Self) {
        self.uploaded_instances += pass.uploaded_instances;
        self.upload_bytes += pass.upload_bytes;
        self.cluster_bytes += pass.cluster_bytes;
        self.palette_bytes += pass.palette_bytes;
        self.shadow_bytes += pass.shadow_bytes;
        self.shadow_draws += pass.shadow_draws;
        self.batches += pass.batches;
        self.instance_buffers += pass.instance_buffers;
        self.palette_buffers += pass.palette_buffers;
        self.draws += pass.draws;
        self.bind_groups += pass.bind_groups;
        self.pipeline_binds += pass.pipeline_binds;
        self.view_uploads += pass.view_uploads;
    }
}

/// Color and depth share the uploaded geometry and instance buffers.
#[must_use = "finish the pass to collect its draw statistics"]
pub struct MeshPass<'a, 'encoder> {
    pass: w::RenderPass<'encoder>,
    backdrop: Option<&'a w::TextureView>,
    device: &'a w::Device,
    pipeline: Option<w::RenderPipeline>,
    previous: Option<(MeshBindings<'a>, w::BindGroup)>,
    frame: Frame,
    uniform: Option<w::Buffer>,
    clusters: Option<w::Buffer>,
    caster: bool,
    multisampled: bool,
    maps: Option<&'a w::TextureView>,
    sky: Option<(&'a sky::Renderer, &'a w::TextureView)>,
    streams: MeshStreams<'a>,
    layers: Vec<Layer<'a>>,
    stats: MeshStats,
}

impl<'a, 'encoder> MeshPass<'a, 'encoder> {
    pub const VIEW_BYTES: usize = size_of::<Frame>();
    pub const LAYER_BYTES: usize = size_of::<Layer>();

    /// Keep opaque drawing, sky and blending in one pass unless a recorded
    /// finish samples the scene. Hold only queued bindings across the copy.
    pub fn forward<E>(
        device: &'a w::Device,
        encoder: &mut w::CommandEncoder,
        target: &'a Targets,
        view: MeshView,
        layers: ViewLayers,
        submit: impl FnOnce(&mut MeshPass<'a, '_>) -> Result<(), E>,
    ) -> Result<MeshStats, E> {
        let (layers, mut stats) = {
            let mut pass = MeshPass::color(device, encoder, target, view, layers, false);
            submit(&mut pass)?;
            pass.background();
            let mut queue = std::mem::take(&mut pass.layers);
            queue.sort_unstable_by(|a, b| {
                let (left, right) = (a.batch.order, b.batch.order);
                right
                    .depth
                    .partial_cmp(&left.depth)
                    .expect("finite layer depth")
                    .then(left.blended.cmp(&right.blended))
                    .then(a.sequence.cmp(&b.sequence))
            });
            // Include farther blended and additive light in the backdrop.
            // All panes in this view share one copy, including overlaps.
            let mut queue = queue.into_iter().peekable();
            while let Some(layer) = queue.next_if(|l| !l.batch.order.transmission) {
                pass.draw_layer(layer);
            }
            if queue.peek().is_none() {
                return Ok(pass.finish());
            }
            (queue, pass.finish())
        };
        let [width, height] = target.viewport;
        encoder.copy_texture_to_texture(
            target.color.texture().as_image_copy(),
            target
                .backdrop
                .as_ref()
                .expect("reserved glass backdrop")
                .texture()
                .as_image_copy(),
            w::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        let mut pass = MeshPass::color(device, encoder, target, view, ViewLayers::default(), true);
        for layer in layers {
            pass.draw_layer(layer);
        }
        stats += pass.finish();
        Ok(stats)
    }

    fn color(
        device: &'a w::Device,
        encoder: &'encoder mut w::CommandEncoder,
        target: &'a Targets,
        view: MeshView,
        layers: ViewLayers,
        resume: bool,
    ) -> Self {
        let mut color = attachment(
            target.multisample.as_ref().unwrap_or(&target.color),
            Targets::BACKGROUND,
        );
        if target.multisample.is_some() {
            color.resolve_target = Some(&target.color);
            // Glass reads the resolved copy but resumes from the individual
            // color and depth samples. The final pass only needs its resolve.
            if layers.transmitting == 0 {
                color.ops.store = w::StoreOp::Discard;
            }
        }
        if resume {
            color.ops.load = w::LoadOp::Load;
        }
        let mut pass = encoder.begin_render_pass(&w::RenderPassDescriptor {
            label: Some(if resume {
                "AX transmission and blend"
            } else {
                "AX forward"
            }),
            color_attachments: &[Some(color)],
            depth_stencil_attachment: Some(w::RenderPassDepthStencilAttachment {
                view: &target.depth,
                depth_ops: Some(w::Operations {
                    load: if resume {
                        w::LoadOp::Load
                    } else {
                        w::LoadOp::Clear(1.0)
                    },
                    store: if layers.transmitting != 0 {
                        w::StoreOp::Store
                    } else {
                        w::StoreOp::Discard
                    },
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        let [w, h] = target.viewport;
        pass.set_viewport(0., 0., w as f32, h as f32, 0., 1.);
        let mut pass = Self::begin(device, pass, view, false, layers.queued);
        pass.multisampled = target.multisample.is_some();
        if layers.transmitting != 0 {
            pass.backdrop = target.backdrop.as_ref();
            pass.frame.viewport = w | (h << 16);
        }
        pass
    }

    pub fn shadow(
        device: &'a w::Device,
        encoder: &'encoder mut w::CommandEncoder,
        maps: &ShadowMaps,
        layer: usize,
        projection: ShadowProjection,
    ) -> Self {
        let pass = encoder.begin_render_pass(&w::RenderPassDescriptor {
            label: Some("AX shadow"),
            color_attachments: &[],
            depth_stencil_attachment: Some(w::RenderPassDepthStencilAttachment {
                view: &maps.layers[layer],
                depth_ops: Some(w::Operations {
                    load: w::LoadOp::Clear(1.0),
                    store: w::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        Self::begin(
            device,
            pass,
            MeshView {
                clip: projection.clip,
                eye: projection.origin,
                lights: Lights::default(),
                lit: true,
            },
            true,
            0,
        )
    }

    fn begin(
        device: &'a w::Device,
        pass: w::RenderPass<'encoder>,
        view: MeshView,
        caster: bool,
        layers: usize,
    ) -> Self {
        let frame = Frame {
            clip: view.clip.to_cols_array(),
            eye: view.eye.to_array(),
            joints: 0,
            mode: u32::from(view.lit),
            local_words: 0,
            shadow_start: 0,
            viewport: 0,
            fog_range: [0.; 2],
            sky_rotation: view.lights.sky_rotation,
            ambient: view.lights.ambient,
            count: view.lights.count,
            sky_rgb: view.lights.sky_rgb,
            sky_fog: u32::from(view.lights.sky_index().is_some()),
            suns: view.lights.suns,
        };
        Self {
            pass,
            backdrop: None,
            device,
            frame,
            caster,
            multisampled: false,
            pipeline: None,
            previous: None,
            uniform: None,
            clusters: None,
            maps: None,
            sky: None,
            streams: MeshStreams::default(),
            layers: Vec::with_capacity(layers),
            stats: MeshStats::default(),
        }
    }

    /// Reuse the light buffer for the optional shadow transforms. The
    /// directional-only path needs no cluster masks.
    pub fn lighting(
        &mut self,
        clusters: Option<&Clusters>,
        shadows: Option<(&'a ShadowMaps, &ShadowViews)>,
        fog: Option<Fog>,
    ) {
        debug_assert_eq!(self.stats.draws, 0);
        self.previous = None;
        if let Some(fog) = fog {
            self.frame.sky_fog |= fog.color << 8;
            self.frame.fog_range = [fog.start, fog.finish];
        }
        let lights = clusters.map_or(&[][..], |clusters| {
            self.frame.local_words = clusters.words;
            clusters.data.as_slice()
        });
        let mut combined;
        let data = if let Some((maps, views)) = shadows {
            self.stats.shadow_bytes += views.bytes();
            self.maps = Some(&maps.sample);
            self.frame.shadow_start = lights.len() as u32 + 1;
            combined = Vec::with_capacity(lights.len() + views.bytes() / 16);
            combined.extend_from_slice(lights);
            views.append(&mut combined);
            combined.as_slice()
        } else {
            lights
        };
        if !data.is_empty() {
            self.stats.upload_bytes += size_of_val(data);
            self.stats.cluster_bytes += size_of_val(lights);
            self.clusters = Some(buffer(
                self.device,
                "light data",
                cast_slice(data),
                w::BufferUsages::STORAGE,
            ));
        }
    }

    pub fn draw(
        &mut self,
        renderer: &'a MeshRenderer,
        mesh: &'a Mesh,
        (draws, palettes, surfaces): (&[Draw], &'a [[f32; 16]], &[Surface]),
        order: MeshOrder,
    ) {
        if !draws.is_empty() {
            self.streams.upload(self.device, draws, surfaces);
            let run =
                self.streams
                    .batch(self.device, renderer, mesh, (draws.len(), palettes), order);
            self.submit(&run);
        }
    }

    pub fn submit(&mut self, batch: &MeshBatch<'a>) {
        self.submit_ranges(batch, std::iter::once(0..batch.count));
    }

    /// Reuse the color streams and one bind group for all casting spans.
    pub fn submit_casters(
        &mut self,
        batch: &MeshBatch<'a>,
        ranges: impl Iterator<Item = std::ops::Range<u32>>,
    ) {
        assert!(self.caster);
        let mut ranges = ranges.peekable();
        if ranges.peek().is_some() {
            self.submit_ranges(batch, ranges);
        }
    }

    fn submit_ranges(
        &mut self,
        batch: &MeshBatch<'a>,
        ranges: impl Iterator<Item = std::ops::Range<u32>>,
    ) {
        let MeshBatch {
            renderer,
            mesh,
            surfaces,
            palette,
            ..
        } = batch;
        let stride = batch.stride;
        let mode = if self.frame.mode == 0 {
            0
        } else if surfaces.is_none() {
            1
        } else {
            2
        };
        if self.frame.joints != stride || self.frame.mode != mode {
            self.frame.joints = stride;
            self.frame.mode = mode;
            self.uniform = None;
            self.previous = None;
        }
        self.prepare_uniform();
        let pipeline = if self.caster {
            batch
                .effect
                .and_then(|e| e.depth.as_ref())
                .map_or(&renderer.caster, |p| &p.pipeline)
        } else {
            batch.color_pipeline(self.multisampled)
        };
        let key = MeshBindings {
            pipeline,
            images: mesh.images.as_ref(),
            indices: batch.order.texture_indices,
            material: mesh
                .uniform
                .as_ref()
                .filter(|_| !self.caster || mesh.images.is_some() || pipeline != &renderer.caster),
            transmission: batch.order.transmission,
            palette: palette.clone(),
        };
        if self.previous.as_ref().is_none_or(|(last, _)| *last != key) {
            let group = self.bindings(&key, renderer);
            self.stats.bind_groups += 1;
            self.previous = Some((key, group));
        }
        let group = self.previous.as_ref().unwrap().1.clone();
        if !self.caster && batch.order.queued() {
            debug_assert!(self.layers.len() < self.layers.capacity());
            self.layers.push(Layer {
                sequence: self.layers.len(),
                batch: batch.clone(),
                group,
            });
        } else {
            self.issue(pipeline, &group, batch, ranges);
        }
    }

    fn bindings(&self, key: &MeshBindings<'a>, renderer: &MeshRenderer) -> w::BindGroup {
        let uniform = self.uniform.as_ref().unwrap();
        let entry = |binding, resource| w::BindGroupEntry { binding, resource };
        let mut entries: [_; 18] = std::array::from_fn(|_| entry(0, uniform.as_entire_binding()));
        let mut count = 1;
        if !self.caster {
            // Without lights alias the unread storage binding to the uniform.
            entries[1] = entry(
                5,
                self.clusters
                    .as_ref()
                    .unwrap_or(uniform)
                    .as_entire_binding(),
            );
            entries[2] = entry(
                6,
                w::BindingResource::TextureView(self.maps.unwrap_or(&renderer.bindings.unshadowed)),
            );
            entries[3] = entry(7, w::BindingResource::Sampler(&renderer.bindings.compare));
            let cube = self
                .sky
                .map_or(&renderer.bindings.empty_sky, |(_, view)| view);
            entries[4] = entry(8, w::BindingResource::TextureView(cube));
            entries[5] = entry(9, w::BindingResource::Sampler(&renderer.bindings.linear));
            entries[6] = entry(
                10,
                w::BindingResource::TextureView(if key.transmission {
                    self.backdrop.expect("queued glass backdrop")
                } else {
                    &renderer.bindings.empty_scene
                }),
            );
            count = 7;
        }
        if let Some(images) = key.images {
            entries[count] = entry(4, w::BindingResource::Sampler(&images.sampler));
            count += 1;
            let mut bind = |binding, index: u8, color: bool| {
                let view = &images.views[index as usize];
                let texture = if color && images.filtered {
                    &view.color
                } else {
                    &view.data
                };
                entries[count] = entry(binding, w::BindingResource::TextureView(texture));
                count += 1;
            };
            let [base, orm, normal, emission, glass, occlusion] = key.indices;
            bind(2, base, true);
            bind(3, orm, false);
            bind(12, glass, false);
            if !self.caster || key.pipeline != &renderer.caster {
                bind(13, normal, false);
                bind(14, emission, true);
                bind(15, occlusion, false);
                let [tint, strength] = key
                    .material
                    .filter(|_| images.views.len() > 1)
                    .map_or([0; 2], |u| u.specular.map(|id| id.saturating_sub(1) as u8));
                bind(16, tint, true);
                bind(17, strength, false);
            }
        }
        // The untextured shadow path only needs geometry and coverage.
        if let Some(data) = key.material {
            entries[count] = entry(11, data.buffer.as_entire_binding());
            count += 1;
        }
        if let Some(poses) = &key.palette {
            entries[count] = entry(1, poses.as_entire_binding());
            count += 1;
        }
        self.device.create_bind_group(&w::BindGroupDescriptor {
            label: Some("mesh view"),
            layout: &key.pipeline.get_bind_group_layout(0),
            entries: &entries[..count],
        })
    }

    fn prepare_uniform(&mut self) {
        self.uniform.get_or_insert_with(|| {
            self.stats.view_uploads += 1;
            self.stats.upload_bytes += Self::VIEW_BYTES;
            if self.caster {
                self.stats.shadow_bytes += Self::VIEW_BYTES;
            }
            buffer(
                self.device,
                "view and light",
                bytemuck::bytes_of(&self.frame),
                w::BufferUsages::UNIFORM | w::BufferUsages::STORAGE,
            )
        });
    }

    pub fn finish(mut self) -> MeshStats {
        debug_assert!(self.layers.is_empty());
        self.stats += self.streams.finish();
        if self.caster {
            self.stats.shadow_draws = self.stats.draws;
        }
        self.stats
    }

    fn draw_layer(&mut self, layer: Layer<'a>) {
        self.issue(
            layer.batch.color_pipeline(self.multisampled),
            &layer.group,
            &layer.batch,
            std::iter::once(0..layer.batch.count),
        );
    }

    fn issue(
        &mut self,
        pipeline: &w::RenderPipeline,
        group: &w::BindGroup,
        batch: &MeshBatch<'_>,
        ranges: impl Iterator<Item = std::ops::Range<u32>>,
    ) {
        let MeshBatch {
            mesh,
            draws,
            surfaces,
            ..
        } = batch;
        let pass = &mut self.pass;
        if self.pipeline.as_ref() != Some(pipeline) {
            pass.set_pipeline(pipeline);
            self.pipeline = Some(pipeline.clone());
            self.stats.pipeline_binds += 1;
        }
        pass.set_bind_group(0, group, &[]);
        if let Some(effect) = batch.effect {
            let hook = if self.caster {
                &effect.depth
            } else {
                &effect.color
            };
            if let Some(p) = hook {
                p.bind(pass);
            }
        }
        pass.set_vertex_buffer(0, mesh.vertices.slice(..));
        let span = |stride: usize| {
            let start = u64::from(batch.first) * stride as u64;
            start..start + u64::from(batch.count) * stride as u64
        };
        let instances = draws.slice(span(size_of::<Draw>()));
        pass.set_vertex_buffer(1, instances);
        // The default mode ignores these attributes. Reuse the larger draw
        // stream to satisfy the vertex layout without uploading defaults.
        const { assert!(size_of::<Draw>() >= size_of::<Surface>()) };
        pass.set_vertex_buffer(
            2,
            surfaces
                .as_ref()
                .map_or(instances, |s| s.slice(span(size_of::<Surface>()))),
        );
        pass.set_index_buffer(mesh.indices.slice(..), w::IndexFormat::Uint32);
        for instances in ranges {
            debug_assert!(instances.start < instances.end && instances.end <= batch.count);
            pass.draw_indexed(0..mesh.count, 0, instances);
            self.stats.draws += 1;
        }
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
        Self::fullscreen(device, format, if tone_map { "tonemap" } else { "display" })
    }
    /// Spread bright HDR samples in the same pass that maps a view to SDR.
    pub fn bloom(device: &w::Device, format: w::TextureFormat) -> Self {
        Self::fullscreen(device, format, "bloom")
    }
    fn fullscreen(device: &w::Device, format: w::TextureFormat, fragment: &str) -> Self {
        let shader = device.create_shader_module(w::include_wgsl!("blit.wgsl"));
        Self(pipeline(
            device,
            &shader,
            ("vertex", fragment),
            w::ColorTargetState::from(format),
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
            w::ColorTargetState::from(format),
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
