//! Install only immutable Canvas state. Each frame selects runs from the
//! original ordered HUD, with one workload ledger across all views.
use super::*;
use ax_core::cartridge::shader::{CanvasCache, CanvasFrame, CanvasMaterial, CanvasRun, Edit};

#[derive(Default)]
pub(super) struct Installed<'a> {
    materials: Vec<Option<CanvasMaterial>>,
    _directory: Option<Reservation<'a>>,
}

impl<'a> Installed<'a> {
    pub fn open(
        art: &Artwork,
        budgets: &'a Budgets,
        device: &w::Device,
        info: &w::AdapterInfo,
        format: w::TextureFormat,
        report: &mut Value,
    ) -> Self {
        let count = art.shaders().count();
        if count == 0 {
            return Self::default();
        }
        let start = Instant::now();
        let mut materials = Vec::new();
        let bytes =
            count * size_of::<Option<CanvasMaterial>>() + Bitmap::view_bytes(art.atlases().len());
        let directory = budgets.reserve(Pool::Resident, bytes);
        if directory.is_err() || materials.try_reserve_exact(count).is_err() {
            report["canvas_shaders"] = json!({"prepared":0, "first_refusal":"reduce shader or atlas declarations to fit resident memory"});
            return Self::default();
        }
        let mut cache = CanvasCache::new(art, budgets);
        let mut prepared = 0;
        let mut refused = 0;
        let mut first = None;
        for shader in art.shaders() {
            let material = match cache.prepare(shader.id, device, info, format) {
                Ok(result) => result,
                Err(issue) => {
                    first.get_or_insert(issue);
                    refused += 1;
                    None
                }
            };
            prepared += usize::from(material.is_some());
            materials.push(material);
        }
        report["canvas_shaders"] = json!({
            "prepared":prepared,"refused":refused,"first_refusal":first,
            "variants":cache.variants(),"attempts":cache.attempts(),"prepare_us":start.elapsed().as_micros()
        });
        if prepared == 0 {
            return Self::default();
        }
        Self {
            materials,
            _directory: directory.ok(),
        }
    }

    pub fn active(&self) -> bool {
        !self.materials.is_empty()
    }
}

// At most two transforms per view, shared by planning and emission.
struct Layer<'a> {
    canvas: Canvas,
    draws: &'a [canvas::Quad],
    runs: &'a [ax_core::game::ShaderRun],
    edits: &'a [Edit],
    start: usize,
}

struct Active<'a> {
    layer: usize,
    quads: std::ops::Range<usize>,
    edits: &'a [Edit],
    run: CanvasRun<'a>,
}

#[derive(serde::Serialize)]
pub(super) struct Metrics {
    runs: usize,
    quads: usize,
    pixels: u64,
    fallback_quads: usize,
    first_refusal: Option<Value>,
}

pub(super) struct Hud<'a> {
    pub frame: canvas::Frame,
    pub effects: Option<Metrics>,
    pub _plan: [Reservation<'a>; 2],
    pub _bindings: Option<Reservation<'a>>,
}

impl<'a> Scene<'a> {
    pub(super) fn hud(
        &self,
        recording: &Recording,
        display: [u32; 2],
        size: [u32; 2],
        layout: Viewports,
        quads: usize,
    ) -> Result<Hud<'a>> {
        let views = &recording.views;
        // A draw call cannot span ax.canvas. Split both streams at the same
        // boundary, preserving the original view transforms and pixel clips.
        let mut layers = [const { None }; MAX_SLOTS * 2];
        for (i, view) in views.iter().enumerate() {
            let rect = layout.rect(display, i);
            let target = layout.rect(size, i);
            let available = if view.uniform_canvas {
                layout.minimum(display)
            } else {
                [rect[2], rect[3]]
            };
            let cut = view.canvas_start as usize;
            let (pixels, fitted) = view.hud.split_at(cut);
            let runs = &view.effects.runs;
            let (before, after) = runs.split_at(runs.partition_point(|run| run.quads.start < cut));
            for (n, logical, draws, runs, start) in [
                (0, None, pixels, before, 0),
                (1, view.canvas, fitted, after, cut),
            ] {
                if draws.is_empty() {
                    continue;
                }
                let canvas = match logical {
                    Some(size) => Canvas::fit_within(rect, size, self.scale, available),
                    None => Canvas::new(rect, None),
                };
                layers[2 * i + n] = Some(Layer {
                    canvas: canvas.on_target(rect, target),
                    draws,
                    runs,
                    edits: &view.effects.edits,
                    start,
                });
            }
        }
        let layers = || layers.iter().flatten().enumerate();
        let submitted: usize = views.iter().map(|v| v.effects.runs.len()).sum();
        let capacity = CanvasFrame::capacity(submitted);
        let scratch = self
            .budgets
            .reserve(Pool::Temporary, capacity * size_of::<Active>())
            .map_err(|_| unsupported("frame_staging"))?;
        let mut active = Vec::new();
        active
            .try_reserve_exact(capacity)
            .map_err(|_| unsupported("frame_staging"))?;
        let mut ledger = CanvasFrame::new(size, recording.tick);
        let mut texels = 0;
        let mut textures = 0;
        let mut fallback = 0;
        let mut custom = 0;
        let mut first = None;
        for (layer, source) in layers() {
            texels += source.canvas.texels(source.draws);
            for r in source.runs {
                let range = r.quads.start - source.start..r.quads.end - source.start;
                let Some(Some(m)) = self.effects.materials.get(r.shader) else {
                    fallback += range.len();
                    continue;
                };
                match ledger.admit(m, &source.canvas, &source.draws[range.clone()]) {
                    Ok(run) => {
                        custom += range.len();
                        texels += run.texels();
                        textures += run.textures();
                        active.push(Active {
                            layer,
                            quads: range,
                            edits: &source.edits[r.edits.clone()],
                            run,
                        });
                    }
                    Err(reason) => {
                        fallback += range.len();
                        first.get_or_insert_with(
                            || json!({"shader":m.id,"reason":reason.to_string(),"limit":reason}),
                        );
                    }
                }
            }
        }
        let bindings = canvas::Frame::effect_bytes(active.len(), textures);
        let charge = if bindings != 0 {
            Some(
                self.budgets
                    .reserve(Pool::Temporary, bindings)
                    .map_err(|_| unsupported("frame_staging"))?,
            )
        } else {
            None
        };
        let (mut frame, plan) =
            surface::hud_frame(&self.device, self.budgets, quads, texels).map_err(unsupported)?;
        frame
            .reserve_effects(active.len(), textures)
            .ok_or_else(|| unsupported("frame_staging"))?;
        let mut active = active.into_iter().peekable();
        let mut pixels = 0;
        for (layer, &Layer { canvas, draws, .. }) in layers() {
            let mut at = 0;
            while let Some(a) = active.next_if(|a| a.layer == layer) {
                if at < a.quads.start {
                    frame.view_with_atlases(size, canvas, &draws[at..a.quads.start], &self.atlases);
                }
                pixels += a.run.record(&mut frame, &self.atlases, a.edits);
                at = a.quads.end;
            }
            if at < draws.len() {
                frame.view_with_atlases(size, canvas, &draws[at..], &self.atlases);
            }
        }
        drop((active, scratch));
        let effects = (submitted != 0).then_some(Metrics {
            runs: submitted,
            quads: custom,
            pixels,
            fallback_quads: fallback,
            first_refusal: first,
        });
        Ok(Hud {
            frame,
            effects,
            _plan: plan,
            _bindings: charge,
        })
    }
}
