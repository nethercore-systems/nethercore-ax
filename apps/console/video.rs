//! Local Windows display choices. A cartridge never sees this list or a
//! driver's device identifier. Re-enumerate on the actual game surface.
use crate::surface;
use serde::{Deserialize, Serialize};
use wgpu as w;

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

pub fn available(instance: &w::Instance, surface: &w::Surface<'_>) -> Vec<w::Adapter> {
    let mut devices = pollster::block_on(instance.enumerate_adapters(w::Backends::all()));
    // Some Windows drivers list the same physical endpoint twice under
    // one backend. Keep other APIs and genuinely different boards distinct.
    let mut seen = std::collections::BTreeSet::new();
    devices.retain(|a| {
        a.get_info().device_type != w::DeviceType::Cpu
            && a.is_surface_supported(surface)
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
    failed: impl Fn() + Send + Sync + Clone + 'static,
) -> Result<(w::Adapter, w::Device, w::Queue), &'static str> {
    let mut devices = available(instance, surface);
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
    surface::device(instance, Some(surface), true, failed)
}

#[derive(Default)]
pub struct Menu {
    pub settings: Settings,
    pub adapters: Vec<(String, String)>,
}

impl Menu {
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

#[derive(Clone, Default)]
pub struct Counters(std::rc::Rc<std::cell::Cell<TickWork>>);

impl Counters {
    pub fn update(
        &self,
        elapsed: std::time::Duration,
        ran: i32,
        previous: ax_core::game::Work,
        current: ax_core::game::Work,
    ) {
        let mut work = self.0.get();
        work.update += elapsed;
        work.ticks += ran.max(0) as u64;
        work.repeats += current.resimulated - previous.resimulated;
        work.corrections += current.restores - previous.restores;
        work.stalls += current.stalls - previous.stalls;
        self.0.set(work);
    }

    pub fn draw(&self, elapsed: std::time::Duration) {
        let mut work = self.0.get();
        work.draw += elapsed;
        self.0.set(work);
    }

    pub fn take(&self) -> TickWork {
        self.0.take()
    }
}

#[derive(Default)]
pub struct Live {
    pub settings: Settings,
    pub counters: Counters,
}

#[derive(Default)]
pub struct Player<'a> {
    pub controls: crate::local::Controls<'a>,
    pub live: Live,
}

impl<'a> Player<'a> {
    pub fn new(controls: crate::local::Controls<'a>, settings: &Settings) -> Self {
        Self {
            controls,
            live: Live {
                settings: settings.clone(),
                ..Default::default()
            },
        }
    }
}
