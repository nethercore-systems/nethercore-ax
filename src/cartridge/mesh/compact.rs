//! Canonical mesh-v12 bodies. Mesh-v13 can share a frame across parts.
//! Installed meshes use the ordinary float layouts.
pub(in crate::cartridge) mod group;
use super::super::codec;
use super::{HEADER, SKIN_SURFACE, SKINNED, SMOOTH, STATIC, SURFACE, StaticMesh, point, valid_id};
use glam::DVec3;
use sha2::{Digest, Sha256};
use std::collections::HashMap;

const VERSION: u8 = 12;
const COLOR: u8 = 0x80;
const POSITION: usize = 6;
const NORMAL: usize = 10;
const MATERIAL: usize = 16;
type Result<T> = std::result::Result<T, &'static str>;

#[derive(serde::Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Packing {
    independent: bool,
    pub(super) float: bool,
    partitions: Vec<u32>,
}

fn misses(faces: &[[u32; 3]]) -> usize {
    let mut cache = [u32::MAX; 16];
    let mut count = 0;
    for &index in faces.as_flattened() {
        let pos = cache.iter().position(|&x| x == index).unwrap_or_else(|| {
            count += 1;
            cache.len() - 1
        });
        cache[..=pos].rotate_right(1);
        cache[0] = index;
    }
    count
}

// Only an improvement over first-use order needs another renumbering pass.
fn reorder(faces: &mut Vec<[u32; 3]>, group: impl Fn(usize) -> u32) -> bool {
    // Never rotate corners or cross a partition run.
    let mut trial = faces.clone();
    let mut start = 0;
    for end in 1..=trial.len() {
        if end == trial.len() || group(end) != group(start) {
            trial[start..end].sort_by_key(|f| f[0].min(f[1]).min(f[2]));
            start = end;
        }
    }
    if misses(&trial) >= misses(faces) {
        return false;
    }
    *faces = trial;
    true
}

// Intern exact validated bytes before any rounding. A partition is a weld
// and scheduling boundary, not a new material binding in the renderer.
fn remap(mesh: &StaticMesh<'_>, options: &Packing) -> Result<(u32, Vec<u8>)> {
    let mut faces: Vec<_> = mesh.geometry()[mesh.vertex_bytes..]
        .chunks_exact(12)
        .map(|b| [word(b), word(&b[4..]), word(&b[8..])])
        .collect();
    let groups = &options.partitions;
    if !groups.is_empty() && groups.len() != faces.len() {
        return Err("supply one partition per triangle");
    }
    let group = |i: usize| groups.get(i).copied().unwrap_or(0);
    let vertex = |i: u32| &mesh.vertices()[i as usize * mesh.stride..][..mesh.stride];
    let vertices = mesh.positions().len();
    // Lookup only. The order of corners assigns all indices, regardless of hash seed.
    let mut tuples = HashMap::with_capacity(vertices);
    let mut mapped = vec![u32::MAX; vertices];
    let mut rows = Vec::with_capacity(vertices);
    for (i, face) in faces.iter_mut().enumerate() {
        for index in face {
            let cached = &mut mapped[*index as usize];
            if groups.is_empty() && *cached != u32::MAX {
                *index = *cached;
                continue;
            }
            let row = vertex(*index);
            // At most one row per corner. The index count fits u32, so MAX stays unused.
            let next = rows.len() as u32;
            *cached = *tuples.entry((group(i), row)).or_insert_with(|| {
                rows.push(row);
                next
            });
            *index = *cached;
        }
    }
    // Retain unreferenced extrema, after all first-use vertices.
    let referenced = rows.len();
    let mut count = referenced as u32;
    for (i, index) in mapped.into_iter().enumerate() {
        if index == u32::MAX {
            let row = vertex(i as u32);
            if tuples.insert((0, row), count).is_none() {
                count = count.checked_add(1).ok_or("too many mesh vertices")?;
                rows.push(row);
            }
        }
    }
    drop(tuples);

    let mut result = Vec::with_capacity(rows.len() * mesh.stride + faces.len() * 12);
    let mut emitted = 0;
    if options.independent && reorder(&mut faces, group) {
        let mut fetch = vec![None; referenced];
        for index in faces.as_flattened_mut() {
            let key = *index as usize;
            *index = *fetch[key].get_or_insert_with(|| {
                result.extend_from_slice(rows[key]);
                emitted += 1;
                emitted - 1
            });
        }
    }
    for row in &rows[emitted as usize..] {
        result.extend_from_slice(row);
    }
    result.extend(faces.into_iter().flatten().flat_map(u32::to_le_bytes));
    Ok((count, result))
}

#[cfg(test)]
thread_local! {
    static COMPRESSIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn expanded_len(bytes: usize) -> Result<u32> {
    u32::try_from(bytes).map_err(|_| "mesh expansion exceeds u32")
}

fn compress(
    header: &[u8],
    stride: usize,
    colors: bool,
    body: &[u8],
    tail: &[u8],
    uv: &[Range],
    images: Option<(super::Images<'_>, usize)>,
) -> Result<Vec<u8>> {
    #[cfg(test)]
    COMPRESSIONS.set(COMPRESSIONS.get() + 1);
    let mut bytes = header.to_vec();
    bytes[..4].copy_from_slice(&[
        VERSION,
        0,
        header[0] | if colors { COLOR } else { 0 },
        stride as u8,
    ]);
    let len = expanded_len(body.len() + tail.len())?;
    bytes.extend(len.to_le_bytes());
    for r in uv {
        bytes.extend(r.0.to_le_bytes());
        bytes.extend(r.1.to_le_bytes());
    }
    // Keep image and skin data in the caller's allocation.
    let at = bytes.len();
    codec::frame(&mut bytes, &[body, tail], images.is_some())?;
    // Smaller bodies compete in their final group. A large owner keeps
    // its ordinary independent header and needs no group allocation.
    if len as usize > group::LIMIT
        && let Some((images, rig)) = images
    {
        let mut plan = codec::pixels::Plan::default();
        images.plan_images(tail.len() - rig, &mut plan);
        plan.shrink(&mut bytes, at, body, tail);
    }
    bytes.extend(Sha256::digest(&bytes));
    Ok(bytes)
}

// Fixed attribute widths, independent of animation, texture grids or compression ratio.
// Store the smallest integer type that can represent every referenced palette index.
fn joint_width(mesh: &StaticMesh<'_>) -> usize {
    if !matches!(mesh.stride, SKINNED | SKIN_SURFACE) {
        return 0;
    }
    let largest = mesh
        .vertices()
        .chunks_exact(mesh.stride)
        .flat_map(|row| super::skin::influences(row).0)
        .max()
        .unwrap_or(0);
    match largest {
        0..=255 => 1,
        256..=65535 => 2,
        _ => 4,
    }
}

pub(super) fn prepare(
    mut raw: Vec<u8>,
    options: &Packing,
) -> Result<(Vec<u8>, super::PreparedCost)> {
    super::validate(&raw)?;
    let mesh = StaticMesh::layout(&raw)?;
    let start = HEADER + mesh.id.len();
    let end = start + mesh.geometry().len();
    let (count, geometry) = remap(&mesh, options)?;
    // Replace only the geometry. Keep material images and animation in this allocation.
    raw[4..8].copy_from_slice(&count.to_le_bytes());
    raw.reserve_exact(geometry.len().saturating_sub(end - start));
    raw.splice(start..end, geometry);
    let prepared = StaticMesh::layout(&raw)?;
    let cost = super::PreparedCost {
        upload: prepared.planned_graphics(),
        animation: prepared.inline_bytes,
    };
    expanded_len(raw.len() - start)?;
    Ok((raw, cost))
}

pub(super) fn encode(bytes: &[u8], float: bool, colors: bool) -> Result<Vec<u8>> {
    let mesh = StaticMesh::layout(bytes)?;
    let (header, body) = bytes.split_at(HEADER + mesh.id.len());
    let images = mesh
        .images
        .filter(|images| !images.pixels.is_empty())
        .map(|i| (i, mesh.inline_bytes));
    if float {
        return compress(header, mesh.stride, false, &[], body, &[], images);
    }
    let mut ranges = [Range::default(); 5];
    for (i, r) in ranges[..3].iter_mut().enumerate() {
        *r = Range(mesh.bounds[0][i], mesh.bounds[1][i]);
    }
    let rows = mesh.vertices().chunks_exact(mesh.stride);
    let base = if mesh.has_surface() {
        for (i, r) in ranges[3..].iter_mut().enumerate() {
            let values = rows.clone().map(|v| scalar(&v[24 + i * 4..]));
            *r = Range(
                values.clone().fold(f32::INFINITY, f32::min),
                values.fold(f32::NEG_INFINITY, f32::max),
            );
        }
        MATERIAL + if colors { 8 } else { 0 }
    } else if mesh.has_normals() {
        NORMAL
    } else {
        POSITION
    };
    let joints = joint_width(&mesh);
    let stride = base + if joints == 0 { 0 } else { 4 * joints + 6 };
    let width = index_width(rows.len());
    let mut packed = Vec::with_capacity(rows.len() * stride + mesh.indices().len() * width);
    for row in rows {
        pack_vertex(row, &ranges, colors, joints, &mut packed)?;
    }
    debug_assert_eq!(packed.len(), mesh.positions().len() * stride);
    for index in mesh.indices() {
        packed.extend_from_slice(&index.to_le_bytes()[..width]);
    }
    let uv = if mesh.has_surface() {
        &ranges[3..]
    } else {
        &[]
    };
    compress(
        header,
        stride,
        colors,
        &packed,
        &body[mesh.geometry().len()..],
        uv,
        images,
    )
}

fn word(b: &[u8]) -> u32 {
    u32::from_le_bytes(b[..4].try_into().unwrap())
}

fn scalar(b: &[u8]) -> f32 {
    f32::from_bits(word(b))
}

fn short(b: &[u8]) -> u16 {
    u16::from_le_bytes(b[..2].try_into().unwrap())
}

fn index_width(vertices: usize) -> usize {
    if vertices <= 65536 { 2 } else { 4 }
}

#[test]
fn catalog_checks_current_partitions_without_compressing() {
    use crate::cartridge::export::{
        build,
        document::{Access, Limits, Project},
    };
    use std::fs;

    let root = std::env::temp_dir().join(format!("ax-catalog-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    fs::write(
        root.join("ax.toml"),
        include_str!("../../../examples/pickup/ax.toml"),
    )
    .unwrap();
    let (game, mut mesh) = compact_fixture::fixture(true);
    fs::write(root.join("main.luau"), game).unwrap();
    let path = root.join("mesh.json");
    let good = mesh.to_string();
    fs::write(&path, &good).unwrap();
    let limits = Limits {
        input_bytes: 65536,
        history_bytes: 65536,
    };
    COMPRESSIONS.set(0);
    let project = Project::open(&root, limits).unwrap();
    let (vm, _grant) = project.grant(Access::Read).unwrap();
    let list = || {
        vm.run(|lua| {
            lua.load("local t, e = project.list(); return if t then t.assets.pickup else e.detail")
                .call::<String>(())
        })
        .unwrap()
    };
    assert_eq!(list(), "mesh.json");
    mesh["packing"]["partitions"] = serde_json::json!([0]);
    fs::write(&path, mesh.to_string()).unwrap();
    assert_eq!(list(), "mesh.json changed. Refresh Assets.");
    let error = Project::open(&root, limits).err().unwrap().detail;
    assert_eq!(error, "mesh.json: supply one partition per triangle");
    assert_eq!(build(&root).err().unwrap(), error);
    fs::write(&path, good).unwrap();
    assert_eq!(list(), "mesh.json");
    let catalog = COMPRESSIONS.get();
    build(&root).unwrap();
    fs::remove_dir_all(root).unwrap();
    assert!(COMPRESSIONS.get() > catalog);
    assert_eq!(catalog, 0);
}

#[test]
fn large_surface_frames_keep_pixels_and_links() {
    // A tiled colour map, a borrowed data map and a local normal. Keep the
    // colour even on fully transparent pixels, including across tile seams.
    let mut bank = super::ImageBank::default();
    let (owner, _) =
        super::prepare("owner", super::painted_triangle([1, 2, 3]), 0, &mut bank).unwrap();
    let mut source = super::painted_triangle([4, 2, 5]);
    let images = source.surface.as_mut().unwrap().images.as_mut().unwrap();
    let sizes = [[2048, 2048], [1, 1], [1, 1]];
    images.layer_sizes = sizes.to_vec();
    let pixels: Vec<_> = (0..2048 * 2048u32)
        .map(|i| {
            let tile = (i / 32) % (64 * 192);
            let [r, g, b, a] = tile.wrapping_mul(0x9e37_79b9).to_le_bytes();
            [r, g, b, if tile.is_multiple_of(7) { 0 } else { a }]
        })
        .collect();
    images.layers[0] = pixels.into();
    let (raw, _) = super::prepare("local", source, 1, &mut bank).unwrap();
    let expected = StaticMesh::layout(&raw).unwrap().images.unwrap();
    let first = StaticMesh::layout(&owner).unwrap().images;
    for float in [false, true] {
        let bytes = encode(&raw, float, false).unwrap();
        let record = Record::parse(&bytes[..bytes.len() - super::CHECKSUM]).unwrap();
        let mut data = vec![0; record.resident];
        let body = &mut data[..record.expanded];
        let frame = codec::pixels::Frame::read(record.stream).unwrap();
        frame.decode(body).unwrap();
        let mut ordinary = Vec::new();
        codec::encode(&mut ordinary, &[body]).unwrap();
        let mut bounded = codec::stream(frame.stream).unwrap();
        assert_eq!(
            std::io::copy(&mut bounded, &mut std::io::sink()).unwrap(),
            record.expanded as u64
        );
        println!(
            "float={float} ordinary={} selected={}",
            ordinary.len(),
            record.stream.len()
        );
        assert!(record.stream.len() < ordinary.len());
        let mut broken = frame.stream.to_vec();
        *broken.last_mut().unwrap() ^= 1;
        assert!(codec::decode(&broken, body).is_err());
        broken.pop();
        assert!(codec::decode(&broken, body).is_err());
        record.decode(&mut data).unwrap();
        let read = StaticMesh::layout(&data).unwrap().images.unwrap();
        assert!(read.pixels == expected.pixels);
        assert!(read.sizes().eq(sizes));
        assert_eq!(read.source(1), Some((0, 1)));
        read.check_sources(1, |_| first).unwrap();
    }
}

#[test]
fn compact_mesh_fixed_layout_and_index_width() {
    let json = r#"{"positions":[[0,0,0],[1,0,0],[0,1,0]],"triangles":[[0,1,2]],
        "normals":[[0,0,1],[0,0,1],[0,0,1]],
        "surface":{"uv":[[0,0],[0,0],[0,0]],"tangents":[[1,0,0,1],[1,0,0,1],[1,0,0,1]]}}"#;
    let (raw, _) =
        super::prepare("m", super::json(json).unwrap(), 0, &mut Default::default()).unwrap();
    let mesh = StaticMesh::layout(&raw).unwrap();
    let (header, body) = raw.split_at(HEADER + 1);
    // The wire layout is independent of compression on this tiny triangle.
    let packed = encode(&raw, false, false).unwrap();
    let float = encode(&raw, true, false).unwrap();
    assert_eq!(&packed[..3], &[VERSION, 0, 4]);
    assert_eq!(packed[3], 16);
    assert_eq!(float[3], 64);
    assert_eq!(
        super::encode("m", super::json(json).unwrap(), 0, &mut Default::default())
            .unwrap()
            .0,
        packed
    );

    for (n, width) in [(65536u32, 2), (65537, 4)] {
        let mut h = header.to_vec();
        h[4..8].copy_from_slice(&n.to_le_bytes());
        let mut body = body[..SURFACE].repeat(n as usize - 2);
        body.extend_from_slice(&mesh.vertices()[SURFACE..]);
        let indices = [0, n - 2, n - 1];
        body.extend(indices.into_iter().flat_map(u32::to_le_bytes));
        let raw = [h.as_slice(), &body].concat();
        let bytes = encode(&raw, false, false).unwrap();
        let record = Record::parse(&bytes[..bytes.len() - super::CHECKSUM]).unwrap();
        assert_eq!(record.expanded, n as usize * MATERIAL + 3 * width);
        let mut decoded = vec![0; record.resident];
        record.decode(&mut decoded).unwrap();
        assert_eq!(
            StaticMesh::layout(&decoded)
                .unwrap()
                .indices()
                .collect::<Vec<_>>(),
            indices
        );
    }
}

// The two octahedron hemispheres share their equator. Zero takes the positive side.
fn fold(x: f64, y: f64) -> f64 {
    (1. - y.abs()) * if x < 0. { -1. } else { 1. }
}

const ABSENT_NORMAL: [i16; 2] = [i16::MIN; 2];

fn oct(v: &[u8]) -> [i16; 2] {
    let [x, y, z] = point(v).map(f64::from);
    let l = x.abs() + y.abs() + z.abs();
    // Both codes are outside the encoded unit octahedron. Only an unlit
    // primitive without NORMAL can use the zero vector (checked on decode).
    if l == 0. {
        return ABSENT_NORMAL;
    }
    let (x, y) = (x / l, y / l);
    let xy = if z < 0. {
        [fold(x, y), fold(y, x)]
    } else {
        [x, y]
    };
    xy.map(|a| (a * 32767.).round() as i16)
}

fn direction(b: &[u8]) -> Result<DVec3> {
    let codes = [short(b) as i16, short(&b[2..]) as i16];
    if codes == ABSENT_NORMAL {
        return Ok(DVec3::ZERO);
    }
    let [x, y] = codes.map(|q| f64::from(q) / 32767.);
    if x.abs().max(y.abs()) > 1. {
        return Err("invalid octahedral component");
    }
    let z = 1. - x.abs() - y.abs();
    let (x, y) = if z < 0. {
        (fold(x, y), fold(y, x))
    } else {
        (x, y)
    };
    Ok(DVec3::new(x, y, z).normalize())
}

#[derive(Clone, Copy, Default)]
struct Range(f32, f32);

impl Range {
    fn pack(self, x: f32) -> u16 {
        // Extrema came from this same validated array, not an assumed UV domain.
        let (lo, hi) = (f64::from(self.0), f64::from(self.1));
        if hi == lo {
            0
        } else {
            ((f64::from(x) - lo) * 65535. / (hi - lo)).round() as u16
        }
    }

    fn unpack(self, q: u16) -> Result<f32> {
        let (lo, hi) = (f64::from(self.0), f64::from(self.1));
        if lo == hi && q != 0 {
            return Err("nonzero coordinate on flat axis");
        }
        Ok(match q {
            0 => self.0,
            65535 => self.1,
            _ => (lo + (hi - lo) * (f64::from(q) / 65535.)) as f32,
        })
    }
}

// The tangent plane is defined by the decoded normal at both ends. The
// unlit sentinel has no frame, and uses the importer's +X placeholder.
fn plane(n: DVec3) -> (DVec3, DVec3) {
    if n == DVec3::ZERO {
        (DVec3::X, DVec3::Y)
    } else {
        n.any_orthonormal_pair()
    }
}

const TURN: f64 = std::f64::consts::TAU / 32768.;
const UNIT: u16 = 32768;

fn pack_vertex(
    row: &[u8],
    ranges: &[Range; 5],
    colors: bool,
    joints: usize,
    out: &mut Vec<u8>,
) -> Result<()> {
    for (r, x) in ranges.iter().zip(point(row)) {
        out.extend(r.pack(x).to_le_bytes());
    }
    if matches!(row.len(), SMOOTH | SURFACE | SKIN_SURFACE) {
        let start = out.len();
        out.extend(oct(&row[12..]).into_iter().flat_map(i16::to_le_bytes));
        if row.len() == SMOOTH {
            return Ok(());
        }
        let (a, b) = plane(direction(&out[start..])?);
        for (r, x) in ranges[3..].iter().zip(row[24..32].chunks_exact(4)) {
            out.extend(r.pack(scalar(x)).to_le_bytes());
        }
        let t = DVec3::from_array(point(&row[32..]).map(f64::from));
        let angle = (libm::atan2(t.dot(b), t.dot(a)) / TURN).round() as i16;
        let sign = u16::from(scalar(&row[44..]) < 0.) << 15;
        out.extend((sign | (angle as u16 & 0x7fff)).to_le_bytes());
        if colors {
            for x in row[48..64].chunks_exact(4) {
                out.extend(Range(0., 1.).pack(scalar(x)).to_le_bytes());
            }
        }
    }
    if joints != 0 {
        let (ids, weights) = super::skin::influences(row);
        for id in ids {
            out.extend_from_slice(&id.to_le_bytes()[..joints]);
        }
        // Three cumulative boundaries encode four weights with exact unit
        // sum. Reserve at least one quantum for each nonzero influence.
        let mut sum = 0.;
        let mut previous = 0;
        for (i, &w) in weights[..3].iter().enumerate() {
            sum += f64::from(w);
            let left = weights[i + 1..].iter().filter(|&&x| x > 0.).count() as u16;
            let next = if left == 0 {
                UNIT
            } else {
                ((sum * f64::from(UNIT)).round() as u16).clamp(previous + 1, UNIT - left)
            };
            out.extend(next.to_le_bytes());
            previous = next;
        }
    }
    Ok(())
}

// Neighbouring vertices often share a tangent frame even across a UV seam.
// The sign bit is independent of the two reconstructed directions.
#[derive(Clone, Copy)]
struct Directions {
    packed: (u32, u16),
    normal: [f32; 3],
    tangent: [f32; 3],
}

fn unpack_vertex(
    row: &[u8],
    ranges: &[Range; 5],
    colors: bool,
    out: &mut [u8],
    last: &mut Option<Directions>,
) -> Result<()> {
    let target = out.len();
    for (i, r) in ranges[..3].iter().enumerate() {
        out[i * 4..][..4].copy_from_slice(&r.unpack(short(&row[2 * i..]))?.to_le_bytes());
    }
    let mut offset = POSITION;
    if matches!(target, SMOOTH | SURFACE | SKIN_SURFACE) {
        let code = if target == SMOOTH {
            0
        } else {
            short(&row[14..])
        };
        let packed = (word(&row[6..]), code & 0x7fff);
        let frame = if let Some(frame) = *last
            && frame.packed == packed
        {
            frame
        } else {
            let n = direction(&row[6..])?;
            let tangent = if target == SMOOTH {
                [0.; 3]
            } else {
                let (a, b) = plane(n);
                let (sin, cos) = libm::sincos(f64::from(packed.1) * TURN);
                (a * cos + b * sin).as_vec3().to_array()
            };
            let frame = Directions {
                packed,
                normal: n.as_vec3().to_array(),
                tangent,
            };
            *last = Some(frame);
            frame
        };
        for (dst, value) in out[12..24].chunks_exact_mut(4).zip(frame.normal) {
            dst.copy_from_slice(&value.to_le_bytes());
        }
        if target == SMOOTH {
            return Ok(());
        }
        let uv = [
            ranges[3].unpack(short(&row[10..]))?,
            ranges[4].unpack(short(&row[12..]))?,
        ];
        let sign = if code & 0x8000 == 0 { 1. } else { -1. };
        let mut rgba = [1.; 4];
        offset = MATERIAL;
        if colors {
            for c in &mut rgba {
                *c = f32::from(short(&row[offset..])) / 65535.;
                offset += 2;
            }
        }
        let components = uv
            .into_iter()
            .chain(frame.tangent)
            .chain([sign])
            .chain(rgba);
        for (dst, value) in out[24..64].chunks_exact_mut(4).zip(components) {
            dst.copy_from_slice(&value.to_le_bytes());
        }
    }
    if matches!(target, SKINNED | SKIN_SURFACE) {
        let (ids, weights) = row[offset..].split_at(row.len() - offset - 6);
        let width = ids.len() / 4;
        let mut previous = 0;
        for i in 0..4 {
            let start = target - 32 + i * 4;
            let id = match width {
                1 => u32::from(ids[i]),
                2 => u32::from(short(&ids[i * 2..])),
                _ => word(&ids[i * 4..]),
            };
            out[start..][..4].copy_from_slice(&id.to_le_bytes());
            let next = if i == 3 {
                UNIT
            } else {
                short(&weights[i * 2..])
            };
            let q = next.checked_sub(previous).ok_or("invalid packed weights")?;
            let weight = f32::from(q) / f32::from(UNIT);
            out[start + 16..][..4].copy_from_slice(&weight.to_le_bytes());
            previous = next;
        }
    }
    Ok(())
}

pub(crate) struct Record<'a> {
    prefix: &'a [u8],
    pub id: &'a str,
    ranges: [Range; 5],
    vertices: usize,
    indices: usize,
    stride: usize,
    target: usize,
    width: usize,
    stream: &'a [u8],
    expanded: usize,
    pub resident: usize,
}

pub(crate) const SCRATCH: usize = size_of::<Record>() + SKIN_SURFACE + size_of::<[DVec3; 4]>();

impl<'a> Record<'a> {
    pub fn packed_len(&self, stored: usize) -> usize {
        stored - self.stream.len() + self.expanded
    }

    pub fn packed_geometry_bytes(&self) -> usize {
        self.vertices * self.stride + self.indices * self.width
    }

    pub fn geometry_bytes(&self) -> usize {
        // parse has already checked the full resident size.
        self.vertices * self.target + self.indices * 4
    }

    pub fn quantized(&self) -> bool {
        self.stride != self.target
    }

    pub fn encoding(&self) -> &'static str {
        if !self.quantized() {
            return "float-v12";
        }
        match self.target {
            STATIC => "compact-static-v12",
            SMOOTH => "compact-smooth-v12",
            SURFACE => "compact-surface-v12",
            SKINNED => "compact-skin-v12",
            SKIN_SURFACE => "compact-skinned-surface-v12",
            _ => unreachable!(),
        }
    }

    pub fn parse(bytes: &'a [u8]) -> Result<Self> {
        let h = bytes.get(..HEADER).ok_or("short packed header")?;
        if !matches!(h[..2], [VERSION | group::VERSION, 0]) {
            return Err("unsupported mesh version. Re-export with this DevKit");
        }
        let stride = usize::from(h[3]);
        let colors = h[2] & COLOR != 0;
        // Colored rows add eight bytes. Four joint IDs and three weight
        // boundaries add 10, 14 or 22, including on a complete surface.
        let base = stride
            .checked_sub(if colors { 8 } else { 0 })
            .ok_or("invalid packed color stride")?;
        let target = match (h[2] & !COLOR, base) {
            (1, POSITION | STATIC) => STATIC,
            (3 | 10, NORMAL | SMOOTH) => SMOOTH,
            (2 | 6 | 8 | 11, 16 | 20 | 28 | SKINNED) => SKINNED,
            (4 | 10, MATERIAL | SURFACE) => SURFACE,
            (7 | 9 | 10 | 11, 26 | 30 | 38 | SKIN_SURFACE) => SKIN_SURFACE,
            _ => return Err("unsupported packed layout or stride"),
        };
        let has_uv = matches!(target, SURFACE | SKIN_SURFACE) && base != target;
        if colors && !has_uv {
            return Err("invalid packed colors");
        }
        let (header, rest) = bytes
            .split_at_checked(HEADER + usize::from(h[36]))
            .ok_or("short packed ID")?;
        let id = std::str::from_utf8(&header[HEADER..])
            .ok()
            .filter(|s| valid_id(s))
            .ok_or("invalid mesh ID")?;
        let (length, rest) = rest
            .split_first_chunk::<4>()
            .ok_or("missing packed length")?;
        let expanded = u32::from_le_bytes(*length) as usize;
        let (uv, stream) = rest
            .split_at_checked(if has_uv { 16 } else { 0 })
            .ok_or("short UV bounds")?;
        if h[0] == group::VERSION {
            group::check_control(stream)?;
        }
        let mut ranges = [Range::default(); 5];
        for (i, r) in ranges[..3].iter_mut().enumerate() {
            *r = Range(scalar(&h[12 + 4 * i..]), scalar(&h[24 + 4 * i..]));
        }
        for (r, pair) in ranges[3..].iter_mut().zip(uv.chunks_exact(8)) {
            *r = Range(scalar(pair), scalar(&pair[4..]));
        }
        if ranges
            .iter()
            .any(|r| !r.0.is_finite() || !r.1.is_finite() || r.0 > r.1)
        {
            return Err("invalid packed bounds");
        }
        let vertices = word(&h[4..]) as usize;
        let indices = word(&h[8..]) as usize;
        let width = if stride == target {
            4
        } else {
            index_width(vertices)
        };
        if stream.is_empty()
            || vertices < 3
            || vertices > expanded / stride
            || indices == 0
            || !indices.is_multiple_of(3)
            || indices > (expanded - vertices * stride) / width
        {
            return Err("invalid packed counts or length");
        }
        let resident = header.len() as u64
            + expanded as u64
            + vertices as u64 * (target - stride) as u64
            + indices as u64 * (4 - width) as u64;
        Ok(Self {
            prefix: &bytes[..bytes.len() - stream.len()],
            id,
            ranges,
            vertices,
            indices,
            stride,
            target,
            width,
            stream,
            expanded,
            resident: usize::try_from(resident).map_err(|_| "mesh length overflow")?,
        })
    }

    #[cfg(test)]
    fn decode(&self, bytes: &mut [u8]) -> codec::Decoded<()> {
        self.install(bytes, |out| {
            codec::pixels::Frame::read(self.stream)?.decode(out)
        })
    }

    // Both transports recover the canonical bytes at the front of the
    // final allocation and widen them backwards in exactly the same way.
    pub fn install(
        &self,
        bytes: &mut [u8],
        read: impl FnOnce(&mut [u8]) -> codec::Decoded<()>,
    ) -> codec::Decoded<()> {
        let (header, body) = bytes.split_at_mut(HEADER + self.id.len());
        header.copy_from_slice(&self.prefix[..header.len()]);
        header[..4].copy_from_slice(&[self.prefix[2] & !COLOR, 0, self.target as u8, 0]);
        read(&mut body[..self.expanded])?;
        if self.target == self.stride {
            return Ok(());
        }
        let from = self.vertices * self.stride;
        let to = self.vertices * self.target;
        if self.width == 4 {
            // Wide indices already have their installed layout.
            body.copy_within(from..self.expanded, to);
        } else {
            body.copy_within(
                from + self.indices * 2..self.expanded,
                to + self.indices * 4,
            );
            for i in (0..self.indices).rev() {
                let index = u32::from(short(&body[from + 2 * i..]));
                body[to + i * 4..][..4].copy_from_slice(&index.to_le_bytes());
            }
        }
        // Only the leading rows can overlap their packed inputs. For example,
        // widening 28 bytes to 44 overlaps at both vertex zero and vertex one.
        // The widest packed row adds color, four u32 joints and three weights.
        const MAX_ROW: usize = MATERIAL + 8 + 16 + 6;
        const { assert!(MAX_ROW + size_of::<Option<Directions>>() <= SKIN_SURFACE) };
        let mut saved = [0; MAX_ROW];
        let mut last = None;
        for i in (0..self.vertices).rev() {
            let src = i * self.stride;
            let dst = i * self.target;
            let (row, output) = if src + self.stride <= dst {
                let (packed, rest) = body.split_at_mut(dst);
                (&packed[src..][..self.stride], rest)
            } else {
                saved[..self.stride].copy_from_slice(&body[src..][..self.stride]);
                (&saved[..self.stride], &mut body[dst..])
            };
            unpack_vertex(
                row,
                &self.ranges,
                self.prefix[2] & COLOR != 0,
                &mut output[..self.target],
                &mut last,
            )?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../../tests/support/compact_fixture.rs"]
mod compact_fixture;

#[cfg(test)]
fn selected(mesh: &serde_json::Value) -> (bool, Vec<u8>) {
    let (bytes, _) = super::encode(
        "pickup",
        super::json(&mesh.to_string()).unwrap(),
        0,
        &mut Default::default(),
    )
    .unwrap();
    let record = Record::parse(&bytes[..bytes.len() - super::CHECKSUM]).unwrap();
    let mut dst = vec![0; record.resident];
    record.decode(&mut dst).unwrap();
    (record.stride == record.target, dst)
}

#[test]
fn compact_mesh_reuses_image_and_animation_storage() {
    for skin in [false, true] {
        let (_, source) = compact_fixture::fixture(skin);
        let (mut original, cost) = super::prepare(
            "pickup",
            super::json(&source.to_string()).unwrap(),
            0,
            &mut Default::default(),
        )
        .unwrap();
        let mesh = StaticMesh::layout(&original).unwrap();
        let start = HEADER + mesh.id.len();
        let tail = start + mesh.geometry().len();
        let corners = mesh.indices().len();
        let growth = (corners - mesh.positions().len()) * mesh.stride;
        assert!(growth > 0 && tail < original.len());
        original.reserve(growth);
        let ptr = original.as_ptr();
        let expected = original.clone();
        let split = Packing {
            partitions: (0..(corners / 3) as u32).collect(),
            ..Default::default()
        };
        let (expanded, more) = prepare(original, &split).unwrap();
        assert_eq!(expanded.as_ptr(), ptr);
        assert_eq!(&expanded[tail + growth..], &expected[tail..]);
        assert_eq!(more.upload, cost.upload + growth);
        assert_eq!(more.animation, cost.animation);

        let (welded, restored) = prepare(expanded, &Packing::default()).unwrap();
        assert_eq!(welded.as_ptr(), ptr);
        assert_eq!(welded, expected);
        assert_eq!(restored.upload, cost.upload);
        assert_eq!(restored.animation, cost.animation);
    }
}

#[test]
fn compact_mesh_keeps_corner_order_below_one_position_step() {
    use serde_json::json;
    for axis in 0..3 {
        for reverse in [false, true] {
            let (_, mut mesh) = compact_fixture::fixture(false);
            for p in mesh["positions"].as_array_mut().unwrap() {
                p.as_array_mut().unwrap().rotate_left(axis);
            }
            if reverse {
                for face in mesh["triangles"].as_array_mut().unwrap() {
                    face.as_array_mut().unwrap().swap(0, 1);
                }
            }
            assert!(!selected(&mesh).0);
            // In units of the quantization grid: reversal, collapse, safe.
            for (x, y) in [(1.51, 1.49), (0.4, 0.4), (1.51, 2.51)] {
                for (i, (x, y)) in [(0., 0.), (3.49, 1.51), (x, y)].into_iter().enumerate() {
                    let mut p = [-0.9 + x * 1.8 / 65535., -0.33 + y * 0.66 / 65535., 0.];
                    p.rotate_left(axis);
                    mesh["positions"][i] = json!(p);
                }
                let (float, data) = selected(&mesh);
                assert!(!float);
                super::validate_geometry(&data, true).unwrap();
                let packed = StaticMesh::layout(&data).unwrap();
                mesh["packing"]["float"] = json!(true);
                let (_, reference) = selected(&mesh);
                mesh["packing"]["float"] = json!(false);
                let original = StaticMesh::layout(&reference).unwrap();
                assert!(packed.indices().eq(original.indices()));
                for (p, q) in packed.positions().zip(original.positions()) {
                    assert!(
                        DVec3::from_array(p.map(f64::from))
                            .distance(DVec3::from_array(q.map(f64::from)))
                            < 0.000016
                    );
                }
            }
        }
    }
}

#[test]
fn compact_mesh_rigid_midpoint() {
    use serde_json::json;
    let (_, mut mesh) = compact_fixture::fixture(true);
    for p in mesh["positions"].as_array_mut().unwrap() {
        if p[0] == 0.0 {
            p[0] = json!(0.003905);
        }
    }
    mesh["skin"]["influences"] = json!(vec![[[0, 1]]; 80]);
    mesh["skin"]["joints"].as_array_mut().unwrap().truncate(1);
    mesh["skin"]["joints"][0]["channels"][0]["times"] = json!([0, 1]);
    let (float, low) = selected(&mesh);
    assert!(!float);
    let edge = |data: &[u8]| {
        StaticMesh::layout(data)
            .unwrap()
            .positions()
            .map(|p| p[0])
            .find(|x| x.abs() < 0.01)
            .unwrap()
    };
    let packed = edge(&low);
    mesh["skin"]["joints"][0]["channels"][0]["values"][1][0] = json!(131072);
    let (float, high) = selected(&mesh);
    let skin = StaticMesh::layout(&high).unwrap().skin.unwrap();
    for time in [0., 1., 0.5] {
        let mut palette = [[0.; 16]];
        skin.sample(Some(time), &mut palette).unwrap();
        let pose = |x: f32| x + palette[0][12];
        let expected = pose(0.003905);
        assert_eq!((pose(packed) - expected).abs() > 0.00025, time == 0.5);
        assert_eq!(pose(edge(&high)), pose(packed));
    }
    assert!(!float);
}

#[test]
fn compact_mesh_mapped_repeat_cells() {
    use serde_json::json;
    for axis in [0, 1] {
        let (_, mut mesh) = compact_fixture::fixture(false);
        let surface = &mut mesh["surface"];
        surface["images"]["size"] = if axis == 0 {
            json!([2, 1])
        } else {
            json!([1, 2])
        };
        for (i, uv) in surface["uv"].as_array_mut().unwrap().iter_mut().enumerate() {
            uv[axis] = match i {
                0 => json!(-1),
                79 => json!(1.4),
                _ => json!(0.),
            };
        }
        for step in [0., 1e-8] {
            for i in 1..79 {
                mesh["surface"]["uv"][i][axis] = json!(i as f64 * step);
            }
            let (float, data) = selected(&mesh);
            let view = StaticMesh::layout(&data).unwrap();
            let u = scalar(&view.vertices()[SURFACE + 24 + 4 * axis..]);
            assert!(!float);
            assert!((u - step as f32).abs() <= 1.2 / 65535.);
            assert_eq!(scalar(&view.vertices()[24 + 4 * axis..]), -1.);
            assert!(
                view.vertices()
                    .chunks_exact(SURFACE)
                    .any(|v| scalar(&v[24 + 4 * axis..]) == 1.4)
            );
        }
    }
}

#[test]
fn compact_mesh_interpolated_boundaries() {
    use serde_json::json;
    for axis in [0, 1] {
        for boundary in [0., 0.5, -1.] {
            let (_, mut mesh) = compact_fixture::fixture(false);
            let surface = &mut mesh["surface"];
            surface["images"]["size"] = json!([2 - axis, 1 + axis]);
            // One panel sets the range. The others straddle a single boundary
            // so closely that rounding can move the split without flipping a corner.
            for (i, uv) in surface["uv"].as_array_mut().unwrap().iter_mut().enumerate() {
                let right = matches!(i % 4, 1 | 2);
                let delta = match (i < 4, right) {
                    (true, false) => -1.,
                    (true, true) => 1.4,
                    (false, false) => -0.000012,
                    (false, true) => 0.000012,
                };
                uv[axis] = json!(boundary + delta);
            }
            let [left, right] = [4, 5].map(|i| surface["uv"][i][axis].as_f64().unwrap() as f32);
            let (float, data) = selected(&mesh);
            let view = StaticMesh::layout(&data).unwrap();
            let [a, b] = [4, 5].map(|i| scalar(&view.vertices()[i * SURFACE + 24 + 4 * axis..]));
            assert!(a < boundary && boundary < b);
            assert!((a - left).abs().max((b - right).abs()) < 0.000019);
            assert!(!float);
        }
    }
}

#[test]
fn compact_mesh_decode_overwrites_destination() {
    decode_layouts(false);
}

#[test]
#[ignore = "release decode measurement"]
fn compact_mesh_decode_cost() {
    decode_layouts(true);
}

#[cfg(test)]
fn decode_layouts(measure: bool) {
    use std::{hint::black_box, io::Write, time::Instant};
    for (name, skin) in [("barrier", false), ("pennant", true)] {
        let (_, source) = compact_fixture::fixture(skin);
        for float in [true, false] {
            let mut input = super::json(&source.to_string()).unwrap();
            input.packing.float = float;
            let (bytes, _) = super::encode("pickup", input, 0, &mut Default::default()).unwrap();
            let record = Record::parse(&bytes[..bytes.len() - super::CHECKSUM]).unwrap();
            assert_eq!(record.stride == record.target, float);
            let mut dst = vec![0; record.resident];
            record.decode(&mut dst).unwrap();
            super::validate(&dst).unwrap();
            if !measure {
                let expected = dst.clone();
                dst.fill(0xff);
                record.decode(&mut dst).unwrap();
                assert_eq!(dst, expected, "{name} float={float}");
                continue;
            }
            const RUNS: u32 = 256;
            let start = Instant::now();
            for _ in 0..RUNS {
                record.decode(black_box(&mut dst)).unwrap();
            }
            let mean = start.elapsed() / RUNS;
            super::validate(&dst).unwrap();
            writeln!(
                std::io::stdout().lock(),
                "{name} float={float} mesh={} decode_mean_{RUNS}={mean:?}",
                bytes.len()
            )
            .unwrap();
        }
    }
}
