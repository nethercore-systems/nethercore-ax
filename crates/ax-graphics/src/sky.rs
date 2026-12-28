//! Prebaked RGBA8 sRGB cubes. One sampler and background pipeline per installation.
use super::{DEPTH, HDR, MeshPass, MeshPipelines, ScenePipeline, specialized_pipeline, w};

pub fn texture(device: &w::Device, side: u32, levels: u32) -> w::Texture {
    device.create_texture(&w::TextureDescriptor {
        label: Some(if side == 1 { "empty sky" } else { "sky" }),
        size: w::Extent3d {
            width: side,
            height: side,
            depth_or_array_layers: 6,
        },
        mip_level_count: levels,
        sample_count: 1,
        dimension: w::TextureDimension::D2,
        format: w::TextureFormat::Rgba8UnormSrgb,
        usage: w::TextureUsages::TEXTURE_BINDING | w::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}

pub fn cube(image: &w::Texture) -> w::TextureView {
    image.create_view(&w::TextureViewDescriptor {
        dimension: Some(w::TextureViewDimension::Cube),
        ..Default::default()
    })
}

pub struct Renderer {
    background: ScenePipeline,
    sampler: w::Sampler,
}

impl MeshPipelines<'_> {
    pub fn sky_renderer(&mut self) -> Renderer {
        let device = self.device;
        let (shader, bindings) = self.shader.get_or_insert_with(|| super::program(device));
        let background = ScenePipeline::new(self.samples, |count| {
            specialized_pipeline(
                device,
                shader,
                ("sky_vertex", "sky_background"),
                w::ColorTargetState {
                    format: HDR,
                    blend: None,
                    write_mask: w::ColorWrites::ALL,
                },
                &[],
                Some(w::DepthStencilState {
                    format: DEPTH,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(w::CompareFunction::Equal),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                (&[], count),
            )
        });
        Renderer {
            background,
            sampler: bindings.linear.clone(),
        }
    }
}

impl<'a> MeshPass<'a, '_> {
    pub fn sky(&mut self, renderer: &'a Renderer, image: &'a w::TextureView) {
        debug_assert!(!self.caster && self.stats.draws == 0);
        self.previous = None;
        self.sky = Some((renderer, image));
    }

    // Shade only the clear depth after opaque draws, before blended layers.
    pub(super) fn background(&mut self) {
        let Some((sky, image)) = self.sky else { return };
        self.prepare_uniform();
        let pipeline = sky.background.get(self.multisampled);
        let group = self.device.create_bind_group(&w::BindGroupDescriptor {
            label: Some("sky"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                w::BindGroupEntry {
                    binding: 0,
                    resource: self.uniform.as_ref().unwrap().as_entire_binding(),
                },
                w::BindGroupEntry {
                    binding: 8,
                    resource: w::BindingResource::TextureView(image),
                },
                w::BindGroupEntry {
                    binding: 9,
                    resource: w::BindingResource::Sampler(&sky.sampler),
                },
            ],
        });
        self.pass.set_pipeline(pipeline);
        self.pass.set_bind_group(0, &group, &[]);
        self.pass.draw(0..3, 0..1);
        self.pipeline = None;
        self.stats.bind_groups += 1;
        self.stats.pipeline_binds += 1;
    }
}
