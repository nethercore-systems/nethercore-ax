//! A saved audio check has the same tick and sample bounds in both tools.
use super::MIX_FRAMES;
use serde::Deserialize;

pub type Stereo = [f32; 2];

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub version: u8,
    pub start: u16,
    pub end: u16,
    pub slot: Option<u8>,
    #[serde(default)]
    #[allow(dead_code, reason = "Only Console judges the captured waveform")]
    pub allow_clipping: bool,
    pub cues: Option<Vec<(u16, u32, String, bool)>>,
    #[serde(default)]
    pub peaks: Vec<Peak>,
    #[serde(default)]
    pub marks: Vec<Mark>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Peak {
    pub start: usize,
    pub end: usize,
    pub left: Stereo,
    pub right: Stereo,
    pub every: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mark {
    pub frame: usize,
    pub value: Stereo,
    pub tolerance: f32,
}

impl Plan {
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        let text = std::str::from_utf8(bytes).map_err(|_| "expected UTF-8 TOML")?;
        toml_edit::de::from_str(text).map_err(|e| e.to_string())
    }

    pub fn validate(&self, ticks: u16, slots: usize) -> Result<(), &'static str> {
        if self.version != 1
            || self.start >= self.end
            || self.end > ticks
            || self
                .slot
                .is_some_and(|s| !(1..=slots).contains(&usize::from(s)))
        {
            return Err(
                "use version 1, a nonempty interval within the scenario and an available listener slot",
            );
        }
        let interval = self.frames();
        let mut work = 0;
        for p in &self.peaks {
            if !interval.contains(&p.start)
                || p.end <= p.start
                || p.end > interval.end
                || p.every
                    .is_some_and(|n| n == 0 || !(p.end - p.start).is_multiple_of(n))
                || [p.left, p.right]
                    .iter()
                    .any(|&[lo, hi]| !lo.is_finite() || !hi.is_finite() || lo < 0. || lo > hi)
            {
                return Err("check the peak range, stride and stereo bounds");
            }
            work += p.end - p.start;
        }
        if work > 4 * interval.len()
            || self.marks.iter().any(|m| {
                !interval.contains(&m.frame)
                    || !m.tolerance.is_finite()
                    || m.tolerance < 0.
                    || m.value.iter().any(|v| !v.is_finite())
            })
        {
            return Err("check the waveform positions, tolerances and total sample work");
        }
        if let Some(expected) = &self.cues
            && (expected.windows(2).any(|p| p[0].0 > p[1].0)
                || expected.iter().any(|(tick, _, name, _)| {
                    !(self.start..self.end).contains(tick) || name.is_empty() || name.len() > 32
                }))
        {
            return Err("supply ordered cues within the mix interval and names of 1–32 bytes");
        }
        Ok(())
    }

    pub fn frames(&self) -> std::ops::Range<usize> {
        self.start as usize * MIX_FRAMES..self.end as usize * MIX_FRAMES
    }
}
