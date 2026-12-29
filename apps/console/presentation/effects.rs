//! Install immutable shader state. Draw-local values never enter the cache.
use super::*;
use ax_core::cartridge::shader::{
    CanvasRun, Domain, Edit, ShaderCache, ShaderFrame, ShaderIssue, ShaderMaterial, SurfaceCache,
};

#[derive(Default)]
pub(super) struct Installed<'a> {
    pub materials: Vec<Option<ShaderMaterial>>,
    pub display_copy: Option<Blit>,
    pub surfaces: std::cell::RefCell<SurfaceCache>,
    _directory: Option<Reservation<'a>>,
}

#[derive(Default, serde::Serialize)]
struct Preparation {
    prepared: usize,
    refused: usize,
    first_refusal: Option<Box<ShaderIssue>>,
    variants: usize,
    attempts: u64,
    prepare_us: u128,
}

impl<'a> Installed<'a> {
    pub fn open(
        art: &Artwork,
        budgets: &'a Budgets,
        device: &w::Device,
        info: &w::AdapterInfo,
        format: w::TextureFormat,
        sample_display: bool,
        report: &mut Value,
    ) -> Self {
        let count = art.shaders().count();
        if count == 0 {
            return Self::default();
        }
        let has_screen = art.shaders().any(|s| s.domain == Domain::Screen);
        let has_canvas = art.shaders().any(|s| s.domain == Domain::Canvas);
        let has_surface = art.shaders().any(|s| s.domain == Domain::Surface);
        let mut materials = Vec::new();
        let bytes = count * size_of::<Option<ShaderMaterial>>()
            + Bitmap::view_bytes(art.atlases().len())
            + usize::from(has_surface) * SurfaceCache::bytes();
        let directory = budgets.reserve(Pool::Resident, bytes);
        if directory.is_err() || materials.try_reserve_exact(count).is_err() {
            let refusal = json!({"prepared":0, "first_refusal":"reduce shader or atlas declarations to fit resident memory"});
            if has_surface {
                report["surface_shaders"] = refusal.clone();
            }
            if has_screen {
                report["screen_shaders"] = refusal.clone();
            }
            if has_canvas {
                report["canvas_shaders"] = refusal;
            }
            return Self::default();
        }
        // A Surface install creates a module, not the specialized mesh
        // pipelines. It cannot displace a working Canvas or Screen pipeline.
        let mut images = ShaderCache::new(art, budgets);
        let mut meshes = ShaderCache::new(art, budgets);
        let mut canvas = Preparation::default();
        let mut screen = Preparation::default();
        let mut surface = Preparation::default();
        for shader in art.shaders() {
            let start = Instant::now();
            let (cache, stats) = match shader.domain {
                Domain::Screen => (&mut images, &mut screen),
                Domain::Canvas => (&mut images, &mut canvas),
                Domain::Surface => (&mut meshes, &mut surface),
            };
            let before = (cache.variants(), cache.attempts());
            let material = match cache.prepare(shader.id, device, info, format) {
                Ok(result) => result,
                Err(issue) => {
                    stats.first_refusal.get_or_insert(issue);
                    stats.refused += 1;
                    None
                }
            };
            stats.prepared += usize::from(material.is_some());
            stats.variants += cache.variants() - before.0;
            stats.attempts += cache.attempts() - before.1;
            stats.prepare_us += start.elapsed().as_micros();
            materials.push(material);
        }
        if has_screen {
            report["screen_shaders"] = json!(screen);
        }
        if has_canvas {
            report["canvas_shaders"] = json!(canvas);
        }
        if has_surface {
            report["surface_shaders"] = json!(surface);
        }
        if canvas.prepared + screen.prepared + surface.prepared == 0 {
            return Self::default();
        }
        Self {
            materials,
            surfaces: Default::default(),
            display_copy: (screen.prepared != 0 && sample_display)
                .then(|| surface::allocate(device, || Blit::new(device, format, false)).ok())
                .flatten(),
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
    pub ledger: ShaderFrame,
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
        let capacity = ShaderFrame::capacity(submitted);
        let scratch = self
            .budgets
            .reserve(Pool::Temporary, capacity * size_of::<Active>())
            .map_err(|_| unsupported("frame_staging"))?;
        let mut active = Vec::new();
        active
            .try_reserve_exact(capacity)
            .map_err(|_| unsupported("frame_staging"))?;
        let mut ledger = ShaderFrame::new(size, recording.tick);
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
            ledger,
            _plan: plan,
            _bindings: charge,
        })
    }
}
