//! Host-only specialization. A cache belongs to one installation. No module,
//! pipeline or driver identity is part of the cartridge.
use super::{
    Result, Source, Value, bounded,
    cost::{self, FrameCost, ShaderLimit, Stages},
    n, pack,
};
use crate::cartridge::{
    Artwork,
    budget::{Budgets, OwnedReservation},
    shader::{self, Edit},
};
use ax_graphics::canvas::{AtlasInfo, Bitmap, Canvas, Frame, Hook, Quad};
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

/// Install once per cartridge. A borrow of the installed artwork keeps both
/// material lookup and cache reuse within this installation.
pub struct CanvasCache<'a> {
    art: &'a Artwork,
    budgets: &'a Budgets,
    entries: [Option<Pipeline>; VARIANTS],
    attempts: u64,
}

struct Pipeline {
    device: w::Device,
    key: [u8; 32],
    format: w::TextureFormat,
    pipeline: w::RenderPipeline,
}

pub struct CanvasMaterial {
    pub id: Box<str>,
    pub status: CacheStatus,
    stages: Stages,
    pipeline: w::RenderPipeline,
    _charge: OwnedReservation,
    words: Box<[u32]>,
    offsets: Box<[u32]>,
    bindings: Box<[(u32, u32)]>,
}

impl CanvasMaterial {
    pub fn word_count(&self) -> usize {
        self.words.len()
    }
}

/// Share one ledger across all views, pipelines and runs of a frame.
pub struct CanvasFrame {
    size: [u32; 2],
    seconds: u32,
    cost: FrameCost,
}

/// Only admitted work gets scratch storage or selects a custom pipeline.
pub struct CanvasRun<'a> {
    material: &'a CanvasMaterial,
    size: [u32; 2],
    seconds: u32,
    canvas: &'a Canvas,
    draws: &'a [Quad],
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

    pub fn capacity(runs: usize) -> usize {
        runs.min(cost::DRAWS as usize)
    }

    /// On refusal the caller records these quads with the ordinary Bitmap.
    pub fn admit<'a>(
        &mut self,
        material: &'a CanvasMaterial,
        canvas: &'a Canvas,
        draws: &'a [Quad],
    ) -> std::result::Result<CanvasRun<'a>, ShaderLimit> {
        let area = canvas.hook_coverage(draws, cost::CANVAS);
        self.cost
            .charge(material.stages, draws.len() as u64, area)?;
        Ok(CanvasRun {
            material,
            size: self.size,
            seconds: self.seconds,
            canvas,
            draws,
        })
    }
}

impl CanvasRun<'_> {
    pub fn texels(&self) -> usize {
        self.material.word_count() + self.draws.len() * Frame::HOOK_WORDS
    }

    pub fn textures(&self) -> usize {
        self.material.bindings.len()
    }

    pub fn record(self, frame: &mut Frame, atlases: &[AtlasInfo], edits: &[Edit]) -> u64 {
        let material = self.material;
        // These bounds have already been checked at export, load and install.
        // Work on one stack copy so neither a previous draw nor the mutable
        // state of a Game can leak into the next instance.
        let mut words = [0; 1 + cost::VALUE_BYTES as usize / 4];
        let words = &mut words[..material.words.len()];
        words.copy_from_slice(&material.words);
        words[0] = self.seconds;
        let mut textures = [(0, 0); cost::TEXTURES as usize];
        let textures = &mut textures[..material.bindings.len()];
        textures.copy_from_slice(&material.bindings);
        for edit in edits {
            let offset = material.offsets[edit.slot];
            if let Value::Texture2d(id) = edit.value {
                // Naga omits unused textures, including holes in the layout.
                if let Some((_, target)) = textures.iter_mut().find(|(slot, _)| *slot == offset) {
                    *target = id;
                }
            } else {
                let at = offset as usize;
                pack(edit.value, |bits| {
                    words[at..at + bits.len()].copy_from_slice(bits)
                });
            }
        }
        frame.view_with_hooks(
            self.size,
            *self.canvas,
            self.draws,
            atlases,
            Hook {
                pipeline: &material.pipeline,
                textures,
                words,
            },
        )
    }
}

impl<'a> CanvasCache<'a> {
    pub fn new(art: &'a Artwork, budgets: &'a Budgets) -> Self {
        Self {
            art,
            budgets,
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
    ) -> Result<Option<CanvasMaterial>> {
        let Some(shader) = self
            .art
            .shaders
            .as_ref()
            .and_then(|s| shader::lookup(s.data(), id))
        else {
            return Ok(None);
        };
        // A hit skips backend compilation only. Recheck the current source,
        // regenerate bindings and never cache the previous material's values.
        let Some((source, stages)) =
            Source::new(shader, self.art.shader_manifest(), self.budgets)?.check()?
        else {
            return Ok(None);
        };
        // Keep only the charged payload. Unused bindings and growth
        // capacity do not need to survive preparation.
        let charge = self
            .budgets
            .hold_resident(source.material_bytes() + shader.id.len())
            .map_err(|_| {
                source.issue(
                    "admission",
                    n::Span::UNDEFINED,
                    "unknown",
                    "shader bindings exceed resident memory; reduce declarations",
                )
            })?;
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
        Ok(Some(CanvasMaterial {
            id: shader.id.into(),
            status,
            stages,
            pipeline,
            _charge: charge,
            offsets: source.offsets.into_boxed_slice(),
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
