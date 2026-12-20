//! Mesh-v5: one bounded zlib stream. Installed meshes use the ordinary float layouts.
use super::{HEADER, SKIN_SURFACE, SKINNED, SMOOTH, SURFACE, StaticMesh, point, valid_id};
use glam::DVec3;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

const SKIN: usize = 18;
const MATERIAL: usize = 27;
type Result<T> = std::result::Result<T, &'static str>;

#[derive(serde::Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Packing {
    #[serde(skip)]
    pub(crate) shared_grid: Option<([u32; 2], bool)>,
    independent: bool,
    pub(super) float: bool,
    partitions: Vec<u32>,
}

impl Packing {
    // Even a one-quantum change can open or close a hole in a cutout.
    // Normalized byte and short colors already round-trip through UNORM16.
    pub(crate) fn preserve_alpha(&mut self, colors: &[[f32; 4]]) {
        self.float |= colors.iter().any(|c| {
            let alpha = c[3];
            unorm16(Range(0., 1.).pack(alpha)) != alpha
        });
    }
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

// Intern exact validated bytes before any rounding. A partition is a weld
// and scheduling boundary, not a new material binding in the renderer.
fn remap(raw: &[u8], mesh: &StaticMesh<'_>, options: &Packing) -> Result<Vec<u8>> {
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
    let mut tuples = BTreeMap::new();
    let mut used = vec![false; mesh.positions().len()];
    let mut rows = Vec::new();
    for (i, face) in faces.iter_mut().enumerate() {
        for index in face {
            used[*index as usize] = true;
            let row = vertex(*index);
            // At most one new row per corner; the index count already fits u32.
            let next = rows.len() as u32;
            *index = *tuples.entry((group(i), row)).or_insert_with(|| {
                rows.push(row);
                next
            });
        }
    }
    if options.independent {
        // Cluster adjacent source neighborhoods, accepting only a measured
        // improvement. Never rotate corners or cross a partition run.
        let mut trial = faces.clone();
        let mut start = 0;
        for end in 1..=trial.len() {
            if end == trial.len() || group(end) != group(start) {
                trial[start..end].sort_by_key(|f| f[0].min(f[1]).min(f[2]));
                start = end;
            }
        }
        if misses(&trial) < misses(&faces) {
            faces = trial;
        }
    }
    let mut result = raw[..HEADER + mesh.id.len()].to_vec();
    let mut fetch = vec![None; rows.len()];
    let mut count = 0u32;
    for index in faces.as_flattened_mut() {
        let key = *index as usize;
        *index = *fetch[key].get_or_insert_with(|| {
            result.extend_from_slice(rows[key]);
            count += 1;
            count - 1
        });
    }
    // Retain unreferenced extrema, after all first-use vertices.
    for (i, seen) in used.into_iter().enumerate() {
        let row = vertex(i as u32);
        if !seen && tuples.insert((0, row), count).is_none() {
            result.extend_from_slice(row);
            count = count.checked_add(1).ok_or("too many mesh vertices")?;
        }
    }
    result[4..8].copy_from_slice(&count.to_le_bytes());
    result.extend(faces.into_iter().flatten().flat_map(u32::to_le_bytes));
    result.extend_from_slice(&raw[HEADER + mesh.id.len() + mesh.geometry().len()..]);
    Ok(result)
}

fn qualifies(original: &[u8], decoded: &[u8], motion: f64, texels: f64) -> bool {
    let vec = |b: &[u8]| DVec3::from_array(point(b).map(f64::from));
    let error = vec(original).distance(vec(decoded));
    if error > 0.00005 {
        return false;
    }
    let delta =
        |i: usize| (f64::from(scalar(&original[i..])) - f64::from(scalar(&decoded[i..]))).abs();
    if original.len() == SKINNED {
        let weights = [28, 32, 36, 40].map(delta);
        // mesh.wgsl: both paths use the same rounded translation palette.
        // Each term sees p+t, a weight product and at most four adds. For
        // nonnegative weights summing to <= 1.000001, 8 eps per path covers
        // those six roundings even with cancellation. The unit floor covers
        // subnormal loss. Charge both paths even for identical rigid weights.
        let radius = vec(original).length().max(vec(decoded).length()) + motion;
        let rounding = 16. * f64::from(f32::EPSILON) * radius.max(1.);
        let posed = error + weights.iter().sum::<f64>() * radius + rounding;
        posed <= 0.00025 && weights.iter().all(|&d| d <= 0.00004)
    } else {
        [12, 32].into_iter().all(|i| {
            let a = vec(&original[i..]);
            let b = vec(&decoded[i..]);
            a == b || a.dot(b) > 0. && a.cross(b).length() <= 0.00017453 * a.dot(b)
        }) && (delta(24) * delta(24) + delta(28) * delta(28)).sqrt() * texels <= 0.125
            && delta(44) == 0.
            && [48, 52, 56, 60].into_iter().all(|i| delta(i) <= 0.000008)
    }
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
    body: &[u8],
    tail: &[u8],
    uv: &[Range],
) -> Result<Vec<u8>> {
    use miniz_oxide::deflate::core::{
        CompressorOxide, TDEFLFlush, TDEFLStatus, compress_to_output,
    };

    #[cfg(test)]
    COMPRESSIONS.set(COMPRESSIONS.get() + 1);
    let mut bytes = header.to_vec();
    bytes[..4].copy_from_slice(&[5, 0, header[0], stride as u8]);
    let len = expanded_len(body.len() + tail.len())?;
    bytes.extend(len.to_le_bytes());
    for r in uv {
        bytes.extend(r.0.to_le_bytes());
        bytes.extend(r.1.to_le_bytes());
    }
    // Feed unchanged image and skin data directly from the float record.
    // The Vec convenience API also allocates half the input size up front.
    let mut encoder = CompressorOxide::default();
    encoder.set_format_and_level(miniz_oxide::DataFormat::Zlib, 1);
    let mut write = |data: &[u8]| {
        bytes.extend_from_slice(data);
        true
    };
    if !body.is_empty()
        && compress_to_output(&mut encoder, body, TDEFLFlush::None, &mut write)
            != (TDEFLStatus::Okay, body.len())
    {
        return Err("mesh compression failed");
    }
    if compress_to_output(&mut encoder, tail, TDEFLFlush::Finish, write)
        != (TDEFLStatus::Done, tail.len())
    {
        return Err("mesh compression failed");
    }
    bytes.extend(Sha256::digest(&bytes));
    Ok(bytes)
}

// Match mapped() for negative UVs, not Rust's signed fract().
fn cell(x: f32, size: u32) -> (f32, u32) {
    let tile = x.floor();
    (tile, (((x - tile) * size as f32) as u32).min(size - 1))
}

fn candidate(
    header: &[u8],
    body: &[u8],
    mesh: &StaticMesh<'_>,
    motion: f64,
    shared: Option<([u32; 2], bool)>,
) -> Option<Vec<u8>> {
    let grid = mesh.images.map(|i| i.size).or(shared.map(|(size, _)| size));
    let transformed =
        mesh.material.is_some_and(|m| !m.uv.is_identity()) || shared.is_some_and(|(_, t)| t);
    let mut ranges = [Range::default(); 5];
    for (i, r) in ranges[..3].iter_mut().enumerate() {
        *r = Range(mesh.bounds[0][i], mesh.bounds[1][i]);
    }
    let rows = mesh.vertices().chunks_exact(mesh.stride);
    let mut texels = 2048;
    let stride = if mesh.has_surface() {
        for (i, r) in ranges[3..].iter_mut().enumerate() {
            let values = rows.clone().map(|v| scalar(&v[24 + i * 4..]));
            *r = Range(
                values.clone().fold(f32::INFINITY, f32::min),
                values.fold(f32::NEG_INFINITY, f32::max),
            );
        }
        if let Some(size) = grid {
            texels = texels.max(size[0]).max(size[1]);
        }
        MATERIAL
    } else {
        SKIN
    };
    let mut packed = Vec::new();
    let width = index_width(rows.len());
    for row in rows {
        let start = packed.len();
        pack_vertex(row, &ranges, &mut packed)?;
        let decoded = unpack_vertex(&packed[start..], &ranges).ok()?;
        // The ordinary cell and crossing checks assume the original grid.
        // A different affine map can amplify even a tiny coordinate error.
        if transformed && row[24..32] != decoded[24..32] {
            return None;
        }
        if !qualifies(row, &decoded, motion, f64::from(texels)) {
            return None;
        }
        if let Some(size) = grid {
            for (offset, size) in [24, 28].into_iter().zip(size) {
                if cell(scalar(&row[offset..]), size) != cell(scalar(&decoded[offset..]), size) {
                    return None;
                }
            }
        }
    }
    for index in mesh.indices() {
        packed.extend_from_slice(&index.to_le_bytes()[..width]);
    }
    let tail = &body[mesh.geometry().len()..];
    let uv = if stride == MATERIAL {
        &ranges[3..]
    } else {
        &[]
    };
    let bytes = compress(header, stride, &packed, tail, uv).ok()?;
    drop(packed);
    // Quantization can collapse or reverse a very small triangle.
    let record = Record::parse(&bytes[..bytes.len() - super::CHECKSUM]).ok()?;
    let mut decoded = vec![0; record.resident];
    record.decode(&mut decoded).ok()?;
    super::validate(&decoded).ok()?;
    let vertices = &decoded[header.len()..];
    for face in mesh.geometry()[mesh.vertex_bytes..].chunks_exact(12) {
        let signs = |data: &[u8]| {
            super::orientation(
                [0, 4, 8].map(|i| point(&data[word(&face[i..]) as usize * mesh.stride..])),
            )
        };
        // A strictly positive normal dot product is certain if at least one
        // component agrees and none oppose. Otherwise retain the float record.
        let mut agrees = false;
        for (a, b) in signs(body).into_iter().zip(signs(vertices)) {
            if !a.is_eq() && !b.is_eq() {
                if a != b {
                    return None;
                }
                agrees = true;
            }
        }
        if !agrees {
            return None;
        }
    }
    if let Some(size) = grid {
        // Each interpolated texel boundary is a segment ending on triangle
        // edges. At any decoded crossing the original UV differs by at most
        // the larger endpoint error. Divide by the original edge span to
        // bound the shift of *every* crossing, regardless of repeat count.
        for face in mesh.geometry()[mesh.vertex_bytes..].chunks_exact(12) {
            for (offset, size) in [24, 28].into_iter().zip(size) {
                if size == 1 {
                    continue;
                }
                let [a, b, c] = [0, 4, 8].map(|corner| {
                    let i = word(&face[corner..]) as usize * SURFACE + offset;
                    let x = scalar(&body[i..]);
                    let error = (f64::from(x) - f64::from(scalar(&vertices[i..]))).abs();
                    (cell(x, size), f64::from(x), error)
                });
                for ((from, x, dx), (to, y, dy)) in [(a, b), (b, c), (c, a)] {
                    if from != to && dx.max(dy) * f64::from(texels) > (x - y).abs() {
                        return None;
                    }
                }
            }
        }
    }
    Some(bytes)
}

pub(super) fn prepare(raw: &[u8], options: &Packing) -> Result<(Vec<u8>, usize)> {
    let mesh = StaticMesh::layout(raw)?;
    if !matches!(mesh.stride, SKINNED | SURFACE | SKIN_SURFACE) && mesh.material.is_none() {
        return Err("packing requires a surface or a skin");
    }
    let bytes = remap(raw, &mesh, options)?;
    let upload = super::validate(&bytes)?;
    // The float fallback must fit even if a smaller candidate would win.
    expanded_len(bytes.len() - HEADER - mesh.id.len())?;
    Ok((bytes, upload))
}

pub(super) fn encode(
    bytes: &[u8],
    motion: Option<f64>,
    grid: Option<([u32; 2], bool)>,
) -> Result<Vec<u8>> {
    let mesh = StaticMesh::layout(bytes)?;
    let (header, body) = bytes.split_at(HEADER + mesh.id.len());
    let mut selected = compress(header, mesh.stride, &[], body, &[])?;
    // All non-mesh bytes are identical. A tie is not a saving.
    // Neither lossy layout encodes both a tangent frame and influences.
    if matches!(mesh.stride, SKINNED | SURFACE)
        && let Some(bound) = motion
        && let Some(compact) = candidate(header, body, &mesh, bound, grid)
        && compact.len() < selected.len()
    {
        selected = compact;
    }
    Ok(selected)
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
fn compact_mesh_index_width_and_size_gate() {
    let json = r#"{"positions":[[0,0,0],[1,0,0],[0,1,0]],"triangles":[[0,1,2]],
        "normals":[[0,0,1],[0,0,1],[0,0,1]],
        "surface":{"uv":[[0,0],[0,0],[0,0]],"tangents":[[1,0,0,1],[1,0,0,1],[1,0,0,1]]}}"#;
    let (mut raw, _) = super::encode("m", super::json(json).unwrap()).unwrap();
    raw.truncate(raw.len() - super::CHECKSUM);
    let mesh = StaticMesh::layout(&raw).unwrap();
    let (header, body) = raw.split_at(HEADER + 1);
    let packed = candidate(header, body, &mesh, 0., None).unwrap();
    let float = compress(header, SURFACE, &[], body, &[]).unwrap();
    assert!(packed.len() >= float.len());
    let (prepared, _) = prepare(&raw, &Packing::default()).unwrap();
    assert_eq!(encode(&prepared, Some(0.), None).unwrap(), float);
    println!(
        "tiny surface: packed={} float={} retained float",
        packed.len(),
        float.len()
    );

    for (n, width) in [(65536u32, 2), (65537, 4)] {
        let mut h = header.to_vec();
        h[4..8].copy_from_slice(&n.to_le_bytes());
        let mut body = body[..SURFACE].repeat(n as usize - 2);
        body.extend_from_slice(&mesh.vertices()[SURFACE..]);
        let indices = [0, n - 2, n - 1];
        body.extend(indices.into_iter().flat_map(u32::to_le_bytes));
        let raw = [h.as_slice(), &body].concat();
        let view = StaticMesh::layout(&raw).unwrap();
        let bytes = candidate(&h, &body, &view, 0., None).unwrap();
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

// Rounding cumulative weights keeps every lane within one quantum and makes
// the decoded sum exactly one in binary32. Never drop a small influence.
fn pack_vertex(row: &[u8], ranges: &[Range; 5], out: &mut Vec<u8>) -> Option<()> {
    for (r, x) in ranges.iter().zip(point(row)) {
        out.extend(r.pack(x).to_le_bytes());
    }
    if row.len() == SKINNED {
        for lane in row[12..28].chunks_exact(4) {
            out.push(u8::try_from(word(lane)).ok()?);
        }
        let mut sum = 0.;
        let mut previous = 0;
        for lane in row[28..].chunks_exact(4) {
            let w = scalar(lane);
            sum += f64::from(w);
            let next = (sum * 32768.).round() as u16;
            if w != 0. && next == previous {
                return None;
            }
            out.extend((next - previous).to_le_bytes());
            previous = next;
        }
    } else {
        out.extend(oct(&row[12..]).into_iter().flat_map(i16::to_le_bytes));
        for (r, x) in ranges[3..].iter().zip(row[24..32].chunks_exact(4)) {
            out.extend(r.pack(scalar(x)).to_le_bytes());
        }
        out.extend(oct(&row[32..]).into_iter().flat_map(i16::to_le_bytes));
        out.push(u8::from(scalar(&row[44..]) < 0.));
        for x in row[48..].chunks_exact(4) {
            out.extend(Range(0., 1.).pack(scalar(x)).to_le_bytes());
        }
    }
    Some(())
}

fn unorm16(value: u16) -> f32 {
    f32::from(value) / 65535.
}

fn unpack_vertex(row: &[u8], ranges: &[Range; 5]) -> Result<[u8; SURFACE]> {
    let mut out = [0; SURFACE];
    for (i, r) in ranges[..3].iter().enumerate() {
        out[i * 4..][..4].copy_from_slice(&r.unpack(short(&row[2 * i..]))?.to_le_bytes());
    }
    if row.len() == SKIN {
        let mut sum = 0u32;
        for i in 0..4 {
            let q = short(&row[10 + i * 2..]);
            sum += u32::from(q);
            out[12 + i * 4] = row[6 + i];
            out[28 + i * 4..][..4].copy_from_slice(&(f32::from(q) / 32768.).to_le_bytes());
        }
        if sum != 32768 {
            return Err("invalid packed weight sum");
        }
    } else {
        let n = direction(&row[6..])?;
        let t = direction(&row[14..])?;
        if t == DVec3::ZERO || n.dot(t).abs() > 0.0002 || row[18] > 1 {
            return Err("invalid packed tangent");
        }
        let t = (t - n * n.dot(t)).normalize();
        let uv = [
            ranges[3].unpack(short(&row[10..]))?,
            ranges[4].unpack(short(&row[12..]))?,
        ];
        let rgba = row[19..].chunks_exact(2).map(|x| unorm16(short(x)));
        let components = n
            .as_vec3()
            .to_array()
            .into_iter()
            .chain(uv)
            .chain(t.as_vec3().to_array())
            .chain([if row[18] == 0 { 1. } else { -1. }])
            .chain(rgba);
        for (dst, value) in out[12..].chunks_exact_mut(4).zip(components) {
            dst.copy_from_slice(&value.to_le_bytes());
        }
    }
    Ok(out)
}

pub(crate) struct Record<'a> {
    header: &'a [u8],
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

pub(crate) const SCRATCH: usize = size_of::<Record>() + SURFACE + size_of::<[DVec3; 4]>();

impl<'a> Record<'a> {
    pub fn encoding(&self) -> &'static str {
        match self.stride {
            SKIN => "compact-skin-v5",
            MATERIAL => "compact-surface-v5",
            _ => "float-v5",
        }
    }

    pub fn parse(bytes: &'a [u8]) -> Result<Self> {
        let h = bytes.get(..HEADER).ok_or("short packed header")?;
        let stride = usize::from(h[3]);
        let target = match (h[2], stride) {
            (2 | 6 | 8 | 11, SKIN | SKINNED) => SKINNED,
            (10, SMOOTH) => SMOOTH,
            (4 | 10, MATERIAL | SURFACE) => SURFACE,
            (7 | 9 | 10 | 11, SKIN_SURFACE) => SKIN_SURFACE,
            _ => return Err("unsupported packed layout or stride"),
        };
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
            .split_at_checked(if stride == MATERIAL { 16 } else { 0 })
            .ok_or("short UV bounds")?;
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
            header,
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

    // Inflate at the front of the final allocation and widen backwards: no
    // second mesh or uncharged scratch proportional to an untrusted count.
    pub fn decode(&self, bytes: &mut [u8]) -> Result<()> {
        let (header, body) = bytes.split_at_mut(self.header.len());
        header.copy_from_slice(self.header);
        header[..4].copy_from_slice(&[self.header[2], 0, self.target as u8, 0]);
        super::super::reader::inflate(self.stream, &mut body[..self.expanded])?;
        if self.target == self.stride {
            return Ok(());
        }
        let from = self.vertices * self.stride;
        let to = self.vertices * self.target;
        body.copy_within(
            from + self.indices * self.width..self.expanded,
            to + self.indices * 4,
        );
        for i in (0..self.indices).rev() {
            let src = &body[from + self.width * i..];
            let index = if self.width == 2 {
                u32::from(short(src))
            } else {
                word(src)
            };
            body[to + i * 4..][..4].copy_from_slice(&index.to_le_bytes());
        }
        for i in (0..self.vertices).rev() {
            let v = unpack_vertex(&body[i * self.stride..][..self.stride], &self.ranges)?;
            body[i * self.target..][..self.target].copy_from_slice(&v[..self.target]);
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../../tests/support/compact_fixture.rs"]
mod compact_fixture;

#[cfg(test)]
fn selected(mesh: &serde_json::Value) -> (bool, Vec<u8>) {
    let (bytes, _) = super::encode("pickup", super::json(&mesh.to_string()).unwrap()).unwrap();
    let record = Record::parse(&bytes[..bytes.len() - super::CHECKSUM]).unwrap();
    let mut dst = vec![0; record.resident];
    record.decode(&mut dst).unwrap();
    (record.stride == record.target, dst)
}

#[test]
fn compact_mesh_preserves_front() {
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
            for (x, y, float) in [(1.51, 1.49, true), (0.4, 0.4, true), (1.51, 2.51, false)] {
                for (i, (x, y)) in [(0., 0.), (3.49, 1.51), (x, y)].into_iter().enumerate() {
                    let mut p = [-0.9 + x * 1.8 / 65535., -0.33 + y * 0.66 / 65535., 0.];
                    p.rotate_left(axis);
                    mesh["positions"][i] = json!(p);
                }
                assert_eq!(selected(&mesh).0, float, "{axis} {reverse} {y}");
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
        assert!(
            (pose(edge(&high)) - expected).abs() <= 0.00025,
            "time={time}"
        );
    }
    assert!(float);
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
            let texel = ((u - u.floor()) * 2.) as u32;
            assert_eq!(texel, 0, "axis={axis} step={step} decoded={u}");
            assert!(float);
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
            let split = (boundary - a) / (b - a);
            assert_eq!(
                split,
                (boundary - left) / (right - left),
                "axis={axis} boundary={boundary}"
            );
            assert!(float);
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
            input.packing.as_mut().unwrap().float = float;
            let (bytes, _) = super::encode("pickup", input).unwrap();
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
