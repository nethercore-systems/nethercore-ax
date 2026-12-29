//! A full-viewport triangle. Each draw samples a different, completed attachment.
use super::{
    bind,
    canvas::{Bitmap, Hook},
};
use wgpu as w;

pub const INPUT: &str = include_str!("screen/input.wgsl");
pub const STAGES: &str = include_str!("screen/stages.wgsl");

pub fn pipeline(
    device: &w::Device,
    format: w::TextureFormat,
    shader: &w::ShaderModule,
) -> w::RenderPipeline {
    super::pipeline(
        device,
        shader,
        ("vertex", "fragment"),
        w::ColorTargetState::from(format),
        &[],
        None,
    )
}

pub struct Draw {
    rect: [u32; 4],
    pipeline: w::RenderPipeline,
    values: w::BindGroup,
    textures: Option<w::BindGroup>,
}

impl Draw {
    pub fn bytes(words: usize) -> usize {
        size_of::<[u32; 4]>() + words * size_of::<u32>()
    }

    pub fn upload(
        device: &w::Device,
        buffer: w::Buffer,
        bitmap: Option<&Bitmap>,
        rect: [u32; 4],
        hook: Hook<'_>,
    ) -> Option<Self> {
        let textures = if hook.textures.is_empty() {
            None
        } else {
            let mut entries = Vec::new();
            entries.try_reserve_exact(hook.textures.len()).ok()?;
            Some(bitmap?.parameters(device, hook.pipeline, hook.textures, &mut entries))
        };
        {
            let mut data = buffer.get_mapped_range_mut(..).ok()?;
            let cut = size_of_val(&rect);
            data.slice(..cut).copy_from_slice(bytemuck::bytes_of(&rect));
            data.slice(cut..)
                .copy_from_slice(bytemuck::cast_slice(hook.words));
        }
        buffer.unmap();
        Some(Self {
            rect,
            pipeline: hook.pipeline.clone(),
            values: bind(device, hook.pipeline, 1, buffer.as_entire_binding()),
            textures,
        })
    }

    pub fn bind_groups(&self) -> usize {
        2 + usize::from(self.textures.is_some())
    }

    pub fn draw(&self, device: &w::Device, pass: &mut w::RenderPass, input: &w::TextureView) {
        let source = bind(
            device,
            &self.pipeline,
            0,
            w::BindingResource::TextureView(input),
        );
        let [x, y, width, height] = self.rect;
        pass.set_scissor_rect(x, y, width, height);
        pass.set_viewport(x as f32, y as f32, width as f32, height as f32, 0., 1.);
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &source, &[]);
        pass.set_bind_group(1, &self.values, &[]);
        if let Some(group) = &self.textures {
            pass.set_bind_group(2, group, &[]);
        }
        pass.draw(0..3, 0..1);
    }
}
