//! Streamed and sequenced music runs on the confirmed-tick producer. The audio callback
//! receives the same finished stereo blocks as it does for sample voices.
use super::mixer::{RATE, Stereo};
use crate::{Budgets, Failure, Pool, Reservation, Result};
use ax_core::cartridge::{
    SoundBank, Track,
    opus::{STEP, Stream},
};
use opus::{Channels, Decoder};
use serde::Serialize;

// A provisional playback budget, including outgoing fades. No limit on
// track duration or catalog size is derived from the number playing now.
const PLAYERS: usize = 8;
const PACKET: usize = STEP as usize;
type Pcm = [i16; PACKET * 2];

#[derive(Default, Serialize)]
pub struct Stats {
    pub starts: u64,
    pub seeks: u64,
    pub wraps: u64,
    pub refused: u64,
    pub errors: u64,
    pub packets: u64,
    pub peak_players: usize,
    pub active: usize,
}

struct Opus<'a> {
    stream: Stream<'a>,
    decoder: Decoder,
    // Keep the previous packet too. Even a two-frame loop across a
    // packet boundary must not repeatedly reset and prime the decoder.
    pcm: Box<[Pcm; 2]>,
    next: usize,
}

impl<'a> Opus<'a> {
    fn new(stream: Stream<'a>) -> Option<Self> {
        let channels = if stream.channels == 1 {
            Channels::Mono
        } else {
            Channels::Stereo
        };
        Some(Self {
            stream,
            decoder: Decoder::new(RATE, channels).ok()?,
            pcm: Box::new([[0; PACKET * 2]; 2]),
            next: 0,
        })
    }

    fn samples(&mut self, frame: u32, stats: &mut Stats) -> Option<&[i16]> {
        let position = frame + u32::from(self.stream.pre_skip);
        let packet = (position / STEP) as usize;
        let channels = usize::from(self.stream.channels);
        if packet > self.next || packet + 2 < self.next {
            self.decoder.reset_state().ok()?;
            self.next = self.stream.seek(frame)?.0;
        }
        while self.next <= packet {
            let data = self.stream.packet(self.next)?;
            let buffer = &mut self.pcm[self.next % 2][..PACKET * channels];
            if self.decoder.decode(data, buffer, false).ok()? != PACKET {
                return None;
            }
            self.next += 1;
            stats.packets += 1;
        }
        let skip = (position % STEP) as usize * channels;
        Some(&self.pcm[packet % 2][skip..PACKET * channels])
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Level {
    from: f32,
    to: f32,
    duration: u32,
    left: u32,
}

impl Level {
    pub(super) fn unity() -> Self {
        Self {
            from: 1.,
            to: 1.,
            duration: 0,
            left: 0,
        }
    }
    pub(super) fn set(&mut self, value: f32, fade: u32) {
        if self.to != value {
            self.ramp(value, fade);
        }
    }
    pub(super) fn is_unity(&self) -> bool {
        self.left == 0 && self.to == 1.
    }
    pub(super) fn value(&self) -> f32 {
        if self.left == 0 {
            return self.to;
        }
        self.to + (self.from - self.to) * (self.left as f32 / self.duration as f32)
    }
    fn ramp(&mut self, to: f32, duration: u32) {
        self.from = self.value();
        self.to = to;
        self.duration = duration;
        self.left = duration;
    }
    pub(super) fn advance(&mut self, frames: usize) {
        self.left = self
            .left
            .saturating_sub(frames.min(u32::MAX as usize) as u32);
    }
}

struct Module {
    payload: usize,
    player: ax_tracker::Player,
}

enum Reader<'a> {
    Stream(Opus<'a>),
    Module(usize),
}

struct Player<'a> {
    id: u32,
    asset: usize,
    reader: Reader<'a>,
    at: u32,
    looping: bool,
    ending: bool,
    gain: Level,
}

impl Player<'_> {
    fn cursor(&self) -> Option<usize> {
        match self.reader {
            Reader::Module(i) => Some(i),
            Reader::Stream(_) => None,
        }
    }

    fn seek(&mut self, position: u32, modules: &mut [Module]) -> Option<()> {
        match &self.reader {
            Reader::Stream(_) => self.at = position,
            Reader::Module(index) => modules[*index].player.seek(position).ok()?,
        }
        Some(())
    }

    fn mix(
        &mut self,
        mut out: &mut [Stereo],
        modules: &mut [Module],
        stats: &mut Stats,
        mut music_gain: Level,
        render: bool,
    ) -> Option<bool> {
        while !out.is_empty() {
            let (pcm, channels, done) = match &mut self.reader {
                Reader::Stream(reader) => {
                    let s = &reader.stream;
                    let channels = usize::from(s.channels);
                    let range = if self.looping {
                        s.loop_frames.clone().unwrap_or(0..s.frames)
                    } else {
                        0..s.frames
                    };
                    if self.at >= range.end {
                        self.at = range.start;
                    }
                    let pcm = reader.samples(self.at, stats)?;
                    let count = out
                        .len()
                        .min(pcm.len() / channels)
                        .min((range.end - self.at) as usize);
                    self.at += count as u32;
                    let end = self.at == range.end;
                    if end && self.looping {
                        self.at = range.start;
                        stats.wraps += 1;
                    }
                    (&pcm[..count * channels], channels, end && !self.looping)
                }
                Reader::Module(index) => {
                    let (pcm, wrap) = modules[*index].player.read(out.len(), self.looping).ok()?;
                    stats.wraps += u64::from(wrap);
                    (pcm, 2, pcm.is_empty())
                }
            };
            let count = pcm.len() / channels;
            // Opus packets, tracker wraps and decode errors are observable even when silent.
            if render {
                for (dest, sample) in out[..count].iter_mut().zip(pcm.chunks_exact(channels)) {
                    let gain = self.gain.value() / 32768. * music_gain.value();
                    dest[0] += f32::from(sample[0]) * gain;
                    dest[1] += f32::from(sample[channels - 1]) * gain;
                    self.gain.advance(1);
                    music_gain.advance(1);
                    if self.ending && self.gain.left == 0 {
                        break;
                    }
                }
            } else {
                self.gain.advance(count);
            }
            if done || (self.ending && self.gain.left == 0) {
                return Some(false);
            }
            out = &mut out[count..];
        }
        Some(true)
    }
}

pub struct Music<'a> {
    tracks: Vec<(&'a str, Track<'a>)>,
    modules: Vec<Module>,
    module_bytes: usize,
    _resident: Reservation<'a>,
    players: Vec<Player<'a>>,
    pub stats: Stats,
}

impl<'a> Music<'a> {
    pub fn bytes(count: usize, streams: usize) -> usize {
        if count == 0 {
            return 0;
        }
        let opus = if streams == 0 {
            0
        } else {
            // SAFETY: a pure size query for libopus's largest supported channel count.
            let decoder = unsafe { opusic_sys::opus_decoder_get_size(2) } as usize;
            size_of::<[Pcm; 2]>() + decoder
        };
        count * size_of::<(&str, Track<'_>)>()
            + (count - streams) * size_of::<Module>()
            + PLAYERS * (size_of::<Player<'_>>() + opus)
    }

    pub fn new(rom: &'a SoundBank<'a>, budgets: &'a Budgets) -> Result<Self> {
        let mut tracks = Vec::with_capacity(rom.music_count());
        let mut modules: Vec<Module> = Vec::with_capacity(rom.music_count() - rom.stream_count());
        let mut module_bytes = 0;
        let memory = || Failure::host("audio_memory", "trackers");
        let limit = budgets.remaining(Pool::Resident);
        for (id, track) in rom.music() {
            if let Track::Module {
                index,
                format,
                bytes,
                orders,
            } = track
                // Each declared track can run independently. Extra aliases
                // share the source bytes and need at most PLAYERS clocks.
                && modules.iter().filter(|m| m.payload == index).count() < PLAYERS
            {
                // libxmp tests the XM title before the MOD magic and counts
                // even unused orders when locating the sample bank. Present
                // only the validated MOD layout. Keep the original in the ROM.
                let (mut copy, _staging);
                let padding = 952 + orders as usize..1080;
                let xm_title = bytes.starts_with(b"Extended Module: ");
                let bytes = if format == "MOD"
                    && (xm_title || bytes[padding.clone()].iter().any(|&v| v != 0))
                {
                    _staging = budgets
                        .reserve(Pool::Temporary, bytes.len())
                        .map_err(|_| memory())?;
                    copy = bytes.to_vec();
                    if xm_title {
                        copy[0] = 0;
                    }
                    copy[padding].fill(0);
                    &copy
                } else {
                    bytes
                };
                let (player, charge) =
                    ax_tracker::Player::open(bytes, format, limit - module_bytes).map_err(
                        |error| match error {
                            ax_tracker::Error::Memory => memory().detail(format!(
                                "{id}: tracker player exceeds remaining asset memory"
                            )),
                            _ => Failure::rom("tracker_decode", "trackers").detail(format!(
                                "{id}: libxmp-lite cannot play this {format} module ({error:?})"
                            )),
                        },
                    )?;
                module_bytes += charge;
                modules.push(Module {
                    payload: index,
                    player,
                });
            }
            tracks.push((id, track));
        }
        let players = Vec::with_capacity(if tracks.is_empty() { 0 } else { PLAYERS });
        Ok(Self {
            tracks,
            modules,
            module_bytes,
            _resident: budgets
                .reserve(Pool::Resident, module_bytes)
                .map_err(|_| memory())?,
            players,
            stats: Stats::default(),
        })
    }

    pub fn report(&self) -> Option<serde_json::Value> {
        if self.tracks.is_empty() {
            return None;
        }
        let mut report = serde_json::json!(self.stats);
        let streams = self
            .tracks
            .iter()
            .take_while(|(_, t)| matches!(t, Track::Stream(_)))
            .count();
        report["reserved_bytes"] = Self::bytes(self.tracks.len(), streams).into();
        if streams > 0 {
            report["pcm_bytes_per_player"] = size_of::<[Pcm; 2]>().into();
        }
        if !self.modules.is_empty() {
            report["tracker_bytes"] = self.module_bytes.into();
            report["tracker_players"] = self.modules.len().into();
        }
        report["players"] = PLAYERS.into();
        Some(report)
    }

    // A separate name for the same score permits an independent clock.
    // Prefer a free clock, then let this ID return to its own outgoing song.
    fn cursor(&self, payload: usize, id: u32) -> Option<usize> {
        let mut reuse = None;
        for (i, module) in self.modules.iter().enumerate() {
            if module.payload != payload {
                continue;
            }
            match self.players.iter().find(|p| p.cursor() == Some(i)) {
                None => return Some(i),
                Some(p) if p.id == id => reuse = Some(i),
                _ => {}
            }
        }
        reuse
    }

    pub fn command(&mut self, sound: ax_core::game::Sound) -> Option<&'a str> {
        let ax_core::game::Sound::Music {
            id,
            stream,
            gain,
            looping,
            seek,
            fade,
        } = sound
        else {
            return None;
        };
        if let Some(asset) = stream
            && let Some(p) = self
                .players
                .iter_mut()
                .find(|p| p.id == id && p.asset == asset && !p.ending)
        {
            if let Some(frame) = seek {
                if p.seek(frame, &mut self.modules).is_none() {
                    self.stats.errors += 1;
                    return None;
                }
                self.stats.seeks += 1;
            }
            p.looping = looping;
            if p.gain.to != gain {
                p.gain.ramp(gain, fade);
            }
            return None;
        }

        // Check both limits before touching the current song. Drop outgoing
        // players before allocating an immediate replacement, even at capacity.
        let cursor = if let Some(asset) = stream
            && let Track::Module { index, .. } = self.tracks[asset].1
        {
            let Some(i) = self.cursor(index, id) else {
                self.stats.refused += 1;
                return None;
            };
            Some(i)
        } else {
            None
        };
        let recycle = |p: &Player<'_>| {
            p.id == id && (fade == 0 || (cursor.is_some() && p.cursor() == cursor))
        };
        if stream.is_some() && self.players.len() == PLAYERS && !self.players.iter().any(recycle) {
            self.stats.refused += 1;
            return None;
        }
        let mut level = Level::default();
        self.players.retain_mut(|p| {
            if p.id != id {
                return true;
            }
            if recycle(p) {
                level.to = p.gain.value();
                return false;
            }
            if !p.ending || fade < p.gain.left {
                p.gain.ramp(0., fade);
                p.ending = true;
            }
            true
        });

        let asset = stream?;
        let (name, data) = &self.tracks[asset];
        let reader = match data {
            Track::Stream(data) => {
                let Some(reader) = Opus::new(data.clone()) else {
                    self.stats.errors += 1;
                    return None;
                };
                Reader::Stream(reader)
            }
            Track::Module { .. } => Reader::Module(cursor.unwrap()),
        };
        level.ramp(gain, fade);
        let mut player = Player {
            id,
            asset,
            reader,
            at: 0,
            looping,
            ending: false,
            gain: level,
        };
        if player.seek(seek.unwrap_or(0), &mut self.modules).is_none() {
            self.stats.errors += 1;
            return None;
        }
        self.players.push(player);
        self.stats.starts += 1;
        self.stats.seeks += u64::from(seek.is_some());
        self.stats.peak_players = self.stats.peak_players.max(self.players.len());
        Some(name)
    }

    pub(super) fn pull(&mut self, out: &mut [Stereo], music_gain: Level, render: bool) {
        self.players.retain_mut(|p| {
            p.mix(out, &mut self.modules, &mut self.stats, music_gain, render)
                .unwrap_or_else(|| {
                    self.stats.errors += 1;
                    false
                })
        });
        self.stats.active = self.players.len();
    }
}
