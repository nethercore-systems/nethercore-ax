//! Only display data crosses into Workshop. Keep the path and content pin in the host.
use super::{
    App, Budgets, Placement, Pool, Reservation, Result, Vec3, charge_native, placement, surface, w,
};
use ax_core::cartridge::MeshAsset;
use mlua::Nil;
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    rc::Rc,
};

pub(super) struct Inspection {
    pub path: PathBuf,
    pub hash: [u8; 32],
    _rows: Rc<Vec<String>>,
}

fn meshes(v: &Value) -> &[Value] {
    // Multi-mesh reports also carry the first entry under the legacy key.
    match v["meshes"].as_array() {
        Some(all) => all,
        None if v["mesh"].is_null() => &[],
        None => std::slice::from_ref(&v["mesh"]),
    }
}

fn lines(v: &Value) -> Vec<String> {
    let mut rows = vec![
        format!(
            "Structure: {}   Session: {}   Execution: {}",
            v["structure"].as_str().unwrap(),
            v["session"].as_str().unwrap(),
            v["execution"].as_str().unwrap()
        ),
        v["compatibility"].as_str().unwrap().to_owned(),
        format!(
            "Envelope {}   Manifest {}   Contract {}",
            v["envelope"], v["manifest"], v["contract"]
        ),
        format!(
            "Duration: {}",
            v["duration_seconds"]
                .as_u64()
                .map_or_else(|| "not declared".into(), |d| format!("{d} s"))
        ),
        format!(
            "Bytes   Packaged {}   Manifest {}",
            v["packaged"], v["manifest_bytes"]
        ),
        format!(
            "Reader: resident {}   temporary peak {}   planned GPU {}",
            v["resident"], v["reader_temporary_peak"], v["planned_gpu"]
        ),
        "Original sizes and runtime use unavailable".into(),
    ];
    if let Some(title) = v["title"].as_str() {
        // Bound the label copied into the UI just like the filename.
        rows.insert(0, format!("Title   {title:.64}"));
    }
    for (id, layouts) in v["modes"].as_object().unwrap() {
        let limits = &v["player_limits"][id];
        rows.push(format!(
            "Mode: {id}   Local {}   Total {}",
            limits["max_local_players"], limits["max_total_players"]
        ));
        for layout in layouts.as_array().unwrap() {
            rows.push(format!(
                "  Seats {}   Teams {}",
                layout["seats"], layout["teams"]
            ));
        }
    }
    match v["actions"].as_array() {
        None => rows.push("Action schema missing".into()),
        Some(actions) if actions.is_empty() => rows.push("No actions".into()),
        Some(actions) => {
            for action in actions {
                rows.push(format!(
                    "Action: {} / {}",
                    action[0].as_str().unwrap(),
                    action[1].as_str().unwrap()
                ));
            }
        }
    }
    if let Some(atlases) = v["atlases"].as_array() {
        for a in atlases {
            rows.push(format!(
                "Atlas {} / {} x {}   RGBA bytes {}",
                a["id"], a["size"][0], a["size"][1], a["rgba_bytes"]
            ));
        }
    }
    let blocks = [("entry", &v["entry"])]
        .into_iter()
        .chain(meshes(v).iter().map(|mesh| ("mesh", mesh)))
        .chain(["models", "scene", "trackers", "streams", "samples"].map(|name| (name, &v[name])));
    for (name, block) in blocks {
        if block.is_null() || block["stored"] == 0 {
            continue;
        }
        let size = if block["decoded"].is_null() {
            "resident"
        } else {
            "decoded"
        };
        rows.push(format!(
            "{name} {} / {}   stored {}   {size} {}",
            block["id"].as_str().unwrap_or(""),
            block["compression"].as_str().unwrap(),
            block["stored"],
            block[size]
        ));
        match block["storage"].as_str() {
            Some("group" | "predicted") => rows.push("  Includes the shared mesh frame".into()),
            Some("member") => rows.push("  Body stored in the shared mesh frame".into()),
            Some("alias") => rows.push(format!(
                "  Reuses the body of part {}",
                block["body_source"]
            )),
            _ => (),
        }
        for key in ["packing", "images"] {
            if !block[key].is_null() {
                rows.push(format!("  {key}: {}", block[key]));
            }
        }
        if let Some(m) = block["material"].as_object() {
            let sides = if m["double_sided"] == true {
                "two-sided"
            } else {
                "front only"
            };
            let filter = if m["linear"] == true {
                "linear"
            } else {
                "nearest"
            };
            rows.push(format!("  Material {sides} / base {}", m["base"]));
            rows.push(format!(
                "  Roughness {} / metal {}",
                m["roughness"], m["metallic"]
            ));
            rows.push(format!("  Emissive RGB {}", m["emissive"]));
            if let Some(scale) = m.get("normal_scale") {
                rows.push(format!("  Normal scale {scale}"));
            }
            if let Some(strength) = m.get("occlusion_strength") {
                rows.push(format!("  Occlusion strength {strength}"));
            }
            if let Some(s) = m.get("specular") {
                rows.push(format!(
                    "  Specular RGB {} / layer {}",
                    s["color"], s["color_map"]
                ));
                rows.push(format!("  Strength {} / layer {}", s["factor"], s["map"]));
            }
            if let Some(t) = m.get("transmission") {
                rows.push(format!(
                    "  Transmission {} / layer {}",
                    t["factor"], t["map"]
                ));
            }
            if !block["images"].is_null() {
                rows.push(format!(
                    "  Layers (base/ORM/normal/emissive) {} / {filter}",
                    m["maps"]
                ));
            }
        } else if block["surface"] == true {
            rows.push("  Surface: vertex colors / Game material settings unavailable".into());
        }
        let clips = &block["clips"];
        if let Some(ids) = clips["ids"].as_array() {
            for (i, id) in ids.iter().enumerate() {
                let id = id.as_str().unwrap();
                if let Some(binding) = clips["bindings"][i].as_str() {
                    let named = &clips["named"][i];
                    rows.push(format!(
                        "  {id}   {binding}   {} s   {}",
                        named[1], named[0]
                    ));
                } else {
                    rows.push(format!("  Clip {id}"));
                }
            }
            if ids.is_empty() {
                rows.push("  Rest pose. No animation clips.".into());
            } else {
                rows.push("  Two poses per clip. Continuous playback unavailable.".into());
            }
        }
        if let Some(records) = block["records"].as_object() {
            rows.push("  Scene preview unavailable. Records only.".into());
            for (id, record) in records {
                rows.push(format!(
                    "  {id}: {} / mesh {}",
                    record["kind"], record["mesh"]
                ));
            }
        }
        if let Some(assets) = block["assets"].as_object() {
            if name == "samples" {
                rows.push(format!(
                    "  Decoded PCM {} bytes / Audio preview unavailable",
                    block["decoded_pcm"]
                ));
                for (id, asset) in assets {
                    let channels = if asset["channels"] == 1 {
                        "mono"
                    } else {
                        "stereo"
                    };
                    rows.push(format!(
                        "  {id} / {} Hz {channels} / {} frames",
                        asset["sample_rate"], asset["frames"]
                    ));
                    let owner = match asset["alias"].as_str() {
                        Some(other) => format!("shares PCM with {other}"),
                        None => format!("PCM {} bytes", asset["decoded_pcm"]),
                    };
                    rows.push(format!("    Stored {} bytes / {owner}", asset["stored"]));
                    if let Some(range) = asset["loop"].as_array() {
                        rows.push(format!("    Loop {} to {} (exclusive)", range[0], range[1]));
                    }
                }
            } else {
                if matches!(name, "streams" | "trackers") {
                    rows.push("  Audio preview and decoded PCM size unavailable".into());
                }
                for (id, asset) in assets {
                    rows.push(format!("  {id}: {asset}"));
                }
            }
        }
    }
    rows
}

impl App {
    // A drop starts a new report. A selection replaces just the preview, not the pager.
    pub(super) fn preview<T>(
        &mut self,
        drop_path: Option<&Path>,
        load: impl FnOnce(&MeshAsset<'_>) -> Result<T>,
    ) -> Result<Option<T>> {
        let s = self.state.clone();
        let mut preview = None;
        let visit = |m: &MeshAsset<'_>| {
            let first = &m.parts[0];
            let layers = first.images.filter(|_| !m.is_model).map_or(0, |i| i.layers);
            let poses = first.skin.map_or(0, |skin| skin.clip_count() * 2);
            preview = Some((m.id.to_owned(), layers, poses, load(m)));
        };
        let result = if let Some(path) = drop_path {
            self.inspect(path, visit)
        } else {
            s.set("request", Nil)?;
            let rom = self.rom.as_ref().ok_or("Drop a ROM first")?;
            let index = s.get::<usize>("romIndex")?;
            crate::devkit::preview_mesh(&rom.path, &rom.hash, index - 1, visit).map_err(Into::into)
        };
        if let Err(e) = result {
            self.rom = None;
            s.set("showMesh", false)?;
            s.set("romLine", Nil)?;
            s.set("focus", "back")?;
            s.set("message", e.to_string())?;
            return Ok(None);
        }
        let Some((id, layers, poses, model)) = preview else {
            return Ok(None);
        };
        s.set("romMesh", id)?;
        match model {
            Ok(model) => {
                s.set("layers", layers)?;
                s.set("poses", poses)?;
                s.set("model", true)?;
                Ok(Some(model))
            }
            Err(e) => {
                s.set("showMesh", false)?;
                s.set("message", format!("Preview unavailable: {e}"))?;
                Ok(None)
            }
        }
    }

    pub(super) fn inspect(
        &mut self,
        path: &Path,
        visit: impl FnOnce(&MeshAsset<'_>),
    ) -> Result<()> {
        self.rom = None;
        self.entry = None;
        let s = &self.state;
        for key in [
            "capture", "confirm", "request", "example", "source", "romLine", "model", "pose",
            "layer", "romMesh", "romCount", "romIndex", "showMesh",
        ] {
            s.set(key, Nil)?;
        }
        s.set("layers", 0)?;
        s.set("poses", 0)?;
        s.set("panel", "rom")?;
        s.set("focus", "back")?;
        s.set("message", "")?;
        s.set(
            "romName",
            path.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .chars()
                .take(64)
                .collect::<String>(),
        )?;
        let (report, hash) = crate::devkit::inspect(path, visit)?;
        let count = meshes(&report).chunk_by(|a, b| a["id"] == b["id"]).count();
        s.set("romCount", count)?;
        // Inspecting a drop never runs Texture code. Mesh browsing would
        // show the imported paint without the generated placement finishes.
        if report["material_block"]["generation"].is_null() {
            s.set("romIndex", 1)?;
        }
        // A legal manifest can have 256 x 64 layouts. Copy only visible rows to the metered VM.
        let rows = Rc::new(lines(&report));
        let weak = Rc::downgrade(&rows);
        self.vm.run(|lua| {
            s.set(
                "romLine",
                lua.create_function(move |lua, i: usize| {
                    charge_native(lua, 1)?;
                    let Some(rows) = weak.upgrade() else {
                        return Ok(None);
                    };
                    rows.get(i).map(|text| lua.create_string(text)).transpose()
                })?,
            )
        })?;
        self.rom = Some(Inspection {
            path: path.to_owned(),
            hash,
            _rows: rows,
        });
        Ok(())
    }
}

pub(super) struct Model<'a> {
    pub placement: Placement<'a>,
    pub poses: Vec<Vec<[f32; 16]>>,
    _cpu: Reservation<'a>,
}

impl<'a> Model<'a> {
    pub fn load(
        device: &w::Device,
        queue: &w::Queue,
        usage: w::TextureUsages,
        budgets: &'a Budgets,
        asset: &MeshAsset<'_>,
    ) -> Result<Self> {
        let m = &asset.parts[0];
        // Geometry alone must fit before walking it. Upload also admits padded image rows.
        if asset
            .parts
            .iter()
            .any(|part| part.geometry().len() > budgets.remaining(Pool::Temporary))
        {
            return Err("mesh_staging".into());
        }
        let count = m
            .skin
            .map_or(0, |s| s.joint_count() * (s.clip_count() * 2).max(1));
        let cpu = budgets
            .reserve(Pool::Resident, count * 64)
            .map_err(|_| "pose budget")?;
        let mut poses = Vec::new();
        let mut arithmetic_extent = Vec3::ZERO;
        if let Some(skin) = m.skin {
            let extent = asset
                .parts
                .iter()
                .flat_map(|part| part.bounds)
                .fold(Vec3::ZERO, |extent, p| extent.max(Vec3::from(p).abs()));
            let bounds = [(-extent).to_array(), extent.to_array()];
            let mut names = skin.named();
            for frame in 0..(skin.clip_count() * 2).max(1) {
                let t = if skin.clip_count() == 0 {
                    None
                } else if frame % 2 == 0 {
                    Some(0.)
                } else {
                    Some(names.as_mut().map_or(0.5, |n| n.next().unwrap().1 * 0.5))
                };
                let mut pose = vec![[0.; 16]; skin.joint_count()];
                skin.sample_clip(frame / 2, t, &mut pose)?;
                // Check every joint, including intermediates that cancel in the blend.
                let [_, extent] = surface::pose_bounds(bounds, &pose)?;
                arithmetic_extent = arithmetic_extent.max(extent.into());
                poses.push(pose);
            }
        }
        let mut placement = placement(
            device,
            queue,
            usage,
            budgets,
            asset,
            ax_graphics::Skinning::Animated,
        )?;
        let fit = if asset.is_model && m.skin.is_none() {
            None
        } else {
            let mut lo = Vec3::splat(f32::INFINITY);
            let mut hi = Vec3::splat(f32::NEG_INFINITY);
            // Fit the occupied geometry, including every attachment at each
            // sampled time. Scan a linked part's vertices only once.
            let mut bounds = vec![None; asset.parts.len()];
            for group in &placement.groups {
                for i in group.parts.clone() {
                    let [a, b] = if let Some(pair) = bounds[i] {
                        pair
                    } else {
                        let sample = if group.joint.is_some() {
                            &[][..]
                        } else {
                            &poses
                        };
                        let pair = asset.parts[i]
                            .displayed_bounds(sample, budgets)?
                            .map(Vec3::from);
                        bounds[i] = Some(pair);
                        pair
                    };
                    if let Some(joint) = group.joint {
                        for pose in &poses {
                            let m = glam::Mat4::from_cols_array(&pose[joint]);
                            let center = m.transform_point3((a + b) * 0.5);
                            let radius = m.abs().transform_vector3((b - a) * 0.5);
                            lo = lo.min(center - radius);
                            hi = hi.max(center + radius);
                        }
                    } else {
                        lo = lo.min(a);
                        hi = hi.max(b);
                    }
                }
            }
            let mut fit = super::Fit::new([lo.to_array(), hi.to_array()]);
            fit.extent = fit.extent.max(arithmetic_extent);
            Some(fit)
        };
        if let Some(fit) = fit {
            placement.fit = fit;
        }
        let fit = &placement.fit;
        if !fit.radius.is_normal() || !fit.center.is_finite() || !(1. / fit.radius).is_finite() {
            return Err("mesh scale".into());
        }
        Ok(Self {
            placement,
            poses,
            _cpu: cpu,
        })
    }
}
