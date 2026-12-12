//! Unpacked development mesh. Inspect the acquired bytes in place before
//! reserving destinations. The installed copy uses the same immutable views.
use super::valid_id;
use robust::{Coord, orient2d};
use sha2::{Digest, Sha256};

const STRIDE: usize = 12;
const HEADER: usize = 37;
pub(super) const CHECKSUM: usize = 32;

pub struct StaticMesh<'a> {
    pub id: &'a str,
    pub bounds: [[f32; 3]; 2],
    data: &'a [u8],
    vertex_bytes: usize,
}

pub(super) fn point(bytes: &[u8]) -> [f32; 3] {
    std::array::from_fn(|i| f32::from_le_bytes(bytes[i * 4..][..4].try_into().unwrap()))
}

impl<'a> StaticMesh<'a> {
    pub fn positions(&self) -> impl ExactSizeIterator<Item = [f32; 3]> + '_ {
        self.data[..self.vertex_bytes]
            .chunks_exact(STRIDE)
            .map(point)
    }

    pub fn indices(&self) -> impl ExactSizeIterator<Item = u32> + '_ {
        self.data[self.vertex_bytes..]
            .chunks_exact(4)
            .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
    }

    /// Contiguous LE position and index buffers, without metadata.
    pub fn geometry(&self) -> &'a [u8] {
        self.data
    }

    pub(super) fn layout(bytes: &'a [u8]) -> Result<Self, &'static str> {
        let (header, rest) = bytes
            .split_first_chunk::<HEADER>()
            .ok_or("short mesh header")?;
        if header[..2] != 1u16.to_le_bytes() || header[2..4] != (STRIDE as u16).to_le_bytes() {
            return Err("unsupported mesh version or stride");
        }
        let (name, data) = rest
            .split_at_checked(usize::from(header[36]))
            .ok_or("short mesh ID")?;
        let id = std::str::from_utf8(name)
            .ok()
            .filter(|id| valid_id(id))
            .ok_or("invalid mesh ID")?;
        let v = u32::from_le_bytes(header[4..8].try_into().unwrap()) as usize;
        let i = u32::from_le_bytes(header[8..12].try_into().unwrap()) as usize;
        if v < 3
            || v > data.len() / STRIDE
            || i == 0
            || !i.is_multiple_of(3)
            || i.checked_mul(4) != Some(data.len() - v * STRIDE)
        {
            return Err("invalid mesh counts or length");
        }
        Ok(Self {
            id,
            bounds: [point(&header[12..]), point(&header[24..])],
            data,
            vertex_bytes: v * STRIDE,
        })
    }
}

pub(super) fn bounds(
    points: impl Iterator<Item = [f32; 3]>,
) -> Result<[[f32; 3]; 2], &'static str> {
    let mut min = [f32::INFINITY; 3];
    let mut max = [f32::NEG_INFINITY; 3];
    for p in points {
        for axis in 0..3 {
            if !p[axis].is_finite() {
                return Err("non-finite mesh position");
            }
            min[axis] = min[axis].min(p[axis]);
            max[axis] = max[axis].max(p[axis]);
        }
    }
    Ok([min, max])
}

// Fixed work space only: borrowed layout, extrema, face and checksum state.
pub(super) const SCRATCH: usize = size_of::<StaticMesh>()
    + size_of::<[[f32; 3]; 2]>()
    + size_of::<[Coord<f64>; 3]>()
    // robust 1.2.0 orient2dadapt: B, three U expansions, C1, C2 and D.
    + size_of::<[f64; 4 + 3 * 4 + 8 + 12 + 16]>()
    + size_of::<Sha256>()
    + CHECKSUM;

pub(super) fn validate(bytes: &[u8]) -> Result<usize, &'static str> {
    let mesh = StaticMesh::layout(bytes)?;
    if mesh.bounds != bounds(mesh.positions())? {
        return Err("invalid mesh bounds");
    }
    let mut indices = mesh.indices();
    while indices.len() != 0 {
        let mut face = [Coord { x: 0.0, y: 0.0 }; 3];
        for p in &mut face {
            let index = indices.next().unwrap() as usize;
            if index >= mesh.positions().len() {
                return Err("mesh index out of range");
            }
            let [x, y, _] = point(&mesh.data[index * STRIDE..]);
            *p = Coord {
                x: f64::from(x),
                y: f64::from(y),
            };
        }
        // Widening alone can lose the sign when edge differences cancel.
        // Use the adaptive sign on the original XY coordinates, not rounded edges.
        let [a, b, c] = face;
        if orient2d(a, b, c) <= 0.0 {
            return Err("expected nondegenerate CCW mesh face");
        }
    }
    Ok(mesh.data.len())
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Source {
    pub positions: Vec<[f32; 3]>,
    pub triangles: Vec<[u32; 3]>,
}

pub(super) fn json(source: &str) -> Result<Source, String> {
    // Serde also accepts a positional array for a struct. Require named fields.
    if !source.trim_start().starts_with('{') {
        return Err("mesh.json: expected an object".into());
    }
    serde_json::from_str(source).map_err(|e| {
        format!(
            "mesh.json:{}: expected XYZ positions and indexed triangles",
            e.line()
        )
    })
}

pub(super) fn encode(id: &str, source: Source) -> Result<(Vec<u8>, usize), &'static str> {
    let Source {
        positions,
        triangles,
    } = source;
    let mut bytes = Vec::new();
    bytes.extend(1u16.to_le_bytes());
    bytes.extend((STRIDE as u16).to_le_bytes());
    for count in [positions.len(), triangles.as_flattened().len()] {
        bytes.extend(
            u32::try_from(count)
                .map_err(|_| "count exceeds u32")?
                .to_le_bytes(),
        );
    }
    for p in bounds(positions.iter().copied())? {
        bytes.extend(p.into_iter().flat_map(f32::to_le_bytes));
    }
    bytes.push(id.len() as u8);
    bytes.extend_from_slice(id.as_bytes());
    bytes.extend(positions.into_iter().flatten().flat_map(f32::to_le_bytes));
    bytes.extend(triangles.into_iter().flatten().flat_map(u32::to_le_bytes));
    let upload = validate(&bytes)?;
    bytes.extend(Sha256::digest(&bytes));
    Ok((bytes, upload))
}
