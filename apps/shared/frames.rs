//! The Console checks rendered pixels; DevKit checks the published PNG against the same request.
use super::Object;
use ax_core::game::Game;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const REQUEST_LIMIT: usize = 4096;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Picture {
    pub at: String,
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
        self.profile == "software-vulkan"
    }

    pub fn adapter_help(&self, reason: &str) -> Option<&'static str> {
        Some(match reason {
            "device" if self.software() => {
                "software-vulkan found a CPU adapter but could not open it. Check the driver and limits in vulkaninfo."
            }
            "device" => {
                "vulkan found an adapter but could not open it. Check the driver and limits in vulkaninfo."
            }
            "adapter" | "software_adapter" if self.software() => {
                "software-vulkan needs a CPU Vulkan adapter. Check for a CPU device in vulkaninfo. To allow a GPU, choose vulkan in the frame request."
            }
            "adapter" => {
                "vulkan needs a usable Vulkan adapter. Check that vulkaninfo lists a device in this environment."
            }
            _ => return None,
        })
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

    // Padded readback and PNG bound for one picture, then total output.
    // Validate the axes, frame count and optional buffer range first.
    pub fn capture_bytes(&self) -> (usize, usize, usize) {
        let h = self.size[1];
        let mut staging = self.stride(4) * h;
        if self.texture.is_some() {
            staging += self.stride(8) * h;
        }
        if let Some((_, _, len)) = self.buffer {
            staging += len as u32;
        }
        let padded = staging as usize;
        let png = png_limit(self.size);
        (padded, png, self.frames.len() * (padded + png))
    }

    pub fn selection(&self, ticks: u16, slots: usize) -> Result<(Option<u8>, Vec<i32>), String> {
        let selected = self.validate(ticks, slots).ok_or("invalid frame request")?;
        // The packed image is scratch. It is reused for the next readback.
        const FRAME_MIB: usize = 24;
        const OUTPUT_MIB: usize = 48;
        let [w, h] = self.size;
        let n = self.frames.len();
        let (padded, png, output) = self.capture_bytes();
        let frame = padded + png + (4 * w * h) as usize;
        if frame > FRAME_MIB << 20 {
            return Err(format!(
                "{w}x{h} capture needs {frame} bytes per frame (limit {FRAME_MIB} MiB). Reduce the capture size or omit optional readbacks."
            ));
        }
        if output > OUTPUT_MIB << 20 {
            return Err(format!(
                "{n} frames at {w}x{h} need up to {output} bytes of output (limit {OUTPUT_MIB} MiB total). Select fewer frames or reduce the capture size."
            ));
        }
        Ok(selected)
    }

    fn validate(&self, ticks: u16, slots: usize) -> Option<(Option<u8>, Vec<i32>)> {
        let [w, h] = self.size;
        let n = self.frames.len();
        let slot = match self.view.as_str() {
            "spectator" => None,
            s => Some(
                s.strip_prefix("slot:")
                    .and_then(|s| s.parse::<u8>().ok())
                    .filter(|&i| {
                        (1..=slots).contains(&usize::from(i)) && s == format!("slot:{i}")
                    })?,
            ),
        };
        if self.version != 1
            || !matches!(self.profile.as_str(), "software-vulkan" | "vulkan")
            || !(1..=Game::MAX_PICTURES).contains(&n)
            || w.min(h) == 0
            || w.max(h) > 4096
            || self.texture.as_deref().is_some_and(|s| s != "scene")
        {
            return None;
        }
        if let Some((name, offset, len)) = &self.buffer
            && (name != "indices"
                || !(1..=65536).contains(len)
                || offset % 4 != 0
                || len % 4 != 0
                || offset.checked_add(*len).is_none())
        {
            return None;
        }
        let mut selected = Vec::with_capacity(n);
        for Object(picture) in &self.frames {
            let tick = boundary(&picture.at, ticks)?;
            if tick >= 0 && picture.at != format!("confirmed:{tick}")
                || selected.last().is_some_and(|&t| t >= tick)
                || picture.pixels.len() > 32
                || picture.pixels.iter().any(|&(x, y, _, _)| x >= w || y >= h)
            {
                return None;
            }
            selected.push(tick);
        }
        Some((slot, selected))
    }
    pub fn difference(&self, index: usize, tick: i32, rgba: &[u8]) -> Option<Value> {
        let Object(picture) = &self.frames[index];
        let w = self.size[0];
        for &(x, y, expected, tolerance) in &picture.pixels {
            let i = ((y * w + x) * 4) as usize;
            let actual = &rgba[i..i + 4];
            let delta = std::array::from_fn::<_, 4, _>(|i| actual[i].abs_diff(expected[i]));
            if delta[3] != 0 || delta[..3].iter().any(|&d| d > tolerance) {
                return Some(json!({"tick":tick,"at":picture.at,"view":self.view,
                    "xy":[x,y],"expected":expected,"actual":actual,"delta":delta,"tolerance":tolerance}));
            }
        }
        None
    }
}
