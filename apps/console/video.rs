//! Local display choices. A cartridge never sees this list or a
//! driver's device identifier. Re-enumerate on the actual game surface.
use crate::surface;
use serde::{Deserialize, Serialize};
use wgpu as w;
use winit::{
    dpi::{PhysicalPosition, PhysicalSize},
    event_loop::ActiveEventLoop,
    monitor::MonitorHandle,
    window::{Window, WindowAttributes},
};

// DXGI freezes the adapter list when it creates the factory. A surface
// can still open on that factory after docking or unplugging a GPU.
#[cfg(windows)]
pub fn current(instance: &w::Instance) -> bool {
    // SAFETY: only query the factory borrowed from this live instance.
    // No backend handle is mutated, released or kept beyond the borrow.
    unsafe {
        instance
            .as_hal::<w::hal::api::Dx12>()
            .is_some_and(|dx| dx.raw_factory4().IsCurrent().as_bool())
    }
}

// Vulkan enumerates adapters on demand, so a live Vulkan instance never
// goes stale. An instance without one cannot paint and must be replaced.
#[cfg(not(windows))]
pub fn current(instance: &w::Instance) -> bool {
    // SAFETY: only checks that the backend exists; nothing is borrowed past the call.
    unsafe { instance.as_hal::<w::hal::api::Vulkan>().is_some() }
}

// Keep only the backend instance for this event loop. A new window needs its
// own surface, adapter selection, device and failure callback.
pub fn attach(
    events: &ActiveEventLoop,
    window: std::sync::Arc<Window>,
    instance: Option<&w::Instance>,
) -> Result<(w::Instance, w::Surface<'static>), &'static str> {
    if let Some(instance) = instance
        && current(instance)
        && let Ok(surface) = instance.create_surface(window.clone())
    {
        return Ok((instance.clone(), surface));
    }
    surface::create(events, window, false)
}

pub fn play_window(
    events: &ActiveEventLoop,
    attrs: WindowAttributes,
    live: Option<&Live>,
) -> Result<Window, winit::error::OsError> {
    let area = live
        .and_then(|live| live.display.as_ref())
        .and_then(WorkArea::read)
        .or_else(|| events.primary_monitor().as_ref().and_then(WorkArea::read));
    let size = crate::presentation::play_size(area.as_ref().map(|a| a.display));
    let attrs = attrs.with_inner_size(PhysicalSize::<u32>::from(size));
    let Some(area) = area else {
        return events.create_window(attrs);
    };
    let window = events.create_window(attrs.with_position(area.origin).with_visible(false))?;
    area.show(&window, size);
    Ok(window)
}

// winit reports the full display. Windows also reserves space for taskbars
// and other docked windows, on any edge of each display.
struct WorkArea {
    display: PhysicalSize<u32>,
    origin: PhysicalPosition<i32>,
    size: PhysicalSize<u32>,
}

impl WorkArea {
    // Linux: winit has no work area, so use the whole display and let the
    // window manager keep the window clear of panels.
    #[cfg(not(windows))]
    fn read(monitor: &MonitorHandle) -> Option<Self> {
        let display = monitor.size();
        (display.width > 0 && display.height > 0).then(|| Self {
            display,
            origin: monitor.position(),
            size: display,
        })
    }

    #[cfg(windows)]
    fn read(monitor: &MonitorHandle) -> Option<Self> {
        use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITORINFO};
        use winit::platform::windows::MonitorHandleExtWindows;

        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: Windows fills this sized structure synchronously. A display
        // removed since leaving the launcher can fail the lookup.
        if unsafe { GetMonitorInfoW(monitor.hmonitor() as _, &mut info) } == 0 {
            return None;
        }
        let size = |r: windows_sys::Win32::Foundation::RECT| {
            PhysicalSize::new(r.right.abs_diff(r.left), r.bottom.abs_diff(r.top))
        };
        Some(Self {
            display: size(info.rcMonitor),
            origin: PhysicalPosition::new(info.rcWork.left, info.rcWork.top),
            size: size(info.rcWork),
        })
    }

    fn fit(&self, desired: [u32; 2], frame: PhysicalSize<u32>) -> PhysicalSize<u32> {
        let width = desired[0].min(self.size.width.saturating_sub(frame.width));
        let height = desired[1].min(self.size.height.saturating_sub(frame.height));
        let unit = (width / 16).min(height / 9).max(1);
        PhysicalSize::new(16 * unit, 9 * unit)
    }

    fn center(&self, outer: PhysicalSize<u32>) -> PhysicalPosition<i32> {
        PhysicalPosition::new(
            self.origin.x + (self.size.width.saturating_sub(outer.width) / 2) as i32,
            self.origin.y + (self.size.height.saturating_sub(outer.height) / 2) as i32,
        )
    }

    fn show(&self, window: &Window, desired: [u32; 2]) {
        // Measure the actual frame at the target DPI before the first paint.
        let outer = window.outer_size();
        let inner = window.inner_size();
        let frame = PhysicalSize::new(
            outer.width.saturating_sub(inner.width),
            outer.height.saturating_sub(inner.height),
        );
        let size = self.fit(desired, frame);
        if size != inner {
            let _ = window.request_inner_size(size);
        }
        window.set_outer_position(self.center(window.outer_size()));
        window.set_visible(true);
    }
}

#[test]
fn place_play_above_the_taskbar_and_inside_offset_displays() {
    let mut area = WorkArea {
        display: [1920, 1080].into(),
        origin: [0, 0].into(),
        size: [1920, 1032].into(),
    };
    let wanted = [1600, 900];
    assert_eq!(area.fit(wanted, [16, 39].into()), wanted.into());
    assert_eq!(area.center([1616, 939].into()), [152, 46].into());

    // A smaller work area on the left display with a larger frame.
    area.origin = [-1920, 48].into();
    area.size = [1590, 934].into();
    assert_eq!(area.fit(wanted, [24, 60].into()), [1552, 873].into());
    assert_eq!(area.center([1576, 933].into()), [-1913, 48].into());
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Level {
    #[default]
    Off,
    Compact,
    Details,
}

impl Level {
    pub fn next(self) -> Self {
        match self {
            Self::Off => Self::Compact,
            Self::Compact => Self::Details,
            Self::Details => Self::Off,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    pub preferred: Option<String>,
    pub monitor: Level,
}

pub fn key(info: &w::AdapterInfo) -> String {
    format!(
        "{:?}-{}-{}-{}-{}",
        info.backend, info.vendor, info.device, info.device_pci_bus_id, info.name
    )
}

pub fn label(info: &w::AdapterInfo) -> String {
    let name: String = info
        .name
        .chars()
        .filter(|c| !c.is_control())
        .take(96)
        .collect();
    format!("{:?}   {}", info.backend, name)
}

fn adapters(instance: &w::Instance, surface: &w::Surface<'_>) -> Vec<w::Adapter> {
    let mut devices = pollster::block_on(instance.enumerate_adapters(w::Backends::all()));
    devices.retain(|a| a.is_surface_supported(surface));
    devices
}

fn game_choices(mut devices: Vec<w::Adapter>, surface: &w::Surface<'_>) -> Vec<w::Adapter> {
    // Some Windows drivers list the same physical endpoint twice under
    // one backend. Keep other APIs and genuinely different boards distinct.
    let mut seen = std::collections::BTreeSet::new();
    devices.retain(|a| {
        a.get_info().device_type != w::DeviceType::Cpu
            && surface::limits().check_limits(&a.limits())
            && ax_graphics::display::output_format(&surface.get_capabilities(a).formats).is_ok_and(
                |output| {
                    crate::presentation::formats(output, |f| {
                        a.get_texture_format_features(f).allowed_usages
                    })
                    .is_ok()
                },
            )
            && seen.insert(key(&a.get_info()))
    });
    devices.sort_by_key(|a| match a.get_info().device_type {
        w::DeviceType::DiscreteGpu => 0,
        w::DeviceType::IntegratedGpu => 1,
        _ => 2,
    });
    devices
}

pub fn open(
    instance: &w::Instance,
    surface: &w::Surface<'_>,
    choice: &Settings,
    failed: impl Fn(&'static str) + Send + Sync + Clone + 'static,
) -> Result<(w::Adapter, w::Device, w::Queue), &'static str> {
    let mut devices = game_choices(adapters(instance, surface), surface);
    if let Some(preferred) = &choice.preferred
        && let Some(i) = devices
            .iter()
            .position(|a| key(&a.get_info()) == *preferred)
    {
        devices[..=i].rotate_right(1);
    }
    for adapter in devices {
        if let Ok(device) = surface::open_adapter(adapter, true, failed.clone()) {
            return Ok(device);
        }
    }
    // Preserve the platform default on systems with only a fallback driver.
    surface::select_device(instance, Some(surface), true, false, failed)
}

#[derive(Default)]
pub struct Menu {
    pub settings: Settings,
    pub adapters: Vec<(String, String)>,
    pub display: Option<MonitorHandle>,
    pub instance: Option<w::Instance>,
}

impl Menu {
    pub fn open(
        &mut self,
        instance: w::Instance,
        surface: &w::Surface<'_>,
        failed: impl Fn() + Send + Sync + Clone + 'static,
    ) -> Result<(w::Adapter, w::Device, w::Queue), &'static str> {
        let devices = adapters(&instance, surface);
        // Preserve the platform order for System, including software. Only
        // the choices for the next game need the stricter format checks.
        let default = devices.first().cloned();
        self.adapters = game_choices(devices, surface)
            .into_iter()
            .map(|a| {
                let info = a.get_info();
                (key(&info), label(&info))
            })
            .collect();
        let output = match default {
            Some(adapter) => surface::open_adapter(adapter, false, move |_| failed()),
            None => surface::device(&instance, Some(surface), false, failed),
        }?;
        self.instance = Some(instance);
        Ok(output)
    }

    pub fn view(&self, room: &mlua::Table) -> mlua::Result<()> {
        let selected = self.settings.preferred.as_ref().map_or(Some(0), |p| {
            self.adapters
                .iter()
                .position(|(id, _)| id == p)
                .map(|n| n + 1)
        });
        room.set(
            "adapters",
            self.adapters
                .iter()
                .map(|(_, label)| label.as_str())
                .collect::<Vec<_>>(),
        )?;
        room.set("adapter", selected)?;
        room.set(
            "monitor",
            match self.settings.monitor {
                Level::Off => "Off",
                Level::Compact => "Compact",
                Level::Details => "Detailed",
            },
        )
    }

    pub fn change(&self, index: i32) -> Option<Settings> {
        let mut settings = self.settings.clone();
        match index {
            -1 => settings.monitor = settings.monitor.next(),
            0 => settings.preferred = None,
            i => {
                settings.preferred =
                    Some(self.adapters.get(usize::try_from(i).ok()? - 1)?.0.clone())
            }
        }
        Some(settings)
    }
}
// Collected on the presentation thread, outside VM snapshots and peer data.
#[derive(Clone, Copy, Default)]
pub struct TickWork {
    pub update: std::time::Duration,
    pub draw: std::time::Duration,
    pub ticks: u64,
    pub repeats: u64,
    pub corrections: u64,
    pub stalls: u64,
}

// Match totals survive presentation sampling and toggling the monitor.
// Only numeric evidence from this Console can enter the copied summary.
#[derive(Clone, Copy, Default)]
pub struct Connection {
    pub confirmed: i32,
    pub predicted: i32,
    pub peak: i32,
    pub work: ax_core::game::Work,
    pub waiting: bool,
}

#[derive(Clone, Default)]
pub struct Counters {
    frame: std::rc::Rc<std::cell::Cell<TickWork>>,
    pub connection: Option<std::rc::Rc<std::cell::Cell<Connection>>>,
}

impl Counters {
    pub fn update(
        &self,
        elapsed: std::time::Duration,
        ran: i32,
        previous: ax_core::game::Work,
        current: ax_core::game::Work,
    ) {
        let mut work = self.frame.get();
        work.update += elapsed;
        work.ticks += ran.max(0) as u64;
        work.repeats += current.resimulated - previous.resimulated;
        work.corrections += current.restores - previous.restores;
        work.stalls += current.stalls - previous.stalls;
        self.frame.set(work);
    }

    pub fn draw(&self, elapsed: std::time::Duration) {
        let mut work = self.frame.get();
        work.draw += elapsed;
        self.frame.set(work);
    }

    pub fn take(&self) -> TickWork {
        self.frame.take()
    }
}

#[derive(Default)]
pub struct Live {
    pub rom: Option<[u8; 32]>,
    pub menu: Option<Box<crate::launcher::Playing>>,
    pub settings: Settings,
    pub counters: Counters,
    display: Option<MonitorHandle>,
    pub instance: Option<w::Instance>,
}

#[derive(Default)]
pub struct Player<'a> {
    pub controls: crate::local::Controls<'a>,
    pub progress: Option<crate::launcher::progress::Sink>,
    pub live: Live,
}

impl<'a> Player<'a> {
    pub fn new(controls: crate::local::Controls<'a>, menu: &Menu, digest: [u8; 32]) -> Self {
        Self {
            controls,
            progress: None,
            live: Live {
                rom: Some(digest),
                settings: menu.settings.clone(),
                display: menu.display.clone(),
                instance: menu.instance.clone(),
                ..Default::default()
            },
        }
    }
}
