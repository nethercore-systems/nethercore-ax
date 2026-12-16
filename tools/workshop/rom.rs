//! Only display data crosses into Workshop. Keep the path and content pin in the host.
use super::{
    App, Budgets, Mesh, MeshRenderer, Pool, Reservation, Result, Vec3, charge_native, surface, w,
};
use ax_bench::cartridge::StaticMesh;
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

fn lines(v: &Value) -> Vec<String> {
    let mut rows = vec![
        format!(
            "Structure: {}   Session: {}   Execution: {}",
            v["structure"].as_str().unwrap(),
            v["session"].as_str().unwrap(),
            v["execution"].as_str().unwrap()
        ),
        v["compatibility"]
            .as_str()
            .unwrap()
            .replace("Player", "Console"),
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
    for (id, layouts) in v["modes"].as_object().unwrap() {
        rows.push(format!("Mode: {id}"));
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
    for name in ["entry", "mesh", "scene", "trackers", "streams"] {
        let block = &v[name];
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
        for key in ["packing", "images", "clips"] {
            if !block[key].is_null() {
                rows.push(format!("  {key}: {}", block[key]));
            }
        }
        if block["surface"] == true {
            rows.push("  Surface: vertex colors / Game material settings unavailable".into());
        }
        if !block["clips"].is_null() {
            rows.push("  Two poses per clip. Continuous playback unavailable.".into());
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
            rows.push("  Audio preview and decoded PCM size unavailable".into());
            for (id, asset) in assets {
                rows.push(format!("  {id}: {asset}"));
            }
        }
    }
    rows
}

impl App {
    pub(super) fn inspect(
        &mut self,
        path: &Path,
        visit: impl FnOnce(&StaticMesh<'_>),
    ) -> Result<()> {
        self.rom = None;
        let s = &self.state;
        for key in [
            "capture", "confirm", "request", "example", "source", "romLine", "model", "pose",
            "layer",
        ] {
            s.set(key, Nil)?;
        }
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
        s.set(
            "layers",
            report["mesh"]["images"]["layers"].as_u64().unwrap_or(0),
        )?;
        s.set(
            "poses",
            report["mesh"]["clips"]["ids"]
                .as_array()
                .map_or(0, |ids| ids.len() * 2),
        )?;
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
    pub renderer: MeshRenderer,
    pub mesh: Mesh,
    pub poses: Vec<Vec<[f32; 16]>>,
    pub fit: super::Fit,
    _gpu: Reservation<'a>,
    _cpu: Reservation<'a>,
}

impl<'a> Model<'a> {
    pub fn load(
        device: &w::Device,
        queue: &w::Queue,
        usage: w::TextureUsages,
        budgets: &'a Budgets,
        m: &StaticMesh<'_>,
    ) -> Result<Self> {
        // Geometry alone must fit before walking it. Upload owns the full padded reservation.
        if m.geometry().len() > budgets.remaining(Pool::Temporary) {
            return Err("mesh_staging".into());
        }
        let gpu = budgets
            .reserve(Pool::PlannedGraphics, m.planned_graphics())
            .map_err(|_| "graphics budget")?;
        let count = m.skin.map_or(0, |s| s.joint_count() * s.clip_count() * 2);
        let cpu = budgets
            .reserve(Pool::Resident, count * 64)
            .map_err(|_| "pose budget")?;
        let mut poses = Vec::new();
        let [lo, hi] = m.bounds.map(Vec3::from);
        let mut arithmetic_extent = lo.abs().max(hi.abs());
        if let Some(skin) = m.skin {
            arithmetic_extent = Vec3::ZERO;
            let mut names = skin.named();
            for i in 0..skin.clip_count() {
                for t in [
                    0.,
                    names.as_mut().map_or(0.5, |n| n.next().unwrap().1 * 0.5),
                ] {
                    let mut pose = vec![[0.; 16]; skin.joint_count()];
                    skin.sample_clip(i, Some(t), &mut pose)?;
                    // Check every joint, including intermediates that cancel in the blend.
                    let [_, extent] = surface::pose_bounds(m.bounds, &pose)?;
                    arithmetic_extent = arithmetic_extent.max(extent.into());
                    poses.push(pose);
                }
            }
        }
        let mut fit = super::Fit::new(m.displayed_bounds(&poses, budgets)?);
        fit.extent = arithmetic_extent;
        if !fit.radius.is_normal() || !fit.center.is_finite() || !(1. / fit.radius).is_finite() {
            return Err("mesh scale".into());
        }
        let (renderer, mesh, _stage, _) = surface::upload(device, queue, m, budgets, usage, None)?;
        queue.submit([]);
        surface::drain(device)?;
        Ok(Self {
            renderer,
            mesh,
            poses,
            fit,
            _gpu: gpu,
            _cpu: cpu,
        })
    }
}
