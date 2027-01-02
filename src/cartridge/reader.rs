//! ADR 0004 development envelopes and manifests. The caller selects recipe handling.
use super::codec;
use super::{
    Layout, MATCH_CONTRACT_VERSION, MAX_ID_BYTES, MAX_LAYOUTS, MAX_MODES, MAX_PACKAGED_BYTES, Mode,
    budget::{Budgets, CartridgeSlot, Pool, Reservation},
    check_packaged_size,
    generation::OpenCache,
    mesh, model, opus, samples, scene, sky, tracker, valid_counts, valid_id, valid_sizes,
};
use crate::{
    game::Context,
    input::{Action, ActionKind, ActionSchema, MAX_SLOTS, controls::ButtonDefaults},
};
use sha2::{Digest, Sha256};
use std::{fmt, io::Read, time::Duration};

mod animation;
mod bindings;
pub(crate) use animation::{Animations, Channel as MotionChannel, Tracks};
pub(crate) use bindings::Remap;
pub(super) use bindings::{Layers, MaterialPlan, MaterialRef};
mod inspect;
pub use inspect::{Structure, check_structure, inspect_mesh, session_local_limit};

const HEADER: usize = 16;
const ACQUISITION: usize = MAX_PACKAGED_BYTES + 1;
const MAX_MANIFEST: usize = 9 + MAX_MODES * (MAX_ID_BYTES + 2 + MAX_LAYOUTS * (2 + MAX_SLOTS));
const MAX_ACTION_BYTES: usize = 1 + ActionSchema::MAX_ACTIONS * (ActionSchema::MAX_NAME + 2);
type Actions<'a> = [Action<'a>; ActionSchema::MAX_ACTIONS];
type Hints<'a> = [(ButtonDefaults, &'a str); ActionSchema::MAX_ACTIONS];
// Validated UTF-8 offsets into the resident manifest. No action text in input sessions.
type Descriptions = [std::ops::Range<u32>; ActionSchema::MAX_ACTIONS];
type Prefix = (u16, u16, u8, u16, u16);

const MESH_WORK: usize = mesh::SCRATCH + mesh::compact::SCRATCH;

fn mesh_directory_work(count: usize) -> usize {
    count * (size_of::<mesh::compact::group::Part>() + size_of::<&str>())
}

// A fresh reader keeps the complete directory live, even while expanding
// the first asset. Share the actual reservation sizes with the writer.
pub(super) fn group_workspace(count: usize) -> usize {
    super::budget::READER_TEMPORARY.saturating_sub(
        ACQUISITION + scratch() + mesh_directory_work(count) + codec::SCRATCH + MESH_WORK,
    )
}

// One mode view, the session's three slot arrays and the largest singleton decoder.
// No collection decoder, set, or scratch proportional to a wire count.
fn scratch() -> usize {
    size_of::<[Layout; MAX_LAYOUTS]>()
        + 3 * MAX_SLOTS
        + size_of::<<Prefix as bitcode::Decode>::Decoder>()
            .max(size_of::<<(&str, u8) as bitcode::Decode>::Decoder>())
            .max(size_of::<
                <(&str, &str, &str, &str) as bitcode::Decode>::Decoder,
            >())
}

#[derive(Debug, PartialEq, Eq)]
enum Cause {
    Rom,
    Shader(Box<super::shader::ShaderIssue>),
    Session,
    Host,
}

#[derive(Debug, PartialEq, Eq)]
pub struct RomError(usize, std::borrow::Cow<'static, str>, &'static str, Cause);

impl fmt::Display for RomError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ROM @{}: {}; {}", self.0, self.1, self.2)
    }
}
impl std::error::Error for RomError {}

impl RomError {
    pub fn shader_issue(&self) -> Option<&super::shader::ShaderIssue> {
        match &self.3 {
            Cause::Shader(issue) => Some(issue),
            _ => None,
        }
    }
    pub fn is_session_error(&self) -> bool {
        self.3 == Cause::Session
    }
    pub fn is_host_error(&self) -> bool {
        self.3 == Cause::Host
            || self
                .shader_issue()
                .is_some_and(|issue| issue.phase == "workspace")
    }
}

impl codec::DecodeError {
    pub(super) fn in_rom(self, offset: usize) -> RomError {
        match self {
            Self::Invalid(message) => invalid(offset, message),
            Self::Allocation => ALLOCATION,
        }
    }
}

fn invalid(at: usize, cause: &'static str) -> RomError {
    RomError(at, cause.into(), "re-export", Cause::Rom)
}
fn resident_error(_: Pool) -> RomError {
    RomError(
        HEADER,
        std::borrow::Cow::Borrowed("resident budget exceeded"),
        "free assets and retry",
        Cause::Rom,
    )
}

fn temporary(_: Pool) -> RomError {
    RomError(
        0,
        std::borrow::Cow::Borrowed("temporary budget exceeded"),
        "free scratch and retry",
        Cause::Host,
    )
}
const ALLOCATION: RomError = RomError(
    0,
    std::borrow::Cow::Borrowed("allocation failed"),
    "free memory and retry",
    Cause::Host,
);

// A Game can outlive its installation. Its immutable clip bindings point
// into these allocations, so retain the payload and its charge together.
pub(crate) struct AssetBytes {
    bytes: Vec<u8>,
    _resident: super::budget::OwnedReservation,
}

impl AssetBytes {
    pub(crate) fn data(&self) -> &[u8] {
        &self.bytes
    }

    fn trim(&mut self, len: usize) {
        self.bytes.truncate(len);
        self.bytes.shrink_to_fit();
        self._resident.shrink_to(self.bytes.capacity());
    }
}

pub(crate) struct ModelData {
    bytes: Vec<u8>,
    pub rest: Vec<model::Rest>,
    _directory: super::budget::OwnedReservation,
    _placements: super::budget::OwnedReservation,
}

impl ModelData {
    // Keep just the offset in the private model catalog. The immutable ROM
    // already contains a dense primitive-to-slot map for every placement.
    pub(crate) fn slot_offset(&self, materials: model::Materials<'_>) -> usize {
        materials.slots.as_ptr().addr() - self.bytes.as_ptr().addr()
    }

    pub(crate) fn material_slot(&self, offset: usize, part: usize) -> u32 {
        let start = offset + part * 4;
        u32::from_le_bytes(self.bytes[start..start + 4].try_into().unwrap())
    }

    pub(crate) fn link_offset(&self, skin: super::Skin<'_>) -> usize {
        skin.links.as_ptr().addr() - self.bytes.as_ptr().addr()
    }

    pub(crate) fn linked_parts(
        &self,
        offset: usize,
        count: usize,
    ) -> impl Iterator<Item = usize> + '_ {
        super::skin::placements(&self.bytes[offset..offset + count * 8]).map(|(part, _)| part)
    }
}

/// Asset ordinal shared by the Game catalog and the confirmed mixer.
pub enum Track<'a> {
    Stream(opus::Stream<'a>),
    Module {
        index: usize,
        format: &'static str,
        bytes: &'a [u8],
        orders: u32,
    },
}

/// Immutable data used by the mixer. Playback can borrow this while the
/// renderer consumes the upload buffers from the same installation.
pub struct SoundBank<'a> {
    bank: samples::Bank,
    _sample_directory: Reservation<'a>,
    _sample_pcm: Reservation<'a>,
    _stream_charge: Reservation<'a>,
    trackers: tracker::Modules,
    streams: Vec<u8>,
    _tracker_charge: Reservation<'a>,
}

/// An upload owns its decoded storage and the graphics reservation.
pub struct Artwork {
    // The System guide borrows description ranges after the inspection
    // slot is consumed. Keep the single validated manifest with the display.
    manifest: Vec<u8>,
    pub(crate) shaders: Option<std::rc::Rc<AssetBytes>>,
    pub(super) canvas_admissions: Vec<super::shader::CanvasAdmission>,
    descriptions: Descriptions,
    uploaded: bool,
    first: mesh::Entry,
    rest: Vec<mesh::Entry>,
    mesh: std::rc::Rc<AssetBytes>,
    pub(crate) skins: Option<std::rc::Rc<AssetBytes>>,
    pub(crate) models: Option<std::rc::Rc<ModelData>>,
    pub(crate) animations: Option<std::rc::Rc<Animations>>,
    materials: Option<bindings::Materials>,
    sky_directory: Vec<u8>,
    sky_pixels: Vec<u8>,
    atlases: Vec<u8>,
    atlas_count: usize,
    graphics: super::budget::OwnedReservation,
    _resident: super::budget::OwnedReservation,
}

/// Immutable compiler input, not proof of valid syntax or permission to execute.
/// Retain compact declarations, borrowing one decoded mode at a time on demand.
pub struct Rom<'a> {
    art: Artwork,
    audio: SoundBank<'a>,
    envelope: u16,
    packaged: usize,
    entry_stored: usize,
    tracker_stored: usize,
    stream_stored: usize,
    sample_stored: usize,
    sky_stored: usize,
    model_stored: usize,
    scene: Option<std::rc::Rc<AssetBytes>>,
    scene_stored: usize,
    atlas_stored: usize,
    shader_stored: usize,
    font_stored: usize,
    pub(crate) fonts: Option<std::rc::Rc<AssetBytes>>,
    scene_work: u32,
    modes_end: usize,
    declarations_end: usize,
    title_start: usize,
    schema: u16,
    source: String,
    duration: Option<Duration>,
    pub(crate) budgets: &'a Budgets,
    _resident: Reservation<'a>,
}

fn part_range(
    first: mesh::Entry,
    rest: &[mesh::Entry],
    index: usize,
) -> (mesh::Entry, mesh::Entry) {
    let entry = |i: usize| if i == 0 { first } else { rest[i - 1] };
    (
        index.checked_sub(1).map(entry).unwrap_or_default(),
        entry(index),
    )
}

// Inline rigs grow backwards from the end of the mesh bank. After
// detaching that suffix the same offsets point into the smaller allocation.
fn inline_rig(bytes: &[u8], from: mesh::Entry, to: mesh::Entry) -> &[u8] {
    &bytes[bytes.len() - to.skin_end as usize..bytes.len() - from.skin_end as usize]
}

fn raw_part<'a>(
    bytes: &'a [u8],
    rigs: &'a [u8],
    first: mesh::Entry,
    rest: &[mesh::Entry],
    index: usize,
) -> mesh::StaticMesh<'a> {
    let (from, to) = part_range(first, rest, index);
    let body = &bytes[from.end as usize..to.end as usize];
    let rig = inline_rig(if rigs.is_empty() { bytes } else { rigs }, from, to);
    mesh::StaticMesh::with_rig(body, rig).expect("validated immutable mesh")
}

fn model_directory(mut data: &[u8]) -> impl Iterator<Item = model::Model<'_>> {
    std::iter::from_fn(move || {
        (!data.is_empty())
            .then(|| model::Model::read(&mut data).expect("validated model directory"))
    })
}

// The same contiguous ranges drive admission, the Game catalog and inspection.
fn groups<'a>(
    count: usize,
    entries: impl Iterator<Item = model::Model<'a>>,
) -> impl Iterator<Item = (usize, Option<model::Model<'a>>)> {
    let mut entries = entries.peekable();
    let mut index = 0;
    std::iter::from_fn(move || {
        if index == count {
            return None;
        }
        let first = index;
        let model = entries.next_if(|m| m.first == first);
        index += model.map_or(1, |m| m.parts);
        Some((first, model))
    })
}

impl<'a> std::ops::Deref for Rom<'a> {
    type Target = Artwork;
    fn deref(&self) -> &Self::Target {
        &self.art
    }
}

impl SoundBank<'_> {
    pub fn sample(&self, id: &str) -> Option<samples::Sample<'_>> {
        self.bank.index(id).map(|i| self.bank.get(i))
    }
    /// Ordinal from the immutable Game sample catalog.
    pub fn sample_at(&self, index: usize) -> Option<samples::Sample<'_>> {
        (index < self.bank.samples().len()).then(|| self.bank.get(index))
    }
    pub fn samples(&self) -> impl ExactSizeIterator<Item = samples::Sample<'_>> {
        self.bank.samples()
    }
    pub fn stream(&self, id: &str) -> Option<opus::Stream<'_>> {
        self.streams().find(|(name, _)| *name == id).map(|(_, s)| s)
    }
    /// Immutable Game catalog in stream ordinal order. Packets and indexes stay in the ROM.
    pub fn streams(&self) -> impl ExactSizeIterator<Item = (&str, opus::Stream<'_>)> {
        opus::entries(&self.streams).map(|entry| (entry.id, entry.stream))
    }
    pub fn stream_count(&self) -> usize {
        self.streams.first().copied().unwrap_or_default().into()
    }
    pub fn music_count(&self) -> usize {
        self.stream_count() + self.trackers.count()
    }
    pub fn music(&self) -> impl Iterator<Item = (&str, Track<'_>)> {
        self.streams()
            .map(|(name, stream)| (name, Track::Stream(stream)))
            .chain(self.trackers.entries().map(|t| {
                (
                    t.id,
                    Track::Module {
                        index: t.index,
                        format: t.format,
                        bytes: t.bytes,
                        orders: tracker::orders_len(t.format, t.bytes),
                    },
                )
            }))
    }
    pub fn has_audio(&self) -> bool {
        self.music_count() != 0 || self.samples().len() != 0
    }
    /// Borrow the original self-contained module; no playback or file lookup.
    pub fn tracker(&self, id: &str) -> Option<&[u8]> {
        self.trackers
            .entries()
            .find(|t| t.id == id)
            .map(|t| t.bytes)
    }
}

impl<'a> Rom<'a> {
    pub fn audio(&self) -> &SoundBank<'a> {
        &self.audio
    }
    pub fn sample(&self, id: &str) -> Option<samples::Sample<'_>> {
        self.audio.sample(id)
    }
    pub fn samples(&self) -> impl ExactSizeIterator<Item = samples::Sample<'_>> {
        self.audio.samples()
    }
    pub fn stream(&self, id: &str) -> Option<opus::Stream<'_>> {
        self.audio.stream(id)
    }
    pub fn has_audio(&self) -> bool {
        self.audio.has_audio()
    }
    pub fn tracker(&self, id: &str) -> Option<&[u8]> {
        self.audio.tracker(id)
    }
    pub fn envelope_version(&self) -> u16 {
        self.envelope
    }
}

impl Artwork {
    pub(super) fn shader_manifest(&self) -> &[u8] {
        &self.manifest
    }
    pub fn shaders(&self) -> impl Iterator<Item = super::shader::Shader<'_>> {
        self.shaders
            .iter()
            .flat_map(|s| super::shader::iter(s.data()))
    }

    /// Display help stays independent of session bindings and Game state.
    pub fn action_description(&self, row: usize) -> Option<&str> {
        let range = self.descriptions.get(row)?;
        if range.is_empty() {
            return None;
        }
        let bytes = &self.manifest[range.start as usize..range.end as usize];
        Some(std::str::from_utf8(bytes).expect("validated control description"))
    }

    // A single primitive can inline its rig after the pixels. Isolate those
    // bytes before publishing VM pointers. Grouped rigs already live in the
    // model directory. Keep the original allocation if scratch is busy.
    fn detach_rigs(&mut self, budgets: &Budgets) -> Result<(), RomError> {
        let len = self.rest.last().unwrap_or(&self.first).skin_end as usize;
        if len == 0 {
            return Ok(());
        }
        let mut rigs = Vec::new();
        let scratch = budgets
            .reserve(Pool::Temporary, len)
            .or_else(|_| budgets.reserve(Pool::Resident, len));
        if scratch.is_err() || rigs.try_reserve_exact(len).is_err() {
            self.skins = Some(self.mesh.clone());
            return Ok(());
        }
        let storage = std::rc::Rc::get_mut(&mut self.mesh).expect("unpublished cartridge");
        let split = storage.bytes.len() - len;
        rigs.extend_from_slice(&storage.bytes[split..]);
        storage.trim(split);
        drop(scratch);
        self.skins = Some(std::rc::Rc::new(AssetBytes {
            _resident: budgets
                .hold_resident(rigs.capacity())
                .map_err(resident_error)?,
            bytes: rigs,
        }));
        Ok(())
    }

    fn rigs(&self) -> &[u8] {
        self.skins.as_ref().map_or(&[], |s| s.bytes.as_slice())
    }

    /// Actual bytes retained for decoded draw payloads, excluding the directory.
    pub fn upload_bytes(&self) -> usize {
        let rigs = self
            .skins
            .as_ref()
            .filter(|s| !std::rc::Rc::ptr_eq(s, &self.mesh))
            .map_or(0, |s| s.bytes.capacity());
        self.mesh.bytes.capacity()
            + self.atlases.capacity()
            + self.sky_pixels.capacity()
            + rigs
            + self.materials.as_ref().map_or(0, |m| {
                m.data.bytes.capacity()
                    + if m.generated.is_some() {
                        m.plan.generated_upload
                    } else {
                        0
                    }
            })
    }

    /// A new device needs fresh media from the same verified cartridge.
    pub fn uploaded(&self) -> bool {
        self.uploaded
    }

    /// Call once after a successful upload and drain. The GPU reservation
    /// and playback data survive, decoded geometry and pixels do not.
    pub fn finish_upload(&mut self) {
        if self.uploaded {
            return;
        }
        self.uploaded = true;
        self.materials = None;
        self.canvas_admissions = Vec::new();
        self.sky_pixels = Vec::new();
        self.atlases = Vec::new();
        self.atlas_count = 0;
        if self.descriptions.iter().all(|r| r.is_empty()) {
            self.manifest = Vec::new();
        }
        self._resident.shrink_to(
            self.rest.capacity() * size_of::<mesh::Entry>()
                + self.sky_directory.capacity()
                + self.manifest.len(),
        );
        // On the low-memory path an inline rig still points into this allocation.
        if let Some(storage) = std::rc::Rc::get_mut(&mut self.mesh) {
            storage.trim(0);
        }
    }

    pub(crate) fn tracks(&self, first: usize) -> Option<&Tracks> {
        self.animations.as_ref()?.get(first)
    }

    fn inline_skin(&self, index: usize) -> Option<super::Skin<'_>> {
        self.skins.as_ref()?;
        if !self.mesh.bytes.is_empty() {
            return self.part(index).skin;
        }
        let (from, to) = part_range(self.first, &self.rest, index);
        let rig = inline_rig(self.rigs(), from, to);
        (!rig.is_empty()).then(|| {
            let mut skin = super::Skin::layout(rig, to.skin_version).expect("validated inline rig");
            skin.tracks = self.tracks(index);
            skin
        })
    }

    fn primitive_count(&self) -> usize {
        usize::from(self.first.end != 0) + self.rest.len()
    }

    /// Playback order matches the uploaded primitives, including every part
    /// of a model that uses a shared palette. No vertex data is needed.
    pub fn playback_skins(&self) -> impl Iterator<Item = Option<super::Skin<'_>>> {
        groups(self.primitive_count(), self.models()).flat_map(move |(base, group)| match group {
            Some(model) => std::iter::repeat_n(model.rig, model.parts),
            None => std::iter::repeat_n(self.inline_skin(base), 1),
        })
    }

    pub fn sky_names(&self) -> impl Iterator<Item = (&str, u32)> {
        sky::entries(&self.sky_directory)
    }
    /// Logical names and their complete mip chains in Game order.
    /// An alias borrows the earlier owner's pixels and gives its zero-based index.
    pub fn sky_layers(&self) -> impl Iterator<Item = (&str, u32, &[u8], Option<usize>)> {
        sky::rows(&self.sky_directory)
            .take_while(|_| !self.uploaded)
            .map(|row| {
                let count = sky::bytes(row.side).expect("admitted sky");
                let bytes = &self.sky_pixels[row.offset..row.offset + count];
                (row.id, row.side, bytes, row.owner)
            })
    }

    pub fn skies(&self) -> impl Iterator<Item = (&str, u32, &[u8])> {
        self.sky_layers()
            .map(|(id, side, pixels, _)| (id, side, pixels))
    }

    pub fn atlases(&self) -> impl ExactSizeIterator<Item = ax_graphics::canvas::Atlas<'_>> {
        let mut bytes = self.atlases.as_slice();
        (0..self.atlas_count).map(move |_| atlas(&mut bytes).expect("validated atlas"))
    }
    /// Number of CPU meshes available for inspection or a new upload.
    pub fn mesh_count(&self) -> usize {
        if self.uploaded {
            0
        } else {
            self.primitive_count()
        }
    }
    pub fn mesh(&self) -> Option<mesh::StaticMesh<'_>> {
        self.meshes().next()
    }
    pub fn meshes(&self) -> impl Iterator<Item = mesh::StaticMesh<'_>> {
        self.entries().map(|(m, _, _)| m)
    }
    fn indexed<'a>(&'a self, mut m: model::Model<'a>) -> model::Model<'a> {
        if let Some(rig) = &mut m.rig {
            rig.tracks = self.tracks(m.first);
        }
        m
    }
    pub(crate) fn models(&self) -> impl Iterator<Item = model::Model<'_>> {
        model_directory(self.models.as_ref().map_or(&[][..], |m| m.bytes.as_slice()))
            .map(|m| self.indexed(m))
    }
    fn groups(&self) -> impl Iterator<Item = (usize, Option<model::Model<'_>>)> {
        groups(self.mesh_count(), self.models())
    }
    fn part(&self, index: usize) -> mesh::StaticMesh<'_> {
        let mut part = raw_part(&self.mesh.bytes, self.rigs(), self.first, &self.rest, index);
        // Only standalone meshes carry a skin here. link_rig copies the
        // model's already indexed palette onto every shared primitive.
        if let Some(inline) = &mut part.skin {
            inline.tracks = self.tracks(index);
        }
        part
    }
    /// Game needs just the logical catalog, without walking each internal primitive.
    pub(crate) fn declarations(
        &self,
    ) -> impl Iterator<Item = (usize, mesh::StaticMesh<'_>, Option<model::Model<'_>>)> {
        self.groups().map(|(i, model)| {
            let first = self.part(i).link_rig(model, 0).expect("validated model");
            (i, first, model)
        })
    }
    /// One logical asset per declaration, with the rest-pose placements of its shared meshes.
    pub fn assets(&self) -> impl Iterator<Item = super::MeshAsset<'_>> {
        self.groups()
            .map(|(start, model)| asset(start, model, |i| self.entry(i)))
    }

    fn entry(&self, index: usize) -> (mesh::StaticMesh<'_>, mesh::Entry) {
        (
            self.part(index),
            part_range(self.first, &self.rest, index).1,
        )
    }

    fn entries(&self) -> impl Iterator<Item = (mesh::StaticMesh<'_>, mesh::Entry, usize)> {
        let mut start = 0;
        self.groups()
            .flat_map(move |(base, group)| {
                (0..group.map_or(1, |m| m.parts))
                    .map(move |i| linked(base, group, i, |p| self.entry(p)))
            })
            .map(move |(part, e)| {
                let end = (e.end + e.skin_end) as usize;
                let len = end - start;
                start = end;
                (part, e, len)
            })
    }
}

fn linked<'a>(
    base: usize,
    group: Option<model::Model<'a>>,
    i: usize,
    entry: impl Fn(usize) -> (mesh::StaticMesh<'a>, mesh::Entry),
) -> (mesh::StaticMesh<'a>, mesh::Entry) {
    let index = base + i;
    let (part, e) = entry(index);
    let mut part = part.link_rig(group, i).expect("validated model");
    if let Some(owner) = (e.paint as usize).checked_sub(1) {
        part = part
            .with_paint(entry(owner).0, index - owner)
            .expect("validated shared material");
    }
    (part, e)
}

fn asset<'a>(
    start: usize,
    model: Option<model::Model<'a>>,
    entry: impl Fn(usize) -> (mesh::StaticMesh<'a>, mesh::Entry),
) -> super::MeshAsset<'a> {
    let parts = (0..model.map_or(1, |m| m.parts))
        .map(|i| linked(start, model, i, &entry).0)
        .collect();
    let mut asset = super::MeshAsset::new(parts, model);
    asset.images = super::ImageScope::preview(start, &asset.parts, |owner| {
        entry(owner).0.images.expect("validated layer source")
    });
    asset
}

#[test]
fn flight_inline_rigs_survive_upload() {
    use super::budget::OwnedReservation;
    use std::{fs, path::Path, rc::Rc};

    let source = Path::new("examples/pickup");
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    for (file, name) in [
        ("flight.toml", "ax.toml"),
        ("riders.luau", "main.luau"),
        ("riders.png", "riders.png"),
    ] {
        fs::copy(source.join(file), root.join(name)).unwrap();
    }
    for id in ["kite", "wing"] {
        fs::create_dir(root.join(id)).unwrap();
        for file in ["mesh.gltf", "mesh.bin"] {
            fs::copy(source.join(id).join(file), root.join(id).join(file)).unwrap();
        }
    }
    let cart = super::export::build(root).unwrap();

    // Occupy scratch only after decoding. Leave room for the playback index
    // in Resident, but too little for a second copy of the two inline rigs.
    struct Package<'a> {
        bytes: &'a [u8],
        budgets: &'a Budgets,
        held: &'a mut Vec<OwnedReservation>,
    }
    impl AsRef<[u8]> for Package<'_> {
        fn as_ref(&self) -> &[u8] {
            self.bytes
        }
    }
    impl Drop for Package<'_> {
        fn drop(&mut self) {
            let b = self.budgets;
            let index = Tracks::storage(1, 3, 3) + Tracks::storage(2, 1, 1);
            self.held
                .push(b.hold_temporary(b.remaining(Pool::Temporary)).unwrap());
            self.held.push(
                b.hold_resident(b.remaining(Pool::Resident) - index)
                    .unwrap(),
            );
        }
    }
    for retain in [false, true] {
        let budgets = Budgets::new(32 << 20);
        let mut slot = CartridgeSlot::new(&budgets);
        if retain {
            let mut held = Vec::new();
            let package = Package {
                bytes: cart.bytes(),
                budgets: &budgets,
                held: &mut held,
            };
            slot.install(|_| Ok((package, None)), None).unwrap();
        } else {
            slot.read_rom(cart.bytes(), None).unwrap();
        }
        let (_, mut art) = slot.take_media().unwrap();
        let kite = art.first.skin_end;
        let wing = art.rest[0].skin_end - kite;
        assert!(kite > 0 && wing > 0 && kite != wing);
        assert_eq!(Rc::ptr_eq(&art.mesh, art.skins.as_ref().unwrap()), retain);
        for uploaded in [false, true] {
            if uploaded {
                art.finish_upload();
                assert_eq!(art.mesh.bytes.is_empty(), !retain);
            }
            let mut skins = art.playback_skins().map(Option::unwrap);
            let kite = skins.next().unwrap();
            let wing = skins.next().unwrap();
            assert!(skins.next().is_none());
            assert_eq!((kite.clip_count(), wing.clip_count()), (3, 1));
            let mut rows = [[0.; 16]; 3];
            kite.sample(Some(0.5), &mut rows[..1]).unwrap();
            wing.sample(Some(0.5), &mut rows[1..]).unwrap();
            assert_eq!(rows[0][12..15], [0., 0.125, 0.]);
            assert_eq!(rows[1][12..15], [0.; 3]);
            assert_eq!(rows[2][12..15], [-0.125, 0., 0.]);
        }
    }
}

/// Transfer only the source meshes in bind pose to Workshop. Refresh and
/// Export inspect the packaged declarations without running Game or Texture.
pub struct Preview {
    first: mesh::Entry,
    rest: Vec<mesh::Entry>,
    mesh: Vec<u8>,
    rigs: Vec<u8>,
    models: Vec<u8>,
    index: usize,
    directory: usize,
    next_model: usize,
}

impl Preview {
    pub fn read(input: &super::budget::Package, temporary_bytes: usize) -> Result<Self, RomError> {
        let budgets = Budgets::new(temporary_bytes);
        let mut slot = CartridgeSlot::new(&budgets);
        slot.admit(
            |_| Ok((&input[..], None)),
            None,
            Recipes::Inspect(&mut serde_json::Value::Null),
        )?;
        let art = slot.take().expect("just installed").art;
        // With tight scratch a rig is still inline. Release that alias
        // before taking the original allocation. Never copy the mesh bank.
        let rigs = art
            .skins
            .and_then(std::rc::Rc::into_inner)
            .map(|s| s.bytes)
            .unwrap_or_default();
        let mesh = std::rc::Rc::into_inner(art.mesh)
            .expect("private preview")
            .bytes;
        let models = art
            .models
            .map(|m| std::rc::Rc::into_inner(m).expect("private preview").bytes)
            .unwrap_or_default();
        Ok(Self {
            first: art.first,
            rest: art.rest,
            mesh,
            rigs,
            models,
            index: 0,
            directory: 0,
            next_model: 0,
        })
    }

    /// Each view borrows this admission for one upload. Keep absolute part
    /// indices so a later declaration can still share an earlier image.
    pub fn next_asset(&mut self) -> Option<super::MeshAsset<'_>> {
        let start = self.index;
        if self.first.end == 0 || start > self.rest.len() {
            return None;
        }
        let model = if start >= self.next_model && self.directory < self.models.len() {
            let mut bytes = &self.models[self.directory..];
            let next = model::Model::read(&mut bytes).expect("validated directory");
            self.next_model = next.first;
            if next.first == start {
                self.directory = self.models.len() - bytes.len();
                Some(next)
            } else {
                None
            }
        } else {
            None
        };
        self.index += model.map_or(1, |m| m.parts);
        Some(asset(start, model, |i| {
            (
                raw_part(&self.mesh, &self.rigs, self.first, &self.rest, i),
                part_range(self.first, &self.rest, i).1,
            )
        }))
    }

    /// Transfer the retained bytes to the window's dedicated admission
    /// ledger. Each uploaded model takes a separate viewport reservation.
    pub fn retain(&self, budgets: &Budgets) -> Result<super::budget::OwnedReservation, RomError> {
        let bytes = self.mesh.capacity()
            + self.rigs.capacity()
            + self.models.capacity()
            + self.rest.capacity() * size_of::<mesh::Entry>();
        budgets.hold_resident(bytes).map_err(resident_error)
    }
}

impl Rom<'_> {
    pub(crate) fn scene(&self) -> Result<Option<scene::Scene<'_>>, RomError> {
        let Some(data) = &self.scene else {
            return Ok(None);
        };
        Ok(Some(scene::Scene {
            _scratch: self
                .budgets
                .reserve(Pool::Temporary, scene::SCRATCH)
                .map_err(temporary)?,
            data,
            work: self.scene_work,
        }))
    }
    pub fn source(&self) -> &str {
        &self.source
    }
    pub fn contract_version(&self) -> u16 {
        MATCH_CONTRACT_VERSION
    }
    pub fn manifest_version(&self) -> u16 {
        self.schema
    }
    pub fn expected_match_duration(&self) -> Option<Duration> {
        self.duration
    }

    /// Display text only. The path, session and ROM digest retain their own roles.
    pub fn title(&self) -> Option<&str> {
        let bytes = &self.manifest[self.title_start..];
        (!bytes.is_empty()).then(|| std::str::from_utf8(bytes).expect("validated title"))
    }

    /// Apply only absent keys. The host's explicit session always wins.
    pub fn resolve_params<'a>(&self, context: &'a Context) -> std::borrow::Cow<'a, Context> {
        let mut resolved = std::borrow::Cow::Borrowed(context);
        self.visit_defaults(|key, value| {
            if !context.params.contains_key(key) {
                resolved.to_mut().params.insert(key.to_owned(), value);
            }
        });
        resolved
    }

    fn visit_defaults(&self, visit: impl FnMut(&str, i32)) {
        if self.title_start != self.declarations_end {
            read_defaults(&self.manifest, self.declarations_end, visit)
                .expect("validated defaults");
        }
    }

    /// A declared empty layout is playable. An absent layout is not.
    pub fn has_actions(&self) -> bool {
        self.modes_end != self.declarations_end
    }

    /// Selection happened before the host chose a session. Reuse the same
    /// admission rules, including the combined parameter count after defaults.
    pub fn check_session(&self, context: &Context) -> Result<(), RomError> {
        let _scratch = self
            .budgets
            .reserve(Pool::Temporary, scratch())
            .map_err(temporary)?;
        check_manifest(&self.manifest, self.schema, Some(context), self.budgets)?;
        Ok(())
    }

    /// Only needed for live play. Replays and diagnostic views may group
    /// arbitrary slots without assigning them to physical devices.
    pub fn local_player_limit(&self, mode: &str, schema: &ActionSchema) -> Result<usize, RomError> {
        let mut limit = crate::input::local_limit(schema);
        if (self.schema - 1) & super::MODE_LIMITS != 0 {
            self.visit_modes_with_limits(|item, cap| {
                if item.id == mode {
                    limit = limit.min(cap);
                }
            })?;
        }
        Ok(limit)
    }

    /// Display help is borrowed from the cartridge, independent of session bindings.
    pub fn action_description(&self, row: usize) -> Option<&str> {
        self.art.action_description(row)
    }

    /// The returned schema belongs to the input session, not the installation.
    pub fn actions(&self) -> Result<Option<ActionSchema>, RomError> {
        if !self.has_actions() {
            return Ok(None);
        }
        let _scratch = self
            .budgets
            .reserve(Pool::Temporary, scratch())
            .map_err(temporary)?;
        read_actions(
            &self.manifest,
            self.modes_end,
            self.schema,
            self.budgets,
            |rows, hints| {
                let mut schema = ActionSchema::new(rows)?;
                if !hints.is_empty() {
                    schema.set_controls(hints.iter().map(|h| h.0));
                }
                Ok(schema)
            },
        )
        .map(|(schema, _)| Some(schema))
    }

    pub fn visit_modes(&self, mut visit: impl FnMut(Mode<'_>)) -> Result<(), RomError> {
        self.visit_modes_with_limits(|mode, _| visit(mode))
    }

    /// Mode layouts set total player counts. The second argument is the
    /// author's ceiling per Console, before device requirements.
    pub fn visit_modes_with_limits(
        &self,
        visit: impl FnMut(Mode<'_>, usize),
    ) -> Result<(), RomError> {
        let _scratch = self
            .budgets
            .reserve(Pool::Temporary, scratch())
            .map_err(temporary)?;
        scan(&self.manifest[..self.modes_end], self.schema, visit)?;
        Ok(())
    }
}

// Only the Player can install the result outside this module. Both inspection
// paths use a private slot and leave generated material views unresolved.
enum Recipes<'a> {
    Generate(OpenCache<'a>),
    Inspect(&'a mut serde_json::Value),
    Defer,
}

impl<'a> CartridgeSlot<'a, Rom<'a>> {
    /// Transfer the media after Game setup. The editor and headless reader
    /// can continue to inspect their own complete installations.
    pub fn take_media(&mut self) -> Option<(SoundBank<'a>, Artwork)> {
        let rom = self.take()?;
        Some((rom.audio, rom.art))
    }

    /// Prepare a complete cartridge for play, including load-time materials.
    /// The launcher may select the session later. Use inspect_mesh for a report.
    pub fn read_rom(
        &mut self,
        input: impl Read,
        session: Option<&Context>,
    ) -> Result<(), RomError> {
        self.read_local(input, session, None)
    }

    pub(crate) fn read_local(
        &mut self,
        input: impl Read,
        session: Option<&Context>,
        cache: OpenCache<'_>,
    ) -> Result<(), RomError> {
        self.read_input(input, session, Recipes::Generate(cache))
    }

    fn read_input(
        &mut self,
        input: impl Read,
        session: Option<&Context>,
        recipes: Recipes<'_>,
    ) -> Result<(), RomError> {
        self.admit(
            |budgets| {
                let staging = budgets
                    .reserve(Pool::Temporary, ACQUISITION)
                    .map_err(temporary)?;
                Ok((acquire(input)?, Some(staging)))
            },
            session,
            recipes,
        )
    }

    // A peer may already own the entire bounded package. Charge it once and
    // run the same reader without allocating a second acquisition buffer.
    pub(crate) fn install<B: AsRef<[u8]>>(
        &mut self,
        package: impl FnOnce(&'a Budgets) -> Result<(B, Option<Reservation<'a>>), RomError>,
        session: Option<&Context>,
    ) -> Result<(), RomError> {
        self.admit(package, session, Recipes::Generate(None))
    }

    fn admit<B: AsRef<[u8]>>(
        &mut self,
        package: impl FnOnce(&'a Budgets) -> Result<(B, Option<Reservation<'a>>), RomError>,
        session: Option<&Context>,
        mut recipes: Recipes<'_>,
    ) -> Result<(), RomError> {
        self.replace(|budgets| {
            let (package, staging) = package(budgets)?;
            let bytes = package.as_ref();
            let Sections {
                envelope,
                manifest,
                schema,
                entry,
                expanded,
                trackers,
                streams,
                samples,
                skies,
                materials,
                shaders,
                fonts,
                atlases,
                scene,
                mesh,
            } = sections(bytes)?;
            let _scratch = budgets
                .reserve(Pool::Temporary, scratch())
                .map_err(temporary)?;
            let ManifestIndex {
                duration,
                modes_end,
                declarations_end,
                descriptions,
                title_start,
            } = check_manifest(manifest, schema, session, budgets)?;
            let start = HEADER + manifest.len() + if expanded.is_some() { 4 } else { 0 };
            let material_at = start + entry.len() + 4;
            let material_frame =
                codec::pixels::Frame::read(materials).map_err(|e| invalid(material_at, e))?;
            let material_len = section_size(material_frame.stream, material_at)?;
            let shader_at = material_at + materials.len() + 4 * usize::from(envelope >= 14);
            let shader_stored = shaders.len();
            let shader_len = section_size(shaders, shader_at)?;
            let font_at = shader_at + shader_stored + 4 * usize::from(envelope >= 13);
            let font_stored = fonts.len();
            let font_len = section_size(fonts, font_at)?;
            let sky_at = font_at + font_stored + 4 * usize::from(envelope >= 12);
            let sample_at = sky_at + skies.len() + 4 * usize::from(envelope >= 11);
            let stream_at = sample_at + samples.len() + 4 * usize::from(envelope >= 10);
            let tracker_at = stream_at + streams.len() + 4 * usize::from(envelope >= 6);
            let mesh_at = bytes.len() - mesh.map_or(0, |m| m.len());
            let mut tail = mesh.unwrap_or_default();
            let count = if envelope >= 7 {
                let (word, rest) = tail
                    .split_first_chunk::<4>()
                    .ok_or(invalid(mesh_at, "missing mesh count"))?;
                tail = rest;
                let n = u32::from_le_bytes(*word) as usize;
                if (envelope == 7 && n < 2) || n > tail.len() / (4 + mesh::CHECKSUM + 37) {
                    return Err(invalid(mesh_at, "invalid mesh count"));
                }
                n
            } else {
                usize::from(mesh.is_some())
            };
            use mesh::compact::group::{Group, Part};
            let _directory = budgets
                .reserve(Pool::Temporary, mesh_directory_work(count))
                .map_err(temporary)?;
            let mut parts = Vec::new();
            let mut ids = Vec::new();
            parts.try_reserve_exact(count).map_err(|_| ALLOCATION)?;
            ids.try_reserve_exact(count).map_err(|_| ALLOCATION)?;
            let mut mesh_len = 0usize;
            let mut upload = 0usize;
            let atlas_stored = atlases.len();
            let scene_stored = scene.len();
            let atlas_at = mesh_at - atlas_stored;
            let scene_at = atlas_at - 4 * usize::from(envelope >= 8) - scene_stored;
            let atlas_frame =
                codec::pixels::Frame::read(atlases).map_err(|e| invalid(atlas_at, e))?;
            let atlas_len = section_size(atlas_frame.stream, atlas_at)?;
            let scene_len = section_size(scene, scene_at)?;
            let mut prior = &[][..];
            for _ in 0..count {
                let at = bytes.len() - tail.len();
                let section = if envelope >= 7 {
                    let (word, body) = tail
                        .split_first_chunk::<4>()
                        .ok_or(invalid(at, "missing mesh length"))?;
                    let (section, next) = body
                        .split_at_checked(u32::from_le_bytes(*word) as usize)
                        .ok_or(invalid(at, "invalid mesh length"))?;
                    tail = next;
                    section
                } else {
                    std::mem::take(&mut tail)
                };
                let _work = budgets
                    .reserve(Pool::Temporary, MESH_WORK)
                    .map_err(temporary)?;
                let part = Part::read(section, &mut prior, at).map_err(|e| invalid(at, e))?;
                let record = &part.record;
                let id = record.id;
                if ids
                    .last()
                    .is_some_and(|&prev| prev > id || prev == id && envelope < 9)
                {
                    return Err(invalid(at, "duplicate or unordered mesh ID"));
                }
                ids.push(id);
                upload = upload
                    .checked_add(record.geometry_bytes())
                    .ok_or(invalid(at, "graphics overflow"))?;
                mesh_len = mesh_len
                    .checked_add(record.resident)
                    .ok_or(invalid(at, "mesh length overflow"))?;
                parts.push(part);
            }
            // Check references and frame spans before reserving any resident
            // storage. Walk the same borrowed directory again at decode time
            // so even a large model needs no second table of groups.
            let mut pending = parts.as_slice();
            while let Some(lead) = pending.first() {
                let group = Group::read(pending).map_err(|e| invalid(lead.at, e))?;
                pending = &pending[group.parts.len()..];
            }
            let model_at = bytes.len() - tail.len();
            let (model_stream, model_len) = if envelope == 9 || (envelope >= 10 && !tail.is_empty())
            {
                let (payload, digest) = tail
                    .split_last_chunk::<32>()
                    .ok_or(invalid(model_at, "missing model table"))?;
                if Sha256::digest(payload)[..] != *digest {
                    return Err(invalid(model_at, "model checksum mismatch"));
                }
                let (size, body) = payload
                    .split_first_chunk::<4>()
                    .ok_or(invalid(model_at, "truncated model table"))?;
                let len = u32::from_le_bytes(*size) as usize;
                if len == 0 {
                    return Err(invalid(model_at, "empty model table"));
                }
                (body, len)
            } else {
                if !tail.is_empty() {
                    return Err(invalid(mesh_at, "trailing mesh data"));
                }
                if ids.windows(2).any(|pair| pair[0] == pair[1]) {
                    return Err(invalid(model_at, "duplicate mesh outside model"));
                }
                (tail, 0)
            };
            let mesh_id = ids.as_slice();
            let tracker_plan = if !trackers.is_empty() {
                let _work = budgets
                    .reserve(Pool::Temporary, tracker::SCRATCH)
                    .map_err(temporary)?;
                tracker::Plan::read(trackers, mesh_id).map_err(|e| invalid(tracker_at, e))?
            } else {
                tracker::Plan::default()
            };
            let tracker_len = tracker_plan.len;
            let _decoder = if expanded.is_some() || tracker_len != 0 {
                Some(
                    budgets
                        .reserve(Pool::Temporary, codec::SCRATCH)
                        .map_err(temporary)?,
                )
            } else {
                None
            };
            let stream_stored = streams.len();
            let stream_error = |e| invalid(stream_at, e);
            let (streams, stream_charge) = if streams.is_empty() {
                (
                    Vec::new(),
                    budgets.reserve(Pool::Resident, 0).map_err(resident_error)?,
                )
            } else {
                let _work = budgets
                    .reserve(Pool::Temporary, opus::SCRATCH)
                    .map_err(temporary)?;
                let (frame, digest) = streams
                    .split_last_chunk::<32>()
                    .ok_or_else(|| stream_error("missing Opus digest"))?;
                if Sha256::digest(frame)[..] != *digest {
                    return Err(stream_error("Opus checksum mismatch"));
                }
                let delta = frame.strip_prefix(opus::DELTA);
                let frame = delta.unwrap_or(frame);
                let len = section_size(frame, stream_at)?;
                let charge = budgets
                    .reserve(Pool::Resident, len)
                    .map_err(resident_error)?;
                let mut data = decode_section(frame, len, stream_at)?;
                if delta.is_some() {
                    opus::convert(&mut data, opus::Index::Offsets).map_err(stream_error)?;
                }
                opus::validate(&data, mesh_id, &tracker_plan).map_err(stream_error)?;
                (data, charge)
            };
            let _sample_work = budgets
                .reserve(
                    Pool::Temporary,
                    if samples.is_empty() {
                        0
                    } else {
                        samples::SCRATCH
                    },
                )
                .map_err(temporary)?;
            let directory = samples::directory(samples).map_err(|e| invalid(sample_at, e))?;
            let sample_directory = budgets
                .reserve(Pool::Resident, samples::directory_bytes(directory.count))
                .map_err(resident_error)?;
            let (mut bank, pcm_bytes) = samples::Bank::plan(
                directory,
                budgets.remaining(Pool::Resident) / 2,
                mesh_id,
                &streams,
                &tracker_plan,
            )
            .map_err(|e| e.in_rom(sample_at))?;
            // Validate samples first, but leave room for scene admission.
            // When both cannot fit, check blocks without storing PCM and
            // report the budget fault only after checking the scene.
            let sample_pcm =
                if pcm_bytes <= budgets.remaining(Pool::Resident).saturating_sub(scene_len) {
                    let charge = budgets
                        .reserve(Pool::Resident, pcm_bytes)
                        .map_err(resident_error)?;
                    let parallel = matches!(recipes, Recipes::Generate(_)).then_some(budgets);
                    bank.decode(directory.rows, pcm_bytes, parallel)
                        .map_err(|e| e.in_rom(sample_at))?;
                    Some(charge)
                } else {
                    bank.check_blocks(directory.rows)
                        .map_err(|e| e.in_rom(sample_at))?;
                    None
                };
            let sky_error = |e| invalid(sky_at, e);
            let sky = sky::plan(skies, |id| {
                mesh_id.binary_search(&id).is_ok() || bank.index(id).is_some()
            })
            .map_err(sky_error)?;
            let sky_frame = codec::pixels::Frame::read(sky.stream).map_err(sky_error)?;
            if section_size(sky_frame.stream, sky_at)? != sky.pixels {
                return Err(sky_error("invalid sky pixel length"));
            }
            if !skies.is_empty() {
                sky.check_music(&streams, &tracker_plan)
                    .map_err(sky_error)?;
            }
            upload = upload
                .checked_add(sky.pixels)
                .ok_or_else(|| sky_error("sky graphics length overflow"))?;

            if expanded.is_none() {
                std::str::from_utf8(entry)
                    .map_err(|e| invalid(start + e.valid_up_to(), "expected UTF-8 Luau source"))?;
                check_text(entry, start)?;
            }
            let graphics = |bytes| {
                budgets.hold_graphics(bytes).map_err(|_| {
                    RomError(
                        mesh_at,
                        std::borrow::Cow::Borrowed("planned graphics budget exceeded"),
                        "free assets and retry",
                        Cause::Rom,
                    )
                })
            };
            let base_upload = graphics(upload)?;
            // Reserve only the scene until all of its references and transforms check out.
            let scene_charge = budgets.hold_resident(scene_len).map_err(resident_error)?;
            let scene = decode_section(scene, scene_len, scene_at)?;
            let scene_work = if !scene.is_empty() {
                let _work = budgets
                    .reserve(Pool::Temporary, scene::SCRATCH)
                    .map_err(temporary)?;
                scene::scan(&scene, Some(mesh_id), |_| {})
                    .map_err(|cause| invalid(scene_at, cause))?
            } else {
                0
            };

            let len = expanded.unwrap_or(entry.len());
            let total = manifest
                .len()
                .checked_add(len)
                .and_then(|n| n.checked_add(mesh_len))
                .and_then(|n| n.checked_add(model_len))
                .and_then(|n| n.checked_add(atlas_len))
                .and_then(|n| n.checked_add(shader_len))
                .and_then(|n| n.checked_add(material_len))
                .and_then(|n| n.checked_add(font_len))
                .and_then(|n| n.checked_add(sky.directory.len()))
                .and_then(|n| n.checked_add(sky.pixels))
                .and_then(|n| n.checked_add(mesh::directory_bytes(count)))
                .and_then(|n| n.checked_add(scene_len))
                .and_then(|n| n.checked_add(tracker_len))
                .and_then(|n| n.checked_add(streams.len()))
                .and_then(|n| n.checked_add(pcm_bytes))
                .ok_or(invalid(start, "length overflow"))?;
            let mut material_upload = 0usize;
            let art_len =
                atlas_len + mesh::directory_bytes(count) + sky.directory.len() + sky.pixels;
            let sample_pcm = sample_pcm.ok_or_else(|| resident_error(Pool::Resident))?;
            let tracker_charge = budgets
                .reserve(Pool::Resident, tracker_len)
                .map_err(resident_error)?;
            let mut art_charge = budgets
                .hold_resident(art_len + manifest.len())
                .map_err(resident_error)?;
            let resident = budgets
                .reserve(Pool::Resident, len)
                .map_err(resident_error)?;
            let mesh_charge = budgets.hold_resident(mesh_len).map_err(resident_error)?;
            let atlases = decode_section(atlas_frame, atlas_len, atlas_at)?;
            let mut images = atlases.as_slice();
            let mut atlas_count = 0;
            let mut previous = 2;
            while !images.is_empty() {
                let image = atlas(&mut images)
                    .ok_or(invalid(atlas_at, "invalid atlas dimensions or length"))?;
                if image.id <= previous {
                    return Err(invalid(
                        atlas_at,
                        "reserved, duplicate or unordered atlas ID",
                    ));
                }
                previous = image.id;
                atlas_count += 1;
                material_upload += image.pixels.len();
            }
            let mut canvas_admissions = Vec::new();
            let (fonts, shaders) = if fonts.is_empty() && shaders.is_empty() {
                (None, None)
            } else {
                // Only admission needs the sheet dimensions. Reuse the validated
                // ID order, so many faces on one atlas never rescan its pixels.
                let _index = budgets
                    .reserve(Pool::Temporary, atlas_count * size_of::<[u32; 3]>())
                    .map_err(temporary)?;
                let mut sizes = Vec::new();
                sizes
                    .try_reserve_exact(atlas_count)
                    .map_err(|_| ALLOCATION)?;
                let mut images = atlases.as_slice();
                for _ in 0..atlas_count {
                    let image = atlas(&mut images).expect("validated atlas");
                    sizes.push([image.id, image.size[0], image.size[1]]);
                }
                let shaders = if shaders.is_empty() {
                    None
                } else {
                    let _resident = budgets.hold_resident(shader_len).map_err(resident_error)?;
                    let bytes = decode_section(shaders, shader_len, shader_at)?;
                    let count = super::shader::validate(&bytes, sizes.iter().map(|s| s[0]))
                        .map_err(|e| {
                            RomError(shader_at, e.into(), "re-export shaders", Cause::Rom)
                        })?;
                    let index = count * size_of::<super::shader::CanvasAdmission>();
                    art_charge.absorb(budgets.hold_resident(index).map_err(resident_error)?);
                    canvas_admissions
                        .try_reserve_exact(count)
                        .map_err(|_| ALLOCATION)?;
                    let admission = super::shader::admit(
                        &bytes,
                        manifest,
                        budgets,
                        Some(&mut canvas_admissions),
                    );
                    admission.map_err(|issue| {
                        RomError(
                            shader_at,
                            issue.to_string().into(),
                            if issue.phase == "workspace" {
                                "retry"
                            } else {
                                "re-export shaders"
                            },
                            Cause::Shader(issue),
                        )
                    })?;
                    Some(std::rc::Rc::new(AssetBytes { bytes, _resident }))
                };
                let fonts = if fonts.is_empty() {
                    None
                } else {
                    let _resident = budgets.hold_resident(font_len).map_err(resident_error)?;
                    let bytes = decode_section(fonts, font_len, font_at)?;
                    super::font::check(&bytes, |id, [w, h]| {
                        sizes
                            .binary_search_by_key(&id, |s| s[0])
                            .is_ok_and(|i| w <= sizes[i][1] && h <= sizes[i][2])
                    })
                    .map_err(|e| invalid(font_at, e))?;
                    Some(std::rc::Rc::new(AssetBytes { bytes, _resident }))
                };
                (fonts, shaders)
            };
            drop(_sample_work);
            let models = if model_len != 0 {
                let charge = budgets.hold_resident(model_len).map_err(resident_error)?;
                let directory = decode_section(model_stream, model_len, model_at)?;
                let nodes = model::rest_count(&directory).map_err(|e| invalid(model_at, e))?;
                let placements = budgets
                    .hold_resident(nodes * size_of::<model::Rest>())
                    .map_err(resident_error)?;
                let mut rest = Vec::new();
                rest.try_reserve_exact(nodes).map_err(|_| ALLOCATION)?;
                let mut data = directory.as_slice();
                let mut next = 0;
                while !data.is_empty() {
                    let m = model::Model::read(&mut data).map_err(|e| invalid(model_at, e))?;
                    let end = m
                        .first
                        .checked_add(m.parts)
                        .filter(|&n| n <= ids.len())
                        .ok_or(invalid(model_at, "model outside mesh table"))?;
                    if m.first < next
                        || ids[m.first..end].iter().any(|id| *id != ids[m.first])
                        || (next..=m.first).any(|i| i > 0 && ids[i - 1] == ids[i])
                    {
                        return Err(invalid(model_at, "invalid model mesh group"));
                    }
                    let _scratch = budgets
                        .reserve(Pool::Temporary, m.scratch())
                        .map_err(temporary)?;
                    m.validate(|node| rest.push(node))
                        .map_err(|e| invalid(model_at, e))?;
                    next = end;
                }
                if (next..ids.len()).any(|i| i > 0 && ids[i - 1] == ids[i]) {
                    return Err(invalid(model_at, "duplicate mesh outside model"));
                }
                debug_assert_eq!(rest.len(), nodes);
                debug_assert_eq!(rest.capacity(), nodes);
                Some(std::rc::Rc::new(ModelData {
                    bytes: directory,
                    rest,
                    _directory: charge,
                    _placements: placements,
                }))
            } else {
                None
            };
            let mut first = mesh::Entry::default();
            let mut rest = Vec::new();
            rest.try_reserve_exact(count.saturating_sub(1))
                .map_err(|_| ALLOCATION)?;
            let mut mesh = Vec::new();
            mesh.try_reserve_exact(mesh_len).map_err(|_| ALLOCATION)?;
            mesh.resize(mesh_len, 0);
            let mut mesh_end = 0;
            let mut rig_end = 0;
            let mut pending = parts.as_slice();
            while let Some(lead) = pending.first() {
                let group = Group::read(pending).map_err(|e| invalid(lead.at, e))?;
                let _work = budgets
                    .reserve(Pool::Temporary, MESH_WORK + group.scratch)
                    .map_err(temporary)?;
                let data = group.inflate().map_err(|e| e.in_rom(lead.at))?;
                for (i, part) in group.parts.iter().enumerate() {
                    let record = &part.record;
                    let at = part.at;
                    let start = mesh_end;
                    let end = start + record.resident;
                    let bytes = &mut mesh[start..end];
                    record
                        .install(bytes, |dst| group.expand(i, &data, dst))
                        .map_err(|e| e.in_rom(at))?;
                    let (cost, inline) = mesh::validate_geometry(bytes, record.quantized())
                        .map_err(|e| invalid(at, e))?;
                    // Move only the rig. The next decode begins directly after
                    // this mesh, so later geometry never needs to slide down.
                    mesh_end = end - inline;
                    rig_end += inline;
                    if inline != 0 {
                        mesh.copy_within(mesh_end..end, mesh_len - rig_end);
                    }
                    material_upload = material_upload
                        .checked_add(cost - record.geometry_bytes())
                        .ok_or(invalid(at, "graphics overflow"))?;
                    let entry = mesh::Entry {
                        end: mesh_end as u32,
                        skin_end: rig_end as u32,
                        skin_version: mesh[start],
                        stored: part.stored as u32,
                        storage: record.storage(),
                        body_source: record
                            .alias()
                            .map_or(0, |owner| (count - pending.len() + owner + 1) as u32),
                        paint: 0,
                        packing: record.encoding(),
                    };
                    if first.end == 0 {
                        first = entry;
                    } else {
                        rest.push(entry);
                    }
                }
                pending = &pending[group.parts.len()..];
            }
            drop(parts);
            debug_assert_eq!(mesh_end + rig_end, mesh_len);
            let table = models.as_ref().map_or(&[][..], |m| m.bytes.as_slice());
            for (start, group) in groups(count, model_directory(table)) {
                if let Some(rig) = group.and_then(|m| m.rig) {
                    rig.check_geometry(|i| {
                        part_range(first, &rest, start + i).1.skin_version == 11
                    })
                    .map_err(|e| invalid(model_at, e))?;
                }
                for i in 0..group.map_or(1, |m| m.parts) {
                    let index = start + i;
                    let part = raw_part(&mesh, &[], first, &rest, index)
                        .link_rig(group, i)
                        .map_err(|e| invalid(model_at, e))?;
                    if group.is_some_and(|m| m.rig.is_some()) {
                        part.validate_weights().map_err(|e| invalid(mesh_at, e))?;
                    }
                    if let Some(images) = part.images {
                        images
                            .check_sources(index, |from| {
                                raw_part(&mesh, &[], first, &rest, from).images
                            })
                            .map_err(|e| invalid(mesh_at, e))?;
                    }
                    if let Some(owner) = group.and_then(|m| m.paint(i)) {
                        let owner = start + owner;
                        part.with_paint(raw_part(&mesh, &[], first, &rest, owner), index - owner)
                            .map_err(|e| invalid(model_at, e))?;
                        rest[index - 1].paint = (owner + 1) as u32;
                    } else if part.missing_layers() {
                        return Err(invalid(mesh_at, "missing material layers"));
                    }
                }
            }
            let materials = if materials.is_empty() {
                None
            } else {
                let _resident = budgets
                    .hold_resident(material_len)
                    .map_err(resident_error)?;
                let bytes = decode_section(material_frame, material_len, material_at)?;
                let plan =
                    MaterialPlan::read(&bytes, &scene, table, mesh_id, budgets, material_at)?;
                material_upload += plan
                    .check(&bytes, count, |index| {
                        (
                            raw_part(&mesh, &[], first, &rest, index),
                            part_range(first, &rest, index).1,
                        )
                    })
                    .map_err(|why| invalid(material_at, why))?;
                if let Some(payload) = plan.recipes(&bytes) {
                    match &mut recipes {
                        Recipes::Inspect(report) => {
                            **report = inspect::recipes(payload, material_at)?
                        }
                        // The generator reserves its own output and passes
                        // that charge on to the uploaded artwork.
                        Recipes::Generate(_) => material_upload -= plan.generated_upload,
                        Recipes::Defer => {}
                    }
                }
                Some(bindings::Materials {
                    stored: materials.len(),
                    data: AssetBytes { bytes, _resident },
                    plan,
                    generated: None,
                })
            };
            let mut graphics_charge = base_upload;
            graphics_charge.absorb(graphics(material_upload)?);
            let copy = |bytes: &[u8]| {
                let mut owned = Vec::new();
                owned
                    .try_reserve_exact(bytes.len())
                    .map_err(|_| ALLOCATION)?;
                owned.extend_from_slice(bytes);
                Ok::<_, RomError>(owned)
            };
            let declarations = copy(manifest)?;

            let sky_directory = copy(sky.directory)?;
            let sky_pixels = decode_section(sky_frame, sky.pixels, sky_at)?;
            let modules = if tracker_len != 0 {
                let _work = budgets
                    .reserve(Pool::Temporary, tracker::SCRATCH)
                    .map_err(temporary)?;
                tracker_plan.decode().map_err(|e| e.in_rom(tracker_at))?
            } else {
                tracker::Modules::default()
            };
            let mut text = Vec::new();
            text.try_reserve_exact(len).map_err(|_| ALLOCATION)?;
            if expanded.is_some() {
                text.resize(len, 0);
                codec::decode(entry, &mut text).map_err(|e| e.in_rom(start))?;
                check_text(&text, start)?;
            } else {
                text.extend_from_slice(entry);
            }
            debug_assert_eq!(
                declarations.capacity()
                    + text.capacity()
                    + mesh.capacity()
                    + models.as_ref().map_or(0, |m| m.bytes.capacity())
                    + atlases.capacity()
                    + shaders.as_ref().map_or(0, |s| s.bytes.capacity())
                    + canvas_admissions.capacity() * size_of::<super::shader::CanvasAdmission>()
                    + materials.as_ref().map_or(0, |m| m.data.bytes.capacity())
                    + fonts.as_ref().map_or(0, |f| f.bytes.capacity())
                    + sky_directory.capacity()
                    + sky_pixels.capacity()
                    + rest.capacity() * size_of::<mesh::Entry>()
                    + scene.capacity()
                    + streams.capacity()
                    + bank.pcm_bytes()
                    + modules.bytes.capacity(),
                total + size_of_val(canvas_admissions.as_slice())
            );
            let mut rom = Rom {
                envelope,
                packaged: bytes.len(),
                entry_stored: entry.len(),
                tracker_stored: trackers.len(),
                stream_stored,
                sample_stored: samples.len(),
                sky_stored: skies.len(),
                model_stored: tail.len(),
                scene: (!scene.is_empty()).then(|| {
                    std::rc::Rc::new(AssetBytes {
                        bytes: scene,
                        _resident: scene_charge,
                    })
                }),
                scene_stored,
                atlas_stored,
                shader_stored,
                font_stored,
                fonts,
                scene_work,
                modes_end,
                declarations_end,
                schema,
                title_start,
                source: String::from_utf8(text)
                    .map_err(|_| invalid(start, "expected UTF-8 Luau source"))?,
                duration,
                budgets,
                _resident: resident,
                audio: SoundBank {
                    bank,
                    _sample_directory: sample_directory,
                    _stream_charge: stream_charge,
                    trackers: modules,
                    streams,
                    _tracker_charge: tracker_charge,
                    _sample_pcm: sample_pcm,
                },
                art: Artwork {
                    manifest: declarations,
                    shaders,
                    canvas_admissions,
                    descriptions,
                    uploaded: false,
                    first,
                    rest,
                    models,
                    skins: None,
                    animations: None,
                    materials,
                    mesh: std::rc::Rc::new(AssetBytes {
                        bytes: mesh,
                        _resident: mesh_charge,
                    }),
                    sky_directory,
                    sky_pixels,
                    atlases,
                    atlas_count,
                    graphics: graphics_charge,
                    _resident: art_charge,
                },
            };
            if let Some(shaders) = &rom.shaders {
                // Mesh IDs include every model part. The audio iterators visit
                // logical aliases as well as the owners of shared payloads.
                let names = mesh_id
                    .iter()
                    .copied()
                    .chain(rom.sky_names().map(|(id, _)| id))
                    .chain(rom.samples().map(|sample| sample.id))
                    .chain(rom.audio().music().map(|(id, _)| id));
                super::shader::check_ids(shaders.data(), names)
                    .map_err(|e| RomError(shader_at, e.into(), "re-export shaders", Cause::Rom))?;
            }
            // Mesh names and admission scratch need not compete with the
            // Texture VM for the same temporary pool.
            drop(ids);
            drop(_directory);
            drop(_scratch);
            drop(_decoder);
            drop(package);
            drop(staging);
            // Include all native assets in the same peak as check_structure
            // and export before reserving the transient Texture handoff.
            rom.art.detach_rigs(budgets)?;
            rom.art.animations = Animations::prepare(&rom.art, budgets)?;
            if let Recipes::Generate(cache) = recipes
                && let Some(m) = &mut rom.art.materials
            {
                m.prepare(budgets, &mut rom.art.graphics, material_at, cache)?;
            }
            Ok(rom)
        })
    }
}

// Pass only a bounded slice to Read, never a growable Vec. Initialize in blocks
// so a short or malformed input doesn't require touching the full ceiling.
/// A library hint only. Check the envelope and declarations, then fingerprint
/// the complete file without decoding assets. None means no control layout.
/// Opening a game still requires full admission from the chosen file.
pub fn library_digest(budgets: &Budgets, input: impl Read) -> Result<Option<[u8; 32]>, RomError> {
    let _charge = budgets
        .reserve(Pool::Temporary, ACQUISITION + scratch())
        .map_err(temporary)?;
    let bytes = acquire(input)?;
    let file = sections(&bytes)?;
    let index = check_manifest(file.manifest, file.schema, None, budgets)?;
    Ok((index.modes_end != index.declarations_end).then(|| Sha256::digest(&bytes).into()))
}

fn acquire(mut input: impl Read) -> Result<Vec<u8>, RomError> {
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(ACQUISITION)
        .map_err(|_| ALLOCATION)?;
    let mut used = 0;
    while used < ACQUISITION {
        if used == bytes.len() {
            bytes.resize((used + 64 * 1024).min(ACQUISITION), 0);
        }
        match input.read(&mut bytes[used..]) {
            Ok(0) => break,
            Ok(n) => used += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => {
                return Err(RomError(
                    used,
                    std::borrow::Cow::Borrowed("read failed"),
                    "retry with a complete file",
                    Cause::Host,
                ));
            }
        }
    }
    bytes.truncate(used);
    debug_assert_eq!(bytes.capacity(), ACQUISITION);
    Ok(bytes)
}

pub(crate) fn check_text(entry: &[u8], start: usize) -> Result<(), RomError> {
    // Luau bytecode can be valid UTF-8. Versions overlapping whitespace
    // are followed by a control byte. Never auto-detect at launch.
    let first = entry.iter().find(|&&b| !matches!(b, 9..=13 | b' '));
    if entry.is_empty() || entry.contains(&0) || first.is_some_and(u8::is_ascii_control) {
        return Err(invalid(start, "expected text source, not bytecode"));
    }
    Ok(())
}

pub(super) fn atlas<'a>(bytes: &mut &'a [u8]) -> Option<ax_graphics::canvas::Atlas<'a>> {
    let (header, data) = bytes.split_first_chunk::<12>()?;
    let [id, w, h] =
        std::array::from_fn(|i| u32::from_le_bytes(header[i * 4..i * 4 + 4].try_into().unwrap()));
    if w.min(h) == 0 || w.max(h) > u32::from(u16::MAX) {
        return None;
    }
    let (pixels, tail) =
        data.split_at_checked(usize::try_from(u64::from(w) * u64::from(h) * 4).ok()?)?;
    *bytes = tail;
    Some(ax_graphics::canvas::Atlas {
        id,
        size: [w, h],
        pixels,
    })
}

struct Sections<'a> {
    materials: &'a [u8],
    shaders: &'a [u8],
    fonts: &'a [u8],
    skies: &'a [u8],
    atlases: &'a [u8],
    envelope: u16,
    manifest: &'a [u8],
    schema: u16,
    entry: &'a [u8],
    expanded: Option<usize>,
    mesh: Option<&'a [u8]>,
    scene: &'a [u8],
    trackers: &'a [u8],
    streams: &'a [u8],
    samples: &'a [u8],
}

fn section_size(frame: &[u8], at: usize) -> Result<usize, RomError> {
    if frame.is_empty() {
        return Ok(0);
    }
    let n = codec::expanded(frame).map_err(|e| invalid(at, e))?;
    if n == 0 {
        return Err(invalid(at, "empty compressed section"));
    }
    Ok(n)
}

// The caller holds the resident reservation for this destination.
fn decode_section<'a>(
    frame: impl Into<codec::pixels::Frame<'a>>,
    len: usize,
    at: usize,
) -> Result<Vec<u8>, RomError> {
    let mut data = Vec::new();
    if len != 0 {
        data.try_reserve_exact(len).map_err(|_| ALLOCATION)?;
        data.resize(len, 0);
        frame.into().decode(&mut data).map_err(|e| e.in_rom(at))?;
    }
    Ok(data)
}

fn sections(bytes: &[u8]) -> Result<Sections<'_>, RomError> {
    check_packaged_size(bytes).map_err(|_| {
        RomError(
            MAX_PACKAGED_BYTES,
            std::borrow::Cow::Borrowed("exceeds 16777216 bytes"),
            "reduce the package",
            Cause::Rom,
        )
    })?;
    let (header, body) = bytes
        .split_at_checked(HEADER)
        .ok_or(invalid(0, "truncated header"))?;
    let release = &header[..4] == codec::MAGIC;
    if !release && &header[..4] != b"AXCR" {
        return Err(invalid(0, "expected AXZ1"));
    }
    let envelope = u16::from_le_bytes(header[4..6].try_into().unwrap());
    let compressed = match envelope {
        1 if !release => false,
        2..=14 if release => true,
        2..=14 => return Err(invalid(4, "development ROM. Re-export with this DevKit")),
        _ => return Err(invalid(4, "unsupported envelope")),
    };
    let schema = u16::from_le_bytes(header[6..8].try_into().unwrap());
    if !matches!(schema, 1..=32)
        || ((schema - 1) & 8 != 0 && (schema - 1) & 1 == 0)
        || (!compressed && schema != 1)
    {
        return Err(invalid(6, "unsupported schema"));
    }
    let flags = schema - 1;
    let (actions, titled, defaults) = (flags & 1 != 0, flags & 2 != 0, flags & 4 != 0);
    let length = |at| {
        let word = u32::from_le_bytes(header[at..at + 4].try_into().unwrap());
        usize::try_from(word).map_err(|_| invalid(at, "length overflow"))
    };
    let m = length(8)?;
    let extra = usize::from(flags & super::MODE_LIMITS != 0) * MAX_MODES
        + usize::from(actions) * MAX_ACTION_BYTES
        + usize::from(defaults) * (1 + super::MAX_PARAMS * (1 + MAX_ID_BYTES + 4));
    if m < 14 + usize::from(actions) || (!titled && flags & 8 == 0 && m > MAX_MANIFEST + extra) {
        return Err(invalid(8, "invalid manifest length"));
    }
    let s = length(12)?;
    let (manifest, tail) = body
        .split_at_checked(m)
        .ok_or(invalid(8, "truncated manifest"))?;
    let (entry, expanded) = if compressed {
        let (word, stream) = tail
            .split_first_chunk::<4>()
            .ok_or(invalid(HEADER + m, "missing expanded length"))?;
        let len = usize::try_from(u32::from_le_bytes(*word))
            .map_err(|_| invalid(HEADER + m, "length overflow"))?;
        if len == 0 {
            return Err(invalid(HEADER + m, "empty source"));
        }
        (stream, Some(len))
    } else {
        (tail, None)
    };
    let mut scene = &[][..];
    let mut trackers = &[][..];
    let mut streams = &[][..];
    let mut materials = &[][..];
    let mut shaders = &[][..];
    let mut fonts = &[][..];
    let mut skies = &[][..];
    let mut samples = &[][..];
    let mut atlases = &[][..];
    let (entry, mesh) = if envelope >= 3 {
        let (stream, mut section) = entry
            .split_at_checked(s)
            .ok_or(invalid(12, "truncated source"))?;
        // A section must be present and nonempty in its first envelope.
        // Later envelopes may have an empty earlier section before new data.
        let mut take = |since, missing, bad| {
            if envelope < since {
                return Ok(&[][..]);
            }
            let at = bytes.len() - section.len();
            let (word, rest) = section
                .split_first_chunk::<4>()
                .ok_or(invalid(at, missing))?;
            let (block, tail) = rest
                .split_at_checked(u32::from_le_bytes(*word) as usize)
                .filter(|(b, _)| !b.is_empty() || envelope > since)
                .ok_or(invalid(at, bad))?;
            section = tail;
            Ok::<_, RomError>(block)
        };
        materials = take(14, "missing material length", "invalid material length")?;
        shaders = take(13, "missing shader length", "invalid shader length")?;
        fonts = take(12, "missing font length", "invalid font length")?;
        skies = take(11, "missing sky length", "invalid sky length")?;
        samples = take(10, "missing sample length", "invalid sample length")?;
        streams = take(6, "missing stream length", "invalid stream length")?;
        trackers = take(5, "missing tracker length", "invalid tracker length")?;
        scene = take(4, "missing scene length", "invalid scene length")?;
        atlases = take(8, "missing atlas length", "invalid atlas length")?;
        (
            stream,
            (envelope == 3 || !section.is_empty()).then_some(section),
        )
    } else {
        (entry, None)
    };
    if s == 0 || s != entry.len() {
        return Err(invalid(12, "source length must fill the remaining file"));
    }
    Ok(Sections {
        materials,
        shaders,
        fonts,
        skies,
        atlases,
        envelope,
        trackers,
        streams,
        samples,
        mesh,
        scene,
        manifest,
        schema,
        entry,
        expanded,
    })
}

struct Records<'a> {
    rest: &'a [u8],
    at: usize,
}
impl<'a> Records<'a> {
    fn take(&mut self, len: usize) -> Result<&'a [u8], RomError> {
        let (record, rest) = self
            .rest
            .split_at_checked(len)
            .ok_or(invalid(self.at, "truncated record"))?;
        self.rest = rest;
        self.at += len;
        Ok(record)
    }
    fn record<T: bitcode::Decode<'a>>(&mut self, len: usize) -> Result<T, RomError> {
        let at = self.at;
        bitcode::decode(self.take(len)?).map_err(|_| invalid(at, "invalid bitcode record"))
    }
}

fn read_defaults(
    bytes: &[u8],
    start: usize,
    mut visit: impl FnMut(&str, i32),
) -> Result<usize, RomError> {
    let mut r = Records {
        rest: &bytes[start..],
        at: HEADER + start,
    };
    let count = usize::from(r.take(1)?[0]);
    if !(1..=super::MAX_PARAMS).contains(&count) {
        return Err(invalid(HEADER + start, "invalid default parameter count"));
    }
    let mut previous = None;
    for _ in 0..count {
        let at = r.at;
        let size = usize::from(*r.rest.first().ok_or(invalid(at, "missing parameter"))?);
        let key: &str = r.record(size + 1)?;
        if !valid_id(key) || previous >= Some(key) {
            return Err(invalid(at, "invalid or unordered parameter ID"));
        }
        previous = Some(key);
        visit(key, i32::from_le_bytes(r.take(4)?.try_into().unwrap()));
    }
    Ok(r.at - HEADER)
}

/// Admission for a selected session needs only the compiled declarations. Run
/// the same checks during authoring even when an asset cannot be decoded.
pub(super) struct ManifestIndex {
    duration: Option<Duration>,
    modes_end: usize,
    declarations_end: usize,
    descriptions: Descriptions,
    title_start: usize,
}

pub(super) fn check_manifest(
    manifest: &[u8],
    schema: u16,
    session: Option<&Context>,
    budgets: &Budgets,
) -> Result<ManifestIndex, RomError> {
    let mut selected = None;
    let (duration, modes_end) = scan(manifest, schema, |mode, _| {
        if let Some(ctx) = session
            && ctx.mode == mode.id
        {
            selected = Some(ctx.check_mode(MATCH_CONTRACT_VERSION, Some(&mode)));
        }
    })?;
    let flags = schema - 1;
    let mut descriptions = [const { 0..0 }; ActionSchema::MAX_ACTIONS];
    let declarations_end = if flags & 1 != 0 {
        read_actions(manifest, modes_end, schema, budgets, |rows, hints| {
            ActionSchema::validate(rows)?;
            for (range, &(_, text)) in descriptions.iter_mut().zip(hints) {
                if !text.is_empty() {
                    let start = text.as_ptr().addr() - manifest.as_ptr().addr();
                    *range = start as u32..(start + text.len()) as u32;
                }
            }
            Ok(())
        })?
        .1
    } else {
        modes_end
    };
    let mut inherited = 0;
    let title_start = if flags & 4 != 0 {
        read_defaults(manifest, declarations_end, |key, _| {
            if session.is_some_and(|ctx| !ctx.params.contains_key(key)) {
                inherited += 1;
            }
        })?
    } else {
        declarations_end
    };
    let tail = &manifest[title_start..];
    if flags & 2 != 0 {
        if !std::str::from_utf8(tail).is_ok_and(super::valid_title) {
            return Err(invalid(HEADER + title_start, "invalid cartridge title"));
        }
    } else if !tail.is_empty() {
        return Err(invalid(HEADER + title_start, "trailing manifest data"));
    }
    if let Some(ctx) = session {
        selected
            .unwrap_or_else(|| ctx.check_mode(MATCH_CONTRACT_VERSION, None))
            .and_then(|()| {
                (ctx.params.len() + inherited <= super::MAX_PARAMS)
                    .then_some(())
                    .ok_or("too many session parameters after applying defaults")
            })
            .map_err(|cause| {
                RomError(
                    HEADER,
                    cause.into(),
                    "choose a supported session",
                    Cause::Session,
                )
            })?;
    }
    Ok(ManifestIndex {
        duration,
        modes_end,
        declarations_end,
        descriptions,
        title_start,
    })
}

fn scan(
    bytes: &[u8],
    schema: u16,
    mut visit: impl FnMut(Mode<'_>, usize),
) -> Result<(Option<Duration>, usize), RomError> {
    let mut r = Records {
        rest: bytes,
        at: HEADER,
    };
    let (version, n, tag, lo, hi): Prefix = r.record(9)?;
    if version != MATCH_CONTRACT_VERSION {
        return Err(invalid(16, "unsupported match contract"));
    }
    let n = usize::from(n);
    if !(1..=MAX_MODES).contains(&n) || n > r.rest.len() / 5 {
        return Err(invalid(18, "invalid mode count or insufficient records"));
    }
    let duration = match tag {
        0 if lo == 0 && hi == 0 => None,
        1 => Some(Duration::from_secs(u64::from(lo) | (u64::from(hi) << 16))),
        _ => return Err(invalid(20, "invalid duration tag or words")),
    };
    let mut previous_id = None;
    let mut layouts = [Layout {
        players: 0,
        team_sizes: &[],
    }; MAX_LAYOUTS];
    for _ in 0..n {
        let at = r.at;
        let k = usize::from(*r.rest.first().ok_or(invalid(at, "missing mode"))?);
        if !(1..=MAX_ID_BYTES).contains(&k) {
            return Err(invalid(at, "expected 1-32 mode ID bytes"));
        }
        let (id, count): (&str, u8) = r.record(k + 2)?;
        if !valid_id(id) {
            return Err(invalid(at + 1, "invalid mode ID"));
        }
        if previous_id >= Some(id) {
            return Err(invalid(at, "expected strictly increasing mode IDs"));
        }
        previous_id = Some(id);
        let count = usize::from(count);
        if !(1..=MAX_LAYOUTS).contains(&count) {
            return Err(invalid(r.at - 1, "expected 1-64 layouts"));
        }
        let limit = if (schema - 1) & super::MODE_LIMITS != 0 {
            let limit = usize::from(r.record::<u8>(1)?);
            if !(1..=crate::input::MAX_LOCAL_PLAYERS).contains(&limit) {
                return Err(invalid(r.at - 1, "invalid max_local_players"));
            }
            limit
        } else {
            crate::input::MAX_LOCAL_PLAYERS
        };
        if count > r.rest.len() / 2 {
            return Err(invalid(r.at, "missing layouts"));
        }
        let mut previous = None;
        for layout in &mut layouts[..count] {
            let at = r.at;
            let (players, teams): (u8, u8) = r.record(2)?;
            let teams = usize::from(teams);
            if !valid_counts(players, teams) {
                return Err(invalid(at, "invalid player or team count"));
            }
            let sizes = r
                .rest
                .get(..teams)
                .ok_or(invalid(r.at, "missing team sizes"))?;
            // Each singleton u8 is its own byte on this pin; borrow that same slice.
            for &size in sizes {
                if r.record::<u8>(1)? != size {
                    return Err(invalid(at, "invalid team encoding"));
                }
            }
            if !sizes.is_sorted() || !valid_sizes(players, sizes) {
                return Err(invalid(
                    at,
                    "expected positive sorted sizes totaling players",
                ));
            }
            if previous >= Some((players, sizes)) {
                return Err(invalid(at, "expected strictly increasing layouts"));
            }
            previous = Some((players, sizes));
            *layout = Layout {
                players,
                team_sizes: sizes,
            };
        }
        visit(
            Mode {
                id,
                layouts: &layouts[..count],
            },
            limit,
        );
    }
    Ok((duration, r.at - HEADER))
}

fn read_actions<T>(
    bytes: &[u8],
    start: usize,
    schema: u16,
    budgets: &Budgets,
    consume: impl FnOnce(
        &[Action<'_>],
        &[(ButtonDefaults, &str)],
    ) -> Result<T, crate::input::ActionError>,
) -> Result<(T, usize), RomError> {
    let described = (schema - 1) & 8 != 0;
    let _views = budgets
        .reserve(
            Pool::Temporary,
            size_of::<Actions>() + usize::from(described) * size_of::<Hints>(),
        )
        .map_err(temporary)?;
    let mut r = Records {
        rest: &bytes[start..],
        at: HEADER + start,
    };
    let count = usize::from(r.record::<u8>(1)?);
    if start > MAX_MANIFEST || count > ActionSchema::MAX_ACTIONS || count > r.rest.len() / 3 {
        return Err(invalid(
            HEADER + start,
            "invalid action count or insufficient records",
        ));
    }
    let mut actions = [Action {
        name: "",
        kind: ActionKind::Button,
    }; ActionSchema::MAX_ACTIONS];
    for action in &mut actions[..count] {
        let len = usize::from(*r.rest.first().ok_or(invalid(r.at, "missing action"))?);
        if !(1..=ActionSchema::MAX_NAME).contains(&len) {
            return Err(invalid(r.at, "invalid action name length"));
        }
        let (name, tag): (&str, u8) = r.record(len + 2)?;
        let kind = match tag {
            0 => ActionKind::Button,
            1 => ActionKind::Scalar,
            2 => ActionKind::Vector,
            3 => ActionKind::Delta,
            _ => return Err(invalid(r.at - 1, "unknown action kind")),
        };
        *action = Action { name, kind };
    }
    let rows = &actions[..count];
    let mut hints = [(ButtonDefaults::default(), ""); ActionSchema::MAX_ACTIONS];
    let hints = if described {
        let vectors = rows.iter().filter(|a| a.kind == ActionKind::Vector).count();
        let mut any = false;
        for (i, row) in rows.iter().enumerate() {
            let length = u32::from_le_bytes(r.take(4)?.try_into().unwrap()) as usize;
            if length == 0 {
                continue;
            }
            let at = r.at;
            let (key, mouse, pad, text): (&str, &str, &str, &str) = r.record(length)?;
            let defaults =
                ButtonDefaults::parse(key, mouse, pad).map_err(|reason| invalid(at, reason))?;
            defaults
                .check(row.kind, vectors, hints[..i].iter().map(|h| h.0))
                .map_err(|reason| invalid(at, reason))?;
            if (!text.is_empty() && !super::valid_title(text))
                || (text.is_empty() && defaults == ButtonDefaults::default())
            {
                return Err(invalid(at, "invalid action description or empty controls"));
            }
            hints[i] = (defaults, text);
            any = true;
        }
        if !any {
            return Err(invalid(r.at, "empty controls section"));
        }
        &hints[..count]
    } else {
        &[][..]
    };
    let schema =
        consume(rows, hints).map_err(|_| invalid(HEADER + start, "invalid action declaration"))?;
    Ok((schema, r.at - HEADER))
}
