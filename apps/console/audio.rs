//! A Game can only enqueue intents. Output has no path back into its VM.
mod capture;
mod device;
mod mixer;
mod music;

use crate::{Budgets, Failure, Pool, Reservation, Result, Run};
use ax_core::{cartridge::SoundBank, game::AudioTick};
pub use capture::Plan;
use device::Device;
pub(crate) use device::Playback;
use mixer::{FRAMES, Mixer, RATE};
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Levels {
    pub music: u8,
    pub sfx: u8,
    pub music_muted: bool,
    pub sfx_muted: bool,
}

#[cfg(desktop)]
impl Levels {
    pub fn valid(&self) -> bool {
        self.music <= 100 && self.sfx <= 100
    }
}

impl Default for Levels {
    fn default() -> Self {
        Self {
            music: 100,
            sfx: 100,
            music_muted: false,
            sfx_muted: false,
        }
    }
}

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
        slot: Option<u8>,
        route: Route,
    ) -> Result<Option<Self>> {
        if !rom.has_audio() {
            return Ok(None);
        }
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
            };
        let work = budgets.reserve(Pool::Temporary, bytes).map_err(|_| {
            let available = budgets.remaining(Pool::Temporary);
            Failure::host("audio_memory", "audio").detail(format!(
                "The mixer alone needs {bytes} temporary bytes. Only {available} remain. Shortening the recording won't help."
            ))
        })?;
        let mixer = Mixer::new(rom, slot, budgets)?;
        let device = lead.map(|ticks| Device::open(ticks, route == Route::Playback));
        Ok(Some(Self {
            budgets,
            mixer,
            slot,
            device,
            route,
            capture: None,
            _work: work,
        }))
    }

    pub fn record(&mut self, plan: Plan, run: &mut Run<'_>) -> Result<()> {
        self.capture = Some(capture::Capture::new(
            plan,
            self.budgets,
            run.pictures
                .as_ref()
                .map_or(0, |p| p.next_recording_bytes()),
            &mut run.limits["audio"],
        )?);
        Ok(())
    }

    pub fn playback(&self) -> Option<Playback> {
        self.device.as_ref().map(|device| device.controls.clone())
    }

    pub fn tick(&mut self, tick: AudioTick<'_>) {
        let mut capture = self.capture.as_mut().filter(|c| c.includes(tick.tick));
        self.mixer.begin(&tick, |id, sample, looping| {
            if let Some(c) = capture.as_mut() {
                c.cue(tick.tick, id, sample, looping)
            }
        });
        if let Some(levels) = self.device.as_ref().and_then(|d| d.controls.levels()) {
            let gain = |level: u8, muted| if muted { 0. } else { f32::from(level) / 100. };
            self.mixer.set_levels(
                gain(levels.music, levels.music_muted),
                gain(levels.sfx, levels.sfx_muted),
            );
        }
        let mut block = [[0.; 2]; FRAMES];
        // Empty stretches before a capture must advance the same confirmed clocks.
        let render = self.device.is_some() || capture.is_some();
        self.mixer.pull(&mut block, render);
        if let Some(c) = capture {
            c.append(&block)
        }
        if let Some(device) = &mut self.device {
            device.push(block)
        }
    }

    pub fn start_playback(&self) {
        if let Some(stream) = self.device.as_ref().and_then(|d| d.stream.as_ref()) {
            stream.start_playback();
        }
    }

    pub fn drain(&self) {
        if let Some(stream) = self.device.as_ref().and_then(|d| d.stream.as_ref()) {
            stream.drain()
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
        let stream = self.device.and_then(|d| d.stream);
        info["route"] = serde_json::json!(match self.route {
            Route::Muted => "muted",
            Route::Live | Route::Network(_) | Route::Playback if stream.is_some() => "device",
            Route::Live | Route::Network(_) | Route::Playback => "device_unavailable",
            Route::Silent if self.capture.is_some() => "capture",
            Route::Silent => "silent",
        });
        if let Some(stream) = stream {
            info["device"] = stream.receipt()
        }
        if self.capture.is_some() && self.mixer.music.stats.errors != 0 {
            return Err(Failure::host("music_decode", "audio"));
        }
        if let Some(capture) = self.capture {
            capture.finish(dir, run)?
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
    for (chunk, first_audible) in [(FRAMES, 0), (31, 0), (31, 3)] {
        slot.read_rom(cart.bytes(), None).unwrap();
        let rom = slot.installed().unwrap();
        let open = || Output::new(rom.audio(), &budgets, None, Route::Silent);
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
                mixer.pull(part, tick >= first_audible);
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
            let resume = first_audible * FRAMES;
            assert!(song[..resume].iter().all(|s| *s == [0.; 2]));
            assert!(reference[resume..] == song[resume..]);
        }
        drop(output);
        // Start the coin and a song together. Each player control should
        // isolate its own bus, then rejoin at the same sample after one ramp.
        if chunk == FRAMES {
            for stream in [0, 2] {
                let audition = |music, sfx| {
                    let mut output = open().unwrap().unwrap();
                    let mix = &mut output.mixer;
                    let sounds = [
                        Sound::Voice {
                            id: 2,
                            sample: 0,
                            looping: true,
                            gain: 0.5,
                            listener_gain: [1.; ax_core::input::MAX_SLOTS],
                            pitch: 1.,
                            pan: 0.,
                            source: None,
                        },
                        Sound::Music {
                            id: 1,
                            stream: Some(stream),
                            gain: 0.5,
                            looping: true,
                            seek: None,
                            fade: 0,
                        },
                    ];
                    mix.set_levels(music, sfx);
                    mix.begin(
                        &AudioTick {
                            tick: 0,
                            lag: 0,
                            sounds: &sounds,
                            pending: 1,
                        },
                        |_, _, _| {},
                    );
                    let mut samples = [[0.; 2]; 3 * FRAMES];
                    mix.pull(&mut samples[..FRAMES], true);
                    mix.set_levels(1., 1.);
                    for part in samples[FRAMES..].chunks_mut(31) {
                        mix.pull(part, true);
                    }
                    assert_eq!(mix.music.stats.errors, 0);
                    samples
                };
                let song = audition(1., 0.);
                let coin = audition(0., 1.);
                let both = audition(0.5, 0.25);
                let steady = audition(1., 1.);
                assert!(song[..FRAMES].iter().any(|s| *s != [0.; 2]));
                assert!(coin[..FRAMES].iter().any(|s| *s != [0.; 2]));
                for i in 0..FRAMES {
                    assert_eq!(
                        both[i],
                        std::array::from_fn(|c| song[i][c] * 0.5 + coin[i][c] * 0.25)
                    );
                }
                for sample in [&song, &coin, &both] {
                    assert!(sample[2 * FRAMES..] == steady[2 * FRAMES..]);
                }
            }
        }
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
