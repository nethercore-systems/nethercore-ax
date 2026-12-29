//! Admit the visible and casting sides of each mesh batch together. On
//! refusal both use their original material and keep the original order.
use super::*;
use ax_core::cartridge::shader::{ShaderFrame, SurfaceRun};
use ax_graphics::surface::{Camera, Draw as Binding, Variant};

pub(super) fn fraction([lo, hi]: [Vec2; 2]) -> u16 {
    let delta = (hi - lo).max(Vec2::ZERO) * 0.5;
    (delta.x * delta.y * 1024.).ceil().clamp(1., 1024.) as u16
}

struct Active<'a> {
    index: usize,
    binding: Binding,
    _upload: [Reservation<'a>; 2],
}

pub(super) struct Frame<'a> {
    draws: Vec<Active<'a>>,
    _directory: Option<Reservation<'a>>,
    ledger: ShaderFrame,
    per_view: u64,
    light_pixels: u64,
    attempted: usize,
    pub bind_groups: usize,
    pub uploaded: usize,
    first_refusal: Option<Value>,
}

impl<'a> Frame<'a> {
    pub fn new(budgets: &'a Budgets, views: &[View], size: [u32; 2], tick: i32) -> Self {
        let count = views
            .iter()
            .filter(|v| !v.effects.surfaces.is_empty())
            .map(|v| v.meshes.iter().filter(|d| d.shader().is_some()).count())
            .sum();
        let capacity = ShaderFrame::capacity(count);
        let mut draws = Vec::new();
        let directory = (capacity != 0)
            .then(|| {
                let charge = budgets
                    .reserve(Pool::Temporary, capacity * size_of::<Active>())
                    .ok()?;
                draws.try_reserve_exact(capacity).ok()?;
                Some(charge)
            })
            .flatten();
        Self {
            draws,
            _directory: directory,
            ledger: ShaderFrame::new(size, tick),
            per_view: (1280u64 * 720).div_ceil(views.len() as u64),
            light_pixels: 0,
            attempted: 0,
            bind_groups: 0,
            uploaded: 0,
            first_refusal: None,
        }
    }

    pub fn len(&self) -> usize {
        self.draws.len()
    }

    pub fn bindings(&self, start: usize) -> impl Iterator<Item = (usize, &Binding)> {
        self.draws[start..].iter().map(|e| (e.index, &e.binding))
    }

    pub fn prepare<'b>(
        &mut self,
        scene: &Scene<'a>,
        i: usize,
        camera: MeshView,
        (samples, casting): (u32, bool),
        groups: impl Iterator<Item = &'b [Command<'b>]>,
        view: &View,
    ) {
        let lights = (camera.lights.directional_count() + view.local_lights.len()) as u64;
        for (index, batch) in groups.enumerate() {
            let first = &batch[0];
            let Some(slot) = first.draw.shader() else {
                continue;
            };
            let source = &view.effects.surfaces[slot];
            let Some(Some(material)) = scene.effects.materials.get(source.shader) else {
                self.attempted += 1;
                self.first_refusal.get_or_insert_with(|| {
                    json!({"view":i,"slot":source.shader,
                    "reason":"no prepared hook; check surface_shaders and the surface or light function"})
                });
                continue;
            };
            let mut next = self.ledger;
            let mut color = 0;
            let mut depth = 0;
            let mut draws = 0;
            let mut light_pixels = 0;
            let flags =
                |cmd: &Command<'_>| scene.assets[cmd.draw.asset].part.mesh.material().1.flags;
            for cmd in batch {
                if cmd.camera {
                    let area = (u64::from(fraction(cmd.coverage)) * self.per_view).div_ceil(1024);
                    color += area;
                    if material.has_light() && flags(cmd) & Surface::UNLIT == 0 {
                        light_pixels += area * lights;
                    }
                    draws += 1;
                }
                if casting && cmd.caster_area != 0 && cmd.casters != 0 {
                    depth += u64::from(cmd.caster_area) * 1024;
                    draws += u64::from(cmd.casters.count_ones());
                }
            }
            if draws == 0 || (!material.has_surface() && light_pixels == 0) {
                continue;
            }
            self.attempted += 1;
            let edits = &view.effects.edits[source.edits.clone()];
            let run = match next.admit_surface(material, edits, draws, color, depth, light_pixels) {
                Ok(r) => r,
                Err(reason) => {
                    self.first_refusal.get_or_insert_with(|| {
                        json!({"view":i,"shader":material.id,
                        "limit":reason,"lights":lights,"light_pixels":light_pixels,"reason":reason.to_string()})
                    });
                    continue;
                }
            };
            let renderer = &scene.assets[first.draw.asset].part.renderer;
            let variants = [
                (color > 0).then(|| Variant::new(renderer, first.order, Some(samples))),
                (depth > 0).then(|| Variant::new(renderer, first.order, None)),
            ];
            let camera = Camera {
                clip: camera.clip,
                eye: camera.eye,
                blended: first.order.blended,
            };
            if let Err(reason) = self.upload(scene, run, index, camera, variants) {
                self.first_refusal
                    .get_or_insert_with(|| json!({"view":i,"shader":material.id,"reason":reason}));
                continue;
            }
            self.ledger = next;
            self.light_pixels += light_pixels;
        }
    }

    fn upload(
        &mut self,
        scene: &Scene<'a>,
        run: SurfaceRun<'_>,
        index: usize,
        camera: Camera,
        variants: [Option<Variant>; 2],
    ) -> std::result::Result<(), &'static str> {
        if self.draws.len() == self.draws.capacity() {
            return Err("reduce frame staging for surface shaders");
        }
        let bytes = run.bytes();
        let graphics = scene
            .budgets
            .reserve(Pool::PlannedGraphics, bytes)
            .map_err(|_| "surface graphics memory")?;
        let staging = scene
            .budgets
            .reserve(Pool::Temporary, bytes)
            .map_err(|_| "surface staging memory")?;
        let device = &scene.device;
        let buffer = surface::allocate(device, || {
            device.create_buffer(&w::BufferDescriptor {
                label: Some("AX Surface camera and parameters"),
                size: bytes as u64,
                usage: w::BufferUsages::UNIFORM,
                mapped_at_creation: true,
            })
        })?;
        let bitmap = scene.bitmap.as_ref().map(|b| &b.0);
        let binding = run.upload(
            &mut scene.effects.surfaces.borrow_mut(),
            device,
            buffer,
            bitmap,
            camera,
            variants,
        )?;
        self.uploaded += bytes;
        self.bind_groups += binding.bind_groups();
        self.draws.push(Active {
            index,
            binding,
            _upload: [graphics, staging],
        });
        Ok(())
    }

    pub fn report(&self, metrics: &mut Value, effects: &effects::Installed<'_>) {
        if self.attempted == 0 {
            return;
        }
        let (variants, attempts) = effects.surfaces.borrow().counts();
        let [draws, coverage, operations, samples] = self.ledger.surface_work();
        metrics["surface"] = json!({
            "batches":self.draws.len(),"fallbacks":self.attempted-self.draws.len(),
            "variants":variants,"attempts":attempts,"upload_bytes":self.uploaded,
            "draws":draws,"coverage":coverage,"light_pixels":self.light_pixels,
            "operations":operations,"samples":samples,
            "first_refusal":self.first_refusal
        });
    }
}
