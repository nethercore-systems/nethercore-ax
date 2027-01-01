//! Optional `run` sink. Keep the recording identity CPU-only: the same .axr
//! replays without a GPU, and a picture request cannot change the input plan.
use super::*;
use crate::clip::{Encoder, WAIT as ENCODER_WAIT};
use crate::launch::frames::{Clip, ClipPlan};
pub(super) use crate::launch::frames::{Request, Selection, png_limit};
use crate::{
    Game, Run, input,
    launch::{INPUT_BYTES, MIX_FRAMES, MIX_RATE, Object},
};
use std::{
    io::{Seek, SeekFrom},
    path::{Path, PathBuf},
};

pub(crate) struct Capture<'a> {
    budgets: &'a Budgets,
    mode: Mode,
    generation: Generation,
    frames: Vec<Recording>,
}

enum Mode {
    Pictures {
        request: Request,
        selected: Vec<Selection>,
    },
    Clip {
        request: Clip,
        plan: ClipPlan,
        ffmpeg: PathBuf,
        audio: bool,
    },
}

fn invalid() -> Failure {
    Failure::input("invalid_capture", "frames")
}

impl<'a> Capture<'a> {
    pub(crate) fn read(
        file: &str,
        ticks: u16,
        slots: usize,
        rom: &Rom<'_>,
        budgets: &'a Budgets,
        run: &mut Run<'_>,
    ) -> Result<Self> {
        let bytes = files::bytes(file, "frames", INPUT_BYTES)?;
        let request: Request = input::parse(&bytes, "frames")?;
        let n = request.frames.len();
        let (selected, report_bound) = request
            .selection(ticks, slots)
            .map_err(|detail| invalid().detail(detail))?;
        if let Some((_, offset, len)) = &request.buffer {
            let mesh = rom.mesh().ok_or_else(|| {
                invalid().detail("This ROM has no mesh. Omit the indices buffer.".into())
            })?;
            let available = mesh.indices().len() as u64 * 4;
            if *offset + *len > available {
                return Err(invalid().detail(format!(
                    "Requested indices buffer offset {offset} and length {len}. The first mesh has {available} bytes available."
                )));
            }
        }
        // The optional raw attachments are mapped and written. The display
        // copy is mapped once per picture and only the PNG goes to disk.
        let h = request.size[1];
        let mut raw = request
            .buffer
            .as_ref()
            .map_or(0, |(_, _, len)| *len as usize);
        if request.texture.is_some() {
            raw += (request.stride(8) * h) as usize;
        }
        let staging = (request.stride(4) * h) as usize + raw;
        let png = png_limit(request.size);
        let output = n.saturating_mul(raw + png);
        run.limits["frames"] = json!({"selected":n,"request_bytes":INPUT_BYTES,
            "report_bound":report_bound,"pending_bytes":0,
            "restore_bytes":Game::HEAP_BYTES,"padded_bytes_each":staging,"png_bytes_each":png,"output_bound":output});
        let mut receipt = json!({"request":request,"sha256":files::hash(&bytes),
            "required":request.required(),"effective":[]});
        request.progress(&mut receipt, 0);
        run.capture = Some(receipt);
        Ok(Self {
            budgets,
            mode: Mode::Pictures { request, selected },
            generation: Generation::default(),
            frames: Vec::with_capacity(n),
        })
    }

    pub(crate) fn read_clip(
        request: Clip,
        plan: ClipPlan,
        sha256: String,
        ffmpeg: PathBuf,
        audio: bool,
        budgets: &'a Budgets,
        run: &mut Run<'_>,
    ) -> Result<Self> {
        let n = plan.frames as usize;
        let [w, h] = request.size;
        let staging = (request.stride(4) * h) as usize;
        let output = (w as usize) * (h as usize) * 4;
        let samples = usize::from(request.end - request.start) * MIX_FRAMES;
        run.limits["clip"] = json!({"request_bytes":INPUT_BYTES,"frames":n,
            "padded_bytes_each":staging,"output_bytes_each":output,
            "restore_bytes":Game::HEAP_BYTES,"wait_seconds":ENCODER_WAIT.as_secs()});
        let audio_info = if audio {
            let plan_sha = run
                .audio
                .as_ref()
                .and_then(|audio| audio.get("plan_sha256"))
                .cloned()
                .unwrap_or(Value::Null);
            json!({"source":"mix.wav","track":true,"plan_sha256":plan_sha,"start":request.start,
                "end":request.end,"sample_rate":MIX_RATE,"channels":2,"frames":samples,"complete":false})
        } else {
            json!({"source":"silent","track":false,"start":request.start,"end":request.end,
                "sample_rate":MIX_RATE,"channels":2,"frames":0,"complete":false})
        };
        let receipt = json!({
            "request": &request,
            "sha256": sha256,
            "start": request.start,
            "end": request.end,
            "fps": request.fps,
            "view": request.view,
            "size": request.size,
            "frames": n,
            "audio": audio_info,
            "required": request.required(),
            "effective": [],
            "completed": 0,
            "complete": false,
        });
        run.clip = Some(receipt);
        Ok(Self {
            budgets,
            mode: Mode::Clip {
                request,
                plan,
                ffmpeg,
                audio,
            },
            generation: Generation::default(),
            frames: Vec::new(),
        })
    }

    pub(crate) fn start(&mut self, game: &mut Game) -> Result<()> {
        let Mode::Pictures { request, selected } = &self.mode else {
            return Ok(());
        };
        for picture in selected.iter().take_while(|s| s.tick == -1) {
            let frame = self
                .generation
                .draw(
                    game,
                    &[picture.slot],
                    Screen::new(request.size),
                    self.budgets,
                )
                .map_err(|e| e.at(-1))?;
            self.frames.push(frame);
        }
        Ok(())
    }

    pub(crate) fn next_recording_bytes(&self) -> usize {
        let total = match &self.mode {
            Mode::Pictures { selected, .. } => selected.len(),
            Mode::Clip { plan, .. } => plan.frames as usize,
        };
        if self.frames.len() < total {
            ax_core::game::View::RECORDING_BYTES
        } else {
            0
        }
    }

    pub(crate) fn drain(
        &mut self,
        game: &mut Game,
        saved: &crate::replay::Boundaries,
    ) -> Result<()> {
        loop {
            let index = self.frames.len();
            let next = match &self.mode {
                Mode::Pictures { selected, .. } => selected.get(index).copied(),
                Mode::Clip { request, plan, .. } => request.selection(*plan, index),
            };
            let Some(Selection { tick, slot }) = next else {
                break;
            };
            if game
                .last_confirmed()
                .is_none_or(|confirmed| tick > confirmed)
            {
                break;
            }
            let screen = match &self.mode {
                Mode::Pictures { request, .. } => Screen::new(request.size),
                Mode::Clip { request, .. } => Screen::new(request.size),
            };
            let (views, charge) = saved
                .record(game, tick, &[slot], screen, self.budgets)
                .map_err(|error| {
                    let error = error.at(tick);
                    if error.reason == "recording_memory" {
                        let advice = match &self.mode {
                            Mode::Pictures { .. } => "Recording the next picture needs more temporary memory. Request fewer pictures, split the run, or shorten any simultaneous --audio capture.",
                            Mode::Clip { .. } => "Recording the next video frame needs more temporary memory. Shorten the clip or any simultaneous --audio capture.",
                        };
                        error.detail(advice.into())
                    } else {
                        error
                    }
                })?;
            self.frames.push(Recording {
                screen,
                charge: Some(charge),
                ..self.generation.record(tick, views)
            });
        }
        Ok(())
    }

    pub(crate) fn show(
        self,
        rom: &mut Artwork,
        budgets: &Budgets,
        dir: &Path,
        run: &mut Run<'_>,
    ) -> Result<()> {
        match self.mode {
            Mode::Pictures { request, selected } => show_pictures(
                self.budgets,
                request,
                selected,
                self.frames,
                self.generation,
                rom,
                dir,
                run,
            ),
            Mode::Clip {
                request,
                plan,
                ffmpeg,
                audio,
            } => show_clip(
                budgets,
                request,
                plan,
                ffmpeg,
                audio,
                self.frames,
                self.generation,
                rom,
                dir,
                run,
            ),
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn show_pictures(
    budgets: &Budgets,
    request: Request,
    selected: Vec<Selection>,
    frames: Vec<Recording>,
    generation: Generation,
    rom: &mut Artwork,
    dir: &Path,
    run: &mut Run<'_>,
) -> Result<()> {
    if let Some(missing) = selected.get(frames.len()) {
        let i = frames.len();
        return Err(fault("missing_picture").at(missing.tick).detail(format!(
            "Frame {} missing at {} for {}.",
            i + 1,
            request.frames[i].0.at,
            request.view(i)
        )));
    }
    check_mesh(rom, &frames)?;
    let size = request.size;
    let Run {
        capture,
        artifacts,
        graphics,
        first_difference,
        ..
    } = run;
    let receipt = capture.as_mut().unwrap();
    render_frames(
        budgets,
        size,
        receipt,
        "picture",
        frames,
        generation,
        Sink::Pictures(request),
        rom,
        dir,
        artifacts,
        graphics,
        first_difference,
    )
}

#[allow(clippy::too_many_arguments)]
fn show_clip(
    budgets: &Budgets,
    request: Clip,
    plan: ClipPlan,
    ffmpeg: PathBuf,
    audio: bool,
    frames: Vec<Recording>,
    generation: Generation,
    rom: &mut Artwork,
    dir: &Path,
    run: &mut Run<'_>,
) -> Result<()> {
    let total = plan.frames as usize;
    if frames.len() < total {
        let tick = request.selection(plan, frames.len()).map_or(0, |s| s.tick);
        return Err(fault("missing_picture").at(tick).detail(format!(
            "Frame {} of {} missing for {}.",
            frames.len() + 1,
            total,
            request.view
        )));
    }
    check_mesh(rom, &frames)?;
    let mut meta = None;
    let mut failure = None;
    let publish = files::publish_with(dir, "clip.mp4", |file| {
        match encode_clip(
            file, &ffmpeg, &request, audio, frames, generation, budgets, rom, dir, run,
        ) {
            Ok(info) => {
                meta = Some(info);
                Ok(())
            }
            Err(error) => {
                failure = Some(error);
                Err(std::io::Error::other("clip encode failed"))
            }
        }
    });
    if let Some(error) = failure {
        return Err(error);
    }
    publish.map_err(|e| Failure::host("publish_failed", "clip").detail(e.to_string()))?;
    let Some((bytes, sha256)) = meta else {
        return Err(
            Failure::host("publish_failed", "clip").detail("clip.mp4 was not hashed.".into())
        );
    };
    run.artifacts.push(json!({
        "role":"video","path":"clip.mp4","complete":true,"bytes":bytes,"sha256":sha256
    }));
    if let Some(clip) = run.clip.as_mut() {
        clip["complete"] = json!(true);
        if let Some(audio) = clip["audio"].as_object_mut() {
            audio.insert("complete".into(), json!(true));
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn encode_clip(
    file: &mut std::fs::File,
    ffmpeg: &Path,
    request: &Clip,
    audio: bool,
    frames: Vec<Recording>,
    generation: Generation,
    budgets: &Budgets,
    rom: &mut Artwork,
    dir: &Path,
    run: &mut Run<'_>,
) -> Result<(usize, String)> {
    let stdout = file.try_clone().map_err(|error| {
        Failure::host("publish_failed", "clip").detail(format!("clip.mp4: {error}"))
    })?;
    let audio_path = if audio {
        Some(std::path::absolute(dir.join("mix.wav")).map_err(|error| {
            Failure::host("publish_failed", "clip").detail(format!("mix.wav: {error}"))
        })?)
    } else {
        None
    };
    let encoder = Encoder::spawn(ffmpeg, request, audio_path.as_deref(), stdout, ENCODER_WAIT)?;
    let target = ClipTarget::new(request.clone(), encoder)?;
    let Run {
        clip,
        artifacts,
        graphics,
        first_difference,
        ..
    } = run;
    let receipt = clip.as_mut().unwrap();
    render_frames(
        budgets,
        request.size,
        receipt,
        "frame",
        frames,
        generation,
        Sink::Clip(target),
        rom,
        dir,
        artifacts,
        graphics,
        first_difference,
    )?;
    let bytes = file
        .metadata()
        .map_err(|error| {
            Failure::host("publish_failed", "clip").detail(format!("clip.mp4: {error}"))
        })?
        .len() as usize;
    file.seek(SeekFrom::Start(0)).map_err(|error| {
        Failure::host("publish_failed", "clip").detail(format!("clip.mp4: {error}"))
    })?;
    let digest = crate::launch::file_hash(&mut *file).map_err(|error| {
        Failure::host("publish_failed", "clip").detail(format!("clip.mp4: {error}"))
    })?;
    Ok((bytes, format!("{digest:x}")))
}

#[allow(clippy::too_many_arguments)]
fn render_frames(
    budgets: &Budgets,
    size: [u32; 2],
    receipt: &mut Value,
    shader_index: &'static str,
    frames: Vec<Recording>,
    generation: Generation,
    sink: Sink,
    rom: &mut Artwork,
    dir: &Path,
    artifacts: &mut Vec<Value>,
    graphics: &mut Option<Value>,
    first_difference: &mut Option<Value>,
) -> Result<()> {
    let resources = sink.resources(0);
    let first_tick = frames.first().map_or(0, |frame| frame.tick);
    let renderer = if frames.iter().any(Recording::uses_standard) {
        "standard_mesh"
    } else if frames.iter().any(Recording::draws_mesh) {
        "unlit_mesh"
    } else {
        "canvas"
    };
    receipt["required"]
        .as_array_mut()
        .unwrap()
        .push(json!(renderer));
    let mut desc = w::InstanceDescriptor::new_without_display_handle();
    desc.backends = w::Backends::VULKAN;
    let instance = w::Instance::new(desc);
    let (mut scene, _) = Scene::open_target(
        &instance,
        None,
        rom,
        budgets,
        true,
        generation,
        Target::Capture(sink),
    )
    .map_err(|error| failure(error, first_tick, &resources))?;
    *graphics = Some(scene.report.clone());
    for (index, frame) in frames.into_iter().enumerate() {
        let result = {
            let mut proof = Proof {
                check: true,
                dir,
                artifacts,
            };
            scene.frame(&frame, size, None, &mut proof)
        };
        if let Err(error) = result {
            let resources = scene
                .capture
                .as_ref()
                .expect("capture target")
                .resources(index);
            return Err(failure(error, frame.tick, &resources));
        }
        let sink = scene.capture.as_ref().expect("capture target");
        receipt["effective"] = receipt["required"].clone();
        sink.progress(receipt, scene.submissions as usize);
        if receipt.get("first_shader_refusal").is_none() {
            let last = &scene.report["last_frame"];
            for (domain, stats) in [
                ("canvas", &last["hud"]["effects"]),
                ("screen", &last["screen"]),
                ("surface", &last["surface"]),
            ] {
                if let Some(issue) = stats["first_refusal"].as_object() {
                    let mut first = Value::Object(issue.clone());
                    first["tick"] = json!(frame.tick);
                    first[shader_index] = json!(index + 1);
                    first["domain"] = json!(domain);
                    receipt["first_shader_refusal"] = first;
                    break;
                }
            }
        }
        if let Some(diff) = scene.report.get("first_difference") {
            let tick = diff["tick"].as_i64().unwrap() as i32;
            crate::note_difference(first_difference, tick, || diff.clone());
        }
    }
    scene.capture.as_mut().expect("capture target").finish()?;
    scene
        .report
        .as_object_mut()
        .unwrap()
        .remove("first_difference");
    *graphics = Some(scene.finish());
    Ok(())
}

// Display rows carry GPU padding and BGRA channel order. PNG and clip
// publication share this exact top-down RGBA conversion.
fn display_rgba(display: &[u8], stride: usize, width: usize, out: &mut Vec<u8>) {
    for row in display.chunks_exact(stride) {
        for pixel in row[..width * 4].chunks_exact(4) {
            out.extend_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]]);
        }
    }
}

pub(super) struct ClipTarget {
    request: Clip,
    encoder: Option<Encoder>,
    scratch: Vec<u8>,
    output_bytes: usize,
}

impl ClipTarget {
    pub(super) fn new(request: Clip, encoder: Encoder) -> Result<Self> {
        let output_bytes = (request.size[0] as usize) * (request.size[1] as usize) * 4;
        let mut scratch = Vec::new();
        scratch
            .try_reserve_exact(output_bytes)
            .map_err(|_| fault("frame_memory"))?;
        Ok(Self {
            request,
            encoder: Some(encoder),
            scratch,
            output_bytes,
        })
    }

    pub(super) fn publish(
        &mut self,
        frame: &Recording,
        data: (&[u8], &[u8], &[u8]),
        strides: [u32; 2],
    ) -> Result<()> {
        let (hdr, display, _) = data;
        if !hdr.is_empty() {
            return Err(fault("capture_mode").at(frame.tick));
        }
        let [w, _] = self.request.size;
        let stride = strides[0] as usize;
        self.scratch.clear();
        display_rgba(display, stride, w as usize, &mut self.scratch);
        if self.scratch.len() != self.output_bytes {
            return Err(fault("frame_readback").at(frame.tick));
        }
        let bytes = std::mem::take(&mut self.scratch);
        let Some(encoder) = self.encoder.as_mut() else {
            return Err(Failure::host("encoder_failed", "ffmpeg")
                .phase("presentation")
                .at(frame.tick)
                .detail("FFmpeg was already closed.".into()));
        };
        match encoder.write_frame(bytes) {
            Ok(bytes) => {
                self.scratch = bytes;
                Ok(())
            }
            Err(error) => Err(error),
        }
    }

    pub(super) fn finish(&mut self) -> Result<()> {
        if let Some(mut encoder) = self.encoder.take() {
            encoder.finish()?;
        }
        Ok(())
    }
}

pub(super) enum Sink {
    Pictures(Request),
    Clip(ClipTarget),
}

impl Sink {
    pub(super) fn software(&self) -> bool {
        match self {
            Sink::Pictures(request) => request.software(),
            Sink::Clip(clip) => clip.request.software(),
        }
    }

    pub(super) fn adapter_help(&self, reason: &str) -> Option<&'static str> {
        match self {
            Sink::Pictures(request) => request.adapter_help(reason),
            Sink::Clip(clip) => clip.request.adapter_help(reason),
        }
    }

    pub(super) fn resources(&self, index: usize) -> String {
        match self {
            Sink::Pictures(request) => request.resources(index),
            Sink::Clip(clip) => clip.request.resources(),
        }
    }

    pub(super) fn texture(&self) -> bool {
        match self {
            Sink::Pictures(request) => request.texture.is_some(),
            Sink::Clip(_) => false,
        }
    }

    pub(super) fn buffer(&self) -> Option<&(String, u64, u64)> {
        match self {
            Sink::Pictures(request) => request.buffer.as_ref(),
            Sink::Clip(_) => None,
        }
    }

    pub(super) fn packing(&self) -> usize {
        match self {
            Sink::Pictures(request) => {
                let [w, h] = request.size;
                (w as usize) * (h as usize) * 4 + png_limit(request.size)
            }
            Sink::Clip(clip) => clip.output_bytes,
        }
    }

    pub(super) fn progress(&self, receipt: &mut Value, completed: usize) {
        match self {
            Sink::Pictures(request) => request.progress(receipt, completed),
            Sink::Clip(_) => receipt["completed"] = json!(completed),
        }
    }

    pub(super) fn publish(
        &mut self,
        proof: &mut Proof,
        number: (&Recording, u64),
        data: (&[u8], &[u8], &[u8]),
        strides: [u32; 2],
        report: &mut Value,
    ) -> Result<()> {
        match self {
            Sink::Pictures(request) => request.publish(proof, number, data, strides, report),
            Sink::Clip(clip) => clip.publish(number.0, data, strides),
        }
    }

    pub(super) fn finish(&mut self) -> Result<()> {
        match self {
            Sink::Pictures(_) => Ok(()),
            Sink::Clip(clip) => clip.finish(),
        }
    }
}

pub(super) fn failure(mut error: Failure, tick: i32, resources: &str) -> Failure {
    if matches!(error.reason, "gpu_wait" | "device_error")
        && let Some(detail) = &mut error.detail
    {
        detail.push(' ');
        detail.push_str(resources);
    }
    error.detail.get_or_insert_with(|| resources.to_owned());
    error.at(tick)
}

fn encode(size: [u32; 2], pixels: &[u8]) -> Result<Vec<u8>> {
    use oxiarc_png::{ColorType, Compression, Encoder, Filter, SrgbRenderingIntent};
    let limit = png_limit(size);
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(limit)
        .map_err(|_| fault("frame_memory"))?;
    bytes.resize(limit, 0);
    let mut out = &mut bytes[..];
    let mut encoder = Encoder::new(&mut out, size[0], size[1]);
    encoder.set_color(ColorType::Rgba);
    encoder.set_source_srgb(SrgbRenderingIntent::Perceptual);
    encoder.set_compression(Compression::Fastest);
    encoder.set_filter(Filter::NoFilter);
    let failed = |_| fault("png_encode");
    let mut writer = encoder.write_header().map_err(failed)?;
    writer.write_image_data(pixels).map_err(failed)?;
    writer.finish().map_err(failed)?;
    let left = out.len();
    bytes.truncate(bytes.len() - left);
    Ok(bytes)
}

impl Request {
    // Advance only after every requested file for this picture is published.
    fn progress(&self, receipt: &mut Value, completed: usize) {
        receipt["completed"] = json!(completed);
        if let Some(Object(picture)) = self.frames.get(completed) {
            receipt["first_missing"] = json!({
                "picture":completed + 1, "at":picture.at, "view":self.view(completed)
            });
        } else {
            receipt.as_object_mut().unwrap().remove("first_missing");
        }
    }

    pub(super) fn resources(&self, index: usize) -> String {
        format!(
            "{}: display{}{}",
            self.view(index),
            if self.texture.is_some() {
                ", scene"
            } else {
                ""
            },
            if self.buffer.is_some() {
                ", indices"
            } else {
                ""
            }
        )
    }

    pub(super) fn publish(
        &self,
        proof: &mut Proof,
        (frame, number): (&Recording, u64),
        data: (&[u8], &[u8], &[u8]),
        strides: [u32; 2],
        report: &mut Value,
    ) -> Result<()> {
        let (hdr, display, indices) = data;
        let [stride, hdr_stride] = strides;
        let index = number as usize - 1;
        let Object(picture) = &self.frames[index];
        let [w, h] = self.size;
        let view = &frame.views[0];
        let mut save = |role: &str, ext: &str, bytes: &[u8], mut item: Value| -> Result<()> {
            let name = format!("frame-{number}.{ext}");
            files::publish_bytes(proof.dir, &name, bytes)
                .map_err(|e| fault("frame_write").detail(format!("{role}: {e}")))?;
            item["role"] = json!(role);
            item["path"] = json!(name);
            item["tick"] = json!(frame.tick);
            item["at"] = json!(picture.at);
            item["view"] = json!(self.view(index));
            if let Some(marker) = &picture.marker {
                item["marker"] = json!(marker);
            }
            item["bytes"] = json!(bytes.len());
            item["sha256"] = json!(files::hash(bytes));
            item["complete"] = json!(true);
            proof.artifacts.push(item);
            Ok(())
        };
        if !hdr.is_empty() {
            save(
                "scene",
                "rgba16f",
                hdr,
                json!({"stride":hdr_stride,"size":self.size,"format":"Rgba16Float"}),
            )?;
        }
        if let Some((_, offset, len)) = &self.buffer {
            save(
                "indices",
                "indices",
                indices,
                json!({"offset":offset,"length":len,"format":"u32le"}),
            )?;
        }
        let mut rgba = Vec::new();
        rgba.try_reserve_exact((w * h * 4) as usize)
            .map_err(|_| fault("frame_memory"))?;
        display_rgba(display, stride as usize, w as usize, &mut rgba);
        let png = encode(self.size, &rgba)?;
        let (origin, step, denominator) = Canvas::new([0, 0, w, h], view.canvas).transform();
        save(
            "frame",
            "png",
            &png,
            json!({"stride":stride,"size":self.size,"format":"rgba8-srgb",
            "camera":view.camera.unwrap_or(View::DEFAULT_CAMERA),"coverage":[0,0,w,h],
            "canvas":{"logical":view.canvas,"origin":origin,"step":step,"denominator":denominator}}),
        )?;
        if report.get("first_difference").is_none()
            && let Some(diff) = self.difference(index, frame.tick, &rgba)
        {
            report["first_difference"] = diff;
        }
        Ok(())
    }
}
