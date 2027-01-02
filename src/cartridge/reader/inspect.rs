//! Structural checks and DevKit diagnostics.
use super::{Budgets, CartridgeSlot, Pool, Read, Recipes, Rom, RomError, opus, resident_error};
use crate::cartridge::budget::READER_TEMPORARY;
use crate::game::{Context, Game, View};
use serde_json::{Value, json};

/// Native evidence only. Planned costs include the declared generated outputs,
/// even though this check never runs a generator or creates a graphics device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Structure {
    pub envelope_version: u16,
    pub manifest_version: u16,
    pub has_actions: bool,
    pub packaged_bytes: usize,
    pub planned_resident_bytes: usize,
    pub planned_graphics_bytes: usize,
    /// Distinct jobs whose archive and code still need isolated checks.
    /// Only full admission generates the layers and checks their digests.
    pub deferred_texture_jobs: usize,
}

/// Check one bounded package with this revision's native reader and limits.
/// No compiler setup, Luau, worker process, session or GPU is required.
/// AX checks the recipe directory and references while leaving its archive opaque.
/// Success grants no permission to play. Use [`RomError::is_host_error`] to
/// distinguish unavailable host resources or input from an invalid cartridge.
pub fn check_structure(input: impl Read) -> Result<Structure, RomError> {
    let budgets = Budgets::new(READER_TEMPORARY);
    let mut slot = CartridgeSlot::new(&budgets);
    slot.read_input(input, None, Recipes::Defer)?;
    let rom = slot.installed().unwrap();
    let (deferred_texture_jobs, generated) = rom
        .materials
        .as_ref()
        .map_or((0, 0), |m| (m.plan.recipe_jobs, m.plan.generated_resident));
    // Keep the complete native installation charged while applying the
    // exporter's planned batch cost. Do not allocate the pixel buffers.
    let _outputs = budgets
        .reserve(Pool::Resident, generated)
        .map_err(resident_error)?;
    Ok(Structure {
        envelope_version: rom.envelope_version(),
        manifest_version: rom.manifest_version(),
        has_actions: rom.has_actions(),
        packaged_bytes: rom.packaged,
        planned_resident_bytes: budgets.usage(Pool::Resident).live,
        planned_graphics_bytes: budgets.usage(Pool::PlannedGraphics).live,
        deferred_texture_jobs,
    })
}

/// Admit a session against a bounded cartridge and return the mode local limit.
/// Deferred recipes run no generator or compiler and this does not build an inspection report.
pub fn session_local_limit(input: impl Read, context: &Context) -> Result<usize, RomError> {
    let budgets = Budgets::new(READER_TEMPORARY);
    let mut slot = CartridgeSlot::new(&budgets);
    slot.read_input(input, Some(context), Recipes::Defer)?;
    let rom = slot.installed().unwrap();
    let schema = rom
        .actions()?
        .ok_or_else(|| super::invalid(0, "missing action schema"))?;
    rom.local_player_limit(&context.mode, &schema)
}

fn recipes_error(at: usize) -> RomError {
    RomError(
        at,
        "texture compiler stopped".into(),
        "check host resources",
        super::Cause::Host,
    )
}

pub(super) fn recipes(bytes: &[u8], at: usize) -> Result<Value, RomError> {
    let report = crate::game::inspect_recipes(bytes).map_err(|e| match e {
        crate::game::Fault::Invalid(why) => {
            RomError(at, why.into(), "re-export", super::Cause::Rom)
        }
        _ => recipes_error(at),
    })?;
    crate::cartridge::export::materials::transport::inspection(&report)
        .ok_or_else(|| recipes_error(at))
}

/// Inspect one complete stream in a fresh admission domain. No session or Game.
/// Lend the first asset only if its preview is available. Always report all entries.
pub fn inspect_mesh(
    input: impl Read,
    visit: impl FnOnce(&crate::cartridge::MeshAsset<'_>),
) -> Result<Value, RomError> {
    let budgets = Budgets::new(READER_TEMPORARY);
    let mut slot = CartridgeSlot::new(&budgets);
    let mut recipes = Value::Null;
    slot.read_input(input, None, Recipes::Inspect(&mut recipes))?;
    let rom = slot.installed().unwrap();
    let actions = rom.actions()?;
    let mut modes = json!({});
    let mut player_limits = json!({});
    let devices = actions
        .as_ref()
        .map_or(crate::input::MAX_LOCAL_PLAYERS, crate::input::local_limit);
    rom.visit_modes_with_limits(|mode, limit| {
        // Layouts arrive sorted by player count, including team variants.
        let total = usize::from(mode.layouts.last().unwrap().players);
        player_limits[mode.id] = json!({
            "max_local_players": limit.min(devices).min(total),
            "max_total_players": total,
        });
        modes[mode.id] = mode
            .layouts
            .iter()
            .map(|layout| json!({"seats":layout.players, "teams":layout.team_sizes}))
            .collect();
    })?;

    let meshes: Vec<_> = rom
        .entries()
        .map(|(m, entry, decoded)| {
            let images = m.images.map(|i| {
                let mut out =
                    json!({"size": i.size, "layers": i.layers, "rgba8_bytes": i.pixels.len()});
                if (0..i.layers as usize).any(|n| i.source(n).is_some()) {
                    out["layer_sources"] = json!(
                        (0..i.layers as usize)
                            .map(|n| i.source(n).map(|(p, l)| [p + 1, l + 1]))
                            .collect::<Vec<_>>()
                    );
                }
                if i.mixed_sizes() {
                    out["layer_sizes"] = json!(i.sizes().collect::<Vec<_>>());
                }
                out
            });
            let mut item = json!({
                "id": m.id, "stored": entry.stored, "decoded": decoded,
                "compression": "zstd",
                "packing": entry.packing, "surface": m.has_surface(), "images": images,
                "clips": m.skin.filter(|_| !m.shares_pose()).map(|s| json!({
                    "ids": s.clip_ids().collect::<Vec<_>>(),
                    "named": s.named().map(|n| n.collect::<Vec<_>>()),
                    "bindings": s.bindings().collect::<Vec<_>>()
                }))
            });
            if entry.storage != super::mesh::compact::group::Storage::Independent {
                item["storage"] = json!(entry.storage);
            }
            if entry.body_source != 0 {
                item["body_source"] = json!(entry.body_source);
            }
            if let Some(part) = m.skin_part {
                item["skin_part"] = json!(part + 1);
            }
            if let Some(skin) = m.skin.filter(|_| !m.shares_pose()) {
                item["joints"] = Value::Array(skin.nodes().map(|(name, parent, local)| {
                    json!({"name": name, "parent": parent.map(|p| p+1), "local": local})
                }).collect());
            }
            if let Some(owner) = (entry.paint as usize).checked_sub(1) {
                let source = if m.material == rom.part(owner).material {
                    "material_source"
                } else {
                    "layer_source"
                };
                item[source] = json!(entry.paint);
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
            models[id] = json!({"first":m.first+1, "count":m.parts});
            if m.materials.count > 0 {
                models[id]["materials"] = json!({
                    "names": m.materials.labels().collect::<Vec<_>>(),
                    "slots": m.materials.slots().collect::<Vec<_>>(),
                });
            }
            if let Some(rig) = m.rig {
                models[id]["skin"] = json!(m.first + 1);
                if !rig.links.is_empty() {
                    models[id]["placements"] = json!(rig.placements().len());
                }
                continue;
            }
            let mut instances = 0u64;
            let mut channels = 0u64;
            let mut animated = 0u64;
            let nodes: Vec<_> = m
                .nodes()
                .map(|n| {
                    instances += n.count as u64;
                    let count = n.channels().count();
                    channels += count as u64;
                    animated += u64::from(count != 0);
                    json!({
                        "name":n.name, "parent":n.parent.map(|i|i+1), "local":n.local,
                        "first":n.first+1, "count":n.count
                    })
                })
                .collect();
            let rest = View::rest_work(m.node_count, instances, true);
            let with_clocks = rest
                + m.clip_count as u64
                + animated * u64::from(View::MODEL_EDIT)
                + channels * u64::from(View::MODEL_CHANNEL);
            let mesh =
                View::rest_work(m.node_count, instances, false) + (View::MESH_FIELDS + 1) as u64;
            models[id]["nodes"] = json!(nodes);
            models[id]["draw_work"] = json!({"instances":instances, "channels":channels,
                    "rest":rest, "mesh":mesh, "with_clocks":with_clocks,
                    "view_budget":Game::DRAW_WORK});
            models[id]["clips"] =
                json!({"named":m.clips().collect::<Vec<_>>(),"bindings":m.bindings().keys});
        }
        report_models = Some(
            json!({"stored":rom.model_stored,"decoded":table.bytes.len(),"prepared":size_of_val(table.rest.as_slice()),"compression":"zstd","assets":models}),
        );
    }
    let mesh = meshes.first();
    let mut records = json!({});
    if let Some(scene) = rom.scene()? {
        scene.visit(|r| {
            records[r.id] = json!({"kind":r.kind,"mesh":r.mesh});
            if let Some(c) = r.shape {
                records[r.id]["shape"] = json!({
                    "id": c.shape.id, "kind":c.shape.kind.name(), "category":c.shape.category,
                    "parts": c.shape.count, "min":c.bounds.mins.to_array(), "max":c.bounds.maxs.to_array()
                });
            }
            if let Some(binding) = rom.binding(r.ordinal) {
                for (slot, id, _) in binding.slots() {
                    records[r.id]["materials"][slot.to_string()] = json!(id);
                }
            }
        });
    }
    // Inspection is data-only. Showing the imported mesh here would
    // substitute unmodified paint for the finished placement.
    let declarations_only = !recipes.is_null();
    let compatibility = if actions.is_none() {
        "inspection only; Console requires an action schema"
    } else if declarations_only {
        "Open in Console to generate and verify materials before play"
    } else {
        "reader supported; Console not tested"
    };
    let title = rom.title();
    let mut defaults = serde_json::Map::new();
    rom.visit_defaults(|key, value| {
        defaults.insert(key.to_owned(), json!(value));
    });
    let mut report = json!({
        "format": if rom.envelope == 1 { "AXCR" } else { "AXZ1" }, "structure": "valid", "session": "not checked", "execution": "not run",
        "compatibility": compatibility, "envelope": rom.envelope_version(),
        "manifest": rom.manifest_version(),
        "contract": rom.contract_version(),
        "duration_seconds": rom.expected_match_duration().map(|d| d.as_secs()),
        "actions": actions.as_ref().map(|a| a.declarations()),
        "packaged": rom.packaged, "manifest_bytes": rom.manifest.len(),
        "entry": {
            "stored": rom.entry_stored, "decoded": rom.source.len(),
            "compression": if rom.envelope == 1 { "none" } else { "zstd" }
        },
        "resident": budgets.usage(Pool::Resident).live,
        "planned_gpu": budgets.usage(Pool::PlannedGraphics).live,
        "reader_temporary_peak": budgets.usage(Pool::Temporary).peak,
        "mesh": mesh, "scene": {"stored": rom.scene_stored, "decoded": rom.scene.as_ref().map_or(0,|s|s.data().len()),
            "compression": "zstd", "load_work": rom.scene_work, "records": records},
        "original_sizes": null, "runtime_usage": null, "previews": "unsupported"
    });
    report["modes"] = modes;
    report["player_limits"] = player_limits;
    if !defaults.is_empty() {
        report["default_params"] = defaults.into();
    }
    if let Some(title) = title {
        report["title"] = json!(title);
    }
    if let Some(models) = report_models {
        report["models"] = models;
    }
    if let Some(m) = &rom.materials {
        let bytes = &m.data.bytes;
        let mut outputs = json!({});
        for (id, maps, layers) in m.plan.outputs(bytes) {
            use super::bindings::Layers;
            let slots = maps.slots().map(|s| s.name()).collect::<Vec<_>>();
            outputs[id] = match layers {
                Layers::Images(images) => json!({
                    "slots": slots, "size": images.size, "rgba8_bytes": images.pixels.len(),
                    "layer_sources": (0..images.layers as usize).map(|i|
                        images.source(i).map(|(p,layer)| [p+1,layer+1])).collect::<Vec<_>>()
                }),
                Layers::Recipe { job, size } => json!({
                    "slots":slots, "size":size, "rgba8_bytes":0, "recipe":job+1
                }),
            };
        }
        let views = rom
            .draw_meshes()
            .enumerate()
            .skip(rom.mesh_count())
            .zip(m.plan.selections(bytes))
            .map(|((index, (source, part, opaque)), id)| {
                json!({"draw":index+1, "source":source+1, "output":id,
                    "force_opaque":opaque, "material":part.material})
            })
            .collect::<Vec<_>>();
        report["material_block"] = json!({"stored":m.stored, "decoded":bytes.len(),
            "prepared":m.plan.index_bytes(), "compression":"zstd", "outputs":outputs, "views":views});
        if declarations_only {
            report["material_block"]["generation"] = recipes;
        }
    }
    if let Some(index) = &rom.animations {
        report["animation_index_bytes"] = json!(index.bytes());
    }
    if rom.sky_stored != 0 {
        let assets: Vec<_> = rom
            .sky_layers()
            .map(|(id, side, bytes, owner)| {
                let mut info = json!({
                    "id": id, "size": side, "levels": side.ilog2()-1, "rgba_bytes": bytes.len()
                });
                if let Some(i) = owner {
                    info["source"] = json!(i + 1);
                }
                info
            })
            .collect();
        report["skies"] = json!({"stored":rom.sky_stored, "compression":"zstd",
            "resident":rom.sky_directory.len()+rom.sky_pixels.len(),
            "planned_gpu":rom.sky_pixels.len(),"assets":assets});
    }
    if let Some(shaders) = &rom.shaders {
        let assets: Vec<_> = rom
            .shaders()
            .map(|shader| {
                json!({
                    "id": shader.id, "file": shader.file, "domain": shader.domain,
                    "version": shader.version, "source_bytes": shader.source.len(),
                    "parameters": shader.parameters().collect::<Vec<_>>()
                })
            })
            .collect();
        let plans = size_of_val(rom.canvas_admissions.as_slice());
        report["shader_block"] = json!({
            "stored": rom.shader_stored, "decoded": shaders.bytes.len(),
            "canvas_admission_bytes": plans, "resident": shaders.bytes.len() + plans,
            "compression": "zstd", "assets": assets
        });
    }
    if let Some(fonts) = &rom.fonts {
        report["font_block"] =
            json!({"stored":rom.font_stored,"decoded":fonts.bytes.len(),"compression":"zstd"});
    }
    if !rom.atlases.is_empty() {
        report["atlas_block"] =
            json!({"stored":rom.atlas_stored, "decoded":rom.atlases.len(), "compression":"zstd"});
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
        report["samples"] = json!({"stored":rom.sample_stored,"compression":"zstd","codec":"QOA","decoded_pcm":rom.audio.bank.pcm_bytes(),
            "resident":rom.audio.bank.pcm_bytes()+super::samples::directory_bytes(rom.samples().len()),"assets":assets});
    }
    if !declarations_only && let Some(first) = rom.assets().next() {
        visit(&first);
    }
    Ok(report)
}

fn trackers(rom: &Rom<'_>) -> Value {
    let mut assets = json!({});
    let mut owners = Vec::new();
    let mut leader = None;
    for t in rom.audio.trackers.entries() {
        assets[t.id] = if let Some(owner) = owners.get(t.index) {
            json!({"format":t.format, "alias":owner})
        } else {
            owners.push(t.id);
            let mut info = json!({"format":t.format, "stored":t.stored, "decoded":t.bytes.len()});
            if t.stored == 0 {
                info["frame_source"] = json!(leader);
            } else {
                leader = Some(t.id);
            }
            info
        };
    }
    json!({"stored":rom.tracker_stored, "resident":rom.audio.trackers.bytes.len(), "compression":"zstd", "assets":assets})
}

fn streams(rom: &Rom<'_>) -> Value {
    let mut assets = json!({});
    for entry in opus::entries(&rom.audio.streams) {
        let s = entry.stream;
        let mut info = json!({"packed":entry.stored, "channels":s.channels, "sample_rate":48000,
            "frames":s.frames, "usage":s.usage, "loop":s.loop_frames.map(|r|[r.start,r.end])});
        if let Some(owner) = entry.alias {
            info["alias"] = json!(owner);
        }
        assets[entry.id] = info;
    }
    json!({"stored":rom.stream_stored, "resident":rom.audio.streams.len(), "compression":"zstd","codec":"Opus", "decoded_pcm":null, "assets":assets})
}
