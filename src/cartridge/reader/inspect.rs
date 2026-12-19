//! DevKit diagnostics. Only copy declarations and costs, never guest text or media.
use super::{Budgets, CartridgeSlot, Pool, Read, Rom, RomError, opus, tracker};
use crate::game::{Game, View};
use serde_json::{Value, json};

/// Inspect one complete stream in a fresh admission domain. No session or Game.
/// Lend the initial logical asset before releasing reservations. The report covers all entries.
pub fn inspect_mesh(
    input: impl Read,
    visit: impl FnOnce(&crate::cartridge::MeshAsset<'_>),
) -> Result<Value, RomError> {
    let budgets = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&budgets);
    slot.read_rom(input, None)?;
    let rom = slot.installed().unwrap();
    let actions = rom.actions()?;
    let mut modes = json!({});
    rom.visit_modes(|mode| {
        modes[mode.id] = mode
            .layouts
            .iter()
            .map(|layout| json!({"seats":layout.players, "teams":layout.team_sizes}))
            .collect();
    })?;

    let meshes: Vec<_> = rom
        .entries()
        .map(|(m, entry, decoded)| {
            let images = m.images.as_ref().map(
                |i| json!({"size": i.size, "layers": i.layers, "rgba8_bytes": i.pixels.len()}),
            );
            let mut item = json!({
                "id": m.id, "stored": entry.stored, "decoded": decoded,
                "compression": if entry.packing.is_some() { "zlib" } else { "none" },
                "packing": entry.packing, "surface": m.has_surface(), "images": images,
                "clips": m.skin.map(|s| json!({
                    "ids": s.clip_ids().collect::<Vec<_>>(),
                    "named": s.named().map(|n| n.collect::<Vec<_>>()),
                    "bindings": s.bindings().collect::<Vec<_>>()
                }))
            });
            if entry.paint != 0 {
                item["material_source"] = json!(entry.paint);
            }
            if let Some(material) = m.material {
                item["material"] = json!(material);
            }
            item
        })
        .collect();
    let mut report_models = None;
    if let Some(table) = &rom.models {
        let mut models = json!({});
        for m in rom.models() {
            let id = meshes[m.first]["id"].as_str().unwrap();
            let mut instances = 0u64;
            let mut channels = 0u64;
            let nodes: Vec<_> = m
                .nodes()
                .map(|n| {
                    instances += n.count as u64;
                    n.sample(|_| {
                        channels += 1;
                        Ok(None)
                    })
                    .expect("validated model channels");
                    json!({
                        "name":n.name, "parent":n.parent.map(|i|i+1), "local":n.local,
                        "first":n.first+1, "count":n.count
                    })
                })
                .collect();
            let rest = u64::from(View::model_work(m)) + instances * u64::from(View::MODEL_PART);
            models[id] = json!({"nodes":nodes,
                "draw_work":{"instances":instances, "channels":channels,
                    "rest": rest, "with_clocks": rest + channels * u64::from(View::MODEL_CHANNEL),
                    "view_budget":Game::WORK_PER_CALL}, "first":m.first+1,"count":m.parts,
                "clips":{"named":m.clips().collect::<Vec<_>>(),"bindings":m.bindings().collect::<Vec<_>>()}});
        }
        report_models = Some(
            json!({"stored":rom.model_stored,"decoded":table.bytes.len(),"compression":"zlib","assets":models}),
        );
    }
    let mesh = meshes.first();
    let mut records = json!({});
    if let Some(scene) = rom.scene()? {
        scene.visit(|r| records[r.id] = json!({"kind":r.kind,"mesh":r.mesh}));
    }
    let compatibility = if actions.is_some() {
        "reader supported; Console not tested"
    } else {
        "inspection only; Console requires an action schema"
    };
    let mut report = json!({
        "structure": "valid", "session": "not checked", "execution": "not run",
        "compatibility": compatibility, "envelope": rom.envelope_version(),
        "manifest": if actions.is_some() { 2 } else { 1 }, "contract": rom.contract_version(),
        "duration_seconds": rom.expected_match_duration().map(|d| d.as_secs()),
        "actions": actions.as_ref().map(|a| a.declarations()),
        "packaged": rom.packaged, "manifest_bytes": rom.manifest.len(),
        "entry": {
            "stored": rom.entry_stored, "decoded": rom.source.len(),
            "compression": if rom.envelope == 1 { "none" } else { "zlib" }
        },
        "resident": budgets.usage(Pool::Resident).live,
        "planned_gpu": budgets.usage(Pool::PlannedGraphics).live,
        "reader_temporary_peak": budgets.usage(Pool::Temporary).peak,
        "mesh": mesh, "scene": {"stored": rom.scene.len(), "decoded": rom.scene.len(), "compression": "none", "records": records},
        "original_sizes": null, "runtime_usage": null, "previews": "unsupported"
    });
    report["modes"] = modes;
    if let Some(models) = report_models {
        report["models"] = models;
    }
    if !rom.atlases.is_empty() {
        report["atlases"] = Value::Array(
            rom.atlases()
                .map(|a| json!({"id":a.id,"size":a.size,"rgba_bytes":a.pixels.len()}))
                .collect(),
        );
    }
    if meshes.len() > 1 {
        report["meshes"] = Value::Array(meshes);
    }
    report["trackers"] = trackers(rom);
    report["streams"] = streams(rom);
    if rom.sample_stored > 0 {
        let mut assets = json!({});
        for s in rom.samples() {
            assets[s.id] = json!({"sample_rate":s.sample_rate,"channels":s.channels,"frames":s.frames,
                "loop":s.loop_frames.map(|r|[r.start,r.end]),"stored":s.stored,
                "decoded_pcm":if s.alias.is_none(){size_of_val(s.pcm)}else{0}});
            if let Some(owner) = s.alias {
                assets[s.id]["alias"] = json!(owner);
            }
        }
        report["samples"] = json!({"stored":rom.sample_stored,"compression":"QOA","decoded_pcm":rom.bank.pcm_bytes(),
            "resident":rom.bank.pcm_bytes()+super::samples::directory_bytes(rom.samples().len()),"assets":assets});
    }
    if let Some(first) = rom.assets().next() {
        visit(&first);
    }
    Ok(report)
}

fn trackers(rom: &Rom<'_>) -> Value {
    let mut assets = json!({});
    if !rom.trackers.is_empty() {
        let mut owners = Vec::new();
        tracker::directory(&mut rom.trackers.as_slice(), |id, index| {
            let i = usize::from(index);
            let (format, stored, decoded) = rom.module_info[i];
            assets[id] = if let Some(owner) = owners.get(i) {
                json!({"format":format, "alias":owner})
            } else {
                owners.push(id);
                json!({"format":format, "stored":stored, "decoded":decoded})
            };
        })
        .expect("validated tracker directory");
    }
    json!({"stored":rom.tracker_stored, "resident":rom.trackers.len(), "compression":"zlib", "assets":assets})
}

fn streams(rom: &Rom<'_>) -> Value {
    let mut bytes = rom.streams.as_slice();
    let mut assets = json!({});
    if !bytes.is_empty() {
        let mut rows = Vec::new();
        opus::directory(&mut bytes, |id, i, usage, range, size| {
            rows.push((id, i, usage, range, size))
        })
        .expect("validated stream directory");
        let mut owners = Vec::new();
        for (id, i, usage, range, size) in rows {
            assets[id] = if let Some((owner, _, _)) = owners.get(i) {
                json!({"alias":owner, "stored":size})
            } else {
                let before = bytes.len();
                let body = opus::payload(&mut bytes).expect("validated stream payload");
                let stream = opus::view(body, usage, range.clone()).expect("validated Opus index");
                owners.push((id, stream.channels, stream.frames));
                json!({"stored":size + before - bytes.len()})
            };
            let (_, channels, frames) = owners[i];
            assets[id]["channels"] = json!(channels);
            assets[id]["sample_rate"] = json!(48000);
            assets[id]["frames"] = json!(frames);
            assets[id]["usage"] = json!(usage);
            assets[id]["loop"] = json!((!range.is_empty()).then_some([range.start, range.end]));
        }
    }
    json!({"stored":rom.stream_stored, "resident":rom.streams.len(), "compression":"Opus", "decoded_pcm":null, "assets":assets})
}
