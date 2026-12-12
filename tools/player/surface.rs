//! Player window and surface ownership, shared by desktop startup and ROM presentation.
use ax_bench::cartridge::budget::Reservation;
use ax_graphics::display::Display;
use std::{sync::Arc, time::Duration};
use wgpu as w;
use winit::{
    event_loop::ActiveEventLoop,
    window::{Window, WindowAttributes},
};

type Result<T> = std::result::Result<T, &'static str>;

pub fn window(
    events: &ActiveEventLoop,
    attrs: WindowAttributes,
) -> Result<(Arc<Window>, w::Instance, w::Surface<'static>)> {
    let window = Arc::new(events.create_window(attrs).map_err(|_| "window")?);
    let instance = w::Instance::new(w::InstanceDescriptor::new_with_display_handle(Box::new(
        events.owned_display_handle(),
    )));
    let surface = instance
        .create_surface(window.clone())
        .map_err(|_| "surface")?;
    Ok((window, instance, surface))
}

pub fn device(
    instance: &w::Instance,
    surface: Option<&w::Surface<'_>>,
    check: bool,
    failed: impl Fn() + Clone + Send + Sync + 'static,
) -> Result<(w::Adapter, w::Device, w::Queue)> {
    let adapter = pollster::block_on(instance.request_adapter(&w::RequestAdapterOptions {
        compatible_surface: surface,
        ..Default::default()
    }))
    .map_err(|_| "adapter")?;
    let timestamps = w::Features::TIMESTAMP_QUERY | w::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS;
    let mut request = w::DeviceDescriptor::default();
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
