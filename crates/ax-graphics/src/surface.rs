//! Mesh hook specialization shares the installed forward layouts.
use super::{MeshLayout, MeshOrder, MeshRenderer, bind, canvas::Bitmap};
use glam::{Mat4, Vec3};
use wgpu as w;

pub const INPUT: &str = include_str!("surface/input.wgsl");
pub const MESH: &str = include_str!("mesh.wgsl");
pub const STAGES: &str = include_str!("surface/stages.wgsl");
pub const STANDARD: &str = include_str!("surface/standard.wgsl");
pub const LIGHT: &str = include_str!("surface/light.wgsl");
// A fully mapped glass material, shadow, sky and backdrop use eleven.
pub const TEXTURES: usize = 16 - 11;

/// Complete pipeline key within a single installed module. Camera values,
/// geometry, palettes, material instances and texture choices are bindings.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Variant {
    layout: MeshLayout,
    glass: bool,
    color: Option<(u32, bool)>,
}

impl Variant {
    pub fn new(renderer: &MeshRenderer, order: MeshOrder, samples: Option<u32>) -> Self {
        Self {
            layout: renderer.layout,
            glass: order.transmission,
            color: samples.map(|n| (n, order.blended)),
        }
    }

    pub fn compile(self, device: &w::Device, shader: &w::ShaderModule) -> w::RenderPipeline {
        self.layout
            .pipeline(device, shader, self.glass, self.color, true)
    }
}

pub(super) struct Pass {
    pub pipeline: w::RenderPipeline,
    values: w::BindGroup,
    textures: Option<w::BindGroup>,
}

impl Pass {
    pub fn bind(&self, pass: &mut w::RenderPass<'_>) {
        pass.set_bind_group(1, &self.values, &[]);
        if let Some(group) = &self.textures {
            pass.set_bind_group(2, group, &[]);
        }
    }
}

/// A single immutable upload; the inferred layouts belong to each pipeline.
pub struct Draw {
    pub(super) color: Option<Pass>,
    pub(super) depth: Option<Pass>,
}

#[derive(Clone, Copy)]
pub struct Camera {
    pub clip: Mat4,
    pub eye: Vec3,
    pub blended: bool,
}

impl Draw {
    pub fn bytes(words: usize) -> usize {
        (20 + words.next_multiple_of(4)) * size_of::<u32>()
    }

    pub fn upload(
        device: &w::Device,
        buffer: w::Buffer,
        bitmap: Option<&Bitmap>,
        camera: Camera,
        pipelines: [Option<w::RenderPipeline>; 2],
        words: &[u32],
        [color_maps, depth_maps]: [&[(u32, u32)]; 2],
    ) -> Option<Self> {
        {
            let mut data = buffer.get_mapped_range_mut(..).ok()?;
            data.slice(..64)
                .copy_from_slice(bytemuck::bytes_of(&camera.clip.to_cols_array()));
            data.slice(64..76)
                .copy_from_slice(bytemuck::bytes_of(&camera.eye.to_array()));
            data.slice(76..80)
                .copy_from_slice(bytemuck::bytes_of(&u32::from(camera.blended)));
            data.slice(80..80 + size_of_val(words))
                .copy_from_slice(bytemuck::cast_slice(words));
        }
        buffer.unmap();
        let mut entries = Vec::new();
        entries.try_reserve_exact(color_maps.len()).ok()?;
        let mut make = |pipeline: Option<w::RenderPipeline>, textures: &[(u32, u32)]| {
            let Some(pipeline) = pipeline else {
                return Some(None);
            };
            let textures = if textures.is_empty() {
                None
            } else {
                Some(bitmap?.parameters(device, &pipeline, textures, &mut entries))
            };
            let values = bind(device, &pipeline, 1, buffer.as_entire_binding());
            Some(Some(Pass {
                pipeline,
                values,
                textures,
            }))
        };
        let [color, depth] = pipelines;
        Some(Self {
            color: make(color, color_maps)?,
            depth: make(depth, depth_maps)?,
        })
    }

    pub fn bind_groups(&self) -> usize {
        [&self.color, &self.depth]
            .into_iter()
            .flatten()
            .map(|p| 1 + usize::from(p.textures.is_some()))
            .sum()
    }
}
