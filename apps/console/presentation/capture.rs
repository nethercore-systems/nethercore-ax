//! Optional `run` sink. Keep the recording identity CPU-only: the same .axr
//! replays without a GPU, and a picture request cannot change the input plan.
use super::*;
pub(super) use crate::launch::frames::{Request, Selection, png_limit};
use crate::{
    Game, Run, input,
    launch::{INPUT_BYTES, Object},
};
pub(crate) struct Capture<'a> {
    budgets: &'a Budgets,
    request: Request,
    selected: Vec<Selection>,
    generation: Generation,
    frames: Vec<Recording>,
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
            request,
            selected,
            generation: Generation::default(),
            frames: Vec::with_capacity(n),
        })
    }

    pub(crate) fn start(&mut self, game: &mut Game) -> Result<()> {
        for picture in self.selected.iter().take_while(|s| s.tick == -1) {
            let frame = self
                .generation
                .draw(
                    game,
                    &[picture.slot],
                    Screen::new(self.request.size),
                    self.budgets,
                )
                .map_err(|e| e.at(-1))?;
            self.frames.push(frame);
        }
        Ok(())
    }

    pub(crate) fn next_recording_bytes(&self) -> usize {
        if self.frames.len() < self.selected.len() {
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
        while let Some(&Selection { tick, slot }) = self.selected.get(self.frames.len()) {
            if game
                .last_confirmed()
                .is_none_or(|confirmed| tick > confirmed)
            {
                break;
            }
            let screen = Screen::new(self.request.size);
            let (views, charge) = saved
                .record(game, tick, &[slot], screen, self.budgets)
                .map_err(|error| {
                    let error = error.at(tick);
                    if error.reason == "recording_memory" {
                        error.detail(
                            "Recording the next picture needs more temporary memory. Request fewer pictures, split the run, or shorten any simultaneous --audio capture."
                                .into(),
                        )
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
        if let Some(missing) = self.selected.get(self.frames.len()) {
            let i = self.frames.len();
            return Err(fault("missing_picture").at(missing.tick).detail(format!(
                "Frame {} missing at {} for {}.",
                i + 1,
                self.request.frames[i].0.at,
                self.request.view(i)
            )));
        }
        check_mesh(rom, &self.frames)?;
        let receipt = run.capture.as_mut().unwrap();
        let renderer = if self.frames.iter().any(Recording::uses_standard) {
            "standard_mesh"
        } else if self.frames.iter().any(Recording::draws_mesh) {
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
        let size = self.request.size;
        let resources = self.request.resources(0);
        let (mut scene, _) = Scene::open_target(
            &instance,
            None,
            rom,
            budgets,
            true,
            self.generation,
            Target::Capture(self.request),
        )
        .map_err(|e| failure(e, self.selected[0].tick, &resources))?;
        run.graphics = Some(scene.report.clone());
        for (index, frame) in self.frames.into_iter().enumerate() {
            let mut proof = Proof {
                check: true,
                dir,
                artifacts: &mut run.artifacts,
            };
            let result = scene.frame(&frame, size, None, &mut proof);
            let request = scene.capture.as_ref().expect("capture target");
            result.map_err(|e| failure(e, frame.tick, &request.resources(index)))?;
            receipt["effective"] = receipt["required"].clone();
            request.progress(receipt, scene.submissions as usize);
            // Keep one refusal in admission order before the next capture
            // replaces last_frame. The renderer owns the reason and charge.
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
                        first["picture"] = json!(index + 1);
                        first["domain"] = json!(domain);
                        receipt["first_shader_refusal"] = first;
                        break;
                    }
                }
            }
            if let Some(diff) = scene.report.get("first_difference") {
                let tick = diff["tick"].as_i64().unwrap() as i32;
                crate::note_difference(&mut run.first_difference, tick, || diff.clone());
            }
        }
        scene
            .report
            .as_object_mut()
            .unwrap()
            .remove("first_difference");
        run.graphics = Some(scene.finish());
        Ok(())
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
        for row in display.chunks_exact(stride as usize) {
            for pixel in row[..w as usize * 4].chunks_exact(4) {
                rgba.extend_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]]);
            }
        }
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
