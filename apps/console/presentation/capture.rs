//! Optional `run` sink. Keep the recording identity CPU-only: the same .axr
//! replays without a GPU, and a picture request cannot change the input plan.
use super::*;
pub(super) use crate::launch::frames::{Request, png_limit};
use crate::{
    Game, Run, input,
    launch::{INPUT_BYTES, Object},
};
pub(crate) struct Capture<'a> {
    budgets: &'a Budgets,
    request: Request,
    ticks: Vec<i32>,
    slot: Option<u8>,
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
        let (slot, selected) = request
            .selection(ticks, slots)
            .map_err(|detail| invalid().detail(detail))?;
        let (staging, png, output) = request.capture_bytes();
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
        // Separate VM image budget (not cartridge pools): rollback history stays
        // live alongside selected images, one draw/observe scratch and the VM.
        let pending = selected.iter().filter(|&&t| t >= 0).count();
        let scratch = Game::HEAP_BYTES;
        // Six bounded triples of host-generated names, camera, canvas, hashes
        // and sizes. Leave 32 KiB for CPU identity, result and graphics metrics.
        // The receipt embeds the parsed request. Only its hash depends on source formatting.
        let compact = serde_json::to_vec(&request).map_err(|_| invalid())?;
        let receipt_bound = (32 << 10) + compact.len() + n * 3072;
        if receipt_bound > files::REPORT_LIMIT {
            return Err(invalid());
        }
        run.limits["frames"] = json!({"pictures":Game::MAX_PICTURES,"request_bytes":INPUT_BYTES,
            "report_bound":receipt_bound,"pending_bytes":pending*scratch,
            "restore_bytes":scratch,"padded_bytes_each":staging,"png_bytes_each":png,"output_bound":output});
        run.capture = Some(json!({"request":request,"sha256":files::hash(&bytes),
            "required":request.required(),"effective":[],"completed":0}));
        Ok(Self {
            budgets,
            request,
            ticks: selected,
            slot,
            generation: Generation::default(),
            frames: Vec::with_capacity(n),
        })
    }

    pub(crate) fn pending_bytes(&self) -> usize {
        (self.len() - usize::from(self.ticks[0] == -1)) * Game::HEAP_BYTES
    }

    fn len(&self) -> usize {
        self.ticks.len()
    }

    pub(crate) fn start(&mut self, game: &mut Game) -> Result<()> {
        if self.ticks[0] == -1 {
            let frame = self
                .generation
                .draw(
                    game,
                    &[self.slot],
                    Screen::new(self.request.size),
                    self.budgets,
                )
                .map_err(|e| e.at(-1))?;
            self.frames.push(frame);
        }
        game.request_pictures(&self.ticks[self.frames.len()..])?;
        Ok(())
    }

    pub(crate) fn drain(&mut self, game: &mut Game) -> Result<()> {
        while let Some(&tick) = self.ticks.get(self.frames.len()) {
            if game
                .last_confirmed()
                .is_none_or(|confirmed| tick > confirmed)
            {
                break;
            }
            let mut charge = crate::reserve_views(self.budgets, 1).map_err(|e| e.at(tick))?;
            let (actual, view) = game
                .confirmed_picture(self.slot, Screen::new(self.request.size))
                .map_err(|e| Failure::from(e).at(tick))?
                .ok_or_else(|| fault("missing_picture").at(tick))?;
            if actual != tick {
                return Err(fault("picture_order").at(tick));
            }
            let mut frame = self.generation.record(tick, vec![view]);
            charge.shrink_to(frame.retained_bytes());
            frame.charge = Some(charge);
            self.frames.push(frame);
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
        if self.frames.len() != self.len() {
            return Err(fault("missing_picture"));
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
        let resources = self.request.resources();
        let (mut scene, _) = Scene::open_target(
            &instance,
            None,
            rom,
            budgets,
            true,
            self.generation,
            Target::Capture(self.request),
        )
        .map_err(|e| failure(e, self.ticks[0], &resources))?;
        run.graphics = Some(scene.report.clone());
        for frame in self.frames {
            let mut proof = Proof {
                check: true,
                dir,
                artifacts: &mut run.artifacts,
            };
            scene
                .frame(&frame, size, None, &mut proof)
                .map_err(|e| failure(e, frame.tick, &resources))?;
            receipt["effective"] = receipt["required"].clone();
            receipt["completed"] = json!(scene.submissions);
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
    if error.reason == "gpu_wait"
        && let Some(detail) = &mut error.detail
    {
        detail.push(' ');
        detail.push_str(resources);
    }
    error.detail.get_or_insert_with(|| resources.to_owned());
    error.at(tick)
}

fn encode(size: [u32; 2], pixels: &[u8]) -> Result<Vec<u8>> {
    use oxiarc_png::{ColorType, Compression, Encoder, SrgbRenderingIntent};
    let mut bytes = vec![0; png_limit(size)];
    let mut out = &mut bytes[..];
    let mut encoder = Encoder::new(&mut out, size[0], size[1]);
    encoder.set_color(ColorType::Rgba);
    encoder.set_source_srgb(SrgbRenderingIntent::Perceptual);
    encoder.set_compression(Compression::NoCompression);
    let failed = |_| fault("png_encode");
    let mut writer = encoder.write_header().map_err(failed)?;
    writer.write_image_data(pixels).map_err(failed)?;
    writer.finish().map_err(failed)?;
    let left = out.len();
    bytes.truncate(bytes.len() - left);
    Ok(bytes)
}

impl Request {
    pub(super) fn resources(&self) -> String {
        format!(
            "{}: display{}{}",
            self.view,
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
        let Object(picture) = &self.frames[number as usize - 1];
        let [w, h] = self.size;
        let view = &frame.views[0];
        let mut save = |role: &str, ext: &str, bytes: &[u8], mut item: Value| -> Result<()> {
            let name = format!("frame-{number}.{ext}");
            files::publish_bytes(proof.dir, &name, bytes)
                .map_err(|_| fault("frame_write").detail(role.into()))?;
            item["role"] = json!(role);
            item["path"] = json!(name);
            item["tick"] = json!(frame.tick);
            item["at"] = json!(picture.at);
            item["view"] = json!(self.view);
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
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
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
            && let Some(diff) = self.difference(number as usize - 1, frame.tick, &rgba)
        {
            report["first_difference"] = diff;
        }
        Ok(())
    }
}
