//! Streamed music runs on the confirmed-tick producer. The audio callback
//! receives the same finished stereo blocks as it does for sample voices.
use super::mixer::{RATE, Stereo};
use ax_core::cartridge::{
    SoundBank,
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

struct Reader<'a> {
    stream: Stream<'a>,
    decoder: Decoder,
    // Keep the previous packet too. Even a two-frame loop across a
    // packet boundary must not repeatedly reset and prime the decoder.
    pcm: Box<[Pcm; 2]>,
    next: usize,
}

impl<'a> Reader<'a> {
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

#[derive(Default)]
struct Level {
    from: f32,
    to: f32,
    duration: u32,
    left: u32,
}

impl Level {
    fn value(&self) -> f32 {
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
    fn mix(&mut self, mut out: &mut [Stereo], stats: &mut Stats) -> Option<bool> {
        let s = &self.reader.stream;
        let channels = usize::from(s.channels);
        let range = if self.looping {
            s.loop_frames.clone().unwrap_or(0..s.frames)
        } else {
            0..s.frames
        };
        if self.at >= range.end {
            self.at = range.start;
        }
        while !out.is_empty() {
            let pcm = self.reader.samples(self.at, stats)?;
            let count = out
                .len()
                .min(pcm.len() / channels)
                .min((range.end - self.at) as usize);
            for (dest, sample) in out[..count].iter_mut().zip(pcm.chunks_exact(channels)) {
                let gain = self.gain.value() / 32768.;
                dest[0] += f32::from(sample[0]) * gain;
                dest[1] += f32::from(sample[channels - 1]) * gain;
                self.gain.left = self.gain.left.saturating_sub(1);
                if self.ending && self.gain.left == 0 {
                    return Some(false);
                }
            }
            self.at += count as u32;
            if self.at == range.end {
                if !self.looping {
                    return Some(false);
                }
                self.at = range.start;
                stats.wraps += 1;
            }
            out = &mut out[count..];
        }
        Some(true)
    }
}

pub struct Music<'a> {
    tracks: Vec<(&'a str, Stream<'a>)>,
    players: Vec<Player<'a>>,
    pub stats: Stats,
}

impl<'a> Music<'a> {
    pub fn bytes(count: usize) -> usize {
        if count == 0 {
            return 0;
        }
        // SAFETY: a pure size query for libopus's largest supported channel count.
        let decoder = unsafe { opusic_sys::opus_decoder_get_size(2) } as usize;
        count * size_of::<(&str, Stream<'_>)>()
            + PLAYERS * (size_of::<Player<'_>>() + size_of::<[Pcm; 2]>() + decoder)
    }

    pub fn new(rom: &'a SoundBank<'a>) -> Self {
        let tracks: Vec<_> = rom.streams().collect();
        let players = Vec::with_capacity(if tracks.is_empty() { 0 } else { PLAYERS });
        Self {
            tracks,
            players,
            stats: Stats::default(),
        }
    }

    pub fn report(&self) -> Option<serde_json::Value> {
        if self.tracks.is_empty() {
            return None;
        }
        let mut report = serde_json::json!(self.stats);
        report["reserved_bytes"] = Self::bytes(self.tracks.len()).into();
        report["pcm_bytes_per_player"] = size_of::<[Pcm; 2]>().into();
        report["players"] = PLAYERS.into();
        Some(report)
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
                p.at = frame;
                self.stats.seeks += 1;
            }
            p.looping = looping;
            if p.gain.to != gain {
                p.gain.ramp(gain, fade);
            }
            return None;
        }

        // Keep the previous track playing if there is no room for a crossfade.
        // An immediate replacement can reuse its slot.
        if stream.is_some()
            && self.players.len() == PLAYERS
            && (fade != 0 || !self.players.iter().any(|p| p.id == id))
        {
            self.stats.refused += 1;
            return None;
        }
        self.players.retain_mut(|p| {
            if p.id != id {
                return true;
            }
            if fade == 0 {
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
        let Some(reader) = Reader::new(data.clone()) else {
            self.stats.errors += 1;
            return None;
        };
        let mut level = Level::default();
        level.ramp(gain, fade);
        self.players.push(Player {
            id,
            asset,
            reader,
            at: seek.unwrap_or(0),
            looping,
            ending: false,
            gain: level,
        });
        self.stats.starts += 1;
        self.stats.seeks += u64::from(seek.is_some());
        self.stats.peak_players = self.stats.peak_players.max(self.players.len());
        Some(name)
    }

    pub fn pull(&mut self, out: &mut [Stereo]) {
        self.players.retain_mut(|p| {
            p.mix(out, &mut self.stats).unwrap_or_else(|| {
                self.stats.errors += 1;
                false
            })
        });
        self.stats.active = self.players.len();
    }
}
