//! Interactive host measurements. No game data, per-frame logging or extra
//! waits. Time presentation at present-return, independently of the fixed tick.
use super::{Completion, Duration, Instant, canvas, map_readback, surface, w};
use crate::video::{Counters, Level, Live, TickWork};
use std::collections::VecDeque;

const FRAMES: usize = 120;
const REFRESH: Duration = Duration::from_millis(250);

struct Timer {
    set: w::QuerySet,
    resolve: w::Buffer,
    read: w::Buffer,
    pending: Option<Completion>,
    period: f64,
}

impl Timer {
    fn new(device: &w::Device, queue: &w::Queue) -> Option<Self> {
        if !device
            .features()
            .contains(w::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS)
        {
            return None;
        }
        let buffer = |usage| {
            device.create_buffer(&w::BufferDescriptor {
                label: Some("Performance monitor"),
                size: 16,
                usage,
                mapped_at_creation: false,
            })
        };
        surface::allocate(device, || Self {
            set: device.create_query_set(&w::QuerySetDescriptor {
                label: Some("Game rendering"),
                ty: w::QueryType::Timestamp,
                count: 2,
            }),
            resolve: buffer(w::BufferUsages::QUERY_RESOLVE | w::BufferUsages::COPY_SRC),
            read: buffer(w::BufferUsages::MAP_READ | w::BufferUsages::COPY_DST),
            pending: None,
            period: queue.get_timestamp_period().into(),
        })
        .ok()
    }

    fn collect(&mut self) -> Option<f64> {
        let rx = self.pending.as_ref()?;
        match rx.try_recv() {
            Err(std::sync::mpsc::TryRecvError::Empty) => return None,
            Ok(Ok(())) => (),
            _ => {
                self.pending = None;
                return None;
            }
        }
        self.pending = None;
        let ticks = self
            .read
            .slice(..)
            .get_mapped_range()
            .ok()
            .and_then(|data| {
                let start = u64::from_le_bytes(data[..8].try_into().unwrap());
                u64::from_le_bytes(data[8..16].try_into().unwrap()).checked_sub(start)
            });
        self.read.unmap();
        ticks
            .filter(|t| *t != 0)
            .map(|t| t as f64 * self.period * 1e-6)
    }
}

#[derive(Default, Clone, Copy)]
pub(super) struct Rendering {
    pub size: [u32; 2],
    pub internal: [u32; 2],
    pub instances: usize,
    pub draws: usize,
    pub views: usize,
    pub cpu: Duration,
    pub acquire: Duration,
    pub submit: Duration,
    pub present: Duration,
    pub wait: Duration,
}

#[derive(Default, Clone, Copy)]
struct Sample {
    interval: Duration,
    game: TickWork,
    render: Rendering,
    gpu_ms: Option<f64>,
}

#[derive(Default)]
pub(super) struct Monitor {
    pub counters: Counters,
    level: Level,
    adapter: String,
    fallback: bool,
    build: String,
    timer: Option<Timer>,
    sampled: bool,
    gpu_ms: Option<f64>,
    last: Option<Instant>,
    refresh: Option<Instant>,
    message: Option<(&'static str, Instant)>,
    recent: VecDeque<Sample>,
    pub quads: Vec<canvas::Quad>,
}

impl Monitor {
    pub fn new(live: &Live, info: &w::AdapterInfo, device: &w::Device, queue: &w::Queue) -> Self {
        let fallback = live
            .settings
            .preferred
            .as_ref()
            .is_some_and(|p| *p != crate::video::key(info));
        let build = crate::launch::current_hash()
            .map(|v| crate::files::hex(&v[..6]))
            .unwrap_or_else(|_| "unknown".into());
        Self {
            counters: live.counters.clone(),
            level: live.settings.monitor,
            adapter: crate::video::label(info),
            fallback,
            build,
            timer: Timer::new(device, queue),
            message: fallback.then(|| {
                (
                    "Requested GPU unavailable. Automatic selected.",
                    Instant::now() + Duration::from_secs(6),
                )
            }),
            recent: VecDeque::with_capacity(FRAMES),
            ..Default::default()
        }
    }

    pub fn cycle(&mut self) {
        self.level = self.level.next();
        self.message = None;
        self.refresh = None;
        if self.level == Level::Off {
            self.recent.clear();
            self.last = None;
            self.quads.clear();
        }
    }

    fn summary(&self) -> Option<String> {
        (self.level != Level::Off && !self.recent.is_empty())
            .then(|| format!("AX Console {}\n{}", self.build, self.lines(true).join("\n")))
    }

    pub fn copy(&mut self) {
        let Some(summary) = self.summary() else {
            return;
        };
        let message = if clipboard_win::set_clipboard_string(&summary).is_ok() {
            "Stats copied"
        } else {
            "Clipboard busy. Press F4 to retry."
        };
        self.message = Some((message, Instant::now() + Duration::from_secs(2)));
        self.refresh = None;
    }

    pub fn begin(&mut self, encoder: &mut w::CommandEncoder, index: u64) {
        self.sampled = false;
        self.gpu_ms = None;
        if self.level == Level::Off {
            return;
        }
        if let Some(timer) = &mut self.timer {
            self.gpu_ms = timer.collect();
            if timer.pending.is_none() && index.is_multiple_of(4) {
                encoder.write_timestamp(&timer.set, 0);
                self.sampled = true;
            }
        }
    }

    pub fn resolve(&self, encoder: &mut w::CommandEncoder) {
        if self.sampled
            && let Some(t) = &self.timer
        {
            encoder.write_timestamp(&t.set, 1);
            encoder.resolve_query_set(&t.set, 0..2, &t.resolve, 0);
            encoder.copy_buffer_to_buffer(&t.resolve, 0, &t.read, 0, 16);
        }
    }

    pub fn submitted(&mut self) {
        if self.sampled
            && let Some(t) = &mut self.timer
        {
            t.pending = Some(map_readback(&t.read));
        }
    }

    pub fn finish(&mut self, presented: Instant, render: Rendering) {
        let game = self.counters.take();
        if self.level == Level::Off && self.message.is_none() {
            return;
        }
        if self.level != Level::Off
            && let Some(start) = self.last.replace(presented)
        {
            if self.recent.len() == FRAMES {
                self.recent.pop_front();
            }
            self.recent.push_back(Sample {
                interval: presented.duration_since(start),
                game,
                render,
                gpu_ms: self.gpu_ms,
            });
        }
        if self.refresh.is_some_and(|t| t > presented) {
            return;
        }
        self.refresh = Some(presented + REFRESH);
        if self.message.is_some_and(|(_, until)| until <= presented) {
            self.message = None;
        }
        self.quads.clear();
        let mut lines = if self.level != Level::Off {
            self.lines(self.level == Level::Details)
        } else {
            vec![]
        };
        if let Some((text, _)) = self.message {
            if self.level == Level::Off {
                lines.push(self.adapter.clone());
            }
            lines.push(text.to_owned());
        }
        for (i, text) in lines.iter().enumerate() {
            crate::rows::line(
                &mut self.quads,
                text,
                [528, 8 + i as i32 * 14, 424, 14],
                if i == 0 { 0x124b43ed } else { 0x0d1b2ae0 },
            );
        }
    }

    fn lines(&self, detailed: bool) -> Vec<String> {
        let mut lines = Vec::new();
        let Some(last) = self.recent.back() else {
            return vec![self.adapter.clone(), "Measuring frames...".into()];
        };
        let mut intervals = [Duration::ZERO; FRAMES];
        let mut totals = Sample::default();
        let mut gpu = (0., 0);
        let mut extra = 0;
        for (dest, s) in intervals.iter_mut().zip(&self.recent) {
            *dest = s.interval;
            totals.interval += s.interval;
            totals.game.update += s.game.update;
            totals.game.draw += s.game.draw;
            totals.game.ticks += s.game.ticks;
            extra += s.game.ticks.saturating_sub(1);
            totals.game.corrections += s.game.corrections;
            totals.game.repeats += s.game.repeats;
            totals.game.stalls += s.game.stalls;
            totals.render.cpu += s.render.cpu;
            totals.render.submit += s.render.submit;
            totals.render.acquire += s.render.acquire;
            totals.render.present += s.render.present;
            totals.render.wait += s.render.wait;
            if let Some(ms) = s.gpu_ms {
                gpu.0 += ms;
                gpu.1 += 1;
            }
        }
        let n = self.recent.len();
        let intervals = &mut intervals[..n];
        intervals.sort_unstable();
        let seconds = totals.interval.as_secs_f64().max(1e-6);
        let avg = |t: Duration| t.as_secs_f64() * 1000. / n as f64;
        let tail = |p: usize| intervals[(p * n).div_ceil(100) - 1].as_secs_f64() * 1000.;
        let [w, h] = last.render.size;
        let [x, y] = last.render.internal;
        lines.push(format!(
            "{:.0} FPS   {:.1} ms   p95 {:.1}   p99 {:.1}",
            n as f64 / seconds,
            avg(totals.interval),
            tail(95),
            tail(99)
        ));
        lines.push(self.adapter.clone());
        lines.push(format!("Out {w}x{h}   Render {x}x{y}   Sim 120 Hz"));
        if detailed {
            let d = totals.render;
            let g = totals.game;
            let timing = if gpu.1 == 0 {
                "n/a".into()
            } else {
                format!("{:.2} ms", gpu.0 / f64::from(gpu.1))
            };
            lines.push(format!(
                "Update {:.2}   Game draw {:.2}   Render {:.2} ms",
                avg(g.update),
                avg(g.draw),
                avg(d.cpu)
            ));
            lines.push(format!(
                "Acquire {:.2}   Submit {:.2}   Present {:.2} ms",
                avg(d.acquire),
                avg(d.submit),
                avg(d.present)
            ));
            lines.push(format!("GPU {timing}   GPU wait {:.2} ms", avg(d.wait)));
            lines.push(format!(
                "{} views   {} instances   {} indexed draws",
                last.render.views, last.render.instances, last.render.draws
            ));
            lines.push(format!(
                "{n} frames   {} ticks   {extra} catch-up   {} stalls",
                g.ticks, g.stalls
            ));
            lines.push(format!(
                "{} rollbacks   {} ticks repeated",
                g.corrections, g.repeats
            ));
            if self.fallback {
                lines.push("GPU preference unavailable. Automatic selected.".into());
            }
            lines.push("F3 Hide    F4 Copy stats".into());
        } else {
            lines.push("F3 Details".into());
        }
        lines
    }
}

#[test]
fn monitor_distinguishes_frame_pacing_from_game_work() {
    let mut stats = Monitor {
        level: Level::Details,
        adapter: "Vulkan   Test GPU".into(),
        build: "0123456789ab".into(),
        ..Default::default()
    };
    let mut now = Instant::now();
    let frame = Rendering {
        size: [1920, 1080],
        internal: [960, 540],
        wait: Duration::from_millis(2),
        ..Default::default()
    };
    stats.finish(now, frame);
    assert!(stats.summary().is_none());
    // Drop one long initial interval and retain two recent slow frames.
    for i in 0..=FRAMES {
        now += Duration::from_millis(match i {
            0 => 1000,
            1 | 2 => 31,
            _ => 10,
        });
        stats.finish(now, frame);
    }
    let summary = stats.summary().unwrap();
    for value in [
        "0123456789ab",
        "Vulkan   Test GPU",
        "p95 10.0   p99 31.0",
        "GPU n/a   GPU wait 2.00 ms",
        "Out 1920x1080   Render 960x540   Sim 120 Hz",
    ] {
        assert!(summary.contains(value), "{summary}");
    }
    stats.counters.update(
        Duration::from_millis(1),
        3,
        Default::default(),
        ax_core::game::Work {
            resimulated: 12,
            restores: 1,
            stalls: 2,
            ..Default::default()
        },
    );
    stats.gpu_ms = Some(1.25);
    stats.finish(now + Duration::from_millis(10), frame);
    let details = stats.summary().unwrap();
    assert!(details.contains("GPU 1.25 ms"));
    assert!(details.contains("120 frames   3 ticks   2 catch-up   2 stalls"));
    assert!(details.contains("1 rollbacks   12 ticks repeated"));
    stats.cycle();
    assert!(stats.summary().is_none() && stats.quads.is_empty());
}
