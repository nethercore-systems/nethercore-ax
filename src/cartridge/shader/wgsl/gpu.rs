//! Host-only specialization. A cache belongs to one installation. No module,
//! pipeline or driver identity is part of the cartridge.
use super::{
    Result, Source, bounded,
    cost::{self, FrameCost, ShaderLimit, Stages},
    n,
};
use crate::cartridge::{Rom, budget::OwnedReservation};
use ax_graphics::canvas::{AtlasInfo, Bitmap, Canvas, Frame, Quad};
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

const VARIANTS: usize = 8;
const ATTEMPTS: u64 = 16;

/// Install once per cartridge. A borrow of the installed ROM keeps both
/// material lookup and cache reuse within this installation.
pub struct CanvasCache<'a> {
    rom: &'a Rom<'a>,
    entries: [Option<Pipeline>; VARIANTS],
    attempts: u64,
}

struct Pipeline {
    device: w::Device,
    key: [u8; 32],
    format: w::TextureFormat,
    pipeline: w::RenderPipeline,
}

pub struct CanvasMaterial<'a> {
    pub status: CacheStatus,
    rom: &'a Rom<'a>,
    stages: Stages,
    pipeline: w::RenderPipeline,
    _charge: OwnedReservation,
    words: Box<[u32]>,
    bindings: Box<[(u32, u32)]>,
}

impl CanvasMaterial<'_> {
    pub fn word_count(&self) -> usize {
        self.words.len()
    }

    pub fn upload<E>(
        &self,
        device: &w::Device,
        write: impl FnMut(&w::Texture, &[u8]) -> std::result::Result<(), E>,
    ) -> std::result::Result<Bitmap, E> {
        Bitmap::with_pipeline(
            device,
            self.pipeline.clone(),
            &self.bindings,
            self.rom.atlases(),
            write,
        )
    }
}

/// Share one ledger across all views, pipelines and runs of a frame.
pub struct CanvasFrame {
    size: [u32; 2],
    seconds: u32,
    cost: FrameCost,
}

impl CanvasFrame {
    pub fn new(size: [u32; 2], tick: i32) -> Self {
        let seconds = tick.saturating_add(1).max(0) as f32 / f32::from(crate::scheduler::TICK_HZ);
        Self {
            size,
            seconds: seconds.to_bits(),
            cost: FrameCost::default(),
        }
    }

    /// On refusal no material or geometry is appended. The caller can
    /// record the original quads with the ordinary Bitmap instead.
    pub fn record(
        &mut self,
        material: &mut CanvasMaterial<'_>,
        frame: &mut Frame,
        canvas: Canvas,
        draws: &[Quad],
        atlases: &[AtlasInfo],
    ) -> std::result::Result<u64, ShaderLimit> {
        let area = canvas.hook_coverage(draws, cost::CANVAS);
        self.cost
            .charge(material.stages, draws.len() as u64, area)?;
        material.words[0] = self.seconds;
        Ok(frame.view_with_hooks(self.size, canvas, draws, atlases, &material.words))
    }
}

impl<'a> CanvasCache<'a> {
    pub fn new(rom: &'a Rom<'a>) -> Self {
        Self {
            rom,
            entries: std::array::from_fn(|_| None),
            attempts: 0,
        }
    }

    pub fn attempts(&self) -> u64 {
        self.attempts
    }
    pub fn variants(&self) -> usize {
        self.entries.iter().flatten().count()
    }

    pub fn prepare(
        &mut self,
        id: &str,
        device: &w::Device,
        adapter: &w::AdapterInfo,
        format: w::TextureFormat,
    ) -> Result<Option<CanvasMaterial<'a>>> {
        let rom = self.rom;
        let Some(shader) = rom.shaders().find(|s| s.id == id) else {
            return Ok(None);
        };
        // A hit skips backend compilation only. Recheck the current source,
        // regenerate bindings and never cache the previous material's values.
        let Some((mut source, stages)) =
            Source::new(shader, rom.shader_manifest(), rom.budgets)?.check()?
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
        let replacing = self.entries[0]
            .as_ref()
            .is_some_and(|p| p.device != *device);
        let refuse = |why: ShaderLimit| {
            source.issue("admission", n::Span::UNDEFINED, "unknown", &why.to_string())
        };
        let (pipeline, status) = if let Some(p) = self
            .entries
            .iter()
            .flatten()
            .find(|p| p.device == *device && p.key == key && p.format == format)
        {
            (p.pipeline.clone(), CacheStatus::Hit)
        } else {
            let index = if replacing { 0 } else { self.variants() };
            cost::limit(
                "installed pipeline variants",
                (index + 1) as u64,
                VARIANTS as u64,
            )
            .map_err(refuse)?;
            cost::limit("pipeline compile attempts", self.attempts + 1, ATTEMPTS)
                .map_err(refuse)?;
            // Synchronous and exclusive: no queue, one candidate at a time.
            // Failed compiles count, but cannot evict an installed pipeline.
            self.attempts += 1;
            let pipeline = source.compile(device, adapter, format)?;
            if replacing {
                self.entries.fill_with(|| None);
            }
            self.entries[index] = Some(Pipeline {
                device: device.clone(),
                key,
                format,
                pipeline: pipeline.clone(),
            });
            (
                pipeline,
                if replacing {
                    CacheStatus::Replaced
                } else {
                    CacheStatus::Miss
                },
            )
        };
        // Keep only the charged payload. Unused bindings and growth
        // capacity do not need to survive preparation.
        source.charge.shrink_to(source.material_bytes());
        Ok(Some(CanvasMaterial {
            status,
            rom,
            stages,
            pipeline,
            _charge: source.charge,
            words: source.words.into_boxed_slice(),
            bindings: source.bindings.into_boxed_slice(),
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
