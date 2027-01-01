//! A project names Console's own request. Never follow paths supplied by a receipt.
use super::*;
use oxiarc_png::{BitDepth, ColorType, Decoder, SrgbRenderingIntent};

// Record requested outputs before any comparison can fail. Only host-generated
// names enter the inventory, never paths taken from a report.
pub(super) fn remember_outputs(
    run: &mut Run,
    receipt: &str,
    items: Option<&[Value]>,
    mix: bool,
    pictures: Option<&Pictures>,
    recording: bool,
) {
    let mut remember = |role: &str, name: &str, limit: usize| {
        let Some(items) = items else {
            // Stop can reap Console between publishing a WAV and its report.
            // Snapshot only this invocation's fresh outputs and staging files.
            for leaf in [name.to_owned(), format!("{name}.partial")] {
                let path = Path::new(receipt).join(leaf);
                let full = run.dir.join(&path);
                if run.check_folder(&path).is_ok()
                    && let Ok(m) = full.symlink_metadata()
                    && launch::regular(&m)
                    && m.len() <= limit as u64
                    && let Ok(digest) = fs::File::open(full).and_then(launch::file_hash)
                {
                    run.files
                        .push((path, m.len() as usize, format!("{digest:x}")));
                }
            }
            return;
        };
        if let Some(item) = items
            .iter()
            .find(|a| a["role"] == role && a["path"] == name)
            && item["complete"] == true
            && let Some(len) = item["bytes"].as_u64().filter(|&n| n <= limit as u64)
            && let Some(digest) = item["sha256"].as_str().filter(|s| s.len() == 64)
        {
            run.files.push((
                Path::new(receipt).join(name),
                len as usize,
                digest.to_owned(),
            ));
        }
    };
    if items.is_none() {
        remember("", "report.json", launch::REPORT_LIMIT);
    }
    if recording {
        remember("recording", "run.axr", launch::RECORDING_BYTES);
    }
    if mix {
        remember("cues", "cues.tsv", launch::CUES * launch::CUE_BYTES);
        remember(
            "audio",
            "mix.wav",
            44 + launch::SCRIPT_TICKS as usize * launch::MIX_FRAMES * 4,
        );
    }
    if let Some(pictures) = pictures {
        let request = &pictures.request;
        for i in 1..=pictures.selected.len() {
            remember("frame", &format!("frame-{i}.png"), png_limit(request.size));
            if request.texture.is_some() {
                remember(
                    "scene",
                    &format!("frame-{i}.rgba16f"),
                    (request.stride(8) * request.size[1]) as usize,
                );
            }
            if let Some((_, _, len)) = request.buffer {
                remember("indices", &format!("frame-{i}.indices"), len as usize);
            }
        }
    }
}

// Console owns plan parsing and signal checks. Verify exactly the two files
// it produced, then compare the selected ear across all runs on this host.
pub(super) fn check_mix(
    run: &Run,
    receipt: &str,
    plan: &[u8],
    report: &Value,
    items: &mut Vec<Value>,
    first: Option<&Value>,
) -> Result<(), Error> {
    let invalid = || Error::Stage(format!("{receipt}: invalid Console audio receipt"));
    let mix = &report["audio"];
    if mix["complete"] != true
        || mix["route"] != "capture"
        || mix["plan_sha256"] != hash(plan)
        || mix["sample_rate"] != launch::MIX_RATE
    {
        return Err(invalid());
    }
    let frames = mix["frames"]
        .as_u64()
        .filter(|&n| n > 0 && n <= u64::from(launch::SCRIPT_TICKS) * launch::MIX_FRAMES as u64)
        .ok_or_else(invalid)? as usize;
    for (role, name, limit) in [
        ("cues", "cues.tsv", launch::CUES * launch::CUE_BYTES),
        ("audio", "mix.wav", 44 + frames * 4),
    ] {
        let i = items
            .iter()
            .position(|a| a["role"] == role)
            .ok_or_else(invalid)?;
        let item = items.swap_remove(i);
        let path = Path::new(receipt).join(name);
        run.check_folder(&path)?;
        let bytes = input(&run.dir, &path, limit)?;
        if item["path"] != name
            || item["complete"] != true
            || item["bytes"] != bytes.len()
            || item["sha256"] != hash(&bytes)
            || role == "audio" && bytes.len() != limit
        {
            return Err(invalid());
        }
        if let Some(original) = first
            && !original["artifacts"]
                .as_array()
                .is_some_and(|a| a.contains(&item))
        {
            return Err(Error::Stage(format!(
                "{receipt}/{name} differs from the first run. Set slot in the audio plan to compare the same listener."
            )));
        }
    }
    Ok(())
}

// Prefer the first failure, then a checked landmark, then an unannotated picture.
pub struct Comparison {
    pub case_index: usize,
    pub label: String,
    pub size: [u32; 2],
    pub pixels: Vec<u8>,
    pub samples: Option<[[u8; 4]; 2]>,
}

pub(super) struct Pictures {
    pub(super) bytes: Vec<u8>,
    pub(super) request: Request,
    selected: Vec<launch::frames::Selection>,
}

impl Pictures {
    pub(super) fn shader_warning(&self, report: &Value) -> Option<String> {
        let issue = &report["capture"]["first_shader_refusal"];
        let tick = i32::try_from(issue["tick"].as_i64()?).ok()?;
        let index = usize::try_from(issue["picture"].as_u64()?)
            .ok()?
            .checked_sub(1)?;
        if self.selected.get(index)?.tick != tick {
            return None;
        }
        let at = &self.request.frames[index].0.at;
        let view = self.request.view(index);
        let domain = issue["domain"].as_str()?;
        let stage = issue["stage"]
            .as_str()
            .map_or(String::new(), |s| format!(" {s}"));
        let name = issue["shader"]
            .as_str()
            .map_or(String::new(), |s| format!(" {s}"));
        let reason = issue["reason"].as_str()?;
        let text = format!("{at} {view} | {domain}{stage} shader{name} fell back | {reason}");
        report_line(&text).then_some(text)
    }

    pub(super) fn parse(file: &str, bytes: Vec<u8>, case: &Case) -> Result<Self, Error> {
        let Object(request): Object<Request> =
            serde_json::from_slice(&bytes).map_err(|e| Error::Stage(format!("{file}: {e}")))?;
        let (selected, _) = request
            .selection(case.ticks, case.held.len())
            .map_err(|detail| Error::Stage(format!("{file}: {detail}")))?;
        Ok(Self {
            bytes,
            request,
            selected,
        })
    }

    pub(super) fn check(
        &self,
        run: &mut Run,
        case_index: usize,
        receipt: &str,
        report: &Value,
        items: &mut Vec<Value>,
        late: Option<&Value>,
    ) -> Result<(), Error> {
        let request = &self.request;
        let capture = &report["capture"];
        let graphics = &report["graphics"];
        let invalid = || Error::Stage(format!("{receipt}: invalid Console frame receipt"));
        if let Some(index) = capture["completed"]
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            && index < self.selected.len()
        {
            return Err(Error::Stage(format!(
                "{receipt}: incomplete capture, expected frame {} at {} for {}",
                index + 1,
                request.frames[index].0.at,
                request.view(index)
            )));
        }
        let mut required = request.required();
        let renderer = capture["required"]
            .as_array()
            .and_then(|a| a.last())
            .and_then(Value::as_str)
            .ok_or_else(invalid)?;
        required.push(renderer);
        if !matches!(renderer, "canvas" | "unlit_mesh" | "standard_mesh")
            || capture["sha256"] != hash(&self.bytes)
            || capture["request"] != json!(request)
            || capture["required"] != json!(required)
            || capture["effective"] != capture["required"]
            || capture["completed"] != self.selected.len()
            || capture.get("first_missing").is_some()
            || graphics["backend"] != "Vulkan"
            || graphics["depth"] != "Depth24Plus"
            || graphics["last_frame"]["submission"] != self.selected.len()
            || graphics["last_frame"]["tick"] != self.selected[self.selected.len() - 1].tick
            || graphics["samples"] != 1
            || graphics["format"] != "Bgra8UnormSrgb"
            || graphics["hdr"] != "Rgba16Float"
            || !["adapter", "driver", "driver_info", "device_type"]
                .iter()
                .all(|k| graphics[*k].is_string())
            || request.software() && graphics["device_type"] != "Cpu"
        {
            return Err(invalid());
        }
        let [w, h] = request.size;
        let stride = request.stride(4);
        let scene_stride = request.stride(8);
        let mut difference = None;
        for (i, selected) in self.selected.iter().enumerate() {
            let tick = selected.tick;
            let picture = &request.frames[i].0;
            let at = &picture.at;
            let view = request.view(i);
            let mut take = |role: &str, extension: &str, limit: usize| -> Result<_, Error> {
                run.check_cancel()?;
                let index = items
                    .iter()
                    .position(|a| a["role"] == role && a["tick"] == tick && a["view"] == view)
                    .ok_or_else(|| {
                        Error::Stage(format!("{receipt}: missing {role} at {at} for {view}"))
                    })?;
                let item = items.swap_remove(index);
                let name = format!("frame-{}.{extension}", i + 1);
                if item["at"] != *at
                    || item["marker"] != json!(picture.marker)
                    || item["complete"] != true
                    || item["path"] != name
                {
                    return Err(invalid());
                }
                let path = Path::new(receipt).join(name);
                run.check_folder(&path)?;
                let bytes = input(&run.dir, &path, limit)?;
                if item["bytes"] != bytes.len()
                    || item["sha256"] != hash(&bytes)
                    || role != "frame" && bytes.len() != limit
                {
                    return Err(invalid());
                }
                Ok((item, bytes))
            };
            if request.texture.is_some() {
                let (scene, _) = take("scene", "rgba16f", (scene_stride * h) as usize)?;
                if scene["stride"] != scene_stride
                    || scene["format"] != "Rgba16Float"
                    || scene["size"] != json!(request.size)
                {
                    return Err(invalid());
                }
            }
            if let Some((_, offset, len)) = request.buffer {
                let (indices, _) = take("indices", "indices", len as usize)?;
                if indices["format"] != "u32le"
                    || indices["offset"] != offset
                    || indices["length"] != len
                {
                    return Err(invalid());
                }
            }
            let (frame, png) = take("frame", "png", png_limit(request.size))?;
            if frame["stride"] != stride
                || frame["size"] != json!(request.size)
                || frame["coverage"] != json!([0, 0, w, h])
                || frame["format"] != "rgba8-srgb"
                || !valid_canvas(&frame["canvas"], request.size)
                || !frame["camera"]
                    .as_array()
                    .is_some_and(|a| a.len() == 9 && a.iter().all(Value::is_number))
            {
                return Err(invalid());
            }
            let rgba = decode(&png, request.size).ok_or_else(invalid)?;
            if difference.is_none() {
                difference = request.difference(i, tick, &rgba);
                let pixels = &picture.pixels;
                if difference.is_some()
                    || run
                        .comparison
                        .as_ref()
                        .is_none_or(|image| image.samples.is_none() && !pixels.is_empty())
                {
                    let mut label = format!("{receipt} / {at} / {view}");
                    let sample = difference
                        .as_ref()
                        .and_then(|d| {
                            pixels.iter().find(|(x, y, expected, _)| {
                                d["xy"] == json!([x, y]) && d["expected"] == json!(expected)
                            })
                        })
                        .or_else(|| pixels.first());
                    let samples = sample.map(|&(x, y, expected, _)| {
                        label.push_str(&format!(" / ({x}, {y})"));
                        let offset = ((y * w + x) * 4) as usize;
                        let actual = rgba[offset..offset + 4].try_into().unwrap();
                        [expected, actual]
                    });
                    run.comparison = Some(Comparison {
                        case_index,
                        label,
                        size: request.size,
                        pixels: rgba,
                        samples,
                    });
                }
            }
            if let Some(original) = late
                && !original["artifacts"]
                    .as_array()
                    .is_some_and(|a| a.contains(&frame))
            {
                return Err(Error::Stage(format!(
                    "{at} {view}: straight frame differs from corrected frame"
                )));
            }
        }
        let first = &report["first_difference"];
        if first.get("view").is_some() && difference.as_ref() != Some(first)
            || difference.is_some_and(|d| {
                first["tick"]
                    .as_i64()
                    .is_none_or(|t| Some(t) >= d["tick"].as_i64())
                    && *first != d
            })
        {
            return Err(invalid());
        }
        Ok(())
    }
}

fn valid_canvas(value: &Value, [w, h]: [u32; 2]) -> bool {
    let Some(size) = value.get("logical") else {
        return false;
    };
    let Ok(logical) = Option::<[u32; 2]>::deserialize(size) else {
        return false;
    };
    // ax.canvas admits positive signed 32-bit dimensions.
    if logical.is_some_and(|pair| pair.iter().any(|&v| v == 0 || v > i32::MAX as u32)) {
        return false;
    }
    let (origin, step, denominator) =
        ax_graphics::canvas::Canvas::new([0, 0, w, h], logical).transform();
    value["origin"] == json!(origin)
        && value["step"] == json!(step)
        && value["denominator"] == json!(denominator)
}

fn decode(bytes: &[u8], size: [u32; 2]) -> Option<Vec<u8>> {
    let [w, h] = size;
    // finish() stops at IEND even if the decoder buffered more bytes.
    let mut chunks = oxiarc_png::chunk::ChunkIter::new(bytes);
    chunks.by_ref().last()?.ok()?;
    if chunks.position() != bytes.len() {
        return None;
    }
    let mut decoder = Decoder::new(bytes);
    decoder.ignore_checksums(false);
    let mut reader = decoder.read_info().ok()?;
    let info = reader.info();
    if [info.width, info.height] != size
        || info.bit_depth != BitDepth::Eight
        || info.color_type != ColorType::Rgba
        || info.srgb != Some(SrgbRenderingIntent::Perceptual)
        || info.interlaced
        || info.animation_control.is_some()
    {
        return None;
    }
    let len = (w * h * 4) as usize;
    let mut pixels = Vec::new();
    pixels.try_reserve_exact(len).ok()?;
    pixels.resize(len, 0);
    reader.next_frame(&mut pixels).ok()?;
    reader.finish().ok()?;
    Some(pixels)
}
#[test]
fn frame_evidence() {
    use oxiarc_png::{
        Encoder,
        chunk::{self, ChunkIter},
    };
    let mut png = Vec::new();
    let mut encoder = Encoder::new(&mut png, 1, 1);
    encoder.set_color(ColorType::Rgba);
    encoder.set_source_srgb(SrgbRenderingIntent::Perceptual);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&[1, 2, 3, 255]).unwrap();
    writer.finish().unwrap();
    assert_eq!(decode(&png, [1, 1]).unwrap(), [1, 2, 3, 255]);
    // Damage only the zlib checksum, with a correct PNG chunk CRC.
    let mut broken = png[..8].to_vec();
    for chunk in ChunkIter::new(&png) {
        let (kind, bytes) = chunk.unwrap();
        let mut data = bytes.to_vec();
        if kind == chunk::IDAT {
            *data.last_mut().unwrap() ^= 1;
        }
        chunk::write_chunk(&mut broken, kind, &data).unwrap();
    }
    assert!(decode(&broken, [1, 1]).is_none());
    png.push(0);
    assert!(decode(&png, [1, 1]).is_none());

    let mut canvas = json!({"origin":[0,0],"step":2,"denominator":2});
    assert!(!valid_canvas(&canvas, [324, 256]));
    canvas["logical"] = Value::Null;
    assert!(valid_canvas(&canvas, [324, 256]));
    for invalid in [json!([0, 0]), json!([1]), json!("bad"), json!([320, 180])] {
        canvas["logical"] = invalid;
        assert!(!valid_canvas(&canvas, [324, 256]));
    }
    canvas["origin"] = json!([4, 76]);
    assert!(valid_canvas(&canvas, [324, 256]));
    canvas["step"] = json!(987);
    assert!(!valid_canvas(&canvas, [324, 256]));
}
