//! Only complete mixed PCM crosses the device boundary. A fresh channel and
//! stream per play keep old samples out of the next Game and its callbacks.
use super::mixer::{Block, FRAMES, RATE, Stereo};
use cpal::{
    FromSample, SampleFormat, SizedSample, Stream, StreamConfig,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    mpsc::{Receiver, SyncSender, sync_channel},
};
use std::time::{Duration, Instant};

// Room for a full correction plus one Console dispatch.
const BLOCKS: usize = ax_core::MAX_PREDICTION + 1 + 8;
pub const BUFFER_BYTES: usize = (BLOCKS + 1) * size_of::<Block>();

// Mute consumes samples. A local pause preserves even a partially played block.
#[derive(Default)]
struct Switches {
    muted: AtomicBool,
    paused: AtomicBool,
}

#[derive(Default)]
struct Counters {
    queued: AtomicU64,
    initial_lead: AtomicU64,
    switches: Arc<Switches>,
    waiting_for_video: AtomicBool,
    ending: AtomicBool,
    drained: AtomicBool,
    max_output_us: AtomicU64,
    buffer_us: AtomicU64,
    consumed: AtomicU64,
    callbacks: AtomicU64,
    underruns: AtomicU64,
    first_gap: AtomicU64,
    failed: AtomicBool,
}

#[cfg(desktop)]
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum State {
    #[default]
    Unavailable,
    Connecting,
    Ready,
}

// The menu cannot hold a stream, the old Game or any queued audio alive.
// Only the two switches cross into the device callback.
#[derive(Clone, Default)]
pub(crate) struct Playback {
    // Only launcher play attaches preferences. CLI listening and recordings
    // retain their own stream and its original diagnostic counters.
    levels: Rc<Cell<Option<super::Levels>>>,
    switches: Arc<Switches>,
    #[cfg(desktop)]
    state: Rc<Cell<State>>,
}

impl Playback {
    pub fn toggle(&self) {
        self.switches.muted.fetch_xor(true, Relaxed);
    }

    pub fn levels(&self) -> Option<super::Levels> {
        self.levels.get()
    }

    #[cfg(desktop)]
    pub fn set_levels(&self, levels: super::Levels) {
        self.levels.set(Some(levels));
    }

    #[cfg(desktop)]
    pub fn muted(&self) -> bool {
        self.switches.muted.load(Relaxed)
    }

    #[cfg(desktop)]
    pub fn set_paused(&self, paused: bool) {
        self.switches.paused.store(paused, Relaxed);
    }

    #[cfg(desktop)]
    pub fn status(&self) -> &'static str {
        match self.state.get() {
            State::Ready => "ready",
            State::Unavailable => "unavailable",
            State::Connecting => "connecting",
        }
    }

    #[cfg(desktop)]
    pub fn reconnect(&self) {
        if self.state.get() == State::Unavailable {
            self.state.set(State::Connecting);
        }
    }
}

pub struct Device {
    pub controls: Playback,
    pub stream: Option<OutputStream>,
    #[cfg(desktop)]
    reconnect: Reconnect,
}

#[cfg(desktop)]
struct Reconnect {
    window: usize,
    worker: Option<Receiver<Option<OutputStream>>>,
    automatic: bool,
}

impl Device {
    pub fn open(window: usize, waiting_for_video: bool) -> Self {
        let controls = Playback::default();
        let stream = OutputStream::open(window, waiting_for_video, controls.switches.clone());
        #[cfg(desktop)]
        if stream.is_some() {
            controls.state.set(State::Ready);
        }
        Self {
            controls,
            stream,
            #[cfg(desktop)]
            reconnect: Reconnect {
                window,
                worker: None,
                automatic: true,
            },
        }
    }

    pub fn push(&mut self, block: Block) {
        #[cfg(desktop)]
        if self.controls.levels().is_some() {
            self.reconnect.poll(&self.controls, &mut self.stream);
        }
        if let Some(stream) = &mut self.stream {
            stream.push(block);
        }
    }
}

#[cfg(desktop)]
impl Reconnect {
    fn poll(&mut self, controls: &Playback, stream: &mut Option<OutputStream>) {
        if let Some(rx) = &self.worker {
            use std::sync::mpsc::TryRecvError;
            *stream = match rx.try_recv() {
                Ok(output) => output,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => None,
            };
            self.worker = None;
            controls.state.set(if stream.is_some() {
                State::Ready
            } else {
                State::Unavailable
            });
        }
        if let Some(active) = stream {
            if !active.counters.failed.load(Relaxed) {
                return;
            }
            // Never loop opening a broken default device. A player can explicitly
            // reconnect after plugging it back in.
            *stream = None;
            controls.state.set(if self.automatic {
                State::Connecting
            } else {
                State::Unavailable
            });
            self.automatic = false;
        } else if controls.state.get() == State::Connecting {
            self.automatic = true;
        }
        if controls.state.get() != State::Connecting {
            return;
        }
        let (tx, rx) = sync_channel(1);
        let window = self.window;
        let switches = controls.switches.clone();
        if std::thread::Builder::new()
            .spawn(move || {
                let _ = tx.send(OutputStream::open(window, false, switches));
            })
            .is_ok()
        {
            self.worker = Some(rx);
        } else {
            controls.state.set(State::Unavailable);
        }
    }
}

pub struct OutputStream {
    _stream: Stream,
    tx: SyncSender<Block>,
    counters: Arc<Counters>,
    peak: u64,
    dropped: u64,
    config: StreamConfig,
}

struct Reader {
    rx: Receiver<Block>,
    startup: Option<usize>,
    block: Block,
    at: usize,
    before: Stereo,
    last: Stereo,
    phase: u64,
    counters: Arc<Counters>,
}

impl Reader {
    fn new(
        rx: Receiver<Block>,
        config: StreamConfig,
        counters: Arc<Counters>,
        window: usize,
    ) -> Self {
        Self {
            rx,
            startup: Some(window),
            block: [[0.; 2]; FRAMES],
            at: FRAMES,
            before: [0.; 2],
            last: [0.; 2],
            phase: u64::from(config.sample_rate),
            counters,
        }
    }

    fn render<T: SizedSample + FromSample<f32>>(&mut self, out: &mut [T], config: StreamConfig) {
        let channels = usize::from(config.channels);
        let rate = u64::from(config.sample_rate);
        self.counters.callbacks.fetch_add(1, Relaxed);
        self.counters
            .buffer_us
            .store((out.len() / channels) as u64 * 1_000_000 / rate, Relaxed);
        if self.counters.switches.paused.load(Relaxed) {
            out.fill(T::EQUILIBRIUM);
            return;
        }
        if let Some(window) = self.startup {
            // Keep the correction reserve after the first hardware request.
            // Even locally, the callback can beat the next whole AX tick.
            let needed =
                ((out.len() / channels) as u64 * u64::from(RATE)).div_ceil(rate * FRAMES as u64);
            let queued = self.counters.queued.load(Relaxed);
            if (self.counters.waiting_for_video.load(Relaxed)
                || queued < (window as u64 + needed + 1).min(BLOCKS as u64))
                && !self
                    .counters
                    .ending
                    .load(std::sync::atomic::Ordering::Acquire)
            {
                out.fill(T::EQUILIBRIUM);
                return;
            }
            self.counters
                .initial_lead
                .store(queued.saturating_sub(1), Relaxed);
            self.startup = None;
        }
        let muted = self.counters.switches.muted.load(Relaxed);
        let mut frames = out.chunks_exact_mut(channels);
        while let Some(frame) = frames.next() {
            while self.phase >= rate {
                if self.at == FRAMES {
                    let ending = self
                        .counters
                        .ending
                        .load(std::sync::atomic::Ordering::Acquire);
                    let Ok(block) = self.rx.try_recv() else {
                        if ending {
                            self.counters
                                .drained
                                .store(true, std::sync::atomic::Ordering::Release);
                        } else if self.counters.underruns.fetch_add(1, Relaxed) == 0 {
                            self.counters
                                .first_gap
                                .store(self.counters.consumed.load(Relaxed), Relaxed);
                        }
                        self.before = [0.; 2];
                        self.last = [0.; 2];
                        self.phase = rate;
                        frame.fill(T::EQUILIBRIUM);
                        for empty in frames {
                            empty.fill(T::EQUILIBRIUM)
                        }
                        return;
                    };
                    self.counters.consumed.fetch_add(1, Relaxed);
                    self.block = block;
                    self.at = 0;
                }
                self.before = self.last;
                self.last = self.block[self.at];
                self.at += 1;
                self.phase -= rate;
            }
            // Use the previous input frame across block and callback boundaries.
            // A native 48 kHz device needs neither delay nor interpolation.
            let stereo = if config.sample_rate == RATE {
                self.last
            } else {
                let t = self.phase as f32 / rate as f32;
                std::array::from_fn(|i| self.before[i] + t * (self.last[i] - self.before[i]))
            };
            self.phase += u64::from(RATE);
            if muted {
                frame.fill(T::EQUILIBRIUM);
                continue;
            }
            let convert =
                |v: f32| T::from_sample(if v.is_finite() { v.clamp(-1., 1.) } else { 0. });
            if channels == 1 {
                frame[0] = convert((stereo[0] + stereo[1]) * 0.5);
            } else {
                frame[0] = convert(stereo[0]);
                frame[1] = convert(stereo[1]);
                frame[2..].fill(T::EQUILIBRIUM);
            }
        }
    }
}

impl OutputStream {
    fn open(window: usize, waiting_for_video: bool, switches: Arc<Switches>) -> Option<Self> {
        #[cfg(test)]
        crate::compile_tests::device_boundary();
        let output = cpal::default_host().default_output_device()?;
        let format = output.default_output_config().ok()?;
        let config = format.config();
        if config.channels == 0 || config.sample_rate == 0 {
            return None;
        }
        let (tx, rx) = sync_channel(BLOCKS);
        let counters = Arc::new(Counters {
            switches,
            waiting_for_video: AtomicBool::new(waiting_for_video),
            ..Counters::default()
        });
        let reader = Reader::new(rx, config, counters.clone(), window);
        fn build<T: SizedSample + FromSample<f32>>(
            output: &cpal::Device,
            config: StreamConfig,
            mut reader: Reader,
        ) -> Option<Stream> {
            let errors = reader.counters.clone();
            let stream = output
                .build_output_stream(
                    config,
                    move |out: &mut [T], info| {
                        let ts = info.timestamp();
                        let delay = ts.playback.duration_since(ts.callback);
                        reader
                            .counters
                            .max_output_us
                            .fetch_max(delay.as_micros() as u64, Relaxed);
                        reader.render(out, config)
                    },
                    // cpal handles a successful default-device reroute itself.
                    move |error| {
                        use cpal::ErrorKind;
                        if !matches!(
                            error.kind(),
                            ErrorKind::DeviceChanged | ErrorKind::Xrun | ErrorKind::RealtimeDenied
                        ) {
                            errors.failed.store(true, Relaxed);
                        }
                    },
                    None,
                )
                .ok()?;
            stream.play().ok()?;
            Some(stream)
        }
        let stream = match format.sample_format() {
            SampleFormat::F32 => build::<f32>(&output, config, reader),
            SampleFormat::I16 => build::<i16>(&output, config, reader),
            SampleFormat::U16 => build::<u16>(&output, config, reader),
            SampleFormat::I24 => build::<cpal::I24>(&output, config, reader),
            SampleFormat::I32 => build::<i32>(&output, config, reader),
            SampleFormat::F64 => build::<f64>(&output, config, reader),
            _ => None,
        }?;
        Some(Self {
            _stream: stream,
            tx,
            counters,
            peak: 0,
            dropped: 0,
            config,
        })
    }

    pub fn start_playback(&self) {
        self.counters.waiting_for_video.store(false, Relaxed);
    }

    pub fn push(&mut self, block: Block) {
        if self.tx.try_send(block).is_err() {
            self.dropped += 1;
            return;
        }
        let queued = self.counters.queued.fetch_add(1, Relaxed) + 1;
        self.peak = self.peak.max(queued - self.counters.consumed.load(Relaxed));
    }

    // Only an explicitly paced CLI playback waits for its tail. Interactive
    // replacement, failure and unload always retire their stream immediately.
    pub fn drain(&self) {
        self.counters
            .ending
            .store(true, std::sync::atomic::Ordering::Release);
        let deadline = Instant::now() + Duration::from_millis(500);
        while !self
            .counters
            .drained
            .load(std::sync::atomic::Ordering::Acquire)
        {
            if self.counters.failed.load(Relaxed) || Instant::now() >= deadline {
                return;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        // The last sample can be anywhere within the current output buffer.
        let latency = Duration::from_micros(self.counters.max_output_us.load(Relaxed));
        let buffer = Duration::from_micros(self.counters.buffer_us.load(Relaxed));
        std::thread::sleep(
            (latency + buffer).min(deadline.saturating_duration_since(Instant::now())),
        );
    }

    pub fn receipt(&self) -> serde_json::Value {
        serde_json::json!({"rate":self.config.sample_rate,"channels":self.config.channels,
            "callbacks":self.counters.callbacks.load(Relaxed),"underruns":self.counters.underruns.load(Relaxed),
            "first_underrun_after_ticks": std::num::NonZeroU64::new(self.counters.first_gap.load(Relaxed)),
            "callback_us": self.counters.buffer_us.load(Relaxed),
            "dropped_ticks":self.dropped,"failed":self.counters.failed.load(Relaxed),
            "drained":self.counters.drained.load(Relaxed), "max_estimated_output_us": self.counters.max_output_us.load(Relaxed),
            "initial_lead_ticks": self.counters.initial_lead.load(Relaxed),
            "consumed_ticks": self.counters.consumed.load(Relaxed),
            "queued_ticks":self.counters.queued.load(Relaxed),"peak_queued_ticks":self.peak,"capacity_ticks":BLOCKS})
    }
}

#[test]
fn resampling_crosses_blocks_and_mute_consumes_in_place() {
    for sample_rate in [44_100, RATE, 96_000] {
        let config = StreamConfig {
            channels: 2,
            sample_rate,
            buffer_size: cpal::BufferSize::Default,
        };
        let (tx, rx) = sync_channel(2);
        let counters = Arc::<Counters>::default();
        let mut reader = Reader::new(rx, config, counters.clone(), 0);
        for n in 0..2 {
            tx.send(std::array::from_fn(|i| {
                let v = (n * FRAMES + i + 1) as f32 / 1024.;
                [v, -v]
            }))
            .unwrap();
        }
        // With two ticks available, a 10 ms hardware request would
        // consume part of the next tick's reserve at any of these rates.
        counters.queued.store(2, Relaxed);
        let mut wait = vec![1f32; 2 * sample_rate as usize / 100];
        reader.render(&mut wait, config);
        assert!(wait.iter().all(|&sample| sample == 0.));
        assert_eq!(counters.consumed.load(Relaxed), 0);
        assert_eq!(counters.underruns.load(Relaxed), 0);
        // A large confirmation burst can fill the queue before the window
        // has submitted its first picture. A short callback must still wait.
        counters.waiting_for_video.store(true, Relaxed);
        reader.render(&mut wait[..128], config);
        assert_eq!(counters.consumed.load(Relaxed), 0);
        counters.waiting_for_video.store(false, Relaxed);
        let mut at = 0;
        for (frames, muted) in [(263, false), (63, true), (376, false)] {
            counters.switches.muted.store(muted, Relaxed);
            // Cover startup and a partial block at both sample rates. The
            // existing ramp below must continue at the exact next sample.
            counters.switches.paused.store(true, Relaxed);
            let mut paused = [1i16; 4096];
            reader.render(&mut paused, config);
            assert!(paused.iter().all(|&sample| sample == 0));
            assert_eq!(counters.underruns.load(Relaxed), 0);
            counters.switches.paused.store(false, Relaxed);
            let mut out = vec![1f32; 2 * frames];
            reader.render(&mut out, config);
            for pair in out.chunks_exact(2) {
                let expected = if muted {
                    0.
                } else if sample_rate == RATE {
                    (at + 1) as f32 / 1024.
                } else {
                    at as f32 * RATE as f32 / sample_rate as f32 / 1024.
                };
                assert!((pair[0] - expected).abs() < 1e-6 && pair[0] == -pair[1]);
                at += 1;
            }
        }
        let mut out = [1i16; 4096];
        reader.render(&mut out, config);
        assert_eq!(out[4095], 0);
        assert_eq!(counters.consumed.load(Relaxed), 2);
        assert_eq!(counters.underruns.load(Relaxed), 1);
        assert_eq!(counters.first_gap.load(Relaxed), 2);
    }
}
