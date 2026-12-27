//! One admission path for project checks, exported declarations and ROMs.
use super::{Domain, Shader, Value};
use crate::cartridge::budget::{Budgets, OwnedReservation};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::fmt::{self, Write};
use wgpu::naga::{
    self as n,
    valid::{Capabilities, ValidationFlags, Validator},
};

mod gpu;
mod policy;
pub use gpu::{CacheStatus, CanvasCache, CanvasMaterial};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ShaderIssue {
    pub phase: &'static str,
    pub manifest_sha256: String,
    pub shader: String,
    pub file: String,
    pub domain: Domain,
    pub stage: &'static str,
    pub entry: String,
    pub coordinate_space: &'static str,
    pub line: u32,
    pub column: u32,
    pub reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub generated: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub graphics: Option<gpu::Graphics>,
}

impl ShaderIssue {
    pub fn location(&self) -> String {
        let field = match self.coordinate_space {
            "file" => "",
            "source" => "#source",
            _ => "#generated",
        };
        format!("{}{field}:{}:{}", self.file, self.line, self.column)
    }

    // The cartridge contains the decoded WGSL, not the TOML delimiters.
    // At export map verbatim strings through the original TOML item's span.
    pub(in crate::cartridge) fn locate(&mut self, file: &str) {
        if self.coordinate_space != "source" {
            return;
        }
        let normalized;
        let file = if file.contains("\r\n") {
            normalized = file.replace("\r\n", "\n");
            normalized.as_str()
        } else {
            file
        };
        let Ok(doc) = toml_edit::Document::parse(file) else {
            return;
        };
        let Some(item) = doc.get("source") else {
            return;
        };
        let (Some(span), Some(text)) = (item.span(), item.as_str()) else {
            return;
        };
        let raw = &file[span.clone()];
        let Some(start) = raw.find(text) else {
            return;
        };
        let prefix = &file[..span.start + start];
        if self.line == 1 {
            self.column += prefix.rsplit('\n').next().unwrap().chars().count() as u32;
        }
        self.line += prefix.matches('\n').count() as u32;
        self.coordinate_space = "file";
    }
}

impl fmt::Display for ShaderIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let domain = match self.domain {
            Domain::Canvas => "canvas",
            Domain::Surface => "surface",
            Domain::Screen => "screen",
        };
        write!(
            f,
            "{} [{} / {}] {domain} {} (entry {}, {}): {}",
            self.location(),
            &self.manifest_sha256[..12],
            self.shader,
            self.stage,
            self.entry,
            self.phase,
            self.reason
        )?;
        if let Some(line) = &self.generated {
            write!(f, " [{line}]")?;
        }
        if let Some(ref g) = self.graphics {
            write!(
                f,
                " [{} {}, {} / {} / {}]",
                g.layout, g.format, g.backend, g.adapter, g.driver
            )?;
        }
        Ok(())
    }
}

type Result<T> = std::result::Result<T, Box<ShaderIssue>>;

pub(in crate::cartridge) fn admit(bytes: &[u8], manifest: &[u8], budgets: &Budgets) -> Result<()> {
    for shader in super::iter(bytes) {
        Source::new(shader, manifest, budgets)?.check()?;
    }
    Ok(())
}

struct Source<'a> {
    shader: Shader<'a>,
    manifest: &'a [u8],
    budgets: &'a Budgets,
    charge: OwnedReservation,
    text: String,
    start: usize,
    words: Vec<u32>,
    bindings: Vec<(u32, u32)>,
}

fn bounded(text: &str, limit: usize) -> String {
    text[..text.floor_char_boundary(limit.min(text.len()))].replace(char::is_control, " ")
}

impl<'a> Source<'a> {
    fn new(shader: Shader<'a>, manifest: &'a [u8], budgets: &'a Budgets) -> Result<Self> {
        let mut source = Self {
            shader,
            manifest,
            budgets,
            text: String::new(),
            start: 0,
            words: vec![0],
            bindings: Vec::new(),
            charge: budgets.hold_temporary(0).expect("empty reservation"),
        };
        if shader.domain == Domain::Canvas {
            source.extend(
                "struct Canvas { position: vec2f, uv: vec2f, color: vec4f }\n",
                0,
            )?;
        }
        source.extend(
            "@group(1) @binding(0) var<storage,read> ax_data: array<u32>;
var<private> ax_base: u32;
fn ax_time() -> f32 { return bitcast<f32>(ax_data[ax_base]); }
",
            size_of::<u32>(),
        )?;
        let mut getter = String::new();
        for p in shader.parameters() {
            getter.clear();
            let before = source.material_bytes();
            if source.words.try_reserve(4).is_err() || source.bindings.try_reserve(1).is_err() {
                return Err(source.memory_error());
            }
            source.accessor(p, &mut getter);
            source.extend(&getter, source.material_bytes() - before)?;
        }
        source.start = source.text.len();
        source.extend(shader.source, 0)?;
        Ok(source)
    }

    fn material_bytes(&self) -> usize {
        size_of_val(self.words.as_slice()) + size_of_val(self.bindings.as_slice())
    }

    fn memory_error(&self) -> Box<ShaderIssue> {
        self.issue(
            "workspace",
            n::Span::default(),
            self.shader.id,
            "shader temporary budget exceeded; free scratch space and retry",
        )
    }

    // Charge AX-generated bytes before appending them. Only one asset's
    // generated source is live at a time, and no expanded code enters a ROM.
    fn extend(&mut self, text: &str, extra: usize) -> Result<()> {
        if self
            .budgets
            .extend_temporary(&mut self.charge, text.len() + extra)
            .is_err()
            || self.text.try_reserve(text.len()).is_err()
        {
            return Err(self.memory_error());
        }
        self.text.push_str(text);
        Ok(())
    }

    fn accessor(&mut self, p: super::Parameter<'_>, text: &mut String) {
        let name = p.name.replace('_', "_u").replace('-', "_h");
        let word = self.words.len();
        let ty = match p.default {
            Value::Scalar(v) => {
                self.words.push(v.to_bits());
                "f32"
            }
            Value::Vec2(v) => {
                self.words.extend(v.map(f32::to_bits));
                "vec2f"
            }
            Value::Vec3(v) => {
                self.words.extend(v.map(f32::to_bits));
                "vec3f"
            }
            Value::Vec4(v) | Value::Color(v) => {
                self.words.extend(v.map(f32::to_bits));
                "vec4f"
            }
            Value::Integer(v) => {
                self.words.push(v as u32);
                "i32"
            }
            Value::Bool(v) => {
                self.words.push(u32::from(v));
                "bool"
            }
            Value::Texture2d(id) => {
                let texture = self.bindings.len() as u32;
                self.bindings.push((texture, id));
                writeln!(
                    text,
                    "@group(2) @binding({texture}) var ax_image_{name}: texture_2d<f32>;
fn ax_param_{name}(uv: vec2f) -> vec4f {{
    let size = vec2f(textureDimensions(ax_image_{name}));
    return textureLoad(ax_image_{name}, vec2u(clamp(uv*size,vec2f(0),size-1.0)), 0);
}}"
                )
                .unwrap();
                return;
            }
        };
        write!(text, "fn ax_param_{name}() -> {ty} {{ return ").unwrap();
        match p.default {
            Value::Bool(_) => write!(text, "ax_data[ax_base + {word}u] != 0u").unwrap(),
            Value::Integer(_) => write!(text, "bitcast<i32>(ax_data[ax_base + {word}u])").unwrap(),
            Value::Scalar(_) => write!(text, "bitcast<f32>(ax_data[ax_base + {word}u])").unwrap(),
            _ => {
                write!(text, "{ty}(bitcast<f32>(ax_data[ax_base + {word}u])").unwrap();
                for word in word + 1..self.words.len() {
                    write!(text, ",bitcast<f32>(ax_data[ax_base + {word}u])").unwrap();
                }
                text.push(')');
            }
        }
        text.push_str("; }\n");
    }

    fn owned(&self, span: n::Span) -> bool {
        span.to_range().is_some_and(|r| {
            r.start >= self.start && r.start < self.start + self.shader.source.len()
        })
    }

    fn issue(
        &self,
        phase: &'static str,
        span: n::Span,
        entry: &str,
        reason: &str,
    ) -> Box<ShaderIssue> {
        let at = span.to_range().map_or(self.start, |r| {
            self.text.floor_char_boundary(r.start.min(self.text.len()))
        });
        let authored = (self.start..=self.start + self.shader.source.len()).contains(&at);
        let input = if authored {
            &self.text[self.start..at]
        } else {
            &self.text[..at]
        };
        let line = input.matches('\n').count() as u32 + 1;
        let column = input.rsplit('\n').next().unwrap().chars().count() as u32 + 1;
        let stage = match entry {
            "canvas_vertex" => "vertex",
            "canvas_fragment" => "fragment",
            _ => "module",
        };
        Box::new(ShaderIssue {
            phase,
            graphics: None,
            manifest_sha256: format!("{:x}", Sha256::digest(self.manifest)),
            shader: self.shader.id.to_owned(),
            file: self.shader.file.to_owned(),
            domain: self.shader.domain,
            stage,
            entry: bounded(entry, 96),
            coordinate_space: if authored { "source" } else { "generated" },
            line,
            column,
            reason: bounded(reason, 420),
            generated: (!authored).then(|| {
                bounded(
                    self.text
                        .lines()
                        .nth(line as usize - 1)
                        .unwrap_or("end of module"),
                    160,
                )
            }),
        })
    }

    fn parse(&self) -> Result<(n::Module, n::valid::ModuleInfo)> {
        let module = n::front::wgsl::parse_str(&self.text).map_err(|e| {
            let span = e
                .labels()
                .next()
                .map_or(n::Span::default(), |(span, _)| span);
            self.issue("parse", span, self.shader.id, e.message())
        })?;
        let info = Validator::new(ValidationFlags::all(), Capabilities::empty())
            .validate(&module)
            .map_err(|e| {
                use std::error::Error;
                // Naga wraps the offending statement in a function span.
                // Prefer the smallest authored span over the enclosing hook.
                let span = e
                    .spans()
                    .map(|(span, _)| *span)
                    .min_by_key(|span| {
                        (
                            !self.owned(*span),
                            span.to_range().map_or(usize::MAX, |r| r.len()),
                        )
                    })
                    .unwrap_or_default();
                let mut why = e.to_string();
                let mut next = e.source();
                while let Some(err) = next {
                    write!(why, " / {err}").unwrap();
                    next = err.source();
                }
                let entry = match e.as_inner() {
                    n::valid::ValidationError::Function { name, .. }
                    | n::valid::ValidationError::EntryPoint { name, .. } => name.as_str(),
                    _ => self.shader.id,
                };
                self.issue("ir", span, entry, &why)
            })?;
        Ok((module, info))
    }

    fn check(mut self) -> Result<Option<Self>> {
        let (module, info) = self.parse()?;
        policy::check(&self, &module, &info)?;
        let hook = |name| {
            module
                .functions
                .iter()
                .any(|(_, f)| f.name.as_deref() == Some(name))
        };
        let (vertex, fragment) = (hook("canvas_vertex"), hook("canvas_fragment"));
        if !vertex && !fragment {
            return Ok(None);
        }
        // Do not put host entry points or internal sampling helpers in
        // scope until all guest expressions and calls have been checked.
        drop((module, info));
        let mut stages = String::new();
        ax_graphics::canvas::append_stages(&mut stages, vertex, fragment);
        self.extend(&stages, self.bindings.len())?;
        let (linked, info) = self.parse()?;
        // wgpu infers the layout from resources actually used by either stage.
        // Match by binding number, even when an earlier texture is unused.
        let mut used = vec![false; self.bindings.len()];
        for (h, var) in linked.global_variables.iter() {
            if let Some(binding) = var.binding
                && binding.group == 2
            {
                used[binding.binding as usize] =
                    (0..linked.entry_points.len()).any(|i| !info.get_entry_point(i)[h].is_empty());
            }
        }
        self.bindings.retain(|&(slot, _)| used[slot as usize]);
        Ok(Some(self))
    }
}
