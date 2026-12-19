//! Bounded, device-free evidence from the production mix before clipping.
use super::mixer::{FRAMES, RATE, Stereo};
use crate::{Budgets, Failure, Pool, Result, Run, files};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{fmt::Write, path::Path};

use crate::launch::{AUDIO_PLAN_BYTES as PLAN_BYTES, CUE_BYTES, CUES};
type Cue<'a> = (u16, u32, &'a str, bool);

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    version: u8,
    start: u16,
    end: u16,
    pub slot: Option<u8>,
    #[serde(default)]
    allow_clipping: bool,
    cues: Option<Vec<(u16, u32, String, bool)>>,
    #[serde(default)]
    peaks: Vec<Peak>,
    #[serde(default)]
    marks: Vec<Mark>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Peak {
    start: usize,
    end: usize,
    left: Stereo,
    right: Stereo,
    every: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Mark {
    frame: usize,
    value: Stereo,
    tolerance: f32,
}

fn invalid() -> Failure {
    Failure::input("invalid_audio", "audio")
}

impl Plan {
    pub fn read(arg: &str, ticks: u16, slots: usize, run: &mut Run<'_>) -> Result<Self> {
        // Reserve the complete decimal range syntax, even on overflow.
        // Dots elsewhere belong to the ordinary file-name checks.
        let tick = |s: &str| {
            let digits = s.strip_prefix('+').unwrap_or(s);
            !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
        };
        let range = arg.split_once("..").filter(|(a, b)| tick(a) && tick(b));
        let (plan, hash) = if let Some((start, end)) = range {
            (
                Self {
                    version: 1,
                    start: start.parse().map_err(|_| invalid())?,
                    end: end.parse().map_err(|_| invalid())?,
                    ..Default::default()
                },
                None,
            )
        } else {
            let bytes = files::bytes(arg, "audio", PLAN_BYTES)?;
            let text = std::str::from_utf8(&bytes).map_err(|_| invalid())?;
            (
                toml_edit::de::from_str(text).map_err(|_| invalid())?,
                Some(files::hash(&bytes)),
            )
        };
        if plan.version != 1
            || plan.start >= plan.end
            || plan.end > ticks
            || plan
                .slot
                .is_some_and(|s| !(1..=slots).contains(&usize::from(s)))
        {
            return Err(invalid());
        }
        let interval = plan.frames();
        let mut work = 0;
        for p in &plan.peaks {
            if !interval.contains(&p.start)
                || p.end <= p.start
                || p.end > interval.end
                || p.every
                    .is_some_and(|n| n == 0 || !(p.end - p.start).is_multiple_of(n))
                || [p.left, p.right]
                    .iter()
                    .any(|&[lo, hi]| !lo.is_finite() || !hi.is_finite() || lo < 0. || lo > hi)
            {
                return Err(invalid());
            }
            work += p.end - p.start;
        }
        if work > 4 * interval.len()
            || plan.marks.iter().any(|m| {
                !interval.contains(&m.frame)
                    || !m.tolerance.is_finite()
                    || m.tolerance < 0.
                    || m.value.iter().any(|v| !v.is_finite())
            })
        {
            return Err(invalid());
        }
        if let Some(expected) = &plan.cues
            && (expected.windows(2).any(|p| p[0].0 > p[1].0)
                || expected.iter().any(|(tick, _, name, _)| {
                    !(plan.start..plan.end).contains(tick) || name.is_empty() || name.len() > 32
                }))
        {
            return Err(invalid());
        }
        run.limits["audio"] =
            json!({"plan_bytes":PLAN_BYTES,"starts":CUES,"capture_bytes":plan.bytes()});
        run.audio = Some(
            json!({"complete":false,"plan_sha256":hash,"version":1,"start":plan.start,"end":plan.end,"allow_clipping":plan.allow_clipping}),
        );
        Ok(plan)
    }
    fn frames(&self) -> std::ops::Range<usize> {
        self.start as usize * FRAMES..self.end as usize * FRAMES
    }
    pub(super) fn wav_bytes(&self) -> usize {
        self.frames().len() * 4 + 44
    }

    pub fn bytes(&self) -> usize {
        self.frames().len() * size_of::<Stereo>()
            + self.wav_bytes()
            + CUES * (size_of::<Cue>() + CUE_BYTES)
    }
}

pub struct Capture<'a> {
    plan: Plan,
    pcm: Vec<Stereo>,
    cues: Vec<Cue<'a>>,
    overflow: bool,
}

impl<'a> Capture<'a> {
    pub fn new(plan: Plan) -> Self {
        Self {
            pcm: Vec::with_capacity(plan.frames().len()),
            plan,
            cues: Vec::new(),
            overflow: false,
        }
    }

    pub fn includes(&self, tick: i32) -> bool {
        (self.plan.start..self.plan.end).contains(&(tick as u16))
    }
    pub fn cue(&mut self, tick: i32, id: u32, sample: &'a str, looping: bool) {
        if self.cues.len() == CUES {
            self.overflow = true;
            return;
        }
        self.cues.push((tick as u16, id, sample, looping));
    }
    pub fn append(&mut self, block: &super::mixer::Block) {
        self.pcm.extend_from_slice(block);
    }

    fn inspect(&self, receipt: &mut Value) -> Option<Value> {
        let first = self.plan.frames().start;
        let mut diff: Option<Value> = None;
        let mut fail = |at: usize, channel: &str, reason: &str, detail: Value| {
            if diff
                .as_ref()
                .is_none_or(|d| d["frame"].as_u64().unwrap() > at as u64)
            {
                diff = Some(
                    json!({"tick":at/FRAMES,"frame":at,"channel":channel,"audio":reason,"detail":detail}),
                );
            }
        };
        let channels = ["left", "right"];
        let mut peak = [0f32; 2];
        let mut clipped = [0usize; 2];
        let mut invalid = 0;
        for (i, pair) in self.pcm.iter().enumerate() {
            for (j, s) in pair.iter().enumerate() {
                if !s.is_finite() {
                    if invalid == 0 {
                        fail(first + i, channels[j], "nonfinite", Value::Null)
                    }
                    invalid += 1;
                    continue;
                }
                peak[j] = peak[j].max(s.abs());
                if s.abs() > 1. {
                    if clipped[j] == 0 && !self.plan.allow_clipping {
                        fail(first + i, channels[j], "clipping", json!(s))
                    }
                    clipped[j] += 1;
                }
            }
        }
        receipt["peak"] = json!(peak);
        receipt["clipped"] = json!(clipped);
        receipt["nonfinite"] = json!(invalid);
        for p in &self.plan.peaks {
            let every = p.every.unwrap_or(p.end - p.start);
            for at in (p.start..p.end).step_by(every) {
                let window = &self.pcm[at - first..at - first + every];
                let mut failed = false;
                for (j, bounds) in [p.left, p.right].iter().enumerate() {
                    let mut top = 0f32;
                    let mut excess = None;
                    for (i, frame) in window.iter().enumerate() {
                        let v = frame[j].abs();
                        top = top.max(v);
                        if v > bounds[1] {
                            excess.get_or_insert(at + i);
                        }
                    }
                    // An overshoot has a precise frame. A missing peak fails
                    // the whole interval. Compare both lanes before moving on.
                    if top < bounds[0] || excess.is_some() {
                        fail(
                            excess.unwrap_or(at),
                            channels[j],
                            "peak",
                            json!({"start":at,"end":at+every,"wanted":bounds,"got":top}),
                        );
                        failed = true;
                    }
                }
                if failed {
                    break;
                }
            }
        }
        for m in &self.plan.marks {
            for (j, &v) in self.pcm[m.frame - first].iter().enumerate() {
                if (v - m.value[j]).abs() > m.tolerance {
                    fail(
                        m.frame,
                        channels[j],
                        "mark",
                        json!({"wanted":m.value[j],"got":v,"tolerance":m.tolerance}),
                    );
                }
            }
        }
        if let Some(expected) = &self.plan.cues {
            for i in 0..self.cues.len().max(expected.len()) {
                let actual = self.cues.get(i).copied();
                let wanted = expected
                    .get(i)
                    .map(|(t, id, s, l)| (*t, *id, s.as_str(), *l));
                if actual != wanted {
                    let t = wanted
                        .iter()
                        .chain(actual.iter())
                        .map(|e| e.0)
                        .min()
                        .unwrap();
                    fail(
                        t as usize * FRAMES,
                        "both",
                        "cue",
                        json!({"wanted":wanted,"got":actual}),
                    );
                    break;
                }
            }
        }
        diff
    }

    pub fn finish(self, budgets: &Budgets, dir: &Path, run: &mut Run<'_>) -> Result<()> {
        let receipt = run.audio.as_mut().unwrap();
        if self.overflow || self.pcm.len() != self.plan.frames().len() {
            return Err(Failure::host("incomplete_audio", "audio"));
        }
        receipt["frames"] = json!(self.pcm.len());
        receipt["starts"] = json!(self.cues.len());
        if let Some(diff) = self.inspect(receipt) {
            let tick = diff["tick"].as_i64().unwrap() as i32;
            crate::note_difference(&mut run.first_difference, tick, || diff);
        }
        if receipt["nonfinite"] != 0 {
            return Err(Failure::host("nonfinite_audio", "audio"));
        }
        // Completed pictures retain only their commands. Admit the WAV
        // alongside those commands before publishing either audio artifact.
        let bytes = self.plan.wav_bytes();
        let _staging = budgets.reserve(Pool::Temporary, bytes).map_err(|_| {
            Failure::host("audio_memory", "audio").detail(format!(
                "Writing the WAV needs {bytes} bytes alongside the mix and retained pictures. Use a shorter audio interval or fewer pictures."
            ))
        })?;
        let mut log = String::with_capacity(self.cues.len() * CUE_BYTES);
        for (tick, id, sample, looping) in self.cues {
            let kind = if looping { "loop" } else { "sound" };
            writeln!(log, "{tick}\t{id}\t{sample}\t{kind}").unwrap();
        }
        let mut artifact = |role: &str, name: &str, bytes: &[u8]| -> Result<()> {
            files::publish_bytes(dir, name, bytes)
                .map_err(|e| Failure::host("publish_failed", "audio").detail(e.to_string()))?;
            run.artifacts.push(json!({"role":role,"path":name,"complete":true,"bytes":bytes.len(),"sha256":files::hash(bytes)}));
            Ok(())
        };
        artifact("cues", "cues.tsv", log.as_bytes())?;
        let size = (self.pcm.len() * 4) as u32;
        let mut header = wav_io::writer::Writer::new();
        let mut format = wav_io::header::WavHeader::new_mono_i16_cd();
        format.channels = 2;
        format.sample_rate = RATE;
        header
            .write_riff_header(&format, size)
            .map_err(|_| Failure::host("wav_header", "audio"))?;
        header.write_str("data");
        header.write_u32(size);
        let mut wav = header.to_bytes();
        wav.reserve_exact(size as usize);
        for v in self.pcm.into_iter().flatten() {
            wav.extend(((v * 32768.).round() as i16).to_le_bytes())
        }
        artifact("audio", "mix.wav", &wav)?;
        receipt["complete"] = json!(true);
        Ok(())
    }
}

#[test]
fn float_faults_are_located_before_pcm_clamping() {
    let mut take = Capture::new(Plan {
        start: 1,
        end: 2,
        ..Default::default()
    });
    let mut block = [[0.; 2]; FRAMES];
    block[7][1] = -1.2;
    block[9][0] = f32::NAN;
    block[10][1] = f32::INFINITY;
    take.append(&block);
    let mut receipt = json!({});
    let clip = take.inspect(&mut receipt).unwrap();
    assert_eq!(clip["frame"], FRAMES + 7);
    assert_eq!(clip["channel"], "right");
    assert_eq!(receipt["clipped"], json!([0, 1]));
    take.plan.allow_clipping = true;
    let fault = take.inspect(&mut receipt).unwrap();
    assert_eq!(fault["frame"], FRAMES + 9);
    assert_eq!(fault["channel"], "left");
    assert_eq!(fault["audio"], "nonfinite");
    assert_eq!(receipt["nonfinite"], 2);
}
