//! The host owns both scratch images. An HDR image is reused sequentially
//! across views. Display needs the complete, composited Game image.
use super::*;
use ax_core::cartridge::shader::{Edit, ScreenRun, ScreenStage, ShaderFrame};
use ax_graphics::screen::Draw;

struct Image<'a> {
    view: w::TextureView,
    _memory: Reservation<'a>,
}

#[derive(Default)]
pub(super) struct Scratch<'a> {
    hdr: Option<Image<'a>>,
    display: Option<Image<'a>>,
}

impl Scratch<'_> {
    // A stage disabled on this frame must not tie up memory needed by
    // the other stage (or by the ordinary frame) on a reused target.
    pub fn retain_requested(&mut self, views: &[View]) {
        let needed = |stage| {
            views
                .iter()
                .any(|v| v.effects.screen.iter().any(|e| e.stage == stage))
        };
        if self.hdr.is_some() && !needed(ScreenStage::Hdr) {
            self.hdr = None;
        }
        if self.display.is_some() && !needed(ScreenStage::Display) {
            self.display = None;
        }
    }

    pub fn hdr(&self) -> Option<&w::TextureView> {
        self.hdr.as_ref().map(|t| &t.view)
    }
    pub fn display(&self) -> Option<&w::TextureView> {
        self.display.as_ref().map(|t| &t.view)
    }
}

struct Effect<'a> {
    stage: ScreenStage,
    view: usize,
    draw: Draw,
    _upload: [Reservation<'a>; 2],
}

#[derive(Default)]
pub(super) struct Frame<'a> {
    draws: Vec<Effect<'a>>,
    _directory: Option<Reservation<'a>>,
    submitted: usize,
    pub bind_groups: usize,
    pub uploaded: usize,
    scratch: usize,
    first_refusal: Option<Value>,
}

impl Frame<'_> {
    fn get(&self, stage: ScreenStage, view: usize) -> Option<&Draw> {
        self.draws
            .iter()
            .find(|e| e.stage == stage && e.view == view)
            .map(|e| &e.draw)
    }

    pub fn hdr(&self, index: usize) -> Option<&Draw> {
        self.get(ScreenStage::Hdr, index)
    }

    pub fn report(&self, metrics: &mut Value) {
        if self.submitted != 0 {
            let hdr = self
                .draws
                .iter()
                .filter(|e| e.stage == ScreenStage::Hdr)
                .count();
            let display = self.draws.len() - hdr;
            metrics["screen"] = json!({
                "hdr":hdr,"display":display,"passes":hdr+usize::from(display!=0),
                "fallbacks":self.submitted-self.draws.len(),"scratch_bytes":self.scratch,
                "upload_bytes":self.uploaded,"first_refusal":self.first_refusal
            });
        }
    }
}

impl<'a> Scene<'a> {
    fn screen_image(
        &self,
        size: [u32; 2],
        format: w::TextureFormat,
        pixels: usize,
        readback: bool,
    ) -> std::result::Result<Image<'a>, &'static str> {
        let memory = self
            .budgets
            .reserve(Pool::Display, pixels)
            .map_err(|_| "screen display memory")?;
        let mut usage = U::RENDER_ATTACHMENT | U::TEXTURE_BINDING;
        if readback {
            usage |= U::COPY_SRC;
        }
        let image = surface::allocate(&self.device, || texture(&self.device, size, format, usage))?;
        Ok(Image {
            view: image.create_view(&Default::default()),
            _memory: memory,
        })
    }

    fn screen_draw(
        &self,
        run: ScreenRun<'_>,
        stage: ScreenStage,
        view: usize,
        mut rect: [u32; 4],
        edits: &[Edit],
        ensure_target: impl FnOnce() -> std::result::Result<(), &'static str>,
    ) -> std::result::Result<Effect<'a>, &'static str> {
        let len = run.bytes();
        let graphics = self
            .budgets
            .reserve(Pool::PlannedGraphics, len)
            .map_err(|_| "screen graphics memory")?;
        let staging = self
            .budgets
            .reserve(Pool::Temporary, len)
            .map_err(|_| "screen staging memory")?;
        ensure_target()?;
        let device = &self.device;
        let buffer = surface::allocate(device, || {
            device.create_buffer(&w::BufferDescriptor {
                label: Some("AX screen viewport and parameters"),
                size: len as u64,
                usage: w::BufferUsages::STORAGE,
                mapped_at_creation: true,
            })
        })?;
        if stage == ScreenStage::Hdr {
            rect[..2].fill(0); // Shared scene attachments use the upper left.
        }
        let bitmap = self.bitmap.as_ref().map(|b| &b.0);
        let draw = run
            .upload(device, buffer, bitmap, stage, rect, edits)
            .ok_or("screen parameter upload")?;
        Ok(Effect {
            stage,
            view,
            draw,
            _upload: [graphics, staging],
        })
    }

    // Ordinary scene, shadows and HUD have already secured their resources.
    // Refusing an optional draw leaves its input in the ordinary path and
    // consumes no work allowance for later views.
    pub(super) fn screens(
        &self,
        scratch: &mut Scratch<'a>,
        size: [u32; 2],
        layout: Viewports,
        views: &[View],
        mut ledger: ShaderFrame,
        readback: bool,
    ) -> Frame<'a> {
        let submitted = views.iter().map(|v| v.effects.screen.len()).sum();
        let mut frame = Frame {
            submitted,
            ..Frame::default()
        };
        if submitted == 0 {
            return frame;
        }
        frame._directory = self
            .budgets
            .reserve(Pool::Temporary, submitted * size_of::<Effect>())
            .ok();
        if frame._directory.is_none() || frame.draws.try_reserve_exact(submitted).is_err() {
            *scratch = Scratch::default();
            frame.first_refusal = Some(json!({"reason":"reduce frame staging for screen effects"}));
            return frame;
        }
        for stage in [ScreenStage::Hdr, ScreenStage::Display] {
            let (target, extent, format, stride) = match stage {
                ScreenStage::Hdr => (&mut scratch.hdr, layout.extent(size), HDR, 8),
                ScreenStage::Display => (&mut scratch.display, size, self.format, 4),
            };
            let pixels = extent[0] as usize * extent[1] as usize * stride;
            // At most one allocation attempt for this stage, and only after
            // its first accepted view has secured the parameter budget.
            let mut available = stage == ScreenStage::Hdr || self.effects.display_copy.is_some();
            let mut ensure_target = || {
                if target.is_none() {
                    if !available {
                        return Err("screen target unavailable");
                    }
                    available = false;
                    *target = Some(self.screen_image(
                        extent,
                        format,
                        pixels,
                        readback && stage == ScreenStage::Hdr,
                    )?);
                }
                Ok(())
            };
            let before = frame.draws.len();
            for (index, view) in views.iter().enumerate() {
                let Some(effect) = view.effects.screen.iter().find(|e| e.stage == stage) else {
                    continue;
                };
                let Some(Some(material)) = self.effects.materials.get(effect.shader) else {
                    frame.first_refusal.get_or_insert_with(|| json!({
                        "view":index,"stage":stage,
                        "reason":"no prepared hook; check screen_shaders and the screen function"
                    }));
                    continue;
                };
                let mut next = ledger;
                let run = match next.admit_screen(material, layout.count) {
                    Ok(run) => run,
                    Err(reason) => {
                        frame.first_refusal.get_or_insert_with(|| json!({
                            "view":index,"stage":stage,"shader":material.id,"reason":reason.to_string(),"limit":reason
                        }));
                        continue;
                    }
                };
                let len = run.bytes();
                let edits = &view.effects.edits[effect.edits.clone()];
                match self.screen_draw(
                    run,
                    stage,
                    index,
                    layout.rect(size, index),
                    edits,
                    &mut ensure_target,
                ) {
                    Ok(effect) => {
                        ledger = next;
                        frame.bind_groups += effect.draw.bind_groups();
                        frame.uploaded += len;
                        frame.draws.push(effect);
                    }
                    Err(reason) => {
                        frame.first_refusal.get_or_insert_with(|| {
                            json!({
                                "view":index,"stage":stage,"shader":material.id,"reason":reason
                            })
                        });
                    }
                }
            }
            if frame.draws.len() == before {
                *target = None;
            } else {
                frame.scratch += pixels;
                // A second tone-map source or a single pass-through group.
                frame.bind_groups += usize::from(
                    stage == ScreenStage::Hdr || frame.draws.len() - before < views.len(),
                );
            }
        }
        frame
    }

    pub(super) fn display_effects(
        &self,
        encoder: &mut w::CommandEncoder,
        screens: &Frame<'_>,
        layout: Viewports,
        size: [u32; 2],
        input: &w::TextureView,
        output: &w::TextureView,
    ) {
        let copy = self
            .effects
            .display_copy
            .as_ref()
            .expect("admitted display stage");
        let mut source = None;
        let mut pass = encoder.begin_render_pass(&w::RenderPassDescriptor {
            label: Some("AX display effects"),
            color_attachments: &[Some(attachment(output, w::Color::BLACK))],
            ..Default::default()
        });
        for i in 0..layout.count {
            if let Some(draw) = screens.get(ScreenStage::Display, i) {
                draw.draw(&self.device, &mut pass, input);
            } else {
                // Keep untouched seats at exactly their original coordinates.
                let group = source.get_or_insert_with(|| copy.source(&self.device, input));
                let [x, y, w, h] = layout.rect(size, i);
                pass.set_scissor_rect(x, y, w, h);
                copy.draw(&mut pass, group, [0., 0., size[0] as f32, size[1] as f32]);
            }
        }
    }
}
