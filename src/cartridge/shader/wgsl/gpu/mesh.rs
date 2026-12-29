//! A model's vertex layout, pass and sample count are known only at use.
//! Cache positive and negative specializations for this installation alone.
use super::{
    ATTEMPTS, Bitmap, Edit, Prepared, ShaderFrame, ShaderLimit, ShaderMaterial, scoped, w,
};
use ax_graphics::surface::{Camera, Draw, Variant};

struct Entry {
    module: w::ShaderModule,
    key: Variant,
    result: Result<w::RenderPipeline, &'static str>,
}

#[derive(Default)]
pub struct SurfaceCache {
    entries: Vec<Entry>,
}

impl SurfaceCache {
    pub fn bytes() -> usize {
        ATTEMPTS as usize * size_of::<Entry>()
    }

    pub fn counts(&self) -> (usize, usize) {
        (
            self.entries.iter().filter(|e| e.result.is_ok()).count(),
            self.entries.len(),
        )
    }

    fn pipeline(
        &mut self,
        device: &w::Device,
        module: &w::ShaderModule,
        key: Variant,
    ) -> Result<w::RenderPipeline, &'static str> {
        if let Some(entry) = self
            .entries
            .iter()
            .find(|e| e.key == key && e.module == *module)
        {
            return entry.result.clone();
        }
        // Five styles × (MSAA color, single-sample color, caster) fit in
        // the same sixteen-attempt allowance, including any failed keys.
        if self.entries.len() >= ATTEMPTS as usize {
            return Err(
                "reduce distinct Surface pipelines (layouts, blend, glass, shadows or MSAA) and reload",
            );
        }
        if self.entries.is_empty() {
            self.entries
                .try_reserve_exact(ATTEMPTS as usize)
                .map_err(|_| "Surface cache memory")?;
        }
        let (pipeline, error) = scoped(device, || key.compile(device, module));
        let result = match error {
            None => Ok(pipeline),
            Some(w::Error::Validation { .. }) => {
                Err("Surface pipeline validation failed for this mesh layout")
            }
            Some(w::Error::OutOfMemory { .. }) => Err("Surface pipeline device memory exhausted"),
            Some(_) => Err("Surface pipeline backend failure"),
        };
        self.entries.push(Entry {
            module: module.clone(),
            key,
            result: result.clone(),
        });
        result
    }
}

pub struct SurfaceRun<'a> {
    material: &'a ShaderMaterial,
    edits: &'a [Edit],
    seconds: u32,
}

impl ShaderMaterial {
    pub fn has_surface(&self) -> bool {
        self.stages.fragment.ops != 0
    }

    pub fn has_light(&self) -> bool {
        self.stages.light.ops != 0
    }
}

impl ShaderFrame {
    pub fn admit_surface<'a>(
        &mut self,
        material: &'a ShaderMaterial,
        edits: &'a [Edit],
        draws: u64,
        camera: u64,
        casters: u64,
        light_pixels: u64,
    ) -> Result<SurfaceRun<'a>, ShaderLimit> {
        self.cost
            .surface(material.stages, draws, camera, casters, light_pixels)?;
        Ok(SurfaceRun {
            material,
            edits,
            seconds: self.seconds,
        })
    }

    pub fn surface_work(&self) -> [u64; 4] {
        [
            self.cost.draws,
            self.cost.coverage,
            self.cost.work.ops,
            self.cost.work.samples,
        ]
    }
}

impl SurfaceRun<'_> {
    pub fn bytes(&self) -> usize {
        Draw::bytes(self.material.word_count())
    }

    pub fn upload(
        self,
        cache: &mut SurfaceCache,
        device: &w::Device,
        buffer: w::Buffer,
        bitmap: Option<&Bitmap>,
        camera: Camera,
        variants: [Option<Variant>; 2],
    ) -> Result<Draw, &'static str> {
        let Prepared::Surface {
            module,
            depth_textures,
        } = &self.material.pipeline
        else {
            return Err("expected Surface module");
        };
        let [color, depth] = variants;
        let mut prepare = |key| cache.pipeline(device, module, key);
        // Never run a cutout only in color, or leave it active only in depth.
        let pipelines = [
            color.map(&mut prepare).transpose()?,
            depth.map(prepare).transpose()?,
        ];
        self.material
            .with_parameters(self.seconds, self.edits, |words, textures| {
                let (draw, error) = scoped(device, || {
                    Draw::upload(
                        device,
                        buffer,
                        bitmap,
                        camera,
                        pipelines,
                        words,
                        [textures, &textures[..*depth_textures]],
                    )
                });
                if error.is_some() {
                    return Err("Surface binding creation failed");
                }
                draw.ok_or("Surface parameter upload failed")
            })
    }
}
