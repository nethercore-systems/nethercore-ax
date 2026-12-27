//! Validate borrowed records once; sample one selected clip directly from
//! the admitted slices into the frame's palette, without a second rig allocation.
use super::{
    model::{self, Trs},
    scene, valid_id,
};
use glam::{DQuat, DVec4, Mat4, Quat};
use serde::Deserialize;
use sha2::{Digest, Sha256};

type Result<T> = std::result::Result<T, &'static str>;
const ROOT: u32 = u32::MAX;
// The upper bit cannot occur in a joint count within the resident budget.
const LABELED: u32 = 1 << 31;
const STEP: u8 = 1;
const LINEAR: u8 = 2;
const CUBIC: u8 = 3;
const ROTATION: u8 = 1;
// The development draw command carries a byte index, scoped to its mesh.
pub(super) const CLIP_SLOTS: usize = u8::MAX as usize + 1;
// Fixed-size borrowed validation state: joint TRS, track and affine checks.
pub(super) const SCRATCH: usize = size_of::<Track>()
    + scene::BASIS_SCRATCH
    + size_of::<[DVec4; 4]>()
    + size_of::<[f32; 16 + 12 + 4]>()
    + size_of::<[u32; 4]>()
    + size_of::<[f32; CLIP_SLOTS]>();

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Source {
    pub clip: String,
    #[serde(skip)]
    pub names: Option<Vec<String>>,
    pub influences: Vec<Influences>,
    pub joints: Vec<Joint>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Joint {
    #[serde(default)]
    pub name: String,
    pub parent: Option<u32>,
    pub translation: [f32; 3],
    pub rotation: [f32; 4],
    pub scale: [f32; 3],
    pub inverse_bind: [f32; 16],
    pub channels: Vec<Channel>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Channel {
    #[serde(skip)]
    pub clip: usize,
    pub path: String,
    pub interpolation: String,
    pub times: Vec<f32>,
    pub values: Vec<Vec<f32>>,
}

// Wire tag and output vectors per key.
pub(super) fn interpolation(name: &str) -> Result<(u8, usize)> {
    match name {
        "STEP" => Ok((STEP, 1)),
        "LINEAR" => Ok((LINEAR, 1)),
        "CUBICSPLINE" => Ok((CUBIC, 3)),
        _ => Err("unsupported interpolation; use STEP, LINEAR or CUBICSPLINE"),
    }
}

/// One ordinary skin or the vertex weights of a primitive on a shared rig.
#[derive(Deserialize)]
#[serde(from = "Source")]
pub(super) enum Binding {
    Inline(Source),
    Shared(Vec<Influences>),
}

impl From<Source> for Binding {
    fn from(source: Source) -> Self {
        Self::Inline(source)
    }
}

impl Binding {
    pub fn duplicate_vertex(&mut self, i: usize) {
        let rows = match self {
            Self::Inline(s) => &mut s.influences,
            Self::Shared(influences) => influences,
        };
        rows.push(rows[i]);
    }

    pub fn influences(&self) -> &[Influences] {
        match self {
            Self::Inline(s) => &s.influences,
            Self::Shared(influences) => influences,
        }
    }
}

// Four fixed lanes match the ROM and avoid allocating a list for every vertex.
#[derive(Clone, Copy, Default, Deserialize)]
#[serde(try_from = "Vec<(u32, f32)>")]
pub(super) struct Influences {
    indices: [u32; 4],
    weights: [f32; 4],
}

impl TryFrom<Vec<(u32, f32)>> for Influences {
    type Error = &'static str;

    fn try_from(pairs: Vec<(u32, f32)>) -> Result<Self> {
        // mesh.json lists only active influences. glTF pads each set to four.
        if !(1..=4).contains(&pairs.len()) {
            return Err("expected one to four influences per vertex");
        }
        let mut row = Self::default();
        for (i, weight) in pairs {
            row.push(i, weight)?;
        }
        row.validate()?;
        Ok(row)
    }
}

impl Influences {
    pub fn push(&mut self, joint: u32, weight: f32) -> Result<()> {
        if weight <= 0. {
            return Err("supply positive weights; omit unused influences");
        }
        let i = self
            .weights
            .iter()
            .position(|&w| w == 0.)
            .ok_or("more than four nonzero skin influences; reduce weights at source")?;
        self.indices[i] = joint;
        self.weights[i] = weight;
        Ok(())
    }

    pub fn validate(self) -> Result<()> {
        let Self { indices, weights } = self;
        for (i, &weight) in weights.iter().enumerate() {
            let index = indices[i];
            if !(0.0..=1.0).contains(&weight)
                || weight > 0. && (indices[..i].contains(&index) || i > 0 && weights[i - 1] == 0.)
            {
                return Err("invalid weight or duplicate influence");
            }
        }
        if (weights.into_iter().map(f64::from).sum::<f64>() - 1.).abs() > 1e-6 {
            return Err("skin weights must sum to one");
        }
        Ok(())
    }

    pub fn write(self, out: &mut Vec<u8>) {
        out.extend(self.indices.into_iter().flat_map(u32::to_le_bytes));
        out.extend(self.weights.into_iter().flat_map(f32::to_le_bytes));
    }
}

impl Source {
    pub fn encode(self, out: &mut Vec<u8>, store_count: bool) -> Result<()> {
        let clips = self.names.as_ref().map_or(1, Vec::len);
        if let Some(names) = &self.names {
            if store_count {
                out.push(u8::try_from(clips - 1).map_err(|_| "invalid clip count")?);
            }
            let mut durations = vec![0f32; clips];
            for channel in self.joints.iter().flat_map(|j| &j.channels) {
                if let Some(&t) = channel.times.last() {
                    durations[channel.clip] = durations[channel.clip].max(t);
                }
            }
            for (i, name) in names.iter().enumerate() {
                let len = u16::try_from(name.len()).map_err(|_| "clip name too long")?;
                out.extend(len.to_le_bytes());
                out.extend(name.as_bytes());
                out.extend(durations[i].to_le_bytes());
            }
        } else {
            if !valid_id(&self.clip) {
                return Err("invalid clip ID");
            }
            out.push(self.clip.len() as u8);
            out.extend(self.clip.as_bytes());
        }
        let count = u32::try_from(self.joints.len())
            .ok()
            .filter(|&n| n < LABELED)
            .ok_or("invalid joint count")?;
        if self.joints.iter().any(|j| !j.name.is_empty()) {
            out.extend((count | LABELED).to_le_bytes());
            let start = out.len();
            out.extend([0; 4]);
            for j in &self.joints {
                out.extend(model::word(j.name.len())?);
                out.extend(j.name.as_bytes());
            }
            let len = model::word(out.len() - start - 4)?;
            out[start..start + 4].copy_from_slice(&len);
        } else {
            out.extend(count.to_le_bytes());
        }
        for joint in &self.joints {
            out.extend(joint.inverse_bind.into_iter().flat_map(f32::to_le_bytes));
        }
        for j in self.joints {
            if j.parent == Some(ROOT) {
                return Err("invalid parent index");
            }
            out.extend(j.parent.unwrap_or(ROOT).to_le_bytes());
            out.extend(
                j.translation
                    .into_iter()
                    .chain(j.rotation)
                    .chain(j.scale)
                    .flat_map(f32::to_le_bytes),
            );
            // Import appends tracks in animation order, including sparse joints.
            let start = out.len();
            out.resize(start + clips, 0);
            for c in j.channels {
                let n = &mut out[start + c.clip];
                *n = n.checked_add(1).ok_or("too many joint channels")?;
                c.encode(out)?;
            }
        }
        Ok(())
    }
}

impl Channel {
    pub(super) fn encode(self, out: &mut Vec<u8>) -> Result<()> {
        let path = match self.path.as_str() {
            "translation" => 0,
            "rotation" => ROTATION,
            "scale" => 2,
            "weights" => return Err("unsupported morph-weight channel"),
            _ => {
                return Err("unsupported skeletal channel; use translation, rotation or scale");
            }
        };
        let (mode, factor) = interpolation(&self.interpolation)?;
        if self.values.len() != self.times.len().saturating_mul(factor)
            || self.values.iter().any(|v| v.len() != width(path))
        {
            return Err(
                "channel value count or width mismatch; cubic requires in/value/out per key",
            );
        }
        out.extend([path, mode]);
        out.extend(
            u32::try_from(self.times.len())
                .map_err(|_| "key count exceeds u32")?
                .to_le_bytes(),
        );
        out.extend(
            self.times
                .into_iter()
                .chain(self.values.into_iter().flatten())
                .flat_map(f32::to_le_bytes),
        );
        Ok(())
    }
}

fn take<'a>(data: &mut &'a [u8], n: usize) -> Result<&'a [u8]> {
    let (part, rest) = data.split_at_checked(n).ok_or("truncated skin record")?;
    *data = rest;
    Ok(part)
}
fn word(b: &[u8]) -> u32 {
    u32::from_le_bytes(b[..4].try_into().unwrap())
}

fn placement(row: &[u8]) -> (usize, Option<usize>) {
    (
        word(row) as usize,
        (word(&row[4..]) as usize).checked_sub(1),
    )
}

pub(super) fn placements(
    bytes: &[u8],
) -> impl ExactSizeIterator<Item = (usize, Option<usize>)> + '_ {
    bytes.chunks_exact(8).map(placement)
}
pub(super) fn floats<const N: usize>(b: &[u8]) -> [f32; N] {
    std::array::from_fn(|i| f32::from_bits(word(&b[i * 4..])))
}

// Both installed skin layouts end in the same four joint and weight lanes.
pub(super) fn influences(vertex: &[u8]) -> ([u32; 4], [f32; 4]) {
    let row = &vertex[vertex.len() - 32..];
    (
        std::array::from_fn(|i| word(&row[i * 4..])),
        floats(&row[16..]),
    )
}
fn width(path: u8) -> usize {
    if path == ROTATION { 4 } else { 3 }
}
fn vector(b: &[u8], path: u8) -> DVec4 {
    if path == ROTATION {
        DVec4::from_array(floats(b).map(f64::from))
    } else {
        let [x, y, z] = floats(b);
        DVec4::new(x.into(), y.into(), z.into(), 0.)
    }
}
fn valid_value(v: DVec4, path: u8) -> Result<()> {
    if !v.is_finite() || path == ROTATION && (v.length() - 1.).abs() > 1e-6 {
        return Err("expected finite TRS and unit XYZW rotation");
    }
    Ok(())
}

pub(super) struct Track<'a> {
    pub(super) path: u8,
    mode: u8,
    times: &'a [u8],
    values: &'a [u8],
}
impl<'a> Track<'a> {
    pub(super) fn read(data: &mut &'a [u8]) -> Result<Self> {
        let h = take(data, 6)?;
        let (path, mode, n) = (h[0], h[1], word(&h[2..]) as usize);
        if path > 2 || !matches!(mode, STEP | LINEAR | CUBIC) {
            return Err("unsupported channel or interpolation");
        }
        let stride = 4 * width(path) * if mode == CUBIC { 3 } else { 1 };
        if n == 0 || n > data.len() / (4 + stride) || mode == CUBIC && n < 2 {
            return Err("invalid key count or channel length");
        }
        Ok(Self {
            path,
            mode,
            times: take(data, n * 4)?,
            values: take(data, n * stride)?,
        })
    }
    fn value(&self, i: usize) -> DVec4 {
        vector(&self.values[i * 4 * width(self.path)..], self.path)
    }
    fn time(&self, i: usize) -> f64 {
        f32::from_bits(word(&self.times[i * 4..])).into()
    }
    pub(super) fn validate(&self) -> Result<()> {
        let mut prev = -1.;
        for i in 0..self.times.len() / 4 {
            let t = self.time(i);
            if !t.is_finite() || t < 0. || t <= prev {
                return Err("expected increasing finite nonnegative key times");
            }
            prev = t;
            if self.mode == CUBIC {
                if !self.value(i * 3).is_finite() || !self.value(i * 3 + 2).is_finite() {
                    return Err("non-finite spline tangent");
                }
                valid_value(self.value(i * 3 + 1), self.path)?;
            } else {
                valid_value(self.value(i), self.path)?;
            }
        }
        Ok(())
    }
    pub(super) fn duration(&self) -> f32 {
        self.time(self.times.len() / 4 - 1) as f32
    }

    pub(super) fn sample(&self, t: f64) -> DVec4 {
        let n = self.times.len() / 4;
        let mut lo = 0;
        let mut hi = n;
        while lo < hi {
            let mid = (lo + hi) / 2;
            if self.time(mid) <= t {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        let i = lo.saturating_sub(1);
        let key = |k| self.value(if self.mode == CUBIC { 3 * k + 1 } else { k });
        let a = key(i);
        if lo == 0 || lo == n || self.mode == STEP || t == self.time(i) {
            return a;
        }
        let b = key(lo);
        let dt = self.time(lo) - self.time(i);
        let u = (t - self.time(i)) / dt;
        if self.mode == CUBIC {
            // glTF tangents are derivatives per second. Do not flip cubic quaternion signs.
            let s = 1. - u;
            a * (s * s * (1. + 2. * u))
                + b * (u * u * (1. + 2. * s))
                + (self.value(3 * i + 2) * s - self.value(3 * lo) * u) * (dt * u * s)
        } else if self.path == ROTATION {
            let q = |v: DVec4| DQuat::from_array(v.to_array()).normalize();
            DVec4::from_array(q(a).slerp(q(b), u).to_array())
        } else {
            a.lerp(b, u)
        }
    }
}

pub(super) fn binding(hash: Sha256) -> String {
    let key = u128::from_be_bytes(hash.finalize()[..16].try_into().unwrap());
    format!("@{key:032x}")
}

#[derive(Clone, Copy)]
pub struct Skin<'a> {
    pub clip: &'a str,
    pub(crate) links: &'a [u8],
    pub(crate) names: &'a [u8],
    labels: &'a [u8],
    clips: usize,
    binds: &'a [u8],
    pub(crate) joints: &'a [u8],
    pub(crate) tracks: Option<&'a super::Tracks>,
}

impl<'a> Skin<'a> {
    fn metadata(data: &mut &'a [u8]) -> Result<(&'a str, f32)> {
        let len = u16::from_le_bytes(take(data, 2)?.try_into().unwrap());
        let name = std::str::from_utf8(take(data, len.into())?)
            .ok()
            .filter(|s| !s.trim().is_empty())
            .ok_or("expected nonblank UTF-8 clip name")?;
        Ok((name, floats::<1>(take(data, 4)?)[0]))
    }

    pub(super) fn layout(mut data: &'a [u8], version: u8) -> Result<Self> {
        if version == 2 {
            let len = take(&mut data, 1)?[0] as usize;
            let id = std::str::from_utf8(take(&mut data, len)?)
                .ok()
                .filter(|s| valid_id(s))
                .ok_or("invalid clip ID")?;
            return Self::read(data, Some(id), 1);
        }
        let clips = if version >= 8 {
            usize::from(take(&mut data, 1)?[0]) + 1
        } else {
            2
        };
        Self::read(data, None, clips)
    }

    pub(super) fn read(mut data: &'a [u8], legacy: Option<&'a str>, clips: usize) -> Result<Self> {
        if clips > CLIP_SLOTS {
            return Err("invalid skin clip count");
        }
        let clip = legacy.unwrap_or(if clips == 0 { "" } else { "clip-0" });
        let start = data;
        if legacy.is_none() {
            for _ in 0..clips {
                Self::metadata(&mut data)?;
            }
        }
        let names = &start[..start.len() - data.len()];
        let tag = word(take(&mut data, 4)?);
        let count = (tag & !LABELED) as usize;
        if count == 0 || count > data.len() / (64 + 44 + clips) {
            return Err("invalid joint count");
        }
        let labels = if tag & LABELED == 0 {
            &[][..]
        } else {
            let bytes = model::block(&mut data)?;
            if count > bytes.len() / 4 {
                return Err("missing joint names");
            }
            bytes
        };
        Ok(Self {
            clip,
            links: &[],
            names,
            labels,
            clips,
            binds: take(&mut data, 64 * count)?,
            joints: data,
            tracks: None,
        })
    }

    pub fn joint_count(self) -> usize {
        self.binds.len() / 64
    }

    /// Ordered (primitive, optional rigid joint) pairs. An empty table means
    /// one weighted draw per primitive, in directory order.
    pub fn placements(self) -> impl ExactSizeIterator<Item = (usize, Option<usize>)> + 'a {
        placements(self.links)
    }

    /// Index the packed records before decoding so a draw never reads earlier links.
    pub fn placement(self, index: usize) -> Option<(usize, Option<usize>)> {
        self.links.chunks_exact(8).nth(index).map(placement)
    }

    pub(super) fn validate_placements(self, parts: usize) -> Result<()> {
        if self.links.is_empty() {
            return Ok(());
        }
        let mut seen = 0;
        for (part, joint) in self.placements() {
            if part > seen || part >= parts {
                return Err("invalid rig placement order");
            }
            seen += usize::from(part == seen);
            if let Some(j) = joint
                && (j >= self.joint_count()
                    || floats::<16>(&self.binds[j * 64..]) != Mat4::IDENTITY.to_cols_array())
            {
                return Err("invalid attachment joint");
            }
        }
        if seen != parts {
            return Err("missing rig placement");
        }
        Ok(())
    }

    pub(super) fn check_geometry(self, weighted: impl Fn(usize) -> bool) -> Result<()> {
        for (part, joint) in self.placements() {
            if weighted(part) != joint.is_none() {
                return Err("rig placement does not match vertex layout");
            }
        }
        Ok(())
    }

    pub(super) fn validate_vertices(self, vertices: impl Iterator<Item = &'a [u8]>) -> Result<()> {
        for vertex in vertices {
            let (indices, weights) = influences(vertex);
            if indices
                .iter()
                .any(|&index| index as usize >= self.joint_count())
            {
                return Err("skin joint index out of range");
            }
            Influences { indices, weights }.validate()?;
        }
        Ok(())
    }

    pub(super) fn validate(self) -> Result<()> {
        for bind in self.binds.chunks_exact(64) {
            let m: [f32; 16] = floats(bind);
            let affine = std::array::from_fn(|i| m[i + i / 3]);
            if [m[3], m[7], m[11], m[15]] != [0., 0., 0., 1.] || !scene::valid_world(&affine) {
                return Err("expected finite nonsingular affine inverse bind");
            }
        }
        let mut rows = JointRows::new(self.joints, self.clips, None, None);
        let mut names = self.labels;
        let mut durations = [-1f32; CLIP_SLOTS];
        for i in 0..self.joint_count() {
            if !self.labels.is_empty() {
                model::name(&mut names)?;
            }
            rows.read(i, Some(&mut durations))?;
        }
        if !names.is_empty() || !rows.data.is_empty() || durations[..self.clips].contains(&-1.) {
            return Err("empty clip or trailing skin bytes");
        }
        if self
            .named()
            .is_some_and(|names| names.enumerate().any(|(i, (_, t))| durations[i] != t))
        {
            return Err("clip duration must match its final key");
        }
        Ok(())
    }

    pub fn clip_count(self) -> usize {
        self.clips
    }

    pub fn clip_ids(self) -> impl Iterator<Item = String> + 'a {
        (0..self.clips).map(move |i| {
            if i == 0 {
                self.clip.to_owned()
            } else {
                format!("clip-{i}")
            }
        })
    }

    /// Inverse of the generated positional IDs. Legacy explicit IDs are
    /// compared literally by the draw wrapper, even when spelled "clip-N".
    pub(crate) fn position(id: &[u8]) -> Option<u8> {
        let digits = id.strip_prefix(b"clip-")?;
        if digits.len() > 3 || !matches!(digits, [b'0'] | [b'1'..=b'9', ..]) {
            return None;
        }
        std::str::from_utf8(digits).ok()?.parse().ok()
    }

    pub fn named(self) -> Option<impl Iterator<Item = (&'a str, f32)>> {
        let mut data = self.names;
        (self.clips == 0 || !data.is_empty()).then(|| {
            (0..self.clips)
                .map(move |_| Self::metadata(&mut data).expect("validated clip directory"))
        })
    }

    /// Bind a motion to its authored channels, independent of animation order and label.
    /// Legacy single-clip records already carry an explicit ID.
    pub fn bindings(self) -> impl Iterator<Item = String> {
        let mut hashes = vec![Sha256::new(); if self.names.is_empty() { 0 } else { self.clips }];
        let mut data = self.joints;
        if !hashes.is_empty() {
            for joint in 0..self.joint_count() {
                let row = take(&mut data, 44 + self.clips).expect("validated joint");
                for (&count, hash) in row[44..].iter().zip(&mut hashes) {
                    if count == 0 {
                        continue;
                    }
                    // A validated joint has at most one track per path. Sort the
                    // borrowed records by TRS without copying any keys or samples.
                    let mut paths = [&[][..]; 3];
                    for _ in 0..count {
                        let start = data;
                        let track = Track::read(&mut data).expect("validated channel");
                        paths[track.path as usize] = &start[..start.len() - data.len()];
                    }
                    hash.update((joint as u32).to_le_bytes());
                    hash.update([count]);
                    for channel in paths {
                        hash.update(channel);
                    }
                }
            }
        }
        hashes.into_iter().map(binding)
    }

    pub(crate) fn motions(self) -> model::Bindings<'a> {
        let mut labels =
            model::Bindings::labels(self.named().into_iter().flatten().map(|(n, _)| n));
        // Source-order IDs win over display names with the same spelling.
        labels.retain(|n, _| Self::position(n.as_bytes()).is_none());
        let keys = if self.clips != 0 && self.names.is_empty() {
            vec![self.clip.to_owned()]
        } else {
            self.bindings().collect()
        };
        model::Bindings::new(keys, labels)
    }

    pub(crate) fn nodes(self) -> impl ExactSizeIterator<Item = (&'a str, Option<usize>, Trs)> {
        let mut names = self.labels;
        let mut rows = self.rows(None);
        (0..self.joint_count()).map(move |i| {
            let name = if self.labels.is_empty() {
                ""
            } else {
                model::name(&mut names).expect("validated joint label")
            };
            let (parent, local) = rows.read(i, None).expect("validated rest pose");
            (name, parent, local)
        })
    }

    pub(super) fn visit_tracks(self, joints: &mut [u32], mut channel: impl FnMut(usize, u32, u32)) {
        let mut data = self.joints;
        for (i, offset) in joints.iter_mut().enumerate() {
            *offset = (self.joints.len() - data.len()) as u32;
            let row = take(&mut data, 44 + self.clips).expect("validated joint");
            for (slot, &count) in row[44..].iter().enumerate() {
                for _ in 0..count {
                    channel(slot, i as u32, (self.joints.len() - data.len()) as u32);
                    Track::read(&mut data).expect("validated channel");
                }
            }
        }
    }

    fn rows(self, clock: Option<(usize, f32)>) -> JointRows<'a> {
        JointRows::new(self.joints, self.clips, self.tracks, clock)
    }

    /// Model-space palette for a single instance. None selects the unanimated TRS.
    pub fn sample(self, seconds: Option<f32>, palette: &mut [[f32; 16]]) -> Result<()> {
        self.sample_clip(0, seconds, palette)
    }

    pub fn sample_clip(
        self,
        index: usize,
        seconds: Option<f32>,
        palette: &mut [[f32; 16]],
    ) -> Result<()> {
        if index >= self.clips && !(self.clips == 0 && index == 0 && seconds.is_none()) {
            return Err("invalid clip index");
        }
        if seconds.is_some_and(|t| !t.is_finite()) || palette.len() != self.joint_count() {
            return Err("invalid pose time or palette size");
        }
        let mut rows = self.rows(seconds.map(|t| (index, t)));
        for i in 0..palette.len() {
            let (parent, local) = rows.read(i, None)?;
            palette[i] = compose(parent.map(|p| palette[p]), local)?;
        }
        self.apply_binds(palette)
    }

    /// Apply inverse binds only after attachments and descendants have consumed
    /// the unmodified model transforms.
    pub fn apply_binds(self, palette: &mut [[f32; 16]]) -> Result<()> {
        if palette.len() != self.joint_count() {
            return Err("invalid palette size");
        }
        for (model, bind) in palette.iter_mut().zip(self.binds.chunks_exact(64)) {
            let matrix = Mat4::from_cols_array(model) * Mat4::from_cols_array(&floats(bind));
            if !matrix.is_finite() {
                return Err("skin matrix overflow");
            }
            *model = matrix.to_cols_array();
        }
        Ok(())
    }
}

pub(crate) fn compose(parent: Option<[f32; 16]>, local: Trs) -> Result<[f32; 16]> {
    let local = Mat4::from_scale_rotation_translation(
        local.scale.into(),
        Quat::from_array(local.rotation),
        local.translation.into(),
    );
    let model = parent.map_or(local, |p| Mat4::from_cols_array(&p) * local);
    if !model.is_finite() {
        return Err("joint transform overflow");
    }
    Ok(model.to_cols_array())
}

// One forward cursor over immutable parent-first joints. Admission, ordinary
// rendering and opt-in Luau poses read exactly the same sparse channels.
pub(crate) struct JointRows<'a> {
    data: &'a [u8],
    clips: usize,
    clock: Option<(usize, f32)>,
    offsets: &'a [u32],
    active: &'a [super::reader::MotionChannel],
}

impl<'a> JointRows<'a> {
    pub(crate) fn new(
        data: &'a [u8],
        clips: usize,
        tracks: Option<&'a super::Tracks>,
        clock: Option<(usize, f32)>,
    ) -> Self {
        Self {
            data,
            clips,
            clock,
            offsets: tracks.map_or(&[], |index| &index.joints),
            active: tracks
                .zip(clock)
                .map_or(&[], |(index, (clip, _))| index.clip(clip)),
        }
    }

    pub(crate) fn channels(&self) -> usize {
        self.active.len()
    }

    pub(crate) fn read(
        &mut self,
        i: usize,
        mut validate: Option<&mut [f32]>,
    ) -> Result<(Option<usize>, Trs)> {
        let j = if self.offsets.is_empty() {
            take(&mut self.data, 44 + self.clips)?
        } else {
            &self.data[self.offsets[i] as usize..]
        };
        let parent = word(j);
        if (i == 0 && parent != ROOT) || (i != 0 && parent as usize >= i) {
            return Err("expected one root and parent before child");
        }
        let mut trs = [vector(&j[4..], 0), vector(&j[16..], 1), vector(&j[32..], 2)];
        if self.offsets.is_empty() {
            // Admission and direct inspection of an uninstalled mesh.
            for (k, &count) in j[44..].iter().enumerate() {
                let mut seen = [false; 3];
                for _ in 0..count {
                    let track = Track::read(&mut self.data)?;
                    let path = track.path as usize;
                    if seen[path] {
                        return Err("duplicate joint channel");
                    }
                    seen[path] = true;
                    if let Some(durations) = validate.as_deref_mut() {
                        track.validate()?;
                        durations[k] = durations[k].max(track.duration());
                    }
                    if let Some((_, t)) = self.clock.filter(|&(clip, _)| clip == k) {
                        trs[path] = track.sample(t.into());
                    }
                }
            }
        } else if let Some((_, t)) = self.clock {
            while let Some((channel, rest)) = self.active.split_first() {
                if channel.target as usize != i {
                    break;
                }
                let track = Track::read(&mut &self.data[channel.offset as usize..])?;
                trs[track.path as usize] = track.sample(t.into());
                self.active = rest;
            }
        }
        if validate.is_some() {
            for (path, v) in trs.into_iter().enumerate() {
                valid_value(v, path as u8)?;
            }
        }
        let [t, r, s] = trs;
        let rotation = r.try_normalize().ok_or("invalid sampled rotation")?;
        // A finite cubic tangent can overshoot the binary32 range. A local
        // sample may go directly to Game without ever composing a matrix.
        let translation = t.truncate().as_vec3();
        let scale = s.truncate().as_vec3();
        if !translation.is_finite() || !scale.is_finite() {
            return Err("joint transform overflow");
        }
        Ok((
            (parent != ROOT).then_some(parent as usize),
            Trs {
                translation: translation.to_array(),
                rotation: rotation.as_vec4().to_array(),
                scale: scale.to_array(),
            },
        ))
    }
}
