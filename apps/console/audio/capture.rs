//! Bounded, device-free evidence from the production mix before clipping.
use super::mixer::{FRAMES, RATE, Stereo};
pub use crate::launch::mix::Plan;
use crate::{Budgets, Failure, Pool, Reservation, Result, Run, files};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fmt::Write, io::Write as _, path::Path};

use crate::launch::{CUE_BYTES, CUES, INPUT_BYTES};
type Cue<'a> = (u16, u32, &'a str, bool);

const PCM_BYTES_PER_TICK: usize = FRAMES * size_of::<Stereo>();
const WAV_BLOCK: usize = FRAMES * 4;
// Keep float samples for the plan's arbitrary frame ranges. Only one
// tick of PCM16, the header and the bounded cue log need export space.
const FIXED_BYTES: usize = CUES * (size_of::<Cue>() + CUE_BYTES) + 44 + WAV_BLOCK;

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
            let bytes = files::bytes(arg, "audio", INPUT_BYTES)?;
            (
                Self::parse(&bytes).map_err(|_| invalid())?,
                Some(files::hash(&bytes)),
            )
        };
        plan.validate(ticks, slots).map_err(|_| invalid())?;
        run.limits["audio"] =
            json!({"plan_bytes":INPUT_BYTES,"starts":CUES,"capture_bytes":plan.bytes()});
        run.audio = Some(
            json!({"complete":false,"plan_sha256":hash,"version":1,"start":plan.start,"end":plan.end,"allow_clipping":plan.allow_clipping}),
        );
        Ok(plan)
    }
    fn bytes(&self) -> usize {
        FIXED_BYTES + usize::from(self.end - self.start) * PCM_BYTES_PER_TICK
    }
}

pub struct Capture<'a> {
    plan: Plan,
    pcm: Vec<Stereo>,
    cues: Vec<Cue<'a>>,
    overflow: bool,
    _work: Reservation<'a>,
}

impl<'a> Capture<'a> {
    pub fn new(
        plan: Plan,
        budgets: &'a Budgets,
        picture: usize,
        limits: &mut Value,
    ) -> Result<Self> {
        // Previously drawn pictures already hold their actual bytes. Each new
        // one needs recording scratch, then keeps only its own payload.
        let available = budgets.remaining(Pool::Temporary).saturating_sub(picture);
        let ticks = available.saturating_sub(FIXED_BYTES) / PCM_BYTES_PER_TICK;
        limits["available_bytes"] = json!(available);
        limits["max_capture_ticks"] = json!(ticks);
        limits["bytes_per_tick"] = json!(PCM_BYTES_PER_TICK);
        let bytes = plan.bytes();
        let mut work = budgets.reserve(Pool::Temporary, bytes + picture).map_err(|_| {
            let alongside = if picture == 0 {
                String::new()
            } else {
                format!(" and allowing {picture} bytes to record the next picture")
            };
            let advice = if ticks == 0 {
                format!("One tick needs {} bytes. Omit other captures or run without --audio.", FIXED_BYTES + PCM_BYTES_PER_TICK)
            } else {
                let end = usize::from(plan.end);
                format!("Use --audio {}..{end} for {ticks} ticks, or shorten the plan and adjust its checks.", end - ticks)
            };
            Failure::host("audio_memory", "audio").detail(format!(
                "Audio capture needs {bytes} temporary bytes. {available} remain after mixer setup{alongside}. {advice}"
            ))
        })?;
        work.shrink_to(bytes);
        Ok(Self {
            pcm: Vec::with_capacity(plan.frames().len()),
            plan,
            cues: Vec::new(),
            overflow: false,
            _work: work,
        })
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

    pub fn finish(self, dir: &Path, run: &mut Run<'_>) -> Result<()> {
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
        let mut log = String::with_capacity(self.cues.len() * CUE_BYTES);
        for (tick, id, sample, looping) in self.cues {
            let kind = if looping { "loop" } else { "sound" };
            writeln!(log, "{tick}\t{id}\t{sample}\t{kind}").unwrap();
        }
        let failed =
            |e: std::io::Error| Failure::host("publish_failed", "audio").detail(e.to_string());
        let mut artifact = |role: &str, name: &str, bytes: usize, hash: String| {
            run.artifacts
                .push(json!({"role":role,"path":name,"complete":true,"bytes":bytes,"sha256":hash}));
        };
        files::publish_bytes(dir, "cues.tsv", log.as_bytes()).map_err(failed)?;
        artifact("cues", "cues.tsv", log.len(), files::hash(log.as_bytes()));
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
        let header = header.to_bytes();
        let mut digest = Sha256::new();
        files::publish_with(dir, "mix.wav", |file| {
            file.write_all(&header)?;
            digest.update(&header);
            let mut block = [0; WAV_BLOCK];
            for tick in self.pcm.chunks_exact(FRAMES) {
                for (v, bytes) in tick.iter().flatten().zip(block.chunks_exact_mut(2)) {
                    bytes.copy_from_slice(&((v * 32768.).round() as i16).to_le_bytes());
                }
                file.write_all(&block)?;
                digest.update(block.as_slice());
            }
            Ok(())
        })
        .map_err(failed)?;
        artifact(
            "audio",
            "mix.wav",
            header.len() + size as usize,
            files::hex(&digest.finalize()),
        );
        receipt["complete"] = json!(true);
        Ok(())
    }
}

#[test]
fn suggested_interval_fits_the_remaining_bytes() {
    let room = FIXED_BYTES + 3 * PCM_BYTES_PER_TICK - 1;
    for picture in [0, ax_core::game::View::RECORDING_BYTES] {
        let budgets = Budgets::new(room + 100 + picture);
        let _other = budgets.reserve(Pool::Temporary, 100).unwrap();
        let plan = |start| Plan {
            start,
            end: 900,
            ..Default::default()
        };
        let mut limits = json!({});
        let error = Capture::new(plan(897), &budgets, picture, &mut limits)
            .err()
            .unwrap();
        assert_eq!(error.reason, "audio_memory");
        assert_eq!(limits["available_bytes"], room);
        assert_eq!(limits["max_capture_ticks"], 2);
        let detail = error.detail.unwrap();
        assert!(detail.contains("--audio 898..900"));
        assert_eq!(detail.contains("picture"), picture > 0);

        let take = Capture::new(plan(898), &budgets, picture, &mut limits).unwrap();
        assert_eq!(
            budgets.remaining(Pool::Temporary),
            picture + PCM_BYTES_PER_TICK - 1
        );
        let error = Capture::new(plan(899), &budgets, picture, &mut limits)
            .err()
            .unwrap();
        assert_eq!(limits["max_capture_ticks"], 0);
        assert!(error.detail.unwrap().contains("One tick needs"));
        drop(take);
        assert_eq!(budgets.remaining(Pool::Temporary), room + picture);
    }
}

#[test]
fn float_faults_are_located_before_pcm_clamping() {
    let budgets = Budgets::new(FIXED_BYTES + PCM_BYTES_PER_TICK);
    let mut take = Capture::new(
        Plan {
            start: 1,
            end: 2,
            ..Default::default()
        },
        &budgets,
        0,
        &mut json!({}),
    )
    .unwrap();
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
