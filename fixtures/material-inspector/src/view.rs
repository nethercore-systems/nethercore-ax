use super::inspector::{H, Inspector, State, W};
use ax_graphics::{Blit, Draw, Lighting, Mesh, MeshRenderer, Targets, attachment, texture};
use glam::{
    Vec3,
    camera::rh::{proj::directx::perspective, view::look_at_mat4},
};
use std::{error::Error, sync::Arc};
use wgpu as w;
use winit::{event_loop::ActiveEventLoop, window::Window};
type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Clone, Copy)]
struct Layout {
    scene: u32,
    panel: [f32; 4],
}
impl Layout {
    fn new(w: u32, h: u32) -> Self {
        let scale = (w as f32 / W as f32).min(h as f32 / (H * 2) as f32);
        let height = ((H as f32 * scale).round() as u32).clamp(1, h.saturating_sub(1).max(1));
        let width = (W as f32 * scale).min(w as f32);
        Self {
            scene: (h - height).max(1),
            panel: [
                (w as f32 - width) / 2.,
                (h - height) as f32,
                width,
                height as f32,
            ],
        }
    }
}
pub struct View {
    pub window: Arc<Window>,
    display: ax_graphics::display::Display,
    mesh: Mesh,
    renderer: MeshRenderer,
    target: Targets,
    scene: Blit,
    source: w::BindGroup,
    overlay: Blit,
    panel: w::Texture,
    panel_source: w::BindGroup,
    pixels: Vec<u8>,
    layout: Layout,
    app: Inspector,
    frame: State,
}
impl View {
    pub async fn new(events: &ActiveEventLoop, window: Arc<Window>) -> Result<Self> {
        let instance = w::Instance::new(w::InstanceDescriptor::new_with_display_handle(Box::new(
            events.owned_display_handle(),
        )));
        let surface = instance.create_surface(window.clone())?;
        let size = window.inner_size();
        let (width, height) = (size.width.max(1), size.height.max(2));
        let display =
            ax_graphics::display::Display::new(&instance, surface, [width, height]).await?;
        let device = &display.device;
        let mesh = Mesh::upload(
            device,
            include_bytes!(concat!(env!("OUT_DIR"), "/vertices")),
            include_bytes!(concat!(env!("OUT_DIR"), "/indices")),
        );
        let layout = Layout::new(width, height);
        let target = Targets::new(device, [width, layout.scene]);
        let renderer = MeshRenderer::new(device);
        let scene = Blit::new(device, display.format(), true);
        let source = scene.source(device, &target.color);
        let panel = texture(
            device,
            [W, H],
            w::TextureFormat::Rgba8UnormSrgb,
            w::TextureUsages::COPY_DST | w::TextureUsages::TEXTURE_BINDING,
        );
        let overlay = Blit::new(device, display.format(), false);
        let panel_source = overlay.source(device, &panel.create_view(&Default::default()));
        let app = Inspector::new()?;
        let frame = app.state()?;
        let mut v = Self {
            window,
            display,
            mesh,
            renderer,
            target,
            scene,
            source,
            overlay,
            panel,
            panel_source,
            pixels: vec![0; (W * H * 4) as usize],
            layout,
            app,
            frame,
        };
        v.paint_panel()?;
        Ok(v)
    }
    fn paint_panel(&mut self) -> Result<()> {
        self.app.paint(&mut self.pixels)?;
        self.display.queue.write_texture(
            self.panel.as_image_copy(),
            &self.pixels,
            w::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(W * 4),
                rows_per_image: None,
            },
            self.panel.size(),
        );
        Ok(())
    }
    pub fn input(&mut self, key: &str, x: f64, y: f64) -> Result<()> {
        self.app.input(key, x, y)?;
        match self.app.state() {
            Ok(frame) => {
                self.frame = frame;
                self.paint_panel()?;
                self.window.request_redraw();
            }
            Err(e) => eprintln!("edit rejected: {e}"),
        }
        Ok(())
    }
    pub fn pointer(&self, x: f64, y: f64) -> (f64, f64) {
        let [px, py, pw, ph] = self.layout.panel;
        (
            (x - f64::from(px)) * f64::from(W) / f64::from(pw),
            (y - f64::from(py)) * f64::from(H) / f64::from(ph),
        )
    }
    pub fn resize(&mut self) {
        let s = self.window.inner_size();
        if s.width == 0 || s.height < 2 {
            return;
        }
        self.display.resize(s.width, s.height);
        self.layout = Layout::new(s.width, s.height);
        self.target = Targets::new(&self.display.device, [s.width, self.layout.scene]);
        self.source = self.scene.source(&self.display.device, &self.target.color);
        self.window.request_redraw();
    }
    pub fn render(&mut self) -> Result<()> {
        let size = self.window.inner_size();
        if size.width == 0 || size.height < 2 {
            return Ok(());
        }
        use w::CurrentSurfaceTexture as S;
        let (frame, suboptimal) = match self.display.surface.get_current_texture() {
            S::Success(t) => (t, false),
            S::Suboptimal(t) => (t, true),
            S::Outdated => {
                self.resize();
                return Ok(());
            }
            S::Timeout => {
                self.window.request_redraw();
                return Ok(());
            }
            S::Occluded => return Ok(()),
            S::Lost => return Err("display surface lost; relaunch the inspector".into()),
            S::Validation => return Err("surface validation failed".into()),
        };
        let mut encoder = self
            .display
            .device
            .create_command_encoder(&Default::default());
        let w = size.width as f32;
        let h = self.layout.scene as f32;
        let aspect = w / h;
        let eye = self.frame.eye * (5.3f32.max(6.8 / aspect));
        let clip = perspective(38f32.to_radians(), aspect, 0.1, 100.)
            * look_at_mat4(eye, Vec3::ZERO, Vec3::Y);
        self.renderer.render(
            &self.display.device,
            &mut encoder,
            &self.target,
            Lighting {
                eye,
                clip,
                toward_light: self.frame.light,
                lit: self.frame.lit,
            },
            &self.mesh,
            &[
                Draw::at(Vec3::X * -1.2, self.frame.reference),
                Draw::at(Vec3::X * 1.2, self.frame.edit),
            ],
        );
        let view = frame.texture.create_view(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&w::RenderPassDescriptor {
                label: Some("display"),
                color_attachments: &[Some(attachment(&view, w::Color::BLACK))],
                ..Default::default()
            });
            self.scene.draw(&mut pass, &self.source, [0., 0., w, h]);
            self.overlay
                .draw(&mut pass, &self.panel_source, self.layout.panel);
        }
        self.display.queue.submit([encoder.finish()]);
        self.window.pre_present_notify();
        self.display.queue.present(frame);
        if suboptimal {
            self.resize()
        }
        Ok(())
    }
}
