//! Image slots belong to the material. Pixels belong to the first primitive
//! that stored the same prepared RGBA8 grid, even across source documents.
use super::ImportedMaterial;
use crate::cartridge::generation::Slot;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, sync::Arc};

/// A material supplies one complete set of maps in Slot order. A missing
/// channel has the same meaning as a glTF material without that texture.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(in crate::cartridge) struct Maps(pub u8);

impl Maps {
    pub fn contains(self, slot: Slot) -> bool {
        self.0 & (1 << slot as u8) != 0
    }

    pub fn slots(self) -> impl Iterator<Item = Slot> {
        Slot::ALL.into_iter().filter(move |&s| self.contains(s))
    }

    pub fn apply(self, source: Option<ImportedMaterial>) -> ImportedMaterial {
        let mut m = source.unwrap_or(ImportedMaterial::THREE_MAPS);
        let mut layers = [0; Slot::ALL.len()];
        for (index, slot) in self.slots().enumerate() {
            layers[slot as usize] = index as u32 + 1;
        }
        let [base, orm, normal, emissive, specular, transmission] = layers;
        m.maps = [base, orm, normal, emissive];
        m.occlusion_map = None;
        if specular != 0 || m.specular.is_some() {
            let s = m.specular.get_or_insert(super::Specular::DEFAULT);
            s.color_map = specular;
            s.map = specular;
        }
        if transmission != 0 || m.transmission.is_some() {
            m.transmission
                .get_or_insert(super::Transmission { factor: 0., map: 0 })
                .map = transmission;
        }
        m
    }
}

/// Many finishes can reuse a large prepared image. Fingerprint it once,
/// before sharing it between the material slots of a source document.
#[derive(Clone, serde::Deserialize)]
#[serde(from = "Vec<[u8; 4]>")]
pub(in crate::cartridge) struct Pixels {
    rgba: Arc<Vec<[u8; 4]>>,
    digest: [u8; 32],
}

impl From<Vec<[u8; 4]>> for Pixels {
    fn from(rgba: Vec<[u8; 4]>) -> Self {
        Self {
            digest: Sha256::digest(rgba.as_flattened()).into(),
            rgba: Arc::new(rgba),
        }
    }
}

// Imported layers already have a fingerprint. A generated or baked map
// stays borrowed from the validated batch until it is written to the ROM.
pub(in crate::cartridge) trait Texels {
    fn bytes(&self) -> &[u8];
    fn digest(&self) -> [u8; 32];
}

impl Texels for Pixels {
    fn bytes(&self) -> &[u8] {
        self.rgba.as_flattened()
    }

    fn digest(&self) -> [u8; 32] {
        self.digest
    }
}

impl Texels for &[u8] {
    fn bytes(&self) -> &[u8] {
        self
    }

    fn digest(&self) -> [u8; 32] {
        Sha256::digest(self).into()
    }
}

// No valid array of inline RGBA8 texels can occupy this many layers.
const LINKED: u32 = 1 << 31;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::cartridge) struct ImageSource<T = Pixels> {
    pub size: [u32; 2],
    #[serde(skip)]
    pub layer_sizes: Vec<[u32; 2]>,
    pub layers: Vec<T>,
}

#[derive(Default)]
pub(in crate::cartridge) struct ImageBank {
    // Never retain the pixels of earlier GLBs while compiling the next.
    first: BTreeMap<([u32; 2], [u8; 32]), [u32; 2]>,
    pub costs: ImageCosts,
}

#[derive(Debug, Default)]
pub(in crate::cartridge) struct ImageCosts {
    pub bytes: usize,
    // One example per channel keeps reports useful on large scenes.
    pub largest: BTreeMap<&'static str, MapCost>,
}

#[derive(Debug)]
pub(in crate::cartridge) struct MapCost {
    pub part: u32,
    pub size: [u32; 2],
    pub bytes: usize,
}

fn channel(m: ImportedMaterial, slot: u32) -> &'static str {
    let [base, orm, normal, emissive] = m.maps;
    let specular = m.specular.unwrap_or(super::Specular::DEFAULT);
    for (index, name) in [
        (base, "baseColor"),
        (orm, "occlusionRoughnessMetallic"),
        (normal, "normal"),
        (emissive, "emissive"),
        (m.occlusion_map.unwrap_or(0), "occlusion"),
        (m.transmission.map_or(0, |t| t.map), "transmission"),
        (specular.color_map, "specularColor"),
        (specular.map, "specular"),
    ] {
        if index == slot {
            return name;
        }
    }
    "rgba"
}

impl ImageBank {
    /// Write sizes and references, returning just the pixels owned by this part
    /// and their combined length. The mesh writer also has to fit inline clips.
    pub(in crate::cartridge) fn write_header<T: Texels>(
        &mut self,
        bytes: &mut Vec<u8>,
        index: usize,
        mut images: ImageSource<T>,
        material: Option<ImportedMaterial>,
    ) -> Result<(usize, Vec<T>), &'static str> {
        let before = self.costs.bytes;
        let count = u32::try_from(images.layers.len()).map_err(|_| "layer count exceeds u32")?;
        let part = u32::try_from(index + 1).map_err(|_| "part index exceeds u32")?;
        let mapped = material.or((count == 3).then_some(ImportedMaterial::THREE_MAPS));
        let mut links = Vec::new();
        for (i, pixels) in images.layers.iter().enumerate() {
            let layer = i as u32 + 1;
            let size = images.layer_sizes.get(i).copied().unwrap_or(images.size);
            if (size[0] as usize)
                .checked_mul(size[1] as usize)
                .and_then(|n| n.checked_mul(4))
                != Some(pixels.bytes().len())
            {
                return Err("expected width times height RGBA8 pixels per image");
            }
            let mut source = [0; 2];
            if mapped.is_some() {
                let key = (size, pixels.digest());
                let owner = *self.first.entry(key).or_insert([part, layer]);
                if owner[0] < part {
                    source = owner;
                }
                links.push(source);
            }
            if source == [0; 2] {
                let name = mapped.map_or("rgba", |m| channel(m, layer));
                let bytes = pixels.bytes().len();
                self.costs.bytes = self
                    .costs
                    .bytes
                    .checked_add(bytes)
                    .ok_or("image size overflow")?;
                let largest = &mut self.costs.largest;
                if largest
                    .get(name)
                    .is_none_or(|previous| previous.bytes < bytes)
                {
                    largest.insert(name, MapCost { part, size, bytes });
                }
            }
        }
        let linked = links.iter().any(|&row| row != [0; 2]);
        let [w, h] = if images.layer_sizes.is_empty() {
            images.size
        } else {
            [0; 2]
        };
        let flags = if linked { LINKED } else { 0 };
        bytes.extend([w, h, count | flags].into_iter().flat_map(u32::to_le_bytes));
        bytes.extend(
            images
                .layer_sizes
                .iter()
                .flatten()
                .flat_map(|n| n.to_le_bytes()),
        );
        if linked {
            bytes.extend(links.iter().flatten().flat_map(|n| n.to_le_bytes()));
            let mut sources = links.into_iter();
            images.layers.retain(|_| sources.next() == Some([0; 2]));
        }
        Ok((self.costs.bytes - before, images.layers))
    }
}

/// The Console installs the entire directory. An independent Workshop
/// preview instead starts at one model and needs only its referenced texels.
#[derive(Default)]
pub struct ImageScope<'a> {
    start: usize,
    outside: BTreeMap<(usize, usize), External<'a>>,
}

struct External<'a> {
    part: usize,
    layer: usize,
    pixels: &'a [u8],
}

pub enum ImageView<'a> {
    Upload([u32; 2], u32, &'a [u8]),
    Shared(usize, usize),
}

impl<'a> ImageScope<'a> {
    pub(in crate::cartridge) fn preview(
        start: usize,
        parts: &[super::StaticMesh<'a>],
        lookup: impl Fn(usize) -> Images<'a>,
    ) -> Self {
        let mut outside = BTreeMap::new();
        for (part, mesh) in parts.iter().enumerate() {
            let Some(i) = mesh.images.filter(|_| mesh.material_back == 0) else {
                continue;
            };
            for layer in 0..i.sources.len() {
                if let Some(key @ (owner, slot)) = i.source(layer)
                    && owner < start
                {
                    outside.entry(key).or_insert_with(|| External {
                        part,
                        layer,
                        pixels: lookup(owner).stored_layer(slot),
                    });
                }
            }
        }
        Self { start, outside }
    }

    /// Display bytes beyond those stored by this part of the cartridge.
    pub fn extra_bytes(&self, i: Images<'_>, part: usize) -> usize {
        (0..i.sources.len())
            .filter_map(|layer| {
                let first = self.outside.get(&i.source(layer)?)?;
                ((part, layer) == (first.part, first.layer)).then_some(first.pixels.len())
            })
            .sum()
    }

    fn view(
        &self,
        key: (usize, usize),
        part: usize,
        layer: usize,
        size: [u32; 2],
    ) -> ImageView<'a> {
        if let Some(local) = key.0.checked_sub(self.start) {
            return ImageView::Shared(local, key.1);
        }
        let first = &self.outside[&key];
        if (part, layer) == (first.part, first.layer) {
            ImageView::Upload(size, 1, first.pixels)
        } else {
            ImageView::Shared(first.part, first.layer)
        }
    }
}

fn pair(row: &[u8; 8]) -> [u32; 2] {
    [0, 4].map(|i| u32::from_le_bytes(row[i..i + 4].try_into().unwrap()))
}

/// The logical grid stays local. Only this part's own pixels follow the
/// headers. Link targets have already been checked on cartridge admission.
#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
pub struct Images<'a> {
    pub size: [u32; 2],
    pub layers: u32,
    pub pixels: &'a [u8],
    dimensions: &'a [[u8; 8]],
    sources: &'a [[u8; 8]],
}

impl<'a> Images<'a> {
    pub(in crate::cartridge) fn stack(size: [u32; 2], layers: u32, pixels: &'a [u8]) -> Self {
        debug_assert_eq!(
            pixels.len(),
            size[0] as usize * size[1] as usize * 4 * layers as usize
        );
        Self {
            size,
            layers,
            pixels,
            dimensions: &[],
            sources: &[],
        }
    }

    pub(in crate::cartridge) fn take(
        bytes: &mut &'a [u8],
        material_layers: u32,
    ) -> Result<Self, &'static str> {
        const INVALID: &str = "invalid RGBA8 dimensions or layer count";
        let (header, rest) = bytes
            .split_first_chunk::<12>()
            .ok_or("short image header")?;
        let [w, h, layers] =
            std::array::from_fn(|i| u32::from_le_bytes(header[i * 4..][..4].try_into().unwrap()));
        let linked = layers & LINKED != 0;
        let layers = layers & !LINKED;
        if layers == 0 || linked && layers != material_layers {
            return Err(INVALID);
        }
        // Only a material with that many mapped slots can declare a size table.
        let (dimensions, rest) = if [w, h] == [0, 0] && layers > 1 && layers == material_layers {
            let (table, rest) = rest.split_at_checked(layers as usize * 8).ok_or(INVALID)?;
            (table.as_chunks::<8>().0, rest)
        } else {
            (&[][..], rest)
        };
        let (sources, rest) = if linked {
            let (table, rest) = rest.split_at_checked(layers as usize * 8).ok_or(INVALID)?;
            let rows = table.as_chunks::<8>().0;
            if rows.iter().all(|row| pair(row) == [0; 2])
                || rows.iter().map(pair).any(|[p, l]| (p == 0) != (l == 0))
            {
                return Err("invalid material layer links");
            }
            (rows, rest)
        } else {
            (&[][..], rest)
        };
        let mut images = Self {
            size: [w, h],
            layers,
            pixels: &[],
            dimensions,
            sources,
        };
        let mut bytes_needed = 0usize;
        for (i, ([width, height], depth)) in images.groups().enumerate() {
            let len = [width, height, depth]
                .into_iter()
                .try_fold(4usize, |n, x| n.checked_mul(x as usize))
                .filter(|&n| n != 0)
                .ok_or(INVALID)?;
            if images.source(i).is_none() {
                bytes_needed = bytes_needed.checked_add(len).ok_or(INVALID)?;
            }
        }
        let (pixels, tail) = rest.split_at_checked(bytes_needed).ok_or(INVALID)?;
        *bytes = tail;
        images.pixels = pixels;
        images.size = images.sizes().next().ok_or(INVALID)?;
        Ok(images)
    }

    // Local layers are consecutive, ending at the first byte after
    // the image bank. Backward links consume no pixel bytes.
    pub(in crate::cartridge) fn plan_images(
        self,
        end: usize,
        plan: &mut crate::cartridge::codec::pixels::Plan,
    ) {
        let mut offset = end - self.pixels.len();
        for (i, size) in self.sizes().enumerate() {
            if self.source(i).is_none() {
                plan.push(offset, size);
                offset += size[0] as usize * size[1] as usize * 4;
            }
        }
        debug_assert_eq!(offset, end);
    }

    pub fn mixed_sizes(self) -> bool {
        !self.dimensions.is_empty()
    }

    pub fn sizes(self) -> impl ExactSizeIterator<Item = [u32; 2]> + 'a {
        (0..self.layers).map(move |layer| {
            if !self.mixed_sizes() {
                return self.size;
            }
            pair(&self.dimensions[layer as usize])
        })
    }

    /// Zero-based primitive and layer. A local slot owns its pixels.
    pub fn source(self, slot: usize) -> Option<(usize, usize)> {
        let [part, layer] = pair(self.sources.get(slot)?);
        Some((
            part.checked_sub(1)? as usize,
            layer.checked_sub(1)? as usize,
        ))
    }

    pub(in crate::cartridge) fn check_sources(
        self,
        index: usize,
        lookup: impl Fn(usize) -> Option<Self>,
    ) -> Result<(), &'static str> {
        for (i, size) in self.sizes().take(self.sources.len()).enumerate() {
            if let Some((part, layer)) = self.source(i)
                && !(part < index
                    && lookup(part).is_some_and(|owner| {
                        owner.source(layer).is_none() && owner.sizes().nth(layer) == Some(size)
                    }))
            {
                return Err("expected an earlier stored material layer of the same size");
            }
        }
        Ok(())
    }

    pub fn whole_source(self, scope: &ImageScope<'_>) -> Option<usize> {
        let (part, _) = self.source(0)?;
        (0..self.sources.len())
            .all(|i| self.source(i) == Some((part, i)))
            .then_some(part)?
            .checked_sub(scope.start)
    }

    pub fn view_count(self) -> usize {
        if self.mixed_sizes() || !self.sources.is_empty() {
            self.layers as usize
        } else {
            1
        }
    }

    fn groups(self) -> impl Iterator<Item = ([u32; 2], u32)> + 'a {
        let count = self.view_count();
        let depth = if count == 1 { self.layers } else { 1 };
        self.sizes().take(count).map(move |size| (size, depth))
    }

    pub fn views<'s>(
        self,
        scope: &'s ImageScope<'a>,
        index: usize,
    ) -> impl Iterator<Item = ImageView<'a>> + 's
    where
        'a: 's,
    {
        let mut rest = self.pixels;
        self.groups()
            .enumerate()
            .map(move |(i, (size @ [w, h], depth))| {
                if let Some(key) = self.source(i) {
                    return scope.view(key, index, i, size);
                }
                let (pixels, tail) = rest.split_at(w as usize * h as usize * depth as usize * 4);
                rest = tail;
                ImageView::Upload(size, depth, pixels)
            })
    }

    // Admission checked this direct owner and its dimensions.
    fn stored_layer(self, slot: usize) -> &'a [u8] {
        let bytes = |[w, h]: [u32; 2]| w as usize * h as usize * 4;
        let start = if self.view_count() == 1 {
            slot * bytes(self.size)
        } else {
            self.sizes()
                .take(slot)
                .enumerate()
                .filter(|(i, _)| self.source(*i).is_none())
                .map(|(_, size)| bytes(size))
                .sum()
        };
        &self.pixels[start..][..bytes(self.sizes().nth(slot).unwrap())]
    }
}

#[test]
fn linked_pixels_must_have_a_direct_owner() {
    let words = |rows: &[u32]| {
        rows.iter()
            .flat_map(|v| v.to_le_bytes())
            .collect::<Vec<_>>()
    };
    let owner = words(&[1, 1, 2, 17, 42]);
    let i = Images::take(&mut owner.as_slice(), 2).unwrap();
    // One external slot, one local slot, then unrelated skin data.
    let data = words(&[1, 1, LINKED | 2, 1, 2, 0, 0, 91, 73]);
    for end in 0..data.len() - 4 {
        assert!(Images::take(&mut &data[..end], 2).is_err());
    }
    let mut rest = data.as_slice();
    let linked = Images::take(&mut rest, 2).unwrap();
    assert_eq!(rest, 73u32.to_le_bytes());
    assert_eq!(linked.stored_layer(1), 91u32.to_le_bytes());
    linked.check_sources(1, |_| Some(i)).unwrap();
    assert!(linked.check_sources(0, |_| unreachable!()).is_err());
    assert!(Images::take(&mut data.as_slice(), 1).is_err());
    for link in [[0, 0], [0, 1], [1, 0]] {
        let [p, l] = link;
        let bad = words(&[1, 1, LINKED | 1, p, l, 0]);
        assert!(Images::take(&mut bad.as_slice(), 1).is_err());
    }
    for [w, p, l] in [[2, 1, 1], [1, 1, 3], [1, 2, 1], [1, 4, 1]] {
        let bad = words(&[w, 1, LINKED | 1, p, l]);
        let layer = Images::take(&mut bad.as_slice(), 1).unwrap();
        assert!(
            layer
                .check_sources(2, |part| [i, linked].get(part).copied())
                .is_err()
        );
    }
}
