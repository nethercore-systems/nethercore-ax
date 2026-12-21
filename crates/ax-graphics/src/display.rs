//! Host-owned surface, device selection and configuration; independent of the window toolkit.
use wgpu as w;
pub struct Display {
    pub device: w::Device,
    pub queue: w::Queue,
    pub surface: w::Surface<'static>,
    config: w::SurfaceConfiguration,
}
impl Display {
    pub async fn new(
        instance: &w::Instance,
        surface: w::Surface<'static>,
        size: [u32; 2],
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let adapter = instance
            .request_adapter(&w::RequestAdapterOptions {
                compatible_surface: Some(&surface),
                ..Default::default()
            })
            .await?;
        let info = adapter.get_info();
        eprintln!("AX adapter: {} ({:?})", info.name, info.backend);
        let (device, queue) = adapter
            .request_device(&w::DeviceDescriptor::default())
            .await?;
        let display = Self::unconfigured(&adapter, device, queue, surface, size, false)?;
        display.surface.configure(&display.device, &display.config);
        Ok(display)
    }
    /// Select capabilities only. Call `resize` after admitting the first frame.
    pub fn unconfigured(
        adapter: &w::Adapter,
        device: w::Device,
        queue: w::Queue,
        surface: w::Surface<'static>,
        size: [u32; 2],
        readback: bool,
    ) -> Result<Self, &'static str> {
        let [width, height] = size;
        if width.max(height) > device.limits().max_texture_dimension_2d {
            return Err("surface_size");
        }
        let mut config = surface
            .get_default_config(adapter, width.max(1), height.max(1))
            .ok_or("no_presentable_surface")?;
        let caps = surface.get_capabilities(adapter);
        config.format = output_format(&caps.formats)?;
        if readback {
            config.usage |= w::TextureUsages::COPY_SRC;
            if !caps.usages.contains(config.usage) {
                return Err("surface_copy_unavailable");
            }
        }
        Ok(Self {
            device,
            queue,
            surface,
            config,
        })
    }
    pub fn format(&self) -> w::TextureFormat {
        self.config.format
    }
    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(&self.device, &self.config);
    }
}

pub fn output_format(formats: &[w::TextureFormat]) -> Result<w::TextureFormat, &'static str> {
    formats
        .iter()
        .copied()
        .find(w::TextureFormat::has_srgb_suffix)
        .ok_or("unsupported_surface_format")
}

#[test]
fn refuse_linear_surface() {
    use w::TextureFormat::*;
    assert_eq!(
        output_format(&[Bgra8Unorm]),
        Err("unsupported_surface_format")
    );
    assert_eq!(
        output_format(&[Bgra8Unorm, Rgba8UnormSrgb]),
        Ok(Rgba8UnormSrgb)
    );
}
