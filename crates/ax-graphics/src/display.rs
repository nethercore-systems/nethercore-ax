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
        let [width, height] = size;
        let mut config = surface
            .get_default_config(&adapter, width.max(1), height.max(1))
            .ok_or("no presentable surface")?;
        config.format = surface
            .get_capabilities(&adapter)
            .formats
            .into_iter()
            .find(w::TextureFormat::has_srgb_suffix)
            .ok_or("sRGB presentation unavailable")?;
        let (device, queue) = adapter
            .request_device(&w::DeviceDescriptor::default())
            .await?;
        surface.configure(&device, &config);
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
