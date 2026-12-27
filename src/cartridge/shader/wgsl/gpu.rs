//! Host-only specialization. A cache belongs to one installation. No module,
//! pipeline or driver identity is part of the cartridge.
use super::{Result, Source, bounded, n};
use crate::cartridge::{Rom, budget::OwnedReservation};
use ax_graphics::canvas::{Atlas, Bitmap};
use serde::Serialize;
use sha2::{Digest, Sha256};
use wgpu as w;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Graphics {
    pub layout: &'static str,
    pub format: String,
    pub backend: String,
    pub adapter: String,
    pub driver: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CacheStatus {
    Miss,
    Hit,
    Replaced,
}

#[derive(Default)]
pub struct CanvasCache(Option<Pipeline>);

struct Pipeline {
    device: w::Device,
    key: [u8; 32],
    format: w::TextureFormat,
    pipeline: w::RenderPipeline,
}

pub struct CanvasMaterial {
    pub status: CacheStatus,
    pipeline: w::RenderPipeline,
    _charge: OwnedReservation,
    words: Vec<u32>,
    bindings: Vec<(u32, u32)>,
}

impl CanvasMaterial {
    /// The initial recording is -1. The first completed tick is 0.
    pub fn words_at(&mut self, tick: i32) -> &[u32] {
        let seconds = tick.saturating_add(1).max(0) as f32 / f32::from(crate::scheduler::TICK_HZ);
        self.words[0] = seconds.to_bits();
        &self.words
    }

    pub fn upload<'a, E>(
        &self,
        device: &w::Device,
        atlases: impl IntoIterator<Item = Atlas<'a>, IntoIter: ExactSizeIterator>,
        write: impl FnMut(&w::Texture, &[u8]) -> std::result::Result<(), E>,
    ) -> std::result::Result<Bitmap, E> {
        Bitmap::with_pipeline(
            device,
            self.pipeline.clone(),
            &self.bindings,
            atlases,
            write,
        )
    }
}

impl CanvasCache {
    pub fn prepare(
        &mut self,
        rom: &Rom<'_>,
        id: &str,
        device: &w::Device,
        adapter: &w::AdapterInfo,
        format: w::TextureFormat,
    ) -> Result<Option<CanvasMaterial>> {
        let Some(shader) = rom.shaders().find(|s| s.id == id) else {
            return Ok(None);
        };
        // A hit skips backend compilation only. Recheck the current source,
        // regenerate bindings and never cache the previous material's values.
        let Some(mut source) = Source::new(shader, rom.shader_manifest(), rom.budgets)?.check()?
        else {
            return Ok(None);
        };
        let key: [u8; 32] = Sha256::new()
            .chain_update(shader.version.to_le_bytes())
            .chain_update(source.text.as_bytes())
            .finalize()
            .into();
        // Device identity scopes both backend and compiler to this process.
        // Bitmap fixes the layout, stage names, options and blend state.
        let hit = self
            .0
            .as_ref()
            .is_some_and(|p| p.device == *device && p.key == key && p.format == format);
        let status = if hit {
            CacheStatus::Hit
        } else {
            let pipeline = source.compile(device, adapter, format)?;
            let old = self.0.replace(Pipeline {
                device: device.clone(),
                key,
                format,
                pipeline,
            });
            if old.is_some() {
                CacheStatus::Replaced
            } else {
                CacheStatus::Miss
            }
        };
        source.charge.shrink_to(source.material_bytes());
        Ok(Some(CanvasMaterial {
            status,
            _charge: source.charge,
            pipeline: self.0.as_ref().unwrap().pipeline.clone(),
            words: source.words,
            bindings: source.bindings,
        }))
    }
}

// Always pop every scope before returning. A failure leaves the previous
// pipeline installed and never reaches the command encoder.
fn scoped<T>(device: &w::Device, make: impl FnOnce() -> T) -> (T, Option<w::Error>) {
    let memory = device.push_error_scope(w::ErrorFilter::OutOfMemory);
    let internal = device.push_error_scope(w::ErrorFilter::Internal);
    let validation = device.push_error_scope(w::ErrorFilter::Validation);
    let value = make();
    let error = pollster::block_on(validation.pop())
        .or(pollster::block_on(internal.pop()))
        .or(pollster::block_on(memory.pop()));
    (value, error)
}

impl Source<'_> {
    fn compile(
        &self,
        device: &w::Device,
        adapter: &w::AdapterInfo,
        format: w::TextureFormat,
    ) -> Result<w::RenderPipeline> {
        let fail = |phase, error: w::Error, at: Option<u32>| {
            let phase = if matches!(error, w::Error::Validation { .. }) {
                phase
            } else {
                "backend"
            };
            let offset = at.unwrap_or_else(|| {
                self.text
                    .rfind("@fragment fn fragment")
                    .unwrap_or(self.start + self.shader.source.len() + 1) as u32
            });
            let mut issue = self.issue(
                phase,
                n::Span::new(offset, offset),
                "vertex / fragment",
                &error.to_string(),
            );
            issue.stage = if phase == "module" {
                "module"
            } else {
                "vertex + fragment"
            };
            issue.graphics = Some(Graphics {
                layout: "Bitmap instance + atlas + lookup + declared textures",
                format: format!("{format:?}"),
                backend: format!("{:?}", adapter.backend),
                adapter: bounded(&adapter.name, 96),
                driver: bounded(&format!("{} {}", adapter.driver, adapter.driver_info), 140),
            });
            issue
        };
        let (module, error) = scoped(device, || {
            device.create_shader_module(w::ShaderModuleDescriptor {
                label: Some("AX Canvas hooks"),
                source: w::ShaderSource::Wgsl(self.text.as_str().into()),
            })
        });
        if let Some(error) = error {
            let info = pollster::block_on(module.get_compilation_info());
            let at = info
                .messages
                .iter()
                .find_map(|m| m.location.as_ref().map(|p| p.offset));
            return Err(fail("module", error, at));
        }
        let (pipeline, error) = scoped(device, || Bitmap::pipeline(device, format, &module));
        match error {
            Some(error) => Err(fail("pipeline", error, None)),
            None => Ok(pipeline),
        }
    }
}
