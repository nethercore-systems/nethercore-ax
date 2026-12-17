//! Optional `run` sink. Keep the recording identity CPU-only: the same .axr
//! replays without a GPU, and a picture request cannot change the input plan.
use super::*;
use crate::{Game, Run, input, launch::Object, replay};
use serde::{Deserialize, Serialize};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Picture {
    at: String,
    #[serde(default)]
    pixels: Vec<(u32, u32, [u8; 4], u8)>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Request {
    version: u8,
    profile: String,
    view: String,
    pub(super) size: [u32; 2],
    frames: Vec<Object<Picture>>,
    pub(super) texture: Option<String>,
    pub(super) buffer: Option<(String, u64, u64)>,
}

pub(crate) struct Capture {
    request: Request,
    ticks: Vec<i32>,
    slot: Option<u8>,
    generation: Generation,
    frames: Vec<Recording>,
}

fn invalid() -> Failure {
    Failure::input("invalid_capture", "frames")
}

impl Capture {
    pub(crate) fn read(
        file: &str,
        ticks: u16,
        slots: usize,
        rom: &Rom<'_>,
        run: &mut Run<'_>,
    ) -> Result<Self> {
        let bytes = files::bytes(file, "frames", 4096)?;
        let request: Request = input::parse(&bytes, "frames")?;
        let [w, h] = request.size;
        let n = request.frames.len();
        let slot = match request.view.as_str() {
            "spectator" => None,
            s => Some(
                s.strip_prefix("slot:")
                    .and_then(|s| s.parse::<u8>().ok())
                    .filter(|&i| (1..=slots).contains(&usize::from(i)) && s == format!("slot:{i}"))
                    .ok_or_else(invalid)?,
            ),
        };
        if request.version != 1
            || !matches!(request.profile.as_str(), "software-vulkan" | "vulkan")
            || !(1..=Game::MAX_PICTURES).contains(&n)
            || w.min(h) == 0
            || w.max(h) > 4096
            || request.texture.as_deref().is_some_and(|s| s != "scene")
        {
            return Err(invalid());
        }
        let mut selected = Vec::with_capacity(n);
        for Object(picture) in &request.frames {
            let tick = replay::boundary(&picture.at, ticks).ok_or_else(invalid)?;
            if tick >= 0 && picture.at != format!("confirmed:{tick}")
                || selected.last().is_some_and(|&t| t >= tick)
                || picture.pixels.len() > 32
                || picture.pixels.iter().any(|&(x, y, _, _)| x >= w || y >= h)
            {
                return Err(invalid());
            }
            selected.push(tick);
        }
        // Dimensions <= 4096 and <= 6 pictures: arithmetic below fits even on 32-bit hosts.
        let mut staging = (w * 4).next_multiple_of(w::COPY_BYTES_PER_ROW_ALIGNMENT) * h;
        if request.texture.is_some() {
            staging += (w * 8).next_multiple_of(w::COPY_BYTES_PER_ROW_ALIGNMENT) * h;
        }
        if let Some((name, offset, len)) = &request.buffer {
            let limit = rom.mesh().ok_or_else(invalid)?.indices().len() as u64 * 4;
            if name != "indices"
                || !(1..=65536).contains(len)
                || offset % 4 != 0
                || len % 4 != 0
                || offset.checked_add(*len).is_none_or(|end| end > limit)
            {
                return Err(invalid());
            }
            staging += *len as u32;
        }
        // Separate VM image budget (not cartridge pools): rollback history stays
        // live alongside selected images, one draw/observe scratch and the VM.
        let pending = selected.iter().filter(|&&t| t >= 0).count();
        let scratch = Game::HEAP_BYTES;
        let png = png_limit(request.size);
        let output = n * (staging as usize + png);
        if staging as usize + png + (4 * w * h) as usize > 24 << 20 || output > 48 << 20 {
            return Err(invalid());
        }
        // Six bounded triples of host-generated names, camera, canvas, hashes
        // and sizes. Leave 32 KiB for CPU identity, result and graphics metrics.
        let receipt_bound = (32 << 10) + bytes.len() + n * 3072;
        if receipt_bound > files::REPORT_LIMIT {
            return Err(invalid());
        }
        run.limits["frames"] = json!({"pictures":Game::MAX_PICTURES,"request_bytes":4096,
            "report_bound":receipt_bound,"pending_bytes":pending*scratch,
            "restore_bytes":scratch,"padded_bytes_each":staging,"png_bytes_each":png,"output_bound":output});
        let mut required = vec![request.profile.as_str(), "rgba8-srgb"];
        if request.texture.is_some() {
            required.push("scene");
        }
        if request.buffer.is_some() {
            required.push("indices");
        }
        run.capture = Some(json!({"request":request,"sha256":files::hash(&bytes),
            "required":required,"effective":[],"completed":0}));
        Ok(Self {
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

    pub(crate) fn len(&self) -> usize {
        self.ticks.len()
    }

    pub(crate) fn start(&mut self, game: &mut Game) -> Result<()> {
        if self.ticks[0] == -1 {
            let views = game
                .draw(&[self.slot])
                .map_err(|e| Failure::from(e).at(-1))?;
            self.frames.push(self.generation.record(-1, views));
        }
        game.request_pictures(&self.ticks[self.frames.len()..])?;
        Ok(())
    }

    pub(crate) fn drain(&mut self, game: &mut Game) -> Result<()> {
        while let Some(&tick) = self.ticks.get(self.frames.len()) {
            let Some((actual, view)) = game
                .confirmed_picture(self.slot)
                .map_err(|e| Failure::from(e).at(tick))?
            else {
                break;
            };
            if actual != tick {
                return Err(fault("picture_order").at(tick));
            }
            self.frames.push(self.generation.record(tick, vec![view]));
        }
        Ok(())
    }

    pub(crate) fn show(
        self,
        rom: &Rom<'_>,
        budgets: &Budgets,
        dir: &Path,
        run: &mut Run<'_>,
    ) -> Result<()> {
        if self.frames.len() != self.len() {
            return Err(fault("missing_picture"));
        }
        if rom.mesh().is_none()
            && let Some(f) = self.frames.iter().find(|f| f.draws_mesh())
        {
            return Err(Failure::rom("missing_mesh", "mesh")
                .phase("presentation")
                .at(f.tick));
        }
        let receipt = run.capture.as_mut().unwrap();
        let renderer = if self.frames.iter().any(|f| f.standard_draws() > 0) {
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
            Some(self.request),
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
                run.first_difference.get_or_insert_with(|| diff.clone());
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
    error.detail.get_or_insert_with(|| resources.to_owned());
    error.at(tick)
}

pub(super) fn png_limit([w, h]: [u32; 2]) -> usize {
    (w * 4 + 1) as usize * h as usize + 65536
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

    pub(super) fn software(&self) -> bool {
        self.profile == "software-vulkan"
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
            "camera":view.camera.unwrap_or(DEFAULT_CAMERA),"coverage":[0,0,w,h],
            "canvas":{"logical":view.canvas,"origin":origin,"step":step,"denominator":denominator}}),
        )?;
        for &(x, y, expected, tolerance) in &picture.pixels {
            let i = ((y * w + x) * 4) as usize;
            let actual = &rgba[i..i + 4];
            let delta = std::array::from_fn::<_, 4, _>(|i| actual[i].abs_diff(expected[i]));
            if (delta[3] != 0 || delta[..3].iter().any(|&d| d > tolerance))
                && report.get("first_difference").is_none()
            {
                report["first_difference"] = json!({"tick":frame.tick,"at":picture.at,"view":self.view,
                    "xy":[x,y],"expected":expected,"actual":actual,"delta":delta,"tolerance":tolerance});
            }
        }
        Ok(())
    }
}
