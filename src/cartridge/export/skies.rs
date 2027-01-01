//! Convert named cube faces at export. Nothing in this module runs in Game.
use super::{Diagnostic, artwork_file, asset_path, gltf};
use crate::cartridge::{codec, sky};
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
    pub owner: Option<usize>,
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
    let mut seen = BTreeMap::new();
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
            let sharp = 6 * (side as usize).pow(2);
            let start = pixels.len() - sharp;
            let key =
                (inputs.len() > 1).then(|| (side, Sha256::digest(pixels[start..].as_flattened())));
            // Baking depends only on the sharp RGBA8 faces in order.
            // A hash match is not enough to reuse a previous bake.
            let owner = if let Some(&(i, at)) = key.as_ref().and_then(|key| seen.get(key))
                && pixels[at..at + sharp] == pixels[start..]
            {
                pixels.extend_from_within(at + sharp..at + compiled / 4);
                Some(i)
            } else {
                if let Some(key) = key {
                    seen.insert(key, (report.assets.len(), start));
                }
                bake(side as usize, &mut pixels);
                None
            };
            report.assets.push(SkyCost {
                owner,
                id: id.clone(),
                original: report.original - before,
                compiled,
                faces: names.clone(),
            });
            debug_assert_eq!(pixels.len() * 4, report.pixels);
        }
    }
    if let Some(block) = output {
        report.directory = directory.len();
        block.extend_from_slice(&(directory.len() as u32).to_le_bytes());
        block.extend(&directory);
        let start = block.len();
        let data = pixels.as_flattened_mut();
        codec::frame(block, &[data], true)?;
        plan(&directory).shrink(block, start, &[], data);
        block.extend(Sha256::digest(&*block));
        if let Some((trial, dir, size)) = shared(&report.assets, &directory, data, block.len()) {
            *block = trial;
            report.directory = dir;
            report.pixels = size;
            for asset in &mut report.assets {
                if asset.owner.is_some() {
                    asset.compiled = 0;
                }
            }
        } else {
            for asset in &mut report.assets {
                asset.owner = None;
            }
        }
        report.stored = block.len();
    }
    Ok(report)
}

fn plan(directory: &[u8]) -> codec::pixels::Plan {
    let mut plan = codec::pixels::Plan::default();
    for row in sky::rows(directory) {
        if row.owner.is_some() {
            continue;
        }
        let mut side = row.side;
        let mut at = row.offset;
        while side >= 4 {
            for _ in 0..6 {
                plan.push(at, [side; 2]);
                at += (side as usize).pow(2) * 4;
            }
            side /= 2;
        }
    }
    plan
}

// Keep the ordinary compressed block. Reuse its original pixel workspace
// to compare a second encoding with only one mip chain per owner.
fn shared(
    assets: &[SkyCost],
    plain: &[u8],
    pixels: &mut [u8],
    cap: usize,
) -> Option<(Vec<u8>, usize, usize)> {
    if !assets.iter().any(|r| r.owner.is_some()) {
        return None;
    }
    let len = 5 + plain.len() + 4 * assets.len();
    let room = cap
        .checked_sub(len + 4 + 32 + 1)?
        .min(crate::cartridge::MAX_PACKAGED_BYTES);
    let mut dir = Vec::new();
    dir.try_reserve_exact(len).ok()?;
    dir.push(0);
    dir.extend(u32::try_from(assets.len()).ok()?.to_le_bytes());
    let mut total = 0usize;
    for (asset, (_, side)) in assets.iter().zip(sky::entries(plain)) {
        if let Some(owner) = asset.owner {
            dir.extend(0u16.to_le_bytes());
            dir.extend(u32::try_from(owner).ok()?.to_le_bytes());
        } else {
            dir.extend((side as u16).to_le_bytes());
            dir.extend(u32::try_from(total).ok()?.to_le_bytes());
            total += asset.compiled;
        }
    }
    // Many tiny, distinct cubes and just one repeat could make the
    // larger directory cost more resident memory than the omitted pixels.
    if len + total > plain.len() + pixels.len() {
        return None;
    }
    for asset in assets {
        dir.push(asset.id.len() as u8);
        dir.extend(asset.id.as_bytes());
    }
    let mut at = 0;
    for ((asset, (id, side)), row) in assets.iter().zip(sky::entries(plain)).zip(sky::rows(&dir)) {
        if (row.id, row.side, row.owner) != (id, side, asset.owner) {
            return None;
        }
        let end = at + asset.compiled;
        if row.owner.is_none() {
            pixels.copy_within(at..end, row.offset);
        } else if pixels[at..end] != pixels[row.offset..row.offset + asset.compiled] {
            return None;
        }
        at = end;
    }
    if at != pixels.len() {
        return None;
    }
    let frame = plan(&dir).below(&pixels[..total], room)?;
    let mut trial = Vec::new();
    trial.try_reserve_exact(len + 36 + frame.len()).ok()?;
    trial.extend(u32::try_from(len).ok()?.to_le_bytes());
    trial.extend(&dir);
    trial.extend(frame);
    trial.extend(Sha256::digest(&trial));
    let decoded = sky::plan(&trial, |_| false).ok()?;
    if decoded.pixels != total || decoded.directory != dir || trial.len() >= cap {
        return None;
    }
    Some((trial, dir.len(), total))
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
