//! Frame-local bitmap drawing on the host's display-referred sRGB output.
use super::{attachment, bind, pipeline, texture};
use bytemuck::{Pod, Zeroable, cast_slice};
use std::borrow::Cow;
use wgpu as w;

/// Use the same pixel-center cut lists for ordinary and programmable draws.
pub fn append_stages(text: &mut String, vertex: bool, fragment: bool) {
    text.push('\n');
    if !vertex {
        text.push_str("fn canvas_vertex(v: Canvas) -> Canvas { return v; }\n");
    }
    if !fragment {
        text.push_str("fn canvas_fragment(v: Canvas) -> vec4<f32> { return v.color; }\n");
    }
    text.push_str(include_str!("canvas/sampling.wgsl"));
    text.push_str(include_str!("canvas/stages.wgsl"));
}

/// Frame planning needs just a sprite ID and the extent of the uploaded image.
#[derive(Clone, Copy)]
pub struct AtlasInfo {
    pub id: u32,
    pub size: [u32; 2],
}

impl Atlas<'_> {
    pub fn info(&self) -> AtlasInfo {
        AtlasInfo {
            id: self.id,
            size: self.size,
        }
    }
}

#[derive(Clone, Copy)]
pub struct Atlas<'a> {
    pub id: u32,
    pub size: [u32; 2],
    pub pixels: &'a [u8],
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Image {
    Sprite(u32, [u32; 4]), // handle, source xywh in texels
    Glyph(u32, u32),       // font handle, Unicode scalar
}

/// Fixed 8×8 ASCII face shared by Game labels and host widgets.
pub const LABEL_FONT: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Quad {
    pub image: Image,
    pub dst: [i32; 4],  // xywh in logical units
    pub rgba: u32,      // linear, straight RGBA8
    pub clip: [i32; 4], // half-open left, top, right, bottom
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scale {
    #[default]
    Integer,
    Fit,
}

#[derive(Clone, Copy)]
pub struct Canvas {
    // Target coordinate = (origin + logical coordinate * step) / denominator.
    // Keep the centered fit exact, including half pixels and fractional texel edges.
    origin: [i128; 2],
    logical: [i128; 2],
    declared: bool,
    step: i128,
    denominator: i128,
    raster: Option<([u32; 4], [u32; 4])>,
}

impl Canvas {
    /// Nonempty host view in target pixels, optional nonzero logical dimensions.
    pub fn new(view: [u32; 4], logical: Option<[u32; 2]>) -> Self {
        Self::scaled(view, logical, Scale::Integer)
    }

    pub fn scaled(view: [u32; 4], logical: Option<[u32; 2]>, scale: Scale) -> Self {
        let size = [view[2], view[3]];
        let mut canvas = Self::fit_within(view, logical.unwrap_or(size), scale, size);
        canvas.declared = logical.is_some();
        canvas
    }

    /// Fit to the available area but center in the full view, even on half pixels.
    pub fn fit_within(
        [x, y, w, h]: [u32; 4],
        logical: [u32; 2],
        scale: Scale,
        available: [u32; 2],
    ) -> Self {
        let [lw, lh] = logical.map(i128::from);
        let [aw, ah] = available.map(i128::from);
        let [x, y, w, h] = [x, y, w, h].map(i128::from);
        let (n, d) = if aw * lh <= ah * lw {
            (aw, lw)
        } else {
            (ah, lh)
        };
        let (n, d) = if scale == Scale::Integer && n >= d {
            (n / d, 1)
        } else {
            (n, d)
        };
        Self {
            origin: [(2 * x + w) * d - lw * n, (2 * y + h) * d - lh * n],
            logical: [lw, lh],
            declared: true,
            step: 2 * n,
            denominator: 2 * d,
            raster: None,
        }
    }

    /// Sum clipped area in fractions of the authored view. A declared
    /// canvas always clips at its far edges. In native pixels, a larger
    /// window can reveal more of a sprite. Charge through its far edge
    /// using the view needed to reveal it. This bounds visible coverage
    /// without charging more on expansion or proportional resizing.
    pub fn hook_coverage(&self, draws: &[Quad], units: u64) -> u64 {
        let axis = |start: i128, end: i128, limit: i128| {
            let (end, extent) = if self.declared {
                (end.min(limit), limit)
            } else {
                (end, limit.max(end))
            };
            ((end - start.max(0)).max(0) as u128, extent.max(1) as u128)
        };
        draws.iter().fold(0u64, |sum, q| {
            let [x, y, w, h] = q.dst.map(i128::from);
            let [l, t, r, b] = q.clip.map(i128::from);
            let (dx, width) = axis(x.max(l), (x + w).min(r), self.logical[0]);
            let (dy, height) = axis(y.max(t), (y + h).min(b), self.logical[1]);
            let scaled = (dx * dy * u128::from(units)).div_ceil(width * height);
            sum.saturating_add(scaled as u64)
        })
    }

    /// Exact target transform: (origin + logical * step) / denominator.
    pub fn transform(&self) -> ([i128; 2], i128, i128) {
        (self.origin, self.step, self.denominator)
    }

    /// Keep layout and pointer coordinates on the display. Map edges
    /// within this view's exact backing strip before rounding to texels.
    pub fn on_target(mut self, view: [u32; 4], target: [u32; 4]) -> Self {
        self.raster = (view != target).then_some((view, target));
        self
    }

    pub fn pointer(&self, pixel: [f64; 2]) -> Option<[f64; 2]> {
        let mut local = [0.; 2];
        let d = self.denominator as f64;
        for i in 0..2 {
            // Decide ownership in target space, before rounding the inverse.
            let start = self.origin[i] as f64 / d;
            let end = (self.origin[i] + self.logical[i] * self.step) as f64 / d;
            if !(start..end).contains(&pixel[i]) {
                return None;
            }
            let v = pixel[i].mul_add(d, -(self.origin[i] as f64)) / self.step as f64;
            local[i] = v.clamp(0., (self.logical[i] as f64).next_down());
        }
        Some(local)
    }

    // First pixel with center >= the projected edge at value / parts.
    // For nonnegative p/q, ceil(p/q - 1/2) = (p + q/2 - 1) div q (q even).
    fn edge(&self, axis: usize, value: i128, parts: i128) -> u32 {
        let v = value.clamp(0, self.logical[axis] * parts);
        let mut p = self.origin[axis] * parts + v * self.step;
        let mut q = self.denominator * parts;
        if let Some((view, target)) = self.raster {
            let local = p - q * i128::from(view[axis]);
            q *= i128::from(view[axis + 2]);
            p = q * i128::from(target[axis]) + local * i128::from(target[axis + 2]);
        }
        // Project in wide arithmetic, but normal display sizes only need a
        // native division. Keep the same numerator for extreme coordinates.
        let numerator = p + q / 2 - 1;
        if let (Ok(n), Ok(d)) = (u64::try_from(numerator), u64::try_from(q)) {
            (n / d) as u32
        } else {
            (numerator / q) as u32
        }
    }

    fn bounds(&self, edges: [i128; 4]) -> [u32; 4] {
        std::array::from_fn(|i| self.edge(i % 2, edges[i], 1))
    }

    // Invert the unrounded projection at the raster edges. Cutting a
    // partially visible quad must not stretch its visible UV range.
    fn local_axis(
        &self,
        axis: usize,
        first: u32,
        last: u32,
        start: i128,
        length: i128,
    ) -> [u32; 2] {
        let mut offset = self.origin[axis] + start * self.step;
        let mut span = length * self.step;
        let mut d = self.denominator;
        if let Some((view, target)) = self.raster {
            let scale = i128::from(target[axis + 2]);
            offset -= d * i128::from(view[axis]);
            d *= i128::from(view[axis + 2]);
            offset = offset * scale + d * i128::from(target[axis]);
            span *= scale;
        }
        [d * i128::from(first) - offset, d * i128::from(last - first)]
            .map(|n| (n as f32 / span as f32).to_bits())
    }

    /// Count the visible rows and columns that need sample indices.
    /// Short source axes use inline instance cuts.
    pub fn texels(&self, draws: &[Quad]) -> usize {
        draws
            .iter()
            .map(|q| {
                if Frame::lookup_axes(q.image) == [false; 2] {
                    return 0;
                }
                let [x, y, w, h] = q.dst.map(i128::from);
                let [l, t, r, b] = q.clip.map(i128::from);
                // Projection is monotone. Intersect before rounding so the
                // capacity pass projects only the four visible edges.
                let [x0, y0, x1, y1] =
                    self.bounds([x.max(l), y.max(t), (x + w).min(r), (y + h).min(b)]);
                if x0 >= x1 || y0 >= y1 {
                    return 0;
                }
                Frame::texel_capacity(q.image, [x1 - x0, y1 - y0])
            })
            .sum()
    }
}

// Two small development atlases and the host bitmap faces. The outer
// texels distinguish region-local sampling from clamping to the whole image.
const GUARD: [u8; 4] = [255, 0, 255, 255];
const fn atlas(alpha: u8) -> [[u8; 4]; 12] {
    let mut pixels = [GUARD; 12];
    pixels[5] = [255, 255, 255, alpha];
    pixels[6] = [128, 128, 128, 255];
    pixels
}
const SOLID: [[u8; 4]; 12] = atlas(255);
const FADE: [[u8; 4]; 12] = atlas(128);
// Keep the original scoreboard in the first five rows. Pack eight ASCII
// cells per aligned row below it so every bitmap still uses one texture.
const FONT_SIZE: [u32; 2] = [64, 5 + 12 * 8];
const FONT_PIXELS: usize = (FONT_SIZE[0] * FONT_SIZE[1]) as usize;
static FONT: [[u8; 4]; FONT_PIXELS] = {
    let digits = [
        [2, 5, 5, 5, 2],
        [2, 6, 2, 2, 7],
        [7, 1, 7, 4, 7],
        [7, 1, 7, 1, 7],
        [5, 5, 7, 1, 1],
        [7, 4, 7, 1, 7],
        [7, 4, 7, 5, 7],
        [7, 1, 2, 2, 2],
        [7, 5, 7, 5, 7],
        [7, 5, 7, 1, 7],
        [7, 5, 5, 5, 7],
    ];
    let mut pixels = [[0; 4]; FONT_PIXELS];
    let mut i = 0;
    while i < 165 {
        if digits[i % 33 / 3][i / 33] & (4 >> (i % 3)) != 0 {
            pixels[i / 33 * 64 + i % 33] = [255; 4];
        }
        i += 1;
    }
    i = 0;
    while i < FONT_PIXELS - 5 * 64 {
        let col = i % 64;
        let row = i / 64;
        let code = 32 + row / 8 * 8 + col / 8;
        if font8x8::legacy::BASIC_LEGACY[code][row % 8] & (1 << (col % 8)) != 0 {
            pixels[5 * 64 + i] = [255; 4];
        }
        i += 1;
    }
    pixels
};

pub const TEXTURE_BYTES: usize = size_of_val(&SOLID) + size_of_val(&FADE) + size_of_val(&FONT);
pub const STAGING_BYTES: usize =
    (3 + 3 + FONT_SIZE[1] as usize) * w::COPY_BYTES_PER_ROW_ALIGNMENT as usize;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Instance {
    edges: [f32; 4],
    columns: [u32; 3],
    source: u32,
    rows: [u32; 4],
    rgba: u32,
}

#[derive(Clone)]
struct Batch {
    texture: usize,
    clip: [u32; 4],
    end: u32,
    // Zero is the stock pipeline. A nonzero key indexes only active runs.
    effect: u32,
}

#[derive(Clone)]
struct State {
    pipeline: w::RenderPipeline,
    textures: std::ops::Range<usize>,
}

#[derive(Default, Clone)]
struct Effects {
    states: Vec<State>,
    textures: Vec<(u32, u32)>,
}

/// A specialized pipeline and its used texture bindings. Numeric
/// values travel with the instances and are deliberately absent from the key.
pub struct Hook<'a> {
    pub pipeline: &'a w::RenderPipeline,
    pub textures: &'a [(u32, u32)],
    pub words: &'a [u32],
}

pub struct Frame {
    instances: Vec<Instance>,
    planned: usize,
    texels: Vec<u32>,
    batches: Vec<Batch>,
    effects: Effects,
    pub missing_sprite: usize,
    pub missing_font: usize,
    pub invalid_region: usize,
}

/// A single upload for both lookup indices and quad instances.
pub struct Uploaded<'a> {
    batches: Cow<'a, [Batch]>,
    effects: Cow<'a, Effects>,
    cut: u64,
    data: Option<w::Buffer>,
}

impl Frame {
    pub const BATCH_BYTES: usize = size_of::<Batch>();
    pub const CPU_PER_QUAD: usize = size_of::<Instance>() + Self::BATCH_BYTES;

    /// Reserve for the total recorded count before filtering missing or clipped images.
    pub fn new(count: usize) -> Self {
        Self::with_texels(count, 0).expect("bitmap allocation")
    }

    fn lookup_axes(image: Image) -> [bool; 2] {
        match image {
            Image::Sprite(_, [_, _, w, h]) => [w > 4, h > 5],
            Image::Glyph(LABEL_FONT, _) => [true, true],
            _ => [false, false],
        }
    }

    /// At most one index per target column or row beyond the inline cuts.
    pub fn texel_capacity(image: Image, [width, height]: [u32; 2]) -> usize {
        let [columns, rows] = Self::lookup_axes(image);
        usize::from(columns) * width as usize + usize::from(rows) * height as usize
    }

    pub fn with_texels(count: usize, texels: usize) -> Option<Self> {
        let mut frame = Self {
            instances: Vec::new(),
            planned: 0,
            texels: Vec::new(),
            batches: Vec::new(),
            effects: Effects::default(),
            missing_sprite: 0,
            missing_font: 0,
            invalid_region: 0,
        };
        frame.instances.try_reserve_exact(count).ok()?;
        frame.texels.try_reserve_exact(texels).ok()?;
        frame.batches.try_reserve_exact(count).ok()?;
        Some(frame)
    }

    /// Valid game submissions before display-dependent clipping. A tiny
    /// sprite can cover no sample centers until the user enlarges the window.
    pub fn planned_bytes(&self) -> usize {
        self.planned
    }

    pub fn bytes(&self) -> usize {
        self.instances.len() * size_of::<Instance>()
    }

    /// Source per batch, lookup per state change, plus referenced texture groups.
    pub fn bind_groups(&self) -> usize {
        if self.effects.states.is_empty() {
            return self.batches.len() + usize::from(!self.batches.is_empty());
        }
        let mut n = self.batches.len();
        let mut previous = None;
        for b in &self.batches {
            if previous != Some(b.effect) {
                previous = Some(b.effect);
                n += 1;
                if b.effect != 0
                    && !self.effects.states[b.effect as usize - 1]
                        .textures
                        .is_empty()
                {
                    n += 1;
                }
            }
        }
        n
    }

    pub fn texel_bytes(&self) -> usize {
        size_of_val(self.texels.as_slice())
    }

    /// The host checks device memory before we map the buffer. Both
    /// streams are aligned to four bytes and the lookup starts at zero.
    pub fn upload(
        &self,
        allocate: impl FnOnce(w::BufferDescriptor<'_>) -> Result<w::Buffer, &'static str>,
    ) -> Result<Uploaded<'_>, &'static str> {
        let mut upload = Uploaded {
            batches: Cow::Borrowed(&self.batches),
            effects: Cow::Borrowed(&self.effects),
            cut: self.texel_bytes() as u64,
            data: None,
        };
        if self.instances.is_empty() {
            return Ok(upload);
        }
        let cut = self.texel_bytes();
        let data = allocate(w::BufferDescriptor {
            label: Some("bitmap indices and quads"),
            size: (cut + self.bytes()) as u64,
            usage: w::BufferUsages::VERTEX | w::BufferUsages::STORAGE,
            mapped_at_creation: true,
        })?;
        {
            let mut mapped = data
                .get_mapped_range_mut(..)
                .map_err(|_| "bitmap_staging")?;
            if cut != 0 {
                mapped
                    .slice(..cut)
                    .copy_from_slice(cast_slice(&self.texels));
            }
            mapped
                .slice(cut..)
                .copy_from_slice(cast_slice(&self.instances));
        }
        data.unmap();
        upload.data = Some(data);
        Ok(upload)
    }

    /// Keep just the uploaded buffer and its draw ranges. The CPU instances
    /// and lookup tables are no longer needed after the copy.
    pub fn into_uploaded<E>(
        self,
        upload: impl FnOnce(&Self) -> Result<Uploaded<'_>, E>,
    ) -> Result<Uploaded<'static>, E> {
        let Uploaded { data, cut, .. } = upload(&self)?;
        Ok(Uploaded {
            batches: Cow::Owned(self.batches),
            effects: Cow::Owned(self.effects),
            cut,
            data,
        })
    }

    pub fn view(&mut self, [width, height]: [u32; 2], canvas: Canvas, draws: &[Quad]) {
        self.view_with_atlases([width, height], canvas, draws, &[]);
    }

    pub fn view_with_atlases(
        &mut self,
        size: [u32; 2],
        canvas: Canvas,
        draws: &[Quad],
        atlases: &[AtlasInfo],
    ) {
        self.record(size, canvas, draws, atlases, None);
    }

    /// Per visible quad: source origin, extent, material offset and the
    /// inverse projection. Account for these words alongside the cut lists.
    pub const HOOK_WORDS: usize = 8;

    pub fn effect_bytes(runs: usize, textures: usize) -> usize {
        runs * size_of::<State>() + textures * size_of::<(u32, u32)>()
    }

    pub fn reserve_effects(&mut self, runs: usize, textures: usize) -> Option<()> {
        self.effects.states.try_reserve_exact(runs).ok()?;
        self.effects.textures.try_reserve_exact(textures).ok()
    }

    pub fn view_with_hooks(
        &mut self,
        size: [u32; 2],
        canvas: Canvas,
        draws: &[Quad],
        atlases: &[AtlasInfo],
        hook: Hook<'_>,
    ) -> u64 {
        let base = self.texels.len() as u32;
        self.texels.extend_from_slice(hook.words);
        let states = &self.effects.states;
        let same = states.last().is_some_and(|last| {
            last.pipeline == *hook.pipeline
                && &self.effects.textures[last.textures.clone()] == hook.textures
        });
        let key = states.len() as u32 + u32::from(!same);
        let pixels = self.record(size, canvas, draws, atlases, Some((base, key)));
        if pixels == 0 {
            // A fully clipped submission cannot split two visible batches.
            self.texels.truncate(base as usize);
        } else if !same {
            let start = self.effects.textures.len();
            self.effects.textures.extend_from_slice(hook.textures);
            self.effects.states.push(State {
                pipeline: hook.pipeline.clone(),
                textures: start..self.effects.textures.len(),
            });
        }
        pixels
    }

    fn record(
        &mut self,
        [width, height]: [u32; 2],
        canvas: Canvas,
        draws: &[Quad],
        atlases: &[AtlasInfo],
        material: Option<(u32, u32)>,
    ) -> u64 {
        let mut pixels = 0u64;
        let mut previous_clip = None;
        for q in draws {
            let (texture, region) = match q.image {
                Image::Sprite(id, region @ [x, y, w, h]) => {
                    let (index, [tw, th]) = if (1..=2).contains(&id) {
                        (id as usize - 1, [4, 3])
                    } else if let Ok(i) = atlases.binary_search_by_key(&id, |a| a.id) {
                        (3 + i, atlases[i].size)
                    } else {
                        self.missing_sprite += 1;
                        continue;
                    };
                    if w == 0 || h == 0 || x.saturating_add(w) > tw || y.saturating_add(h) > th {
                        self.invalid_region += 1;
                        continue;
                    }
                    (index, region)
                }
                Image::Glyph(1, code) => {
                    let index = match code {
                        32 => continue,
                        48..=57 => code - 48,
                        _ => 10,
                    };
                    (2, [index * 3, 0, 3, 5])
                }
                Image::Glyph(LABEL_FONT, code) => {
                    let index = match code {
                        32 => continue,
                        33..=126 => code - 32,
                        _ => u32::from(b'?') - 32,
                    };
                    (2, [index % 8 * 8, 5 + index / 8 * 8, 8, 8])
                }
                Image::Glyph(..) => {
                    self.missing_font += 1;
                    continue;
                }
            };
            self.planned += size_of::<Instance>();
            let clip @ [l, t, r, b] = match previous_clip {
                Some((logical, clip)) if logical == q.clip => clip,
                _ => {
                    let clip = canvas.bounds(q.clip.map(i128::from));
                    previous_clip = Some((q.clip, clip));
                    clip
                }
            };
            let [x, y, w, h] = q.dst.map(i128::from);
            let [x0, y0, x1, y1] = canvas.bounds([x, y, x + w, y + h]);
            if x0.max(l) >= x1.min(r) || y0.max(t) >= y1.min(b) {
                continue;
            }
            let nx = |v| 2. * v as f32 / width as f32 - 1.;
            let ny = |v| 1. - 2. * v as f32 / height as f32;
            // Inline short cut lists. Otherwise expand the same exact cuts into
            // one index per visible column/row, never per destination texel.
            let [sx, sy, sw, sh] = region;
            let mut cuts = |axis,
                            start: i128,
                            size: i128,
                            count: u32,
                            first: u32,
                            last: u32,
                            out: &mut [u32]| {
                let n = i128::from(count);
                let edge = |k: u32| canvas.edge(axis, start * n + size * i128::from(k), n);
                if count as usize <= out.len() + 1 {
                    for k in 1..count {
                        out[k as usize - 1] = edge(k);
                    }
                } else {
                    let base = self.texels.len();
                    out[..3].copy_from_slice(&[1 << 31, base as u32, first]);
                    for k in 1..=count {
                        let end = edge(k).clamp(first, last);
                        self.texels.resize(base + (end - first) as usize, k - 1);
                        if end == last {
                            break;
                        }
                    }
                }
            };
            let mut columns = [u32::MAX; 3];
            let mut rows = [u32::MAX; 4];
            cuts(0, x, w, sw, x0.max(l), x1.min(r), &mut columns);
            cuts(1, y, h, sh, y0.max(t), y1.min(b), &mut rows);
            let mut source = sx | (sy << 16);
            if let Some((base, _)) = material {
                // Native coverage is measured separately from admission.
                let area = u64::from(x1.min(r) - x0.max(l)) * u64::from(y1.min(b) - y0.max(t));
                pixels = pixels.saturating_add(area);
                let index = self.texels.len() as u32;
                let [u, du] = canvas.local_axis(0, x0, x1, x, w);
                let [v, dv] = canvas.local_axis(1, y0, y1, y, h);
                self.texels.extend([source, sw, sh, base, u, v, du, dv]);
                source = index;
            }
            self.instances.push(Instance {
                edges: [nx(x0), ny(y0), nx(x1), ny(y1)],
                columns,
                source,
                rows,
                rgba: q.rgba,
            });
            let end = self.instances.len() as u32;
            let effect = material.map_or(0, |(_, key)| key);
            match self.batches.last_mut() {
                Some(last)
                    if last.texture == texture && last.clip == clip && last.effect == effect =>
                {
                    last.end = end
                }
                _ => self.batches.push(Batch {
                    texture,
                    clip,
                    end,
                    effect,
                }),
            }
        }
        pixels
    }
}

pub struct Bitmap {
    pipeline: w::RenderPipeline,
    textures: Vec<w::BindGroup>,
    views: Vec<(u32, w::TextureView)>,
}

impl Bitmap {
    pub fn upload<'a, E>(
        device: &w::Device,
        format: w::TextureFormat,
        atlases: impl IntoIterator<Item = Atlas<'a>, IntoIter: ExactSizeIterator>,
        write: impl FnMut(&w::Texture, &[u8]) -> Result<(), E>,
    ) -> Result<Self, E> {
        Self::upload_with_effects(device, format, atlases, false, write)
    }

    pub fn view_bytes(atlases: usize) -> usize {
        (3 + atlases) * size_of::<(u32, w::TextureView)>()
    }

    /// Retain one handle per uploaded image only when custom pipelines
    /// need a bind group with their own inferred layout.
    pub fn upload_with_effects<'a, E>(
        device: &w::Device,
        format: w::TextureFormat,
        atlases: impl IntoIterator<Item = Atlas<'a>, IntoIter: ExactSizeIterator>,
        effects: bool,
        mut write: impl FnMut(&w::Texture, &[u8]) -> Result<(), E>,
    ) -> Result<Self, E> {
        let shader = device.create_shader_module(w::ShaderModuleDescriptor {
            label: Some("canvas.wgsl"),
            source: w::ShaderSource::Wgsl(
                concat!(
                    include_str!("canvas.wgsl"),
                    "\n",
                    include_str!("canvas/sampling.wgsl")
                )
                .into(),
            ),
        });
        let pipeline = Self::pipeline(device, format, &shader);
        let atlases = atlases.into_iter();
        let mut textures = Vec::with_capacity(3 + atlases.len());
        let mut views = Vec::with_capacity(if effects { 3 + atlases.len() } else { 0 });
        let mut upload = |id, size: [u32; 2], pixels: &[u8]| -> Result<(), E> {
            let image = texture(
                device,
                size,
                w::TextureFormat::Rgba8UnormSrgb,
                w::TextureUsages::TEXTURE_BINDING | w::TextureUsages::COPY_DST,
            );
            write(&image, pixels)?;
            let view = image.create_view(&Default::default());
            textures.push(bind(
                device,
                &pipeline,
                0,
                w::BindingResource::TextureView(&view),
            ));
            if effects {
                views.push((id, view));
            }
            Ok(())
        };
        upload(0, [4, 3], SOLID.as_flattened())?;
        upload(0, [4, 3], FADE.as_flattened())?;
        upload(0, FONT_SIZE, FONT.as_flattened())?;
        for atlas in atlases {
            upload(atlas.id, atlas.size, atlas.pixels)?;
        }
        Ok(Self {
            pipeline,
            textures,
            views,
        })
    }

    /// Ordinary and specialized draws share the instance layout, target and blend state.
    pub fn pipeline(
        device: &w::Device,
        format: w::TextureFormat,
        shader: &w::ShaderModule,
    ) -> w::RenderPipeline {
        pipeline(
            device,
            shader,
            ("vertex", "fragment"),
            w::ColorTargetState {
                format,
                blend: Some(w::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask: w::ColorWrites::ALL,
            },
            &[Some(w::VertexBufferLayout {
                array_stride: size_of::<Instance>() as u64,
                step_mode: w::VertexStepMode::Instance,
                attributes: &w::vertex_attr_array![0=>Float32x4,1=>Uint32x4,2=>Uint32x4,3=>Uint32],
            })],
            None,
        )
    }

    // Canvas and Screen resolve texture references against the same installed
    // atlas views. The inferred layout can have holes for unused parameters.
    pub(crate) fn parameters<'a>(
        &'a self,
        device: &w::Device,
        pipeline: &w::RenderPipeline,
        textures: &[(u32, u32)],
        entries: &mut Vec<w::BindGroupEntry<'a>>,
    ) -> w::BindGroup {
        entries.clear();
        for &(binding, id) in textures {
            let i = self.views[3..]
                .binary_search_by_key(&id, |&(id, _)| id)
                .expect("validated shader atlas");
            entries.push(w::BindGroupEntry {
                binding,
                resource: w::BindingResource::TextureView(&self.views[i + 3].1),
            });
        }
        device.create_bind_group(&w::BindGroupDescriptor {
            label: Some("AX shader texture parameters"),
            layout: &pipeline.get_bind_group_layout(2),
            entries,
        })
    }

    /// One pass after all scene blits. Returns actual instanced draws, not commands received.
    pub fn draw(
        &self,
        device: &w::Device,
        encoder: &mut w::CommandEncoder,
        output: &w::TextureView,
        upload: &Uploaded<'_>,
    ) -> usize {
        let Some(data) = &upload.data else {
            return 0;
        };
        let cut = upload.cut;
        let mut color = attachment(output, w::Color::BLACK);
        color.ops.load = w::LoadOp::Load;
        let mut pass = encoder.begin_render_pass(&w::RenderPassDescriptor {
            label: Some("AX bitmap HUD"),
            color_attachments: &[Some(color)],
            ..Default::default()
        });
        pass.set_vertex_buffer(0, data.slice(cut..));
        let mut start = 0;
        let mut previous = None;
        let mut entries = Vec::new();
        let mut atlas = None;
        for batch in upload.batches.iter() {
            let state = batch
                .effect
                .checked_sub(1)
                .map(|i| &upload.effects.states[i as usize]);
            let pipeline = state.map_or(&self.pipeline, |s| &s.pipeline);
            if previous != Some(batch.effect) {
                previous = Some(batch.effect);
                pass.set_pipeline(pipeline);
                // Inline-only frames never read the lookup. Bind the same buffer.
                let lookup = bind(
                    device,
                    pipeline,
                    1,
                    w::BindingResource::Buffer(w::BufferBinding {
                        buffer: data,
                        offset: 0,
                        size: w::BufferSize::new(cut),
                    }),
                );
                pass.set_bind_group(1, &lookup, &[]);
                if let Some(state) = state
                    && !state.textures.is_empty()
                {
                    let parameters = self.parameters(
                        device,
                        pipeline,
                        &upload.effects.textures[state.textures.clone()],
                        &mut entries,
                    );
                    pass.set_bind_group(2, &parameters, &[]);
                }
            }
            let [l, t, r, b] = batch.clip;
            pass.set_scissor_rect(l, t, r - l, b - t);
            if state.is_some() {
                // Clip changes can split thousands of batches without
                // changing the inferred layout or the source atlas.
                let key = (batch.effect, batch.texture);
                if atlas.as_ref().is_none_or(|(last, _)| *last != key) {
                    atlas = Some((
                        key,
                        bind(
                            device,
                            pipeline,
                            0,
                            w::BindingResource::TextureView(&self.views[batch.texture].1),
                        ),
                    ));
                }
                pass.set_bind_group(0, &atlas.as_ref().unwrap().1, &[]);
            } else {
                pass.set_bind_group(0, &self.textures[batch.texture], &[]);
            }
            pass.draw(0..6, start..batch.end);
            start = batch.end;
        }
        upload.batches.len()
    }
}

#[test]
fn labels_select_the_bundled_face_and_charge_visible_lookup_axes() {
    use font8x8::{BASIC_FONTS, UnicodeFonts};
    for ch in (' '..='~').chain(['\0', '\u{7f}', '☃']) {
        let label = Quad {
            image: Image::Glyph(LABEL_FONT, ch as u32),
            dst: [0, 0, 8, 8],
            rgba: u32::MAX,
            clip: [0, 0, 8, 8],
        };
        for side in [5, 8, 16] {
            let grid = Canvas::new([0, 0, side, side], Some([8, 8]));
            let limit = grid.texels(&[label]);
            let mut frame = Frame::with_texels(1, limit).unwrap();
            frame.view([side; 2], grid, &[label]);
            assert_eq!(frame.missing_font, 0);
            if ch == ' ' {
                assert!(frame.instances.is_empty() && frame.texels.is_empty());
                continue;
            }
            assert_eq!(frame.texels.len(), limit);
            let src = frame.instances[0].source as usize;
            let base = (src >> 16) * FONT_SIZE[0] as usize + (src & 0xffff);
            let expected = BASIC_FONTS
                .get(if ch.is_ascii_graphic() { ch } else { '?' })
                .unwrap();
            let lookup: Vec<_> = (0..side).map(|p| (2 * p + 1) * 8 / (2 * side)).collect();
            assert_eq!(frame.texels, lookup.repeat(2));
            for (j, bits) in expected.into_iter().enumerate() {
                for x in 0..8 {
                    let ink = if bits & (1 << x) != 0 { 255 } else { 0 };
                    assert_eq!(FONT[base + j * 64 + x], [ink; 4], "{ch:?} at {x},{j}");
                }
            }
        }
    }
}

#[test]
fn reduced_target_preserves_the_display_clip_and_only_uploads_visible_axes() {
    let label = Quad {
        image: Image::Glyph(LABEL_FONT, 'A' as u32),
        dst: [0, 0, 8, 8],
        rgba: u32::MAX,
        clip: [1, 2, 7, 5],
    };
    // An integer scale of three gives a 24×24 label at (7.5, 5.5).
    // Its clipped edges at half resolution cover 9 columns and 4 rows.
    let grid = Canvas::new([7, 4, 25, 27], Some([8, 8])).on_target([0, 0, 32, 32], [0, 0, 16, 16]);
    assert_eq!(grid.texels(&[label]), 13);
    let mut frame = Frame::with_texels(1, 13).unwrap();
    frame.view([16, 16], grid, &[label]);
    assert_eq!(frame.texels.len(), 13);
    assert_eq!(frame.batches[0].clip, [5, 6, 14, 10]);

    // On a 1923-wide display the second player's first pixel is 961.
    // Halving that coordinate in isolation would steal backing column 480.
    let right = [961, 0, 962, 1080];
    let grid = Canvas::new(right, None).on_target(right, [481, 0, 481, 540]);
    assert_eq!(grid.bounds([0, 0, 962, 1080]), [481, 0, 962, 540]);
}

#[test]
fn reduced_glyph_keeps_wide_products_until_rounding() {
    // The 8-way cut denominator exceeds u64. Pixel centers across the
    // 5-column and 7-row target both land exactly on the middle boundary.
    let side = 2_000_000_000;
    let display = [0, 0, side, side];
    let grid =
        Canvas::scaled(display, Some([side; 2]), Scale::Fit).on_target(display, [0, 0, 5, 7]);
    let quad = Quad {
        image: Image::Glyph(LABEL_FONT, 'A' as u32),
        dst: display.map(|v| v as i32),
        rgba: u32::MAX,
        clip: display.map(|v| v as i32),
    };
    assert_eq!(grid.texels(&[quad]), 12);
    let mut frame = Frame::with_texels(1, 12).unwrap();
    frame.view([5, 7], grid, &[quad]);
    assert_eq!(frame.texels, [0, 2, 4, 5, 7, 0, 1, 2, 4, 5, 6, 7]);
}

#[test]
fn clipped_glyph_uses_each_backing_axis_and_owns_exact_ties() {
    let label = Quad {
        image: Image::Glyph(LABEL_FONT, 'K' as u32),
        dst: [-1, -1, 8, 8],
        rgba: u32::MAX,
        clip: [1, 1, 6, 5],
    };
    // Target (5/3 + x/2, 4 + 3y/4). Invert at the six visible centers
    // and add one for the negative glyph origin. Row 5.5 lands exactly
    // on source row 3, which owns the boundary.
    let grid = Canvas::new([3, 2, 6, 6], Some([8, 8])).on_target([2, 1, 9, 8], [1, 3, 6, 8]);
    let plan = grid.texels(&[label]);
    assert_eq!(plan, 6);
    let mut frame = Frame::with_texels(1, plan).unwrap();
    frame.view([7, 11], grid, &[label]);
    assert_eq!(frame.texels, [2, 4, 6, 3, 4, 5]);
    assert_eq!(frame.batches[0].clip, [2, 5, 5, 8]);
}

#[test]
fn only_consecutive_visible_compatible_quads_merge() {
    let a = Quad {
        image: Image::Sprite(1, [1, 1, 1, 1]),
        dst: [-2, 0, 10, 10],
        rgba: u32::MAX,
        clip: [0, 0, 8, 8],
    };
    let b = Quad {
        image: Image::Sprite(2, [1, 1, 1, 1]),
        ..a
    };
    let draws = [
        Quad {
            image: Image::Sprite(1, [u32::MAX, 0, 1, 1]),
            ..a
        },
        Quad {
            image: Image::Sprite(0, [1, 1, 1, 1]),
            ..a
        },
        Quad {
            image: Image::Glyph(7, 48),
            ..a
        },
        Quad {
            clip: [0, 2, 8, 2],
            ..a
        },
        a,
        Quad { rgba: 128, ..a },
        b,
        a,
        Quad {
            clip: [1, 1, 2, 2],
            ..a
        },
    ];
    let mut frame = Frame::new(draws.len());
    frame.view([16, 8], Canvas::new([8, 0, 8, 8], None), &draws);
    assert_eq!(
        (
            frame.invalid_region,
            frame.missing_sprite,
            frame.missing_font
        ),
        (1, 1, 1)
    );
    let runs: Vec<_> = frame.batches.iter().map(|b| (b.texture, b.end)).collect();
    assert_eq!(runs, [(0, 2), (1, 3), (0, 4), (0, 5)]);
    assert_eq!(frame.batches[0].clip, [8, 0, 16, 8]);
    assert_eq!(frame.batches[3].clip, [9, 1, 10, 2]);
}

#[test]
fn pixel_centers_belong_to_the_next_clip_and_texel() {
    let c = Canvas::new([320, 0, 320, 256], Some([448, 103]));
    assert_eq!(c.bounds([0, 13, 448, 13]), [320, 100, 640, 100]);
    assert_eq!(c.pointer([322.5, 100.5]), Some([3.5, 13.]));
    let mut frame = Frame::new(1);
    frame.view(
        [640, 256],
        Canvas::new([320, 0, 320, 256], None),
        &[Quad {
            image: Image::Sprite(1, [0, 0, 4, 3]),
            dst: [-999_999_900, -666_666_600, 2_000_000_001, 2_000_000_001],
            rgba: u32::MAX,
            clip: [0, 0, 320, 256],
        }],
    );
    // The middle column boundary lands exactly at x=420.5. Offscreen
    // boundaries clamp to the view, not to the visible part of the sprite.
    assert_eq!(frame.instances[0].columns, [320, 420, 640]);
    assert_eq!(frame.instances[0].rows, [67, 256, u32::MAX, u32::MAX]);
}

#[test]
fn fractional_pointer_excludes_adjacent_views() {
    let mut leaks = Vec::new();
    for (w, h, logical) in [
        (320, 256, 424),
        (384, 320, 450),
        (240, 135, 357),
        (640, 480, 848),
    ] {
        let c = Canvas::new([w, 10, w, h], Some([logical, 100]));
        let right = f64::from(2 * w);
        let mid = 10. + f64::from(h) / 2.;
        assert_eq!(c.pointer([f64::from(w), mid]), Some([0., 50.]));
        assert!(c.pointer([right - 0.5, mid]).is_some());
        assert!(c.pointer([right.next_down(), mid]).unwrap()[0] < f64::from(logical));
        assert!(c.pointer([right - 0.5, 10.]).is_none());
        let rotated = Canvas::new([10, w, h, w], Some([100, logical]));
        assert!(rotated.pointer([mid, right - 0.5]).is_some());
        assert_eq!(rotated.pointer([mid, right]), None);
        if let Some(hit) = c.pointer([right, mid]) {
            leaks.push((logical, hit));
        }
    }
    assert!(leaks.is_empty(), "adjacent view hits: {leaks:?}");
}

#[test]
fn fitting_a_canvas_uses_the_same_fractional_edges_for_drawing_and_input() {
    let view = [100, 0, 900, 500];
    let logical = Some([320, 200]);
    let integer = Canvas::new(view, logical);
    let fit = Canvas::scaled(view, logical, Scale::Fit);
    assert_eq!(integer.bounds([0, 0, 320, 200]), [230, 50, 870, 450]);
    assert_eq!(fit.bounds([0, 0, 320, 200]), [150, 0, 950, 500]);
    assert_eq!(fit.pointer([150., 0.]), Some([0., 0.]));
    assert_eq!(fit.pointer([550., 250.]), Some([160., 100.]));
    assert_eq!(fit.pointer([950., 250.]), None);
    assert_eq!(fit.pointer([149.5, 250.]), None);
    assert_eq!(
        Canvas::scaled(view, None, Scale::Fit).pointer([999., 5.]),
        Some([899., 5.])
    );
}

#[test]
fn pointer_uses_the_same_half_open_view_and_bars() {
    let grid = Some([320, 180]);
    let c = Canvas::new([640, 10, 640, 480], grid);
    assert_eq!(c.bounds([0, 0, 320, 180]), [640, 70, 1280, 430]);
    assert_eq!(c.pointer([640., 70.]), Some([0., 0.]));
    assert_eq!(c.pointer([1279., 429.]), Some([319.5, 179.5]));
    for p in [
        [639., 100.],
        [640., 69.],
        [640., 430.],
        [1280., 70.],
        [f64::NAN, 70.],
    ] {
        assert_eq!(c.pointer(p), None);
    }
    let c = Canvas::new([0, 0, 240, 135], grid);
    assert_eq!(c.pointer([120., 67.5]), Some([160., 90.]));
    assert_eq!(c.bounds([2, 2, 6, 6]), [1, 1, 4, 4]);
    let c = Canvas::new([0, 0, 800, 480], grid);
    assert_eq!(c.pointer([80., 60.]), Some([0., 0.]));
    assert_eq!(c.pointer([79., 60.]), None);
    let c = Canvas::new([2, 3, 9, 7], None);
    assert_eq!(c.pointer([10.5, 9.5]), Some([8.5, 6.5]));
}

#[test]
fn programmable_work_uses_authored_geometry_across_views_and_backing_sizes() {
    let q = Quad {
        dst: [-8, -12, 48, 48],
        image: Image::Sprite(1, [1, 1, 1, 1]),
        clip: [16, 10, 304, 170],
        rgba: u32::MAX,
    };
    let clipped = Quad {
        clip: [40, 0, 80, 180],
        ..q
    };
    let outside = Quad {
        dst: [2000, 0, 100, 100],
        clip: [0, 0, 4000, 4000],
        ..q
    };
    for scale in [Scale::Integer, Scale::Fit] {
        for view in [
            [0, 0, 1280, 720],
            [0, 0, 1920, 1080],
            [0, 0, 3840, 2160],
            [622, 0, 633, 359],
        ] {
            for target in [view, [0, 0, 73, 40]] {
                let logical = Canvas::scaled(view, Some([320, 180]), scale).on_target(view, target);
                assert_eq!(
                    logical.hook_coverage(&[q, q, clipped, outside], 320 * 180),
                    2 * 24 * 26
                );
                let pixels = Canvas::scaled(view, None, scale).on_target(view, target);
                let [_, _, w, h] = view.map(u64::from);
                let units = w * h;
                assert_eq!(
                    pixels.hook_coverage(&[q, q, clipped, outside], units),
                    2 * 24 * 26 + (100 * 100 * w).div_ceil(w.max(2100))
                );
            }
        }
    }
}

#[test]
fn native_pixel_work_scales_with_the_view_and_never_grows_on_reveal() {
    let rect = |s| Quad {
        image: Image::Sprite(1, [1, 1, 1, 1]),
        dst: [12 * s, 0, 8 * s, 20 * s],
        rgba: u32::MAX,
        clip: [0, 0, 100 * s, 100 * s],
    };
    for s in [1, 4, 6, 12] {
        // Exact visible fractions grow from zero to 1/5 to 2/5 when
        // the viewport reveals this rectangle. Admission must not grow.
        for size in [10, 15, 20] {
            let n = (s * size) as u32;
            assert_eq!(
                Canvas::new([0, 0, n, n], None).hook_coverage(&[rect(s)], 100),
                40
            );
        }
        let size = [320 * s as u32, 180 * s as u32];
        let view = Canvas::new([0, 0, size[0], size[1]], None);
        assert_eq!(view.hook_coverage(&[rect(s)], 320 * 180), 8 * 20);
    }
}
