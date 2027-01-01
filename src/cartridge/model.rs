//! One hierarchy per asset. Geometry stays in the ordinary mesh directory.
//! Repeated node ranges share one upload. Keys use the skin sampler verbatim.
use super::{
    scene,
    skin::{self, Channel, Track},
};
use glam::{Affine3A, Quat, Vec3};
use sha2::{Digest, Sha256};

type Result<T> = std::result::Result<T, &'static str>;

#[derive(Clone, Copy, serde::Serialize)]
pub(crate) struct Trs {
    pub translation: [f32; 3],
    pub rotation: [f32; 4],
    pub scale: [f32; 3],
}

impl Trs {
    pub(crate) fn animate(
        &mut self,
        mut data: &[u8],
        seconds: f64,
        active: &mut u32,
    ) -> Result<()> {
        let track = Track::read(&mut data)?;
        let bit = 1 << track.path;
        if *active & bit != 0 {
            return Err("two clips target the same node channel");
        }
        *active |= bit;
        let v = track.sample(seconds);
        match track.path {
            0 => self.translation = v.truncate().as_vec3().to_array(),
            1 => self.rotation = v.normalize().as_vec4().to_array(),
            _ => self.scale = v.truncate().as_vec3().to_array(),
        }
        Ok(())
    }

    pub(crate) fn matrix(self) -> Result<Affine3A> {
        let rotation = Quat::from_array(self.rotation);
        if (rotation.length() - 1.).abs() > 1e-5 || self.scale.iter().any(|&x| x <= 0.) {
            return Err("use a unit XYZW rotation and positive scale");
        }
        let local = Affine3A::from_scale_rotation_translation(
            Vec3::from_array(self.scale),
            rotation.normalize(),
            Vec3::from_array(self.translation),
        );
        if !local.is_finite() {
            return Err("non-finite node transform");
        }
        Ok(local)
    }
}

// Each part has at least one u32 in the directory. The resident budget
// leaves the high bit of the part count free for the optional slot table.
const MATERIALS: usize = 1 << 31;

#[derive(Default)]
pub(super) struct Source {
    pub nodes: Vec<Part>,
    pub rig: Option<skin::Source>,
    // Physical primitive and attachment row + 1 (zero for vertex weights).
    pub placements: Vec<[u32; 2]>,
    pub clips: Vec<String>,
    // A zero owns its paint. Positive indices reference an earlier primitive.
    pub paints: Vec<u32>,
    // Authored identity is independent of which part owns the texture.
    pub materials: Vec<String>,
    pub slots: Vec<u32>,
}

pub(super) struct Part {
    pub name: String,
    pub parent: Option<usize>,
    pub first: usize,
    pub count: usize,
    pub local: Trs,
    pub channels: Vec<Channel>,
}

pub(super) fn word(n: usize) -> Result<[u8; 4]> {
    Ok(u32::try_from(n)
        .map_err(|_| "model size exceeds u32")?
        .to_le_bytes())
}

impl Source {
    pub fn encode(self, first: usize, parts: usize, out: &mut Vec<u8>) -> Result<()> {
        let start = out.len();
        // Rigid assemblies have at least one node. A zero node count
        // selects one shared skin, which owns its own parent/track rows.
        let clips = self
            .rig
            .as_ref()
            .and_then(|s| s.names.as_ref())
            .map_or(self.clips.len(), Vec::len);
        let tagged = if self.materials.is_empty() {
            parts
        } else {
            parts | MATERIALS
        };
        let nodes = if self.placements.is_empty() {
            self.nodes.len()
        } else {
            LINKED_RIG
        };
        for n in [0, first, tagged, nodes, clips] {
            out.extend(word(n)?);
        }
        debug_assert_eq!(self.paints.len(), parts);
        out.extend(self.paints.iter().copied().flat_map(u32::to_le_bytes));
        if !self.materials.is_empty() {
            debug_assert_eq!(self.slots.len(), parts);
            out.extend(word(self.materials.len())?);
            // Keep glTF order for numeric slots. The second array gives a
            // search order for exact labels, with ties in declaration order.
            let mut end = 0;
            for label in &self.materials {
                end += label.len();
                out.extend(word(end)?);
            }
            let mut sorted: Vec<_> = (0..self.materials.len()).collect();
            sorted.sort_by_key(|&i| &self.materials[i]);
            for i in sorted {
                out.extend(word(i)?);
            }
            for label in &self.materials {
                out.extend(label.as_bytes());
            }
            out.extend(self.slots.iter().copied().flat_map(u32::to_le_bytes));
        }
        if let Some(rig) = self.rig {
            if !self.placements.is_empty() {
                out.extend(word(self.placements.len() * 8)?);
                out.extend(
                    self.placements
                        .into_iter()
                        .flatten()
                        .flat_map(u32::to_le_bytes),
                );
            }
            rig.encode(out, false)?;
        } else {
            self.encode_rigid(out)?;
        }
        let bytes = word(out.len() - start - 4)?;
        out[start..start + 4].copy_from_slice(&bytes);
        Model::read(&mut &out[start..])?.validate(|_| {})
    }

    fn encode_rigid(self, out: &mut Vec<u8>) -> Result<()> {
        let mut durations = vec![0f32; self.clips.len()];
        for channel in self.nodes.iter().flat_map(|n| &n.channels) {
            let time = *channel.times.last().ok_or("empty animation channel")?;
            durations[channel.clip] = durations[channel.clip].max(time);
        }
        for (name, duration) in self.clips.into_iter().zip(durations) {
            out.extend(word(name.len())?);
            out.extend(name.as_bytes());
            out.extend(duration.to_le_bytes());
        }
        for mut node in self.nodes {
            out.extend(word(node.name.len())?);
            out.extend(node.name.as_bytes());
            out.extend(word(node.parent.map_or(0, |i| i + 1))?);
            out.extend(word(node.first)?);
            out.extend(word(node.count)?);
            out.extend(
                node.local
                    .translation
                    .into_iter()
                    .chain(node.local.rotation)
                    .chain(node.local.scale)
                    .flat_map(f32::to_le_bytes),
            );
            let tracks = out.len();
            out.extend([0; 4]);
            node.channels
                .sort_unstable_by(|a, b| (a.clip, &a.path).cmp(&(b.clip, &b.path)));
            for channel in node.channels {
                out.extend(word(channel.clip)?);
                channel.encode(out)?;
            }
            let bytes = word(out.len() - tracks - 4)?;
            out[tracks..tracks + 4].copy_from_slice(&bytes);
        }
        Ok(())
    }
}

fn take<'a>(bytes: &mut &'a [u8], size: usize) -> Result<&'a [u8]> {
    let (a, b) = bytes
        .split_at_checked(size)
        .ok_or("truncated model record")?;
    *bytes = b;
    Ok(a)
}

fn number(bytes: &mut &[u8]) -> Result<usize> {
    Ok(u32::from_le_bytes(take(bytes, 4)?.try_into().unwrap()) as usize)
}

pub(super) fn block<'a>(bytes: &mut &'a [u8]) -> Result<&'a [u8]> {
    let len = number(bytes)?;
    take(bytes, len)
}

pub(super) fn name<'a>(bytes: &mut &'a [u8]) -> Result<&'a str> {
    std::str::from_utf8(block(bytes)?).map_err(|_| "invalid UTF-8 in model")
}

fn clip<'a>(bytes: &mut &'a [u8]) -> Result<(&'a str, f32)> {
    Ok((name(bytes)?, skin::floats::<1>(take(bytes, 4)?)[0]))
}

#[derive(Clone, Copy)]
pub(crate) struct Model<'a> {
    pub first: usize,
    pub parts: usize,
    pub rig: Option<skin::Skin<'a>>,
    pub node_count: usize,
    pub clip_count: usize,
    paints: &'a [u8],
    pub materials: Materials<'a>,
    pub clip_bytes: &'a [u8],
    pub node_bytes: &'a [u8],
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Materials<'a> {
    pub count: usize,
    pub names: &'a [u8],
    pub(super) slots: &'a [u8],
}

impl<'a> Materials<'a> {
    fn read(bytes: &mut &'a [u8], parts: usize) -> Result<Self> {
        let count = number(bytes)?;
        if count == 0 {
            return Err("invalid model material count");
        }
        // The count is not related to the primitive count: variants can keep
        // several authored materials for one part. Bound it by the bytes in
        // the admitted model body: two four-byte index columns per material
        // and one four-byte slot per primitive.
        let index_bytes = count.checked_mul(4).ok_or("invalid model material count")?;
        let slot_bytes = parts.checked_mul(4).ok_or("invalid model material count")?;
        let minimum = index_bytes
            .checked_mul(2)
            .and_then(|size| size.checked_add(slot_bytes))
            .ok_or("invalid model material count")?;
        if minimum > bytes.len() {
            return Err("invalid model material count");
        }
        let start = *bytes;
        let ends = take(bytes, index_bytes)?;
        let len =
            u32::from_le_bytes(*ends.last_chunk().ok_or("invalid model material count")?) as usize;
        take(bytes, index_bytes)?; // search order
        take(bytes, len)?;
        let names = &start[..start.len() - bytes.len()];
        let slots = take(bytes, slot_bytes)?;
        Ok(Self {
            count,
            names,
            slots,
        })
    }

    fn validate(self) -> Result<()> {
        if self.slots().any(|slot| slot > self.count) {
            return Err("unknown model material slot");
        }
        let (ends, order, names) = Self::index(self.names, self.count);
        let names = std::str::from_utf8(names).map_err(|_| "invalid UTF-8 in material name")?;
        let mut prev = 0;
        for &end in ends {
            let end = u32::from_le_bytes(end) as usize;
            if end < prev || !names.is_char_boundary(end) {
                return Err("invalid material name range");
            }
            prev = end;
        }
        // Strict order by (name, slot) also proves this is a permutation.
        let mut last = None;
        for &slot in order {
            let i = u32::from_le_bytes(slot) as usize;
            if i >= self.count {
                return Err("invalid material name index");
            }
            let item = (Self::label(ends, names.as_bytes(), i), i);
            if last.is_some_and(|key| key >= item) {
                return Err("unsorted material name index");
            }
            last = Some(item);
        }
        Ok(())
    }

    fn index(data: &[u8], count: usize) -> (&[[u8; 4]], &[[u8; 4]], &[u8]) {
        let (ends, rest) = data.split_at(count * 4);
        let (order, names) = rest.split_at(count * 4);
        (ends.as_chunks().0, order.as_chunks().0, names)
    }

    fn label<'b>(ends: &[[u8; 4]], names: &'b [u8], i: usize) -> &'b [u8] {
        let offset = |n: usize| u32::from_le_bytes(ends[n]) as usize;
        &names[if i == 0 { 0 } else { offset(i - 1) }..offset(i)]
    }

    /// As for clip bindings, zero means that the name is ambiguous.
    pub fn lookup(data: &[u8], count: usize, key: &[u8]) -> Option<u32> {
        let (ends, order, names) = Self::index(data, count);
        let at = |&slot: &[u8; 4]| Self::label(ends, names, u32::from_le_bytes(slot) as usize);
        let i = order.partition_point(|slot| at(slot) < key);
        let slot = order.get(i)?;
        if at(slot) != key || std::str::from_utf8(key).ok()?.trim().is_empty() {
            return None;
        }
        Some(if order.get(i + 1).is_some_and(|s| at(s) == key) {
            0
        } else {
            u32::from_le_bytes(*slot) + 1
        })
    }

    pub fn labels(self) -> impl ExactSizeIterator<Item = &'a str> {
        let (ends, _, names) = Self::index(self.names, self.count);
        (0..self.count).map(move |i| {
            std::str::from_utf8(Self::label(ends, names, i)).expect("validated material name")
        })
    }

    pub fn slots(self) -> impl ExactSizeIterator<Item = usize> + 'a {
        self.slots
            .chunks_exact(4)
            .map(|v| u32::from_le_bytes(v.try_into().unwrap()) as usize)
    }
}

pub(crate) struct Bindings<'a> {
    pub keys: Vec<String>,
    /// One-based clip slot by name. Zero marks an ambiguous name.
    pub named: std::collections::BTreeMap<&'a str, u32>,
}

impl<'a> Bindings<'a> {
    pub(super) fn labels(
        names: impl Iterator<Item = &'a str>,
    ) -> std::collections::BTreeMap<&'a str, u32> {
        let mut labels = std::collections::BTreeMap::new();
        for (i, name) in names.enumerate() {
            labels
                .entry(name)
                .and_modify(|v| *v = 0)
                .or_insert((i + 1) as u32);
        }
        labels
    }

    pub(super) fn new(
        keys: Vec<String>,
        mut named: std::collections::BTreeMap<&'a str, u32>,
    ) -> Self {
        // A stale explicit binding must never retarget by name.
        named.retain(|name, _| {
            !name.trim().is_empty()
                && !name
                    .strip_prefix('@')
                    .is_some_and(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))
        });
        Self { keys, named }
    }
}

/// Decoded once per rigid node. Keep the original parent multiplication
/// order even for rotated or nonuniformly scaled instances. Baking out the
/// parent can change rounding or hide a singular intermediate transform.
pub(crate) struct Rest {
    pub local: [f32; 12],
    parent: u32,
    pub first: u32,
    pub count: u32,
    offset: u32,
}

impl Rest {
    pub fn parent(&self) -> Option<usize> {
        (self.parent as usize).checked_sub(1)
    }

    pub fn node<'a>(&self, bytes: &'a [u8]) -> Node<'a> {
        Node::read(&mut &bytes[self.offset as usize..]).expect("validated model node")
    }

    pub fn name<'a>(&self, bytes: &'a [u8]) -> &'a str {
        name(&mut &bytes[self.offset as usize..]).expect("validated model label")
    }
}

// Directory headers bound the prepared allocation before reading any rows.
pub(super) fn rest_count(mut directory: &[u8]) -> Result<usize> {
    let mut count = 0;
    while !directory.is_empty() {
        count += Model::read(&mut directory)?.node_count;
    }
    Ok(count)
}

#[derive(Clone, Copy)]
pub(crate) struct Node<'a> {
    pub name: &'a str,
    pub parent: Option<usize>,
    pub first: usize,
    pub count: usize,
    pub local: Trs,
    tracks: &'a [u8],
}

impl<'a> Node<'a> {
    pub fn iter(mut bytes: &'a [u8], count: usize) -> impl ExactSizeIterator<Item = Self> {
        (0..count).map(move |_| Self::read(&mut bytes).expect("validated model node"))
    }

    fn read(data: &mut &'a [u8]) -> Result<Self> {
        Ok(Self {
            name: name(data)?,
            parent: number(data)?.checked_sub(1),
            first: number(data)?,
            count: number(data)?,
            local: Trs {
                translation: skin::floats(take(data, 12)?),
                rotation: skin::floats(take(data, 16)?),
                scale: skin::floats(take(data, 12)?),
            },
            tracks: block(data)?,
        })
    }

    // The directory is already validated. Share the encoded channel order
    // between motion bindings, inspection and the playback index.
    pub(super) fn channels(self) -> impl Iterator<Item = (usize, &'a [u8], Track<'a>)> {
        let mut data = self.tracks;
        std::iter::from_fn(move || {
            if data.is_empty() {
                return None;
            }
            let id = number(&mut data).expect("validated clip");
            let start = data;
            let track = Track::read(&mut data).expect("validated track");
            Some((id, &start[..start.len() - data.len()], track))
        })
    }
}

// A node needs at least 60 bytes in a u32-sized record. This count cannot
// describe a rigid hierarchy. Zero retains the implicit one-draw-per-part rig.
const LINKED_RIG: usize = u32::MAX as usize;

impl<'a> Model<'a> {
    pub(crate) fn read(data: &mut &'a [u8]) -> Result<Self> {
        let mut body = block(data)?;
        let first = number(&mut body)?;
        let tagged = number(&mut body)?;
        let parts = tagged & !MATERIALS;
        let node_count = number(&mut body)?;
        let clip_count = number(&mut body)?;
        let paints = take(&mut body, parts.checked_mul(4).ok_or("invalid model size")?)?;
        if parts == 0 {
            return Err("invalid model counts");
        }
        let materials = if tagged & MATERIALS != 0 {
            Materials::read(&mut body, parts)?
        } else {
            Materials::default()
        };
        if matches!(node_count, 0 | LINKED_RIG) {
            let links = if node_count == LINKED_RIG {
                let bytes = block(&mut body)?;
                if bytes.is_empty() || !bytes.len().is_multiple_of(8) {
                    return Err("invalid rig placement table");
                }
                bytes
            } else {
                &[]
            };
            let mut rig = skin::Skin::read(body, None, clip_count)?;
            rig.links = links;
            return Ok(Self {
                first,
                parts,
                paints,
                materials,
                rig: Some(rig),
                node_count: 0,
                clip_count: 0,
                clip_bytes: &[],
                node_bytes: &[],
            });
        }
        let names = body;
        for _ in 0..clip_count {
            clip(&mut body)?;
        }
        // Each node has at least 60 bytes. Each clip needs at least one channel.
        if node_count > body.len() / 60 || clip_count > body.len() / 26 {
            return Err("invalid model counts");
        }
        Ok(Self {
            first,
            parts,
            rig: None,
            node_count,
            clip_count,
            paints,
            materials,
            clip_bytes: &names[..names.len() - body.len()],
            node_bytes: body,
        })
    }

    pub(super) fn paint(self, index: usize) -> Option<usize> {
        let start = index * 4;
        (u32::from_le_bytes(self.paints[start..start + 4].try_into().unwrap()) as usize)
            .checked_sub(1)
    }

    pub fn nodes(self) -> impl ExactSizeIterator<Item = Node<'a>> {
        Node::iter(self.node_bytes, self.node_count)
    }

    pub(super) fn visit_tracks(self, mut channel: impl FnMut(usize, u32, u32)) {
        for (i, node) in self.nodes().enumerate() {
            for (slot, bytes, _) in node.channels() {
                let offset = bytes.as_ptr().addr() - self.node_bytes.as_ptr().addr();
                channel(slot, i as u32, offset as u32);
            }
        }
    }

    pub fn clips(self) -> impl ExactSizeIterator<Item = (&'a str, f32)> {
        let mut bytes = self.clip_bytes;
        (0..self.clip_count).map(move |_| clip(&mut bytes).expect("validated model clip"))
    }

    pub(super) fn scratch(self) -> usize {
        if self.rig.is_some() {
            return skin::SCRATCH;
        }
        self.node_count * (size_of::<Affine3A>() + size_of::<&str>())
            + self.parts * size_of::<usize>()
            + self.clip_count * size_of::<f32>()
    }

    pub(super) fn validate(self, mut prepare: impl FnMut(Rest)) -> Result<()> {
        self.materials.validate()?;
        for i in 0..self.parts {
            if self
                .paint(i)
                .is_some_and(|owner| owner >= i || self.paint(owner).is_some())
            {
                return Err("expected an earlier direct model material");
            }
        }
        if let Some(rig) = self.rig {
            rig.validate()?;
            return rig.validate_placements(self.parts);
        }
        let mut bytes = self.node_bytes;
        let mut worlds = Vec::with_capacity(self.node_count);
        let mut names = Vec::with_capacity(self.node_count);
        let mut durations = vec![-1f32; self.clip_count];
        let mut ranges = vec![0usize; self.parts];
        for index in 0..self.node_count {
            let offset = self.node_bytes.len() - bytes.len();
            let node = Node::read(&mut bytes)?;
            if !node.name.is_empty() {
                names.push(node.name);
            }
            if node.parent.is_some_and(|i| i >= index) {
                return Err("expected a parent before its child");
            }
            let local = node.local.matrix()?;
            let world = node.parent.map_or(local, |i| worlds[i] * local);
            if !scene::valid_world(&world.to_cols_array()) {
                return Err("invalid or singular node transform");
            }
            worlds.push(world);
            if node.first > self.parts
                || node.count > self.parts - node.first
                || node.count == 0 && node.first != 0
            {
                return Err("invalid model primitive range");
            }
            if node.count > 0 {
                let old = std::mem::replace(&mut ranges[node.first], node.count);
                if old != 0 && old != node.count {
                    return Err("inconsistent shared mesh range");
                }
            }
            prepare(Rest {
                local: local.to_cols_array(),
                parent: node.parent.map_or(0, |i| i as u32 + 1),
                first: (self.first + node.first) as u32,
                count: node.count as u32,
                offset: offset as u32,
            });
            let mut channels = node.tracks;
            let mut last = None;
            while !channels.is_empty() {
                let slot = number(&mut channels)?;
                let t = Track::read(&mut channels)?;
                let duration = durations.get_mut(slot).ok_or("invalid model clip index")?;
                if node.name.is_empty() {
                    return Err("name every animated node for stable bindings");
                }
                // Bindings hash the serialized order. Match the exporter's
                // property names, not the numeric order of skin path tags.
                let key = (slot, ["translation", "rotation", "scale"][t.path as usize]);
                if last == Some(key) {
                    return Err("duplicate model channel");
                }
                if last.is_some_and(|prev| prev > key) {
                    return Err("unordered model tracks");
                }
                last = Some(key);
                t.validate()?;
                *duration = duration.max(t.duration());
            }
        }
        if !bytes.is_empty() {
            return Err("trailing model bytes");
        }
        let mut next = 0;
        for (start, count) in ranges.into_iter().enumerate().filter(|&(_, c)| c != 0) {
            if start != next {
                return Err("overlapping or missing model primitives");
            }
            next += count;
        }
        if next != self.parts {
            return Err("unused model mesh");
        }
        names.sort_unstable();
        if names.windows(2).any(|w| w[0] == w[1]) {
            return Err("give model nodes distinct names so controls survive reimport");
        }
        for ((_, t), actual) in self.clips().zip(durations) {
            if actual < 0. || t != actual {
                return Err("empty animation or incorrect clip duration");
            }
        }
        Ok(())
    }

    /// A unique authored track plus its named targets survives reordering and
    /// Blender resampling. With ambiguous labels, pin the exact motion instead.
    /// The same decision also determines which labels can select a clock.
    pub fn bindings(self) -> Bindings<'a> {
        let labels = Bindings::labels(self.clips().map(|(name, _)| name));
        let mut hashes: Vec<_> = self
            .clips()
            .map(|(name, _)| {
                let named = !name.trim().is_empty() && labels[name] != 0;
                let mut hash = Sha256::new();
                hash.update([u8::from(named)]);
                if named {
                    hash.update(Sha256::digest(name));
                }
                (hash, named)
            })
            .collect();
        if self.clip_count != 0 {
            let mut animated: Vec<_> = self.nodes().filter(|n| !n.tracks.is_empty()).collect();
            animated.sort_unstable_by_key(|n| n.name);
            for node in animated {
                let target = Sha256::digest(node.name.as_bytes());
                for (id, bytes, track) in node.channels() {
                    let (hash, named) = &mut hashes[id];
                    hash.update(target);
                    if *named {
                        hash.update([track.path]);
                    } else {
                        hash.update(bytes);
                    }
                }
            }
        }
        Bindings::new(
            hashes.into_iter().map(|(h, _)| skin::binding(h)).collect(),
            labels,
        )
    }
}

/// Editor view of one declaration. The retained draw groups refer to the
/// primitive buffers here, including when many nodes use the same mesh.
pub struct MeshAsset<'a> {
    pub is_model: bool,
    pub id: &'a str,
    pub parts: Vec<super::StaticMesh<'a>>,
    pub images: super::ImageScope<'a>,
    /// Rigid node ranges. Rigged models keep links in the borrowed directory.
    pub groups: Vec<Placement>,
}

#[derive(Clone)]
pub struct Placement {
    pub parts: std::ops::Range<usize>,
    pub world: [f32; 12],
    pub joint: Option<usize>,
}

impl<'a> MeshAsset<'a> {
    /// Enumerate placements without expanding the entire rig during inspection.
    pub fn placements(&self) -> impl ExactSizeIterator<Item = Placement> + '_ {
        let mut links = skin::placements(self.parts[0].skin.map_or(&[], |s| s.links));
        (0..links.len() + self.groups.len()).map(move |i| match links.next() {
            Some((part, joint)) => Placement {
                parts: part..part + 1,
                world: Affine3A::IDENTITY.to_cols_array(),
                joint,
            },
            None => self.groups[i].clone(),
        })
    }

    pub(super) fn new(parts: Vec<super::StaticMesh<'a>>, model: Option<Model<'_>>) -> Self {
        let id = parts[0].id;
        let Some(m) = model.filter(|m| m.rig.is_none()) else {
            let groups = if parts[0].skin.is_some_and(|s| !s.links.is_empty()) {
                Vec::new()
            } else {
                vec![Placement {
                    parts: 0..parts.len(),
                    world: Affine3A::IDENTITY.to_cols_array(),
                    joint: None,
                }]
            };
            return Self {
                is_model: model.is_some(),
                images: Default::default(),
                id,
                parts,
                groups,
            };
        };
        let mut worlds = Vec::with_capacity(m.node_count);
        let mut groups = Vec::new();
        for node in m.nodes() {
            let local = node.local.matrix().expect("validated transform");
            let world = node.parent.map_or(local, |i| worlds[i] * local);
            worlds.push(world);
            if node.count > 0 {
                groups.push(Placement {
                    parts: node.first..node.first + node.count,
                    world: world.to_cols_array(),
                    joint: None,
                });
            }
        }
        Self {
            id,
            parts,
            groups,
            images: Default::default(),
            is_model: true,
        }
    }
}
