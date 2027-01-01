//! Material records refer to scene ordinals and source material slots. Build
//! the primitive remap once. Neither transforms nor draw order identify a finish.
use super::{
    ALLOCATION, Artwork, AssetBytes, Budgets, Pool, RomError, groups, invalid, mesh, model,
    model_directory, resident_error, scene, temporary, valid_id,
};
use crate::cartridge::{
    budget::OwnedReservation,
    export::materials::transport::{self, Directory},
    generation::{OpenCache, Slot, Stacks},
};
use std::rc::Rc;

type Row = [u8; 9]; // scene ordinal, one-based material slot, output ordinal

fn slot(row: &Row) -> u32 {
    u32::from_le_bytes(row[1..5].try_into().unwrap())
}

#[derive(Clone, Copy, Default)]
pub(in crate::cartridge) struct MaterialRef {
    index: u32,
    opaque: bool,
}

impl MaterialRef {
    // Even one byte per output fits below bit 31 under the resident limit.
    // The top bit carries the slot's coverage independently of shared pixels.
    const OPAQUE: u32 = 1 << 31;

    pub(in crate::cartridge) fn encode(
        index: usize,
        opaque: bool,
    ) -> Result<[u8; 4], &'static str> {
        if index >= Self::OPAQUE as usize {
            return Err("material index out of range");
        }
        Ok((index as u32 | if opaque { Self::OPAQUE } else { 0 }).to_le_bytes())
    }

    fn read(row: &Row) -> Self {
        let raw = u32::from_le_bytes(row[5..].try_into().unwrap());
        Self {
            index: raw & !Self::OPAQUE,
            opaque: raw & Self::OPAQUE != 0,
        }
    }
}

pub(in crate::cartridge) enum Layers<'a> {
    Images(mesh::Images<'a>),
    Recipe { job: usize, size: [u32; 2] },
}

impl<'a> Layers<'a> {
    fn stored(self) -> Option<mesh::Images<'a>> {
        match self {
            Self::Images(images) => Some(images),
            Self::Recipe { .. } => None,
        }
    }
}

fn layer_set<'a>(data: &mut &'a [u8]) -> Result<(&'a str, mesh::Maps, Layers<'a>), &'static str> {
    let id = model::name(data)?;
    let (&[bits, kind], tail) = data
        .split_first_chunk::<2>()
        .ok_or("short material header")?;
    *data = tail;
    if !valid_id(id) || bits == 0 || bits >> Slot::ALL.len() != 0 {
        return Err("invalid material ID or layer mask");
    }
    if kind == 1 {
        let (row, tail) = data
            .split_first_chunk::<12>()
            .ok_or("short material recipe")?;
        let [job, w, h] =
            std::array::from_fn(|i| u32::from_le_bytes(row[i * 4..][..4].try_into().unwrap()));
        *data = tail;
        return Ok((
            id,
            mesh::Maps(bits),
            Layers::Recipe {
                job: job as usize,
                size: [w, h],
            },
        ));
    } else if kind != 0 {
        return Err("unknown material source");
    }
    let images = mesh::Images::take(data, bits.count_ones())?;
    if images.layers != bits.count_ones() || images.mixed_sizes() {
        return Err("material layers must match the declared slots and dimensions");
    }
    Ok((id, mesh::Maps(bits), Layers::Images(images)))
}

// Uploaded views borrow their source geometry and rig. The first view of
// each output occupies its ordinal, preserving ImageBank's backward links.
#[derive(Clone, Copy)]
struct View {
    part: u32,
    output: MaterialRef,
    model_at: u32,
}

struct Selection {
    record: u8,
    first: u32,
    start: u32,
    len: u32,
    remap: u32,
    shared: bool,
}

impl Selection {
    fn rows<'a>(&self, rows: &'a [Row]) -> &'a [Row] {
        &rows[self.start as usize..][..self.len as usize]
    }
}

pub(crate) struct Remap {
    pub parts: Vec<u32>,
    _resident: OwnedReservation,
}

pub(in crate::cartridge) struct MaterialPlan {
    outputs: Vec<u32>,
    recipes_at: usize,
    pub(in crate::cartridge) generated_upload: usize,
    pub(in crate::cartridge) generated_resident: usize,
    pub(super) recipe_jobs: usize,
    rows_at: usize,
    selections: Vec<Selection>,
    views: Vec<View>,
    pub(super) remap: Rc<Remap>,
    _index: [OwnedReservation; 3],
}

fn storage<T>(n: usize) -> Result<Vec<T>, RomError> {
    let mut v = Vec::new();
    v.try_reserve_exact(n).map_err(|_| ALLOCATION)?;
    Ok(v)
}

// Walk only the distinct selections for a mesh, in its original primitive
// order. The same walk sizes the admitted views and fills them without a
// growing allocation. Rigid parts get their paint link from the mesh entry.
fn visit_parts(
    selections: &[Selection],
    rows: &[Row],
    count: usize,
    directory: &[u8],
    mut emit: impl FnMut(usize, u32, u32, Option<usize>),
) {
    let mut pending = selections;
    let mut cursor = directory;
    for (base, group) in groups(count, model_directory(directory)) {
        let Some(next) = pending.first() else {
            break;
        };
        let model_at = if let Some(m) = group {
            let offset = (directory.len() - cursor.len()) as u32;
            model::block(&mut cursor).expect("validated model");
            if m.rig.is_some() { offset } else { u32::MAX }
        } else {
            u32::MAX
        };
        if next.first as usize != base {
            continue;
        }
        let (targets, rest) =
            pending.split_at(pending.partition_point(|s| s.first as usize == base));
        pending = rest;
        let targets = &targets[..targets.partition_point(|s| !s.shared)];
        let mut slots = group.into_iter().flat_map(|m| m.materials.slots());
        for i in 0..group.map_or(1, |m| m.parts) {
            let key = slots.next().unwrap_or(1) as u32;
            for s in targets {
                let index = s
                    .rows(rows)
                    .binary_search_by_key(&key, slot)
                    .ok()
                    .map(|p| s.start as usize + p);
                emit(s.remap as usize + i, (base + i) as u32, model_at, index);
            }
        }
    }
}

impl MaterialPlan {
    pub(in crate::cartridge) fn read(
        bytes: &[u8],
        scene: &[u8],
        directory: &[u8],
        ids: &[&str],
        budgets: &Budgets,
        at: usize,
    ) -> Result<Self, RomError> {
        let bad = |why| invalid(at, why);
        let (count, mut tail) = bytes
            .split_first_chunk()
            .ok_or_else(|| bad("missing material count"))?;
        let count = u32::from_le_bytes(*count) as usize;
        // Each selected ID needs at least a name, two tags, an image header
        // and one binding. Check prior to reserving any guest-sized table.
        if count == 0 || count > tail.len() / (5 + 2 + 12 + 9) {
            return Err(bad("invalid material count"));
        }
        let _work = budgets
            .reserve(Pool::Temporary, scene::SCRATCH + size_of::<[u32; 255]>())
            .map_err(temporary)?;
        let mut first = [u32::MAX; 255];
        scene::scan(scene, Some(ids), |r| {
            if !r.mesh.is_empty() {
                first[r.ordinal as usize] = ids.partition_point(|&id| id < r.mesh) as u32;
            }
        })
        .map_err(bad)?;
        let hold = |bytes| budgets.hold_resident(bytes).map_err(resident_error);
        let output_bytes = hold(count * size_of::<u32>())?;
        let mut outputs = storage(count)?;
        let mut previous = "";
        let mut generated = false;
        for _ in 0..count {
            outputs.push((bytes.len() - tail.len()) as u32);
            let (id, _, layers) = layer_set(&mut tail).map_err(bad)?;
            generated |= matches!(layers, Layers::Recipe { .. });
            if id <= previous {
                return Err(bad("duplicate or unordered material ID"));
            }
            previous = id;
        }
        let mut recipes_at = bytes.len() - tail.len();
        let (generated_upload, generated_resident, recipe_jobs) = if generated {
            let payload = model::block(&mut tail).map_err(bad)?;
            recipes_at += size_of::<u32>();
            let table = Directory::read(payload).map_err(bad)?;
            if table.rows.len() > count {
                return Err(bad("too many recipes for material outputs"));
            }
            let _work = budgets
                .reserve(Pool::Temporary, table.rows.len())
                .map_err(temporary)?;
            let mut seen = storage(table.rows.len())?;
            seen.resize(table.rows.len(), false);
            for &offset in &outputs {
                let (_, maps, layers) = layer_set(&mut &bytes[offset as usize..]).map_err(bad)?;
                if let Layers::Recipe { job, size } = layers {
                    if table.output(job).map_err(bad)? != (size, maps) {
                        return Err(bad("inconsistent recipe size or slots"));
                    }
                    seen[job] = true;
                }
            }
            if seen.contains(&false) {
                return Err(bad("unreferenced material recipe"));
            }
            let costs = table.outputs().map_err(bad)?;
            if costs.upload > budgets.remaining(Pool::PlannedGraphics) {
                return Err(bad("recipe outputs exceed planned graphics"));
            }
            (
                costs.upload,
                costs
                    .launch_resident(table.rows.len())
                    .ok_or_else(|| bad("generated material storage overflow"))?,
                table.rows.len(),
            )
        } else {
            (0, 0, 0)
        };
        let rows_at = bytes.len() - tail.len();
        let (rows, rest) = tail.as_chunks::<9>();
        if !rest.is_empty()
            || rows.len() < count
            || rows
                .windows(2)
                .any(|p| (p[0][0], slot(&p[0])) >= (p[1][0], slot(&p[1])))
            || rows
                .iter()
                .any(|r| slot(r) == 0 || MaterialRef::read(r).index as usize >= count)
        {
            return Err(bad("invalid or unordered material assignments"));
        }
        let sets = || rows.chunk_by(|a, b| a[0] == b[0]);
        let records = sets().count();
        let selection_bytes = hold(records * size_of::<Selection>())?;
        let mut selections: Vec<Selection> = storage(records)?;
        let mut size = 0usize;
        let mut start = 0;
        for set in sets() {
            let record = set[0][0];
            let &base = first
                .get(record as usize)
                .filter(|&&i| i != u32::MAX)
                .ok_or_else(|| bad("material placement needs a mesh"))?;
            let shared = selections.iter().find(|s| {
                s.first == base
                    && s.len as usize == set.len()
                    && s.rows(rows).iter().zip(set).all(|(a, b)| a[1..] == b[1..])
            });
            let remap = shared.map_or(size as u32, |s| s.remap);
            if shared.is_none() {
                let id = ids[base as usize];
                size += ids[base as usize..].partition_point(|&s| s == id);
            }
            selections.push(Selection {
                record,
                first: base,
                start,
                len: set.len() as u32,
                remap,
                shared: shared.is_some(),
            });
            start += set.len() as u32;
        }
        let resident = hold(size * size_of::<u32>())?;
        let mut parts = storage(size)?;
        parts.resize(size, 0u32);

        // Visit in source order. The last source for a given output is
        // enough to intern (primitive, finish), without a map per record.
        selections.sort_unstable_by_key(|s| (s.first, s.shared, s.record));
        let _scratch = budgets
            .reserve(Pool::Temporary, count * 4 + rows.len())
            .map_err(temporary)?;
        let mut last = storage(count)?;
        last.resize(count, u32::MAX);
        let mut used = storage(rows.len())?;
        used.resize(rows.len(), false);
        let mut needed = 0;
        visit_parts(
            &selections,
            rows,
            ids.len(),
            directory,
            |_, part, _, index| {
                if let Some(index) = index {
                    used[index] = true;
                    let prev = &mut last[MaterialRef::read(&rows[index]).index as usize];
                    if *prev != part {
                        *prev = part;
                        needed += 1;
                    }
                }
            },
        );
        if selections
            .iter()
            .any(|s| !s.shared && used[s.start as usize..][..s.len as usize].contains(&false))
        {
            return Err(bad("material slot is absent from the selected mesh"));
        }
        if last.contains(&u32::MAX) {
            return Err(bad("unreferenced material output"));
        }
        let view_bytes = hold(needed * size_of::<View>())?;
        let mut views = storage(needed)?;
        views.resize(
            count,
            View {
                part: u32::MAX,
                output: MaterialRef::default(),
                model_at: u32::MAX,
            },
        );
        last.fill(u32::MAX);
        let mut conflict = false;
        visit_parts(
            &selections,
            rows,
            ids.len(),
            directory,
            |dest, part, model_at, index| {
                let Some(index) = index else {
                    parts[dest] = part;
                    return;
                };
                let output = MaterialRef::read(&rows[index]);
                let out = output.index as usize;
                let view = View {
                    part,
                    output,
                    model_at,
                };
                let prev = &mut last[out];
                if *prev == u32::MAX {
                    views[out] = view;
                    *prev = out as u32;
                } else if views[*prev as usize].part != part {
                    *prev = views.len() as u32;
                    views.push(view);
                } else if views[*prev as usize].output.opaque != output.opaque {
                    conflict = true;
                }
                parts[dest] = ids.len() as u32 + *prev;
            },
        );
        if conflict {
            return Err(bad("conflicting coverage on a shared material"));
        }
        debug_assert_eq!(needed, views.len());
        selections.sort_unstable_by_key(|s| s.record);
        let remap = Rc::new(Remap {
            parts,
            _resident: resident,
        });
        Ok(Self {
            outputs,
            recipes_at,
            generated_upload,
            generated_resident,
            recipe_jobs,
            rows_at,
            selections,
            views,
            remap,
            _index: [output_bytes, selection_bytes, view_bytes],
        })
    }

    /// Visit each validated material record, including its name and links.
    pub(in crate::cartridge) fn records<'a>(
        &'a self,
        bytes: &'a [u8],
    ) -> impl Iterator<Item = (&'a str, mesh::Maps, Layers<'a>, std::ops::Range<usize>)> {
        self.outputs.iter().map(move |&offset| {
            let mut tail = &bytes[offset as usize..];
            let (id, maps, layers) = layer_set(&mut tail).expect("validated material");
            (id, maps, layers, offset as usize..bytes.len() - tail.len())
        })
    }

    pub(in crate::cartridge) fn plan_images(
        &self,
        bytes: &[u8],
        plan: &mut crate::cartridge::codec::pixels::Plan,
    ) {
        for (_, _, layers, span) in self.records(bytes) {
            if let Layers::Images(images) = layers {
                images.plan_images(span.end, plan);
            }
        }
    }

    pub(in crate::cartridge) fn index_bytes(&self) -> usize {
        self.outputs.len() * 4
            + self.selections.len() * size_of::<Selection>()
            + self.views.len() * size_of::<View>()
            + self.remap.parts.len() * 4
    }

    pub(super) fn recipes<'a>(&self, bytes: &'a [u8]) -> Option<&'a [u8]> {
        (self.recipes_at < self.rows_at).then(|| &bytes[self.recipes_at..self.rows_at])
    }

    fn layer<'a>(&self, bytes: &'a [u8], index: usize) -> (&'a str, mesh::Maps, Layers<'a>) {
        layer_set(&mut &bytes[self.outputs[index] as usize..]).expect("validated material")
    }

    pub(super) fn outputs<'a>(
        &'a self,
        bytes: &'a [u8],
    ) -> impl Iterator<Item = (&'a str, mesh::Maps, Layers<'a>)> {
        self.records(bytes)
            .map(|(id, maps, layers, _)| (id, maps, layers))
    }

    pub(super) fn selections<'a>(&'a self, bytes: &'a [u8]) -> impl Iterator<Item = &'a str> {
        self.views
            .iter()
            .map(move |v| self.layer(bytes, v.output.index as usize).0)
    }

    pub(in crate::cartridge) fn uniform_bytes(
        &self,
        bytes: &[u8],
        authored: impl Fn(usize) -> bool,
    ) -> usize {
        self.views
            .iter()
            .filter(|v| {
                authored(v.part as usize)
                    || self
                        .layer(bytes, v.output.index as usize)
                        .1
                        .contains(Slot::Specular)
            })
            .count()
            * size_of::<ax_graphics::MaterialUniform>()
    }

    pub(super) fn check<'a>(
        &self,
        bytes: &[u8],
        first: usize,
        entry: impl Fn(usize) -> (mesh::StaticMesh<'a>, mesh::Entry),
    ) -> Result<usize, &'static str> {
        let mut upload = self.generated_upload;
        for i in 0..self.outputs.len() {
            let Some(images) = self.layer(bytes, i).2.stored() else {
                continue;
            };
            images.check_sources(first + i, |source| {
                if source < first {
                    entry(source).0.images
                } else {
                    self.layer(bytes, source - first).2.stored()
                }
            })?;
            upload += images.pixels.len();
        }
        for v in &self.views {
            let part = entry(v.part as usize).0;
            if !part.has_surface() {
                return Err("material requires a UV and tangent surface");
            }
            let maps = self.layer(bytes, v.output.index as usize).1;
            if v.output.opaque && !maps.contains(Slot::Base) {
                return Err("opaque coverage requires a base layer");
            }
            if maps.contains(Slot::Normal) && mesh::point(&part.vertices()[12..]) == [0.; 3] {
                return Err("normal map requires normals");
            }
        }
        Ok(upload
            + self.uniform_bytes(bytes, |i| {
                let (part, info) = entry(i);
                part.material
                    .or_else(|| {
                        info.paint
                            .checked_sub(1)
                            .and_then(|p| entry(p as usize).0.material)
                    })
                    .is_some_and(|m| m.needs_uniform())
            }))
    }
}

pub(super) struct Materials {
    pub stored: usize,
    pub data: AssetBytes,
    pub plan: MaterialPlan,
    pub generated: Option<(Stacks, u32)>,
}

impl Materials {
    pub(super) fn prepare(
        &mut self,
        budgets: &Budgets,
        graphics: &mut OwnedReservation,
        at: usize,
        cache: OpenCache<'_>,
    ) -> Result<(), RomError> {
        let Some(payload) = self.plan.recipes(&self.data.bytes) else {
            return Ok(());
        };
        let generated = transport::generate(payload, budgets, cache);
        let (batch, work) = generated.map_err(|error| match error {
            transport::PreparationError::Invalid(why) => {
                RomError(at, why.into(), "re-export", super::Cause::Rom)
            }
            transport::PreparationError::Host(why) => {
                RomError(at, why.into(), "check host resources", super::Cause::Host)
            }
            transport::PreparationError::Runtime(e, id) => {
                use super::super::generation::Problem;
                let cause = match e.problem {
                    Problem::Compiler
                    | Problem::Host(_)
                    | Problem::Limit {
                        counter: "temporary",
                        ..
                    } => super::Cause::Host,
                    _ => super::Cause::Rom,
                };
                RomError(at, e.message(&id).into(), e.remedy(), cause)
            }
        })?;
        let (mut prepared, upload) = batch.into_stacks(budgets).map_err(temporary)?;
        // The first material view that uses this job owns its GPU array.
        for (i, (_, _, layers)) in self.plan.outputs(&self.data.bytes).enumerate() {
            if let Layers::Recipe { job, .. } = layers {
                let row = &mut prepared.stacks[job];
                row.owner = row.owner.min(i);
            }
        }
        graphics.absorb(upload);
        self.generated = Some((prepared, work));
        Ok(())
    }
}

pub(crate) struct Binding<'a> {
    materials: &'a Materials,
    selection: &'a Selection,
}

impl Binding<'_> {
    pub fn offset(&self) -> u32 {
        self.selection.remap
    }

    pub fn slots(&self) -> impl ExactSizeIterator<Item = (u32, &str, [u32; 2])> {
        let m = self.materials;
        let rows = m.data.bytes[m.plan.rows_at..].as_chunks::<9>().0;
        self.selection.rows(rows).iter().map(|r| {
            let (id, _, images) = m
                .plan
                .layer(&m.data.bytes, MaterialRef::read(r).index as usize);
            let size = match images {
                Layers::Images(i) => i.size,
                Layers::Recipe { size, .. } => size,
            };
            (slot(r), id, size)
        })
    }
}

impl Artwork {
    pub(crate) fn binding(&self, ordinal: u8) -> Option<Binding<'_>> {
        let materials = self.materials.as_ref()?;
        let records = &materials.plan.selections;
        let i = records.binary_search_by_key(&ordinal, |s| s.record).ok()?;
        Some(Binding {
            materials,
            selection: &records[i],
        })
    }

    pub(crate) fn material_remap(&self) -> Option<Rc<Remap>> {
        self.materials.as_ref().map(|m| m.plan.remap.clone())
    }

    pub(crate) fn material_work(&self) -> usize {
        self.materials.as_ref().map_or(0, |m| {
            m.plan.selections.len() * 6 + (m.data.bytes.len() - m.plan.rows_at) / 9
        })
    }

    pub fn material_view_count(&self) -> usize {
        self.materials.as_ref().map_or(0, |m| m.plan.views.len())
    }

    /// Distinct verified Texture jobs and total work while the CPU layers are installed.
    pub fn generation_usage(&self) -> Option<(usize, u32)> {
        let (outputs, work) = self.materials.as_ref()?.generated.as_ref()?;
        Some((outputs.stacks.len(), *work))
    }

    /// Draw indices address this installation order. Alternate finishes borrow
    /// the original primitive's vertex, index and pose data even across aliases.
    /// Return the source index, material view and any opaque base override.
    pub fn draw_meshes(&self) -> impl Iterator<Item = (usize, mesh::StaticMesh<'_>, bool)> {
        self.meshes()
            .enumerate()
            .map(|(i, part)| (i, part, false))
            .chain(self.materials.iter().flat_map(move |m| {
                let mut cached = (u32::MAX, None);
                m.plan.views.iter().enumerate().map(move |(i, v)| {
                    let source = v.part as usize;
                    if v.model_at != cached.0 {
                        let model = (v.model_at != u32::MAX).then(|| {
                            let data = &self.models.as_ref().expect("admitted model").bytes;
                            self.indexed(
                                model::Model::read(&mut &data[v.model_at as usize..])
                                    .expect("validated model"),
                            )
                        });
                        cached = (v.model_at, model);
                    }
                    let model = cached.1;
                    let base = model.map_or(source, |m| m.first);
                    let (mut part, _) =
                        super::linked(base, model, source - base, |p| self.entry(p));
                    let (_, maps, images) = m.plan.layer(&m.data.bytes, v.output.index as usize);
                    part.material = Some(maps.apply(part.material));
                    let mut owner = v.output.index as usize;
                    part.images = match images {
                        Layers::Images(stored) => Some(stored),
                        Layers::Recipe { job, size } => m.generated.as_ref().map(|(set, _)| {
                            let row = &set.stacks[job];
                            owner = row.owner;
                            mesh::Images::stack(size, maps.0.count_ones(), &row.bytes)
                        }),
                    };
                    part.material_back = i - owner;
                    (source, part, v.output.opaque)
                })
            }))
    }
}
