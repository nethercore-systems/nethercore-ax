//! Frame-local bitmap drawing on the host's display-referred sRGB output.
use super::{attachment, bind, buffer, pipeline, texture};
use bytemuck::{Pod, Zeroable, cast_slice};
use wgpu as w;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Image {
    Sprite(u32, [u32; 4]), // handle, source xywh in texels
    Glyph(u32, u32),       // font handle, Unicode scalar
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Quad {
    pub image: Image,
    pub dst: [i32; 4],  // xywh in logical units
    pub rgba: u32,      // linear, straight RGBA8
    pub clip: [i32; 4], // half-open left, top, right, bottom
}

pub struct Canvas {
    origin: [f64; 2],
    logical: [f64; 2],
    scale: f64,
}

impl Canvas {
    /// Nonempty host view in target pixels, optional nonzero logical dimensions.
    pub fn new([x, y, w, h]: [u32; 4], logical: Option<[u32; 2]>) -> Self {
        let logical = logical.unwrap_or([w, h]).map(f64::from);
        let [x, y, w, h] = [x, y, w, h].map(f64::from);
        let fit = (w / logical[0]).min(h / logical[1]);
        let scale = if fit >= 1. { fit.floor() } else { fit };
        Self {
            origin: [
                x + (w - logical[0] * scale) / 2.,
                y + (h - logical[1] * scale) / 2.,
            ],
            logical,
            scale,
        }
    }

    pub fn pointer(&self, pixel: [f64; 2]) -> Option<[f64; 2]> {
        let local = std::array::from_fn(|i| (pixel[i] - self.origin[i]) / self.scale);
        (0..2)
            .all(|i| (0.0..self.logical[i]).contains(&local[i]))
            .then_some(local)
    }

    // First pixel whose center is on or beyond each edge. Use for both edges
    // so adjacent rectangles never fight over a half-pixel boundary.
    fn bounds(&self, edges: [f64; 4]) -> [u32; 4] {
        std::array::from_fn(|i| {
            let axis = i % 2;
            let v = edges[i].clamp(0., self.logical[axis]);
            (self.origin[axis] + v * self.scale - 0.5).ceil() as u32
        })
    }
}

// Two small development atlases and the host scoreboard face. The outer
// texels distinguish region-local sampling from clamping to the whole image.
const GUARD: [u8; 4] = [255, 0, 255, 255];
const fn atlas(alpha: u8) -> [[u8; 4]; 12] {
    let mut pixels = [GUARD; 12];
    pixels[5] = [255, 255, 255, alpha];
    pixels[6] = [128, 128, 128, 255];
    pixels
}
const SOLID: [[u8; 4]; 12] = atlas(255);
const FADE: [[u8; 4]; 12] = atlas(128);
const FONT: [[u8; 4]; 165] = {
    let digits = [
        [2, 5, 5, 5, 2],
        [2, 6, 2, 2, 7],
        [7, 1, 7, 4, 7],
        [7, 1, 7, 1, 7],
        [5, 5, 7, 1, 1],
        [7, 4, 7, 1, 7],
        [7, 4, 7, 5, 7],
        [7, 1, 2, 2, 2],
        [7, 5, 7, 5, 7],
        [7, 5, 7, 1, 7],
        [7, 5, 5, 5, 7],
    ];
    let mut pixels = [[0; 4]; 165];
    let mut i = 0;
    while i < pixels.len() {
        if digits[i % 33 / 3][i / 33] & (4 >> (i % 3)) != 0 {
            pixels[i] = [255; 4];
        }
        i += 1;
    }
    pixels
};

pub const TEXTURE_BYTES: usize = size_of_val(&SOLID) + size_of_val(&FADE) + size_of_val(&FONT);
pub const STAGING_BYTES: usize = (3 + 3 + 5) * w::COPY_BYTES_PER_ROW_ALIGNMENT as usize;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Instance {
    edges: [f32; 4],
    dst: [f32; 4],
    region: [u32; 4],
    rgba: u32,
}

struct Batch {
    texture: usize,
    clip: [u32; 4],
    end: u32,
}

pub struct Frame {
    instances: Vec<Instance>,
    batches: Vec<Batch>,
    pub missing_sprite: usize,
    pub missing_font: usize,
    pub invalid_region: usize,
}

impl Frame {
    pub const CPU_PER_QUAD: usize = size_of::<Instance>() + size_of::<Batch>();

    /// Reserve for the total recorded count before filtering missing or clipped images.
    pub fn new(count: usize) -> Self {
        Self {
            instances: Vec::with_capacity(count),
            batches: Vec::with_capacity(count),
            missing_sprite: 0,
            missing_font: 0,
            invalid_region: 0,
        }
    }

    pub fn bytes(&self) -> usize {
        self.instances.len() * size_of::<Instance>()
    }

    pub fn view(&mut self, [width, height]: [u32; 2], canvas: Canvas, draws: &[Quad]) {
        for q in draws {
            let (texture, region) = match q.image {
                Image::Sprite(id @ 1..=2, region @ [x, y, w, h]) => {
                    if w == 0 || h == 0 || x.saturating_add(w) > 4 || y.saturating_add(h) > 3 {
                        self.invalid_region += 1;
                        continue;
                    }
                    (id as usize - 1, region)
                }
                Image::Sprite(..) => {
                    self.missing_sprite += 1;
                    continue;
                }
                Image::Glyph(1, code) => {
                    let index = match code {
                        32 => continue,
                        48..=57 => code - 48,
                        _ => 10,
                    };
                    (2, [index * 3, 0, 3, 5])
                }
                Image::Glyph(..) => {
                    self.missing_font += 1;
                    continue;
                }
            };
            let clip @ [l, t, r, b] = canvas.bounds(q.clip.map(f64::from));
            let [x, y, w, h] = q.dst.map(f64::from);
            let [x0, y0, x1, y1] = canvas.bounds([x, y, x + w, y + h]);
            if x0.max(l) >= x1.min(r) || y0.max(t) >= y1.min(b) {
                continue;
            }
            let nx = |v| 2. * v as f32 / width as f32 - 1.;
            let ny = |v| 1. - 2. * v as f32 / height as f32;
            self.instances.push(Instance {
                edges: [nx(x0), ny(y0), nx(x1), ny(y1)],
                dst: [
                    canvas.origin[0] + x * canvas.scale,
                    canvas.origin[1] + y * canvas.scale,
                    w * canvas.scale,
                    h * canvas.scale,
                ]
                .map(|v| v as f32),
                region,
                rgba: q.rgba,
            });
            let end = self.instances.len() as u32;
            match self.batches.last_mut() {
                Some(last) if last.texture == texture && last.clip == clip => last.end = end,
                _ => self.batches.push(Batch { texture, clip, end }),
            }
        }
    }
}

pub struct Bitmap {
    pipeline: w::RenderPipeline,
    textures: [w::BindGroup; 3],
}

impl Bitmap {
    pub fn upload(device: &w::Device, queue: &w::Queue, format: w::TextureFormat) -> Self {
        let shader = device.create_shader_module(w::include_wgsl!("canvas.wgsl"));
        let pipeline = pipeline(
            device,
            &shader,
            ("vertex", "fragment"),
            w::ColorTargetState {
                format,
                blend: Some(w::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask: w::ColorWrites::ALL,
            },
            &[Some(w::VertexBufferLayout {
                array_stride: size_of::<Instance>() as u64,
                step_mode: w::VertexStepMode::Instance,
                attributes: &w::vertex_attr_array![0=>Float32x4,1=>Float32x4,2=>Uint32x4,3=>Uint32],
            })],
            None,
        );
        let upload = |size: [u32; 2], pixels: &[[u8; 4]]| {
            let image = texture(
                device,
                size,
                w::TextureFormat::Rgba8UnormSrgb,
                w::TextureUsages::TEXTURE_BINDING | w::TextureUsages::COPY_DST,
            );
            queue.write_texture(
                image.as_image_copy(),
                cast_slice(pixels),
                w::TexelCopyBufferLayout {
                    bytes_per_row: Some(size[0] * 4),
                    ..Default::default()
                },
                image.size(),
            );
            let view = image.create_view(&Default::default());
            bind(device, &pipeline, w::BindingResource::TextureView(&view))
        };
        let textures = [
            upload([4, 3], &SOLID),
            upload([4, 3], &FADE),
            upload([33, 5], &FONT),
        ];
        Self { pipeline, textures }
    }

    /// One pass after all scene blits. Returns actual instanced draws, not commands received.
    pub fn draw(
        &self,
        device: &w::Device,
        encoder: &mut w::CommandEncoder,
        output: &w::TextureView,
        frame: &Frame,
    ) -> usize {
        if frame.instances.is_empty() {
            return 0;
        }
        let instances = buffer(
            device,
            "bitmap quads",
            cast_slice(&frame.instances),
            w::BufferUsages::VERTEX,
        );
        let mut color = attachment(output, w::Color::BLACK);
        color.ops.load = w::LoadOp::Load;
        let mut pass = encoder.begin_render_pass(&w::RenderPassDescriptor {
            label: Some("AX bitmap HUD"),
            color_attachments: &[Some(color)],
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_vertex_buffer(0, instances.slice(..));
        let mut start = 0;
        for batch in &frame.batches {
            let [l, t, r, b] = batch.clip;
            pass.set_scissor_rect(l, t, r - l, b - t);
            pass.set_bind_group(0, &self.textures[batch.texture], &[]);
            pass.draw(0..6, start..batch.end);
            start = batch.end;
        }
        frame.batches.len()
    }
}

#[test]
fn only_consecutive_visible_compatible_quads_merge() {
    let a = Quad {
        image: Image::Sprite(1, [1, 1, 1, 1]),
        dst: [-2, 0, 10, 10],
        rgba: u32::MAX,
        clip: [0, 0, 8, 8],
    };
    let b = Quad {
        image: Image::Sprite(2, [1, 1, 1, 1]),
        ..a
    };
    let draws = [
        Quad {
            image: Image::Sprite(1, [u32::MAX, 0, 1, 1]),
            ..a
        },
        Quad {
            image: Image::Sprite(0, [1, 1, 1, 1]),
            ..a
        },
        Quad {
            image: Image::Glyph(7, 48),
            ..a
        },
        Quad {
            clip: [0, 2, 8, 2],
            ..a
        },
        a,
        Quad { rgba: 128, ..a },
        b,
        a,
        Quad {
            clip: [1, 1, 2, 2],
            ..a
        },
    ];
    let mut frame = Frame::new(draws.len());
    frame.view([16, 8], Canvas::new([8, 0, 8, 8], None), &draws);
    assert_eq!(
        (
            frame.invalid_region,
            frame.missing_sprite,
            frame.missing_font
        ),
        (1, 1, 1)
    );
    let runs: Vec<_> = frame.batches.iter().map(|b| (b.texture, b.end)).collect();
    assert_eq!(runs, [(0, 2), (1, 3), (0, 4), (0, 5)]);
    assert_eq!(frame.batches[0].clip, [8, 0, 16, 8]);
    assert_eq!(frame.batches[3].clip, [9, 1, 10, 2]);
}

#[test]
fn pointer_uses_the_same_half_open_view_and_bars() {
    let grid = Some([320, 180]);
    let c = Canvas::new([640, 10, 640, 480], grid);
    assert_eq!(c.bounds([0., 0., 320., 180.]), [640, 70, 1280, 430]);
    assert_eq!(c.pointer([640., 70.]), Some([0., 0.]));
    assert_eq!(c.pointer([1279., 429.]), Some([319.5, 179.5]));
    for p in [
        [639., 100.],
        [640., 69.],
        [640., 430.],
        [1280., 70.],
        [f64::NAN, 70.],
    ] {
        assert_eq!(c.pointer(p), None);
    }
    let c = Canvas::new([0, 0, 240, 135], grid);
    assert_eq!(c.pointer([120., 67.5]), Some([160., 90.]));
    assert_eq!(c.bounds([2., 2., 6., 6.]), [1, 1, 4, 4]);
    let c = Canvas::new([0, 0, 800, 480], grid);
    assert_eq!(c.pointer([80., 60.]), Some([0., 0.]));
    assert_eq!(c.pointer([79., 60.]), None);
    let c = Canvas::new([2, 3, 9, 7], None);
    assert_eq!(c.pointer([10.5, 9.5]), Some([8.5, 6.5]));
}
