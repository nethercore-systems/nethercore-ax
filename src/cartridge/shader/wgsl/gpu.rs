//! Host-only specialization. A cache belongs to one installation. No module,
//! pipeline or driver identity is part of the cartridge.
use super::{
    CanvasAdmission, Result, Source, Value, bounded,
    cost::{self, FrameCost, ShaderLimit, Stages},
    n, pack,
};
use crate::cartridge::{
    Artwork,
    budget::{Budgets, OwnedReservation},
    shader::{self, Domain, Edit, ScreenStage},
};
use ax_graphics::{
    canvas::{AtlasInfo, Bitmap, Canvas, Frame, Hook, Quad},
    screen,
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use wgpu as w;

mod mesh;
pub use mesh::{SurfaceCache, SurfaceRun};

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
pub struct ShaderCache<'a> {
    art: &'a Artwork,
    budgets: &'a Budgets,
    entries: [Option<Pipeline>; VARIANTS],
    attempts: u64,
}

struct Pipeline {
    device: w::Device,
    key: [u8; 32],
    format: w::TextureFormat,
    pipeline: Prepared,
}

// Either screen stage may be selected at draw time. Prepare both formats
// together at install, counting both against the same physical pipeline cap.
#[derive(Clone)]
enum Prepared {
    Image {
        display: w::RenderPipeline,
        hdr: Option<w::RenderPipeline>,
    },
    Surface {
        module: w::ShaderModule,
        depth_textures: usize,
    },
}

pub struct ShaderMaterial {
    pub id: Box<str>,
    pub status: CacheStatus,
    stages: Stages,
    pipeline: Prepared,
    _charge: OwnedReservation,
    words: Box<[u32]>,
    offsets: Box<[u32]>,
    bindings: Box<[(u32, u32)]>,
}

impl ShaderMaterial {
    pub fn word_count(&self) -> usize {
        self.words.len()
    }
}

/// Share one ledger across all views, pipelines and runs of a frame.
#[derive(Clone, Copy)]
pub struct ShaderFrame {
    size: [u32; 2],
    seconds: u32,
    cost: FrameCost,
}

/// Only admitted work gets scratch storage or selects a custom pipeline.
pub struct CanvasRun<'a> {
    material: &'a ShaderMaterial,
    size: [u32; 2],
    seconds: u32,
    canvas: &'a Canvas,
    draws: &'a [Quad],
}

pub struct ScreenRun<'a> {
    material: &'a ShaderMaterial,
    seconds: u32,
}

impl ShaderFrame {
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
        material: &'a ShaderMaterial,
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

    pub fn admit_screen<'a>(
        &mut self,
        material: &'a ShaderMaterial,
        views: usize,
    ) -> std::result::Result<ScreenRun<'a>, ShaderLimit> {
        // One full reference screen divided across the local seats. Ignore
        // physical pixel rounding and charge partial grid rows conservatively.
        let area = cost::CANVAS.div_ceil(views as u64);
        self.cost.charge(material.stages, 1, area)?;
        Ok(ScreenRun {
            material,
            seconds: self.seconds,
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
        let Prepared::Image { display, .. } = &self.material.pipeline else {
            unreachable!()
        };
        self.material
            .with_parameters(self.seconds, edits, |words, textures| {
                frame.view_with_hooks(
                    self.size,
                    *self.canvas,
                    self.draws,
                    atlases,
                    Hook {
                        pipeline: display,
                        words,
                        textures,
                    },
                )
            })
    }
}

impl ScreenRun<'_> {
    pub fn bytes(&self) -> usize {
        screen::Draw::bytes(self.material.word_count())
    }

    pub fn upload(
        self,
        device: &w::Device,
        buffer: w::Buffer,
        bitmap: Option<&Bitmap>,
        stage: ScreenStage,
        rect: [u32; 4],
        edits: &[Edit],
    ) -> Option<screen::Draw> {
        let Prepared::Image {
            display,
            hdr: Some(hdr),
        } = &self.material.pipeline
        else {
            return None;
        };
        let pipeline = match stage {
            ScreenStage::Hdr => hdr,
            ScreenStage::Display => display,
        };
        self.material
            .with_parameters(self.seconds, edits, |words, textures| {
                screen::Draw::upload(
                    device,
                    buffer,
                    bitmap,
                    rect,
                    Hook {
                        pipeline,
                        words,
                        textures,
                    },
                )
            })
    }
}

impl ShaderMaterial {
    fn with_parameters<T>(
        &self,
        seconds: u32,
        edits: &[Edit],
        draw: impl FnOnce(&[u32], &[(u32, u32)]) -> T,
    ) -> T {
        // These bounds have already been checked at export, load and install.
        // Work on one stack copy so neither a previous draw nor the mutable
        // state of a Game can leak into the next instance.
        let mut words = [0; 1 + cost::VALUE_BYTES as usize / 4];
        let words = &mut words[..self.words.len()];
        words.copy_from_slice(&self.words);
        words[0] = seconds;
        let mut textures = [(0, 0); cost::TEXTURES as usize];
        let textures = &mut textures[..self.bindings.len()];
        textures.copy_from_slice(&self.bindings);
        for edit in edits {
            let offset = self.offsets[edit.slot];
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
        draw(words, textures)
    }
}

impl<'a> ShaderCache<'a> {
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
        self.entries
            .iter()
            .flatten()
            .map(|entry| {
                1 + usize::from(matches!(
                    entry.pipeline,
                    Prepared::Image { hdr: Some(_), .. }
                ))
            })
            .sum()
    }

    pub fn prepare(
        &mut self,
        id: &str,
        device: &w::Device,
        adapter: &w::AdapterInfo,
        format: w::TextureFormat,
    ) -> Result<Option<ShaderMaterial>> {
        let Some((ordinal, shader)) = self
            .art
            .shaders
            .as_ref()
            .and_then(|s| shader::lookup(s.data(), id))
        else {
            return Ok(None);
        };
        // Rebuild material data from this asset even on a pipeline hit.
        let prior = CanvasAdmission::find(&self.art.canvas_admissions, ordinal, shader);
        let (source, stages) =
            Source::new(shader, self.art.shader_manifest(), self.budgets)?.prepare(prior)?;
        if !stages.active() {
            return Ok(None);
        }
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
        // The linked module fixes the domain, layout, entry points and blend state.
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
            let added = 1 + usize::from(shader.domain == Domain::Screen);
            let installed = if replacing { 0 } else { self.variants() };
            cost::limit(
                if shader.domain == Domain::Surface {
                    "installed Surface modules"
                } else {
                    "installed pipeline variants"
                },
                (installed + added) as u64,
                VARIANTS as u64,
            )
            .map_err(refuse)?;
            cost::limit(
                "pipeline compile attempts",
                self.attempts + added as u64,
                ATTEMPTS,
            )
            .map_err(refuse)?;
            // Synchronous and exclusive: no queue, one candidate at a time.
            // Failed compiles count, but cannot evict an installed pipeline.
            let pipeline = source.compile(device, adapter, format, &mut self.attempts)?;
            if replacing {
                self.entries.fill_with(|| None);
            }
            let index = self.entries.iter().flatten().count();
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
        Ok(Some(ShaderMaterial {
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
        attempts: &mut u64,
    ) -> Result<Prepared> {
        let screen = self.shader.domain == Domain::Screen;
        let fail = |phase, error: w::Error, at: Option<u32>, format| {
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
                layout: if screen {
                    "Viewport input + values + declared textures"
                } else if self.shader.domain == Domain::Surface {
                    "Mesh + evaluated surface + declared textures"
                } else {
                    "Bitmap instance + atlas + lookup + declared textures"
                },
                format: format!("{format:?}"),
                backend: format!("{:?}", adapter.backend),
                adapter: bounded(&adapter.name, 96),
                driver: bounded(&format!("{} {}", adapter.driver, adapter.driver_info), 140),
            });
            issue
        };
        *attempts += 1;
        let (module, error) = scoped(device, || {
            device.create_shader_module(w::ShaderModuleDescriptor {
                label: Some("AX shader hooks"),
                source: w::ShaderSource::Wgsl(self.text.as_str().into()),
            })
        });
        if let Some(error) = error {
            let info = pollster::block_on(module.get_compilation_info());
            let at = info
                .messages
                .iter()
                .find_map(|m| m.location.as_ref().map(|p| p.offset));
            return Err(fail("module", error, at, format));
        }
        if self.shader.domain == Domain::Surface {
            return Ok(Prepared::Surface {
                module,
                depth_textures: self.depth_textures,
            });
        }
        let build = |target| {
            let (pipeline, error) = scoped(device, || {
                if screen {
                    screen::pipeline(device, target, &module)
                } else {
                    Bitmap::pipeline(device, target, &module)
                }
            });
            match error {
                Some(error) => Err(fail("pipeline", error, None, target)),
                None => Ok(pipeline),
            }
        };
        let display = build(format)?;
        let hdr = if screen {
            *attempts += 1;
            Some(build(ax_graphics::HDR)?)
        } else {
            None
        };
        Ok(Prepared::Image { display, hdr })
    }
}
