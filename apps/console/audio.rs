//! A Game can only enqueue intents. Output has no path back into its VM.
mod capture;
mod device;
mod mixer;

use crate::{Budgets, Failure, Pool, Reservation, Result, Run};
use ax_core::{cartridge::Rom, game::AudioTick};
pub use capture::Plan;
use device::Device;
#[cfg(windows)]
pub(crate) use device::Mute;
use mixer::{FRAMES, Mixer, RATE};
use std::path::Path;

#[derive(Clone, Copy, PartialEq)]
pub enum Route {
    Silent,
    Muted,
    Live,
    Network,
}

pub struct Output<'a> {
    mixer: Mixer<'a>,
    slot: Option<u8>,
    device: Option<Device>,
    route: Route,
    capture: Option<capture::Capture<'a>>,
    _work: Reservation<'a>,
}

impl<'a> Output<'a> {
    pub fn new(
        rom: &'a Rom<'a>,
        budgets: &'a Budgets,
        local: Option<u8>,
        route: Route,
        plan: Option<Plan>,
    ) -> Result<Option<Self>> {
        if rom.samples().len() == 0 {
            if plan.is_some() {
                return Err(Failure::input("no_samples", "audio"));
            }
            return Ok(None);
        }
        let slot = plan.as_ref().and_then(|p| p.slot).or(local);
        let audible = matches!(route, Route::Live | Route::Network);
        let bytes = Mixer::BYTES
            + if audible { device::BUFFER_BYTES } else { 0 }
            + plan.as_ref().map_or(0, Plan::bytes);
        let work = budgets
            .reserve(Pool::Temporary, bytes)
            .map_err(|_| Failure::host("audio_memory", "audio"))?;
        let device = if audible {
            Device::open(route == Route::Network)
        } else {
            None
        };
        Ok(Some(Self {
            mixer: Mixer::new(rom, slot),
            slot,
            device,
            route,
            capture: plan.map(capture::Capture::new),
            _work: work,
        }))
    }

    #[cfg(windows)]
    pub fn mute(&self) -> Option<Mute> {
        self.device.as_ref().map(Device::mute)
    }

    pub fn tick(&mut self, tick: AudioTick<'_>) {
        let mut capture = self.capture.as_mut().filter(|c| c.includes(tick.tick));
        self.mixer.begin(&tick, |id, sample, looping| {
            if let Some(c) = capture.as_mut() {
                c.cue(tick.tick, id, sample, looping)
            }
        });
        let mut block = [[0.; 2]; FRAMES];
        self.mixer.pull(&mut block);
        if let Some(c) = capture {
            c.append(&block)
        }
        if let Some(device) = &mut self.device {
            device.push(block)
        }
    }

    pub fn drain(&self) {
        if let Some(device) = &self.device {
            device.drain()
        }
    }

    pub fn finish(self, dir: &Path, run: &mut Run<'_>) -> Result<()> {
        let info = run.audio.get_or_insert_with(|| serde_json::json!({}));
        info["mix"] = serde_json::json!(self.mixer.stats);
        info["sample_rate"] = RATE.into();
        info["frames_per_tick"] = FRAMES.into();
        info["listener_slot"] = self.slot.into();
        info["route"] = serde_json::json!(match self.route {
            Route::Muted => "muted",
            Route::Live | Route::Network if self.device.is_some() => "device",
            Route::Live | Route::Network => "device_unavailable",
            Route::Silent if self.capture.is_some() => "capture",
            Route::Silent => "silent",
        });
        if let Some(device) = self.device {
            info["device"] = device.receipt()
        }
        if let Some(capture) = self.capture {
            capture.finish(dir, run)?
        }
        Ok(())
    }
}
