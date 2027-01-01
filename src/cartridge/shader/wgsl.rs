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

mod cost;
mod gpu;
mod policy;
pub use cost::ShaderLimit;
pub use gpu::{
    CacheStatus, CanvasRun, ScreenRun, ShaderCache, ShaderFrame, ShaderMaterial, SurfaceCache,
    SurfaceRun,
};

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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column: Option<u32>,
    pub reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub generated: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub graphics: Option<gpu::Graphics>,
}

impl ShaderIssue {
    pub fn location(&self) -> String {
        let (Some(line), Some(column)) = (self.line, self.column) else {
            return format!("{}#module", self.file);
        };
        let field = match self.coordinate_space {
            "file" => "",
            "source" => "#source",
            _ => "#generated",
        };
        format!("{}{field}:{line}:{column}", self.file)
    }

    // The cartridge contains the decoded WGSL, not the TOML delimiters.
    // At export map verbatim strings through the original TOML item's span.
    pub(in crate::cartridge) fn locate(&mut self, file: &str) {
        let ("source", Some(line), Some(column)) =
            (self.coordinate_space, &mut self.line, &mut self.column)
        else {
            return;
        };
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
        if *line == 1 {
            *column += prefix.rsplit('\n').next().unwrap().chars().count() as u32;
        }
        *line += prefix.matches('\n').count() as u32;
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

// Only the current Artwork keeps these results. The digest includes the
// length-prefixed ID and the entire validated record, including defaults.
// It never substitutes for checking untrusted ROM or project bytes.
pub(in crate::cartridge) struct CanvasAdmission {
    ordinal: usize,
    digest: [u8; 32],
    stages: cost::Stages,
    table_bytes: usize,
    textures: u16,
}

const _: () = assert!(cost::TEXTURES <= u16::BITS as u64);

impl CanvasAdmission {
    fn digest(shader: Shader<'_>) -> [u8; 32] {
        Sha256::new()
            .chain_update((shader.id.len() as u32).to_le_bytes())
            .chain_update(shader.id)
            .chain_update(shader.record)
            .finalize()
            .into()
    }

    fn find<'a>(entries: &'a [Self], ordinal: usize, shader: Shader<'_>) -> Option<&'a Self> {
        if shader.domain != Domain::Canvas {
            return None;
        }
        let i = entries
            .binary_search_by_key(&ordinal, |entry| entry.ordinal)
            .ok()?;
        let entry = &entries[i];
        (entry.digest == Self::digest(shader)).then_some(entry)
    }
}

/// Report whether draw can select a Surface function that consumes mesh attributes.
pub(in crate::cartridge) fn admit(
    bytes: &[u8],
    manifest: &[u8],
    budgets: &Budgets,
    mut canvas: Option<&mut Vec<CanvasAdmission>>,
) -> Result<bool> {
    let mut surface = false;
    for (ordinal, shader) in super::iter(bytes).enumerate() {
        let (source, work) = Source::new(shader, manifest, budgets)?.check()?;
        surface |= shader.domain == Domain::Surface && work.fragment.ops != 0;
        if shader.domain == Domain::Canvas
            && let Some(entries) = &mut canvas
        {
            // Helper-only declarations can exceed the active texture limit.
            let textures = if work.active() {
                source
                    .bindings
                    .iter()
                    .fold(0, |mask, &(slot, _)| mask | (1 << slot))
            } else {
                0
            };
            entries.push(CanvasAdmission {
                ordinal,
                digest: CanvasAdmission::digest(shader),
                stages: work,
                table_bytes: source.table_bytes,
                textures,
            });
        }
    }
    Ok(surface)
}

// Defaults and per-instance replacements must use the exact same layout.
// The slot map addresses either packed words (after time) or a texture binding.
fn pack(value: Value, write: impl FnOnce(&[u32])) -> &'static str {
    match value {
        Value::Scalar(v) => {
            write(&[v.to_bits()]);
            "f32"
        }
        Value::Vec2(v) => {
            write(&v.map(f32::to_bits));
            "vec2<f32>"
        }
        Value::Vec3(v) => {
            write(&v.map(f32::to_bits));
            "vec3<f32>"
        }
        Value::Vec4(v) | Value::Color(v) => {
            write(&v.map(f32::to_bits));
            "vec4<f32>"
        }
        Value::Integer(v) => {
            write(&[v as u32]);
            "i32"
        }
        Value::Bool(v) => {
            write(&[u32::from(v)]);
            "bool"
        }
        Value::Texture2d(_) => unreachable!("textures use bind groups"),
    }
}

struct Source<'a> {
    shader: Shader<'a>,
    manifest: &'a [u8],
    budgets: &'a Budgets,
    charge: OwnedReservation,
    text: String,
    start: usize,
    words: Vec<u32>,
    offsets: Vec<u32>,
    bindings: Vec<(u32, u32)>,
    depth_textures: usize,
    table_bytes: usize,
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
            offsets: Vec::new(),
            bindings: Vec::new(),
            depth_textures: 0,
            table_bytes: 0,
            charge: budgets.hold_temporary(0).expect("empty reservation"),
        };
        // Use canonical types throughout the host code. WGSL shorthand
        // aliases like vec2f aren't in Naga's built-in identifier set.
        match shader.domain {
            Domain::Canvas => source.extend(
                "struct Canvas { position: vec2<f32>, uv: vec2<f32>, color: vec4<f32> }\n",
                0,
            )?,
            Domain::Screen => source.extend(ax_graphics::screen::INPUT, 0)?,
            Domain::Surface => source.extend(ax_graphics::surface::INPUT, 0)?,
        }
        if shader.domain == Domain::Surface {
            // Clustered lights already occupy the fragment storage binding.
            // Keep this small block uniform, with a shared camera for depth.
            let mut words = 1usize;
            for p in shader.parameters() {
                if !matches!(p.default, Value::Texture2d(_)) {
                    pack(p.default, |bits| words += bits.len());
                }
            }
            source.extend(&format!("struct AxValues {{ clip: mat4x4<f32>, eye: vec3<f32>, blended: u32, values: array<vec4<u32>, {}> }}
@group(1) @binding(0) var<uniform> ax_data: AxValues;
fn ax_time() -> f32 {{ return bitcast<f32>(ax_data.values[0][0]); }}
", words.div_ceil(4)), size_of::<u32>())?;
        } else {
            source.extend(
                "@group(1) @binding(0) var<storage,read> ax_data: array<u32>;
var<private> ax_base: u32;
fn ax_time() -> f32 { return bitcast<f32>(ax_data[ax_base]); }
",
                size_of::<u32>(),
            )?;
        }
        let mut getter = String::new();
        for p in shader.parameters() {
            getter.clear();
            let before = source.material_bytes();
            if source.offsets.try_reserve(1).is_err()
                || source.words.try_reserve(4).is_err()
                || source.bindings.try_reserve(1).is_err()
            {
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
        size_of_val(self.words.as_slice())
            + size_of_val(self.bindings.as_slice())
            + size_of_val(self.offsets.as_slice())
    }

    fn memory_error(&self) -> Box<ShaderIssue> {
        self.issue(
            "workspace",
            n::Span::default(),
            "unknown",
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
        if let Value::Texture2d(id) = p.default {
            let texture = self.bindings.len() as u32;
            self.offsets.push(texture);
            self.bindings.push((texture, id));
            writeln!(
                text,
                "@group(2) @binding({texture}) var ax_image_{name}: texture_2d<f32>;
fn ax_param_{name}(uv: vec2<f32>) -> vec4<f32> {{
    let size = vec2<f32>(textureDimensions(ax_image_{name}));
    return textureLoad(ax_image_{name}, vec2<u32>(clamp(uv*size,vec2<f32>(0),size-1.0)), 0);
}}"
            )
            .unwrap();
            return;
        }
        self.offsets.push(word as u32);
        let ty = pack(p.default, |bits| self.words.extend_from_slice(bits));
        write!(text, "fn ax_param_{name}() -> {ty} {{ return ").unwrap();
        let at = |i: usize| {
            if self.shader.domain == Domain::Surface {
                format!("ax_data.values[{}][{}]", i / 4, i % 4)
            } else {
                format!("ax_data[ax_base + {i}u]")
            }
        };
        match p.default {
            Value::Bool(_) => write!(text, "{} != 0u", at(word)).unwrap(),
            Value::Integer(_) => write!(text, "bitcast<i32>({})", at(word)).unwrap(),
            Value::Scalar(_) => write!(text, "bitcast<f32>({})", at(word)).unwrap(),
            _ => {
                write!(text, "{ty}(bitcast<f32>({})", at(word)).unwrap();
                for word in word + 1..self.words.len() {
                    write!(text, ",bitcast<f32>({})", at(word)).unwrap();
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
        let stage = match entry {
            "canvas_vertex" => "vertex",
            "canvas_fragment" | "screen" | "surface" => "fragment",
            "light" if self.shader.domain == Domain::Surface => "fragment",
            _ => "module",
        };
        let mut issue = Box::new(ShaderIssue {
            phase,
            graphics: None,
            manifest_sha256: format!("{:x}", Sha256::digest(self.manifest)),
            shader: self.shader.id.to_owned(),
            file: self.shader.file.to_owned(),
            domain: self.shader.domain,
            stage,
            entry: bounded(entry, 96),
            coordinate_space: "module",
            line: None,
            column: None,
            reason: bounded(reason, 420),
            generated: None,
        });
        // An absent span does not designate the first byte of the asset.
        let Some(at) = span
            .to_range()
            .map(|r| r.start)
            .filter(|&at| self.text.is_char_boundary(at))
        else {
            return issue;
        };
        let input = if (self.start..=self.start + self.shader.source.len()).contains(&at) {
            issue.coordinate_space = "source";
            &self.text[self.start..at]
        } else {
            issue.coordinate_space = "generated";
            let start = self.text[..at].rfind('\n').map_or(0, |i| i + 1);
            issue.generated = Some(bounded(
                self.text[start..].lines().next().unwrap_or("end of module"),
                160,
            ));
            &self.text[..at]
        };
        issue.line = Some(input.matches('\n').count() as u32 + 1);
        issue.column = Some(input.rsplit('\n').next().unwrap().chars().count() as u32 + 1);
        issue
    }

    fn entry_issue(
        &mut self,
        phase: &'static str,
        span: n::Span,
        name: &str,
        stage: n::ShaderStage,
        reason: &str,
    ) -> Box<ShaderIssue> {
        // Naga keeps the entry name and stage but no declaration span.
        // Preserve a narrower validation span when one is available.
        let at = if span.is_defined() {
            span
        } else {
            self.declaration_span([name]).unwrap_or_default()
        };
        let mut issue = self.issue(phase, at, name, reason);
        issue.stage = match stage {
            n::ShaderStage::Vertex => "vertex",
            n::ShaderStage::Fragment => "fragment",
            n::ShaderStage::Compute => "compute",
            _ => "module",
        };
        issue
    }

    fn parse(&mut self) -> Result<(n::Module, n::valid::ModuleInfo)> {
        let module = n::front::wgsl::parse_str(&self.text).map_err(|e| {
            // A duplicate name can put the primary label on a host entry
            // appended after the hook. Prefer the author's declaration.
            let mut labels = e.labels().map(|(span, _)| span);
            let first = labels.next().unwrap_or_default();
            let authored = self.owned(first);
            if let Some(other) = labels.find(|s| self.owned(*s) != authored) {
                let at = if authored { first } else { other };
                if let (Some(a), Some(b)) = (first.to_range(), other.to_range())
                    && self.text[a.clone()] == self.text[b]
                {
                    let name = bounded(&self.text[a], 96);
                    let reason = format!("redefinition of `{name}` (rename this declaration to avoid a conflict with AX)");
                    return self.issue("parse", at, "unknown", &reason);
                }
                return self.issue("parse", at, "unknown", e.message());
            }
            // Parse errors have no function IR. Never infer an entry or
            // stage from the asset ID, which may itself be a hook name.
            self.issue("parse", first, "unknown", e.message())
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
                match e.as_inner() {
                    n::valid::ValidationError::Function { name, .. } => {
                        self.issue("ir", span, name, &why)
                    }
                    n::valid::ValidationError::EntryPoint { name, stage, .. } => {
                        self.entry_issue("ir", span, name, *stage, &why)
                    }
                    _ => self.issue("ir", span, "unknown", &why),
                }
            })?;
        Ok((module, info))
    }

    // Only after rejection, recover missing declaration spans using Naga's
    // duplicate-name labels. No diagnostic text is submitted for execution.
    fn declaration_span<'n>(
        &mut self,
        names: impl IntoIterator<Item = &'n str>,
    ) -> Option<n::Span> {
        let end = self.text.len();
        for name in names {
            self.extend("\nconst ", 0).ok()?;
            self.extend(name, 0).ok()?;
            self.extend("=0;", 0).ok()?;
        }
        if end == self.text.len() {
            return None;
        }
        let error = n::front::wgsl::parse_str(&self.text).err()?;
        let mut labels = error.labels();
        let added = labels.next()?.0.to_range()?;
        let original = labels.next()?.0;
        (added.start >= end
            && self.owned(original)
            && self.text[added] == self.text[original.to_range()?])
        .then_some(original)
    }

    fn shadow(&self, name: &str, span: n::Span) -> Box<ShaderIssue> {
        self.issue(
            "admission",
            span,
            "unknown",
            &format!("rename `{name}` to avoid shadowing a WGSL built-in in an AX hook"),
        )
    }

    fn explain(&mut self, issue: Box<ShaderIssue>) -> Box<ShaderIssue> {
        // A shadowed built-in can stop lowering in a generated accessor.
        let Some(generated) = issue.generated.as_deref() else {
            return issue;
        };
        let words = generated.split(|c: char| !c.is_ascii_alphanumeric() && c != '_');
        let names = n::keywords::wgsl::BUILTIN_IDENTIFIERS
            .iter()
            .copied()
            .filter(|name| words.clone().any(|word| word == *name));
        if let Some(at) = self.declaration_span(names)
            && let Some(range) = at.to_range()
        {
            return self.shadow(&self.text[range], at);
        }
        issue
    }

    fn canvas_stages(&mut self, work: cost::Stages) -> Result<()> {
        let mut stages = String::new();
        ax_graphics::canvas::append_stages(
            &mut stages,
            work.vertex.ops != 0,
            work.fragment.ops != 0,
        );
        self.extend(&stages, self.bindings.len())
    }

    fn prepare(self, prior: Option<&CanvasAdmission>) -> Result<(Self, cost::Stages)> {
        let Some(entry) = prior else {
            return self.check();
        };
        let mut source = self;
        // The policy table and the host suffix never coexist. Replay both
        // reservations in order, including on a hit or a helper-only file.
        drop(
            source
                .budgets
                .hold_temporary(entry.table_bytes)
                .map_err(|_| source.memory_error())?,
        );
        if entry.stages.active() {
            source.canvas_stages(entry.stages)?;
            source
                .bindings
                .retain(|&(slot, _)| entry.textures & (1 << slot) != 0);
        }
        Ok((source, entry.stages))
    }

    fn check(mut self) -> Result<(Self, cost::Stages)> {
        let (module, info) = self.parse().map_err(|issue| self.explain(issue))?;
        let work = policy::check(&mut self, &module, &info)?;
        if !work.active() {
            return Ok((self, work));
        }
        policy::check_types(&mut self, &module)?;
        // The author never sees the fixed entry points or sampling helpers.
        if self.shader.domain == Domain::Canvas {
            let end = self.text.len();
            self.canvas_stages(work)?;
            if let Some(mask) = policy::canvas_bindings(&self, &module, &info, &self.text[end..]) {
                self.bindings.retain(|&(slot, _)| mask & (1 << slot) != 0);
                return Ok((self, work));
            }
        }
        drop((module, info));
        if self.shader.domain == Domain::Surface {
            use ax_graphics::surface;
            self.extend("\n", 0)?;
            if work.fragment.ops == 0 {
                self.extend("fn surface(v: Surface) -> Surface { return v; }\n", 0)?;
            }
            self.extend(surface::MESH, self.bindings.len())?;
            self.extend(surface::STAGES, 0)?;
            self.extend(
                if work.light.ops != 0 {
                    surface::LIGHT
                } else {
                    surface::STANDARD
                },
                0,
            )?;
        } else if self.shader.domain == Domain::Screen {
            self.extend(ax_graphics::screen::STAGES, self.bindings.len())?;
        }
        self.link()?;
        Ok((self, work))
    }

    fn link(&mut self) -> Result<()> {
        let (linked, info) = self.parse().map_err(|issue| self.explain(issue))?;
        policy::check_linkage(self, &linked)?;
        cost::varyings(self, &linked)?;
        // wgpu infers the layout from resources actually used by either stage.
        // Match by binding number, even when an earlier texture is unused.
        let caster = linked
            .functions
            .iter()
            .find_map(|(h, f)| (f.name.as_deref() == Some("surface")).then_some(&info[h]));
        let mut used = vec![false; self.bindings.len()];
        let mut depth = 0u32;
        for (h, var) in linked.global_variables.iter() {
            if let Some(binding) = var.binding
                && binding.group == 2
            {
                used[binding.binding as usize] =
                    (0..linked.entry_points.len()).any(|i| !info.get_entry_point(i)[h].is_empty());
                if caster.is_some_and(|f| !f[h].is_empty()) {
                    depth |= 1 << binding.binding;
                }
            }
        }
        self.bindings.retain(|&(slot, _)| used[slot as usize]);
        // The inferred depth layout omits e.g. a ramp sampled only by light.
        // Keep the caster subset first. Edits still address binding numbers.
        if depth != 0 {
            self.bindings
                .sort_unstable_by_key(|&(slot, _)| depth & (1 << slot) == 0);
            self.depth_textures = depth.count_ones() as usize;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cartridge::{
        budget::Pool,
        shader::{encode, iter},
    };

    fn asset(body: &str, texture: u32) -> Vec<u8> {
        let text = format!(
            r#"version=1
domain="canvas"
source="""
{body}
"""
[parameters]
skip={{default={{texture2d=17}}}}
x={{default={{texture2d={texture}}}}}
y={{default={{texture2d=17}}}}
"#
        );
        encode(
            &[("hud".into(), "hud.toml".into())].into(),
            |_| Ok(text.clone()),
            [17, 18].into_iter(),
            1 << 20,
        )
        .unwrap()
        .0
    }

    #[test]
    fn canvas_hooks_match_the_full_link() {
        let read = "fn paint(p:vec2f)->vec4f{return ax_param_x(p);}";
        let vs = "fn canvas_vertex(v:Canvas)->Canvas{return Canvas(v.position,v.uv,paint(v.uv));}";
        let fs = "fn canvas_fragment(v:Canvas)->vec4f{return ax_param_y(v.uv);}";
        for (body, mask) in [
            (vs.to_string(), 2),
            (fs.to_string(), 4),
            (format!("{vs}\n{fs}"), 6),
        ] {
            let bytes = asset(&format!("{read}\n{body}"), 18);
            let b = Budgets::new(1 << 20);
            let shader = iter(&bytes).next().unwrap();
            let (src, work) = Source::new(shader, b"", &b).unwrap().check().unwrap();
            let mut reference = Source::new(shader, b"", &b).unwrap();
            let (module, info) = reference.parse().unwrap();
            let end = reference.text.len();
            reference.canvas_stages(work).unwrap();
            assert_eq!(
                policy::canvas_bindings(&reference, &module, &info, &reference.text[end..]),
                Some(mask)
            );
            reference.link().unwrap();
            assert_eq!(src.bindings, reference.bindings);
        }
    }

    #[test]
    fn canvas_reuse_requires_the_same_record_and_scratch() {
        let read = "fn canvas_fragment(v:Canvas)->vec4f{return ax_param_x(v.uv);}";
        let functions = (0..256)
            .map(|i| format!("fn extra{i}() {{}}\n"))
            .collect::<String>();
        for body in ["fn helper(){}", read, &format!("{functions}{read}")] {
            let bytes = asset(body, 18);
            let shader = iter(&bytes).next().unwrap();
            let b = Budgets::new(1 << 20);
            let mut entries = Vec::new();
            admit(&bytes, b"", &b, Some(&mut entries)).unwrap();
            let entry = CanvasAdmission::find(&entries, 0, shader).unwrap();
            let peak = b.usage(Pool::Temporary).peak;
            assert_eq!(b.usage(Pool::Temporary).live, 0);
            for changed in [asset(body, 17), asset(&format!("{body}\n// edit"), 18)] {
                assert!(
                    CanvasAdmission::find(&entries, 0, iter(&changed).next().unwrap()).is_none()
                );
            }
            assert!(CanvasAdmission::find(&entries, 1, shader).is_none());
            for prior in [None, Some(entry)] {
                let b = Budgets::new(peak);
                let run = || Source::new(shader, b"", &b)?.prepare(prior);
                let held = b.hold_temporary(1).unwrap();
                assert_eq!(run().err().unwrap().phase, "workspace");
                assert_eq!(b.usage(Pool::Temporary).live, 1);
                drop(held);
                let (src, work) = run().unwrap();
                assert_eq!(b.usage(Pool::Temporary).peak, peak);
                if work.active() {
                    assert_eq!(src.bindings, [(1, 18)]);
                }
            }
        }
    }
}
