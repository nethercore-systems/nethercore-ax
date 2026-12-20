//! A Game can only enqueue intents. Output has no path back into its VM.
mod capture;
mod device;
mod mixer;
mod music;

use crate::{Budgets, Failure, Pool, Reservation, Result, Run};
use ax_core::{cartridge::SoundBank, game::AudioTick};
pub use capture::Plan;
use device::Device;
pub(crate) use device::Mute;
use mixer::{FRAMES, Mixer, RATE};
use std::path::Path;

#[derive(Clone, Copy, PartialEq)]
pub enum Route {
    Silent,
    Muted,
    Live,
    Network(usize),
    Playback,
}

pub struct Output<'a> {
    budgets: &'a Budgets,
    mixer: Mixer<'a>,
    slot: Option<u8>,
    device: Option<Device>,
    route: Route,
    capture: Option<capture::Capture<'a>>,
    _work: Reservation<'a>,
}

impl<'a> Output<'a> {
    pub fn new(
        rom: &'a SoundBank<'a>,
        budgets: &'a Budgets,
        local: Option<u8>,
        route: Route,
        plan: Option<Plan>,
    ) -> Result<Option<Self>> {
        if !rom.has_audio() {
            if plan.is_some() {
                return Err(Failure::input("no_samples", "audio"));
            }
            return Ok(None);
        }
        let slot = plan.as_ref().and_then(|p| p.slot).or(local);
        let lead = match route {
            Route::Live | Route::Playback => Some(0),
            Route::Network(window) => Some(window),
            Route::Silent | Route::Muted => None,
        };
        let count = rom.music_count();
        let bytes = Mixer::BYTES
            + music::Music::bytes(count, rom.stream_count())
            + if lead.is_some() {
                device::BUFFER_BYTES
            } else {
                0
            }
            + plan.as_ref().map_or(0, Plan::bytes);
        let mut work = budgets
            .reserve(Pool::Temporary, bytes)
            .map_err(|_| {
                let failure = Failure::host("audio_memory", "audio");
                if plan.is_some() {
                    failure.detail(format!(
                        "Mixing and capture need {bytes} bytes of temporary memory. Use a shorter audio interval within the same run."
                    ))
                } else {
                    failure
                }
            })?;
        // Check the full mix and export up front. The WAV does not exist
        // during play, so confirmed cameras can use that staging space.
        if let Some(plan) = &plan {
            work.shrink_to(bytes - plan.wav_bytes());
        }
        let mixer = Mixer::new(rom, slot, budgets)?;
        let device = lead.and_then(|ticks| Device::open(ticks, route == Route::Playback));
        Ok(Some(Self {
            budgets,
            mixer,
            slot,
            device,
            route,
            capture: plan.map(capture::Capture::new),
            _work: work,
        }))
    }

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

    pub fn start_playback(&self) {
        if let Some(device) = &self.device {
            device.start_playback();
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
        if let Some(stats) = self.mixer.music.report() {
            info["music"] = stats;
        }
        info["sample_rate"] = RATE.into();
        info["frames_per_tick"] = FRAMES.into();
        info["listener_slot"] = self.slot.into();
        info["route"] = serde_json::json!(match self.route {
            Route::Muted => "muted",
            Route::Live | Route::Network(_) | Route::Playback if self.device.is_some() => "device",
            Route::Live | Route::Network(_) | Route::Playback => "device_unavailable",
            Route::Silent if self.capture.is_some() => "capture",
            Route::Silent => "silent",
        });
        if let Some(device) = self.device {
            info["device"] = device.receipt()
        }
        if self.capture.is_some() && self.mixer.music.stats.errors != 0 {
            return Err(Failure::host("music_decode", "audio"));
        }
        if let Some(capture) = self.capture {
            capture.finish(self.budgets, dir, run)?
        }
        Ok(())
    }
}

#[test]
fn cue_desk_can_unload_mid_crossfade_and_play_again() {
    use ax_core::game::Sound;
    use std::fs;
    crate::ax_compile_worker();
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    fs::copy(
        "tests/fixtures/trackers/lantern.mod",
        root.join("lantern.mod"),
    )
    .unwrap();
    fs::copy("examples/cue/main.luau", root.join("main.luau")).unwrap();
    for (from, to) in [("pickup", "coin"), ("title-loop", "title")] {
        fs::copy(
            format!("tests/fixtures/media-kit/{from}.wav"),
            root.join(format!("{to}.wav")),
        )
        .unwrap();
    }
    let manifest = include_str!("../../examples/cue/ax.toml");
    fs::write(
        root.join("ax.toml"),
        format!("{manifest}\nwin = {{source='coin.wav', usage='music'}}\n[trackers]\nlamp='lantern.mod'\n"),
    )
    .unwrap();
    let cart = ax_core::cartridge::export::build(root).unwrap();
    project.close().unwrap();
    let budgets = Budgets::new(32 << 20);
    let mut slot = crate::CartridgeSlot::new(&budgets);
    let mut reference = vec![];
    let mut required = 0;
    for chunk in [FRAMES, 31] {
        slot.read_rom(cart.bytes(), None).unwrap();
        let rom = slot.installed().unwrap();
        let open = || Output::new(rom.audio(), &budgets, None, Route::Silent, None);
        let available = budgets.remaining(Pool::Resident);
        if required > 0 {
            let hold = budgets
                .reserve(Pool::Resident, available - required + 1)
                .unwrap();
            let fault = open().err().expect("one byte short");
            assert_eq!(fault.reason, "audio_memory");
            drop(hold);
            assert_eq!(budgets.remaining(Pool::Resident), available);
        }
        let mut output = open().unwrap().unwrap();
        required = available - budgets.remaining(Pool::Resident);
        assert!(required > 0);
        let mixer = &mut output.mixer;
        // Return to the module while it is still fading out.
        let sequence = [(0, 542000), (1, 0), (2, 1), (0, 0), (2, 0)];
        let mut song = [[0.; 2]; 5 * FRAMES];
        for (tick, (track, frame)) in sequence.into_iter().enumerate() {
            let command = Sound::Music {
                id: 1,
                stream: Some(track),
                gain: 0.5,
                looping: true,
                seek: Some(frame),
                fade: if tick == 0 { 0 } else { 960 },
            };
            mixer.begin(
                &AudioTick {
                    tick: tick as _,
                    lag: 0,
                    sounds: &[command],
                    pending: 1,
                },
                |_, _, _| {},
            );
            for part in song[tick * FRAMES..(tick + 1) * FRAMES].chunks_mut(chunk) {
                mixer.pull(part);
            }
        }
        assert_eq!(mixer.music.stats.starts, 5);
        assert_eq!(mixer.music.stats.refused, 0);
        assert_eq!(mixer.music.stats.active, 2);
        assert_eq!(mixer.music.stats.wraps, 1);
        assert_eq!(mixer.music.stats.errors, 0);
        assert!(song.iter().any(|&s| s != [0.; 2]));
        if reference.is_empty() {
            reference.extend(song);
        } else {
            assert!(reference == song);
        }
        drop(output);
        slot.unload();
        assert!(
            slot.read_rom(&cart.bytes()[..cart.bytes().len() - 1], None)
                .is_err()
        );
        assert!(slot.installed().is_none());
        for pool in [Pool::Temporary, Pool::Resident] {
            assert_eq!(budgets.usage(pool).live, 0);
        }
    }
}
