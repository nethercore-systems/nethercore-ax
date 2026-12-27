//! One stereo mix for every output. Only confirmed tick records reach here.
use super::music::{Level, Music};
use ax_core::{
    cartridge::{Sample, SoundBank},
    game::{AudioTick, Sound},
};
use glam::DVec3;
use serde::Serialize;

pub use crate::launch::mix::Stereo;
pub use crate::launch::{MIX_FRAMES as FRAMES, MIX_RATE as RATE};
pub type Block = [Stereo; FRAMES];

// Provisional presentation work budget. A full mixer keeps existing voices
// and refuses new starts in call order. It never changes Game execution.
const VOICES: usize = 128;

#[derive(Clone, Copy)]
struct Listener {
    at: DVec3,
    right: DVec3,
}

impl Listener {
    fn select(sounds: &[Sound], local: Option<u8>) -> Self {
        let mut shared = Self {
            at: DVec3::ZERO,
            right: DVec3::X,
        };
        for &sound in sounds {
            if let Sound::Listener {
                slot,
                position,
                right,
            } = sound
            {
                let ear = Self {
                    at: glam::Vec3::from(position).as_dvec3(),
                    right: glam::Vec3::from(right).as_dvec3().normalize(),
                };
                if Some(slot) == local {
                    return ear;
                }
                if slot == 0 {
                    shared = ear
                }
            }
        }
        shared
    }

    fn levels(&self, gain: f32, pan: f32, source: Option<([f32; 3], f64)>) -> Stereo {
        let mut level = f64::from(gain) / 32768.;
        let mut balance = f64::from(pan);
        if let Some((position, radius)) = source {
            let delta = glam::Vec3::from(position).as_dvec3() - self.at;
            let distance = delta.length();
            if distance > 0. {
                level *= (radius / distance).min(1.);
                balance = (balance + delta.dot(self.right) / distance).clamp(-1., 1.);
            }
        }
        [
            (level * (1. - balance.max(0.))) as f32,
            (level * (1. + balance.min(0.))) as f32,
        ]
    }
}

struct Voice<'a> {
    id: u32,
    asset: usize,
    sample: Sample<'a>,
    looping: bool,
    gain: f32,
    pan: f32,
    source: Option<([f32; 3], f64)>,
    levels: Stereo,
    // Numerator in source frames times RATE. Integral rates at unity pitch
    // stay exact, including a 44.1 kHz loop after many small pulls.
    cursor: f64,
    step: f64,
}

impl Voice<'_> {
    fn mix(&mut self, out: &mut [Stereo], render: bool) -> bool {
        let s = &self.sample;
        let range = if self.looping {
            s.loop_frames.clone().unwrap_or(0..s.frames)
        } else {
            0..s.frames
        };
        let render = render && self.levels != [0.; 2];
        let stride = usize::from(s.channels);
        let start = f64::from(range.start) * f64::from(RATE);
        let end = f64::from(range.end) * f64::from(RATE);
        for frame in out {
            if render {
                let source = self.cursor / f64::from(RATE);
                // A fractional position immediately below end can round up on division.
                let index = (source as usize).min(range.end as usize - 1);
                let fraction = (source - index as f64) as f32;
                let next = if index + 1 < range.end as usize {
                    Some(index + 1)
                } else {
                    self.looping.then_some(range.start as usize)
                };
                let sample = |lane| {
                    let a = f32::from(s.pcm[index * stride + lane]);
                    let b = next.map_or(0., |i| f32::from(s.pcm[i * stride + lane]));
                    a + (b - a) * fraction
                };
                let left = sample(0);
                let right = if stride == 1 { left } else { sample(1) };
                frame[0] += left * self.levels[0];
                frame[1] += right * self.levels[1];
            }
            // Adding pitch once per sample preserves fractional loop boundaries on resume.
            self.cursor += self.step;
            if self.cursor >= end {
                if !self.looping {
                    return false;
                }
                self.cursor = start + (self.cursor - end) % (end - start);
            }
        }
        true
    }
}

#[derive(Default, Serialize)]
pub struct Stats {
    pub starts: u64,
    pub refused: u64,
    pub peak_voices: usize,
    pub peak_pending_ticks: usize,
    pub max_confirmation_lag: i32,
    pub ticks: u64,
}

pub struct Mixer<'a> {
    rom: &'a SoundBank<'a>,
    local: Option<u8>,
    voices: Vec<Voice<'a>>,
    pub music: Music<'a>,
    pub stats: Stats,
    music_gain: Level,
    sfx_gain: Level,
    started: bool,
}

impl<'a> Mixer<'a> {
    pub const BYTES: usize = VOICES * size_of::<Voice<'a>>() + size_of::<Block>();

    pub fn new(
        rom: &'a SoundBank<'a>,
        local: Option<u8>,
        budgets: &'a crate::Budgets,
    ) -> crate::Result<Self> {
        Ok(Self {
            rom,
            local,
            voices: Vec::with_capacity(VOICES),
            music: Music::new(rom, budgets)?,
            stats: Stats::default(),
            music_gain: Level::unity(),
            sfx_gain: Level::unity(),
            started: false,
        })
    }

    // Player volume belongs to the confirmed mix. It never changes a Game cue.
    pub fn set_levels(&mut self, music: f32, sfx: f32) {
        let fade = if self.started { FRAMES as u32 } else { 0 };
        self.music_gain.set(music, fade);
        self.sfx_gain.set(sfx, fade);
    }

    pub fn begin(&mut self, tick: &AudioTick<'_>, mut started: impl FnMut(u32, &'a str, bool)) {
        let ear = Listener::select(tick.sounds, self.local);
        self.stats.ticks += 1;
        self.stats.max_confirmation_lag = self.stats.max_confirmation_lag.max(tick.lag);
        self.stats.peak_pending_ticks = self.stats.peak_pending_ticks.max(tick.pending);
        self.voices.retain(|v| {
            !v.looping
                || tick.sounds.iter().any(|s| {
                    matches!(*s, Sound::Voice { id, sample, looping: true, .. }
                    if id == v.id && sample == v.asset)
                })
        });
        for &sound in tick.sounds {
            if let Sound::Music { id, looping, .. } = sound {
                if let Some(name) = self.music.command(sound) {
                    self.stats.starts += 1;
                    started(id, name, looping);
                }
                continue;
            }
            let Sound::Voice {
                id,
                sample: asset,
                looping,
                gain,
                listener_gain,
                pitch,
                pan,
                source,
            } = sound
            else {
                continue;
            };
            let gain = match self.local {
                Some(slot) => gain * listener_gain[usize::from(slot) - 1],
                None => gain,
            };
            if looping && let Some(v) = self.voices.iter_mut().find(|v| v.looping && v.id == id) {
                v.step = f64::from(v.sample.sample_rate) * pitch;
                v.gain = gain;
                v.pan = pan;
                v.source = source;
                continue;
            }
            if self.voices.len() == VOICES {
                self.stats.refused += 1;
                continue;
            }
            let sample = self.rom.sample_at(asset).expect("admitted Game sample");
            self.stats.starts += 1;
            started(id, sample.id, looping);
            self.voices.push(Voice {
                id,
                asset,
                looping,
                gain,
                pan,
                source,
                levels: [0.; 2],
                cursor: 0.,
                step: f64::from(sample.sample_rate) * pitch,
                sample,
            });
        }
        for v in &mut self.voices {
            v.levels = ear.levels(v.gain, v.pan, v.source);
        }
        self.stats.peak_voices = self.stats.peak_voices.max(self.voices.len());
    }

    pub fn pull(&mut self, out: &mut [Stereo], render: bool) {
        self.started |= !out.is_empty();
        if render {
            out.fill([0.; 2]);
        }
        self.voices.retain_mut(|v| v.mix(out, render));
        if !render {
            self.sfx_gain.advance(out.len());
        } else if !self.sfx_gain.is_unity() {
            for frame in out.iter_mut() {
                let gain = self.sfx_gain.value();
                frame[0] *= gain;
                frame[1] *= gain;
                self.sfx_gain.advance(1);
            }
        }
        self.music.pull(out, self.music_gain, render);
        self.music_gain.advance(out.len());
    }
}

#[test]
fn pulse_motor_survives_partitioned_pulls_and_a_full_mixer() {
    crate::ax_compile_worker();
    let cart = ax_core::cartridge::export::build(std::path::Path::new("examples/pulse")).unwrap();
    let budgets = crate::Budgets::new(32 << 20);
    let mut slot = crate::CartridgeSlot::new(&budgets);
    slot.read_rom(cart.bytes(), None).unwrap();
    let rom = slot.installed().unwrap();
    let mut whole = Mixer::new(rom.audio(), None, &budgets).unwrap();
    let mut split = Mixer::new(rom.audio(), None, &budgets).unwrap();
    let motor = rom.samples().position(|s| s.id == "drive").unwrap();
    let voice = |id, pitch| Sound::Voice {
        id,
        sample: motor,
        looping: true,
        gain: 0.5,
        listener_gain: [1.; ax_core::input::MAX_SLOTS],
        pitch,
        pan: 0.,
        source: None,
    };
    let mut a = [[0.; 2]; FRAMES];
    let mut b = a;
    // Fill every free voice, stop them, then start a motor and resume capture
    // after a loop with changing pitch. Both mixers see every confirmed row.
    for tick in 0..54 {
        let sounds = match tick {
            0..=24 => vec![voice(0, 1.)],
            25 => (0..=VOICES as u32).map(|id| voice(id, 1.)).collect(),
            26 => Vec::new(),
            _ => vec![voice(1, 0.8171234567 + f64::from(tick) * 0.017)],
        };
        let capture = !(27..48).contains(&tick);
        let row = AudioTick {
            tick,
            lag: 0,
            sounds: &sounds,
            pending: 1,
        };
        whole.begin(&row, |_, _, _| {});
        split.begin(&row, |_, _, _| {});
        // The recording starts while the motor is out of earshot.
        let inaudible = (48..51).contains(&tick);
        if inaudible {
            split.voices[0].levels = [0.; 2];
        }
        whole.pull(&mut a, true);
        for part in b.chunks_mut(31) {
            split.pull(part, capture);
        }
        if inaudible {
            assert!(b.iter().all(|frame| *frame == [0.; 2]));
        }
        if capture && !inaudible {
            assert!(a == b, "different samples at tick {tick}");
        } else {
            assert_eq!(whole.voices[0].cursor, split.voices[0].cursor);
        }
        if tick < 25 {
            assert_eq!(whole.stats.starts, 1);
            let sample = &whole.voices[0].sample;
            assert_eq!(
                a[0][0],
                f32::from(sample.pcm[(tick as usize * FRAMES / 2) % 4800]) / 65536.
            );
        } else if tick == 26 {
            for mixer in [&whole, &split] {
                assert_eq!(mixer.stats.refused, 1);
                assert_eq!(mixer.stats.starts, VOICES as u64);
                assert!(mixer.voices.is_empty());
            }
            assert_eq!(a, [[0.; 2]; FRAMES]);
        }
    }
}
