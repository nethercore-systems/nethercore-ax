//! Offline cartridge export. Never evaluate project code.
use super::{
    IdError, Layout, MATCH_CONTRACT_VERSION, MAX_ID_BYTES, MAX_LAYOUTS, MAX_MODES,
    MAX_PACKAGED_BYTES,
    budget::{Budgets, Pool, RESIDENT_BYTES},
    check_id, check_packaged_size, codec, font, mesh, model,
    reader::check_text,
    scene, skin, valid_counts, valid_id, valid_sizes,
};
use crate::{
    game::Context,
    input::{Action, ActionKind, ActionSchema, controls::ButtonDefaults},
};
use sha2::{Digest, Sha256};
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    fmt,
    fs::{self, File},
    io::{self, Read},
    ops::Range,
    path::{Component, Path, PathBuf},
};
use toml_edit::{Array, Document, Item};

mod costs;
pub mod document;
mod gltf;
pub(super) mod materials;
pub use materials::bake;
pub(crate) use materials::transport::check_recipes;
pub use materials::transport::{Qualification, qualify};
mod memory;
pub use memory::import_memory;
use memory::workspace;
mod modules;
pub use modules::{AnalysisFile, SourceMap};
mod publication;
mod skies;
pub use skies::SkyReport;
mod streams;
pub use streams::{RecordingCost, SampleCost, SampleReport, StreamReport};
#[cfg(test)]
mod textures;
mod trackers;
pub use trackers::{Module, TrackerReport};
mod validate;
pub use validate::{DeclarationsCheck, ProjectCheck, validate};

/// Keep the field address separate from the human-readable CLI message.
#[derive(Debug)]
pub struct Diagnostic {
    pub shader: Option<Box<super::shader::ShaderIssue>>,
    pub code: &'static str,
    pub context: Option<&'static str>,
    pub record: Option<String>,
    pub field: Option<String>,
    pub detail: String,
}

impl Diagnostic {
    fn new(code: &'static str, detail: impl Into<String>) -> Self {
        Self {
            code,
            shader: None,
            context: None,
            record: None,
            field: None,
            detail: detail.into(),
        }
    }

    // Hash oversized keys and literals that would impersonate a digest.
    fn address(s: &str) -> Cow<'_, str> {
        let digest = s.strip_prefix("sha256:").is_some_and(|hex| {
            hex.len() == 64 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        });
        if s.len() > 255 || digest {
            Cow::Owned(format!("sha256:{:x}", Sha256::digest(s)))
        } else {
            Cow::Borrowed(s)
        }
    }

    pub(super) fn located(
        context: &'static str,
        record: Option<&str>,
        field: &str,
        detail: impl Into<String>,
    ) -> Self {
        Self {
            context: Some(context),
            record: record.map(|id| Self::address(id).into_owned()),
            field: Some(Self::address(field).into_owned()),
            ..Self::new("invalid", detail)
        }
    }

    pub(super) fn at(context: &'static str, id: &str, field: &str, why: &str) -> Self {
        let label = &field[..field.floor_char_boundary(255)];
        Self::located(context, Some(id), field, format!("{id}.{label:?}: {why}"))
    }

    /// Follow the same field address that Editor receives. For a missing
    /// member, point to the nearest enclosing key that actually exists.
    fn scene_span(&self, mut item: &Item) -> Option<Range<usize>> {
        let field = self.field.as_deref().unwrap_or_default();
        let id = self.record.as_deref().unwrap_or_default();
        let path: &[&str] = match self.context {
            Some("scene") => &[field],
            Some("fields") => &["fields", field],
            Some("records") => &["records", id],
            Some("record") => &["records", id, field],
            Some("properties") => &["records", id, "properties", field],
            _ => &[],
        };
        let mut span = item.span();
        for &part in path {
            let Some(table) = item.as_table_like() else {
                break;
            };
            let Some((key, child)) = table.iter().find(|(k, _)| Self::address(k) == part) else {
                break;
            };
            span = table
                .key(key)
                .and_then(|k| k.span())
                .or_else(|| child.span())
                .or(span);
            item = child;
        }
        span
    }
}

impl IdError {
    pub(super) fn describe(self, kind: &str, id: &str) -> String {
        let reason = match self {
            Self::Empty => "is empty".to_owned(),
            Self::TooLong => format!(
                "{:?}... ({} bytes)",
                &id[..id.floor_char_boundary(MAX_ID_BYTES)],
                id.len()
            ),
            Self::Character(i, c) => format!("{id:?}: {c:?} at position {i}"),
        };
        format!(
            "invalid {kind} ID {reason}. Use 1-{MAX_ID_BYTES} ASCII bytes matching [a-z][a-z0-9_-]*"
        )
    }
}

impl From<String> for Diagnostic {
    fn from(message: String) -> Self {
        Self::new("invalid", message)
    }
}

impl From<&str> for Diagnostic {
    fn from(message: &str) -> Self {
        Self::new("invalid", message)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    Models,
    Skies,
    Materials,
    Shaders,
    Fonts,
    Atlases,
    Samples,
    Streams,
    Trackers,
    Scene,
    Meshes,
    Code,
    Manifest,
    Container,
}

/// Compiler output is measured, never packaged.
#[derive(Debug)]
pub struct Report {
    pub project_bytes: usize,
    pub manifest_bytes: usize,
    pub original_source_bytes: usize,
    pub source_bytes: usize,
    pub compiled_bytes: usize,
    pub compressed_bytes: usize,
    pub meshes: Vec<MeshReport>,
    pub primitive_count: usize,
    pub model_bytes: usize,
    pub prepared_bytes: usize,
    pub model_stored: usize,
    pub atlas_bytes: usize,
    pub atlas_stored: usize,
    pub atlas_pixels: usize,
    atlases: Vec<AtlasCost>,
    shaders: costs::Group,
    materials: costs::Group,
    fonts: costs::Group,
    pub shader_bytes: usize,
    pub canvas_admission_bytes: usize,
    pub shader_stored: usize,
    pub material_bytes: usize,
    pub material_stored: usize,
    pub material_index: usize,
    /// Peak resident storage for generated layers, indices and one job in transit.
    pub generated_bytes: usize,
    pub material_upload: usize,
    pub font_bytes: usize,
    pub font_stored: usize,
    pub skies: SkyReport,
    pub scene_bytes: usize,
    pub scene_stored: usize,
    pub trackers: TrackerReport,
    pub streams: StreamReport,
    pub samples: SampleReport,
    pub final_bytes: usize,
}

#[derive(Debug)]
pub struct MeshReport {
    pub encoding: &'static str,
    pub id: String,
    pub source: String,
    pub warnings: Vec<String>,
    pub original: usize,
    pub packed: usize,
    pub stored: usize,
    pub resident: usize,
    pub animation_index_bytes: usize,
    pub planned_graphics: usize,
    groups: mesh::compact::group::Savings,
    packed_geometry: usize,
    animation: usize,
    images: mesh::ImageCosts,
    source_aliases: Vec<(String, String)>,
    model: Option<ModelReport>,
}

#[derive(Debug)]
struct ModelReport {
    primitives: usize,
    placements: usize,
    nodes: usize,
    directory: usize,
    prepared: usize,
}

impl MeshReport {
    // Geometry, inline rigs and texels share a Zstd frame. Only direct
    // the author to one category if the other inputs cannot explain half.
    fn remedy(&self, f: &mut impl fmt::Write) -> fmt::Result {
        let dominates = |bytes| self.packed + self.groups.omitted - bytes < self.stored / 2;
        let advice = if dominates(self.images.bytes) {
            "texture data dominates. Reduce map resolution or reuse images"
        } else if dominates(self.packed_geometry) {
            "remove unused vertices or simplify the mesh"
        } else if dominates(self.animation) {
            "review the rig and animation key counts"
        } else {
            "compare packed geometry, images and animation before reducing this asset"
        };
        write!(f, "\n{}: {advice}", self.source)?;
        for (channel, map) in &self.images.largest {
            let [w, h] = map.size;
            write!(
                f,
                "\n  largest {channel} map on part {}: {w}x{h} RGBA8 ({} bytes before compression)",
                map.part, map.bytes
            )?;
        }
        Ok(())
    }
}

impl Report {
    pub fn warnings(&self) -> impl Iterator<Item = &str> {
        self.meshes
            .iter()
            .flat_map(|mesh| mesh.warnings.iter().map(String::as_str))
    }

    pub fn resident_bytes(&self) -> usize {
        self.source_bytes
            + self.manifest_bytes
            + self.scene_bytes
            + self.atlas_bytes
            + self.font_bytes
            + self.shader_bytes
            + self.canvas_admission_bytes
            + self.material_bytes
            + self.material_index
            + self.generated_bytes
            + self.skies.directory
            + self.skies.pixels
            + self.trackers.resident
            + self.streams.resident
            + self.samples.resident
            + self
                .meshes
                .iter()
                .map(|m| m.resident + m.animation_index_bytes)
                .sum::<usize>()
            + self.model_bytes
            + self.prepared_bytes
            + mesh::directory_bytes(self.primitive_count)
    }

    pub fn planned_graphics(&self) -> usize {
        self.atlas_pixels
            + self.material_upload
            + self.skies.pixels
            + self
                .meshes
                .iter()
                .map(|m| m.planned_graphics)
                .sum::<usize>()
    }
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.write_project(f)?;
        write!(f, "{}{}{}", self.trackers, self.streams, self.samples)?;
        self.write_summary(f)
    }
}

impl Report {
    fn write_project(&self, f: &mut impl fmt::Write) -> fmt::Result {
        for warning in self.warnings() {
            writeln!(f, "warning {warning}")?;
        }
        writeln!(
            f,
            "code main.luau original={} compiled={} stored={}",
            self.original_source_bytes, self.compiled_bytes, self.compressed_bytes
        )?;
        if self.source_bytes != self.original_source_bytes {
            writeln!(f, "linked main.luau resident={}", self.source_bytes)?;
        }
        writeln!(
            f,
            "metadata ax.toml original={} compiled={} stored={}",
            self.project_bytes, self.manifest_bytes, self.manifest_bytes
        )?;
        if self.scene_bytes != 0 {
            writeln!(
                f,
                "scene ax.toml compiled={0} stored={1} resident={0}",
                self.scene_bytes, self.scene_stored
            )?;
        }
        if self.material_bytes != 0 {
            writeln!(
                f,
                "materials stored={} decoded={} prepared={} upload={}",
                self.material_stored,
                self.material_bytes,
                self.material_index,
                self.material_upload
            )?;
            self.materials.write(f, self.material_bytes)?;
            if self.generated_bytes != 0 {
                writeln!(
                    f,
                    "Generation needs {} more resident bytes at launch.",
                    self.generated_bytes
                )?;
            }
        }
        if self.shader_bytes != 0 {
            writeln!(
                f,
                "shaders (source, interface, defaults and metadata) stored={} resident={} canvas_admission_bytes={}",
                self.shader_stored,
                self.shader_bytes + self.canvas_admission_bytes,
                self.canvas_admission_bytes
            )?;
            self.shaders.write(f, self.shader_bytes)?;
        }
        if self.font_bytes != 0 {
            writeln!(
                f,
                "fonts stored={} resident={}",
                self.font_stored, self.font_bytes
            )?;
            self.fonts.write(f, self.font_bytes)?;
        }
        if self.atlas_bytes != 0 {
            writeln!(
                f,
                "atlases rgba8 stored={} resident={} planned_gpu={}",
                self.atlas_stored, self.atlas_bytes, self.atlas_pixels
            )?;
            for atlas in &self.atlases {
                writeln!(f, "{atlas}")?;
            }
        }
        if self.skies.stored != 0 {
            let s = &self.skies;
            writeln!(
                f,
                "skies srgb8-ggx original={} compiled={} stored={} resident={} planned_gpu={} sources=first-use compression=shared-zstd",
                s.original,
                s.pixels,
                s.stored,
                s.directory + s.pixels,
                s.pixels
            )?;
            for sky in &s.assets {
                writeln!(
                    f,
                    "sky id={} original={} compiled={} stored=shared faces={}{}",
                    sky.id,
                    sky.original,
                    sky.compiled,
                    sky.faces.join(","),
                    sky.owner
                        .map(|index| format!(" alias={}", s.assets[index].id))
                        .unwrap_or_default()
                )?;
            }
        }
        if self.model_bytes != 0 {
            writeln!(
                f,
                "models zstd stored={} resident={} prepared={}",
                self.model_stored,
                self.model_bytes + self.prepared_bytes,
                self.prepared_bytes
            )?;
        }
        for m in &self.meshes {
            let payload = m.resident;
            writeln!(
                f,
                "mesh {} id={} encoding={} original={} compiled={payload} stored={} resident={payload} planned_gpu={} packed={}",
                m.source, m.id, m.encoding, m.original, m.stored, m.planned_graphics, m.packed
            )?;
            for (name, owner) in &m.source_aliases {
                writeln!(f, "  image {name} source_alias={owner} original=shared")?;
            }
            let g = &m.groups;
            if g.groups != 0 {
                writeln!(
                    f,
                    "  mesh groups={} predicted={} parts={} aliases={} shared_frames={} independent={} saved={}",
                    g.groups,
                    g.predicted,
                    g.members,
                    g.aliases,
                    g.shared,
                    m.stored + g.saved,
                    g.saved
                )?;
            }
            if let Some(model) = &m.model {
                writeln!(
                    f,
                    "  model primitives={} placements={} nodes={} directory_decoded={} prepared={}",
                    model.primitives,
                    model.placements,
                    model.nodes,
                    model.directory,
                    model.prepared
                )?;
            }
            if m.animation_index_bytes != 0 {
                writeln!(f, "  animation index resident={}", m.animation_index_bytes)?;
            }
            // Keep simple, untextured props to one ledger line. Show the
            // complete breakdown for grouped models and on refusal.
            if self.final_bytes > MAX_PACKAGED_BYTES
                || m.images.bytes != 0
                || m.animation != 0
                || m.model.is_some()
            {
                let images = m.images.bytes;
                writeln!(
                    f,
                    "  before zstd geometry={} images={images} animation={} other={}",
                    m.packed_geometry,
                    m.animation,
                    m.packed + g.omitted - images - m.packed_geometry - m.animation
                )?;
                if g.omitted != 0 {
                    writeln!(f, "  less repeated part bodies={} before zstd", g.omitted)?;
                }
            }
        }
        Ok(())
    }

    /// Exact bytes before replacing each packed payload with its Zstd frame.
    /// Length fields and section digests occupy the same space in both totals.
    pub fn packed_bytes(&self) -> usize {
        let mut packed = self.final_bytes - self.compressed_bytes + self.source_bytes
            - self.scene_stored
            + self.scene_bytes
            - self.atlas_stored
            + self.atlas_bytes
            - self.font_stored
            + self.font_bytes
            - self.shader_stored
            + self.shader_bytes
            - self.material_stored
            + self.material_bytes;
        for m in &self.meshes {
            packed = packed - m.stored + m.packed;
        }
        if self.model_stored != 0 {
            packed = packed - self.model_stored + 4 + self.model_bytes + 32;
        }
        if self.skies.stored != 0 {
            packed = packed - self.skies.stored + 4 + self.skies.directory + self.skies.pixels + 32;
        }
        if self.streams.stored != 0 {
            packed = packed - self.streams.stored
                + self.streams.resident
                + 32
                + self.streams.index_tag();
        }
        for m in &self.trackers.assets {
            packed = packed - m.stored + m.compiled;
        }
        packed + self.trackers.grouped_headers - self.samples.payload_bytes
            + self
                .samples
                .assets
                .iter()
                .map(|s| s.compiled)
                .sum::<usize>()
    }

    // Count each stored section once. Asset rows within a section can be
    // aliases or share a compressed frame and cannot be added independently.
    fn sections(&self) -> [(Section, usize); 13] {
        [
            (Section::Models, self.model_stored),
            (Section::Skies, self.skies.stored),
            (Section::Materials, self.material_stored),
            (Section::Shaders, self.shader_stored),
            (Section::Fonts, self.font_stored),
            (Section::Atlases, self.atlas_stored),
            (Section::Samples, self.samples.stored),
            (Section::Streams, self.streams.stored),
            (Section::Trackers, self.trackers.stored),
            (Section::Scene, self.scene_stored),
            (Section::Meshes, self.meshes.iter().map(|m| m.stored).sum()),
            (Section::Code, self.compressed_bytes),
            (Section::Manifest, self.manifest_bytes),
        ]
    }

    fn container(&self) -> usize {
        self.final_bytes - self.sections().iter().map(|r| r.1).sum::<usize>()
    }

    /// Compact totals for the project ledger, separate from the size chart.
    pub fn write_totals(&self, f: &mut impl fmt::Write) -> fmt::Result {
        writeln!(
            f,
            "container={} resident={} upload={} packed={} compression=zstd",
            self.container(),
            self.resident_bytes(),
            self.planned_graphics(),
            self.packed_bytes()
        )?;
        let size = self.final_bytes;
        if size <= MAX_PACKAGED_BYTES {
            write!(f, "final={size} remaining={}", MAX_PACKAGED_BYTES - size)
        } else {
            write!(f, "final={size} over={}", size - MAX_PACKAGED_BYTES)
        }
    }

    fn chart(&self, f: &mut impl fmt::Write, totals: bool) -> fmt::Result {
        fn bar(bytes: usize, scale: usize) -> String {
            let cells = (bytes.min(scale) * 16 + scale / 2) / scale;
            format!("[{}{}]", "#".repeat(cells), ".".repeat(16 - cells))
        }
        let size = self.final_bytes;
        writeln!(
            f,
            "ROM size {} {size} / {MAX_PACKAGED_BYTES} B",
            bar(size, MAX_PACKAGED_BYTES)
        )?;
        if size > MAX_PACKAGED_BYTES {
            writeln!(f, "Over by {} B", size - MAX_PACKAGED_BYTES)?;
        } else {
            writeln!(f, "{} B free", MAX_PACKAGED_BYTES - size)?;
        }
        writeln!(f, "Stored bytes by category. Shared data counts once.")?;
        let mut sections = self.sections();
        sections.sort_by_key(|&(_, bytes)| std::cmp::Reverse(bytes));
        for (name, bytes) in sections
            .into_iter()
            .chain([(Section::Container, self.container())])
        {
            if bytes != 0 {
                writeln!(f, "{name:?} {} {bytes} B", bar(bytes, size))?;
            }
        }
        if totals {
            self.write_totals(f)?;
        }
        for (name, _) in sections
            .into_iter()
            .filter(|&(n, b)| b != 0 && n != Section::Manifest)
            .take(2)
        {
            match name {
                Section::Models => write!(
                    f,
                    "\nmodels: compare directory_decoded per file. Remove unused placements or simplify animation keys."
                )?,
                Section::Skies => {
                    if let Some(sky) = self.skies.assets.iter().max_by_key(|s| s.compiled) {
                        write!(
                            f,
                            "\nax.toml [skies.{}]: reduce face dimensions of the largest compiled sky or remove unused skies",
                            sky.id
                        )?;
                    }
                }
                Section::Materials => self.materials.advice(f)?,
                Section::Shaders => self.shaders.advice(f)?,
                Section::Fonts => self.fonts.advice(f)?,
                Section::Atlases => {
                    write!(
                        f,
                        "\nax.toml [atlases]: reduce atlas dimensions or remove unused sheets"
                    )?;
                    if let Some(a) = self.atlases.iter().max_by_key(|a| a.compiled) {
                        write!(
                            f,
                            "\n  largest sheet {} ({} bytes before compression)",
                            a.name, a.compiled
                        )?;
                    }
                }
                Section::Samples => {
                    if let Some(a) = self.samples.assets.iter().max_by_key(|a| a.stored) {
                        write!(
                            f,
                            "\n{}: shorten this sample, reduce sample_rate or put long recordings in [streams]",
                            a.name
                        )?;
                    }
                }
                Section::Streams => {
                    if let Some(a) = self
                        .streams
                        .assets
                        .iter()
                        .max_by_key(|a| a.packets + a.index)
                    {
                        write!(
                            f,
                            "\n{}: shorten the recording or reduce its bitrate",
                            a.name
                        )?;
                    }
                }
                Section::Trackers => {
                    if let Some(m) = self.trackers.assets.iter().max_by_key(|m| m.compiled) {
                        write!(f, "\n{}: trim unused module samples", m.name)?;
                    }
                }
                Section::Scene => write!(f, "\nax.toml: remove unused scene properties")?,
                Section::Meshes => {
                    if let Some(m) = self.meshes.iter().max_by_key(|m| m.stored) {
                        m.remedy(f)?;
                    }
                }
                Section::Code => write!(
                    f,
                    "\nmain.luau: remove unused text or generate large tables procedurally"
                )?,
                Section::Manifest | Section::Container => (),
            }
        }
        write!(
            f,
            "\nTry edits on a copy. Preview or listen, then compare exports."
        )
    }

    /// Workshop shows the chart and advice on their own page.
    pub fn write_budget(&self, f: &mut impl fmt::Write) -> fmt::Result {
        self.chart(f, false)
    }

    /// Keep the final size and compiler advice together on refusal.
    pub fn write_summary(&self, f: &mut impl fmt::Write) -> fmt::Result {
        self.chart(f, true)
    }
}

#[derive(Debug)]
struct AtlasCost {
    id: u32,
    name: String,
    source_alias: Option<String>,
    original: usize,
    compiled: usize,
}

impl fmt::Display for AtlasCost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "atlas {} id={} ", self.name, self.id)?;
        if let Some(owner) = &self.source_alias {
            write!(f, "source_alias={owner} original=shared")?;
        } else {
            write!(f, "original={}", self.original)?;
        }
        write!(f, " compiled={} stored=shared", self.compiled)
    }
}

/// An unpublished candidate may exceed the file or resident budget.
/// Display writes the complete compiler report used by the DevKit CLI.
pub struct Build {
    bytes: Vec<u8>,
    preview: Context,
    actions: Option<ActionSchema>,
    source_map: SourceMap,
    report: Report,
}

impl fmt::Display for Build {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.report.fmt(f)
    }
}

impl Build {
    /// Code, metadata and graphics. Audio categories have their own formatters.
    pub fn write_project(&self, f: &mut impl fmt::Write) -> fmt::Result {
        self.report.write_project(f)
    }

    pub fn report(&self) -> &Report {
        &self.report
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub fn manifest_version(&self) -> u16 {
        u16::from_le_bytes(self.bytes[6..8].try_into().unwrap())
    }

    /// The first smallest layout in ROM order with a repeatable preview seed.
    pub fn preview(&self) -> &Context {
        &self.preview
    }

    /// The ordered declarations used to write this exact ROM. An absent
    /// schema differs from an explicitly empty action list.
    pub fn actions(&self) -> Option<&ActionSchema> {
        self.actions.as_ref()
    }

    /// Local source locations for this exact linked entry.
    pub fn source_map(&self) -> &SourceMap {
        &self.source_map
    }

    /// The caller chooses the destination, never the manifest. Stage beside it so
    /// a single rename commits the result; never delete the previous ROM first.
    pub fn publish(&self, output: &Path) -> Result<(), String> {
        self.publish_after(output, || Ok(()))
    }

    /// Recheck a live source project after staging and before the atomic rename.
    pub fn publish_after(
        &self,
        output: &Path,
        verify: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        check_packaged_size(&self.bytes).map_err(|e| e.to_string())?;
        // Check a fresh installation before opening the output.
        let budgets = Budgets::new(0);
        let _resident = budgets
            .reserve(Pool::Resident, self.report.resident_bytes())
            .map_err(|_| "resident budget exceeded; reduce decoded assets")?;
        let _graphics = budgets
            .reserve(Pool::PlannedGraphics, self.report.planned_graphics())
            .map_err(|_| "planned graphics budget exceeded; simplify the mesh")?;
        publication::output_file(output)?;
        publication::replace(output, &self.bytes, true, |s| s, verify)
    }
}

fn file_stem(stem: &str) -> bool {
    valid_id(stem) && !super::device_name(stem)
}

fn filename(name: &str, extensions: &[&str]) -> bool {
    name.split_once('.')
        .is_some_and(|(stem, suffix)| file_stem(stem) && extensions.contains(&suffix))
}

// Check the authored spelling before Path normalizes separators and dot segments.
pub(super) fn asset_path(name: &str, extensions: &[&str]) -> bool {
    let mut parts = name.rsplit('/');
    filename(parts.next().unwrap(), extensions) && parts.all(file_stem)
}

fn source_folder(root: &Path, relative: &Path) -> Result<PathBuf, &'static str> {
    let mut path = root.to_path_buf();
    for component in relative.components() {
        let Component::Normal(name) = component else {
            return Err("invalid source folder");
        };
        path.push(name);
        if !path
            .symlink_metadata()
            .is_ok_and(|m| m.is_dir() && !reparse(&m))
        {
            return Err("restore the project folder or update ax.toml; links are not allowed");
        }
    }
    Ok(path)
}

/// Read at most limit + 1 bytes so callers can reject oversized inputs.
/// Use a logical label, never the host path, in Workshop and CLI diagnostics.
pub fn read_input(path: &Path, label: impl fmt::Display, limit: usize) -> Result<Vec<u8>, String> {
    with_input(path, label, |file| buffer_input(file, limit))
}

// Allocate for the open file, never for the grant. A short read or growth
// within the grant is a changed input, not an invitation to keep buffering.
fn buffer_input(file: File, limit: usize) -> io::Result<Vec<u8>> {
    let len = usize::try_from(file.metadata()?.len()).unwrap_or(usize::MAX);
    let size = len.min(limit.saturating_add(1));
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(size.saturating_add(1))
        .map_err(|_| io::ErrorKind::OutOfMemory)?;
    let read = size.saturating_add(1).min(limit.saturating_add(1));
    file.take(read as u64).read_to_end(&mut bytes)?;
    if bytes.len() != size {
        return Err(io::Error::other("file changed during import"));
    }
    Ok(bytes)
}

/// Same file checks and extra byte as read_input, without retaining the file.
pub fn hash_input(
    path: &Path,
    label: impl fmt::Display,
    limit: usize,
) -> Result<(u64, sha2::digest::Output<Sha256>), String> {
    hash_until(path, label, limit, || false)
}

/// Like `hash_input`, checking for cancellation before each block.
pub fn hash_until(
    path: &Path,
    label: impl fmt::Display,
    limit: usize,
    cancelled: impl Fn() -> bool,
) -> Result<(u64, sha2::digest::Output<Sha256>), String> {
    with_input(path, label, |file| hash_file(&file, limit, cancelled))
}

fn hash_file(
    file: &File,
    limit: usize,
    cancelled: impl Fn() -> bool,
) -> io::Result<(u64, sha2::digest::Output<Sha256>)> {
    // Large local projects may live across a filesystem bridge. Keep one
    // read in flight and check for cancellation between blocks.
    let mut input = file.take((limit as u64).saturating_add(1));
    let mut block = vec![0; limit.saturating_add(1).min(256 << 10)];
    let mut hash = Sha256::new();
    let mut len = 0;
    loop {
        if cancelled() {
            return Err(io::Error::other("cancelled"));
        }
        match input.read(&mut block) {
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
            Ok(0) => return Ok((len, hash.finalize())),
            Ok(n) => {
                len += n as u64;
                hash.update(&block[..n]);
            }
        }
    }
}

fn input_error(label: &dyn fmt::Display, error: io::Error) -> String {
    // Put the cause and next step first: Workshop may show only 36 characters.
    let action = match error.kind() {
        io::ErrorKind::NotFound => "missing; restore file or correct its path",
        io::ErrorKind::PermissionDenied => "denied; check access",
        #[cfg(windows)]
        _ if error.raw_os_error()
            == Some(windows_sys::Win32::Foundation::ERROR_SHARING_VIOLATION as i32) =>
        {
            "locked; close file"
        }
        _ => "read failed; retry or check file access",
    };
    format!("{label}: {action} ({error})")
}

fn with_input<T>(
    path: &Path,
    label: impl fmt::Display,
    read: impl FnOnce(File) -> io::Result<T>,
) -> Result<T, String> {
    let read_error = |error: io::Error| input_error(&label, error);
    let meta = path.symlink_metadata().map_err(read_error)?;
    if !meta.is_file() || reparse(&meta) {
        let action = if meta.is_dir() {
            "folder; check path (regular file required)"
        } else {
            "use a regular file, not a link"
        };
        return Err(format!("{label}: {action}"));
    }
    let file = File::open(path).map_err(read_error)?;
    document::opened(path, &file);
    read(file).map_err(read_error)
}

fn source_path(project: &Path, name: &str) -> Result<PathBuf, Diagnostic> {
    let path = Path::new(name);
    let folder = source_folder(project, path.parent().ok_or("Invalid source path")?)
        .map_err(|why| Diagnostic::new("io", format!("{name}:1: {why}")))?;
    Ok(folder.join(path.file_name().ok_or("Invalid source path")?))
}

fn artwork_file(project: &Path, name: &str, kind: &str, cap: usize) -> Result<Vec<u8>, Diagnostic> {
    read_sized(project, name, 0..=cap, Default::default(), |_| {
        Diagnostic::new(
            "limit",
            format!(
                "{name}: input exceeds {kind} allowance of {cap} bytes (at least {} bytes); reduce source size",
                cap + 1
            ),
        )
    })
}

fn read_sized(
    project: &Path,
    name: &str,
    sizes: std::ops::RangeInclusive<usize>,
    work: document::Work,
    wrong_size: impl FnOnce(usize) -> Diagnostic,
) -> Result<Vec<u8>, Diagnostic> {
    let path = source_path(project, name)?;
    // Reject a known mismatch before buffering. Check again after reading
    // in case the file changed between the metadata and the last byte.
    let bytes = with_input(&path, format_args!("{name}:1"), |file| {
        let bound = (*sizes.end() as u64).saturating_add(1);
        let len = file.metadata()?.len().min(bound) as usize;
        if !sizes.contains(&len) {
            return Ok(Err(len));
        }
        work.reserve(len).map_err(io::Error::other)?;
        let bytes = buffer_input(file, len)?;
        if bytes.len() != len {
            return Err(io::Error::other("file changed during import"));
        }
        Ok(Ok(bytes))
    })
    .map_err(|detail| Diagnostic::new("io", detail))?
    .map_err(wrong_size)?;
    document::observe(project, name, &bytes)?;
    Ok(bytes)
}

fn utf8(name: &str, bytes: Vec<u8>) -> Result<String, Diagnostic> {
    String::from_utf8(bytes)
        .map_err(|_| Diagnostic::new("io", format!("{name}:1: expected readable UTF-8 text")))
}

fn mesh_json(project: &Path, name: &str, cap: usize) -> Result<String, Diagnostic> {
    utf8(name, artwork_file(project, name, "JSON", cap)?)
}

fn limited_input(project: &Path, name: &str, limit: usize) -> Result<String, Diagnostic> {
    let bytes = read_sized(project, name, 0..=limit, Default::default(), |_| {
        Diagnostic::new("limit", format!("{name}: input exceeds host allowance"))
    })?;
    utf8(name, bytes)
}

#[derive(PartialEq)]
struct Sheet {
    id: u32,
    name: String,
    // Smallest sheet containing all declared glyphs, across every face.
    extent: [u32; 2],
}

#[derive(Default)]
struct ShaderBlock {
    bytes: Vec<u8>,
    canvas_count: usize,
    costs: costs::Group,
}

fn pack_shaders(
    project: &Path,
    manifest: &[u8],
    files: &std::collections::BTreeMap<String, String>,
    atlases: &[Sheet],
    limit: usize,
) -> Result<(ShaderBlock, bool), Diagnostic> {
    if files.is_empty() {
        return Ok((ShaderBlock::default(), false));
    }
    let mut sizes = Vec::new();
    let (bytes, canvas_count) = super::shader::encode(
        files,
        |path| {
            let text = limited_input(project, path, limit).map_err(|e| e.detail)?;
            sizes.push(text.len());
            Ok(text)
        },
        atlases.iter().map(|s| s.id),
        workspace().min(RESIDENT_BYTES),
    )
    .map_err(|e| Diagnostic::new("shaders", format!("ax.toml [shaders]: {e}")))?;
    let surface = super::shader::admit(&bytes, manifest, &Budgets::new(workspace()), None)
        .map_err(|mut error| {
            if error.phase != "workspace"
                && let Ok(file) = limited_input(project, &error.file, limit)
            {
                error.locate(&file);
            }
            Diagnostic {
                shader: Some(error.clone()),
                ..Diagnostic::located("shaders", Some(&error.shader), "source", error.to_string())
            }
        })?;
    let costs = costs::shaders(files, sizes, &bytes);
    Ok((
        ShaderBlock {
            bytes,
            costs,
            canvas_count,
        },
        surface,
    ))
}

fn pack_atlases(
    project: &Path,
    inputs: &[Sheet],
    limit: usize,
    mut output: Option<(&mut Vec<u8>, &mut Vec<AtlasCost>)>,
) -> Result<usize, Diagnostic> {
    let mut total = 0;
    let memory = workspace();
    for Sheet { id, name, extent } in inputs {
        let bytes = artwork_file(project, name, "atlas", limit)?;
        let mut grid = None;
        let workspace = memory.saturating_sub(total);
        let pixels = gltf::png::decode(
            &bytes,
            &mut grid,
            workspace,
            RESIDENT_BYTES.saturating_sub(total),
        )
        .map_err(|e| format!("{name}: {e}"))?;
        let [w, h] = grid.unwrap();
        if extent[0] > w || extent[1] > h {
            return Err(Diagnostic::new(
                "fonts",
                format!(
                    "ax.toml [fonts] uses pixels outside atlas {id} ({name}, {w}x{h}). Glyphs need at least {}x{}.",
                    extent[0], extent[1]
                ),
            ));
        }
        let compiled = pixels.as_flattened().len();
        let cost = AtlasCost {
            id: *id,
            source_alias: None,
            name: name.clone(),
            original: bytes.len(),
            compiled,
        };
        total += 12 + compiled;
        if total > RESIDENT_BYTES || w.max(h) > u16::MAX.into() {
            let reason = if total > RESIDENT_BYTES {
                format!(
                    "decoded atlas block={total} over={}",
                    total - RESIDENT_BYTES
                )
            } else {
                format!("atlas block={total} dimensions={w}x{h} limit=65535")
            };
            return Err(Diagnostic::new(
                "limit",
                format!("{id}: reduce atlas dimensions.\n{reason}\n{cost}"),
            ));
        }
        if let Some((out, costs)) = &mut output {
            costs.push(cost);
            out.extend([*id, w, h].into_iter().flat_map(u32::to_le_bytes));
            out.extend_from_slice(pixels.as_flattened());
        }
    }
    Ok(total)
}

pub fn build(project: &Path) -> Result<Build, String> {
    build_with_limit(project, usize::MAX)
}

/// The host grants code, document and media reads separately. None of
/// these allowances changes the cartridge or the runtime's memory pools.
#[derive(Clone, Copy)]
pub struct SourceLimits {
    pub input_bytes: usize,
    pub code_bytes: usize,
    pub extra_media: usize,
    /// One mesh and its sidecars, or one sky face or atlas.
    pub artwork_bytes: usize,
    /// Streaming PCM can be larger than the buffered media allowance.
    pub pcm_bytes: usize,
}

impl From<usize> for SourceLimits {
    fn from(input_bytes: usize) -> Self {
        Self {
            input_bytes,
            code_bytes: input_bytes,
            extra_media: 0,
            artwork_bytes: input_bytes,
            pcm_bytes: input_bytes,
        }
    }
}

impl SourceLimits {
    // File grants are maxima for simultaneous input, not a tally of files
    // already processed. Never buffer more than the host can currently grant.
    fn bounded(mut self) -> Self {
        let memory = workspace();
        self.input_bytes = self.input_bytes.min(memory);
        self.code_bytes = self.code_bytes.min(memory);
        self.artwork_bytes = self.artwork_bytes.min(memory);
        self.extra_media = self.extra_media.min(memory - self.input_bytes);
        self
    }

    pub fn media_bytes(self) -> usize {
        self.input_bytes.saturating_add(self.extra_media)
    }
}

/// Apply the host's input allowance in addition to format and compiler limits.
pub fn build_with_limit(project: &Path, limits: impl Into<SourceLimits>) -> Result<Build, String> {
    let limits = limits.into().bounded();
    let limit = limits.input_bytes;
    let config = limited_input(project, "ax.toml", limit).map_err(|e| e.detail)?;
    build_document(project, limits, &config)
}

// The explicit Editor command can check its complete candidate before saving.
// All code, asset and ROM checks are the same as for a saved project.
fn build_document(project: &Path, limits: SourceLimits, config: &str) -> Result<Build, String> {
    let limit = limits.input_bytes;
    let Declarations {
        preview,
        actions,
        schema,
        manifest,
        trackers,
        streams,
        atlases,
        shaders,
        fonts,
        skies,
        mesh,
        scene,
        mut materials,
        ..
    } = encode_manifest(config).map_err(|e| e.detail)?;
    let (source, original_source_bytes, compiled_bytes, source_map) =
        modules::link(project, limits.code_bytes, None)?;
    let word = |n| {
        u32::try_from(n)
            .map(u32::to_le_bytes)
            .map_err(|_| "section not representable in development envelope")
    };
    let source_bytes = source.len();
    let expanded = word(source_bytes)?;
    let mut compressed = Vec::new();
    codec::encode(&mut compressed, &[source.as_bytes()])?;
    drop(source);
    let mut audio = Vec::new();
    let mut modules = Vec::new();
    let mut effects = Vec::new();
    let (streams, samples) = streams::process(
        project,
        &streams,
        limits,
        Some((&mut audio, &mut effects)),
        document::Work::default(),
    )
    .map_err(|e| e.detail)?;
    let trackers = trackers::pack(project, trackers, limits.media_bytes(), &mut modules)?;
    let artwork = limits.artwork_bytes;
    let mut environments = Vec::new();
    let skies =
        skies::pack(project, &skies, artwork, Some(&mut environments)).map_err(|e| e.detail)?;
    let mut sheets = Vec::new();
    let mut costs = Vec::new();
    let atlas_bytes = pack_atlases(project, &atlases, artwork, Some((&mut sheets, &mut costs)))
        .map_err(|e| e.detail)?;
    let png_owners = costs::png_owners(&skies, &mut costs);

    let generated = materials.verified(project, config, limits);
    if let Err(reason) = &generated
        && let Some(issue) = materials.load_issue(reason)
    {
        return Err(issue.detail);
    }
    let baked = materials
        .baked(project, config, limits)
        .map_err(|e| e.detail)?;
    let products: materials::Products = baked
        .iter()
        .map(|(id, product)| (id.clone(), product.layers.as_slice()))
        .collect();
    let mut meshes = Vec::new();
    let mut primitives = Vec::new();
    let mut directory = Vec::new();
    let mut images = mesh::ImageBank::default();
    let mut uniforms = Vec::new();
    // The shader can be selected by any placement. Check once before import
    // but keep the original mesh and material diagnostic order.
    let shaders = pack_shaders(project, &manifest, &shaders, &atlases, limit);
    let surface = matches!(shaders, Ok((_, true)));
    for input in mesh {
        let mut usage = materials.targets.get_mut(&input.id);
        if let Some(usage) = &mut usage
            && let Some(issue) = usage.unavailable.take()
        {
            return Err(input
                .unavailable(
                    project,
                    artwork,
                    MeshTargets {
                        slots: &usage.slots,
                        surface,
                    },
                    issue,
                )
                .detail);
        }
        if usage.is_some() {
            uniforms.resize(primitives.len(), false);
        }
        let (mut report, external) = input
            .export(
                project,
                artwork,
                &mut primitives,
                &mut directory,
                &mut images,
                (usage, &mut uniforms, surface),
            )
            .map_err(|e| e.detail)?;
        // Mesh folders are unique. Only the atlas and sky sections can
        // already own one of this glTF's external image files.
        for (name, bytes) in external {
            let path = input.relative(&name);
            if let Some(owner) = png_owners.get(path.as_str()) {
                report.source_aliases.push((path, owner.clone()));
            } else {
                report.original = report
                    .original
                    .checked_add(bytes)
                    .ok_or("source size overflow")?;
            }
        }
        meshes.push(report);
    }

    // Choose groups only after the last asset has contributed its parts.
    let group_workspace = super::reader::group_workspace(primitives.len());
    let mut parts = primitives.as_mut_slice();
    for report in &mut meshes {
        let n = report.model.as_ref().map_or(1, |model| model.primitives);
        let (asset, rest) = parts.split_at_mut(n);
        report.groups = mesh::compact::group::optimize(asset, group_workspace);
        report.stored -= report.groups.saved;
        report.packed = report.packed + report.groups.metadata() - report.groups.omitted;
        parts = rest;
    }
    debug_assert!(parts.is_empty());

    let generated = generated?;
    let finishes = materials.pack(products, &generated, primitives.len(), &mut images)?;
    let mut material_costs = costs::Group::default();
    let mut material_pixels = codec::pixels::Plan::default();
    let mut material_index = 0;
    let mut generated_bytes = 0;
    let mut material_upload = images.costs.bytes;
    if !finishes.is_empty() {
        let ids: Vec<_> = meshes
            .iter()
            .flat_map(|m| {
                std::iter::repeat_n(
                    m.id.as_str(),
                    m.model.as_ref().map_or(1, |model| model.primitives),
                )
            })
            .collect();
        let budgets = Budgets::new(workspace());
        let plan =
            super::reader::MaterialPlan::read(&finishes, &scene, &directory, &ids, &budgets, 0)
                .map_err(|e| format!("ax.toml [materials]: {e}"))?;
        plan.plan_images(&finishes, &mut material_pixels);
        material_costs = costs::materials(&finishes, &plan, &ids, &baked, &generated);
        material_index = plan.index_bytes();
        generated_bytes = plan.generated_resident;
        material_upload +=
            plan.uniform_bytes(&finishes, |part| uniforms[part]) + plan.generated_upload;
    }
    let mut bytes = codec::MAGIC.to_vec();
    let (
        ShaderBlock {
            bytes: shader_data,
            canvas_count,
            costs: shader_costs,
        },
        _,
    ) = shaders.map_err(|e| e.detail)?;
    let envelope: u16 = if !finishes.is_empty() {
        14
    } else if !shader_data.is_empty() {
        13
    } else if !fonts.is_empty() {
        12
    } else if !environments.is_empty() {
        11
    } else if !effects.is_empty() {
        10
    } else if !directory.is_empty() {
        9
    } else if !atlases.is_empty() {
        8
    } else if meshes.len() > 1 {
        7
    } else if !audio.is_empty() {
        6
    } else if !modules.is_empty() {
        5
    } else if !scene.is_empty() {
        4
    } else if !meshes.is_empty() {
        3
    } else {
        2
    };
    bytes.extend(envelope.to_le_bytes());
    bytes.extend(schema.to_le_bytes());
    bytes.extend(word(manifest.len())?);
    bytes.extend(word(compressed.len())?);
    bytes.extend_from_slice(&manifest);
    bytes.extend(expanded);
    bytes.extend_from_slice(&compressed);

    let material_stored = if envelope >= 14 {
        codec::write_section(
            &mut bytes,
            &finishes,
            (images.costs.bytes != 0).then_some(&material_pixels),
        )?
    } else {
        0
    };
    let shader_stored = if envelope >= 13 {
        codec::section(&mut bytes, &shader_data)?
    } else {
        0
    };
    let font_stored = if envelope >= 12 {
        codec::section(&mut bytes, &fonts)?
    } else {
        0
    };
    if envelope >= 11 {
        bytes.extend(word(environments.len())?);
        bytes.extend(environments);
        if effects.is_empty() {
            bytes.extend([0; 4]);
        }
    }
    bytes.extend(effects);
    if envelope >= 7 && audio.is_empty() {
        bytes.extend([0; 4]);
    }
    bytes.extend(audio);
    if envelope >= 6 && modules.is_empty() {
        bytes.extend([0; 4]);
    }
    bytes.extend(modules);
    let scene_stored = if envelope >= 4 {
        codec::section(&mut bytes, &scene)?
    } else {
        0
    };
    let atlas_stored = if envelope >= 8 {
        let mut atlas_pixels = codec::pixels::Plan::default();
        let mut rest = sheets.as_slice();
        while !rest.is_empty() {
            let sheet = super::reader::atlas(&mut rest).ok_or("invalid packed atlas")?;
            atlas_pixels.push(sheets.len() - rest.len() - sheet.pixels.len(), sheet.size);
        }
        codec::write_section(&mut bytes, &sheets, Some(&atlas_pixels))?
    } else {
        0
    };
    drop(sheets);
    let primitive_count = primitives.len();
    if envelope >= 7 {
        bytes.extend(word(primitive_count)?);
    }
    for section in primitives {
        if envelope >= 7 {
            bytes.extend(word(section.len())?);
        }
        bytes.extend(section);
    }
    let model_bytes = directory.len();
    let at = bytes.len();
    if !directory.is_empty() {
        bytes.extend(word(model_bytes)?);
        codec::encode(&mut bytes, &[&directory])?;
        bytes.extend(Sha256::digest(&bytes[at..]));
    }
    let model_stored = bytes.len() - at;
    let report = Report {
        skies,
        atlas_bytes,
        atlas_stored,
        shaders: shader_costs,
        materials: material_costs,
        fonts: costs::fonts(&fonts),
        shader_stored,
        shader_bytes: shader_data.len(),
        canvas_admission_bytes: canvas_count * size_of::<super::shader::CanvasAdmission>(),
        material_stored,
        material_bytes: finishes.len(),
        material_index,
        generated_bytes,
        material_upload,
        font_stored,
        font_bytes: fonts.len(),
        scene_stored,
        primitive_count,
        model_bytes,
        prepared_bytes: meshes
            .iter()
            .filter_map(|m| m.model.as_ref())
            .map(|m| m.prepared)
            .sum(),
        model_stored,
        atlases: costs,
        atlas_pixels: atlas_bytes - 12 * atlases.len(),
        project_bytes: config.len(),
        manifest_bytes: manifest.len(),
        original_source_bytes,
        source_bytes,
        compiled_bytes,
        compressed_bytes: compressed.len(),
        scene_bytes: scene.len(),
        streams,
        samples,
        trackers,
        meshes,
        final_bytes: bytes.len(),
    };
    Ok(Build {
        bytes,
        preview,
        actions,
        source_map,
        report,
    })
}

type ExternalImages = BTreeMap<String, usize>;

struct Imported {
    external: ExternalImages,
    parts: Vec<mesh::Source>,
    model: Option<model::Source>,
    opaque: BTreeSet<u32>,
    warnings: Vec<String>,
}

impl Imported {
    // One index per logical asset, including rigs shared by many primitives.
    fn animation_index_bytes(&self) -> usize {
        use super::Tracks;
        let rig = match &self.model {
            Some(model) => match &model.rig {
                Some(rig) => rig,
                None => {
                    let channels = model.nodes.iter().map(|n| n.channels.len()).sum();
                    return Tracks::storage(0, model.clips.len(), channels);
                }
            },
            None => match self.parts.first().and_then(|m| m.skin.as_ref()) {
                Some(skin::Binding::Inline(rig)) => rig,
                _ => return 0,
            },
        };
        let channels = rig.joints.iter().map(|j| j.channels.len()).sum();
        let clips = rig.names.as_ref().map_or(1, Vec::len);
        Tracks::storage(rig.joints.len(), clips, channels)
    }
}

#[derive(PartialEq)]
struct MeshInput {
    retain: bool,
    id: String,
    folder: Option<String>,
    source: &'static str,
    variant: Option<gltf::VariantChoice>,
}

#[derive(Clone, Copy)]
struct MeshTargets<'a> {
    slots: &'a materials::Targets,
    surface: bool,
}

fn reparse(_meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        _meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        false
    }
}

impl MeshInput {
    fn name(&self) -> String {
        self.relative(self.source)
    }

    fn relative(&self, name: &str) -> String {
        match &self.folder {
            Some(folder) => format!("{folder}/{name}"),
            None => name.to_owned(),
        }
    }
    fn load(
        &self,
        root: &Path,
        limit: usize,
        targets: MeshTargets<'_>,
    ) -> Result<(Imported, usize), Diagnostic> {
        let dir;
        let root = if let Some(folder) = &self.folder {
            dir = source_folder(root, Path::new(folder))
                .map_err(|why| format!("{}: {why}", self.name()))?;
            dir.as_path()
        } else {
            root
        };
        let (mut input, bytes) = self.read(root, limit, targets).map_err(|mut e| {
            if let Some(folder) = &self.folder {
                e.detail = format!("{folder}/{}", e.detail);
            }
            e
        })?;
        let slots = input.model.as_ref().map_or(1, |m| m.materials.len().max(1));
        if let Some((&slot, _)) = targets.slots.last_key_value()
            && slot as usize > slots
        {
            return Err(format!("{}: material slot is absent ({slot})", self.name()).into());
        }
        for warning in &mut input.warnings {
            *warning = format!("{}: {warning}", self.name());
        }
        Ok((input, bytes))
    }

    fn read(
        &self,
        root: &Path,
        limit: usize,
        targets: MeshTargets<'_>,
    ) -> Result<(Imported, usize), Diagnostic> {
        if matches!(self.source, gltf::NAME | gltf::GLB) {
            gltf::load(root, self, limit, targets)
        } else {
            let text = mesh_json(root, self.source, limit)?;
            let part = mesh::json(&text)?;
            if targets.slots.contains_key(&1) && part.surface.is_none() {
                return Err(
                    "mesh.json: material slot 1 requires a surface with UVs and tangents".into(),
                );
            }
            Ok((
                Imported {
                    external: ExternalImages::new(),
                    parts: vec![part],
                    model: None,
                    opaque: BTreeSet::new(),
                    warnings: Vec::new(),
                },
                text.len(),
            ))
        }
    }

    // The binding remains editable even without a verified product. Give
    // authors the source diagnostics they can act on now, in the same pass.
    fn unavailable(
        &self,
        root: &Path,
        limit: usize,
        targets: MeshTargets<'_>,
        mut issue: Diagnostic,
    ) -> Diagnostic {
        if let Err(cause) = self.prepare(root, limit, targets) {
            issue.detail.push_str(&format!(" {}", cause.detail));
        }
        issue
    }

    fn prepare(
        &self,
        root: &Path,
        limit: usize,
        targets: MeshTargets<'_>,
    ) -> Result<Prepared, Diagnostic> {
        let (input, _) = self.load(root, limit, targets)?;
        let error = |why| format!("{}: {why}", self.name());
        let mut directory = Vec::new();
        if let Some(model) = input.model {
            model
                .encode(0, input.parts.len(), &mut directory)
                .map_err(error)?;
        }
        let mut parts = Vec::new();
        let mut images = mesh::ImageBank::default();
        for geometry in input.parts {
            parts.push(
                mesh::prepare(&self.id, geometry, parts.len(), &mut images)
                    .map_err(error)?
                    .0,
            );
        }
        Ok(Prepared {
            parts,
            directory,
            warning: input.warnings.into_iter().next(),
        })
    }

    fn export(
        &self,
        root: &Path,
        limit: usize,
        sections: &mut Vec<Vec<u8>>,
        directory: &mut Vec<u8>,
        images: &mut mesh::ImageBank,
        (usage, uniforms, surface): (Option<&mut materials::Usage>, &mut Vec<bool>, bool),
    ) -> Result<(MeshReport, ExternalImages), Diagnostic> {
        let plain = materials::Targets::new();
        let slots = usage.as_ref().map_or(&plain, |u| &u.slots);
        let (input, original) = self.load(root, limit, MeshTargets { slots, surface })?;
        let error = |why| format!("{}: {why}", self.name());
        let animation_index_bytes = input.animation_index_bytes();
        if let Some(usage) = usage {
            usage.opaque = input.opaque;
            for (i, part) in input.parts.iter().enumerate() {
                let owner = input
                    .model
                    .as_ref()
                    .and_then(|m| m.paints[i].checked_sub(1));
                let material = part
                    .material
                    .or_else(|| owner.and_then(|index| input.parts[index as usize].material));
                uniforms.push(material.is_some_and(|m| m.needs_uniform()));
            }
        }
        let model_report = if let Some(model) = input.model {
            let rigid = model.rig.is_none();
            let placements = if rigid {
                model.nodes.iter().filter(|node| node.count > 0).count()
            } else if model.placements.is_empty() {
                1
            } else {
                model.placements.len()
            };
            let nodes = model
                .rig
                .as_ref()
                .map_or(model.nodes.len(), |rig| rig.joints.len());
            let prepared = if rigid {
                model.nodes.len() * size_of::<model::Rest>()
            } else {
                0
            };
            let start = directory.len();
            model
                .encode(sections.len(), input.parts.len(), directory)
                .map_err(error)?;
            Some(ModelReport {
                primitives: input.parts.len(),
                placements,
                nodes,
                directory: directory.len() - start,
                prepared,
            })
        } else {
            None
        };
        let mut report = MeshReport {
            encoding: "model",
            id: self.id.clone(),
            source: self.name(),
            warnings: input.warnings,
            original,
            packed: 0,
            stored: 0,
            resident: 0,
            animation_index_bytes,
            planned_graphics: 0,
            groups: Default::default(),
            packed_geometry: 0,
            animation: 0,
            images: Default::default(),
            source_aliases: Vec::new(),
            model: model_report,
        };
        for geometry in input.parts {
            let (bytes, cost) =
                mesh::encode(&self.id, geometry, sections.len(), images).map_err(error)?;
            let payload = bytes.len() - mesh::CHECKSUM;
            let record = mesh::compact::Record::parse(&bytes[..payload]).map_err(error)?;
            let (encoding, resident) = (record.encoding(), record.resident);
            if report.model.is_none() {
                report.encoding = encoding;
            }
            report.packed_geometry += record.packed_geometry_bytes();
            report.packed += record.packed_len(bytes.len());
            report.stored += bytes.len();
            report.resident += resident;
            report.planned_graphics += cost.upload;
            report.animation += cost.animation;
            sections.push(bytes);
        }
        report.images = std::mem::take(&mut images.costs);
        Ok((report, input.external))
    }
}

struct Prepared {
    parts: Vec<Vec<u8>>,
    directory: Vec<u8>,
    warning: Option<String>,
}

struct Declarations {
    preview: Context,
    skies: skies::Inputs,
    atlases: Vec<Sheet>,
    shaders: std::collections::BTreeMap<String, String>,
    fonts: Vec<u8>,
    trackers: trackers::Inputs,
    streams: streams::Inputs,
    actions: Option<ActionSchema>,
    schema: u16,
    manifest: Vec<u8>,
    mesh: Vec<MeshInput>,
    scene: Vec<u8>,
    fields: scene::Schema,
    materials: materials::Catalog,
}

fn manifest_line(text: &str, span: Option<Range<usize>>) -> usize {
    let at = span.map_or(0, |range| range.start);
    1 + text.as_bytes()[..at]
        .iter()
        .filter(|&&b| b == b'\n')
        .count()
}

// The document's asset lookup has one namespace. Use the parsed keys for
// both locations, including quoted keys and the original root mesh form.
fn check_asset_ids(
    text: &str,
    root: &toml_edit::Table,
    mesh: Option<&str>,
) -> Result<(), Diagnostic> {
    let tables = [
        "meshes", "models", "trackers", "streams", "samples", "skies", "shaders",
    ]
    .map(|kind| (kind, root.get(kind).and_then(Item::as_table)));
    for (i, &(kind, table)) in tables.iter().enumerate() {
        let Some(table) = table else { continue };
        for (id, _) in table {
            let error = |why: String| {
                let here = manifest_line(text, table.key(id).and_then(|k| k.span()));
                Diagnostic::located(kind, Some(id), "id", format!("ax.toml:{here}: {why}"))
            };
            check_id(id).map_err(|e| error(e.describe("asset", id)))?;
            let (other, key) = if mesh == Some(id) {
                (format!("mesh = {id:?}"), root.key("mesh"))
            } else if let Some((prior, key)) = tables[..i]
                .iter()
                .find_map(|&(prior, t)| Some((prior, t?.key(id)?)))
            {
                (format!("[{prior}].{id}"), Some(key))
            } else {
                continue;
            };
            let there = manifest_line(text, key.and_then(|k| k.span()));
            return Err(error(format!(
                "[{kind}].{id} conflicts with {other} at ax.toml:{there}. Give each asset a distinct ID."
            )));
        }
    }
    Ok(())
}

fn encode_manifest(text: &str) -> Result<Declarations, Diagnostic> {
    let detail = |span, reason: &str| format!("ax.toml:{}: {reason}", manifest_line(text, span));
    let doc =
        Document::parse(text).map_err(|e| detail(e.span(), "invalid TOML or duplicate key"))?;
    let root = doc.as_table();
    let field = |key: &str, reason: &str| {
        Diagnostic::located(
            "root",
            None,
            key,
            detail(root.get(key).and_then(Item::span), reason),
        )
    };
    for (name, _) in root {
        if !matches!(
            name,
            "contract"
                | "title"
                | "entry"
                | "duration_seconds"
                | "default_params"
                | "modes"
                | "max_local_players"
                | "actions"
                | "controls"
                | "mesh"
                | "meshes"
                | "models"
                | "atlases"
                | "shaders"
                | "fonts"
                | "skies"
                | "mesh_source"
                | "material_variants"
                | "trackers"
                | "streams"
                | "samples"
                | "scene"
                | "generators"
                | "materials"
        ) {
            return Err(field(name, "unknown field"));
        }
    }
    let solo = !root.contains_key("modes");
    if (!solo || root.contains_key("contract"))
        && root.get("contract").and_then(Item::as_integer) != Some(MATCH_CONTRACT_VERSION.into())
    {
        return Err(field("contract", "expected match contract 1"));
    }
    // Only this literal Game file is addressable. No project-supplied OS path.
    if root.get("entry").and_then(Item::as_str) != Some("main.luau") {
        return Err(field(
            "entry",
            "expected entry main.luau in the project root",
        ));
    }
    let title = root
        .get("title")
        .map(|item| {
            item.as_str()
                .filter(|s| super::valid_title(s))
                .ok_or_else(|| field("title", "expected a nonblank, single-line title"))
        })
        .transpose()?;
    let mesh_id = root
        .get("mesh")
        .map(|item| {
            item.as_str()
                .filter(|id| valid_id(id))
                .map(str::to_owned)
                .ok_or_else(|| field("mesh", "expected a 1-32 byte mesh ID, not a path"))
        })
        .transpose()?;
    check_asset_ids(text, root, mesh_id.as_deref())?;
    let source = match root.get("mesh_source") {
        None => "mesh.json",
        Some(item) if mesh_id.is_some() && item.as_str() == Some(gltf::NAME) => gltf::NAME,
        Some(item) if mesh_id.is_some() && item.as_str() == Some(gltf::GLB) => gltf::GLB,
        Some(_) => {
            return Err(field(
                "mesh_source",
                "declare a mesh ID and use mesh.gltf or mesh.glb in the project root",
            ));
        }
    };
    let mut mesh: Vec<_> = mesh_id
        .map(|id| MeshInput {
            id,
            source,
            folder: None,
            retain: false,
            variant: None,
        })
        .into_iter()
        .collect();
    let legacy = !mesh.is_empty();
    let mut folders = BTreeSet::new();
    for key in ["meshes", "models"] {
        let Some(item) = root.get(key) else {
            continue;
        };
        let retain = key == "models";
        let table = item
            .as_table()
            .filter(|t| !t.is_empty() && !legacy)
            .ok_or_else(|| {
                field(
                    key,
                    "use either mesh or nonempty [meshes] and [models] tables",
                )
            })?;
        for (id, value) in table {
            let (folder, file) = value
                .as_str()
                .and_then(|s| s.split_once('/'))
                .filter(|(dir, _)| file_stem(dir) && folders.insert(*dir))
                .ok_or_else(|| {
                    field(
                        key,
                        "use distinct project folders, e.g. id = 'folder/mesh.glb'",
                    )
                })?;
            let source = match file {
                "mesh.json" if !retain => "mesh.json",
                gltf::NAME => gltf::NAME,
                gltf::GLB => gltf::GLB,
                _ if retain => return Err(field(key, "use a glTF or GLB model")),
                _ => return Err(field("meshes", "use mesh.json, mesh.gltf or mesh.glb")),
            };
            mesh.push(MeshInput {
                id: id.into(),
                folder: Some(folder.into()),
                retain,
                source,
                variant: None,
            });
        }
    }
    mesh.sort_unstable_by(|a, b| a.id.cmp(&b.id));
    if let Some(item) = root.get("material_variants") {
        let table = item
            .as_table_like()
            .filter(|table| !table.is_empty())
            .ok_or_else(|| {
                field(
                    "material_variants",
                    "expected a nonempty [material_variants] table of mesh or model IDs",
                )
            })?;
        for (id, value) in table.iter() {
            let error = |why: String| {
                Diagnostic::located(
                    "material_variants",
                    Some(id),
                    "variant",
                    detail(value.span(), &format!("material_variants.{id}: {why}")),
                )
            };
            let input = mesh
                .iter_mut()
                .find(|mesh| mesh.id == id)
                .ok_or_else(|| error(format!("unknown mesh or model ID {id:?}")))?;
            if !matches!(input.source, gltf::NAME | gltf::GLB) {
                return Err(error(format!(
                    "{} is not a glTF or GLB source; material variants require mesh.gltf or mesh.glb",
                    input.name()
                )));
            }
            let choice = if let Some(name) = value.as_str() {
                gltf::VariantChoice::Name(name.to_owned())
            } else if let Some(number) = value.as_integer() {
                if number <= 0 {
                    return Err(error(format!(
                        "variant number {number} must be a positive one-based integer"
                    )));
                }
                let index = u32::try_from(number).map_err(|_| {
                    error(format!(
                        "variant number {number} is out of range; choose a positive one-based integer"
                    ))
                })?;
                gltf::VariantChoice::Index(index)
            } else {
                return Err(error(
                    "variant selector must be an exact variant name or a positive one-based integer"
                        .into(),
                ));
            };
            input.variant = Some(choice);
        }
    }
    let skies = root
        .get("skies")
        .map(skies::parse)
        .transpose()
        .map_err(|e| field("skies", &e))?
        .unwrap_or_default();
    let mut shaders = std::collections::BTreeMap::new();
    if let Some(item) = root.get("shaders") {
        let bad = || {
            field(
                "shaders",
                "use [shaders.<id>] with file = 'effects/example.toml'",
            )
        };
        for (id, item) in item.as_table().filter(|t| !t.is_empty()).ok_or_else(bad)? {
            let file = item
                .as_table_like()
                .filter(|t| t.len() == 1)
                .and_then(|t| t.get("file"))
                .and_then(Item::as_str)
                .filter(|p| asset_path(p, &["toml"]))
                .ok_or_else(bad)?;
            shaders.insert(id.to_owned(), file.to_owned());
        }
    }
    let mut atlases = Vec::new();
    if let Some(item) = root.get("atlases") {
        let invalid = || {
            field(
                "atlases",
                "use sprite IDs from 3 and local PNG files: 3 = 'tiles.png'",
            )
        };
        for (key, value) in item
            .as_table()
            .filter(|t| !t.is_empty())
            .ok_or_else(invalid)?
        {
            let id = key
                .parse::<u32>()
                .ok()
                .filter(|i| *i >= 3 && i.to_string() == key)
                .ok_or_else(invalid)?;
            let name = value.as_str().ok_or_else(invalid)?;
            if !asset_path(name, &["png"]) {
                return Err(field(
                    "atlases",
                    &format!(
                        "{name:?}: use a project-relative PNG path with ID names, such as ui/tiles.png"
                    ),
                ));
            }
            atlases.push(Sheet {
                id,
                name: name.to_owned(),
                extent: [0; 2],
            });
        }
        atlases.sort_unstable_by_key(|a| a.id);
    }
    let fonts = if let Some(input) = root.get("fonts") {
        let bytes = font::encode(input).map_err(|e| field("fonts", &e))?;
        font::check(&bytes, |id, size| {
            let Ok(i) = atlases.binary_search_by_key(&id, |a| a.id) else {
                return false;
            };
            for (extent, needed) in atlases[i].extent.iter_mut().zip(size) {
                *extent = (*extent).max(needed);
            }
            true
        })
        .map_err(|e| field("fonts", e))?;
        bytes
    } else {
        Vec::new()
    };
    let mut materials = materials::Catalog::read(root)?;
    let ids: Vec<_> = mesh.iter().map(|m| m.id.as_str()).collect();
    let (scene, fields) = match root.get("scene") {
        Some(item) => {
            let locate = |e: &mut Diagnostic| {
                e.detail = detail(e.scene_span(item), &format!("scene: {}", e.detail));
            };
            let encoded = scene::encode(item, &ids, &mut materials).map_err(|mut e| {
                locate(&mut e);
                e
            })?;
            for usage in materials.targets.values_mut() {
                if let Some(issue) = &mut usage.unavailable {
                    locate(issue);
                }
            }
            encoded
        }
        None => Default::default(),
    };
    let mut trackers = trackers::Inputs::new();
    if let Some(item) = root.get("trackers") {
        let table = item
            .as_table()
            .filter(|t| (1..=255).contains(&t.len()))
            .ok_or_else(|| field("trackers", "expected [trackers] with 1-255 module IDs"))?;
        for (id, value) in table {
            let name = value
                .as_str()
                .filter(|n| asset_path(n, &["mod", "s3m", "xm", "it"]))
                .ok_or_else(|| {
                    Diagnostic::located(
                        "trackers",
                        Some(id),
                        "source",
                        detail(
                            value.span(),
                            &format!(
                                "{id}: use a project-relative .mod, .s3m, .xm or .it path, such as audio/theme.xm"
                            ),
                        ),
                    )
                })?;
            trackers.insert(id.to_owned(), name.to_owned());
        }
    }
    let streams = streams::declarations(root.get("streams"), root.get("samples"))?;
    let duration = root
        .get("duration_seconds")
        .map(|item| {
            item.as_integer()
                .and_then(|n| u32::try_from(n).ok())
                .ok_or_else(|| {
                    field(
                        "duration_seconds",
                        "expected unsigned 32-bit duration in seconds",
                    )
                })
        })
        .transpose()?;
    // Source shorthand only. Emit the same declarations as an explicit
    // one-seat project, including an empty action list for a passive Game.
    let mut implicit = toml_edit::Table::new();
    let modes = match root.get("modes") {
        None => {
            implicit["solo"] = toml_edit::value(Array::from_iter([Array::from_iter([1])]));
            &implicit
        }
        Some(item) => item
            .as_table()
            .filter(|m| (1..=MAX_MODES).contains(&m.len()))
            .ok_or_else(|| field("modes", "expected 1-256 modes"))?,
    };
    let limits = root.get("max_local_players");
    if let Some(table) = limits.and_then(Item::as_table_like) {
        if table.is_empty() {
            return Err(field(
                "max_local_players",
                "max_local_players needs at least one mode",
            ));
        }
        for (id, _) in table.iter() {
            if !modes.contains_key(id) {
                return Err(field(
                    "max_local_players",
                    &format!("max_local_players refers to unknown mode '{id}'"),
                ));
            }
        }
    }
    let seconds = duration.unwrap_or_default();
    let mut bytes = bitcode::encode(&(
        MATCH_CONTRACT_VERSION,
        modes.len() as u16,
        u8::from(duration.is_some()),
        seconds as u16,
        (seconds >> 16) as u16,
    ));
    let mut preview: Option<Context> = None;
    let mut sorted = modes.iter().collect::<Vec<_>>();
    sorted.sort_unstable_by_key(|&(id, _)| id);
    for (id, item) in sorted {
        let error =
            |span, reason: &str| Diagnostic::located("modes", None, id, detail(span, reason));
        if let Err(why) = check_id(id) {
            return Err(error(
                modes
                    .key(id)
                    .and_then(|key| key.span())
                    .or_else(|| item.span()),
                &why.describe("mode", id),
            ));
        }
        let rows = item
            .as_array()
            .filter(|a| (1..=MAX_LAYOUTS).contains(&a.len()))
            .ok_or_else(|| error(item.span(), "expected 1-64 layouts"))?;
        let mut layouts = BTreeMap::new();
        for (index, row) in rows.iter().enumerate() {
            let invalid = || {
                error(
                    row.span(),
                    "expected [players, ...team sizes] with 1-16 players and positive sizes totaling players",
                )
            };
            let numbers = row
                .as_array()
                .filter(|a| (1..=1 + crate::input::MAX_SLOTS).contains(&a.len()))
                .ok_or_else(invalid)?;
            let mut values = numbers.iter().map(|v| {
                v.as_integer()
                    .and_then(|n| u8::try_from(n).ok())
                    .ok_or_else(invalid)
            });
            let players = values.next().unwrap()?;
            let mut sizes = values.collect::<Result<Vec<_>, _>>()?;
            if !valid_counts(players, sizes.len()) || !valid_sizes(players, &sizes) {
                return Err(invalid());
            }
            sizes.sort_unstable();
            let number = index + 1;
            let teamed = !sizes.is_empty();
            if let Some(first) = layouts.insert((players, sizes), number) {
                let hint = if teamed {
                    " Team size order does not matter. Assign seats with the session's teams array."
                } else {
                    ""
                };
                return Err(error(
                    row.span(),
                    &format!(
                        "duplicate layout in mode '{id}' at rows {first} and {number}. Keep one row.{hint}"
                    ),
                ));
            }
        }
        bytes.extend(bitcode::encode(&(id, layouts.len() as u8)));
        if let Some(limits) = limits {
            // A single value applies to every mode. An omitted table entry
            // keeps the standard Console limit.
            let cap = match limits.as_table_like() {
                Some(t) => t.get(id),
                None => Some(limits),
            };
            let ceiling = crate::input::MAX_LOCAL_PLAYERS as u8;
            let value = match cap {
                None => ceiling,
                Some(item) => item
                    .as_integer()
                    .and_then(|n| u8::try_from(n).ok())
                    .filter(|n| (1..=ceiling).contains(n))
                    .ok_or_else(|| {
                        Diagnostic::located(
                            "max_local_players",
                            None,
                            id,
                            detail(
                                item.span(),
                                &format!("max_local_players must be 1-{ceiling} for mode '{id}'"),
                            ),
                        )
                    })?,
            };
            bytes.push(value);
        }
        for (players, sizes) in layouts.into_keys() {
            if preview
                .as_ref()
                .is_none_or(|ctx| usize::from(players) < ctx.teams.len())
            {
                preview = Some(Context::for_layout(
                    id,
                    Layout {
                        players,
                        team_sizes: &sizes,
                    },
                    0,
                ));
            }
            bytes.extend(bitcode::encode(&(players, sizes.len() as u8)));
            for size in sizes {
                bytes.extend(bitcode::encode(&size));
            }
        }
    }
    // Preserve the distinct absent schema for existing explicit modes.
    let empty = toml_edit::value(Array::new());
    let mut actions = if let Some(item) = root.get("actions").or_else(|| solo.then_some(&empty)) {
        let rows = item
            .as_array()
            .filter(|a| a.len() <= ActionSchema::MAX_ACTIONS)
            .ok_or_else(|| field("actions", "expected an ordered action list"))?;
        let mut actions = Vec::with_capacity(rows.len());
        bytes.extend(bitcode::encode(&(rows.len() as u8)));
        for row in rows {
            let invalid = || {
                Diagnostic::located(
                    "root",
                    None,
                    "actions",
                    detail(row.span(), "expected [name, button|scalar|vector|delta]"),
                )
            };
            let pair = row
                .as_array()
                .filter(|p| p.len() == 2)
                .ok_or_else(invalid)?;
            let name = pair.get(0).and_then(|v| v.as_str()).ok_or_else(invalid)?;
            let kind = pair
                .get(1)
                .and_then(|v| v.as_str())
                .and_then(ActionKind::parse)
                .ok_or_else(invalid)?;
            actions.push(Action { name, kind });
        }
        let schema = ActionSchema::new(&actions).map_err(|_| {
            field(
                "actions",
                "invalid or duplicate action or too many of this kind",
            )
        })?;
        for Action { name, kind } in actions {
            bytes.extend(bitcode::encode(&(name, kind as u8)));
        }
        Some(schema)
    } else {
        None
    };
    if let Some(item) = root.get("controls") {
        let err = |reason: &str| field("controls", reason);
        let table = item
            .as_table_like()
            .ok_or_else(|| err("expected a table by action name"))?;
        let schema = actions
            .as_mut()
            .ok_or_else(|| err("declare actions before controls"))?;
        for (name, _) in table.iter() {
            if schema.lookup(name).is_none() {
                return Err(err(&format!("unknown action {name}")));
            }
        }
        if !table.is_empty() {
            let mut hints = Vec::new();
            let vectors = schema
                .declarations()
                .iter()
                .filter(|(_, k)| *k == ActionKind::Vector)
                .count();
            for (name, kind) in schema.declarations() {
                let Some(item) = table.get(name.as_ref()) else {
                    bytes.extend(0u32.to_le_bytes());
                    hints.push(ButtonDefaults::default());
                    continue;
                };
                let issue = |reason: &str| {
                    Diagnostic::located(
                        "root",
                        None,
                        "controls",
                        detail(item.span(), &format!("{name}: {reason}")),
                    )
                };
                let row = item
                    .as_table_like()
                    .filter(|r| !r.is_empty())
                    .ok_or_else(|| issue("expected key, mouse, pad or description"))?;
                for (field, _) in row.iter() {
                    if !matches!(field, "key" | "mouse" | "pad" | "description") {
                        return Err(issue(&format!("unknown control field {field}")));
                    }
                }
                let field = |id| match row.get(id) {
                    None => Ok(""),
                    Some(item) => item
                        .as_str()
                        .filter(|s| super::valid_title(s))
                        .ok_or_else(|| issue(&format!("expected one nonblank line for {id}"))),
                };
                let (key, mouse, pad, text) = (
                    field("key")?,
                    field("mouse")?,
                    field("pad")?,
                    field("description")?,
                );
                let defaults = ButtonDefaults::parse(key, mouse, pad).map_err(issue)?;
                defaults
                    .check(*kind, vectors, hints.iter().copied())
                    .map_err(issue)?;
                let data = bitcode::encode(&(key, mouse, pad, text));
                let length =
                    u32::try_from(data.len()).map_err(|_| issue("record too large for ROM"))?;
                bytes.extend(length.to_le_bytes());
                bytes.extend(data);
                hints.push(defaults);
            }
            schema.set_controls(hints.into_iter());
        }
    }
    // The editor's test session is private. Only explicit game defaults ship.
    let mut defaults = BTreeMap::new();
    if let Some(item) = root.get("default_params") {
        let table = item
            .as_table_like()
            .filter(|t| t.len() <= super::MAX_PARAMS)
            .ok_or_else(|| field("default_params", "expected up to 32 integer parameters"))?;
        for (key, value) in table.iter() {
            let value = value
                .as_integer()
                .and_then(|v| i32::try_from(v).ok())
                .filter(|_| valid_id(key))
                .ok_or_else(|| {
                    field(
                        "default_params",
                        "expected parameter IDs and signed 32-bit integers",
                    )
                })?;
            defaults.insert(key, value);
        }
    }
    if !defaults.is_empty() {
        bytes.push(defaults.len() as u8);
        for (&key, &value) in &defaults {
            bytes.extend(bitcode::encode(&key));
            bytes.extend(value.to_le_bytes());
        }
    }
    if let Some(title) = title {
        bytes.extend_from_slice(title.as_bytes());
    }
    Ok(Declarations {
        preview: preview.expect("every validated mode has a layout"),
        skies,
        atlases,
        shaders,
        fonts,
        schema: super::manifest_schema(
            actions.as_ref(),
            title.is_some(),
            !defaults.is_empty(),
            limits.is_some(),
        ),
        actions,
        streams,
        trackers,
        manifest: bytes,
        mesh,
        scene,
        fields,
        materials,
    })
}
