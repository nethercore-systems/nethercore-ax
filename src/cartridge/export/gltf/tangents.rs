//! glTF normal maps use MikkTSpace on the original mesh, before baking node TRS.
use super::mesh;
use bevy_mikktspace::{Geometry, Ops, TangentSpace};
use std::collections::BTreeMap;

// Avoid platform libm differences in ROM bytes.
struct Math;

impl Ops for Math {
    fn sqrt(x: f32) -> f32 {
        libm::sqrtf(x)
    }
    fn acos(x: f32) -> f32 {
        libm::acosf(x)
    }
}

struct Faces<'a> {
    source: &'a mesh::Source,
    normals: &'a [[f32; 3]],
    uv: &'a [[f32; 2]],
    transform: glam::Affine2,
    corners: Vec<[[f32; 4]; 3]>,
}

impl Geometry<Math> for Faces<'_> {
    fn num_faces(&self) -> usize {
        self.source.triangles.len()
    }
    fn num_vertices_of_face(&self, _: usize) -> usize {
        3
    }
    fn position(&self, f: usize, v: usize) -> [f32; 3] {
        self.source.positions[self.source.triangles[f][v] as usize]
    }
    fn normal(&self, f: usize, v: usize) -> [f32; 3] {
        self.normals[self.source.triangles[f][v] as usize]
    }
    fn tex_coord(&self, f: usize, v: usize) -> [f32; 2] {
        let uv = self.uv[self.source.triangles[f][v] as usize];
        // Translation cancels in tangent differences. Adding a large atlas
        // offset here could round neighbouring UVs to the same point.
        self.transform.transform_vector2(uv.into()).to_array()
    }
    fn set_tangent(&mut self, frame: Option<TangentSpace>, f: usize, v: usize) {
        if let Some(frame) = frame {
            // glTF has its texture origin at the top left. Only generated
            // frames need Mikk's bitangent sign converted to that convention.
            let [x, y, z, sign] = frame.tangent_encoded();
            self.corners[f][v] = [x, y, z, -sign];
        }
    }
}

pub(super) fn generate(
    source: &mut mesh::Source,
    normals: &mut Vec<[f32; 3]>,
    surface: &mut mesh::Surface,
    transform: mesh::TextureTransform,
    remaining: &mut usize,
) -> Result<(), String> {
    // Estimate transient space for the pinned generator's topology, groups,
    // three tangent spaces and our corner output. A 225,792-triangle terrain
    // peaked at 108 MiB committed for the whole export on Windows.
    const SCRATCH_PER_FACE: usize = 512;
    if source.triangles.len() > super::super::workspace() / SCRATCH_PER_FACE {
        return Err(
            "tangent generation exceeds import workspace; supply TANGENT or reduce the geometry"
                .into(),
        );
    }
    let mut faces = Faces {
        source,
        normals,
        uv: &surface.uv,
        transform: transform.affine(),
        corners: vec![[[0.; 4]; 3]; source.triangles.len()],
    };
    bevy_mikktspace::generate_tangents(&mut faces)
        .map_err(|_| "cannot derive TANGENT for normalTexture")?;

    // The result is per corner. Most vertices keep one frame. Only a seam
    // needs another complete vertex, even when many faces share that seam.
    let mut splits = BTreeMap::new();
    for (f, corners) in faces.corners.into_iter().enumerate() {
        for (index, frame) in source.triangles[f].iter_mut().zip(corners) {
            if frame[3] == 0. {
                return Err(format!(
                    "triangle {f}: cannot derive TANGENT for normalTexture; check the normal map for collapsed UVs or supply TANGENT"
                ));
            }
            let i = *index as usize;
            let first = surface.tangents[i];
            if first[3] == 0. {
                surface.tangents[i] = frame;
            } else if first != frame {
                let key = (*index, frame.map(f32::to_bits));
                if let Some(&other) = splits.get(&key) {
                    *index = other;
                    continue;
                }
                let stride = if source.skin.is_some() {
                    mesh::SKIN_SURFACE
                } else {
                    mesh::SURFACE
                };
                *remaining = remaining
                    .checked_sub(stride)
                    .ok_or("tangent seams exceed import workspace")?;
                *index = source.positions.len() as u32;
                splits.insert(key, *index);
                source.positions.push(source.positions[i]);
                normals.push(normals[i]);
                surface.uv.push(surface.uv[i]);
                surface.tangents.push(frame);
                if let Some(colors) = &mut surface.colors {
                    colors.push(colors[i]);
                }
                if let Some(skin) = &mut source.skin {
                    skin.duplicate_vertex(i);
                }
            }
        }
    }
    Ok(())
}
