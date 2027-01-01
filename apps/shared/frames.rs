//! The Console checks rendered pixels; DevKit checks the published PNG against the same request.
use super::{Object, REPORT_LIMIT};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Picture {
    pub at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub marker: Option<String>,
    #[serde(default)]
    pub pixels: Vec<(u32, u32, [u8; 4], u8)>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    version: u8,
    pub profile: String,
    pub view: String,
    pub size: [u32; 2],
    pub frames: Vec<Object<Picture>>,
    pub texture: Option<String>,
    pub buffer: Option<(String, u64, u64)>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code, reason = "Shared clip plans are consumed by Console")]
pub struct Clip {
    pub version: u8,
    pub profile: String,
    pub view: String,
    pub size: [u32; 2],
    pub start: u16,
    pub end: u16,
    pub fps: u32,
}

#[derive(Clone, Copy, Debug)]
#[allow(dead_code, reason = "Shared clip plans are consumed by Console")]
pub struct ClipPlan {
    pub slot: Option<u8>,
    pub period: u32,
    pub frames: u32,
}

#[derive(Clone, Copy)]
pub struct Selection {
    pub tick: i32,
    pub slot: Option<u8>,
}

fn software(profile: &str) -> bool {
    profile == "software-vulkan"
}

fn adapter_help(profile: &str, reason: &str) -> Option<&'static str> {
    Some(match reason {
        "device" if software(profile) => {
            "software-vulkan found a CPU adapter but could not open it. Check the driver and limits in vulkaninfo."
        }
        "device" => {
            "vulkan found an adapter but could not open it. Check the driver and limits in vulkaninfo."
        }
        "adapter" | "software_adapter" if software(profile) => {
            "software-vulkan needs a CPU Vulkan adapter. Check for a CPU device in vulkaninfo. To allow a GPU, choose vulkan in the frame request."
        }
        "adapter" => {
            "vulkan needs a usable Vulkan adapter. Check that vulkaninfo lists a device in this environment."
        }
        _ => return None,
    })
}

fn parse_view(view: &str, slots: usize) -> Result<Option<u8>, String> {
    if view == "spectator" {
        return Ok(None);
    }
    view.strip_prefix("slot:")
        .and_then(|s| s.parse::<u8>().ok())
        .filter(|&i| (1..=slots).contains(&usize::from(i)) && view == format!("slot:{i}"))
        .map(Some)
        .ok_or_else(|| format!("Set view to spectator or slot:N with N from 1 to {slots}."))
}

fn check_size([w, h]: [u32; 2]) -> Result<(), String> {
    if w.min(h) == 0 || w.max(h) > 4096 {
        return Err(format!(
            "Requested size {w}x{h}. Use 1 to 4096 pixels per axis."
        ));
    }
    Ok(())
}

fn check_profile(profile: &str) -> Result<(), String> {
    if matches!(profile, "software-vulkan" | "vulkan") {
        Ok(())
    } else {
        Err("Set profile to vulkan or software-vulkan.".into())
    }
}

pub fn boundary(at: &str, ticks: u16) -> Option<i32> {
    if at == "initial" {
        return Some(-1);
    }
    at.strip_prefix("confirmed:")?
        .parse::<u16>()
        .ok()
        .filter(|&n| n < ticks)
        .map(i32::from)
}

pub fn png_limit([w, h]: [u32; 2]) -> usize {
    (w * 4 + 1) as usize * h as usize + 65536
}

impl Request {
    pub fn software(&self) -> bool {
        software(&self.profile)
    }

    pub fn adapter_help(&self, reason: &str) -> Option<&'static str> {
        adapter_help(&self.profile, reason)
    }

    pub fn required(&self) -> Vec<&str> {
        let mut required = vec![self.profile.as_str(), "rgba8-srgb"];
        if self.texture.is_some() {
            required.push("scene");
        }
        if self.buffer.is_some() {
            required.push("indices");
        }
        required
    }

    pub fn stride(&self, bpp: u32) -> u32 {
        (self.size[0] * bpp).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
    }

    pub fn view(&self, index: usize) -> &str {
        self.frames[index].0.view.as_deref().unwrap_or(&self.view)
    }

    pub fn selection(&self, ticks: u16, slots: usize) -> Result<(Vec<Selection>, usize), String> {
        let [w, h] = self.size;
        let n = self.frames.len();
        if self.version != 1 {
            return Err(format!(
                "Frame request version {} is unsupported. Use version 1.",
                self.version
            ));
        }
        if n == 0 {
            return Err("Requested 0 frames. Select at least one frame.".into());
        }
        check_profile(&self.profile)?;
        let default_slot = parse_view(&self.view, slots)?;
        check_size(self.size)?;
        if self.texture.as_deref().is_some_and(|s| s != "scene") {
            return Err("Set texture to scene or omit it.".into());
        }
        if let Some((name, offset, len)) = &self.buffer {
            if name != "indices" {
                return Err("Only the indices buffer is available.".into());
            }
            if !(1..=65536).contains(len)
                || offset % 4 != 0
                || len % 4 != 0
                || offset.checked_add(*len).is_none()
            {
                return Err(format!(
                    "Invalid buffer offset {offset} and length {len}. Use multiples of 4 bytes, length 4 to 65536, within the first mesh's indices."
                ));
            }
        }
        let mut selected: Vec<Selection> = Vec::with_capacity(n);
        let mut marker_bytes = 0;
        for (i, Object(picture)) in self.frames.iter().enumerate() {
            let frame = i + 1;
            let tick = boundary(&picture.at, ticks)
                .filter(|&t| t < 0 || picture.at == format!("confirmed:{t}"))
                .ok_or_else(|| {
                    format!("Frame {frame} needs `at` set to initial or confirmed:T with an unpadded tick from 0 to {}.", ticks.saturating_sub(1))
                })?;
            let slot = match picture.view.as_deref() {
                Some(view) => parse_view(view, slots).map_err(|e| format!("Frame {frame}: {e}"))?,
                None => default_slot,
            };
            if selected.last().is_some_and(|s| s.tick > tick) {
                return Err(format!(
                    "Frame {frame} must come after frame {i}. Select frames in time order."
                ));
            }
            // Only the current moment can repeat, at most once per seat plus spectator.
            if selected
                .iter()
                .rev()
                .take_while(|s| s.tick == tick)
                .any(|s| s.slot == slot)
            {
                return Err(format!(
                    "Frame {frame} repeats {} at {}. Select each view once per moment.",
                    self.view(i),
                    picture.at
                ));
            }
            if let Some(marker) = &picture.marker {
                super::check_name(marker, true)
                    .map_err(|e| format!("Frame {frame} marker: {e}"))?;
                // Add ,"marker":"" to each artifact. Valid names need no escaping.
                marker_bytes += 12 + marker.len();
            }
            for (j, &(x, y, _, _)) in picture.pixels.iter().enumerate() {
                if x >= w || y >= h {
                    return Err(format!(
                        "Frame {frame} pixel {} at ({x},{y}) is outside {w}x{h}. Coordinates start at (0,0).",
                        j + 1
                    ));
                }
            }
            selected.push(Selection { tick, slot });
        }

        // The report embeds the compact request. Allow 1 KiB per published
        // artifact for names, camera, canvas, hashes and sizes, and 32 KiB
        // for the CPU identity, result and graphics metrics.
        let compact = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        let per_frame =
            1 + usize::from(self.texture.is_some()) + usize::from(self.buffer.is_some());
        let report_bound = (32 << 10) + compact.len() + (n * 1024 + marker_bytes) * per_frame;
        if report_bound > REPORT_LIMIT {
            return Err(format!(
                "{n} frames need up to {report_bound} bytes in the {REPORT_LIMIT}-byte report. Select fewer frames, readbacks or pixel checks."
            ));
        }
        Ok((selected, report_bound))
    }

    pub fn difference(&self, index: usize, tick: i32, rgba: &[u8]) -> Option<Value> {
        let Object(picture) = &self.frames[index];
        let w = self.size[0];
        for &(x, y, expected, tolerance) in &picture.pixels {
            let i = ((y * w + x) * 4) as usize;
            let actual = &rgba[i..i + 4];
            let delta = std::array::from_fn::<_, 4, _>(|i| actual[i].abs_diff(expected[i]));
            if delta[3] != 0 || delta[..3].iter().any(|&d| d > tolerance) {
                return Some(json!({"tick":tick,"at":picture.at,"view":self.view(index),
                    "xy":[x,y],"expected":expected,"actual":actual,"delta":delta,"tolerance":tolerance}));
            }
        }
        None
    }
}

#[allow(dead_code, reason = "Shared clip plans are consumed by Console")]
impl Clip {
    pub fn software(&self) -> bool {
        software(&self.profile)
    }

    pub fn adapter_help(&self, reason: &str) -> Option<&'static str> {
        adapter_help(&self.profile, reason)
    }

    pub fn required(&self) -> Vec<&str> {
        vec![self.profile.as_str(), "rgba8-srgb"]
    }

    pub fn stride(&self, bpp: u32) -> u32 {
        (self.size[0] * bpp).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
    }

    pub fn resources(&self) -> String {
        format!("{}: display", self.view)
    }

    pub fn validate(&self, ticks: u16, slots: usize) -> Result<ClipPlan, String> {
        if self.version != 1 {
            return Err(format!(
                "Clip request version {} is unsupported. Use version 1.",
                self.version
            ));
        }
        check_profile(&self.profile)?;
        let slot = parse_view(&self.view, slots)?;
        check_size(self.size)?;
        let hz = u32::from(ax_core::scheduler::TICK_HZ);
        if self.fps == 0 || !hz.is_multiple_of(self.fps) {
            return Err(format!(
                "Set fps to a positive divisor of {hz} Hz so every frame lasts a whole number of ticks."
            ));
        }
        if self.start >= self.end || self.end > ticks {
            return Err(format!(
                "Use start < end within the replay's 0 to {} confirmed ticks (half-open interval).",
                ticks.saturating_sub(1)
            ));
        }
        let period = hz / self.fps;
        let length = u32::from(self.end - self.start);
        if !length.is_multiple_of(period) {
            return Err(format!(
                "Clip duration {length} ticks is not a multiple of the {period}-tick frame period at {} fps.",
                self.fps
            ));
        }
        Ok(ClipPlan {
            slot,
            period,
            frames: length / period,
        })
    }

    pub fn selection(&self, plan: ClipPlan, index: usize) -> Option<Selection> {
        (index < plan.frames as usize).then(|| Selection {
            tick: i32::from(self.start) + index as i32 * plan.period as i32,
            slot: plan.slot,
        })
    }
}
