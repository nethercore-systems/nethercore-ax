//! Only complete mixed PCM crosses the device boundary. A fresh channel and
//! stream per play keep old samples out of the next Game and its callbacks.
use super::mixer::{Block, FRAMES, RATE, Stereo};
use cpal::{
    FromSample, SampleFormat, SizedSample, Stream, StreamConfig,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    mpsc::{Receiver, SyncSender, sync_channel},
};
use std::time::{Duration, Instant};

// Room for a full correction plus one Console dispatch.
const PEER_LEAD: u64 = 3;
const BLOCKS: usize = ax_core::MAX_PREDICTION + 1 + 8;
pub const BUFFER_BYTES: usize = (BLOCKS + 1) * size_of::<Block>();

#[derive(Default)]
struct Counters {
    priming: AtomicBool,
    muted: AtomicBool,
    ending: AtomicBool,
    drained: AtomicBool,
    max_output_us: AtomicU64,
    buffer_us: AtomicU64,
    consumed: AtomicU64,
    callbacks: AtomicU64,
    underruns: AtomicU64,
    failed: AtomicBool,
}
#[cfg(windows)]
pub(crate) struct Mute(Arc<Counters>);
#[cfg(windows)]
impl Mute {
    pub fn toggle(&self) {
        self.0.muted.fetch_xor(true, Relaxed);
    }
}

pub struct Device {
    _stream: Stream,
    tx: SyncSender<Block>,
    counters: Arc<Counters>,
    lead: u64,
    queued: u64,
    peak: u64,
    dropped: u64,
    config: StreamConfig,
}

struct Reader {
    rx: Receiver<Block>,
    block: Block,
    at: usize,
    before: Stereo,
    last: Stereo,
    phase: u64,
    counters: Arc<Counters>,
}

impl Reader {
    fn new(rx: Receiver<Block>, config: StreamConfig, counters: Arc<Counters>) -> Self {
        Self {
            rx,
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
        if self.counters.priming.load(Relaxed) {
            out.fill(T::EQUILIBRIUM);
            return;
        }
        let muted = self.counters.muted.load(Relaxed);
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
                        } else if self.counters.consumed.load(Relaxed) > 0 {
                            self.counters.underruns.fetch_add(1, Relaxed);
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

impl Device {
    #[cfg(windows)]
    pub fn mute(&self) -> Mute {
        Mute(self.counters.clone())
    }

    pub fn open(network: bool) -> Option<Self> {
        #[cfg(test)]
        crate::compile_tests::device_boundary();
        let output = cpal::default_host().default_output_device()?;
        let format = output.default_output_config().ok()?;
        let config = format.config();
        if config.channels == 0 || config.sample_rate == 0 {
            return None;
        }
        let (tx, rx) = sync_channel(BLOCKS);
        let counters = Arc::<Counters>::default();
        counters.priming.store(network, Relaxed);
        let reader = Reader::new(rx, config, counters.clone());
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
                    move |_| errors.failed.store(true, Relaxed),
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
            lead: if network { PEER_LEAD } else { 0 },
            queued: 0,
            peak: 0,
            dropped: 0,
            config,
        })
    }

    pub fn push(&mut self, block: Block) {
        if self.tx.try_send(block).is_err() {
            self.dropped += 1;
            return;
        }
        self.queued += 1;
        if self.queued == self.lead + 1 {
            self.counters.priming.store(false, Relaxed);
        }
        self.peak = self
            .peak
            .max(self.queued - self.counters.consumed.load(Relaxed));
    }

    // Only an explicitly paced CLI playback waits for its tail. Interactive
    // replacement, failure and unload always retire their stream immediately.
    pub fn drain(&self) {
        self.counters
            .ending
            .store(true, std::sync::atomic::Ordering::Release);
        self.counters.priming.store(false, Relaxed);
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
            "dropped_ticks":self.dropped,"failed":self.counters.failed.load(Relaxed),
            "drained":self.counters.drained.load(Relaxed), "max_estimated_output_us": self.counters.max_output_us.load(Relaxed),
            "initial_lead_ticks": self.lead.min(self.queued.saturating_sub(1)),
            "consumed_ticks": self.counters.consumed.load(Relaxed),
            "queued_ticks":self.queued,"peak_queued_ticks":self.peak,"capacity_ticks":BLOCKS})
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
        let mut reader = Reader::new(rx, config, counters.clone());
        for n in 0..2 {
            tx.send(std::array::from_fn(|i| {
                let v = (n * FRAMES + i + 1) as f32 / 1024.;
                [v, -v]
            }))
            .unwrap();
        }
        let mut at = 0;
        for (frames, muted) in [(263, false), (63, true), (376, false)] {
            counters.muted.store(muted, Relaxed);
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
    }
}
