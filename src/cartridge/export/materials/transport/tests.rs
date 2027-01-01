use super::*;
use crate::cartridge::{
    LIMITS, Preview,
    budget::{Budgets, CartridgeSlot, Packages, Pool},
    check_structure,
    export::{Build, bake, build, build_document, encode_manifest, validate},
    generation, inspect_mesh,
};
use std::fs;

#[test]
fn moved_winch_carries_only_the_selected_texture_closures() -> Result<(), Box<dyn std::error::Error>>
{
    let project = tempfile::tempdir()?;
    let root = project.path();
    let config = super::super::winch_project(root, "scale", "stripes")
        + r#"
[generators.unused]
version = 1
[generators.checker]
version = 1
[generators.checker.params]
cells = { type = "integer", default = 2, min = 2, max = 64 }
dark = { type = "integer", default = [18, 24, 40, 255] }
light = { type = "integer", default = [255, 255, 240, 255] }
[materials.scale]
generator = "checker"
version = 1
width = 4
height = 4
layers = { orm = "rgba8", base = "rgba8" }
[generators.team]
version = 1
seeded = true
[generators.team.params]
invert = { type = "boolean", default = true }
tint = { type = "number", default = -0.0 }
weight = { type = "number", default = 0.9999999999999999, max = 0.9999999999999999 }
[materials.stripes]
generator = "team"
version = 1
seed = 7
width = 4
height = 4
layers = { base = "rgba8" }
"#;
    fs::write(root.join("ax.toml"), &config)?;
    fs::write(root.join("unused.luau"), "this is not Luau")?;
    for id in ["checker", "grid", "paint", "rgba8"] {
        let name = format!("{id}.luau");
        fs::copy(Path::new("authoring/textures").join(&name), root.join(name))?;
    }
    // The developer and the standard checker share just one palette helper.
    fs::write(
        root.join("team.luau"),
        r#"--@module texture 1
--@import pack rgba8
return function(job)
    local tint = if job.params.weight < 1 then job.params.tint else 1
    for i = 0, job.width * job.height - 1 do
        local red = if ((i + job.seed) % 2 == 0) == job.params.invert then 255 else 0
        buffer.writeu32(job.layers.base, i * 4, pack({red, tint, 30, 255}))
    end
end"#,
    )?;

    let limits = SourceLimits::from(usize::MAX).bounded();
    let pools = Budgets::console();
    // Explicit bakes below keep the offline budget, independent of launch.
    let mut host = generation::Load::new(
        &pools,
        generation::Limits {
            records: 4,
            work: 1_000_000,
            heap: 2 << 20,
            watchdog: crate::host::FIXTURE_WATCHDOG,
        },
        Default::default(),
    );
    let mut catalog = encode_manifest(&config).unwrap().materials;
    let issue = build(root).err().unwrap();
    assert!(issue.contains("No verified material output") && issue.contains("qualify"));
    let generated_load = qualify(root, limits)?;
    assert_eq!(generated_load.jobs, 2);
    assert!(
        validate(root, None, false)
            .project
            .unwrap()
            .issues
            .is_empty()
    );
    let packed = catalog.verified(root, &config, limits)?;
    check_parameters(&packed.bytes);
    let mut linked = Vec::new();
    check_recipes(&packed.bytes, false, |text| {
        linked.push(text.to_owned());
        Ok((vec![], vec![]))
    })?;
    assert_eq!(linked.len(), 2);
    for (id, text) in ["checker", "team"].into_iter().zip(linked) {
        let original = modules::link_entry(root, id, modules::TEXTURE, limits.code_bytes, None)?;
        assert_eq!(original.0, text);
    }

    let package = |doc: &str| build_document(root, limits, doc);
    let cart = package(&config)?;
    let same = config.replace("seed = 7", "seed = 7\nparams = { tint = 0, invert = true }");
    assert_eq!(cart.bytes(), package(&same)?.bytes());
    let changed = same.replace("default = -0.0", "default = 1");
    assert!(package(&changed).err().unwrap().contains("stale"));
    assert!(encode_manifest(&same.replace("version = 1", "version = 2")).is_err());

    // A change on either side invalidates one proof for the project.
    let path = root.join("ax.toml");
    let proof = root.join("ax.textureproof");
    let saved = fs::read(&proof)?;
    for edit in [
        config.replace("seed = 7", "seed = 8"),
        config.replace("default = 2,", "default = 4,"),
    ] {
        fs::write(&path, &edit)?;
        let refusal = build(root).err().unwrap();
        let check = validate(root, None, false).project.unwrap();
        assert_eq!(check.issues.len(), 1);
        let issue = &check.issues[0];
        assert_eq!(issue.detail, refusal);
        assert_eq!(issue.context, Some("materials"), "{refusal}");
        assert!(issue.record.is_none() && issue.field.is_none());
        assert!(
            refusal.contains("stale ax.textureproof")
                && refusal.contains("ax-devkit qualify PROJECT_DIR")
        );
        assert!(!refusal.contains("left") && !refusal.contains("right"));
        assert!(!refusal.contains("scale") && !refusal.contains("stripes"));
        assert_eq!(fs::read_to_string(&path)?, edit);
        assert_eq!(fs::read(&proof)?, saved);
    }
    // A missing bake on this same mesh is still a separate, local fault.
    let mixed = config.replace("seed = 7", "seed = 8")
        + r#"
[scene.records.third]
kind = "region"
mesh = "crane"
materials = { 2 = "badge" }
[materials.badge]
generator = "checker"
version = 1
width = 4
height = 4
mode = "bake"
layers = { base = "rgba8" }
"#;
    fs::write(&path, &mixed)?;
    let issues = validate(root, None, false).project.unwrap().issues;
    assert_eq!(issues.len(), 2, "{issues:?}");
    assert_eq!(issues[0].context, Some("materials"));
    assert!(issues[0].record.is_none() && issues[0].detail.contains("ax.textureproof"));
    assert_eq!(issues[1].record.as_deref(), Some("third"));
    assert!(
        issues[1].detail.contains("badge (bake)") && !issues[1].detail.contains("ax.textureproof")
    );
    fs::write(&path, &config)?;
    assert_eq!(cart.bytes(), build(root)?.bytes());
    let mut bake_one = |name: &str| -> Result<(), Box<dyn std::error::Error>> {
        let doc = fs::read_to_string(&path)?;
        let header = format!("[materials.{name}]");
        let doc = doc.replace(&header, &format!("{header}\nmode = \"bake\""));
        fs::write(&path, doc)?;
        bake::prepare(root, name, limits).unwrap().bake(&mut host)?;
        Ok(())
    };
    bake_one("stripes")?;
    assert!(build(root).err().unwrap().contains("stale"));
    let mixed_load = qualify(root, limits)?;
    assert_eq!(mixed_load.jobs, 1);
    let both = build(root)?;
    let block = &inspect_mesh(both.bytes(), |_| panic!("partial material preview")).unwrap()["material_block"];
    assert_eq!(block["generation"]["module_count"], 4);
    assert_eq!(block["outputs"]["stripes"]["rgba8_bytes"], 64);
    bake_one("scale")?;
    let baked = build(root)?;
    assert_eq!(qualify(root, limits)?.jobs, 0);
    assert_eq!(baked.report().generated_bytes, 0);
    fs::write(&path, &config)?;
    qualify(root, limits)?;
    let helper = root.join("rgba8.luau");
    fs::write(&helper, fs::read_to_string(&helper)? + "\n-- revised")?;
    // This module is a transitive import of checker through grid.
    assert!(build(root).err().unwrap().contains("stale"));
    qualify(root, limits)?;
    assert_ne!(cart.bytes(), build(root)?.bytes());
    drop(project);

    let mut player = CartridgeSlot::new(&pools);
    player.read_rom(baked.bytes(), None).unwrap();
    let rom = player.installed().unwrap();
    assert_eq!(rom.generation_usage(), None);
    let crane = rom.assets().next().unwrap();
    // AXZ1 v14 puts every primitive and model after the material frame.
    // Compare the actual packed suffix, then check a crossed UV in the bake.
    fn after_materials(b: &Build) -> &[u8] {
        let bytes = b.bytes();
        assert_eq!(&bytes[..6], b"AXZ1\x0e\0");
        let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
        let at = 20 + word(8) + word(12);
        assert_eq!(word(at), b.report().material_stored);
        &bytes[at + 4 + word(at)..]
    }
    assert!(after_materials(&cart) == after_materials(&baked));
    let parts = crane
        .parts
        .iter()
        .filter(|p| p.has_surface() && !p.has_weights());
    let mut vertices = parts.flat_map(|p| p.vertices().chunks_exact(mesh::SURFACE));
    // V=0.5 on the original crane rounds just below row 2 of the 4x4 map.
    assert!(vertices.any(|v| v[28..32] == 0.49999535f32.to_le_bytes()));
    let report = inspect_mesh(cart.bytes(), |_| panic!("unsupported preview")).unwrap();
    assert_eq!(
        report["meshes"].as_array().unwrap().len(),
        cart.report().primitive_count
    );
    let block = &report["material_block"];
    assert!(
        report["compatibility"]
            .as_str()
            .unwrap()
            .contains("Open in Console")
    );
    let generation = &block["generation"];
    assert_eq!(generation["module_count"], 5);
    assert_eq!(generation["planned_rgba8_bytes"], 3 * 4 * 4 * 4);
    assert_eq!(generation["jobs"].as_array().unwrap().len(), 2);
    assert_eq!(generation["roots"][0]["params"]["cells"]["default"], 2.0);
    assert_eq!(generation["roots"][1]["params"]["tint"]["default"], 0.0);
    let weight = &generation["roots"][1]["params"]["weight"];
    let team = generation["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|j| j["generator"] == "team")
        .unwrap();
    for n in [
        &weight["default"],
        &weight["max"],
        &team["params"]["weight"],
    ] {
        assert_eq!(n.as_f64().unwrap().to_bits(), 1.0_f64.next_down().to_bits());
    }
    assert_eq!(block["outputs"]["scale"]["rgba8_bytes"], 0);
    assert_eq!(block["outputs"]["stripes"]["size"], json!([4, 4]));
    assert_eq!(cart.report().final_bytes, cart.bytes().len());
    assert_eq!(block["decoded"], cart.report().material_bytes);
    assert_eq!(block["stored"], cart.report().material_stored);
    // Three planes from two jobs. Only the larger two-plane output needs
    // extra space at handoff, even when both jobs are present.
    let prepared = generation::resident_bytes(3 * 4 * 4 * 4, 3, 2).unwrap() + 2 * 4 * 4 * 4;
    assert_eq!(cart.report().generated_bytes, prepared);
    for (build, jobs) in [(&baked, 0), (&both, 1), (&cart, 2)] {
        let structure = check_structure(build.bytes())?;
        assert!(structure.has_actions);
        assert_eq!(structure.deferred_texture_jobs, jobs);
        assert_eq!(
            structure.planned_resident_bytes,
            build.report().resident_bytes()
        );
        assert_eq!(
            structure.planned_graphics_bytes,
            build.report().planned_graphics()
        );
    }
    assert_eq!(
        report["resident"],
        cart.report().resident_bytes() - prepared
    );
    assert_eq!(report["planned_gpu"], cart.report().planned_graphics());
    // Move only the cartridges. The regular Player must recover the same
    // images whether all, some or none of the finishes were baked.
    let finishes = |rom: &crate::cartridge::Rom| {
        rom.draw_meshes()
            .filter_map(|(part, mesh, opaque)| {
                mesh.images
                    .map(|i| (part, opaque, i.size, i.layers, i.pixels.to_vec()))
            })
            .collect::<Vec<_>>()
    };
    let rom_upload = rom.upload_bytes();
    let reference = finishes(rom);
    assert!(!reference.is_empty());
    for (next, generated, load) in [(&both, 128, mixed_load), (&cart, 192, generated_load)] {
        player.read_rom(next.bytes(), None)?;
        let admitted = player.installed().unwrap();
        assert_eq!(admitted.generation_usage(), Some((load.jobs, load.work)));
        assert_eq!(finishes(admitted), reference);
        assert_eq!(pools.usage(Pool::Temporary).live, 0);
        assert_eq!(
            pools.usage(Pool::PlannedGraphics).live,
            next.report().planned_graphics()
        );
        assert_eq!(
            admitted.upload_bytes(),
            rom_upload + next.report().material_bytes - baked.report().material_bytes + generated
        );
    }
    let (audio, mut artwork) = player.take_media().unwrap();
    artwork.finish_upload();
    assert_eq!(artwork.upload_bytes(), 0);
    assert_eq!(
        pools.usage(Pool::PlannedGraphics).live,
        cart.report().planned_graphics()
    );
    drop((audio, artwork, player));
    for pool in [Pool::Resident, Pool::PlannedGraphics, Pool::Temporary] {
        assert_eq!(pools.usage(pool).live, 0);
    }
    Ok(())
}

fn check_parameters(bytes: &[u8]) {
    // Checker sorts before team. Its first field is the integer cells.
    reject_edit(bytes, "parameter schema", |a| {
        a.roots[0].fields[0].2 = Setting::Number(2.5)
    });
    reject_edit(bytes, "parameter schema", |a| a.roots[0].fields.swap(0, 1));
    for bad in [
        Setting::Number(f64::NAN),
        Setting::Number(-0.),
        Setting::Flag(true),
    ] {
        reject_edit(bytes, "effective texture", |a| {
            let team = a.calls.iter_mut().find(|c| c.seed.is_some()).unwrap();
            team.values[1] = bad;
        });
    }
    reject_edit(bytes, "effective texture", |a| a.calls.swap(0, 1));
    reject_edit(bytes, "identity mismatch", |a| {
        let team = a.calls.iter_mut().find(|c| c.seed.is_some()).unwrap();
        team.seed = Some(8);
    });
}

#[test]
fn one_pixel_and_its_alias_have_one_versioned_record() -> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    let project = temp.path();
    let mut config = super::super::winch_project(project, "x", "y");
    config.push_str("\n[generators.ink]\nversion=1\n");
    for name in ["x", "y"] {
        config.push_str(&format!(
            r#"
[materials.{name}]
generator = "ink"
version = 1
width = 1
height = 1
layers = {{ base = "rgba8" }}
"#
        ));
    }
    let limits = SourceLimits::from(usize::MAX).bounded();
    let mut catalog = encode_manifest(&config).unwrap().materials;
    fs::write(project.join("ax.toml"), &config)?;
    fs::write(project.join("ink.luau"), &WHITE[49..125])?;
    let measured = qualify(project, limits)?;
    assert_eq!(measured.jobs, 1);
    let packed = catalog.verified(project, &config, limits)?;
    assert_eq!(packed.indices["x"], 0);
    assert_eq!(packed.indices["y"], 0);
    assert_eq!(packed.bytes, WHITE);
    assert_eq!(Directory::read(WHITE)?.outputs()?.upload, 4);
    let game = build(project)?;
    let summary = game.report().to_string();
    assert!(summary.contains("material id=x mode=load job=1 generator=ink"));
    assert!(summary.contains("material id=y mode=load job=1 generator=ink alias=x"));
    assert!(summary.contains("recipe ink.luau original=76"));
    let mut tip = String::new();
    game.report().materials.advice(&mut tip)?;
    assert!(tip.contains("ink.luau") && tip.contains("recipe") && !tip.contains("dimensions"));
    // Both materials share one launch job. Check the compiler's exact fit
    // against a real Player install without the stream acquisition buffer.
    {
        let reply = game::prepare_recipes(WHITE).unwrap();
        let (bytes, body) = reply.split_first_chunk().unwrap();
        let descriptors = usize::try_from(u64::from_le_bytes(*bytes))?;
        let peak = descriptors + size_of::<(usize, usize)>() + generation::LAUNCH.heap;
        let set: prepare::Prepared = bitcode::decode(body)?;
        assert_eq!(set.encode(peak)?, reply);
        assert!(set.encode(peak - 1).unwrap_err().contains("bake"));
        let pools = Budgets::console();
        let mut slot = CartridgeSlot::new(&pools);
        slot.install(|_| Ok((game.bytes(), None)), None)?;
        let temporary = pools.usage(Pool::Temporary);
        assert_eq!((temporary.peak, temporary.live), (peak, 0));
        assert_eq!(pools.remaining(Pool::Temporary), 32 << 20);
        // A replacement needs exactly the reported peak beside the prior ROM,
        // including Winch's animation index. A failed candidate publishes nothing.
        let need = game.report().resident_bytes();
        assert_eq!(pools.usage(Pool::Resident).peak, need);
        let previous = slot.installed().unwrap().source().as_ptr();
        let hold = pools
            .reserve(Pool::Resident, pools.remaining(Pool::Resident) - need)
            .unwrap();
        let over = pools.reserve(Pool::Resident, 1).unwrap();
        let live = || {
            [Pool::Resident, Pool::Temporary, Pool::PlannedGraphics].map(|p| pools.usage(p).live)
        };
        let before = live();
        let refused = slot.read_rom(game.bytes(), None).unwrap_err();
        assert!(
            !refused.is_host_error() && refused.to_string().contains("resident"),
            "{refused}"
        );
        assert_eq!(live(), before);
        assert_eq!(slot.installed().unwrap().source().as_ptr(), previous);
        drop(over);
        slot.read_rom(game.bytes(), None)?;
        assert_eq!(pools.usage(Pool::Resident).peak, LIMITS.resident_bytes);
        drop((hold, slot));
        assert_eq!(live(), [0; 3]);
    }
    let pools = Budgets::console();
    let mut player = CartridgeSlot::new(&pools);
    player.read_rom(game.bytes(), None)?;
    let old = player.installed().unwrap();
    let usage = Some((measured.jobs, measured.work));
    assert_eq!(old.generation_usage(), usage);
    let old_ptr = old.source().as_ptr();
    let views = old.draw_meshes().skip(old.mesh_count());
    let mut first = None;
    for (_, mesh, _) in views {
        let bytes = mesh.images.unwrap().pixels;
        assert_eq!(bytes, &[255; 4]);
        let owner = first.get_or_insert(bytes.as_ptr());
        assert_eq!(bytes.as_ptr(), *owner);
    }
    assert!(first.is_some());

    // A well-formed container with the wrong expected image passes
    // declaration inspection. Only actual execution can refute its claim.
    let raw = game.bytes();
    let word = |at| u32::from_le_bytes(raw[at..][..4].try_into().unwrap()) as usize;
    let at = 20 + word(8) + word(12);
    let after = at + 4 + word(at);
    let mut data = vec![0; game.report().material_bytes];
    crate::cartridge::codec::decode(&raw[at + 4..after], &mut data).unwrap();
    let start = data.windows(WHITE.len()).position(|w| w == WHITE).unwrap();
    let repack = |block: &[u8]| -> Result<_, &'static str> {
        let mut changed = raw[..at].to_vec();
        crate::cartridge::codec::section(&mut changed, block)?;
        changed.extend_from_slice(&raw[after..]);
        Ok(changed)
    };
    let live =
        || [Pool::Resident, Pool::Temporary, Pool::PlannedGraphics].map(|p| pools.usage(p).live);
    let baseline = live();
    for (offset, mask, why) in [
        (208, 1, "differs from qualification"),
        (49, 128, "invalid recipe archive"),
        (1, 1, "Texture version"),
    ] {
        data[start + offset] ^= mask;
        let changed = repack(&data)?;
        let checked = check_structure(changed.as_slice());
        if offset == 1 {
            assert!(checked.unwrap_err().to_string().contains(why));
        } else {
            // Invalid archived text and incorrect pixel digests both need
            // work outside the native structural check.
            assert_eq!(checked?.deferred_texture_jobs, 1);
        }
        // Workshop stages the editable source meshes after Refresh and
        // Export. Neither path may execute a recipe to build that preview.
        let package = Packages::default()
            .read(changed.as_slice(), changed.len())?
            .unwrap();
        let preview = Preview::read(&package, pools.remaining(Pool::Temporary));
        if offset == 208 {
            inspect_mesh(changed.as_slice(), |_| panic!("must remain inert"))?;
            assert!(preview?.next_asset().is_some());
        } else {
            assert!(preview.err().unwrap().to_string().contains(why));
        }
        let err = player.read_rom(changed.as_slice(), None).unwrap_err();
        assert!(err.to_string().contains(why), "{err}");
        assert_eq!(live(), baseline);
        assert_eq!(pools.remaining(Pool::Temporary), 32 << 20);
        assert_eq!(player.installed().unwrap().source().as_ptr(), old_ptr);
        assert_eq!(player.installed().unwrap().generation_usage(), usage);
        data[start + offset] ^= mask;
    }
    let structure = check_structure(raw)?;
    assert_eq!(structure.deferred_texture_jobs, 1);
    assert_eq!(
        structure.planned_resident_bytes,
        game.report().resident_bytes()
    );
    assert_eq!(
        structure.planned_graphics_bytes,
        game.report().planned_graphics()
    );
    // One job for two aliases. A byte in its first job index, or in the
    // last placement after the opaque archive, still reaches native checks.
    for (offset, why) in [
        (11, "unknown recipe"),
        (data.len() - 4, "material assignments"),
    ] {
        let mut bad = data.clone();
        bad[offset] = 2;
        let error = check_structure(repack(&bad)?.as_slice()).unwrap_err();
        assert!(
            !error.is_host_error() && error.to_string().contains(why),
            "{error}"
        );
        // A wrong digest would fail generation. Even the last assignment
        // must be rejected before the Player gets that far.
        bad[start + 208] ^= 1;
        let refused = player.read_rom(repack(&bad)?.as_slice(), None).unwrap_err();
        assert!(refused.to_string().contains(why), "{refused}");
        assert_eq!(live(), baseline);
        assert_eq!(player.installed().unwrap().source().as_ptr(), old_ptr);
    }
    // Keep both aliases and their one-row job in agreement. Grow by
    // exactly the remaining whole pixels, then one more. One RGBA8 pixel
    // uses four resident bytes plus four in transit, with one GPU copy.
    let with_width = |width: usize| {
        let mut large = data.clone();
        for at in [15, 34, start + 6] {
            large[at..at + 4].copy_from_slice(&u32::try_from(width).unwrap().to_le_bytes());
        }
        check_structure(repack(&large).unwrap().as_slice())
    };
    let fit = 1 + (LIMITS.resident_bytes - structure.planned_resident_bytes) / 8;
    let full = with_width(fit)?;
    assert_eq!(
        full.planned_resident_bytes,
        structure.planned_resident_bytes + (fit - 1) * 8
    );
    assert_eq!(
        full.planned_graphics_bytes,
        structure.planned_graphics_bytes + (fit - 1) * 4
    );
    assert!(full.planned_graphics_bytes + 4 <= LIMITS.planned_graphics_bytes);
    for (width, why) in [
        (fit + 1, "resident budget exceeded"),
        (LIMITS.planned_graphics_bytes / 4 + 1, "planned graphics"),
    ] {
        let error = with_width(width).unwrap_err();
        assert!(
            !error.is_host_error() && error.to_string().contains(why),
            "{error}"
        );
    }
    // The two aliases share a single digest. A damaged receipt authorizes neither.
    let path = project.join("ax.textureproof");
    let mut bytes = fs::read(&path)?;
    let (work, peak) = (measured.work, measured.temporary);
    let fit = |allowance| {
        catalog
            .select(project, &config, limits, drop)?
            .accept(&bytes, allowance)
    };
    assert_eq!(fit((work, peak))?.bytes, WHITE);
    for limit in [(work - 1, peak), (work, peak - 1)] {
        assert!(fit(limit).err().unwrap().contains("launch allowance"));
    }
    bytes[12] ^= 1;
    fs::write(&path, bytes)?;
    let stale = build(project).err().unwrap();
    assert!(
        stale.contains("stale") && !stale.contains("slot"),
        "{stale}"
    );

    // Only explicit qualification runs guest code during export preparation. The import and local here
    // shadow host names. Computed member reads stay subject to VM grants.
    fs::write(
        project.join("ink.luau"),
        r#"--@module texture 1
--@import project helper
local math = { random = project.read }
return function(job)
    local op = "fill"
    buffer[op](job.layers.base, 0, math.random())
end"#,
    )?;
    let helper = "--@module texture 1\nreturn {read = function() return 7 end}";
    fs::write(project.join("helper.luau"), helper)?;
    qualify(project, limits)?;
    build(project)?;
    let preserved = fs::read(&path)?;
    fs::write(
        project.join("helper.luau"),
        "--@module texture 1\nerror('explicit only')",
    )?;
    let message = build(project).err().unwrap();
    assert!(message.contains("stale") && !message.contains("explicit only"));
    assert!(
        qualify(project, limits)
            .unwrap_err()
            .contains("explicit only")
    );
    assert_eq!(fs::read(&path)?, preserved);
    // Even a never-taken named Editor call requires an unavailable grant.
    fs::write(
        project.join("helper.luau"),
        "--@module texture 1\nif false then project.list() end\nreturn {read = function() return 7 end}",
    )?;
    assert!(
        qualify(project, limits)
            .unwrap_err()
            .contains("Unavailable Texture")
    );
    fs::write(project.join("helper.luau"), helper)?;
    qualify(project, limits)?;
    assert_eq!(fs::read(&path)?, preserved);
    build(project)?;
    Ok(())
}

// Accepted Texture 1 cartridge payload. Retain this exact dispatch even if
// future authoring defaults change. Offsets are relative to the schema byte.
const WHITE: &[u8; 209] = b"\
    \x01\x01\x01\x00\x00\x00\
    \x01\x00\x00\x00\x01\x00\x00\x00\x01\
    \x50\x1f\x55\x0c\xbb\x6c\x69\xad\x1a\xfb\x0c\x18\x0c\x67\x14\x4b\
    \xd5\x52\xf7\xf6\x37\x64\x4c\x37\x46\xa7\x26\xc1\x15\x57\xf8\xd2\
    \x01\x4c\
    --@module texture 1\nreturn function(j) buffer.fill(j.layers.base,0,255) end\n\
    \x01\x03ink\x01\x03ink\
    \x00\x29\x7a\x7c\x17\x9b\x41\xe4\x35\xdf\x31\x65\x5d\x3a\x44\xf2\x14\
    \x59\xc6\xcc\x59\x13\xf4\x41\x04\x93\x56\x88\x56\x34\x2d\x5a\xc4\
    \x00\x00\x01\x04\x00\x00\x00\x01\x00\
    \xad\x95\x13\x1b\xc0\xb7\x99\xc0\xb1\xaf\x47\x7f\xb1\x4f\xcf\x26\
    \xa6\xa9\xf7\x60\x79\xe4\x8b\xf0\x90\xac\xb7\xe8\x36\x7b\xfd\x0e";

fn rejected(bytes: &[u8], reason: &str) {
    let err = game::inspect_recipes(bytes).unwrap_err();
    assert!(
        matches!(&err,game::Fault::Invalid(why) if why.contains(reason)),
        "{reason}: {err:?}"
    );
}

// Mutate a production record after unpacking so the decoder is challenged
// even when the enclosing compression frame and lengths are well formed.
fn reject_edit(bytes: &[u8], reason: &str, edit: impl FnOnce(&mut Archive)) {
    let table = Directory::read(bytes).unwrap();
    let mut archive: Archive = bitcode::decode(table.archive).unwrap();
    edit(&mut archive);
    let mut bad = bytes[..bytes.len() - table.archive.len()].to_vec();
    bad.extend(bitcode::encode(&archive));
    rejected(&bad, reason);
}

#[test]
fn reject_inconsistent_records_and_undeclared_authority() {
    crate::ax_compile_worker();
    game::inspect_recipes(WHITE).unwrap();
    assert_eq!(Sha256::digest(&WHITE[49..125])[..], WHITE[136..168]);
    assert_eq!(Sha256::digest([255; 4])[..], WHITE[177..209]);
    for (offset, value, why) in [
        (0, 2, "unsupported recipe schema"),
        (1, 2, "Texture version"),
        (2, 9, "short recipe directory"),
        (6, 0, "invalid recipe output"),
        (14, 64, "invalid recipe output"),
        (15, 0, "identity mismatch"),
        (48, 255, "archive"),
        (49, 0xff, "archive"),
        (132, b'z', "missing texture module"),
        (136, 0, "digest mismatch"),
        (172, 1, "unknown texture root"),
    ] {
        let mut bad = *WHITE;
        bad[offset] = value;
        rejected(&bad, why);
    }
    rejected(&WHITE[..208], "archive");
    rejected(&[WHITE.as_slice(), &[0]].concat(), "archive");
    reject_edit(WHITE, "duplicate", |a| a.sources[0].1.push("ink".into()));
    reject_edit(WHITE, "unreachable", |a| {
        a.sources[0].1.push("unused".into())
    });

    reject_edit(WHITE, "expected nonempty text", |a| {
        a.sources[0].0 = "\0bytecode".into()
    });
    reject_edit(WHITE, "check role", |a| {
        a.sources[0].0 = "--@module editor 1\nreturn 1".into()
    });
    reject_edit(WHITE, "API revision", |a| {
        a.sources[0].0 = "--@module texture 2\nreturn 1".into()
    });
    for (body, why) in [
        ("--@import x absent\nreturn x", "missing texture module"),
        ("--@import x ink\nreturn x", "cycle"),
        ("--@import x a\n--@import x b\nreturn x", "ambiguous"),
        ("return project.read", "Unavailable Texture operation"),
        ("return ax", "Unavailable Texture global"),
        (
            "return (math :: any).random",
            "Unavailable Texture operation",
        ),
        ("return buffer['readu8']", "Unavailable Texture operation"),
        ("return #{}", "Texture does not support #"),
    ] {
        reject_edit(WHITE, why, |a| {
            a.sources[0].0 = format!("--@module texture 1\n{body}")
        });
    }
}
