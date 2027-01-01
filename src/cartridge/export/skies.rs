//! Convert named cube faces at export. Nothing in this module runs in Game.
use super::{Diagnostic, artwork_file, asset_path, gltf};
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
    pub(super) assets: Vec<SkyCost>,
}

#[derive(Debug)]
pub(super) struct SkyCost {
    pub id: String,
    pub original: usize,
    pub compiled: usize,
    pub faces: [String; 6],
}

pub(super) fn pack(
    project: &Path,
    inputs: &Inputs,
    limit: usize,
    output: Option<&mut Vec<u8>>,
) -> Result<SkyReport, Diagnostic> {
    let mut report = SkyReport::default();
    if inputs.is_empty() {
        return Ok(report);
    }
    let memory = super::workspace();
    let mut directory = Vec::new();
    // The sharp level already holds every decoded face. Reuse its range for
    // repeated paths, including references from later skies in the same ROM.
    let mut sources = BTreeMap::<&str, (u32, usize)>::new();
    let mut pixels = Vec::new();
    for (id, names) in inputs {
        let mut grid = None;
        let before = report.original;
        let workspace = memory.saturating_sub(report.pixels);
        // Two linear mip chains plus the baker's temporary face buffers.
        let face_limit = (workspace / (6 * 4 * 3)).min(super::RESIDENT_BYTES / 6);
        for (i, path) in names.iter().enumerate() {
            let error =
                |e: &str| Diagnostic::located("skies", Some(id), FACES[i], format!("{path}: {e}"));
            if let Some(&(side, start)) = sources.get(path.as_str()) {
                gltf::png::validate_grid([side; 2], &mut grid).map_err(error)?;
                let count = (side as usize).pow(2);
                if count * 4 > face_limit {
                    return Err(error(
                        "empty or oversized PNG decode; reduce image dimensions",
                    ));
                }
                if output.is_some() {
                    pixels.extend_from_within(start..start + count);
                }
                continue;
            }
            let source = artwork_file(project, path, "sky", limit)?;
            report.original += source.len();
            let face = gltf::png::decode(&source, &mut grid, workspace, face_limit)
                .map_err(|why| error(&why))?;
            let [side, h] = grid.unwrap();
            if side != h || sky::bytes(side).is_none() {
                return Err(error(
                    "expected square power-of-two sky faces at least 8 pixels across",
                ));
            }
            if face.iter().any(|p| p[3] != 255) {
                return Err(error("sky faces must be opaque"));
            }
            sources.insert(path, (side, pixels.len()));
            if output.is_some() {
                pixels.extend(face);
            }
        }
        let side = grid.unwrap()[0];
        directory.push(id.len() as u8);
        directory.extend_from_slice(id.as_bytes());
        directory.extend_from_slice(&(side as u16).to_le_bytes());
        let compiled = sky::bytes(side).unwrap();
        report.pixels += compiled;
        if output.is_some() {
            report.assets.push(SkyCost {
                id: id.clone(),
                original: report.original - before,
                compiled,
                faces: names.clone(),
            });
            bake(side as usize, &mut pixels);
            debug_assert_eq!(pixels.len() * 4, report.pixels);
        }
    }
    if let Some(block) = output {
        report.directory = directory.len();
        block.extend_from_slice(&(directory.len() as u32).to_le_bytes());
        block.extend(directory);
        let mut plan = super::super::codec::pixels::Plan::default();
        let mut at = 0;
        for (_, mut side) in sky::entries(&block[4..]) {
            while side >= 4 {
                for _ in 0..6 {
                    plan.push(at, [side; 2]);
                    at += (side as usize).pow(2) * 4;
                }
                side /= 2;
            }
        }
        let start = block.len();
        super::super::codec::frame(block, &[pixels.as_flattened()], true)?;
        plan.shrink(block, start, &[], pixels.as_flattened());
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
fn bake(size: usize, out: &mut Vec<[u8; 4]>) {
    let decode: [_; 256] = std::array::from_fn(|i| linear(i as f32));
    let mid: [_; 255] = std::array::from_fn(|i| linear(i as f32 + 0.5));
    let area = size * size;
    let sharp = &out[out.len() - 6 * area..];
    let mut source = vec![Level {
        size,
        faces: std::array::from_fn(|i| {
            sharp[i * area..(i + 1) * area]
                .iter()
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
    for level in assetc_ibl::specular(&source, size, 256).into_iter().skip(1) {
        for p in level.faces.into_iter().flatten() {
            out.push(p.map(|v| mid.partition_point(|&x| x <= v) as u8));
        }
    }
}
