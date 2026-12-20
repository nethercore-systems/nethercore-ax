//! Convert named cube faces at export. Nothing in this module runs in Game.
use super::{Diagnostic, IMPORT_WORKSPACE, artwork_file, asset_path, gltf};
use crate::cartridge::sky;
use assetc_ibl::Level;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, path::Path};
use toml_edit::Item;

const FACES: [&str; 6] = ["px", "nx", "py", "ny", "pz", "nz"];
pub(super) type Inputs = BTreeMap<String, [String; 6]>;

pub(super) fn parse(item: &Item) -> Result<Inputs, String> {
    let skies = item
        .as_table()
        .filter(|t| !t.is_empty())
        .ok_or("expected named skies")?;
    let mut result = Inputs::new();
    for (id, declaration) in skies {
        let faces = declaration
            .as_table_like()
            .filter(|t| t.len() == 6)
            .ok_or_else(|| format!("skies.{id}: supply px, nx, py, ny, pz and nz PNG paths"))?;
        let mut names = std::array::from_fn(|_| String::new());
        for (key, name) in FACES.into_iter().zip(&mut names) {
            let path = faces
                .get(key)
                .and_then(Item::as_str)
                .filter(|n| asset_path(n, &["png"]))
                .ok_or_else(|| format!("skies.{id}.{key}: use a project-relative PNG path"))?;
            *name = path.to_owned();
        }
        result.insert(id.to_owned(), names);
    }
    Ok(result)
}

#[derive(Default, Debug)]
pub struct SkyReport {
    pub original: usize,
    pub stored: usize,
    pub directory: usize,
    pub pixels: usize,
}

pub(super) fn pack(
    project: &Path,
    inputs: &Inputs,
    remaining: &mut usize,
    output: Option<&mut Vec<u8>>,
) -> Result<SkyReport, Diagnostic> {
    let mut report = SkyReport::default();
    if inputs.is_empty() {
        return Ok(report);
    }
    let mut directory = Vec::new();
    let mut pixels = Vec::new();
    for (id, names) in inputs {
        let mut grid = None;
        let mut faces = std::array::from_fn(|_| Vec::new());
        let workspace = IMPORT_WORKSPACE - report.pixels;
        for (i, path) in names.iter().enumerate() {
            let source = artwork_file(project, path, "sky", *remaining)?;
            *remaining -= source.len();
            report.original += source.len();
            let error =
                |e: &str| Diagnostic::located("skies", Some(id), FACES[i], format!("{path}: {e}"));
            // Two linear mip chains plus the baker's temporary face buffers.
            let face = gltf::png::decode(&source, &mut grid, workspace, workspace / (6 * 4 * 3))
                .map_err(error)?;
            let [side, h] = grid.unwrap();
            if side != h || sky::bytes(side).is_none() {
                return Err(error(
                    "expected square power-of-two sky faces at least 8 pixels across",
                ));
            }
            if face.iter().any(|p| p[3] != 255) {
                return Err(error("sky faces must be opaque"));
            }
            if output.is_some() {
                faces[i] = face;
            }
        }
        let side = grid.unwrap()[0];
        directory.push(id.len() as u8);
        directory.extend_from_slice(id.as_bytes());
        directory.extend_from_slice(&(side as u16).to_le_bytes());
        report.pixels += sky::bytes(side).unwrap();
        if output.is_some() {
            bake(faces, side as usize, &mut pixels);
            debug_assert_eq!(pixels.len(), report.pixels);
        }
    }
    if let Some(block) = output {
        report.directory = directory.len();
        block.extend_from_slice(&(directory.len() as u32).to_le_bytes());
        block.extend(directory);
        block.extend(miniz_oxide::deflate::compress_to_vec_zlib(&pixels, 1));
        block.extend(Sha256::digest(&*block));
        report.stored = block.len();
    }
    Ok(report)
}

fn linear(code: f32) -> f32 {
    let x = code / 255.0;
    if x <= 0.04045 {
        x / 12.92
    } else {
        libm::powf((x + 0.055) / 1.055, 2.4)
    }
}

// Prepare the ordinary source mips for the sampling footprints. The shipped
// levels below are the GGX convolution, not these box-filtered inputs.
fn bake(faces: [Vec<[u8; 4]>; 6], size: usize, out: &mut Vec<u8>) {
    let decode: [_; 256] = std::array::from_fn(|i| linear(i as f32));
    let mid: [_; 255] = std::array::from_fn(|i| linear(i as f32 + 0.5));
    let mut source = vec![Level {
        size,
        faces: faces.map(|face| {
            face.into_iter()
                .map(|p| p.map(|v| decode[v as usize]))
                .collect()
        }),
    }];
    while let Some(prev) = source.last()
        && prev.size > 1
    {
        let size = prev.size / 2;
        let faces = std::array::from_fn(|f| {
            let src = &prev.faces[f];
            (0..size * size)
                .map(|i| {
                    let at = (i / size * prev.size + i % size) * 2;
                    let b = at + prev.size;
                    std::array::from_fn(|c| {
                        (src[at][c] + src[at + 1][c] + src[b][c] + src[b + 1][c]) * 0.25
                    })
                })
                .collect()
        });
        source.push(Level { size, faces });
    }
    for level in assetc_ibl::specular(&source, size, 256) {
        for p in level.faces.into_iter().flatten() {
            out.extend(p.map(|v| mid.partition_point(|&x| x <= v) as u8));
        }
    }
}
