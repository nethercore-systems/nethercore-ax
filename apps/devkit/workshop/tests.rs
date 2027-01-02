use super::*;
use std::fs;

const SIZE: [u32; 2] = [1152, 768];

impl App {
    fn labels(&self, [w, h]: [u32; 2]) -> Result<String> {
        Ok(self
            .vm
            .run(|_| {
                let rows: Table = self.handler.call(("paint", "", 0, 0, w, h))?;
                rows.sequence_values::<Table>()
                    .map(|r| r?.get::<String>(5))
                    .collect::<mlua::Result<Vec<_>>>()
            })?
            .join("\n"))
    }

    pub(super) fn point(&self, id: &str) -> Result<[f64; 2]> {
        self.at(id, SIZE)
    }

    fn at(&self, id: &str, size: [u32; 2]) -> Result<[f64; 2]> {
        self.vm
            .run(|_| {
                let rows: Table = self.handler.call(("paint", "", 0, 0, size[0], size[1]))?;
                for row in rows.sequence_values::<Table>() {
                    let r = row?;
                    if matches!(r.get::<mlua::Value>("id")?, mlua::Value::String(s) if s == id) {
                        return Ok([
                            r.get::<f64>(1)? + r.get::<f64>(3)? / 2.,
                            r.get::<f64>(2)? + r.get::<f64>(4)? / 2.,
                        ]);
                    }
                }
                Err(mlua::Error::runtime(format!("missing {id}")))
            })
            .map_err(Into::into)
    }

    pub(super) fn click(&self, id: &str) -> Result<()> {
        self.click_at(id, SIZE)
    }

    fn click_at(&self, id: &str, size: [u32; 2]) -> Result<()> {
        let p = self.at(id, size)?;
        for event in ["down", "up"] {
            self.dispatch(event, "", p, size)?;
        }
        Ok(())
    }

    pub(super) fn highlighted(&self, id: &str, size: [u32; 2]) -> Result<()> {
        let center = self.at(id, size)?;
        let q = self.dispatch("paint", "", [0.; 2], size)?;
        let mut focus = q.iter().filter(|q| q.rgba == 0x12578aff);
        let [x, y, w, h] = focus.next().expect("missing focus").dst;
        assert!(focus.next().is_none());
        assert_eq!(center, [x as f64 + w as f64 / 2., y as f64 + h as f64 / 2.]);
        Ok(())
    }

    fn source(&self) -> Result<String> {
        Ok(self.vm.run(|lua| {
            lua.load("return project.read('ax.toml').source")
                .eval::<String>()
        })?)
    }

    fn enter(&self, id: &str, value: &str) -> Result<()> {
        self.click(id)?;
        self.dispatch("text", value, [0.; 2], SIZE)?;
        self.dispatch("Enter", "", [0.; 2], SIZE)?;
        Ok(())
    }

    fn check(&self, expression: &str) -> Result<()> {
        self.vm.run(|lua| {
            lua.load(format!("local s = ...; local d = assert(project.read('ax.toml')); local r = d.scene.records; assert({expression}, s.message)"))
                .call::<()>(self.state.clone())
        }).map_err(|e| format!("{expression}: {e}").into())
    }
}

const START: &str = include_str!("../../../examples/pickup/workshop.toml");

fn copy_room(root: &Path) -> Result<()> {
    crate::examples::EXAMPLES
        .iter()
        .find(|e| e.name == "room")
        .unwrap()
        .copy(root)?;
    Ok(())
}

#[test]
fn cancel_or_replace_during_open() -> Result<()> {
    use std::time::Duration;
    let scratch = projects::Scratch::new()?;
    let root = scratch.0.join("room");
    copy_room(&root)?;
    let manifest = root.join("ax.toml");
    let audio = root.join("song.mod");
    let mut song = *include_bytes!("../../../tests/fixtures/trackers/lantern.mod");
    fs::write(&audio, song)?;
    let saved = format!(
        "{}\n[trackers]\nintro='song.mod'\n",
        fs::read_to_string(&manifest)?
    )
    .into_bytes();
    fs::write(&manifest, &saved)?;
    let old = App::start(Some(&root))?;
    old.click("node:plinth")?;
    for case in [
        "click",
        "escape",
        "placement",
        "manifest",
        "recording",
        "sidecar",
    ] {
        let (send, ready) = std::sync::mpsc::channel();
        let placed = std::cell::Cell::new(0);
        let mut job = Opening::start(&root, SOURCES, 2 << 20, move || {
            let _ = send.send(());
        })
        .map_err(|e| e.detail)?;
        ready.recv_timeout(Duration::from_secs(10))?;
        // The reader must wait for the first placement, even when the
        // window has been idle. A cancel must also release this wait.
        old.state.set("frameBox", [0, 0, 560, 540])?;
        old.state.set("opening", true)?;
        old.highlighted("cancelOpen", [560, 540])?;
        assert!(!old.state.get::<bool>("frameBox")?);
        match case {
            "click" | "escape" => {
                if case == "click" {
                    old.click("cancelOpen")?;
                } else {
                    old.dispatch("Escape", "", [0.; 2], SIZE)?;
                }
                old.check("s.request=='cancelOpen' and s.opening=='stopping'")?;
                old.state.set("request", mlua::Nil)?;
                job.cancel();
            }
            "manifest" => fs::write(&manifest, [saved.as_slice(), b" "].concat())?,
            "recording" => {
                song[0] ^= 1; // Different, still valid MOD title, same file size.
                fs::write(&audio, song)?;
            }
            "sidecar" => {
                let path = root.join("block/mesh.json");
                let bytes = fs::read(&path)?;
                fs::write(path, [bytes.as_slice(), b" "].concat())?;
            }
            _ => (),
        }
        let start = Instant::now();
        let failure = loop {
            match App::opened(&mut job, async |_| {
                placed.set(placed.get() + 1);
                if case == "placement" {
                    Err("placement refused".into())
                } else {
                    Ok(())
                }
            }) {
                Ok(Some(_)) => panic!("opened after {case}"),
                Err(e) => break e.to_string(),
                Ok(None) => {
                    assert!(start.elapsed() < Duration::from_secs(10));
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
        };
        drop(job);
        match case {
            "click" | "escape" => {
                assert_eq!(failure, "Open cancelled.");
                assert_eq!(placed.get(), 0);
            }
            "placement" => assert_eq!(failure, "placement refused"),
            "manifest" => {
                assert!(failure.contains("ax.toml changed"), "{failure}");
                fs::write(&manifest, &saved)?;
            }
            _ => assert!(failure.contains("changed"), "{failure}"),
        }
        old.state.set("opening", mlua::Nil)?;
        old.check("s.selected=='plinth' and not d.dirty")?;
    }
    Ok(())
}

#[test]
fn import_focus() -> Result<()> {
    let scratch = projects::Scratch::new()?;
    let root = scratch.0.join("room");
    copy_room(&root)?;
    let mut app = App::start(Some(&root))?;
    let size = [560, 540];
    let jobs = Budgets::new(import::JOB);
    let mut slot: Option<import::Import<'_>> = None;
    let kit = std::env::current_exe()?;
    let long = format!("{}.axrom", "a".repeat(crate::launch::IDENTIFIER_BYTES - 6));
    fs::write(scratch.0.join(&long), b"keep")?;
    fs::create_dir(scratch.0.join("dir.axrom"))?;
    for (name, reason) in [
        ("../escape.axrom", "start with an ASCII letter or digit"),
        ("sub/out.axrom", "use ASCII letters, digits or . _ -"),
        ("NUL.axrom", "reserved device name; choose another name"),
        ("dir.axrom", "choose a regular .axrom output file"),
        ("ax.toml", "choose a regular .axrom output file"),
        (&long[..], ""),
    ] {
        app.click_at("export", size)?;
        app.dispatch("text", name, [0.; 2], size)?;
        app.dispatch("Enter", "", [0.; 2], size)?;
        app.request_import(&mut slot, &jobs, &kit, &scratch.0)?;
        assert!(slot.is_none());
        if reason.is_empty() {
            app.highlighted("cancelExport", size)?;
            painted_text(&app, size, 8, 140, "aa.axrom")?;
        } else {
            painted_text(&app, size, 8, 516, reason)?;
        }
        app.dispatch("Escape", "", [0.; 2], size)?;
        app.request_import(&mut slot, &jobs, &kit, &scratch.0)?;
        assert!(app.destination.is_none());
        app.highlighted("export", size)?;
    }
    assert_eq!(fs::read(scratch.0.join(long))?, b"keep");
    app.click_at("assets", size)?;
    app.state.set("request", mlua::Nil)?;
    for (busy, action, replacement) in [
        (true, "refresh", "cancelImport"),
        (false, "cancelImport", "refresh"),
    ] {
        app.dispatch("Down", "", [0.; 2], size)?;
        app.highlighted(action, size)?;
        app.dispatch("Enter", "", [0.; 2], size)?;
        assert_eq!(app.state.get::<String>("request")?, action);
        app.state.set("request", mlua::Nil)?;
        app.state.set("importing", busy)?;
        app.highlighted(replacement, size)?;
        app.check("not s.request and not s.capture")?;
        app.dispatch("Up", "", [0.; 2], size)?;
        app.check("s.focus=='sceneBack'")?;
    }
    let orbit = app.at("orbit", size)?;
    for event in ["down", "Enter", "up"] {
        app.dispatch(event, "", orbit, size)?;
    }
    app.check("s.angle==0.25")?;
    let p = app.at("refresh", size)?;
    for cancel in ["blur", "resize"] {
        for event in ["down", cancel, "up"] {
            app.dispatch(event, "", p, size)?;
        }
        app.check("not s.request and not s.capture")?;
    }
    Ok(())
}

fn stage_assets(app: &App, root: &Path) -> Result<(Option<App>, Vec<String>)> {
    let budgets = Budgets::new(32 << 20);
    let dir = projects::Scratch::new()?;
    let project = app.project.as_ref().unwrap();
    import::export(
        &root.canonicalize()?,
        &dir.0.join("preview.axrom"),
        fs::File::create_new(dir.0.join("ledger"))?,
    )?;
    app.refresh(None, &project.revision(), &dir.0, &budgets, |m| {
        Ok(m.id.to_owned())
    })
}

#[test]
fn glass_warning() -> Result<()> {
    let scratch = projects::Scratch::new()?;
    let root = scratch.0.join("winch");
    crate::examples::EXAMPLES
        .iter()
        .find(|e| e.name == "winch")
        .unwrap()
        .copy(&root)?;
    let source = root.join("crane/mesh.glb");
    let original = fs::read(&source)?;
    let mut glb = gltf::Glb::from_slice(&original)?;
    let mut doc: serde_json::Value = serde_json::from_slice(&glb.json)?;
    doc["extensionsUsed"] = serde_json::json!(["KHR_materials_transmission", "KHR_materials_ior"]);
    doc["materials"][5]["extensions"] = serde_json::json!({
        "KHR_materials_transmission":{"transmissionFactor":0.74},
        "KHR_materials_ior":{"ior":1.49}
    });
    glb.json = serde_json::to_vec(&doc)?.into();
    fs::write(&source, glb.to_vec()?)?;
    let app = App::start(Some(&root))?;
    let warning = r#"crane/mesh.glb: KHR_materials_ior 1.49 on material 5 "Cargo". AX uses 1.5."#;
    assert!(app.labels(SIZE)?.contains(warning));
    app.click("assets")?;
    stage_assets(&app, &root)?;
    assert!(app.labels(SIZE)?.contains("Warnings"));
    app.click("ledger")?;
    assert!(app.labels(SIZE)?.contains(warning));
    fs::write(&source, original)?;
    stage_assets(&app, &root)?;
    assert!(!app.labels(SIZE)?.contains("KHR_materials_ior"));
    Ok(())
}

#[test]
fn material_variants_preview_refresh() -> Result<()> {
    let scratch = projects::Scratch::new()?;
    let root = scratch.0.join("variants");
    let control = scratch.0.join("plain");
    let pickup = |target: &Path, plain: bool| -> Result<()> {
        crate::examples::EXAMPLES
            .iter()
            .find(|e| e.name == "pickup")
            .unwrap()
            .copy(target)?;
        let source = target.join("mesh.gltf");
        fs::write(
            &source,
            include_bytes!("../../../examples/pickup/mesh.gltf"),
        )?;
        fs::write(
            target.join("mesh.bin"),
            include_bytes!("../../../examples/pickup/mesh.bin"),
        )?;
        let mut doc: serde_json::Value = serde_json::from_slice(&fs::read(&source)?)?;
        doc["materials"] = serde_json::json!([
            {"name":"Base","extensions":{"KHR_materials_unlit":{}},
             "pbrMetallicRoughness":{"baseColorFactor":[1,0,0,1]}},
            {"name":"Blue","extensions":{"KHR_materials_unlit":{}},
             "pbrMetallicRoughness":{"baseColorFactor":[0,0,1,1]}}
        ]);
        doc["extensionsUsed"] = if plain {
            serde_json::json!(["KHR_materials_unlit"])
        } else {
            serde_json::json!(["KHR_materials_variants", "KHR_materials_unlit"])
        };
        let primitive = doc["meshes"][0]["primitives"][0].clone();
        let mut mapped = primitive.clone();
        let mut fallback = primitive;
        mapped["material"] = serde_json::json!(if plain { 1 } else { 0 });
        fallback["material"] = serde_json::json!(0);
        if !plain {
            doc["extensions"] = serde_json::json!({"KHR_materials_variants":{
                "variants":[{"name":"Blue"},{"name":"Other"}]}});
            mapped["extensions"] = serde_json::json!({"KHR_materials_variants":{"mappings":[
                {"material":1,"variants":[0]},{"material":0,"variants":[1]}]}});
        }
        doc["meshes"][0]["primitives"] = serde_json::json!([mapped, fallback]);
        fs::write(&source, doc.to_string())?;
        let manifest = target.join("ax.toml");
        let saved = format!(
            "mesh_source = \"mesh.gltf\"\n{}",
            fs::read_to_string(&manifest)?
        );
        fs::write(
            &manifest,
            if plain {
                saved
            } else {
                format!("{saved}\n[material_variants]\npickup = \"Blue\"\n")
            },
        )?;
        Ok(())
    };
    pickup(&root, false)?;
    pickup(&control, true)?;
    let expected = ax_core::cartridge::export::build(&control)?
        .bytes()
        .to_vec();
    let app = App::start(Some(&root))?;
    app.click("assets")?;
    let budgets = Budgets::new(32 << 20);
    let dir = projects::Scratch::new()?;
    import::export(
        &root.canonicalize()?,
        &dir.0.join("preview.axrom"),
        fs::File::create_new(dir.0.join("ledger"))?,
    )?;
    let selected = fs::read(dir.0.join("preview.axrom"))?;
    assert_eq!(selected, expected);
    let project = app.project.as_ref().unwrap();
    let mut loaded = Vec::new();
    let (_, assets) = app.refresh(None, &project.revision(), &dir.0, &budgets, |mesh| {
        loaded.push(
            mesh.parts
                .iter()
                .map(|part| part.material.as_ref().map(|material| material.base))
                .collect::<Vec<_>>(),
        );
        Ok(mesh.id.to_owned())
    })?;
    assert_eq!(assets, ["pickup"]);
    assert_eq!(
        loaded,
        vec![vec![Some([0., 0., 1., 1.]), Some([1., 0., 0., 1.])]]
    );

    let source = root.join("mesh.gltf");
    let good = fs::read_to_string(&source)?;
    let mut bad: serde_json::Value = serde_json::from_str(&good)?;
    bad["meshes"][0]["primitives"][0]["extensions"]["KHR_materials_variants"]["mappings"][0]["material"] =
        serde_json::json!(9);
    fs::write(&source, bad.to_string())?;
    let failed = projects::Scratch::new()?;
    let error = import::export(
        &root.canonicalize()?,
        &failed.0.join("preview.axrom"),
        fs::File::create_new(failed.0.join("ledger"))?,
    )
    .expect_err("out-of-range mapping material must fail");
    let message = error.to_string();
    assert!(
        message.contains("material index 9 is out of range"),
        "{message}"
    );
    app.import_failed(&message)?;
    app.click_at("ledger", [560, 540])?;
    let labels = app.labels([560, 540])?.replace('\n', " ");
    assert!(
        labels.contains("material index 9 is out of range"),
        "{labels}"
    );
    assert_eq!(fs::read(dir.0.join("preview.axrom"))?, selected);
    fs::write(&source, good)?;
    let (_, recovered) = stage_assets(&app, &root)?;
    assert_eq!(recovered, ["pickup"]);
    let retry = projects::Scratch::new()?;
    import::export(
        &root.canonicalize()?,
        &retry.0.join("preview.axrom"),
        fs::File::create_new(retry.0.join("ledger"))?,
    )?;
    assert_eq!(fs::read(retry.0.join("preview.axrom"))?, expected);

    let manifest = root.join("ax.toml");
    let saved = fs::read_to_string(&manifest)?;
    fs::write(
        &manifest,
        saved.replace("pickup = \"Blue\"", "pickup = \"Missing\""),
    )?;
    let opened = App::start(Some(&root))
        .err()
        .expect("unknown variant must fail open");
    assert!(
        opened
            .to_string()
            .contains("variant \"Missing\" is unknown"),
        "{opened}"
    );
    fs::write(&manifest, saved)?;
    App::start(Some(&root))?;
    Ok(())
}

#[test]
fn audio_ledger() -> Result<()> {
    let scratch = projects::Scratch::new()?;
    let root = scratch.0.join("room");
    copy_room(&root)?;
    let config = root.join("ax.toml");
    fs::create_dir_all(root.join("audio/bay"))?;
    let name = "audio/bay/mountain_pass_evening.wav";
    let owner = "ambience_mountain_pass_evening_1";
    let audio = root.join(name);
    let mesh = "sphere_mountain_pass_evening_123";
    fs::rename(root.join("globe"), root.join(mesh))?;
    // One floating-point master for the sample bank and music streams.
    let mut format = wav_io::header::WavHeader::new_mono_f32_cd();
    format.sample_rate = 48000;
    let pcm = (0..4800)
        .map(|i| (i % 100 * 200 - 10000) as f32 / 32768.)
        .collect();
    let wave = wav_io::write_to_bytes(&format, &pcm).unwrap();
    fs::write(&audio, &wave)?;
    let mut song = *include_bytes!("../../../tests/fixtures/trackers/lantern.mod");
    song[1080..1084].copy_from_slice(b"4CHN");
    fs::write(root.join("song.mod"), song)?;
    fs::write(
        &config,
        format!(
            "{}
[streams]
{owner}={{source='{name}',usage='music'}}
reprise={{source='{name}',usage='ambience'}}
solo={{source='{name}',usage='music',bitrate=32}}
[samples]
fire='{name}'
motor={{source='{name}',loop=[320,4800]}}
[trackers]
intro='song.mod'
repeat_song='song.mod'",
            fs::read_to_string(&config)?.replace("globe", mesh)
        ),
    )?;
    let app = App::start(Some(&root))?;
    app.click("assets")?;
    let small = [560, 540];
    let stage = || stage_assets(&app, &root);
    let failed = || -> Result<()> {
        app.import_failed(&stage().err().expect("expected refresh refusal"))?;
        Ok(())
    };
    // A first failure has no prior costs or mesh report to open.
    fs::remove_file(&audio)?;
    failed()?;
    app.click_at("ledger", small)?;
    let missing = format!("{name}:1: missing; restore file or correct its path");
    assert!(app.labels(small)?.replace('\n', "").contains(&missing));
    app.click_at("refresh", small)?;
    fs::write(&audio, &wave)?;
    stage()?;
    app.highlighted("back", small)?;
    app.click_at("back", small)?;
    let build = ax_core::cartridge::export::build(&root)?;
    let report = build.report();
    for size in [small, SIZE] {
        app.click_at("ledger", size)?;
        app.dispatch("Down", "", [0.; 2], size)?;
        app.highlighted("streams", size)?;
        app.dispatch("Enter", "", [0.; 2], size)?;
        let text = app.labels(size)?.replace('\n', "");
        assert!(
            text.contains(&report.streams.to_string().replace('\n', "")),
            "{text}"
        );
        assert_eq!(text.matches("alias=").count(), 1);
        assert!(app.labels(size)?.contains(&format!("alias={owner}")));
        assert!(text.contains(&format!(
            "ROM {}   Remaining {} bytes",
            build.bytes().len(),
            ax_core::cartridge::MAX_PACKAGED_BYTES - build.bytes().len()
        )));
        app.click_at("samples", size)?;
        let text = app.labels(size)?.replace('\n', "");
        assert!(
            text.contains(&report.samples.to_string().replace('\n', "")),
            "{text}"
        );
        assert!(text.contains("alias=fire") && text.contains("pcm16=9600"));
        app.click_at("trackers", size)?;
        let text = app.labels(size)?.replace('\n', "");
        assert!(
            text.contains(&format!(
                "source_bytes={0} compiled_bytes={0} original=0 compiled=0 stored=0 alias=intro",
                song.len()
            )),
            "{text}"
        );
        app.dispatch("Escape", "", [0.; 2], size)?;
        app.highlighted("ledger", size)?;
    }
    let prior = app.state.get::<Table>("costs")?;
    app.click("nextMesh")?;
    painted_text(&app, small, 8, 93, &format!("Mesh  2 / 2   {mesh}"))?;
    painted_text(&app, small, 8, 118, &format!("{mesh}/mesh.json"))?;
    app.click("refresh")?;
    app.click("ledger")?;
    app.click_at("right", small)?;
    fs::remove_file(&audio)?;
    failed()?;
    for size in [small, SIZE] {
        app.click_at("streams", size)?;
        let text = app.labels(size)?.replace('\n', "");
        assert!(text.contains("Outdated") && text.contains(&format!("alias={owner}")));
        app.click_at("failure", size)?;
        assert!(app.labels(size)?.replace('\n', "").contains(&missing));
    }
    app.click("refresh")?;
    // A truncated recording must not replace the last good ledger.
    fs::write(&audio, b"RIFF")?;
    failed()?;
    let text = app.labels(small)?.replace('\n', "");
    assert!(text.contains(name) && text.contains("expected 8/16/24/32-bit"));
    assert_eq!(app.state.get::<Table>("costs")?, prior);
    app.click("refresh")?;
    fs::write(&audio, wave)?;
    stage()?;
    app.highlighted("back", small)?;
    assert!(app.at("failure", small).is_err());
    assert_ne!(app.state.get::<Table>("costs")?, prior);
    app.click("back")?;
    app.check("not s.importError and not s.costs[3]")?;
    assert_eq!(app.state.get::<String>("mesh")?, mesh);

    // Forty small songs used to spend the maximum file allowance forty times.
    let saved = fs::read_to_string(&config)?;
    let mut many = saved.clone();
    for i in 0..40 {
        let (ext, bytes): (_, &[u8]) = match i % 4 {
            0 => (
                "xm",
                include_bytes!("../../../tests/fixtures/trackers/riverside.xm"),
            ),
            1 => (
                "it",
                include_bytes!("../../../tests/fixtures/trackers/all-clear.it"),
            ),
            2 => (
                "s3m",
                include_bytes!("../../../tests/fixtures/trackers/signal.s3m"),
            ),
            _ => ("mod", &song),
        };
        fs::write(root.join(format!("song{i}.{ext}")), bytes)?;
        many.push_str(&format!("\nsong{i}='song{i}.{ext}'"));
    }
    fs::write(&config, many)?;
    app.click("refresh")?;
    let updated = stage()?.0.expect("open the expanded catalog");
    updated.check("project.list().assets.song39=='song39.mod' and not d.dirty")?;
    // A failed refresh still leaves the prior session and costs usable.
    fs::remove_file(root.join("song39.mod"))?;
    failed()?;
    app.click_at("ledger", small)?;
    for size in [small, SIZE] {
        assert!(app.labels(size)?.contains("song39.mod"));
    }
    app.click_at("streams", small)?;
    assert!(app.labels(small)?.contains(&format!("alias={owner}")));
    // The armed close warning outranks totals and asynchronous status.
    fs::write(&config, saved)?;
    app.click("back")?;
    app.click("sceneBack")?;
    app.click("node:plinth")?;
    app.enter("scale1", "2")?;
    app.click("assets")?;
    app.click("ledger")?;
    for size in [small, SIZE] {
        for section in ["streams", "trackers", "samples", "summary"] {
            app.click_at(section, size)?;
            let footer = size[1] as i32 - 24;
            app.check("s.message == '' and not s.confirm")?;
            if section != "summary" {
                painted_text(&app, size, 8, footer, &prior.get::<String>(1)?)?;
            }
            // Screen::load refuses a dropped project while this edit is dirty.
            let refusal = "Save changes before opening another project";
            app.state.set("message", refusal)?;
            painted_text(&app, size, 8, footer, refusal)?;
            app.state.set("message", "Refresh cancelled.")?;
            painted_text(&app, size, 8, footer, "Refresh cancelled.")?;
            app.dispatch("close", "", [0.; 2], size)?;
            app.check("s.dirty and s.confirm and not s.close")?;
            for status in ["Assets refreshed.", "Refresh cancelled."] {
                app.state.set("message", status)?;
                painted_text(
                    &app,
                    size,
                    8,
                    size[1] as i32 - 24,
                    "Unsaved. Close again to discard.",
                )?;
            }
            app.dispatch("Escape", "", [0.; 2], size)?;
            app.check("not s.confirm and not s.panel")?;
            app.click_at("ledger", size)?;
        }
    }
    app.dispatch("close", "", [0.; 2], small)?;
    fs::remove_file(&audio)?;
    failed()?;
    painted_text(&app, small, 8, 516, "Unsaved. Close again to discard.")?;
    app.dispatch("close", "", [0.; 2], small)?;
    app.check("s.close and s.dirty")?;
    Ok(())
}

#[test]
fn pointer_motion_only_delivers_a_drag() -> Result<()> {
    let scratch = projects::Scratch::new()?;
    let dir = scratch.0.join("room");
    copy_room(&dir)?;
    let app = App::start(Some(&dir))?;
    let mut point = [-1.; 2];

    // A filtered move bypasses both Luau delivery and the redraw request.
    for event in ["down", "up"] {
        assert!(!Screen::pointer_move(
            &app,
            &mut point,
            app.point("node:plinth")?
        )?);
        app.dispatch(event, "", point, SIZE)?;
    }
    app.check("s.selected=='plinth' and not s.capture")?;

    let without_layout = |event: &str, key: &str, [x, y]: [f64; 2]| -> Result<()> {
        let n = app.vm.run(|_| {
            let rows: Table = app.handler.call((event, key, x, y, SIZE[0], SIZE[1]))?;
            rows.get::<usize>("n")
        })?;
        assert_eq!(n, 0, "{event}");
        Ok(())
    };
    let [x, y] = app.point("drag")?;
    for cancel in ["blur", "resize", "Escape"] {
        app.dispatch("down", "", [x, y], SIZE)?;
        assert!(Screen::pointer_move(&app, &mut point, [x + 40., y])?);
        without_layout("move", "", point)?;
        app.dispatch(cancel, "", point, SIZE)?;
        assert!(!Screen::pointer_move(&app, &mut point, [x + 45., y])?);
        app.dispatch("up", "", point, SIZE)?;
        app.check("not d.dirty and not s.capture and r.plinth.translation[1]==0")?;
    }
    app.click("translation2")?;
    without_layout("text", &"9".repeat(256), point)?;
    app.dispatch("Enter", "", point, SIZE)?;
    app.check("not d.dirty and s.message:find('255 UTF')")?;
    without_layout("Backspace", "", point)?;
    without_layout("text", "4é", point)?;
    without_layout("Backspace", "", point)?;
    app.dispatch("Enter", "", point, SIZE)?;
    app.check("d.dirty and r.plinth.translation[2]==4")
}

#[test]
fn deferred_room_edit() -> Result<()> {
    let scratch = projects::Scratch::new()?;
    let root = scratch.0.join("room");
    copy_room(&root)?;
    let manifest = root.join("ax.toml");
    let saved = fs::read(&manifest)?;
    let mesh = root.join("globe/mesh.json");
    let bytes = fs::read(&mesh)?;
    let replace = |data: &[u8], time| -> Result<()> {
        fs::write(&mesh, data)?;
        fs::OpenOptions::new()
            .write(true)
            .open(&mesh)?
            .set_modified(time)?;
        Ok(())
    };
    let app = App::start(Some(&root))?;
    app.click("node:plinth")?;
    app.enter("translation1", "1")?;
    app.enter("translation1", "2")?;
    app.click("undo")?;
    let project = app.project.as_ref().unwrap();
    let before = project.revision();
    let budgets = Budgets::new(32 << 20);
    let mut job = None;

    // A changed file version forces a content check, even on fast local drives.
    let time = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    replace(&bytes, time)?;
    app.click("translation1")?;
    app.dispatch("text", "3", [0.; 2], SIZE)?;
    // The player can close Console in the middle of editing a scene field.
    app.state.set("playtesting", true)?;
    app.complete_operation("playtestEnded", Some("Console closed"))?;
    app.check("not s.playtesting and s.message == ''")?;
    assert!(app.labels(SIZE)?.contains("3_"));
    app.deliver("Enter", "", [0.; 2], SIZE, &budgets)?;
    app.request_save(&mut job)?;
    app.dispatch("Enter", "", [0.; 2], SIZE)?;
    app.highlighted("cancelSave", SIZE)?;
    app.check("not s.request and s.saving and d.dirty and r.plinth.translation[1]==1")?;
    app.dispatch("Escape", "", [0.; 2], SIZE)?;
    app.request_save(&mut job)?;
    assert!(job.is_none());
    app.check("not s.saving and s.focus=='translation1'")?;
    app.dispatch("Escape", "", [0.; 2], SIZE)?;

    // Dragging shows a temporary position. The original must remain on screen
    // if the artwork changed while the window was inactive before its first poll.
    let [x, y] = app.point("drag")?;
    let original = app.state.get::<Table>("world")?;
    app.dispatch("down", "", [x, y], SIZE)?;
    app.dispatch("move", "", [x + 80., y], SIZE)?;
    assert_ne!(app.state.get::<Table>("world")?, original);
    app.deliver("up", "", [x + 80., y], SIZE, &budgets)?;
    app.request_save(&mut job)?;
    assert_eq!(app.state.get::<Table>("world")?, original);
    app.check("s.saving and not s.capture and r.plinth.translation[1]==1")?;
    let mut changed = bytes.clone();
    changed[0] ^= 1;
    replace(&changed, time)?;
    while !app.poll_save(&mut job)? {
        std::thread::yield_now();
    }
    app.check("not s.saving and s.message:find('mesh.json changed',1,true) and r.plinth.translation[1]==1")?;
    assert_eq!(app.state.get::<Table>("world")?, original);
    assert_eq!(project.revision(), before);

    replace(&bytes, time)?;
    let start_redo = |job: &mut Option<Save>| -> Result<()> {
        let p = app.point("redo")?;
        app.dispatch("down", "", p, SIZE)?;
        app.deliver("up", "", p, SIZE, &budgets)?;
        app.request_save(job)?;
        app.check("s.saving and r.plinth.translation[1]==1")
    };
    start_redo(&mut job)?;
    app.dispatch("close", "", [0.; 2], SIZE)?;
    app.request_save(&mut job)?;
    app.check("not s.close and s.confirm and not s.saving")?;
    assert_eq!(project.revision(), before);
    app.click("redo")?;
    app.check("d.dirty and r.plinth.translation[1]==2")?;
    app.click("undo")?;
    app.check("d.dirty and r.plinth.translation[1]==1")?;
    // Another lease returns to the same text. Its revision is still different.
    replace(&bytes, time + std::time::Duration::from_secs(10))?;
    start_redo(&mut job)?;
    let (vm, _grant) = project.grant(ax_core::cartridge::export::document::Access::Edit)?;
    vm.run(|lua| lua.load(
        "for _,op in {'undo','redo'} do local d=project.read('ax.toml'); assert(project[op]('ax.toml',d.revision)) end"
    ).exec())?;
    let newer = project.revision();
    while !app.poll_save(&mut job)? {
        std::thread::yield_now();
    }
    app.check("s.message:find('document changed') and r.plinth.translation[1]==1")?;
    assert_eq!(project.revision(), newer);
    assert_eq!(fs::read(manifest)?, saved);
    Ok(())
}

#[test]
fn editable_room() -> Result<()> {
    let scratch = projects::Scratch::new()?;
    let root = scratch.0.join("room");
    copy_room(&root)?;
    let old = crate::devkit::Job::export(&root, &scratch.0.join("before.axrom"))?
        .candidate
        .bytes()
        .len();
    let mut app = App::start(Some(&root))?;
    app.click("node:plinth")?;
    app.click("assets")?;
    app.click("orbit")?;
    app.check("s.mesh=='block' and s.angle==0.25 and s.draws[1][4]==1")?;
    app.click("nextMesh")?;
    app.click("orbit")?;
    app.check("s.mesh=='globe' and s.angle==0.5 and s.draws[1][4]==2")?;
    app.check("s.request=='refresh'")?;
    app.state.set("request", mlua::Nil)?;
    // A completion between press and release must not start another export.
    let cancel = app.point("refresh")?;
    app.state.set("importing", true)?;
    app.dispatch("down", "", cancel, SIZE)?;
    app.state.set("importing", false)?;
    app.dispatch("up", "", cancel, SIZE)?;
    app.check("not s.request and not s.capture and s.focus=='refresh'")?;
    app.dispatch("Down", "", [0.; 2], SIZE)?;
    app.check("s.focus=='previousMesh'")?;
    app.state.set("importing", true)?;
    app.click("cancelImport")?;
    app.check("s.request=='cancelImport'")?;
    app.state.set("importing", false)?;
    app.state.set("request", mlua::Nil)?;
    let stage = |app: &App| stage_assets(app, &root);
    // Enter consumes a held Refresh even if publication beats pointer release.
    let p = app.point("refresh")?;
    for event in ["down", "Enter"] {
        app.dispatch(event, "", p, SIZE)?;
    }
    app.check("s.request=='refresh'")?;
    app.state.set("request", mlua::Nil)?;
    app.state.set("importing", true)?;
    app.highlighted("cancelImport", SIZE)?;
    app.state.set("importing", false)?;
    assert_eq!(stage(&app)?.1, ["block", "globe"]);
    app.dispatch("up", "", p, SIZE)?;
    assert_eq!(app.state.get::<Option<String>>("request")?, None);
    app.check("not s.capture")?;
    app.check("s.costs.globe:find('Compiled 426') and s.costs.block:find('Compiled 282')")?;
    app.click("ledger")?;
    let ledger = app.labels(SIZE)?;
    assert!(
        ledger.contains("block/mesh.json")
            && ledger.contains("globe/mesh.json")
            && ledger.contains("remaining=")
    );
    app.click("back")?;
    app.check("s.focus=='ledger'")?;
    app.highlighted("ledger", SIZE)?;
    app.click("sceneBack")?;
    app.check("s.selected=='plinth' and s.angle==0")?;
    app.click("node:pickup")?;
    app.click("mesh")?;
    app.click("choose:")?;
    let before = app.state.get::<Table>("costs")?.get::<String>(1)?;
    app.check("d.dirty and not s.costs[3]")?;
    app.click("save")?;
    app.click("assets")?;
    app.check("s.costs[3] and s.request=='refresh'")?;
    app.state.set("request", mlua::Nil)?;
    app.click("ledger")?;
    let outdated = "Last import / Outdated sizes in bytes";
    let current = "Saved project / Bytes";
    // Check the actual compressed scene change independently of the ledger.
    let new = ax_core::cartridge::export::build(&root)?.bytes().len();
    assert_ne!(new, old);
    let check = |heading: &str, bytes: usize, scene: &str| -> Result<()> {
        let total = format!("final={bytes} remaining={}", (16 << 20) - bytes);
        let text = app.labels(SIZE)?;
        for expected in [heading, &total, scene, "    1  code main.luau"] {
            assert!(text.contains(expected), "missing {expected}: {text}");
        }
        Ok(())
    };
    check(outdated, old, "scene ax.toml compiled=641")?;
    let path = root.join("globe/mesh.json");
    let original = fs::read(&path)?;
    fs::remove_file(&path)?;
    assert!(stage(&app).is_err());
    app.check("s.costs[3]")?;
    assert_eq!(app.state.get::<Table>("costs")?.get::<String>(1)?, before);
    check(outdated, old, "scene ax.toml compiled=641")?;
    fs::write(&path, &original)?;
    app.click("refresh")?;
    app.check("s.request=='refresh' and not s.source")?;
    app.state.set("request", mlua::Nil)?;
    app.state.set("importing", true)?;
    app.highlighted("back", SIZE)?;
    let small = [560, 540];
    app.click_at("right", small)?;
    app.at("left", small)?;
    app.state.set("importing", false)?;
    stage(&app)?;
    check(current, new, "scene ax.toml compiled=636")?;
    assert!(app.at("left", small).is_err());
    app.check("not s.costs[3]")?;
    assert_ne!(app.state.get::<Table>("costs")?.get::<String>(1)?, before);
    app.click("back")?;
    app.check("s.assets and not s.panel and s.mesh=='globe'")?;
    fs::copy(root.join("block/mesh.json"), &path)?;
    app.click("refresh")?;
    app.check("s.request=='refresh'")?;
    app.state.set("request", mlua::Nil)?;
    app.click("ledger")?;
    check(
        outdated,
        new,
        "globe/mesh.json id=globe encoding=compact-static-v12 original=526",
    )?;
    stage(&app)?;
    check(
        current,
        ax_core::cartridge::export::build(&root)?.bytes().len(),
        "globe/mesh.json id=globe encoding=compact-static-v12 original=285",
    )?;
    fs::write(&path, original)?;
    app.click("back")?;
    app.click("sceneBack")?;
    app.click("source")?;
    app.serve(&scratch.0)?;
    let source = app.labels(SIZE)?;
    assert!(source.contains("main.luau  /  Read only") && source.contains("    1  local state ="));
    assert!(!source.contains("final="));
    app.click("back")?;
    app.click("undo")?;
    app.click("save")?;
    stage(&app)?;
    app.click("node:plinth")?;
    app.click("mesh")?;
    app.click("choose:globe")?;
    app.check("r.plinth.mesh=='globe'")?;
    app.click("undo")?;
    app.enter("scale1", "2")?;
    app.click("assets")?;
    let globe = root.join("globe/mesh.json");
    let saved = fs::read(&globe)?;
    fs::remove_file(&globe)?;
    for reason in ["restore", "expected an object"] {
        for key in ["Tab", "Tab", "Enter"] {
            app.dispatch(key, "", [0.; 2], small)?;
        }
        app.check("s.request=='refresh'")?;
        app.state.set("request", mlua::Nil)?;
        app.state.set("importing", true)?;
        app.highlighted("cancelImport", small)?;
        app.dispatch("Down", "", [0.; 2], small)?;
        app.check("s.focus=='previousMesh'")?;
        app.dispatch("Up", "", [0.; 2], small)?;
        let error = stage(&app).err().unwrap().to_string();
        app.state.set("importing", false)?;
        app.highlighted("refresh", small)?;
        for _ in 0..2 {
            app.dispatch("Up", "", [0.; 2], small)?;
        }
        app.check("s.focus=='sceneBack' and not s.request")?;
        assert!(
            error.contains("globe/mesh.json") && error.contains(reason),
            "{error}"
        );
        app.check("d.dirty and s.selected=='plinth' and s.mesh=='globe' and s.costs.globe:find('Compiled 426')")?;
        fs::write(&globe, b"[]")?;
    }
    fs::write(&globe, &saved)?;
    assert!(stage(&app)?.0.is_none());
    app.check("d.dirty and s.selected=='plinth' and s.mesh=='globe'")?;
    app.click("sceneBack")?;
    app.click("undo")?;
    app.check("r.plinth.scale[1]==1.5 and r.plinth.mesh=='block'")?;
    app.click("redo")?;
    app.click("save")?;
    drop(app);
    let cold = App::start(Some(&root))?;
    cold.check("not d.dirty and r.plinth.scale[1]==2 and r.plinth.parent=='stand'")?;
    cold.click("node:plinth")?;
    cold.click("assets")?;
    cold.click("nextMesh")?;
    stage(&cold)?;
    cold.click("ledger")?;
    let config = root.join("ax.toml");
    let original_config = fs::read_to_string(&config)?;
    fs::rename(root.join("globe"), root.join("ball"))?;
    fs::write(
        &config,
        original_config.replace("globe/mesh.json", "ball/mesh.json"),
    )?;
    let error = stage(&cold).err().unwrap().to_string();
    assert!(error.contains("Return to Assets"), "{error}");
    assert!(cold.labels(SIZE)?.contains("globe/mesh.json"));
    cold.click("back")?;
    let renamed = stage(&cold)?.0.unwrap();
    renamed.click("ledger")?;
    assert!(renamed.labels(SIZE)?.contains("ball/mesh.json"));
    renamed.check("s.selected=='plinth' and s.mesh=='globe'")?;
    fs::rename(root.join("ball"), root.join("globe"))?;
    fs::write(&config, original_config)?;
    let path = root.join("globe/mesh.json");
    let original = fs::read(&path)?;
    fs::write(&path, "{}")?;
    assert!(cold.project.as_ref().unwrap().reload().is_err());
    cold.check("r.plinth.scale[1]==2")?;
    fs::write(&path, original)?;
    cold.project
        .as_ref()
        .unwrap()
        .reload()
        .map_err(|e| e.detail)?;
    assert_eq!(
        ax_core::cartridge::export::build(&root)?
            .report()
            .meshes
            .len(),
        2
    );
    // At minimum window size the linked-code row pushes the total onto page two.
    let mut meshes = String::from("[meshes]\n");
    for i in 0..10 {
        let name = format!("prop{i}");
        fs::create_dir(root.join(&name))?;
        fs::copy(&path, root.join(&name).join("mesh.json"))?;
        meshes.push_str(&format!("{name} = \"{name}/mesh.json\"\n"));
    }
    fs::write(&config, cold.source()?.replace("[meshes]", &meshes))?;
    let entry = root.join("main.luau");
    let main = fs::read_to_string(&entry)?;
    fs::write(root.join("extra.luau"), "--@module game 1\nreturn {}")?;
    fs::write(&entry, format!("--@import extra extra\n{main}"))?;
    let large = App::start(Some(&root))?;
    large.click("assets")?;
    large.state.set("request", mlua::Nil)?;
    stage(&large)?;
    fs::write(&entry, main)?;
    large.click("refresh")?;
    large.state.set("request", mlua::Nil)?;
    large.click("ledger")?;
    large.click_at("next", small)?;
    assert!(large.labels(small)?.contains("   18  final="));
    stage(&large)?;
    let page = large.labels(small)?;
    for label in [current, "    1  code main.luau", "   17  final="] {
        assert!(page.contains(label), "{page}");
    }
    assert!(!page.contains("Previous") && !page.contains("Next"));
    large.highlighted("back", small)?;
    large.dispatch("Down", "", [0.; 2], small)?;
    large.highlighted("right", small)?;
    large.click("back")?;
    large.click("sceneBack")?;
    large.click("node:plinth")?;
    for (pager, held) in [
        ("nextChoices", true),
        ("previousChoices", true),
        ("nextChoices", false),
        ("previousChoices", false),
    ] {
        large.click_at("mesh", small)?;
        if pager == "previousChoices" {
            large.click_at("nextChoices", small)?;
        }
        let p = large.at(pager, small)?;
        if held {
            large.dispatch("down", "", p, small)?;
        } else {
            for _ in 0..5 {
                large.dispatch("Back", "", p, small)?;
                if large.state.get::<String>("focus")? == pager {
                    break;
                }
            }
        }
        large.highlighted(pager, small)?;
        large.dispatch("resize", "", p, SIZE)?;
        assert!(large.at(pager, SIZE).is_err());
        large.highlighted("choose:prop9", SIZE)?;
        if held {
            large.dispatch("up", "", p, SIZE)?;
        }
        large.check("not s.capture and not d.dirty and r.plinth.mesh=='block'")?;
        large.dispatch("Up", "", p, SIZE)?;
        large.highlighted("choose:prop8", SIZE)?;
        large.dispatch("resize", "", p, small)?;
        let last = if pager == "nextChoices" {
            "choose:globe"
        } else {
            "choose:prop2"
        };
        large.highlighted(last, small)?;
        large.dispatch("Escape", "", p, small)?;
        large.check("s.focus=='mesh' and not d.dirty")?;
    }
    large.click_at("mesh", small)?;
    assert!(large.at("choose:prop2", small).is_err());
    large.click_at("nextChoices", small)?;
    large.dispatch("Enter", "", [0.; 2], small)?;
    large.check("r.plinth.mesh=='prop2' and s.focus=='mesh'")?;
    large.click_at("undo", small)?;
    large.check("not d.dirty and r.plinth.mesh=='block'")?;
    large.click_at("mesh", small)?;
    large.click_at("nextChoices", small)?;
    large.click_at("previousChoices", small)?;
    large.click_at("choose:globe", small)?;
    large.check("r.plinth.mesh=='globe' and s.focus=='mesh'")?;
    large.click("undo")?;
    large.click("assets")?;
    large.click("nextMesh")?;
    large.click("refresh")?;
    large.state.set("importing", true)?;
    let p = large.at("cancelImport", small)?;
    large.dispatch("down", "", p, small)?;
    fs::write(&config, cold.source()?)?;
    let shorter = stage(&large)?.0.unwrap();
    shorter.highlighted("refresh", small)?;
    shorter.dispatch("up", "", p, small)?;
    shorter.dispatch("Down", "", [0.; 2], small)?;
    shorter.highlighted("previousMesh", small)?;
    shorter.check("s.selected=='plinth' and s.mesh=='globe' and not s.request")?;
    let empty = cold
        .source()?
        .lines()
        .filter(|l| !l.starts_with("mesh =") && !l.contains("mesh.json") && *l != "[meshes]")
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(&config, empty)?;
    let empty = stage(&shorter)?.0.unwrap();
    empty.highlighted("sceneBack", small)?;
    empty.dispatch("Enter", "", [0.; 2], small)?;
    empty.check("not s.assets and s.selected=='plinth'")?;
    Ok(())
}

fn moved_pickup(root: &Path) -> Result<(std::path::PathBuf, usize)> {
    use crate::devkit::Job;
    let src = root.join("source");
    crate::examples::EXAMPLES
        .iter()
        .find(|e| e.name == "pickup")
        .unwrap()
        .copy(&src)?;
    let path = root.join("Moved game.AXROM");
    let output = root.join("export.axrom");
    let job = Job::export(&src, &output)?;
    let report = job.candidate.report();
    let size = report.final_bytes;
    let mesh = report.meshes.first().unwrap();
    assert_eq!(
        (mesh.stored, mesh.resident, mesh.planned_graphics),
        (135, 151, 108)
    );
    assert!(job.publish()?.is_none());
    fs::rename(output, &path)?;
    fs::remove_dir_all(src)?;
    Ok((path, size))
}

fn room_roms(root: &Path) -> Result<[std::path::PathBuf; 2]> {
    let src = root.join("source");
    copy_room(&src)?;
    let export = |name: &str| -> Result<_> {
        let path = root.join(name);
        let output = src.join("export.axrom");
        crate::devkit::Job::export(&src, &output)?.publish()?;
        fs::rename(output, &path)?;
        use sha2::{Digest, Sha256};
        println!("{name} {:x}", Sha256::digest(fs::read(&path)?));
        Ok(path)
    };
    let room = export("room.axrom")?;
    // Narrow only the globe and subdivide its first face around its centroid.
    let globe = src.join("globe/mesh.json");
    let mut data: serde_json::Value = serde_json::from_slice(&fs::read(&globe)?)?;
    let positions = data["positions"].as_array_mut().unwrap();
    for p in &mut *positions {
        p[0] = (p[0].as_f64().unwrap() * 0.5).into();
    }
    positions.push(serde_json::json!([-0.229397, 0.458794, 0.458794]));
    let triangles = data["triangles"].as_array_mut().unwrap();
    assert_eq!(triangles[0], serde_json::json!([0, 11, 5]));
    triangles.splice(
        0..1,
        [[0, 11, 12], [11, 5, 12], [5, 0, 12]].map(serde_json::Value::from),
    );
    fs::write(globe, data.to_string())?;
    let narrow = export("narrow.axrom")?;
    fs::remove_dir_all(src)?;
    Ok([room, narrow])
}

#[test]
fn meshless_cartridge_keeps_console_action() -> Result<()> {
    let scratch = projects::Scratch::new()?;
    let path = scratch.0.join("queries.axrom");
    let cart = ax_core::cartridge::export::build(Path::new("examples/queries"))?;
    cart.publish(&path)?;
    let mut app = App::start(None)?;
    app.inspect(&path, |_| panic!("no mesh"))?;
    assert_eq!(app.state.get::<usize>("romCount")?, 0);
    app.click("run")?;
    assert_eq!(app.state.get::<String>("request")?, "console");
    Ok(())
}

#[test]
fn moved_room() -> Result<()> {
    let scratch = projects::Scratch::new()?;
    let root = &scratch.0;
    let [path, narrow] = room_roms(root)?;
    let mut app = App::start(None)?;
    let geometry = |m: &ax_core::cartridge::MeshAsset<'_>| Ok(m.parts[0].geometry().to_vec());
    let block = app.preview(Some(&path), geometry)?.unwrap();
    let labels = app.labels(SIZE)?;
    assert_eq!(
        labels
            .matches("mesh block / zstd   stored 149   decoded 282")
            .count(),
        1
    );
    assert!(
        labels.contains("mesh globe / zstd   stored 194   decoded 426"),
        "{labels}"
    );
    let small = [560, 540];
    app.click_at("next", small)?;
    let page = app.labels(small)?;
    assert!(page.contains("Scene preview unavailable"), "{page}");
    app.click_at("model", small)?;
    app.dispatch("Down", "", [0.; 2], small)?;
    app.highlighted("previousMesh", small)?;
    app.dispatch("Enter", "", [0.; 2], small)?;
    assert_eq!(app.state.get::<String>("request")?, "romMesh");
    let globe = app.preview(None, geometry)?.unwrap();
    assert_eq!((block.len(), globe.len()), (240, 384));
    let preview = app.labels(small)?;
    assert!(preview.contains("Mesh 2 / 2   globe"));
    app.state.set("opening", true)?;
    app.highlighted("cancelOpen", small)?;
    assert!(!app.state.get::<bool>("view")? && app.state.get::<bool>("showMesh")?);
    app.state.set("opening", mlua::Nil)?;
    assert_eq!(app.labels(small)?, preview);
    app.click_at("orbit", small)?;
    app.click_at("nextMesh", small)?;
    assert_eq!(app.preview(None, geometry)?.unwrap(), block);
    assert_eq!(app.state.get::<f32>("orbit")?, 0.);
    app.click_at("model", small)?;
    assert_eq!(app.labels(small)?, page);
    app.click("nextMesh")?;
    fs::copy(&narrow, &path)?;
    app.preview::<()>(None, |_| panic!("replaced ROM preview"))?;
    assert!(app.labels(SIZE)?.contains("ROM changed"));
    assert!(app.point("run").is_err() && app.point("model").is_err());
    assert_eq!(app.preview(Some(&path), geometry)?.unwrap(), block);
    assert!(
        app.labels(SIZE)?
            .contains("mesh globe / zstd   stored 210   decoded 462")
    );
    app.click("model")?;
    app.click("nextMesh")?;
    assert_eq!(app.preview(None, geometry)?.unwrap().len(), 420);
    app.click("previousMesh")?;
    assert_eq!(app.preview(None, geometry)?.unwrap(), block);
    assert!(app.project.is_none() && app.play.is_none() && app.serve(root)?.is_none());
    let mut changed = fs::read(&path)?;
    assert_eq!(changed, fs::read(narrow)?);
    // A same-size replacement must fail identity before the reader can
    // process a new envelope or any of its load-time recipes.
    changed[0] ^= 1;
    fs::write(&path, changed)?;
    app.click("nextMesh")?;
    app.preview::<()>(None, |_| panic!("replaced ROM preview"))?;
    assert!(app.labels(SIZE)?.contains("ROM changed"));
    Ok(())
}

#[test]
fn moved_rom() -> Result<()> {
    use sha2::{Digest, Sha256};
    let scratch = projects::Scratch::new()?;
    let root = &scratch.0;
    let (path, size) = moved_pickup(root)?;
    let good = fs::read(&path)?;
    let mut app = App::start(None)?;
    let check = |a: &mut App| -> Result<()> {
        a.inspect(&path, |m| assert_eq!(m.parts[0].geometry().len(), 108))?;
        assert_eq!(a.rom.as_ref().unwrap().hash[..], Sha256::digest(&good)[..]);
        let labels = a.labels(SIZE)?;
        for expected in [
            "Session: not checked",
            "Execution: not run",
            "pickup-duel",
            "Seats 2   Teams [1,1]",
            "move / button",
            "stored 135   decoded 151",
            "planned GPU 108",
            &format!("Packaged {size}"),
        ] {
            assert!(labels.contains(expected), "{labels}");
        }
        assert!(!labels.contains("local reward"));
        assert!(a.project.is_none() && a.play.is_none() && a.serve(root)?.is_none());
        assert_eq!(fs::read_dir(root)?.count(), 1);
        assert_eq!(fs::read(&path)?, good);
        Ok(())
    };
    check(&mut app)?;
    assert!(Screen::rom_drop(&path));
    for name in ["lower.axrom", "mixed.aXrOm"] {
        let copy = root.join(name);
        fs::copy(&path, &copy)?;
        assert!(Screen::rom_drop(&copy));
        app.inspect(&copy, |_| {})?;
        assert_eq!(app.rom.as_ref().unwrap().path, copy);
        fs::remove_file(&copy)?;
    }
    assert!(!Screen::rom_drop(&root.join("other.bin")));
    let missing = root.join("missing.axrom");
    let error = app.inspect(&missing, |_| {}).unwrap_err().to_string();
    assert!(error.starts_with("cannot open ROM:") && error.contains("os error"));
    assert!(app.rom.is_none() && app.point("run").is_err());
    fs::create_dir(&missing)?;
    assert!(!Screen::rom_drop(&missing));
    fs::remove_dir(&missing)?;
    check(&mut app)?;
    println!("Moved {size} bytes SHA-256 {:x}", Sha256::digest(&good));
    let stage = projects::Scratch::new()?;
    let dest = stage.0.join("game.axrom");
    fs::write(&dest, b"occupied")?;
    let error =
        crate::devkit::open_inspected(&stage.0, &path, &app.rom.as_ref().unwrap().hash, None)
            .err()
            .unwrap()
            .to_string();
    assert!(
        error.starts_with("cannot copy ROM to temporary file:") && error.contains("os error"),
        "{error}"
    );
    assert_eq!(fs::read(dest)?, b"occupied");
    drop(stage);
    check(&mut app)?;
    for len in [12, 16_777_215, 16_777_216, 16_777_217] {
        let p = app.point("run")?;
        app.dispatch("down", "", p, SIZE)?;
        fs::File::options().write(true).open(&path)?.set_len(len)?;
        let error = app
            .inspect(&path, |_| panic!("invalid mesh preview"))
            .unwrap_err()
            .to_string();
        println!("{len}: {error}");
        assert_eq!(error.contains("exceeds 16777216"), len > 16_777_216);
        app.dispatch("up", "", p, SIZE)?;
        assert!(app.rom.is_none() && app.point("run").is_err() && app.serve(root)?.is_none());
        fs::write(&path, &good)?;
        check(&mut app)?;
    }
    app.click("run")?;
    assert_eq!(app.state.get::<String>("request")?, "console");
    fs::write(&path, b"changed")?;
    assert!(
        app.serve(root)
            .unwrap_err()
            .to_string()
            .contains("ROM changed")
    );
    assert!(app.play.is_none());
    fs::write(&path, &good)?;
    let project = root.join("edit");
    crate::examples::EXAMPLES
        .iter()
        .find(|e| e.name == "workshop")
        .unwrap()
        .copy(&project)?;
    let mut editor = App::start(Some(&project))?;
    editor.enter("field:target", "25")?;
    editor.dispatch("close", "", [0.; 2], SIZE)?;
    editor.inspect(&path, |_| {})?;
    editor.dispatch("close", "", [0.; 2], SIZE)?;
    editor.check("not s.close and s.dirty")?;
    editor.click("back")?;
    editor.highlighted("tree", SIZE)?;
    editor.check("s.dirty and r.training.properties.target==25 and not s.romLine")?;

    let room = root.join("room");
    copy_room(&room)?;
    let mut editor = App::start(Some(&room))?;
    editor.click("node:plinth")?;
    editor.click("assets")?;
    editor.click("nextMesh")?;
    editor.inspect(&path, |_| {})?;
    editor.click("back")?;
    editor.highlighted("sceneBack", SIZE)?;
    editor.check("not s.request and not s.romLine")?;
    editor.inspect(&path, |_| {})?;
    assert!(editor.inspect(&missing, |_| {}).is_err());
    assert!(editor.point("run").is_err());
    editor.dispatch("Escape", "", [0.; 2], SIZE)?;
    editor.highlighted("sceneBack", SIZE)?;
    editor.dispatch("Down", "", [0.; 2], SIZE)?;
    editor.highlighted("refresh", SIZE)?;
    editor.dispatch("Up", "", [0.; 2], SIZE)?;
    editor.dispatch("Enter", "", [0.; 2], SIZE)?;
    editor.highlighted("assets", SIZE)?;
    editor.check("s.selected=='plinth' and s.mesh=='globe' and not s.request")?;
    assert!(editor.play.is_none());
    Ok(())
}

#[test]
fn preview_uses_native_size_until_allocation_fails() {
    let budgets = Budgets::new(32 << 20);
    let size = [1136, 614];
    for (limit, expected) in [(1136, Some(size)), (900, Some([568, 307])), (0, None)] {
        let result = App::preview_target(&budgets, size, 0, false, |[w, h]| {
            (w <= limit).then_some([w, h])
        });
        assert_eq!(result.map(|(s, _)| s), expected);
        assert_eq!(budgets.usage(Pool::PlannedGraphics).live, 0);
        assert_eq!(budgets.usage(Pool::Display).live, 0);
    }
}

// Check the visible bitmap, not the unbounded Luau label.
fn painted_text(app: &App, size: [u32; 2], left: i32, top: i32, expected: &str) -> Result<()> {
    use font8x8::{BASIC_FONTS, UnicodeFonts};
    let bitmap = |ch| {
        BASIC_FONTS
            .get(ch)
            .unwrap_or_else(|| BASIC_FONTS.get('?').unwrap())
    };
    let mut visible = vec![[0u8; 8]; expected.chars().count()];
    for q in app.dispatch("paint", "", [0.; 2], size)? {
        let canvas::Image::Glyph(canvas::LABEL_FONT, code) = q.image else {
            continue;
        };
        let [x, y, w, h] = q.dst;
        let col = x - left - 8;
        if q.clip[0] != left || y != top || col < 0 {
            continue;
        }
        assert_eq!((w, h, col % 8), (8, 8, 0));
        let Some(ink) = visible.get_mut(col as usize / 8) else {
            continue;
        };
        let glyph = bitmap(char::from_u32(code).unwrap());
        for (j, bits) in glyph.into_iter().enumerate() {
            if (q.clip[1]..q.clip[3]).contains(&(y + j as i32)) {
                let width = (q.clip[2] - x).clamp(0, 8);
                ink[j] |= bits & ((1u16 << width) - 1) as u8;
            }
        }
    }
    for (bits, ch) in visible.iter().zip(expected.chars()) {
        assert_eq!(
            *bits,
            bitmap(ch),
            "{size:?}: expected {expected}, got {:?}",
            app.labels(size)?
        );
    }
    Ok(())
}

fn painted_error(app: &mut App, root: &Path, left: i32, expected: &str) -> Result<()> {
    let message = match app.serve(root) {
        Err(e) => e.to_string(),
        Ok(None) if app.worker.is_some() => wait_for_console(app, 5)?,
        Ok(_) => panic!("expected refusal"),
    };
    assert!(!app.busy() && !message.contains("ax-preview-"));
    app.state.set("message", message.as_str())?;
    for size in [[560, 540], SIZE] {
        painted_text(app, size, left, size[1] as i32 - 24, expected)?;
    }
    Ok(())
}

#[test]
fn named_suite_inputs() -> Result<()> {
    use crate::devkit::suite;

    let scratch = projects::Scratch::new()?;
    let dir = scratch.0.join("game");
    crate::examples::EXAMPLES
        .iter()
        .find(|e| e.name == "pickup")
        .unwrap()
        .copy(&dir)?;
    let spec = dir.join("full match.json");
    let mut data: serde_json::Value = serde_json::from_slice(&fs::read(dir.join("tests.json"))?)?;
    let open = || suite::open(&dir, "full match.json", Some("tie"), false, None);
    fs::write(&spec, data.to_string())?;
    open()?;
    data["session"] = serde_json::Value::Null;
    fs::write(&spec, data.to_string())?;
    let error = open().err().unwrap().to_string();
    assert!(error.contains("full match.json") && error.contains("null"));

    fs::rename(dir.join("session.json"), dir.join("crew night.json"))?;
    data["session"] = "session.json".into();
    fs::write(&spec, data.to_string())?;
    assert!(open().err().unwrap().to_string().contains("session.json"));
    // Validation of the default suite must require its explicit roster too.
    fs::write(dir.join("tests.json"), data.to_string())?;
    let invalid = |file: &str| -> Result<String> {
        let mut bytes = Vec::new();
        assert!(crate::devkit::validate::run(&dir, None, true, &mut bytes).is_err());
        let report: serde_json::Value = serde_json::from_slice(&bytes)?;
        let errors = report["errors"].as_array().unwrap();
        assert_eq!(errors.len(), 1, "{report}");
        assert_eq!(errors[0]["location"], file);
        Ok(errors[0]["detail"].as_str().unwrap().to_owned())
    };
    invalid("session.json")?;
    let primary = dir.join("session.json");
    fs::write(&primary, b"[]")?;
    invalid("session.json")?;
    fs::remove_file(&primary)?;
    data["session"] = "crew night.json".into();
    fs::write(&spec, data.to_string())?;
    fs::write(dir.join("tests.json"), data.to_string())?;
    crate::devkit::validate::run(&dir, None, true, &mut Vec::new())?;

    // The selected test session must not mask a bad Play/Check session.
    let crew = dir.join("crew night.json");
    let original = fs::read(&crew)?;
    let mut other: serde_json::Value = serde_json::from_slice(&original)?;
    other["mode"] = "other".into();
    for broken in ["[]", &other.to_string()] {
        fs::write(&primary, broken)?;
        invalid("session.json")?;
    }
    open()?;
    fs::write(&primary, &original)?;
    fs::write(&crew, other.to_string())?;
    invalid("crew night.json")?;

    // Only the test session owns the scenario's seed and player count.
    other = serde_json::from_slice(&original)?;
    other["seed"] = 3.into();
    fs::write(&crew, other.to_string())?;
    assert!(invalid("tests.json")?.contains("expect.seed"));
    fs::write(&crew, original)?;
    fs::write(&primary, other.to_string())?;
    crate::devkit::validate::run(&dir, None, true, &mut Vec::new())?;
    data["scenarios"][0]["held"] = serde_json::json!([1]);
    data["scenarios"][0]["expect"]["scores"] = serde_json::json!([1]);
    fs::write(dir.join("tests.json"), data.to_string())?;
    let problem = invalid("tests.json")?;
    assert!(
        problem.contains("crew night.json player_count"),
        "{problem}"
    );

    let inputs = ["full match.json", "crew night.json"];
    for file in inputs {
        let path = dir.join(file);
        fs::write(&path, fs::read_to_string(&path)? + " ")?;
    }
    let saved = open()?;
    let mut run = suite::Run::default();
    for file in ["tests.json", "session.json"] {
        fs::write(dir.join(file), b"{}")?;
    }
    saved.verify_reload(&run.cancel)?;
    // Equal-size edits to valid JSON must also invalidate the snapshot.
    for file in inputs {
        let path = dir.join(file);
        let original = fs::read(&path)?;
        let mut edit = original.clone();
        *edit.last_mut().unwrap() = b'\t';
        fs::write(&path, edit)?;
        let reload = saved.verify_reload(&run.cancel).unwrap_err();
        let finish = run.finish(&saved, true).unwrap_err();
        for error in [reload, finish] {
            assert!(error.to_string().contains(file));
        }
        fs::write(path, original)?;
    }
    run.verify_inputs(&saved)?;
    Ok(())
}

#[test]
fn test_selection() -> Result<()> {
    let scratch = projects::Scratch::new()?;
    let root = &scratch.0;
    let dir = root.join("game");
    crate::examples::EXAMPLES
        .iter()
        .find(|e| e.name == "queries")
        .unwrap()
        .copy(&dir)?;
    let mut app = App::start(Some(&dir))?;
    assert!(!app.state.get::<bool>("request")?);
    let path = dir.join("tests.json");
    let mut data = fs::read(&path)?;
    // The suite is an editable document, read at selection and again on run.
    data.resize(INPUT_BYTES - 1, b' ');
    fs::remove_file(&path)?;
    app.click("test")?;
    for control in ["missing", "tests.json:"] {
        app.serve(root)?;
        wait_for_console(&mut app, 5)?;
        assert!(app.labels(SIZE)?.contains(control));
        assert!(app.point("suite").is_err());
        fs::write(&path, b"{}")?;
        app.click("reload")?;
    }
    fs::write(&path, &data)?;
    // The CLI has no editor grant. It must still reject changed saved inputs.
    let saved = crate::devkit::suite::open(&dir, "tests.json", None, false, None)?;
    let run = crate::devkit::suite::Run::default();
    run.verify_inputs(&saved)?;
    for file in ["main.luau", "session.json", "tests.json"] {
        let input = dir.join(file);
        let bytes = fs::read(&input)?;
        let mut edited = bytes.clone();
        edited.push(b' ');
        fs::write(&input, edited)?;
        assert!(
            run.verify_inputs(&saved)
                .unwrap_err()
                .to_string()
                .contains(file)
        );
        fs::write(input, bytes)?;
        run.verify_inputs(&saved)?;
    }
    app.serve(root)?;
    assert!(app.busy());
    assert!(app.labels(SIZE)?.contains("Preparing tests"));
    assert!(app.point("suite").is_err());
    app.dispatch("resize", "", [0.; 2], SIZE)?;
    app.dispatch("Escape", "", [0.; 2], SIZE)?;
    app.serve(root)?;
    assert!(app.labels(SIZE)?.contains("Cancelling"));
    wait_for_console(&mut app, 5)?;
    assert!(app.labels(SIZE)?.contains("Cancelled"));
    assert!(app.point("suite").is_err());
    app.highlighted("reload", SIZE)?;

    // An edit before collection invalidates even a successfully built snapshot.
    let manifest = dir.join("ax.toml");
    let original = fs::read_to_string(&manifest)?;
    app.click("reload")?;
    app.serve(root)?;
    use std::io::Write;
    fs::OpenOptions::new()
        .append(true)
        .open(&manifest)?
        .write_all(b"\n")?;
    wait_for_console(&mut app, 5)?;
    assert!(app.labels(SIZE)?.contains("ax.toml changed"));
    assert!(app.point("suite").is_err());
    fs::write(&manifest, original)?;
    app.click("reload")?;
    app.serve(root)?;
    wait_for_console(&mut app, 5)?;
    assert!(app.labels(SIZE)?.contains("lanes"));
    app.click("frames")?;
    assert!(app.labels(SIZE)?.contains("Frames: on"));
    app.click("case")?;
    app.serve(root)?;
    wait_for_console(&mut app, 5)?;
    assert!(app.labels(SIZE)?.contains("unsupported"));
    assert_eq!(fs::read_dir(root)?.count(), 1);
    app.click("back")?;
    app.highlighted("test", SIZE)?;
    app.click("test")?;
    app.serve(root)?;
    app.click("stop")?;
    app.serve(root)?;
    wait_for_console(&mut app, 5)?;
    assert!(app.labels(SIZE)?.contains("Cancelled"));
    app.click("reload")?;
    app.serve(root)?;
    app.restart()?;
    assert!(!app.busy() && !app.poll()?);
    assert!(app.point("suite").is_err());
    app.click("test")?;
    app.serve(root)?;
    // Screen::load swaps the entire App. No pending worker belongs to its successor.
    let other = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/queries");
    app = App::start(Some(&other))?;
    assert!(app.project.as_ref().unwrap().saved_current());
    assert!(!app.busy() && !app.poll()?);
    assert!(!app.state.get::<bool>("cases")?);
    app.click("test")?;
    app.serve(root)?;
    app.dispatch("close", "", [0.; 2], SIZE)?;
    assert!(app.state.get::<bool>("close")?);
    drop(app);
    assert_eq!(fs::read_dir(root)?.count(), 1);

    let mut spec: serde_json::Value = serde_json::from_slice(&data)?;
    spec["scenarios"][0]["frames"] = "picture.json".into();
    fs::write(&path, serde_json::to_vec(&spec)?)?;
    let dir = dir.canonicalize()?;
    let cancel = Arc::default();
    let open = || {
        crate::devkit::suite::open(
            &dir,
            "tests.json",
            None,
            false,
            Some((SOURCES, Arc::clone(&cancel))),
        )
    };
    open()?.verify_reload(&cancel)?;
    let image = dir.join("picture.json");
    fs::write(&image, b"{}")?;
    let pinned = open()?;
    fs::write(image, b"[]")?;
    assert!(
        pinned
            .verify_reload(&cancel)
            .unwrap_err()
            .to_string()
            .contains("picture.json changed")
    );
    run.verify_inputs(&pinned)?;
    // Cancellation wins before discovery tries to read a required plan.
    spec["scenarios"][0]["audio"] = "absent.json".into();
    fs::write(&path, serde_json::to_vec(&spec)?)?;
    assert!(open().err().unwrap().to_string().contains("absent.json"));
    cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(open().err().unwrap().to_string(), "Cancelled");
    Ok(())
}

#[test]
fn compare_cartridge_sizes_on_the_saved_copy() -> Result<()> {
    let scratch = projects::Scratch::new()?;
    let root = scratch.0.join("room");
    copy_room(&root)?;
    let app = App::start(Some(&root))?;
    let narrow = [560, 540];
    app.click_at("assets", narrow)?;
    app.state.set("request", mlua::Nil)?;
    stage_assets(&app, &root)?;
    let build = ax_core::cartridge::export::build(&root)?;
    let first = build.bytes().len();
    app.click_at("ledger", narrow)?;
    assert!(
        app.point("playtest").is_err(),
        "Refresh did not publish a ROM"
    );
    app.click_at("budget", narrow)?;
    let before = app.labels(narrow)?;
    assert!(
        before.contains(&format!("ROM size  {first} / 16777216 B")),
        "{before}"
    );
    assert!(before.contains("Meshes") && before.contains("Container"));
    let mesh_bytes = build
        .report()
        .meshes
        .iter()
        .map(|m| m.stored)
        .sum::<usize>();
    let expected = ((narrow[0] as usize - 32) * mesh_bytes / first) as i32;
    assert!(
        app.dispatch("paint", "", [0.; 2], narrow)?
            .iter()
            .any(|q| q.rgba == 0x28c6a3ff && q.dst[2] == expected),
        "mesh bar should span {expected} pixels"
    );
    app.click_at("pinSize", narrow)?;
    app.click_at("back", narrow)?;

    // A failed comparison can be pinned, but never displaces a loaded preview.
    let costs = app.state.get::<Table>("costs")?;
    app.import_failed(&"ROM size [################] 16780470 / 16777216 B\nOver by 3254 B\n")?;
    app.click_at("ledger", narrow)?;
    assert!(
        app.labels(narrow)?
            .contains(&format!("{} B larger", 16780470 - first))
    );
    assert!(
        app.dispatch("paint", "", [0.; 2], narrow)?
            .iter()
            .any(|q| q.rgba == 0xff975fff)
    );
    app.click_at("pinSize", narrow)?;
    app.click_at("pinSize", narrow)?;
    assert_eq!(app.state.get::<Table>("costs")?, costs);
    app.click_at("back", narrow)?;
    app.import_failed(&"Missing asset")?;
    app.click_at("ledger", narrow)?;
    assert!(app.at("pinSize", narrow).is_err());
    app.click_at("back", narrow)?;

    let config = root.join("ax.toml");
    fs::write(
        &config,
        format!("title = \"After\"\n{}", fs::read_to_string(&config)?),
    )?;
    let changed = stage_assets(&app, &root)?
        .0
        .expect("refresh reopens project");
    let after = ax_core::cartridge::export::build(&root)?.bytes().len();
    assert_ne!(first, after);
    changed.click_at("ledger", narrow)?;
    changed.click_at("budget", narrow)?;
    for size in [narrow, SIZE] {
        let text = changed.labels(size)?;
        assert!(
            text.contains(&format!("ROM size  {after} / 16777216 B")),
            "{text}"
        );
        assert!(
            text.contains(&format!("{} B saved", 16780470 - after)),
            "{text}"
        );
    }
    changed.click_at("pinSize", narrow)?;
    assert!(!changed.labels(narrow)?.contains("16780470"));
    Ok(())
}

#[test]
fn atlas_open_status() -> Result<()> {
    let scratch = projects::Scratch::new()?;
    let room = scratch.0.join("room");
    let cold = scratch.0.join("cold");
    copy_room(&room)?;
    copy_room(&cold)?;
    let sheet = |name: &str, w, h| -> Result<()> {
        let mut encoder = oxiarc_png::Encoder::new(fs::File::create(cold.join(name))?, w, h);
        encoder.set_color(oxiarc_png::ColorType::Rgba);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&vec![0; (w * h * 4) as usize])?;
        writer.finish()?;
        Ok(())
    };
    let manifest = cold.join("ax.toml");
    let config = fs::read_to_string(&manifest)?;
    sheet("sheet.png", 1024, 960)?;
    for (id, w, h) in [(7, 1024, 256), (u32::MAX, 65536, 1)] {
        fs::write(
            &manifest,
            format!(
                "{config}\n[atlases]\n3='sheet.png'\n4='sheet.png'\n5='sheet.png'\n6='sheet.png'\n{id}='last.png'"
            ),
        )?;
        sheet("last.png", w, h)?;
        if id == 7 {
            // These five sheets exceed the download ceiling before compression.
            App::start(Some(&cold))?;
            let build = ax_core::cartridge::export::build(&cold)?;
            assert!(build.report().packed_bytes() > 16 << 20);
            assert!(build.bytes().len() < 16 << 20);
            let budgets = Budgets::new(32 << 20);
            let mut slot = ax_core::cartridge::budget::CartridgeSlot::new(&budgets);
            slot.read_rom(build.bytes(), None)?;
            assert_eq!(slot.installed().unwrap().atlases().count(), 5);
            continue;
        }
        // Screen::load reports the failed open on the previous app, not a new ledger.
        let message = App::start(Some(&cold))
            .err()
            .expect("invalid atlas")
            .to_string();
        let action = format!("{id}: reduce atlas dimensions.");
        for (root, left) in [(Some(room.as_path()), 250), (None, 92)] {
            let app = App::start(root)?;
            app.state.set("message", message.as_str())?;
            for size in [[560, 540], SIZE] {
                painted_text(&app, size, left, size[1] as i32 - 24, &action)?;
            }
            // A line break should paint as a blank cell, not a fallback glyph.
            let prefix = format!("{action} atlas block=");
            painted_text(&app, SIZE, left, SIZE[1] as i32 - 24, &prefix)?;
            if let Some(root) = root {
                app.click("assets")?;
                stage_assets(&app, root)?;
                app.state.set("message", message.as_str())?;
                painted_text(&app, SIZE, 8, SIZE[1] as i32 - 50, &prefix)?;
                app.click("ledger")?;
                app.state.set("message", message.as_str())?;
                painted_text(&app, SIZE, 8, SIZE[1] as i32 - 24, &prefix)?;
                app.check("not s.dirty and s.costs and not s.importError")?;
            }
        }
    }
    sheet("last.png", 1023, 255)?;
    App::start(Some(&cold))?;
    Ok(())
}

#[test]
fn project_input_status() -> Result<()> {
    let scratch = projects::Scratch::new()?;
    let root = &scratch.0;
    let dir = root.join("q");
    crate::examples::EXAMPLES
        .iter()
        .find(|e| e.name == "queries")
        .unwrap()
        .copy(&dir)?;
    let mut app = App::start(Some(&dir))?;
    for (op, name, label) in [
        ("source", "main.luau", "main.luau:1"),
        ("run", "main.luau", "main.luau:1"),
        ("run", "session.json", "session.json"),
    ] {
        let path = dir.join(name);
        let data = fs::read(&path)?;
        let mut check = |why: &str| -> Result<()> {
            app.click_at(op, [560, 540])?;
            painted_error(&mut app, root, 250, &format!("{label}: {why}"))
        };
        fs::remove_file(&path)?;
        if name != "session.json" {
            check("missing; restore file")?;
        }
        fs::create_dir(&path)?;
        check("folder; check path")?;
        fs::remove_dir(&path)?;
        fs::write(&path, data)?;
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let _locked = fs::File::options().read(true).share_mode(0).open(&path)?;
            check("locked; close file")?;
        }
    }
    app.click_at("source", [560, 540])?;
    app.serve(root)?;
    assert_eq!(
        app.entry.as_deref().unwrap(),
        &fs::read_to_string(dir.join("main.luau"))?
    );
    crate::devkit::Job::project(
        &dir,
        &root.join("retry"),
        false,
        Some((INPUT_BYTES.into(), Default::default())),
    )?;
    Ok(())
}

#[test]
fn duplicate_folder_limit() -> Result<()> {
    let scratch = projects::Scratch::new()?;
    let root = &scratch.0;
    let mut app = App::start(None)?;
    app.click("examples")?;
    app.click("example:queries")?;
    for (bad, rule) in [
        ("", "use 1-128 bytes"),
        ("a/b", "use ASCII letters, digits or . _ -"),
    ] {
        app.enter("copy", bad)?;
        painted_error(&mut app, root, 8, &format!("Invalid folder name: {rule}"))?;
        app.dispatch("Escape", "", [0.; 2], SIZE)?;
    }
    app.click("copy")?;
    assert!(app.labels(SIZE)?.contains("128"));
    let name = "a".repeat(128);
    app.dispatch("text", &name, [0.; 2], SIZE)?;
    app.dispatch("text", "a", [0.; 2], SIZE)?;
    app.dispatch("Enter", "", [0.; 2], SIZE)?;
    painted_error(&mut app, root, 8, "Invalid folder name: use 1-128 bytes")?;
    assert_eq!(fs::read_dir(root)?.count(), 0);
    app.dispatch("Backspace", "", [0.; 2], SIZE)?;
    app.dispatch("Enter", "", [0.; 2], SIZE)?;
    assert_eq!(app.serve(root)?.unwrap(), root.join(&name));
    assert!(root.join(name).join("tests.json").is_file());
    Ok(())
}

#[test]
fn mixed_input_example() -> Result<()> {
    let app = App::start(None)?;
    let size = [560, 540];
    for key in ["Tab", "Enter"] {
        app.dispatch(key, "", [0.; 2], size)?;
    }
    app.click_at("example:pulse", size)?;
    painted_text(&app, size, 268, 59, "2D/3D queries")?;
    painted_text(&app, size, 84, 93, "Inputs")?;
    painted_text(&app, size, 152, 93, "Articulated models")?;
    for (name, text) in [
        ("main.luau", "--@import hit beam"),
        ("beam.luau", "--@module game 1"),
    ] {
        app.click_at(&format!("file:{name}"), size)?;
        assert!(app.labels(size)?.contains(text));
    }
    app.click_at("example:winch", size)?;
    app.click_at("file:main.luau", size)?;
    assert!(app.labels(size)?.contains("Winch. Drop your crate"));
    Ok(())
}

#[test]
fn examples_to_source() -> Result<()> {
    let scratch = projects::Scratch::new()?;
    let root = &scratch.0;
    for example in crate::examples::EXAMPLES {
        let dir = root.join(example.name);
        example.copy(&dir)?;
        let mut sessions = example
            .sources()
            .filter(|(name, _)| *name == "session.json");
        assert_eq!(
            fs::read(dir.join("session.json"))?,
            sessions.next().unwrap().1
        );
        assert!(sessions.next().is_none());
    }
    let mut fresh = edited_pickup(root)?;
    let entry = root.join("mine/main.luau");
    let original = include_str!("../../../examples/pickup/round.luau");
    assert!(fresh.point("line:2").is_err());
    fs::write(
        &entry,
        original.replace("local reward = 1", "local reward = )"),
    )?;
    fresh.click("run")?;
    fresh.serve(root)?;
    assert!(fresh.worker.is_some() && fresh.play.is_none());
    assert!(wait_for_console(&mut fresh, 10)?.contains("main.luau:2:"));
    assert!(fresh.labels(SIZE)?.contains("main.luau:2:"));
    assert!(!fresh.busy());
    Ok(())
}

fn edited_pickup(root: &Path) -> Result<App> {
    let mut app = App::start(None)?;
    for key in ["Tab", "Enter", "Down", "Down", "Enter"] {
        app.dispatch(key, "", [0.; 2], SIZE)?;
    }
    assert_eq!(app.state.get::<String>("focus")?, "example:pickup");
    for (name, word) in [
        ("session.json", "spawn_distance"),
        ("ax.toml", "pickup-duel"),
        ("mesh.json", "positions"),
        ("main.luau", "local reward = 1"),
    ] {
        app.click_at(&format!("file:{name}"), [560, 540])?;
        assert!(!app.dispatch("paint", "", [0.; 2], [560, 540])?.is_empty());
        app.vm.run(|_| {
            let rows: Table = app.handler.call(("paint", "", 0, 0, 560, 540))?;
            assert!(
                rows.sequence_values::<Table>().any(|r| r
                    .unwrap()
                    .get::<String>(5)
                    .unwrap()
                    .contains(word)),
                "{word}"
            );
            Ok(())
        })?;
        assert!(app.play.is_none() && app.serve(root)?.is_none());
    }
    app.click("next")?;
    app.click("prev")?;
    for (bad, reason) in [
        ("../escape", "start"),
        ("CON", "reserved"),
        ("a/b", "ASCII"),
    ] {
        app.enter("copy", bad)?;
        let error = app.serve(root).unwrap_err().to_string();
        assert!(error.contains(reason), "{error}");
        assert!(app.state.get::<bool>("typing")?);
        app.dispatch("Escape", "", [0.; 2], SIZE)?;
    }
    app.enter("copy", "mine")?;
    let dir = app.serve(root)?.unwrap();
    let entry = dir.join("main.luau");
    let original = include_str!("../../../examples/pickup/round.luau");
    assert_eq!(fs::read_to_string(&entry)?, original);
    fs::write(dir.join("tool.luau"), "error('not authorized')")?;
    let mut copy = App::start(Some(&dir))?;
    copy.click("source")?;
    copy.serve(root)?;
    assert_eq!(copy.entry.as_deref().unwrap(), original);
    let changed = original.replace("local reward = 1", "local reward = 2");
    fs::write(&entry, &changed)?; // External editor, not a Workshop grant.
    app.enter("copy", "mine")?;
    let error = app.serve(root).unwrap_err().to_string();
    assert!(error.contains("already exists"), "{error}");
    app.dispatch("text", "2", [0.; 2], SIZE)?;
    app.dispatch("Enter", "", [0.; 2], SIZE)?;
    assert_eq!(app.serve(root)?.unwrap(), root.join("mine2"));
    assert_eq!(fs::read_to_string(&entry)?, changed);
    drop(copy);
    let mut fresh = App::start(Some(&dir))?;
    fresh.click("source")?;
    fresh.serve(root)?;
    assert_eq!(fresh.entry.as_deref().unwrap(), &changed);
    Ok(fresh)
}

#[test]
fn rider_assets_and_replacement() -> Result<()> {
    use crate::devkit::Job;
    use ax_core::cartridge::budget::CartridgeSlot;
    let scratch = projects::Scratch::new()?;
    let root = &scratch.0;
    let cart = root.join("race.axrom");
    let mut app = App::start(None)?;
    let budgets = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&budgets);
    for (name, count) in [("riders", 0), ("flight", 2), ("riders", 0)] {
        let path = root.join(name);
        if !path.exists() {
            crate::examples::EXAMPLES
                .iter()
                .find(|e| e.name == name)
                .unwrap()
                .copy(&path)?;
        }
        let saved = App::start(Some(&path))?;
        saved
            .project
            .as_ref()
            .unwrap()
            .preview_inputs()
            .map_err(|e| e.detail)?;
        let job = Job::export(&path, &cart)?;
        assert_eq!(job.candidate.report().meshes.len(), count);
        let cost = job.candidate.report().planned_graphics();
        job.publish()?;
        let good = fs::read(&cart)?;
        slot.read_rom(good.as_slice(), None)?;
        assert_eq!(budgets.usage(Pool::PlannedGraphics).live, cost);
        assert_eq!(slot.installed().unwrap().meshes().count(), count);
        let id = |m: &ax_core::cartridge::MeshAsset<'_>| Ok(m.id.to_owned());
        let selected = app.preview(Some(&cart), id)?;
        assert!(app.labels(SIZE)?.contains("Atlas 17 / 16 x 8"));
        if count == 0 {
            assert!(
                selected.is_none() && app.point("model").is_err() && app.point("nextMesh").is_err()
            );
            assert_eq!(app.state.get::<usize>("poses")?, 0);
            let image = path.join("riders.png");
            let art = fs::read(&image)?;
            fs::remove_file(&image)?;
            assert!(Job::export(&path, &cart).is_err());
            fs::write(&image, b"not PNG")?;
            assert!(Job::export(&path, &cart).is_err());
            fs::File::create(&image)?.set_len(16_777_217)?;
            assert!(Job::export(&path, &cart).is_err());
            assert_eq!(fs::read(&cart)?, good);
            fs::write(image, art)?;
            assert_eq!(Job::export(&path, &cart)?.candidate.bytes(), good);
            let start = good.len() - 4 - 512 - 12;
            for (offset, value) in [(0, 2u32), (4, 0), (8, u32::MAX), (4, 17)] {
                let mut invalid = good.clone();
                invalid[start + offset..start + offset + 4].copy_from_slice(&value.to_le_bytes());
                assert!(slot.read_rom(invalid.as_slice(), None).is_err());
                assert_eq!(slot.installed().unwrap().atlases().next().unwrap().id, 17);
                assert_eq!(budgets.usage(Pool::PlannedGraphics).live, 512);
            }
        } else {
            // Both glTF files use mesh.bin. A missing staged dependency must
            // identify which source to restore, just as the compiler does.
            let tests = crate::devkit::suite::open(&path, "tests.json", None, false, None)?;
            let run = crate::devkit::suite::Run::default();
            let sidecar = path.join("wing/mesh.bin");
            let bytes = fs::read(&sidecar)?;
            fs::remove_file(&sidecar)?;
            let error = run.verify_inputs(&tests).unwrap_err().to_string();
            assert!(
                error.contains("wing/mesh.bin:1: missing; restore file"),
                "{error}"
            );
            fs::write(sidecar, bytes)?;
            run.verify_inputs(&tests)?;
            assert_eq!(selected.as_deref(), Some("kite"));
            assert_eq!(app.state.get::<usize>("poses")?, 6);
            app.click("model")?;
            app.click("pose")?;
            app.click("nextMesh")?;
            assert_eq!(app.preview(None, id)?.as_deref(), Some("wing"));
            assert_eq!(app.state.get::<usize>("poses")?, 2);
            assert_eq!(app.state.get::<usize>("pose")?, 0);
        }
    }
    slot.unload();
    for pool in [Pool::Resident, Pool::Temporary, Pool::PlannedGraphics] {
        assert_eq!(budgets.usage(pool).live, 0);
    }
    Ok(())
}

#[test]
fn preview_input_limits() -> Result<()> {
    use crate::devkit::Job;
    let scratch = projects::Scratch::new()?;
    let root = &scratch.0;
    let pickup = crate::examples::EXAMPLES
        .iter()
        .find(|e| e.name == "pickup")
        .unwrap();
    let dir = root.join("copy");
    let limit = 1024;
    let error = Job::example(pickup, &dir, limit).err().unwrap();
    assert_eq!(error.to_string(), "main.luau: input exceeds host allowance");

    // A generated source can exceed the whole Editor heap. Only visible rows belong there.
    let main = dir.join("main.luau");
    let mut source = b"-- first".to_vec();
    source.resize(145, b' ');
    source.extend_from_slice(b"right");
    source.resize(3 << 20, b' ');
    source.extend_from_slice(b"\r\n-- second\n\n");
    source.extend_from_slice(&fs::read(&main)?);
    fs::write(&main, &source)?;
    let mut app = App::start(Some(&dir))?;
    app.click("source")?;
    app.serve(root)?;
    let page = app.labels(SIZE)?;
    assert!(
        page.contains("Check") && page.contains("1  -- first") && page.contains("2  -- second")
    );
    fs::write(&main, "-- external edit")?;
    app.click("right")?;
    assert!(app.labels(SIZE)?.contains("  right"));
    app.click("left")?;
    assert_eq!(page, app.labels(SIZE)?);
    app.click("next")?;
    assert_ne!(page, app.labels(SIZE)?);
    app.click("prev")?;
    assert_eq!(page, app.labels(SIZE)?);
    app.click("back")?;
    app.serve(root)?;
    assert!(app.entry.is_none());
    app.click("source")?;
    app.serve(root)?;
    assert!(app.labels(SIZE)?.contains("-- external edit"));
    fs::write(&main, source)?;
    let project = app.project.as_ref().unwrap();
    project.reload().map_err(|e| e.detail)?;
    let (path, grant) = project.preview_sources().map_err(|e| e.detail)?;
    let preview = root.join("preview");
    let checked = Job::project(&path, &preview, false, Some((grant, Default::default())))?;
    let exported = Job::export(&path, &root.join("saved.axrom"))?;
    assert_eq!(checked.candidate.bytes(), exported.candidate.bytes());

    let stage = root.join("stage");
    let config = include_str!("../../../examples/pickup/ax.toml");
    for (file, extra) in [
        ("dep.luau", ""),
        ("song.mod", "[trackers]\ntheme='song.mod'"),
        (
            "tone.opus",
            "[streams]\nvoice={source='tone.opus',usage='dialogue'}",
        ),
        ("session.json", ""),
        ("mesh.json", ""),
    ] {
        fs::write(dir.join("ax.toml"), format!("{config}\n{extra}"))?;
        let imports = if file == "dep.luau" {
            "--@import value dep\n"
        } else {
            ""
        };
        fs::write(dir.join("main.luau"), format!("{imports}return {{}}"))?;
        fs::write(dir.join(file), vec![b' '; limit + 1])?;
        let error = Job::project(
            &dir,
            &stage,
            false,
            Some((limit.into(), Default::default())),
        )
        .err()
        .unwrap()
        .to_string();
        assert!(
            error.contains(file) && error.contains("allowance") && !error.contains("ax-preview-"),
            "{file}: {error}"
        );
        assert!(!stage.exists());
    }
    Ok(())
}

fn checked_pickup(root: &Path) -> Result<(App, Vec<u8>)> {
    let mut app = edited_pickup(root)?;
    app.click("check")?;
    app.serve(root)?;
    let preview = fs::read(wait_for_preview(&mut app)?.join("run/game.axrom"))?;
    assert_eq!(wait_for_console(&mut app, 30)?, "Run complete");
    Ok((app, preview))
}

#[path = "../../../tests/support/glb.rs"]
mod glb;

#[test]
#[ignore = "stage beside matching Console and DevKit; keeps moved ROMs for player checks"]
fn paired_export() -> Result<()> {
    use sha2::{Digest, Sha256};
    let scratch = projects::Scratch::new()?;
    let root = &scratch.0;
    let kit = std::env::current_exe()?
        .with_file_name(format!("ax-devkit{}", std::env::consts::EXE_SUFFIX));
    let moved = root.with_extension("handoff");
    crate::launch::create(&moved)?;
    println!("Workshop handoff: {}", moved.display());
    let jobs = Budgets::new(import::JOB);
    let budgets = Budgets::new(32 << 20);
    let narrow = [560, 540];
    let export = |app: &mut App, src: &str, name: &str, failure: Option<&str>| -> Result<()> {
        let mut slot = None;
        let mut assets = Vec::new();
        let output = root.join(name);
        let prior = fs::read(&output).ok();
        let prior_cli = fs::read(root.join("cli.axrom")).ok();
        app.click_at("export", narrow)?;
        app.highlighted("submit", narrow)?;
        app.dispatch("text", name, [0.; 2], narrow)?;
        app.dispatch("Enter", "", [0.; 2], narrow)?;
        app.request_import(&mut slot, &jobs, &kit, root)?;
        if prior.is_some() {
            painted_text(
                app,
                narrow,
                8,
                58,
                "Replace this file in the current folder?",
            )?;
            app.highlighted("cancelExport", narrow)?;
            app.dispatch("Tab", "", [0.; 2], narrow)?;
            app.dispatch("Enter", "", [0.; 2], narrow)?;
            app.request_import(&mut slot, &jobs, &kit, root)?;
        }
        assert!(slot.is_some(), "{}", app.labels(narrow)?);
        while !app.poll_import(&mut slot, &mut assets, &budgets, async |m| {
            Ok(m.id.to_string())
        })? {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(app.play.is_none());
        let cli = std::process::Command::new(&kit)
            .args(["export", src, "cli.axrom"])
            .current_dir(root)
            .output()?;
        let labels = app.labels(narrow)?;
        if let Some(reason) = failure {
            let error = app.state.get::<String>("importError")?;
            assert_eq!(cli.status.code(), Some(1));
            assert_eq!(
                String::from_utf8(cli.stderr)?.trim_end(),
                format!("ax-devkit: {error}")
            );
            assert!(
                error.contains(reason) && labels.contains(reason),
                "{labels}"
            );
            painted_text(app, narrow, 88, 20, "Export failed")?;
            assert_eq!(fs::read(&output).ok(), prior);
            assert_eq!(fs::read(root.join("cli.axrom")).ok(), prior_cli);
            println!("{name}: {error}");
        } else {
            assert!(cli.status.success(), "{cli:?}");
            assert!(!output.with_added_extension("partial").exists());
            let data = fs::read(&output)?;
            assert_eq!(fs::read(root.join("cli.axrom"))?, data);
            let costs = app.state.get::<Table>("costs")?;
            assert_eq!(
                costs.get::<String>(2)?,
                String::from_utf8(cli.stdout)?.trim_end()
            );
            painted_text(
                app,
                narrow,
                88,
                20,
                &format!("Export / {} bytes", data.len()),
            )?;
            painted_text(app, narrow, 8, 516, "Export complete.")?;
            println!(
                "{name}: {:x}\n{}",
                Sha256::digest(&data),
                costs.get::<String>(2)?
            );
        }
        app.click("back")?;
        Ok(())
    };
    let room = root.join("room");
    copy_room(&room)?;
    let project = room.join("ax.toml");
    let title = "title = \"Dusk ROAD\"\n";
    fs::write(
        &project,
        format!("{title}{}", fs::read_to_string(&project)?),
    )?;
    let mut app = App::start(Some(&room))?;
    export(&mut app, "room", "room.axrom", None)?;
    export(&mut app, "room", "Dusk ROAD.axrom", None)?;
    assert_eq!(
        fs::read(root.join("room.axrom"))?,
        fs::read(root.join("Dusk ROAD.axrom"))?
    );
    app.click("node:pickup")?;
    app.enter("field:base", "4607")?;
    app.click("export")?;
    app.check("s.dirty and not s.request and not s.panel")?;
    painted_text(&app, narrow, 250, 516, "Save changes before export.")?;
    app.click("save")?;
    assert!(fs::read_to_string(&project)?.starts_with(title));
    let mut app = App::start(Some(&room))?;
    app.check("r.pickup.properties.base==4607 and not s.dirty")?;
    export(&mut app, "room", "blue.axrom", None)?;
    let mut viewer = App::start(None)?;
    viewer.preview(Some(&root.join("blue.axrom")), |mesh| {
        Ok(mesh.id.to_owned())
    })?;
    assert!(viewer.labels(narrow)?.contains("Title   Dusk ROAD"));
    app.click("node:pickup")?;
    app.enter("field:base", "16759576")?;
    app.click("mesh")?;
    app.click("choose:block")?;
    app.click("save")?;
    export(&mut app, "room", "box.axrom", None)?;

    let (mut app, preview) = checked_pickup(root)?;
    app.click("back")?;
    export(&mut app, "mine", "edited.axrom", None)?;
    assert_eq!(preview, fs::read(root.join("edited.axrom"))?);
    let mut original = App::start(Some(&root.join("mine2")))?;
    export(&mut original, "mine2", "original.axrom", None)?;
    let pickup = root.join("mine2");
    let manifest = pickup.join("ax.toml");
    fs::write(
        &manifest,
        format!("mesh_source='mesh.glb'\n{}", fs::read_to_string(&manifest)?),
    )?;
    fs::write(
        pickup.join("mesh.glb"),
        glb::pack(
            &glb::pickup(),
            include_bytes!("../../../examples/pickup/mesh.bin"),
        ),
    )?;
    fs::remove_file(pickup.join("mesh.json"))?;
    export(
        &mut App::start(Some(&pickup))?,
        "mine2",
        "packed.axrom",
        None,
    )?;

    let flight = root.join("flight");
    crate::examples::EXAMPLES
        .iter()
        .find(|e| e.name == "flight")
        .unwrap()
        .copy(&flight)?;
    let app = App::start(Some(&flight))?;
    app.click("save")?;
    let mut app = App::start(Some(&flight))?;
    let refresh = |app: &mut App| -> Result<()> {
        app.click("assets")?;
        let mut slot = None;
        app.request_import(&mut slot, &jobs, &kit, root)?;
        assert!(slot.is_some());
        let mut assets = Vec::new();
        while !app.poll_import(&mut slot, &mut assets, &budgets, async |m| {
            Ok(m.id.to_owned())
        })? {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(assets, ["kite", "wing"]);
        Ok(())
    };
    refresh(&mut app)?;
    export(&mut app, "flight", "flight.axrom", None)?;
    let cart = root.join("flight.axrom");
    let good = fs::read(&cart)?;
    let sidecar = flight.join("wing/mesh.bin");
    let bin = fs::read(&sidecar)?;
    let stale = "Last import / Outdated sizes in bytes";
    let current = format!("Export / {} bytes", good.len());
    let report = |app: &App, heading: &str, failed: bool| -> Result<()> {
        app.click("ledger")?;
        assert_eq!(app.state.get::<bool>("importError")?, failed);
        if failed {
            painted_text(app, narrow, 88, 20, "Export failed")?;
            app.click_at("summary", narrow)?;
        }
        for size in [narrow, SIZE] {
            painted_text(app, size, 88, 20, heading)?;
            assert!(app.labels(size)?.contains(&format!("final={}", good.len())));
        }
        app.click("back")?;
        for size in [narrow, SIZE] {
            painted_text(
                app,
                size,
                8,
                142,
                if heading == stale {
                    "Outdated: ROM "
                } else {
                    "ROM "
                },
            )?;
        }
        assert_eq!(fs::read(&cart)?, good);
        Ok(())
    };
    let cancel = |app: &mut App, name: &str, submit: bool| -> Result<()> {
        let mut slot: Option<import::Import<'_>> = None;
        app.enter("export", name)?;
        app.request_import(&mut slot, &jobs, &kit, root)?;
        assert!(slot.is_none());
        if submit {
            app.click("replace")?;
            app.request_import(&mut slot, &jobs, &kit, root)?;
            assert!(slot.is_some());
        }
        app.dispatch("Escape", "", [0.; 2], narrow)?;
        app.request_import(&mut slot, &jobs, &kit, root)?;
        while slot.is_some() {
            app.poll_import(&mut slot, &mut Vec::new(), &budgets, async |_| {
                panic!("unexpected upload")
            })?;
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(slot.is_none() && app.play.is_none());
        painted_text(app, narrow, 8, 490, "Export cancelled.")?;
        Ok(())
    };
    for name in ["bad.txt", "flight.axrom"] {
        cancel(&mut app, name, false)?;
        report(&app, &current, false)?;
    }
    let mut cold = App::start(Some(&flight))?;
    fs::remove_file(&sidecar)?;
    export(&mut app, "flight", "flight.axrom", Some("wing/mesh.bin"))?;
    report(&app, stale, true)?;
    fs::copy(&cart, moved.join("last-good.axrom"))?;
    export(&mut cold, "flight", "cold.axrom", Some("wing/mesh.bin"))?;
    cold.check("not s.costs")?;
    fs::write(&sidecar, &bin)?;
    cancel(&mut app, "flight.axrom", true)?;
    report(&app, stale, true)?;
    export(&mut app, "flight", "flight.axrom", None)?;
    // Cancelling the CLI adapter means dropping its unpublished candidate.
    drop(crate::devkit::Job::export(&flight, &cart)?);
    for heading in [&current[..], "Saved project / Bytes"] {
        report(&app, heading, false)?;
        fs::remove_file(&sidecar)?;
        cancel(&mut app, "flight.axrom", true)?;
        report(&app, stale, false)?;
        fs::write(&sidecar, &bin)?;
        app.click("sceneBack")?;
        refresh(&mut app)?;
    }
    let partial = cart.with_added_extension("partial");
    let cli_partial = root.join("cli.axrom.partial");
    for p in [&partial, &cli_partial] {
        fs::write(p, b"busy")?;
    }
    export(
        &mut app,
        "flight",
        "flight.axrom",
        Some("cannot create staging file"),
    )?;
    for p in [&partial, &cli_partial] {
        assert_eq!(fs::read(p)?, b"busy");
        fs::remove_file(p)?;
    }
    report(&app, stale, true)?;
    app.click("sceneBack")?;
    refresh(&mut app)?;
    let mut slot: Option<import::Import<'_>> = None;
    app.enter("export", "new.axrom")?;
    app.request_import(&mut slot, &jobs, &root.join("missing.exe"), root)?;
    while slot.is_some() {
        app.poll_import(&mut slot, &mut Vec::new(), &budgets, async |_| {
            panic!("unexpected upload")
        })?;
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(slot.is_none());
    app.click("back")?;
    report(&app, stale, true)?;
    export(&mut app, "flight", "flight.axrom", None)?;
    report(&app, &current, false)?;
    let source = flight.join("wing/mesh.gltf");
    let mut json: serde_json::Value = serde_json::from_slice(&fs::read(&source)?)?;
    json["buffers"][0].as_object_mut().unwrap().remove("uri");
    fs::write(
        source.with_extension("glb"),
        glb::pack(&json.to_string(), &bin),
    )?;
    fs::remove_file(&sidecar)?;
    fs::remove_file(source)?;
    let manifest = flight.join("ax.toml");
    fs::write(
        &manifest,
        fs::read_to_string(&manifest)?.replace("wing/mesh.gltf", "wing/mesh.glb"),
    )?;
    export(
        &mut App::start(Some(&flight))?,
        "flight",
        "mixed.axrom",
        None,
    )?;
    assert_eq!(
        fs::read(root.join("mixed.axrom"))?,
        fs::read(root.join("flight.axrom"))?
    );
    // Keep a rigid tail on Flight's moving pivot through Workshop Refresh and Export.
    let source = flight.join("kite/mesh.gltf");
    let mut kite: serde_json::Value = serde_json::from_slice(&fs::read(&source)?)?;
    kite["nodes"][1]["children"] = serde_json::json!([2]);
    kite["nodes"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "mesh":1,"name":"tail","translation":[0.15625,0,0],"scale":[0.5,0.5,1]
        }));
    kite["meshes"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "primitives":[{"attributes":{"POSITION":0},"indices":8}]
        }));
    fs::write(source, kite.to_string())?;
    let mut tailed = App::start(Some(&flight))?;
    refresh(&mut tailed)?;
    export(&mut tailed, "flight", "tail.axrom", None)?;
    for name in [
        "room", "blue", "box", "edited", "original", "packed", "flight", "mixed", "tail",
    ] {
        let file = format!("{name}.axrom");
        fs::rename(root.join(&file), moved.join(&file))?;
    }
    Ok(())
}

fn wait_for_preview(app: &mut App) -> Result<std::path::PathBuf> {
    let start = Instant::now();
    assert!(app.worker.is_some() && app.play.is_none());
    assert!(app.point("restart").is_err());
    while app.worker.is_some() {
        assert!(start.elapsed().as_secs() < 30, "preview timed out");
        std::thread::sleep(std::time::Duration::from_millis(5));
        assert_eq!(app.poll()?, app.worker.is_none(), "redraw once at handoff");
    }
    let Some(projects::Preview(_, folder)) = &app.play else {
        return Err(app.state.get::<String>("message")?.into());
    };
    assert!(app.point("restart").is_ok());
    Ok(folder.0.clone())
}

fn wait_for_console(app: &mut App, seconds: u64) -> Result<String> {
    let start = Instant::now();
    while app.busy() {
        assert!(start.elapsed().as_secs() < seconds, "Console timed out");
        std::thread::sleep(std::time::Duration::from_millis(10));
        let preparing = app.worker.is_some();
        let redraw = app.poll()?;
        assert_eq!(
            redraw,
            !app.busy() || preparing && app.play.is_some(),
            "redraw on handoff or completion"
        );
    }
    assert!(!app.poll()?, "no idle redraw");
    Ok(app.state.get("message")?)
}

#[test]
#[ignore = "stage beside matching Console and DevKit on a desktop"]
fn paired_playtest() -> Result<()> {
    let scratch = projects::Scratch::new()?;
    let root = &scratch.0;
    let room = root.join("room");
    copy_room(&room)?;
    let mut app = App::start(Some(&room))?;
    let kit = std::env::current_exe()?
        .with_file_name(format!("ax-devkit{}", std::env::consts::EXE_SUFFIX));
    let output = root.join("round.axrom");
    let narrow = [560, 540];
    let run = |app: &mut App, export: bool| -> Result<()> {
        let jobs = Budgets::new(import::JOB);
        let budgets = Budgets::new(32 << 20);
        let mut slot = None;
        if export {
            app.click_at("export", narrow)?;
            app.dispatch("text", "round.axrom", [0.; 2], narrow)?;
            app.dispatch("Enter", "", [0.; 2], narrow)?;
        }
        app.request_import(&mut slot, &jobs, &kit, root)?;
        if app.state.get::<bool>("replacing")? {
            app.click("replace")?;
            app.request_import(&mut slot, &jobs, &kit, root)?;
        }
        assert!(slot.is_some(), "{}", app.labels(narrow)?);
        let mut assets = Vec::new();
        while !app.poll_import(&mut slot, &mut assets, &budgets, async |_| Ok(()))? {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(!assets.is_empty(), "{}", app.labels(narrow)?);
        Ok(())
    };
    run(&mut app, true)?;
    let first = fs::read(&output)?;
    app.click_at("playtest", narrow)?;
    let mut changed = first.clone();
    changed[0] ^= 1;
    fs::write(&output, changed)?;
    app.serve(root)?;
    assert!(wait_for_console(&mut app, 10)?.contains("changed"));
    app.highlighted("back", narrow)?;
    fs::write(&output, &first)?;
    app.click("playtest")?;
    app.serve(root)?;
    app.dispatch("Escape", "", [0.; 2], narrow)?;
    app.serve(root)?;
    assert_eq!(wait_for_console(&mut app, 10)?, "Cancelled");
    app.click("playtest")?;
    app.serve(root)?;
    let start = Instant::now();
    while app.worker.is_some() {
        assert!(start.elapsed().as_secs() < 10);
        app.poll()?;
    }
    let stage = app.play.as_ref().expect("Console started").1.0.clone();
    let staged = stage.join("game.axrom");
    assert_eq!(fs::read(&staged)?, first);
    app.highlighted("back", narrow)?;
    app.dispatch("Escape", "", [0.; 2], narrow)?;
    app.check("not s.running and not s.panel and not s.request")?;
    assert!(app.point("run").is_err() && app.point("test").is_err());
    app.dispatch("close", "", [0.; 2], narrow)?;
    app.check("not s.close and s.confirm")?;
    app.click("source")?;
    app.serve(root)?;
    app.check("s.source and not s.confirm")?;
    app.click("back")?;

    // A refreshed manifest installs a new editor VM. The first child must survive it.
    let manifest = room.join("ax.toml");
    fs::write(
        &manifest,
        format!("title = \"Round B\"\n{}", fs::read_to_string(&manifest)?),
    )?;
    app.click("assets")?;
    app.click("refresh")?;
    run(&mut app, false)?;
    app.click("ledger")?;
    assert!(app.point("playtest").is_err());
    app.click("back")?;
    run(&mut app, true)?;
    let second = fs::read(&output)?;
    assert_ne!(second, first);
    assert_eq!(fs::read(staged)?, first);
    println!(
        "Workshop kept {} bytes in Console through a {}-byte replacement",
        first.len(),
        second.len()
    );
    assert!(app.labels(narrow)?.contains("Open replacement"));
    assert!(app.play.as_mut().unwrap().0.poll()?.is_none());
    app.click("endTest")?;
    app.serve(root)?;
    assert!(!app.busy() && !stage.exists());
    app.point("playtest")?;
    Ok(())
}

#[cfg(windows)]
#[test]
#[ignore = "interactive Windows desktop: stage beside matching release Console; close within 5 minutes"]
fn paired_rom() -> Result<()> {
    use sha2::{Digest, Sha256};
    let scratch = projects::Scratch::new()?;
    let root = &scratch.0;
    let (path, _) = moved_pickup(root)?;
    let original = fs::read(&path)?;
    let mut app = App::start(None)?;
    app.inspect(&path, |_| {})?;
    assert!(app.serve(root)?.is_none());
    assert!(app.project.is_none() && app.play.is_none());
    assert_eq!(fs::read_dir(root)?.count(), 1);
    assert_eq!(fs::read(&path)?, original);
    let session = include_str!("../../../examples/pickup/session.json");
    fs::write(
        root.join("wrong.json"),
        session.replace("pickup-duel", "wrong"),
    )?;
    fs::write(root.join("session.json"), session)?;
    app.click("run")?;
    assert_eq!(app.state.get::<String>("request")?, "console");
    app.serve(root)?;
    let projects::Preview(_, folder) = app.play.as_ref().unwrap();
    let stage = folder.0.clone();
    assert_eq!(fs::read(stage.join("game.axrom"))?, original);
    println!(
        "Source absent; no child before Open in Console. Staged SHA-256 {:x} at {}",
        Sha256::digest(&original),
        stage.display()
    );
    println!(
        "Try wrong.json + Play, reopen {}, then session.json + Play. Sessions: {}. Close Console within 5 minutes.",
        stage.join("game.axrom").display(),
        root.display()
    );
    let message = wait_for_console(&mut app, 300)?;
    assert!(!stage.try_exists()? && !app.state.get::<bool>("running")?);
    assert_eq!(fs::read(path)?, original);
    assert_eq!(message, "Console closed");
    println!(
        "Console closed; child reaped, stage removed, ROM unchanged. Admission and play require operator observation."
    );
    Ok(())
}

fn read_pair(
    device: &w::Device,
    queue: &w::Queue,
    output: &w::Texture,
    mut encoder: w::CommandEncoder,
    points: [(u32, u32); 2],
) -> Result<[[u8; 4]; 2]> {
    let samples = device.create_buffer(&w::BufferDescriptor {
        label: None,
        size: 8,
        usage: w::BufferUsages::COPY_DST | w::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    for (i, (x, y)) in points.into_iter().enumerate() {
        let mut src = output.as_image_copy();
        src.origin = w::Origin3d { x, y, z: 0 };
        encoder.copy_texture_to_buffer(
            src,
            w::TexelCopyBufferInfo {
                buffer: &samples,
                layout: w::TexelCopyBufferLayout {
                    offset: 4 * i as u64,
                    ..Default::default()
                },
            },
            w::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
    }
    queue.submit([encoder.finish()]);
    let (sent, received) = std::sync::mpsc::channel();
    samples.slice(..).map_async(w::MapMode::Read, move |r| {
        let _ = sent.send(r);
    });
    surface::drain(device)?;
    received.recv()??;
    let bytes = samples.slice(..).get_mapped_range()?;
    Ok([bytes[..4].try_into()?, bytes[4..].try_into()?])
}

#[test]
#[ignore = "stage beside the matching Console; needs Vulkan"]
fn paired_frames() -> Result<()> {
    let scratch = projects::Scratch::new()?;
    let root = &scratch.0;
    let dir = root.join("game");
    fs::create_dir(&dir)?;
    for entry in fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/frames"))? {
        let entry = entry?;
        fs::copy(entry.path(), dir.join(entry.file_name()))?;
    }
    let frames = dir.join("frames.json");
    let valid = fs::read_to_string(&frames)?.replace("software-vulkan", "vulkan");
    fs::write(&frames, &valid)?;
    let mut app = App::start(Some(&dir))?;
    let command = |a: &mut App, id: &str| -> Result<()> {
        a.click(id)?;
        a.serve(root)?;
        if matches!(id, "test" | "reload") {
            wait_for_console(a, 90)?;
        }
        Ok(())
    };
    let report = |a: &mut App| -> Result<String> {
        wait_for_console(a, 90)?;
        Ok(a.state.get("report")?)
    };
    command(&mut app, "test")?;
    command(&mut app, "frames")?;
    assert_eq!(fs::read_dir(root)?.count(), 1);
    command(&mut app, "suite")?;
    command(&mut app, "stop")?;
    assert_eq!(report(&mut app)?, "Cancelled");
    // Stop after Console has published audio, while the capture is in flight.
    let pulse = root.join("pulse");
    crate::examples::EXAMPLES
        .iter()
        .find(|e| e.name == "pulse")
        .unwrap()
        .copy(&pulse)?;
    let mut bank = App::start(Some(&pulse))?;
    for op in ["test", "frames", "suite"] {
        command(&mut bank, op)?;
    }
    let passed = report(&mut bank)?;
    for case in ["guard", "dodge", "bank", "crossfire"] {
        assert!(passed.contains(&format!("{case} passed")), "{passed}");
    }
    command(&mut bank, "compare")?;
    let labels = bank.labels(SIZE)?;
    assert!(labels.lines().any(|line| line == "bank"), "{labels}");
    assert!(
        labels.contains("3 / 4") && labels.contains("Expected ["),
        "{labels}"
    );
    command(&mut bank, "compare")?;
    let good = root.join(
        passed
            .lines()
            .find_map(|s| s.strip_prefix("Folder: "))
            .unwrap(),
    );
    let audio = Path::new("case-2/mix.wav");
    let mut old = None;
    for _ in 0..3 {
        command(&mut bank, "case")?;
        let start = Instant::now();
        let pending = loop {
            assert!(start.elapsed().as_secs() < 90);
            if let Some(path) = fs::read_dir(root)?
                .flatten()
                .map(|e| e.path())
                .find(|p| *p != good && Some(p) != old.as_ref() && p.join(audio).is_file())
            {
                break path;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        };
        command(&mut bank, "stop")?;
        assert_eq!(report(&mut bank)?, "Cancelled");
        assert!(good.join(audio).is_file());
        if let Some(path) = old.replace(pending) {
            assert!(!path.exists(), "previous cancelled capture survived");
        }
    }
    command(&mut bank, "case")?;
    assert!(report(&mut bank)?.contains("bank passed"));
    assert!(!good.exists() && !old.unwrap().exists());
    // Inspect a first take across the entire 12-update correction, before
    // choosing any reference colors. Only the screenshot needs an atlas.
    let path = pulse.join("frames.json");
    let original = fs::read(&path)?;
    let mut plan: serde_json::Value = serde_json::from_slice(&original)?;
    plan["frames"] = (0..15)
        .map(|t| serde_json::json!({"at":format!("confirmed:{t}")}))
        .collect();
    fs::write(&path, serde_json::to_vec(&plan)?)?;
    command(&mut bank, "reload")?;
    command(&mut bank, "suite")?;
    let passed = report(&mut bank)?;
    assert!(
        passed.contains("Captured 15 frames for bank (0 with reference pixels).")
            && !passed.contains("Frame plan skipped"),
        "{passed}"
    );
    command(&mut bank, "compare")?;
    let labels = bank.labels(SIZE)?;
    assert!(
        labels.contains("Captured without reference pixels") && !labels.contains("Expected ["),
        "{labels}"
    );
    let shot = bank.tests.comparison.as_ref().unwrap();
    assert!(shot.samples.is_none());
    assert_eq!(shot.atlases().len(), 1);
    command(&mut bank, "compare")?;
    fs::write(&path, original)?;

    // The last case fails after the successful bank capture. It has no pictures.
    let spec = pulse.join("tests.json");
    let mut suite: serde_json::Value = serde_json::from_slice(&fs::read(&spec)?)?;
    suite["scenarios"][3]["replay"]["checks"][0][1][0] = serde_json::json!(99);
    fs::write(&spec, serde_json::to_vec(&suite)?)?;
    command(&mut bank, "reload")?;
    for op in ["suite", "replay"] {
        command(&mut bank, op)?;
        let failure = report(&mut bank)?;
        assert!(failure.contains("crossfire failed: tick 0"), "{failure}");
        assert!(bank.point("compare").is_err());
    }
    fs::write(
        &frames,
        // An earlier passing assertion at the same coordinate must not mask this failure in Compare.
        valid.replacen(
            "[226, 128, [0, 188, 0, 255], 1]",
            "[226, 128, [0, 188, 0, 255], 1], [226, 128, [0, 188, 188, 255], 1]",
            1,
        ),
    )?;
    command(&mut app, "case")?;
    assert!(report(&mut app)?.contains("frames.json changed"));
    command(&mut app, "reload")?;
    let mut previous = None;
    for op in ["case", "replay"] {
        command(&mut app, op)?;
        let failure = report(&mut app)?;
        let folder = root.join(
            failure
                .lines()
                .find_map(|s| s.strip_prefix("Folder: "))
                .unwrap(),
        );
        if let Some(old) = previous.replace(folder.clone()) {
            assert!(!old.exists());
        }
        assert!(failure.contains("initial: pixel_mismatch"), "{failure}");
        command(&mut app, "compare")?;
        let labels = app.labels([560, 540])?;
        let image = app.tests.comparison.as_ref().unwrap();
        let samples = image.samples.unwrap();
        let actual = samples[1];
        // frames.json allows one step of green rounding. Report the exact captured color.
        assert!(matches!(actual, [0, 187..=189, 0, 255]), "{actual:?}");
        assert!(
            labels.contains("Expected [0, 188, 188, 255]")
                && labels.contains(&format!("Actual {actual:?}")),
            "{labels}"
        );
        if op == "case" {
            let size = [560, 540];
            let quads = app.dispatch("paint", "", [0.; 2], size)?;
            let [x, y, w, h]: [u32; 4] = app.state.get("frameBox")?;
            assert_eq!([w, h], image.size);
            let mut ui = Frame::new(quads.len() + 3);
            ui.view(size, Canvas::new([0, 0, size[0], size[1]], None), &quads);
            image.draw(&mut ui, size, app.state.get("frameBox")?);
            let instance = w::Instance::new(w::InstanceDescriptor::new_without_display_handle());
            let (adapter, device, queue) = surface::device(&instance, None, false, || {})?;
            println!("Workshop bitmap: {}", adapter.get_info().name);
            let format = w::TextureFormat::Rgba8UnormSrgb;
            let output = ax_graphics::texture(
                &device,
                size,
                format,
                w::TextureUsages::RENDER_ATTACHMENT | w::TextureUsages::COPY_SRC,
            );
            let atlases = image.atlases();
            let budgets = Budgets::new(canvas::STAGING_BYTES);
            let upload = surface::Staging::for_bitmap(&device, &queue, &budgets, atlases.clone())?;
            let bitmap = upload.install_bitmap(format, atlases)?;
            for (points, expected) in [
                ([(16, y - 16), (288, y - 16)], samples),
                ([(x + 226, y + 128), (288, y - 16)], [actual; 2]),
            ] {
                let mut encoder = device.create_command_encoder(&Default::default());
                assert!(
                    bitmap.draw(
                        &device,
                        &mut encoder,
                        &output.create_view(&Default::default()),
                        &surface::hud_upload(&device, &ui)?
                    ) > 0
                );
                assert_eq!(
                    read_pair(&device, &queue, &output, encoder, points)?,
                    expected
                );
            }
        }
        if op == "case" {
            // Another launch can finish without invalidating this window's pending replay.
            let mut other = App::start(Some(&dir))?;
            command(&mut other, "test")?;
            command(&mut other, "case")?;
            assert!(report(&mut other)?.contains("late passed"));
            assert!(folder.join("case-0/frame-1.png").is_file());
        } else {
            fs::write(folder.join("case-0/frame-1.png"), b"broken")?;
        }
    }
    command(&mut app, "replay")?;
    assert!(report(&mut app)?.contains("frame-1.png changed"));
    assert!(app.point("compare").is_err() && app.point("replay").is_err());
    fs::write(&frames, valid)?;
    command(&mut app, "reload")?;
    command(&mut app, "suite")?;
    assert!(report(&mut app)?.contains("late passed"));
    assert_eq!(
        fs::read(previous.unwrap().join("case-0/frame-1.png"))?,
        b"broken"
    );
    command(&mut app, "compare")?;
    assert!(app.labels(SIZE)?.contains("Expected [0, 188, 0, 255]"));
    command(&mut app, "nextCase")?;
    assert!(app.point("compare").is_err());
    // A truncated receipt must not become a result even if collection is delayed.
    let pending = projects::Scratch::new()?;
    app.click("case")?;
    app.serve(&pending.0)?;
    let start = Instant::now();
    let path = loop {
        assert!(start.elapsed().as_secs() < 90);
        if let Some(dir) = fs::read_dir(&pending.0)?.next() {
            let path = dir?.path().join("case-0/report.json");
            if path.exists() {
                break path;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    fs::write(path, b"{")?;
    let failed = report(&mut app)?;
    assert!(
        failed.contains("receipt") || failed.contains("report.json changed"),
        "{failed}"
    );
    assert!(app.point("compare").is_err() && app.point("replay").is_err());
    // No replay plan: the raw session and schema still belong to this run.
    let path = dir.join("tests.json");
    let mut suite: serde_json::Value = serde_json::from_slice(&fs::read(&path)?)?;
    suite["scenarios"][0]
        .as_object_mut()
        .unwrap()
        .remove("replay");
    fs::write(&path, serde_json::to_vec(&suite)?)?;
    command(&mut app, "reload")?;
    command(&mut app, "case")?;
    let text = report(&mut app)?;
    assert!(text.contains("late passed"), "{text}");
    let folder = root.join(
        text.lines()
            .find_map(|s| s.strip_prefix("Folder: "))
            .unwrap(),
    );
    let result: serde_json::Value =
        serde_json::from_slice(&fs::read(folder.join("case-0/report.json"))?)?;
    assert!(!folder.join("case-0/run.axr").exists());
    let saved = crate::devkit::suite::open(&dir, "tests.json", None, true, None)?;
    assert!(saved.matches_envelope(&result, crate::launch::WINDOW));
    for (key, wrong) in [
        ("runtime", "different compiler settings".into()),
        ("hz", 60.into()),
        ("prediction_window", 4.into()),
        ("input_delay", 1.into()),
    ] {
        let mut stale = result.clone();
        stale["identity"][key] = wrong;
        assert!(!saved.matches_envelope(&stale, crate::launch::WINDOW));
        stale["identity"].as_object_mut().unwrap().remove(key);
        assert!(!saved.matches_envelope(&stale, crate::launch::WINDOW));
    }
    let mut partial = result.clone();
    partial["partial"] = true.into();
    assert!(!saved.matches_envelope(&partial, crate::launch::WINDOW));
    for file in ["session", "schema"] {
        use sha2::{Digest, Sha256};
        let digest = Sha256::digest(fs::read(folder.join(format!("{file}.json")))?);
        let key = format!("{file}_file_sha256");
        assert_eq!(result["identity"][&key], format!("{digest:x}"));
        let mut stale = result.clone();
        stale["identity"][&key] = result["identity"]["rom_sha256"].clone();
        assert!(!saved.matches_envelope(&stale, crate::launch::WINDOW));
    }
    Ok(())
}

#[test]
#[ignore = "stage this test executable beside the matching Console and DevKit"]
fn paired_preview() -> Result<()> {
    use std::process::Command;
    let scratch = projects::Scratch::new()?;
    let root = &scratch.0;
    let exe = std::env::current_exe()?;
    let bin = |name: &str| exe.with_file_name(format!("ax-{name}{}", std::env::consts::EXE_SUFFIX));
    let kit = |args: &[&str]| {
        Command::new(bin("devkit"))
            .args(args)
            .current_dir(root)
            .output()
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        assert!(kit(&["copy", "queries", "probe"])?.status.success());
        let lock = fs::File::options()
            .read(true)
            .share_mode(0)
            .open(bin("console"))?;
        let failed = kit(&["test", "probe"])?;
        assert_eq!(failed.status.code(), Some(1));
        assert!(
            failed
                .stderr
                .starts_with(b"ax-devkit: cannot open ax-console.exe: ")
        );
        drop(lock);
        assert!(kit(&["test", "probe"])?.status.success());
    }
    assert!(kit(&["try", "queries", "cli"])?.status.success());
    assert!(kit(&["copy", "workshop", "edit"])?.status.success());
    let mut app = App::start(Some(&root.join("edit")))?;
    app.enter("field:target", "25")?;
    app.click("examples")?;
    app.click("example:queries")?;
    app.click("run")?;
    app.serve(root)?;
    assert!(app.labels(SIZE)?.contains("Preparing game"));
    app.dispatch("Escape", "", [0.; 2], SIZE)?;
    app.serve(root)?;
    assert!(app.labels(SIZE)?.contains("Cancelling"));
    assert_eq!(wait_for_console(&mut app, 30)?, "Cancelled");
    app.check("s.dirty and s.focus=='run' and not s.running")?;
    app.click("run")?;
    app.serve(root)?;
    let first = wait_for_preview(&mut app)?;
    assert_eq!(
        fs::read(first.join("run/game.axrom"))?,
        fs::read(root.join("cli/game.axrom"))?
    );
    assert_eq!(
        fs::read(first.join("run/session.json"))?,
        fs::read(root.join("cli/session.json"))?
    );
    app.dispatch("blur", "", [0.; 2], SIZE)?;
    app.click("restart")?;
    app.serve(root)?;
    assert!(!first.exists());
    let second = wait_for_preview(&mut app)?;
    app.click("stop")?;
    app.serve(root)?;
    assert!(!second.exists());
    app.check("s.dirty and s.focus=='run' and not s.capture and r.training.properties.target==25")?;
    let finish = |a: &mut App| wait_for_console(a, 30);
    // Remove the successful child's output before Workshop collects it.
    // An incomplete handoff must not be reported as a missing installation.
    app.dispatch("Enter", "", [0.; 2], SIZE)?;
    app.serve(root)?;
    wait_for_preview(&mut app)?;
    let receipt = app.play.as_mut().unwrap().0.wait()?;
    fs::remove_file(receipt)?;
    let missing = finish(&mut app)?;
    assert!(
        missing.contains("exited successfully") && missing.contains("report.json"),
        "{missing}"
    );
    app.dispatch("Enter", "", [0.; 2], SIZE)?;
    app.serve(root)?;
    assert_eq!(finish(&mut app)?, "Scores: 126 / 3");
    app.click("back")?;
    app.click("source")?;
    app.serve(root)?;
    let entry = root.join("edit/main.luau");
    for (outcome, expected) in [
        ("scores={7,0}", "Scores: 7 / 0"),
        ("winners={2}", "Run complete"),
        ("ranks={2,1}", "Run complete"),
        ("draw=true", "Run complete"),
        ("scores={[2]=0,[1]=9}", "Scores: 9 / 0"),
    ] {
        fs::write(
            &entry,
            format!(
                "return {{init=function() assert(not project and not editor_clock) end,update=function() ax.finish_match({{{outcome}}}) end,draw=function() end}}"
            ),
        )?;
        app.click("check")?;
        app.serve(root)?;
        assert_eq!(finish(&mut app)?, expected, "{outcome}");
        app.check("s.dirty and r.training.properties.target==25")?;
    }
    // Closing the project during preparation cancels and joins the worker.
    let mut closing = App::start(Some(&root.join("edit")))?;
    closing.click("source")?;
    closing.serve(root)?;
    closing.click("check")?;
    closing.serve(root)?;
    assert!(closing.busy() && closing.play.is_none());
    drop(closing);
    let manifest = root.join("edit/ax.toml");
    let saved = fs::read(&manifest)?;
    let mut padded = saved.clone();
    padded.extend(b"\n#");
    padded.resize(256 << 10, b'x');
    fs::write(&manifest, &padded)?;
    app.click("check")?;
    app.serve(root)?;
    assert_eq!(finish(&mut app)?, "Scores: 9 / 0");
    app.click("check")?;
    app.serve(root)?;
    let previous = wait_for_preview(&mut app)?;
    padded.push(b'x');
    fs::write(&manifest, padded)?;
    app.click("restart")?;
    app.serve(root)?;
    assert_eq!(finish(&mut app)?, "ax.toml: input exceeds host allowance");
    assert!(app.play.is_none() && !previous.exists());
    app.check("not s.running and s.dirty and r.training.properties.target==25")?;
    assert!(kit(&["check", "edit", "larger"])?.status.success());
    fs::write(manifest, saved)?;
    app.click("check")?;
    app.serve(root)?;
    assert_eq!(finish(&mut app)?, "Scores: 9 / 0");
    let session = root.join("edit/session.json");
    let valid = fs::read_to_string(&session)?;
    fs::remove_file(&session)?;
    app.click("check")?;
    app.serve(root)?;
    let selected: serde_json::Value = serde_json::from_slice(&fs::read(
        wait_for_preview(&mut app)?.join("run/session.json"),
    )?)?;
    assert_eq!(selected["teams"], serde_json::json!([null, null]));
    assert_eq!(finish(&mut app)?, "Scores: 9 / 0");
    assert!(!session.exists() && app.play.is_none());
    app.check("not s.running and s.dirty and r.training.properties.target==25")?;
    fs::write(&session, valid.replace("pickup-duel", "other"))?;
    app.click("check")?;
    app.serve(root)?;
    let dir = wait_for_preview(&mut app)?.join("run");
    let status = Command::new(bin("console"))
        .current_dir(&dir)
        .args([
            "run",
            "game.axrom",
            "--session",
            "session.json",
            "--ticks",
            "14",
            "--neutral",
            "--out",
            "control",
        ])
        .output()?
        .status;
    assert_eq!(status.code(), Some(2));
    let report: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.join("control/report.json"))?)?;
    assert_eq!(report["reason"], "context_mismatch");
    assert_eq!(finish(&mut app)?, "Console: session / context_mismatch");
    assert!(!dir.exists());
    fs::write(session, valid)?;
    app.click("check")?;
    app.serve(root)?;
    assert_eq!(finish(&mut app)?, "Scores: 9 / 0");
    app.check("s.dirty and r.training.properties.target==25")?;
    app.click("check")?;
    app.serve(root)?;
    let old = wait_for_preview(&mut app)?;
    fs::write(&entry, "-- external edit\nlocal reward = )")?;
    app.click("restart")?;
    app.serve(root)?;
    assert!(finish(&mut app)?.contains("main.luau:2:"));
    assert!(!old.exists() && app.play.is_none());
    app.check("not s.running and s.dirty and r.training.properties.target==25")?;
    fs::write(
        &entry,
        include_bytes!("../../../examples/pickup/workshop.luau"),
    )?;
    app.click("check")?;
    app.serve(root)?;
    assert_eq!(finish(&mut app)?, "Run complete");
    app.check("s.dirty and r.training.properties.target==25")?;

    app.highlighted("check", SIZE)?;
    app.click("check")?;
    app.serve(root)?;
    // Even if the child is already waiting for collection, Cancel must win.
    let begin = Instant::now();
    while !app.worker.as_ref().unwrap().finished() {
        assert!(begin.elapsed().as_secs() < 30);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    app.click("stop")?;
    app.serve(root)?;
    // Reaping a late child must not wait for its shutdown on this poll.
    assert!(!app.poll()?);
    assert!(app.busy() && app.play.is_none());
    assert!(app.labels(SIZE)?.contains("Cancelling"));
    assert_eq!(finish(&mut app)?, "Cancelled");
    assert!(app.play.is_none());
    app.highlighted("check", SIZE)?;
    app.click("back")?;
    app.click("test")?;
    app.serve(root)?;
    assert!(app.labels(SIZE)?.contains("Save changes"));
    app.check("s.dirty and r.training.properties.target==25")?;

    let play_tests = |dir: &Path, case: &str| -> Result<App> {
        let mut a = App::start(Some(dir))?;
        a.click("test")?;
        a.serve(root)?;
        finish(&mut a)?;
        assert!(a.labels(SIZE)?.contains(case));
        a.highlighted("suite", SIZE)?;
        Ok(a)
    };
    let command = |a: &mut App, id: &str| -> Result<()> {
        a.click(id)?;
        a.serve(root)?;
        if id == "reload" {
            finish(a)?;
        }
        Ok(())
    };
    let report = |a: &mut App| -> Result<String> {
        finish(a)?;
        Ok(a.state.get("report")?)
    };
    // Leave the result uncollected until a fresh poll authorizes verification.
    let before_poll = |a: &mut App, op: &str, receipt: &str| -> Result<projects::Scratch> {
        let stage = projects::Scratch::new()?;
        a.click(op)?;
        a.serve(&stage.0)?;
        let start = Instant::now();
        while !fs::read_dir(&stage.0)?.any(|d| d.unwrap().path().join(receipt).is_file()) {
            assert!(start.elapsed().as_secs() < 30, "missing {receipt}");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(!a.worker.as_ref().unwrap().finished());
        Ok(stage)
    };
    let change_before_poll =
        |a: &mut App, op: &str, receipt: &str, path: &Path, action: &str| -> Result<()> {
            let _stage = before_poll(a, op, receipt)?;
            let original = fs::read_to_string(path)?;
            fs::write(path, format!("{original} "))?;
            assert_eq!(report(a)?, format!("Results discarded: {action}"));
            assert!(a.point("replay").is_err());
            fs::write(path, original)?;
            Ok(())
        };
    let reopen = "ax.toml changed. Reopen the project.";
    let sensor = root.join("cli");
    let mut closing = play_tests(&sensor, "lanes")?;
    let stage = before_poll(&mut closing, "case", "case-0/report.json")?;
    drop(closing); // Joins and releases the verification wait without a poll.
    drop(stage);
    let mut q = play_tests(&sensor, "lanes")?;
    change_before_poll(
        &mut q,
        "suite",
        "case-0/report.json",
        &sensor.join("ax.toml"),
        reopen,
    )?;
    change_before_poll(
        &mut q,
        "case",
        "case-0/report.json",
        &sensor.join("main.luau"),
        "main.luau changed. Reload tests.",
    )?;
    command(&mut q, "suite")?;
    assert!(report(&mut q)?.contains("lanes passed"));
    command(&mut q, "suite")?;
    q.dispatch("Escape", "", [0.; 2], SIZE)?;
    q.serve(root)?;
    assert_eq!(report(&mut q)?, "Cancelled");
    q.highlighted("suite", SIZE)?;
    for file in ["tests.json", "session.json", "main.luau", "ax.toml"] {
        let path = sensor.join(file);
        let saved = fs::read(&path)?;
        let mut changed = saved.clone();
        changed.push(b' ');
        fs::write(&path, changed)?;
        command(&mut q, "case")?;
        let text = report(&mut q)?;
        let action = if file == "ax.toml" {
            "Reopen the project"
        } else {
            "Reload tests"
        };
        assert!(
            text.contains(&format!("{file} changed. {action}.")) && !text.contains("passed"),
            "{text}"
        );
        fs::write(&path, saved)?;
    }
    command(&mut q, "case")?;
    assert!(report(&mut q)?.contains("lanes passed"));
    q.highlighted("case", SIZE)?;
    let spec = sensor.join("tests.json");
    let valid = fs::read_to_string(&spec)?;
    fs::write(&spec, valid.replace("126", "127"))?;
    command(&mut q, "reload")?;
    command(&mut q, "suite")?;
    assert!(report(&mut q)?.contains("lanes failed"));
    command(&mut q, "replay")?;
    let wrong = report(&mut q)?;
    assert!(wrong.contains("lanes failed"));
    let folder = wrong
        .lines()
        .find_map(|s| s.strip_prefix("Folder: "))
        .unwrap();
    fs::remove_file(root.join(folder).join("game.axrom"))?;
    command(&mut q, "replay")?;
    assert!(report(&mut q)?.contains("game.axrom: missing"));
    assert!(q.point("replay").is_err());
    fs::write(spec, valid)?;
    let race = root.join("race");
    assert!(kit(&["copy", "pickup", "race"])?.status.success());
    let path = race.join("tests.json");
    let saved = fs::read_to_string(&path)?;
    fs::write(&path, saved.replace(r#""from":179"#, r#""from":178"#))?;
    let mut a = play_tests(&race, "tie")?;
    let mesh = race.join("mesh.json");
    let original = fs::read_to_string(&mesh)?;
    fs::write(&mesh, format!("{original} "))?;
    command(&mut a, "case")?;
    assert!(report(&mut a)?.contains("mesh.json changed. Reload tests."));
    fs::write(mesh, original)?;
    command(&mut a, "reload")?;
    command(&mut a, "prevCase")?;
    command(&mut a, "case")?;
    assert!(report(&mut a)?.contains("opening passed"));
    command(&mut a, "prevCase")?;
    command(&mut a, "case")?;
    let failure = report(&mut a)?;
    assert!(
        failure.contains("late failed: tick 182")
            && failure.contains(r#""max_depth":2"#)
            && failure.contains(r#""max_depth":1"#)
            && !failure.contains("tie passed"),
        "{failure}"
    );
    assert!(a.labels([560, 540])?.contains("tick 182"));
    change_before_poll(
        &mut a,
        "replay",
        "replay-2/report.json",
        &race.join("ax.toml"),
        reopen,
    )?;
    command(&mut a, "case")?;
    assert!(report(&mut a)?.contains("late failed: tick 182"));
    command(&mut a, "replay")?;
    let again = report(&mut a)?;
    assert!(
        again.contains("late failed: tick 182") && again.contains("replay-2"),
        "{again}"
    );
    let output = |text: &str| {
        root.join(
            text.lines()
                .find_map(|s| s.strip_prefix("Folder: "))
                .unwrap(),
        )
    };
    let receipt = output(&again).join("replay-2/report.json");
    let mut bytes = fs::read(&receipt)?;
    bytes.push(b' ');
    fs::write(receipt, bytes)?;
    command(&mut a, "replay")?;
    assert!(report(&mut a)?.contains("report.json changed. Run tests again."));
    assert!(a.point("replay").is_err());
    command(&mut a, "case")?;
    let retry = report(&mut a)?;
    fs::write(output(&retry).join("case-2.axr"), b"replacement")?;
    command(&mut a, "replay")?;
    assert!(report(&mut a)?.contains("case-2.axr changed"));
    assert!(a.point("replay").is_err());
    command(&mut a, "case")?;
    fs::write(&path, saved)?;
    assert!(report(&mut a)?.contains("changed"));
    assert!(a.point("replay").is_err());
    command(&mut a, "reload")?;
    command(&mut a, "suite")?;
    let text = report(&mut a)?;
    assert!(
        text.contains("tie passed")
            && text.contains("second passed")
            && text.contains("late passed")
            && text.contains("opening passed"),
        "{text}"
    );
    assert_eq!(
        text.matches("turn on Frames in Workshop").count(),
        1,
        "{text}"
    );
    assert!(a.point("replay").is_err());

    // Watch the same opening locally. Replay a bad watch before repairing it.
    let mut scenarios: serde_json::Value = serde_json::from_slice(&fs::read(&path)?)?;
    let plan = &mut scenarios["scenarios"][3]["replay"];
    for field in ["remote", "from", "depth", "stalls"] {
        plan.as_object_mut().unwrap().remove(field).unwrap();
    }
    let local = serde_json::to_vec(&scenarios)?;
    scenarios["scenarios"][3]["replay"]["checks"][1][1][0] = 20.into();
    let mut bad = serde_json::to_vec(&scenarios)?;
    bad.resize(INPUT_BYTES, b' ');
    fs::write(&path, bad)?;
    command(&mut a, "reload")?;
    command(&mut a, "prevCase")?;
    for op in ["case", "replay"] {
        command(&mut a, op)?;
        let error = report(&mut a)?;
        assert!(
            error.contains("opening failed: tick 3") && error.contains("x.1"),
            "{error}"
        );
    }
    fs::write(path, local)?;
    command(&mut a, "reload")?;
    command(&mut a, "prevCase")?;
    command(&mut a, "case")?;
    assert!(report(&mut a)?.contains("opening passed"));
    command(&mut a, "suite")?;
    a.dispatch("close", "", [0.; 2], SIZE)?;
    assert!(a.state.get::<bool>("close")?);
    drop(a);

    let (_, rom) = checked_pickup(root)?;
    assert!(kit(&["copy", "pickup", "original"])?.status.success());
    assert_eq!(
        fs::read(root.join("mine/session.json"))?,
        fs::read(root.join("original/session.json"))?
    );
    let original = root.join("original/main.luau");
    assert_eq!(
        fs::read(&original)?,
        include_bytes!("../../../examples/pickup/round.luau")
    );

    assert!(kit(&["check", "mine", "same"])?.status.success());
    assert_eq!(rom, fs::read(root.join("same/game.axrom"))?);
    assert!(kit(&["check", "original", "baseline"])?.status.success());
    assert_ne!(rom, fs::read(root.join("baseline/game.axrom"))?);
    Ok(())
}

fn variant(name: &str, source: &str) -> Result<std::path::PathBuf> {
    let dir = materials(name)?;
    fs::write(dir.join("ax.toml"), source)?;
    fs::copy("examples/pickup/workshop.luau", dir.join("main.luau"))?;
    Ok(dir)
}

#[test]
fn property_paths() -> Result<()> {
    for (i, form) in [
        "properties.mesh = 'pickup'",
        "properties = { mesh = 'pickup' }",
        "[scene.records.training.properties]\nmesh = 'pickup'",
        "[scene.records.training.properties]",
        "properties = {}",
    ]
    .iter()
    .enumerate()
    {
        let src = START
            .replace("[scene.fields]", "[scene.fields]\nmesh = 'string'")
            .replace("properties = { target = 5 }", &format!("{form} # keep"));
        let dir = variant(&format!("paths{i}"), &src)?;
        let app = App::start(Some(&dir))?;
        app.enter("field:amount", "25")?;
        app.check("d.dirty and r.training.properties.amount == 25")?;
        app.click("undo")?;
        app.check("not d.dirty")?;
        app.click("redo")?;
        app.click("save")?;
        drop(app);
        let reopened = App::start(Some(&dir))?;
        reopened
            .check("not d.dirty and not r.training.mesh and r.training.properties.amount == 25")?;
        if i < 3 {
            reopened.check("r.training.properties.mesh == 'pickup'")?;
        }
        assert!(fs::read_to_string(dir.join("ax.toml"))?.contains("# keep"));
        fs::write(
            dir.join("main.luau"),
            "local t=ax.record('training') return {init=function() assert(t.properties.amount==25) end,update=function() ax.finish_match({scores={if t.mesh then 1 else 0,if t.properties.mesh=='pickup' then 1 else 0}}) end,draw=function() end}",
        )?;
        if std::env::var_os("AX_WORKSHOP_TRACE").is_some() {
            println!("Project {}", dir.display());
        } else {
            fs::remove_dir_all(dir)?;
        }
    }
    Ok(())
}

#[test]
fn mesh_paths() -> Result<()> {
    let (header, _) = START.split_once("[scene.records.training]").unwrap();
    for (i,record) in [
        "[scene.records]\ntraining.kind='marker'\ntraining.mesh='pickup' # keep\ntraining.properties.mesh='metadata'",
        "[scene.records]\ntraining={mesh='pickup',kind='marker',properties.mesh='metadata'} # keep",
        "[scene.records]\ntraining={kind='marker',properties.mesh='metadata',mesh='pickup'} # keep",
        "[scene]\nrecords={training.kind='marker', training.mesh='pickup', training.properties.mesh='metadata'} # keep",
        "[scene.records.training]\nkind='marker'\nmesh='pickup' # keep\ntranslation=[1, # X\n2, 3]",
    ].iter().enumerate() {
        let src=format!("{header}mesh='string'\n{record}\n").replace('\n',"\r\n");
        let dir=variant(&format!("detach{i}"),&src)?;
        let app=App::start(Some(&dir))?;
        app.click("mesh")?;
        app.click("choose:")?;
        app.check("d.dirty and not r.training.mesh")?;
        app.click("mesh")?;
        app.click("choose:pickup")?;
        app.enter("field:mesh","changed")?;
        app.enter("translation1","-1.25")?;
        app.click("save")?;
        App::start(Some(&dir))?.check("r.training.mesh=='pickup' and r.training.properties.mesh=='changed' and r.training.translation[1]==-1.25")?;
        let saved=fs::read_to_string(dir.join("ax.toml"))?;
        assert!(saved.contains("# keep\r\n"));
        if i==4 {assert!(saved.contains("[-1.25, # X\r\n2, 3]"));}
        fs::remove_dir_all(dir)?;
    }
    Ok(())
}

#[test]
fn first_line_mesh() -> Result<()> {
    let (header, _) = START.split_once("[scene.records.training]").unwrap();
    let rest = format!(
        " # café\nscene.records.training.kind='marker'\nscene.records.training.properties.mesh='metadata'\n{header}mesh='string'"
    );
    let mut plain = None;
    for mark in ["", "\u{feff}"] {
        let src = format!("{mark}scene.records.training.mesh='pickup'{rest}");
        let dir = variant(&format!("first-line-{}", mark.len()), &src)?;
        let a = App::start(Some(&dir))?;
        a.click("mesh")?;
        a.click("choose:")?;
        assert_eq!(a.source()?, format!("{mark}{rest}"));
        a.click("undo")?;
        assert_eq!(a.source()?, src);
        a.click("redo")?;
        a.click("mesh")?;
        a.click("choose:pickup")?;
        a.enter("field:amount", "25")?;
        a.enter("translation1", "1")?;
        a.enter("translation1", "2")?;
        a.click("save")?;
        drop(a);
        let reopened = App::start(Some(&dir))?;
        reopened.check("not d.dirty and r.training.mesh=='pickup' and r.training.properties.mesh=='metadata' and r.training.properties.amount==25 and r.training.translation[1]==2")?;
        let saved = reopened.source()?;
        assert_eq!(
            saved.strip_prefix(mark),
            Some(plain.get_or_insert_with(|| saved.clone()).as_str())
        );
        if std::env::var_os("AX_WORKSHOP_TRACE").is_some() {
            fs::write(
                dir.join("main.luau"),
                "local t=ax.record('training') return {init=function() assert(t.mesh=='pickup' and t.properties.mesh=='metadata') end,update=function() ax.finish_match({scores={t.properties.amount,t.world[10]}}) end,draw=function() end}",
            )?;
            println!("Project {}", dir.display());
        } else {
            fs::remove_dir_all(dir)?;
        }
    }
    Ok(())
}

#[test]
fn numeric_tokens() -> Result<()> {
    let dir = variant("tokens", START)?;
    let app = App::start(Some(&dir))?;
    app.vm.run(|lua| {
        lua.load("local s=...; s.before=project.read('ax.toml').revision")
            .call::<()>(app.state.clone())
    })?;
    for field in ["field:target", "translation1", "rotation1", "scale1"] {
        for token in [
            "9007199254740993",
            "-9007199254740993",
            "1 # comment",
            "1\nmesh='pickup'",
            "nan",
        ] {
            app.enter(field, token)?;
            app.check("d.revision==s.before and not d.dirty and s.message ~= '' and r.training.properties.target == 5")?;
            app.dispatch("Escape", "", [0.; 2], SIZE)?;
        }
    }
    app.enter("field:target", "9007199254740992")?;
    app.check("r.training.properties.target == 9007199254740992")?;
    app.click("undo")?;
    app.check("not d.dirty")?;
    assert_eq!(fs::read_to_string(dir.join("ax.toml"))?, START);
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn text_overflow() -> Result<()> {
    let dir = variant("text", START)?;
    let app = App::start(Some(&dir))?;
    app.enter("field:target", "9")?;
    app.click("undo")?;
    for tail in ["x", "é"] {
        app.click("field:pickup type")?;
        for _ in 0..255 {
            app.dispatch("text", "x", [0.; 2], SIZE)?;
        }
        app.dispatch("text", tail, [0.; 2], SIZE)?;
        for _ in 0..2 {
            app.dispatch("Enter", "", [0.; 2], SIZE)?;
            app.check("not d.dirty and s.message:find('255') and not r.training.properties['pickup type']")?;
        }
        app.dispatch("Escape", "", [0.; 2], SIZE)?;
    }
    app.click("redo")?;
    app.check("r.training.properties.target==9")?;
    app.click("undo")?;
    assert_eq!(fs::read_to_string(dir.join("ax.toml"))?, START);
    app.enter("field:pickup type", &format!("{}é", "x".repeat(253)))?;
    app.check("#r.training.properties['pickup type']==255")?;
    app.click("undo")?;
    app.check("not d.dirty")?;
    fs::remove_dir_all(dir)?;
    Ok(())
}

fn children(count: usize) -> Result<std::path::PathBuf> {
    let mut src = START.to_owned();
    for i in 0..count {
        src +=
            &format!("\n[scene.records.obj{i}]\nkind='marker'\nparent='training'\nmesh='pickup'\n");
    }
    variant(&format!("children{count}"), &src)
}

#[test]
fn dirty_resize() -> Result<()> {
    for count in [240, 254] {
        let dir = children(count)?;
        let app = App::start(Some(&dir))?;
        app.click("node:training")?;
        app.enter("field:target", "9")?;
        app.check("d.dirty and r.training.properties.target==9")?;
        let budgets = Budgets::new(32 << 20);
        for size in [[1920, 1080], [3840, 2160], [5120, 2880], [720, 540]] {
            app.dispatch("resize", "", [0.; 2], size)?;
            let (quads, _charge) = app.deliver("paint", "", [0.; 2], size, &budgets)?;
            assert!(budgets.usage(Pool::Temporary).live >= quads.capacity() * size_of::<Quad>());
            let _output = budgets
                .reserve(Pool::Display, size[0] as usize * size[1] as usize * 4)
                .unwrap();
            let [_, _, w, h]: [u32; 4] = app.state.get("view")?;
            let (target, _scene) = App::preview_target(
                &budgets,
                [w, h],
                count * (64 + size_of::<Draw>()),
                false,
                Some,
            )
            .unwrap();
            assert_eq!(target, [w, h]);
            println!(
                "{count} children {size:?} target {target:?} temporary {:?} graphics {:?}",
                budgets.usage(Pool::Temporary),
                budgets.usage(Pool::PlannedGraphics)
            );
        }
        assert_eq!(budgets.usage(Pool::Temporary).live, 0);
        assert_eq!(budgets.usage(Pool::PlannedGraphics).live, 0);
        app.click("examples")?;
        app.click("example:pulse")?;
        app.click("file:main.luau")?;
        assert!(app.labels(SIZE)?.contains("--@import hit beam"));
        app.click("back")?;
        app.check("d.dirty and r.training.properties.target==9")?;
        let size = [1920, 1080];
        let point = app.at("save", size)?;
        for event in ["down", "up"] {
            app.dispatch(event, "", point, size)?;
        }
        App::start(Some(&dir))?.check("not d.dirty and r.training.properties.target==9")?;
        fs::remove_dir_all(dir)?;
    }
    Ok(())
}

#[test]
fn recording_changed_during_edit() -> Result<()> {
    let src = format!("{START}\n[streams]\nvoice={{source='line.opus',usage='dialogue'}}\n");
    let dir = variant("changing-voice", &src)?;
    let path = dir.join("line.opus");
    let original = include_bytes!("../../../tests/fixtures/opus/tone.opus");
    fs::write(&path, original)?;
    let app = App::start(Some(&dir))?;
    app.enter("field:target", "9")?;
    // A replacement can exceed an entire dispatch if the editor buffers it again.
    fs::File::create(&path)?.set_len(12 << 20)?;
    app.click("save")?;
    app.click("undo")?;
    app.check("d.dirty and r.training.properties.target==9 and s.message:find('Refresh')")?;
    assert_eq!(fs::read_to_string(dir.join("ax.toml"))?, src);
    fs::remove_file(&path)?;
    app.vm.run(|lua| {
        lua.load(
            r#"
        local t, e = project.list()
        assert(not t and e.context == 'streams' and e.record == 'voice' and e.field == 'line.opus')
    "#,
        )
        .exec()
    })?;
    fs::write(&path, original)?;
    app.click("undo")?;
    app.check("not d.dirty and r.training.properties.target==5")?;
    app.click("redo")?;
    app.click("save")?;
    App::start(Some(&dir))?.check("not d.dirty and r.training.properties.target==9")?;
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn changed_during_cli_export() -> Result<()> {
    let scratch = projects::Scratch::new()?;
    let root = scratch.0.join("room");
    copy_room(&root)?;
    let out = scratch.0.join("room.axrom");
    let source = root.join("main.luau");
    let code = fs::read(&source)?;
    fs::write(&out, b"prior")?;
    let job = crate::devkit::Job::export(&root, &out)?;
    let mut changed = code.clone();
    changed[0] ^= 1;
    fs::write(&source, changed)?;
    let error = job.publish().err().expect("stale CLI export accepted");
    assert!(error.to_string().contains("main.luau changed"), "{error}");
    assert_eq!(fs::read(&out)?, b"prior");
    fs::write(&source, code)?;
    crate::devkit::Job::export(&root, &out)?.publish()?;
    assert_ne!(fs::read(out)?, b"prior");
    Ok(())
}

#[test]
fn recover_dirty_editor() -> Result<()> {
    let dir = variant("recover", START)?;
    let mut app = App::start(Some(&dir))?;
    app.enter("field:target", "9")?;
    // Exercise the real request and the gap between a finished check
    // and publication. No background thread may change the document.
    let budgets = Budgets::new(32 << 20);
    let mut save = None;
    for cancel in ["Escape", "cancelSave"] {
        let point = app.point("save")?;
        for event in ["down", "up"] {
            app.deliver(event, "", point, SIZE, &budgets)?;
        }
        app.request_save(&mut save)?;
        app.dispatch("resize", "", [0.; 2], SIZE)?;
        app.highlighted("cancelSave", SIZE)?;
        app.check("s.saving and d.dirty and s.dirty")?;
        if cancel == "Escape" {
            app.dispatch(cancel, "", [0.; 2], SIZE)?;
        } else {
            app.click(cancel)?;
        }
        app.check("s.request=='cancelSave'")?;
        app.request_save(&mut save)?;
        assert!(save.is_none());
        assert_eq!(fs::read_to_string(dir.join("ax.toml"))?, START);
        app.check("d.dirty and s.dirty and not s.saving and not s.capture")?;
    }
    let small = Budgets::new(1);
    assert!(app.deliver("paint", "", [0.; 2], SIZE, &small).is_err());
    assert_eq!(small.usage(Pool::Temporary).peak, 0);
    let full = small
        .reserve(
            Pool::PlannedGraphics,
            small.remaining(Pool::PlannedGraphics),
        )
        .unwrap();
    assert!(App::preview_target(&small, SIZE, 0, false, Some).is_none());
    drop(full);
    assert!(app.vm.run(|lua| charge_native(lua, u32::MAX)).is_err());
    assert!(app.dispatch("paint", "", [0.; 2], SIZE).is_err());
    app.restart()?;
    app.check("d.dirty and r.training.properties.target==9 and not s.capture")?;
    app.click("undo")?;
    app.check("not d.dirty and r.training.properties.target==5")?;
    app.click("redo")?;
    app.click("save")?;
    App::start(Some(&dir))?.check("not d.dirty and r.training.properties.target==9")?;
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn clipped_groups() -> Result<()> {
    let mut source = START.replace("[scene.fields]", "[scene.fields]\nlink='record'");
    for i in 0..10 {
        source += &format!("\n[scene.records.s{i}]\nkind='region'\n");
    }
    let dir = variant("fix2-focus", &source)?;
    let small = [720, 540];
    for picker in [false, true] {
        for (steps, size) in [(10, SIZE), (2, small), (10, small)] {
            let app = App::start(Some(&dir))?;
            let prefix = if picker { "choose:" } else { "node:" };
            if picker {
                app.click("node:training")?;
                app.click("field:link")?;
            } else {
                app.click("place")?;
                app.dispatch("Escape", "", [0.; 2], SIZE)?;
                app.dispatch("Down", "", [0.; 2], SIZE)?;
            }
            for _ in 0..steps {
                app.dispatch("Down", "", [0.; 2], SIZE)?;
            }
            let old = app.state.get::<String>("focus")?;
            assert!(old.starts_with(prefix));
            let visible = app.at(&old, size).is_ok();
            assert_eq!(visible, steps == 2 || size == SIZE);
            app.dispatch("resize", "", [0.; 2], size)?;
            let new = app.state.get::<String>("focus")?;
            app.dispatch("Enter", "", [0.; 2], size)?;
            println!("{size:?} {old} -> {new}");
            assert!(new.starts_with(prefix), "{old} -> {new}");
            app.at("place", size)?;
            if visible {
                assert_eq!(old, new);
            }
            let id = &new[prefix.len()..];
            if picker {
                app.check(&format!(
                    "r.training.properties.link=='{id}' and s.focus=='field:link'"
                ))?;
            } else {
                app.check(&format!("s.selected=='{id}' and not d.dirty"))?;
            }
        }
    }
    let app = App::start(Some(&dir))?;
    app.click("node:training")?;
    let link = app.point("field:link")?;
    app.dispatch("down", "", link, SIZE)?;
    app.dispatch("Tab", "", link, SIZE)?;
    app.dispatch("up", "", link, SIZE)?;
    app.check("s.group=='choices' and not s.capture")?;
    app.dispatch("Escape", "", link, SIZE)?;
    app.check("s.focus=='field:link' and s.group=='fields'")?;
    for event in ["down", "Enter", "up"] {
        app.dispatch(event, "", link, SIZE)?;
    }
    app.check("s.group=='choices' and not s.capture and not d.dirty")?;
    app.dispatch("Enter", "", link, SIZE)?;
    app.check("s.focus=='field:link' and s.group=='fields' and d.dirty")?;
    app.click("undo")?;
    app.click("field:link")?;
    let short = [1152, 240];
    app.dispatch("resize", "", [0.; 2], short)?;
    app.dispatch("Enter", "", [0.; 2], short)?;
    app.dispatch("resize", "", [0.; 2], SIZE)?;
    app.check("s.focus=='field:link' and not d.dirty and not s.capture")?;
    app.point("node:training")?;
    app.dispatch("Enter", "", [0.; 2], SIZE)?;
    app.check("s.focus:match('^choose:')")?;
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn keyboard_before_release() -> Result<()> {
    let dir = variant("held", START)?;
    let a = App::start(Some(&dir))?;
    let tree = a.point("tree")?;
    for cancel in ["resize", "Escape", "blur"] {
        for event in ["down", "Tab", cancel, "up"] {
            a.dispatch(event, "", tree, SIZE)?;
        }
        a.check("not s.capture and s.activations==0")?;
    }
    for event in ["down", "Enter", "up"] {
        a.dispatch(event, "", tree, SIZE)?;
    }
    assert_eq!(a.state.get::<u32>("activations")?, 1);
    assert!(a.point("node:training").is_err());
    a.dispatch("Enter", "", tree, SIZE)?;
    a.point("node:training")?;
    for early in [true, false] {
        let p = a.point("translation1")?;
        for event in ["down", "Tab", "Enter"] {
            a.dispatch(event, "", p, SIZE)?;
        }
        a.check("s.focus=='translation2' and not s.capture")?;
        let n = a.state.get::<u32>("activations")?;
        if early {
            a.dispatch("up", "", p, SIZE)?;
        }
        a.dispatch("text", "7", p, SIZE)?;
        a.dispatch("Enter", "", p, SIZE)?;
        if !early {
            a.dispatch("up", "", p, SIZE)?;
        }
        assert_eq!(a.state.get::<u32>("activations")?, n);
        a.check("r.training.translation[1]==-4 and r.training.translation[2]==7")?;
        a.click("undo")?;
        assert_eq!(a.source()?, START);
    }
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn active_edit() -> Result<()> {
    let header = START.split_once("[scene.fields]").unwrap().0;
    let compact = [1152, 562];
    for (kind, value, token) in [("number", "37", "37"), ("string", "gem", "\"gem\"")] {
        let fields: String = (0..14).map(|i| format!("v{i}='{kind}'\n")).collect();
        let src = format!(
            "{header}[scene.fields]\n{fields}[scene.records.training]\nkind='region'\nproperties={{}} # keep"
        );
        let dir = variant(&format!("draft-{kind}"), &src)?;
        let a = App::start(Some(&dir))?;
        let send = |event, size| a.dispatch(event, "", [0.; 2], size);
        // Back from the first toolbar item selects the last field in actual layout order.
        send("Back", SIZE)?;
        let target = a.state.get::<String>("focus")?;
        send("Back", SIZE)?;
        let prev = a.state.get::<String>("focus")?;
        send("Tab", SIZE)?;
        send("resize", compact)?;
        let sibling = a.state.get::<String>("focus")?;
        assert_ne!(target, sibling);
        let key = target.strip_prefix("field:").unwrap();
        let other = sibling.strip_prefix("field:").unwrap();
        let path = dir.join("ax.toml");
        let trace = |case: &str, source: &str, other: &str| -> Result<()> {
            if std::env::var_os("AX_WORKSHOP_TRACE").is_some() {
                let copy = variant(&format!("draft-{kind}-{case}"), source)?;
                fs::write(
                    copy.join("main.luau"),
                    format!(
                        "local p=ax.record('training').properties return {{init=function() assert(not project and not editor_clock) end,update=function() ax.finish_match({{scores={{p.{key}=={token} and 37 or 0,p.{other}=={token} and 37 or 0}}}}) end,draw=function() end}}"
                    ),
                )?;
                println!("Project {}: {key} vs {other}", copy.display());
            }
            Ok(())
        };
        for (size, paints, open, before, id) in [
            (compact, 1, "Up", false, &target),
            (compact, 1, "Tab", false, &prev),
            (SIZE, 1, "Up", true, &target),
            ([560, 540], 8, "Back", true, &target),
            ([720, 540], 0, "Tab", false, &prev),
            ([560, 540], 8, "Tab", true, &prev),
            (SIZE, 1, "Tab", false, &target),
            (compact, 1, "Enter", false, &target),
            ([560, 540], 8, "click", true, &target),
            ([720, 540], 0, "Enter", true, &target),
            (compact, 1, "click", false, &sibling),
            (SIZE, 1, "Enter", true, &target),
            ([720, 540], 1, "click", false, &target),
        ] {
            let field = &id[6..];
            let start = if id == &sibling { compact } else { SIZE };
            a.vm.run(|lua| {
                lua.load("local s=...; s.rev=project.read('ax.toml').revision")
                    .call::<()>(a.state.clone())
            })?;
            let begin = || -> Result<()> {
                send("resize", start)?;
                if open == "click" {
                    a.click_at(id, start)?;
                } else if open == "Enter" {
                    a.click_at("scene", start)?;
                    send("Escape", start)?;
                    send("Back", start)?;
                    send("Back", start)?;
                    a.check(&format!("s.focus=='{id}'"))?;
                    send("Enter", start)?;
                } else {
                    let p = a.at(id, start)?;
                    let n = a.state.get::<u32>("activations")?;
                    a.dispatch("down", "", p, start)?;
                    a.dispatch(open, "", p, start)?;
                    a.check(&format!("s.capture=='{id}' and s.focus~='{id}'"))?;
                    a.dispatch("up", "", p, start)?;
                    a.check(&format!("not s.capture and s.focus=='{id}' and s.group=='fields' and s.activations=={}", n + 1))?;
                }
                if before {
                    a.dispatch("text", value, [0.; 2], start)?;
                }
                send("resize", size)?;
                if !before {
                    a.dispatch("text", value, [0.; 2], size)?;
                }
                Ok(())
            };
            begin()?;
            // Read labels in a cancelled pass, without adding paints to the measured sequence.
            let rect = a.vm.run(|_| {
                let rows: Table = a.handler.call(("paint", "", 0, 0, size[0], size[1]))?;
                let status: Table = rows.get(rows.get::<usize>("n")?)?;
                assert_eq!(status.get::<String>(5)?, format!("{field}: {value}_"));
                for row in rows.sequence_values::<Table>() {
                    let r = row?;
                    if r.get::<u32>(6)? == 0x12578aff {
                        assert_eq!(r.get::<String>("id")?, *id);
                        assert_eq!(r.get::<String>(5)?, format!("{field}   -"));
                        assert_eq!(r.get::<i32>(4)?, 26);
                        return Ok([r.get::<i32>(1)?, r.get(2)?, r.get(3)?, 26]);
                    }
                }
                Err(mlua::Error::runtime("missing draft highlight"))
            })?;
            send("Escape", size)?;
            assert_eq!(a.source()?, src);
            if size == compact && open == "Up" {
                trace("escape", &a.source()?, &prev[6..])?;
            }
            if size == compact && id == &target && open == "Enter" {
                trace("cancel", &fs::read_to_string(&path)?, other)?;
            }
            begin()?;
            for _ in 0..paints {
                let q = send("paint", size)?;
                let mut lit = q.iter().filter(|q| q.rgba == 0x12578aff);
                assert_eq!(lit.next().unwrap().dst, rect);
                assert!(lit.next().is_none());
            }
            a.check("d.revision==s.rev and not d.dirty")?;
            send("Enter", size)?;
            a.check("d.revision~=s.rev and d.dirty")?;
            let edited = src.replace(
                "properties={}",
                &format!("properties={{\"{field}\" = {token}}}"),
            );
            assert_eq!(a.source()?, edited);
            println!("{kind} {open} {size:?} {paints} paints: {id} {rect:?} -> {token}");
            a.click_at("undo", size)?;
            assert_eq!(a.source()?, src);
            a.click_at("redo", size)?;
            assert_eq!(a.source()?, edited);
            if size == compact {
                a.click_at("save", size)?;
                let cold = App::start(Some(&dir))?.source()?;
                assert_eq!(cold, edited);
                if open == "Tab" || open == "Up" {
                    trace(open, &cold, &prev[6..])?;
                } else {
                    trace(field, &cold, other)?;
                }
            }
            a.click_at("undo", size)?;
            if size == compact {
                a.click_at("save", size)?;
            }
        }
        a.click(&target)?;
        if kind == "number" {
            a.dispatch("text", "x", [0.; 2], SIZE)?;
            send("Enter", compact)?;
            a.check("not d.dirty and s.message:find('finite number')")?;
            send("Backspace", compact)?;
        }
        a.dispatch("text", value, [0.; 2], compact)?;
        for short in [[1152, 240], [1152, 281]] {
            send("resize", short)?;
            assert!(!send("paint", short)?.iter().any(|q| q.rgba == 0x12578aff));
            send("Enter", short)?;
            assert_eq!(a.source()?, src);
        }
        send("resize", SIZE)?;
        a.check(&format!("s.focus=='{target}' and not d.dirty"))?;
        let center = a.point(&target)?;
        let quads = send("paint", SIZE)?;
        let [x, y, w, h] = quads.iter().find(|q| q.rgba == 0x12578aff).unwrap().dst;
        assert_eq!(center, [x as f64 + w as f64 / 2., y as f64 + h as f64 / 2.]);
        send("Enter", SIZE)?;
        assert_eq!(fs::read_to_string(&path)?, src);
        a.click("save")?;
        drop(a);
        let reopened = App::start(Some(&dir))?;
        reopened.check(&format!("not d.dirty and r.training.properties.{key}=={token} and not r.training.properties.{other}"))?;
        trace("back", &reopened.source()?, other)?;
        fs::remove_dir_all(dir)?;
    }
    Ok(())
}

#[test]
fn picker_current() -> Result<()> {
    for (node, field) in [("training", "link"), ("west", "material")] {
        let mut src = if field == "link" {
            START.replace("[scene.fields]", "[scene.fields]\nlink='record'")
        } else {
            include_str!("../../../examples/pickup/materials.toml").to_string()
        };
        for i in 0..8 {
            src += &format!("\n[scene.records.tint{i}]\nkind='marker'\n");
            if field == "material" {
                src += &format!("properties.base={}\n", (i + 1) * 10000);
            }
        }
        let dir = variant(field, &src)?;
        let control = format!("field:{field}");
        let select = format!("node:{node}");
        let a = App::start(Some(&dir))?;
        a.click(&select)?;
        a.click(&control)?;
        // Choices end the tab order. Use the actual last ID, not table iteration order.
        for _ in 0..100 {
            a.dispatch("Tab", "", [0.; 2], SIZE)?;
            if a.state.get::<String>("focus")? == "tree" {
                break;
            }
        }
        a.dispatch("Back", "", [0.; 2], SIZE)?;
        let target = a.state.get::<String>("focus")?;
        let id = target.strip_prefix("choose:").unwrap();
        a.click(&target)?;
        a.click("save")?;
        drop(a);
        let before = fs::read_to_string(dir.join("ax.toml"))?;
        let a = App::start(Some(&dir))?;
        a.click(&select)?;
        a.enter("translation1", "8")?;
        a.click("undo")?;
        a.vm.run(|lua| {
            lua.load("local s=...; s.rev=project.read('ax.toml').revision")
                .call::<()>(a.state.clone())
        })?;
        for (size, paints, pointer, resize_after) in [
            (SIZE, 1, false, false),
            ([720, 540], 8, false, false),
            ([560, 540], 0, true, false),
            ([720, 540], 1, true, true),
        ] {
            let start = if resize_after { SIZE } else { size };
            a.dispatch("resize", "", [0.; 2], start)?;
            if pointer {
                a.click_at(&control, start)?;
            } else {
                for _ in 0..100 {
                    if a.state.get::<String>("focus")? == control {
                        break;
                    }
                    a.dispatch("Tab", "", [0.; 2], start)?;
                }
                assert_eq!(a.state.get::<String>("focus")?, control);
                a.dispatch("Enter", "", [0.; 2], start)?;
            }
            if resize_after {
                a.dispatch("resize", "", [0.; 2], size)?;
            }
            // Locate the row on a cancelled opening; don't add paints to the measured sequence.
            let center = a.at(&target, size)?;
            a.dispatch("Escape", "", [0.; 2], size)?;
            a.check(&format!(
                "s.focus=='{control}' and d.revision==s.rev and not d.dirty"
            ))?;
            if pointer {
                a.click_at(&control, start)?;
            } else {
                a.dispatch("Enter", "", [0.; 2], start)?;
            }
            if resize_after {
                a.dispatch("resize", "", [0.; 2], size)?;
            }
            for _ in 0..paints {
                let q = a.dispatch("paint", "", [0.; 2], size)?;
                let mut focus = q.iter().filter(|q| q.rgba == 0x12578aff);
                let [x, y, w, h] = focus.next().expect("missing choice highlight").dst;
                assert!(focus.next().is_none());
                assert_eq!(center, [x as f64 + w as f64 / 2., y as f64 + h as f64 / 2.]);
            }
            assert_eq!(a.state.get::<String>("focus")?, target);
            a.dispatch("Enter", "", [0.; 2], size)?;
            a.check(&format!("s.focus=='{control}' and d.revision==s.rev and not d.dirty and r.{node}.properties.{field}=='{id}'"))?;
            assert_eq!(a.source()?, before);
            println!("{field} {size:?} {paints} paints: retained {target}");
        }
        a.click("redo")?;
        a.check(&format!("r.{node}.translation[1]==8"))?;
        a.click("undo")?;
        a.click_at(&control, [720, 540])?;
        a.dispatch("Up", "", [0.; 2], [720, 540])?;
        let other = a.state.get::<String>("focus")?;
        assert_ne!(other, target);
        let next = other.strip_prefix("choose:").unwrap();
        a.dispatch("Enter", "", [0.; 2], [720, 540])?;
        a.check(&format!(
            "d.dirty and r.{node}.properties.{field}=='{next}'"
        ))?;
        a.click("undo")?;
        assert_eq!(a.source()?, before);
        a.click("save")?;
        drop(a);
        App::start(Some(&dir))?.check(&format!("r.{node}.properties.{field}=='{id}'"))?;
        if std::env::var_os("AX_WORKSHOP_TRACE").is_some() {
            if field == "material" {
                fs::copy("examples/pickup/materials.luau", dir.join("main.luau"))?;
            } else {
                fs::write(
                    dir.join("main.luau"),
                    format!(
                        "local id=ax.record('training').properties.link return {{init=function() assert(ax.record(id).id=='{id}') end,update=function() ax.finish_match({{scores={{1,0}}}}) end,draw=function() end}}"
                    ),
                )?;
            }
            println!("Project {}", dir.display());
        } else {
            fs::remove_dir_all(dir)?;
        }
    }
    Ok(())
}

#[test]
fn filtered_material() -> Result<()> {
    let dir = materials("filtered")?;
    let path = dir.join("ax.toml");
    let src = fs::read_to_string(&path)?.replacen("material = \"blue\"", "material = \"lane\"", 1);
    fs::write(&path, &src)?;
    let a = App::start(Some(&dir))?;
    a.click("node:west")?;
    a.click("field:material")?;
    assert!(a.point("choose:lane").is_err());
    a.check("s.focus=='cancel'")?;
    a.point("cancel")?;
    a.dispatch("Enter", "", [0.; 2], SIZE)?;
    assert_eq!(a.source()?, src);
    a.dispatch("Escape", "", [0.; 2], SIZE)?;
    a.click("field:material")?;
    a.click("choose:red")?;
    a.check("r.west.properties.material=='red' and r.east.properties.material=='blue'")?;
    a.click("undo")?;
    assert_eq!(a.source()?, src);
    drop(a);
    let empty = src
        .replace("properties = { base = 0xff0000 }", "")
        .replace("properties = { base = 0x0000ff }", "");
    fs::write(&path, &empty)?;
    let a = App::start(Some(&dir))?;
    a.click("node:west")?;
    a.click("field:material")?;
    a.dispatch("Enter", "", [0.; 2], SIZE)?;
    a.check("not d.dirty and s.focus=='field:material' and s.message:find('No records')")?;
    assert_eq!(a.source()?, empty);
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn collection_creation() -> Result<()> {
    let (header, _) = START.split_once("[scene.fields]").unwrap();
    let (top, modes) = header.split_once("[modes]").unwrap();
    let fields = "amount='number',target='number'";
    let body = "kind='region',properties={target=5}";
    let mut expected = None;
    let forms = [
        format!(
            "[scene]\nfields={{{fields}}}\n[scene.records.training]\nkind='region'\nproperties.target=5"
        ),
        format!(
            "[scene]\nfields={{{fields}}}\n[scene.records]\ntraining.kind='region'\ntraining.properties.target=5"
        ),
        format!("[scene]\nfields={{{fields}}}\n[scene.records]\ntraining={{{body}}}"),
        format!(
            "[scene]\nfields={{{fields}}}\nrecords={{training.kind='region',training.properties.target=5}}"
        ),
        format!("[scene]\nfields={{{fields}}}\nrecords={{training={{{body}}}}}"),
        format!("scene={{fields={{{fields}}},records={{training={{{body}}}}}}}"),
        format!("scene={{fields={{{fields}}},records.training={{{body}}}}}"),
        format!("scene.fields={{{fields}}}\nscene.records.training={{{body}}}"),
        "[scene.fields]\namount='number'\ntarget='number'\n[scene.records.'training']\nkind='region'\nproperties.target=5".to_string(),
        format!(
            "[scene.records.training]\nkind='region'\nproperties.target=5\n[scene]\nfields={{{fields}}}"
        ),
    ];
    let mut plain = String::new();
    for (i, form, mark) in forms
        .iter()
        .enumerate()
        .flat_map(|(i, f)| [(i, f, ""), (i, f, "\u{feff}")])
    {
        let src = format!("{mark}{top}{form} # keep\n[modes]{modes}# end").replace('\n', "\r\n");
        let dir = variant(&format!("collection{i}-{}", mark.len()), &src)?;
        let path = dir.join("ax.toml");
        for (op, id) in [("scene", "arena"), ("place", "west")] {
            let app = App::start(Some(&dir))?;
            app.enter(op, id)?;
            app.check(&format!(
                "d.dirty and r.{id} and r.training.properties.target==5"
            ))?;
            // A single insertion must leave every other byte intact.
            let edited = app.source()?;
            let prefix = src
                .bytes()
                .zip(edited.bytes())
                .take_while(|(a, b)| a == b)
                .count();
            assert!(edited.ends_with(&src[prefix..]));
            app.click("undo")?;
            app.check("not d.dirty")?;
            assert_eq!(app.source()?, src);
            app.enter(op, "training")?;
            app.check("not d.dirty and s.message:find('already exists')")?;
            app.dispatch("Escape", "", [0.; 2], SIZE)?;
            app.vm.run(|lua| lua.load("local d=project.read('ax.toml'); local ok,e=project.edit('ax.toml','stale',d.source); assert(not ok and e.code=='stale' and d.revision==project.read('ax.toml').revision)").exec())?;
            app.enter("field:target", "invalid")?;
            app.check("not d.dirty and s.message:find('finite number')")?;
            app.dispatch("Escape", "", [0.; 2], SIZE)?;
            app.click("redo")?;
            assert_eq!(app.source()?, edited);
            app.check(&format!("d.dirty and r.{id}"))?;
            assert_eq!(fs::read_to_string(&path)?, src);
        }
        let a = App::start(Some(&dir))?;
        a.enter("scene", "bankN")?;
        a.check("not d.dirty and not r.bankN")?;
        painted_text(&a, [560, 540], 250, 516, "ID 1-32: a-z then a-z 0-9 _ or -")?;
        a.dispatch("Escape", "", [0.; 2], SIZE)?;
        a.enter("scene", "training")?;
        a.check("not d.dirty and s.message:find('already exists')")?;
        a.dispatch("Escape", "", [0.; 2], SIZE)?;
        a.enter("scene", "arena")?;
        a.enter("field:target", "50")?;
        for (id, n) in [("west", "40"), ("east", "10")] {
            a.enter("place", id)?;
            a.enter("field:amount", n)?;
        }
        a.click("save")?;
        drop(a);
        let saved = fs::read_to_string(path)?;
        if mark.is_empty() {
            plain.clone_from(&saved);
        } else {
            assert_eq!(saved.strip_prefix(mark), Some(plain.as_str()));
        }
        assert!(saved.contains(&format!("# keep\n[modes]{modes}# end").replace('\n', "\r\n")));
        App::start(Some(&dir))?.check("not d.dirty and r.training.properties.target==5 and r.arena.properties.target==50 and r.west.parent=='arena' and r.east.parent=='arena' and r.west.properties.amount==40 and r.east.properties.amount==10")?;
        let rom = ax_core::cartridge::export::build(&dir)?;
        assert_eq!(
            expected
                .get_or_insert_with(|| rom.bytes().to_vec())
                .as_slice(),
            rom.bytes()
        );
        if std::env::var_os("AX_WORKSHOP_TRACE").is_some() {
            println!("Project {}", dir.display());
        } else {
            fs::remove_dir_all(dir)?;
        }
    }
    // Absent scene is supported. An explicitly empty records table is not.
    for mark in ["", "\u{feff}"] {
        let dir = variant("empty", &format!("{mark}{header}"))?;
        let app = App::start(Some(&dir))?;
        app.enter("scene", "arena")?;
        app.click("undo")?;
        assert!(!app.state.get::<bool>("dirty")?);
        app.click("redo")?;
        app.enter("place", "west")?;
        app.click("save")?;
        App::start(Some(&dir))?
            .check("not d.dirty and r.west.parent=='arena' and r.west.mesh=='pickup'")?;
        let saved = fs::read_to_string(dir.join("ax.toml"))?;
        if mark.is_empty() {
            plain = saved;
        } else {
            assert_eq!(saved.strip_prefix(mark), Some(plain.as_str()));
        }
        fs::remove_dir_all(dir)?;
    }
    Ok(())
}

#[test]
fn tree_focus() -> Result<()> {
    let dir = children(10)?;
    let app = App::start(Some(&dir))?;
    let small = [720, 540];
    let id = (0..10)
        .map(|i| format!("node:obj{i}"))
        .find(|id| app.at(id, small).is_err())
        .unwrap();
    app.click(&id)?;
    app.dispatch("down", "", app.point(&id)?, SIZE)?;
    app.check("s.capture==s.focus")?;
    app.dispatch("resize", "", [0.; 2], small)?;
    app.check("not s.capture and s.focus=='node:training'")?;
    app.dispatch("Enter", "", [0.; 2], small)?;
    app.check("s.focus=='node:training' and s.selected=='training' and not s.capture")?;
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn dense_labels_cycle() -> Result<()> {
    let dir = children(9)?;
    let app = App::start(Some(&dir))?;
    let mut selected = std::collections::BTreeSet::new();
    let size = [720, 540];
    app.dispatch("resize", "", [0.; 2], size)?;
    for id in (0..9)
        .map(|i| format!("obj{i}"))
        .chain(["training".to_owned()])
    {
        if let Ok(p) = app.at(&format!("point:{id}"), size) {
            for _ in 0..10 {
                for event in ["down", "up"] {
                    app.dispatch(event, "", p, size)?;
                }
                selected.insert(app.state.get::<String>("selected")?);
            }
        }
    }
    assert_eq!(selected.len(), 10);
    app.check("not d.dirty")?;
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn coincident_labels() -> Result<()> {
    let dir = variant("coincident", START)?;
    let app = App::start(Some(&dir))?;
    app.enter("scene", "arena")?;
    app.enter("scene", "extra")?;
    app.enter("place", "child")?;
    app.enter("translation1", "0")?;
    app.click("save")?;
    let saved = fs::read(dir.join("ax.toml"))?;
    for size in [SIZE, [720, 540], SIZE] {
        app.dispatch("resize", "", [0.; 2], size)?;
        for id in ["arena", "extra", "child"] {
            let p = app.at(&format!("point:{id}"), size)?;
            for event in ["down", "up"] {
                app.dispatch(event, "", p, size)?;
            }
            app.check(&format!(
                "s.selected=='{id}' and s.world['{id}'][10]==0 and not d.dirty"
            ))?;
        }
    }
    assert_eq!(saved, fs::read(dir.join("ax.toml"))?);
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn author_scene() -> Result<()> {
    use ax_core::cartridge::export::build;

    for typed in [false, true] {
        let base = std::env::var_os("CARGO_TARGET_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let dir = base.join(format!("scene-{}-{typed}", std::process::id()));
        fs::create_dir(&dir)?;
        let path = dir.join("ax.toml");
        let mut src = include_str!("../../../examples/pickup/workshop.toml").to_owned();
        if !typed {
            src = src.replace("\"pickup type\" = \"string\"", "");
        }
        fs::write(&path, &src)?;
        for name in ["mesh.json", "session.json"] {
            fs::copy(Path::new("examples/pickup").join(name), dir.join(name))?;
        }
        fs::copy("examples/pickup/workshop.luau", dir.join("main.luau"))?;
        fs::write(
            dir.join("tool.luau"),
            "--@module editor 1\nerror('unapproved')",
        )?;
        let app = App::start(Some(&dir))?;
        app.enter("scene", "arena")?;
        app.check("s.selected == 'arena' and r.arena.kind == 'region'")?;
        app.enter("scene", "arena")?;
        app.check("s.message:find('already exists')")?;
        app.dispatch("Escape", "", [0.; 2], SIZE)?;
        app.enter("field:target", "50")?;
        app.enter("translation2", "1")?;
        app.enter("scale2", "2")?;
        for (id, amount) in [("west", "25"), ("east", "10")] {
            app.enter("place", id)?;
            app.check(&format!(
                "s.selected == '{id}' and r.{id}.parent == 'arena'"
            ))?;
            app.enter("field:amount", amount)?;
            if typed {
                app.enter("field:pickup type", "healthpack")?;
            }
        }
        app.check("r.west.properties.amount == 25 and r.east.properties.amount == 10")?;
        app.click("save")?;
        let before = fs::read(&path)?;
        let rom = dir.join("saved.axrom");
        let baseline = build(&dir)?;
        baseline.publish(&rom)?;
        drop(app);
        let app = App::start(Some(&dir))?;
        for target in [
            "node:arena",
            "node:east",
            "node:west",
            "point:arena",
            "point:east",
            "point:west",
        ] {
            app.click(target)?;
            app.check(&format!(
                "s.selected == '{}'",
                target.split_once(':').unwrap().1
            ))?;
        }
        app.click("orbit")?;
        app.dispatch("resize", "", [0.; 2], [720, 600])?;
        app.click("node:arena")?;
        for key in ["Down", "Enter"] {
            app.dispatch(key, "", [0.; 2], [720, 600])?;
        }
        app.check("s.focus == 'node:'..s.selected and r[s.selected].parent == 'arena'")?;
        app.click("node:west")?;
        assert!(!app.dispatch("paint", "", [0.; 2], [720, 600])?.is_empty());
        app.check("s.selected == 'west' and not d.dirty")?;
        app.dispatch("close", "", [0.; 2], SIZE)?;
        drop(app);
        assert_eq!(fs::read(&path)?, before);
        let app = App::start(Some(&dir))?;
        app.click("point:west")?;
        let [x, y] = app.point("drag")?;
        for finish in ["blur", "up"] {
            app.dispatch("down", "", [x, y], SIZE)?;
            for event in ["Tab", "Enter"] {
                app.dispatch(event, "", [x, y], SIZE)?;
                app.check("s.focus=='drag' and s.capture=='drag'")?;
            }
            for offset in [10., 20., 40.] {
                app.dispatch("move", "", [x - offset, y], SIZE)?;
            }
            app.check("s.world.west[10] == -2 and s.world.west[11] == 1 and r.west.translation[1] == -1 and not d.dirty")?;
            app.dispatch(finish, "", [x - 40., y], SIZE)?;
            if finish == "blur" {
                app.check("s.world.west[10] == -1 and not d.dirty and not s.capture")?;
                app.click("undo")?;
                app.check("not d.dirty and s.message ~= ''")?;
            }
        }
        app.check("r.west.translation[1] == -2")?;
        app.click("undo")?;
        app.check("not d.dirty and r.west.translation[1] == -1")?;
        app.click("redo")?;
        app.enter("rotation3", "1")?;
        app.enter("scale1", "0")?;
        app.check("s.message ~= '' and not r.west.scale")?;
        app.dispatch("Escape", "", [0.; 2], SIZE)?;
        app.enter("scale1", "2")?;
        app.check("s.world.west[2] == 4 and s.world.west[4] == -1 and s.world.east[5] == 2")?;
        for bad in ["oops", "41"] {
            app.enter("field:amount", bad)?;
            app.check("s.message ~= '' and r.west.properties.amount == 25")?;
            app.dispatch("Escape", "", [0.; 2], SIZE)?;
        }
        app.enter("field:amount", "40")?;
        app.click("undo")?;
        app.check("r.west.properties.amount == 25")?;
        app.click("redo")?;
        app.vm.run(|lua| {
            lua.load(
                r#"
            local d = project.read('ax.toml')
            local ok,e = project.edit('ax.toml','stale',d.source)
            assert(not ok and e.code == 'stale')
            local broken,count = d.source:gsub('("west" = {.-mesh = )"pickup"','%1"broken"',1)
            assert(count == 1)
            ok,e = project.edit('ax.toml',d.revision,broken)
            assert(not ok and e.record == 'west' and e.field == 'mesh')
            assert(project.read('ax.toml').revision == d.revision)
        "#,
            )
            .exec()
        })?;
        app.click("undo")?;
        app.check("r.west.properties.amount == 25")?;
        app.click("redo")?;
        fs::write(&path, &src)?;
        app.click("save")?;
        app.check("d.dirty and s.message ~= ''")?;
        assert_eq!(fs::read_to_string(&path)?, src);
        assert_eq!(fs::read(&rom)?, baseline.bytes());
        fs::write(&path, before)?;
        let stage = path.with_added_extension("partial");
        fs::write(&stage, "occupied")?;
        app.click("save")?;
        app.check("d.dirty and s.message ~= ''")?;
        assert_eq!(build(&dir)?.bytes(), baseline.bytes());
        fs::remove_file(stage)?;
        app.click("save")?;
        app.check("not d.dirty")?;
        build(&dir)?.publish(&rom)?;
        assert_ne!(fs::read(&rom)?, baseline.bytes());
        app.dispatch("close", "", [0.; 2], SIZE)?;
        app.check("s.close")?;
        drop(app);
        let reopened = App::start(Some(&dir))?;
        reopened.check("s.world.west[2] == 4 and s.world.west[4] == -1 and s.world.west[11] == 1 and s.world.east[5] == 2 and s.world.east[11] == 1")?;
        reopened.check("r.arena.properties.target == 50 and r.training.properties.target == 5 and r.west.properties.amount == 40 and r.east.properties.amount == 10 and r.west.mesh == 'pickup' and r.west.mesh == r.east.mesh and s.world.west[10] == -2 and s.world.east[10] == 1 and r.west.rotation[3] == 1 and r.west.scale[1] == 2")?;
        if typed {
            reopened.check("r.west.properties['pickup type'] == 'healthpack' and r.east.properties['pickup type'] == 'healthpack'")?;
        }
        assert_eq!(
            fs::read(dir.join("mesh.json"))?,
            include_bytes!("../../../examples/pickup/mesh.json")
        );
        drop(reopened);
        if std::env::var_os("AX_WORKSHOP_TRACE").is_some() {
            let kind = if typed { "'healthpack'" } else { "nil" };
            let rules = fs::read_to_string(dir.join("main.luau"))?;
            fs::write(
                dir.join("main.luau"),
                format!(
                    r#"
                local a, b = ax.record('west'), ax.record('east')
                assert(a.id == 'west' and b.id == 'east' and a.mesh == 'pickup' and a.mesh == b.mesh)
                assert(a.world[10] == -2 and a.world[11] == 1 and a.world[2] == 4 and a.world[4] == -1)
                assert(b.world[10] == 1 and b.world[11] == 1 and b.world[1] == 1 and b.world[5] == 2)
                assert(a.properties.amount == 40 and b.properties.amount == 10)
                assert(a.properties['pickup type'] == {kind} and b.properties['pickup type'] == {kind})
                assert(ax.record('arena').properties.target == 50 and ax.record('training').properties.target == 5)
                {rules}"#
                ),
            )?;
            println!("Project {}", dir.display());
        } else {
            fs::remove_dir_all(dir)?;
        }
    }
    Ok(())
}

#[test]
fn winch_studio_lighting() -> Result<()> {
    let scratch = projects::Scratch::new()?;
    let root = scratch.0.join("winch");
    crate::examples::EXAMPLES
        .iter()
        .find(|e| e.name == "winch")
        .unwrap()
        .copy(&root)?;
    let manifest = root.join("ax.toml");
    let original = fs::read_to_string(&manifest)?;
    let values = [
        ["ambient", "0.18", "0.5", "-0.01"],
        ["directional", "3.9", "2.25", "65504.1"],
        ["point", "0.35", "0.75", "-1"],
        ["spot", "1.35", "4.5", "65505"],
    ];
    let properties = |index: usize| {
        values
            .iter()
            .map(|row| format!("{} = {}", row[0], row[index]))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let checks = |index: usize| {
        values
            .iter()
            .map(|row| format!("r.studio.properties.{} == {}", row[0], row[index]))
            .collect::<Vec<_>>()
            .join(" and ")
    };
    let defaults_line = format!("properties = {{ {} }}", properties(1));
    let edited_line = format!("properties = {{ {} }}", properties(2));
    assert!(original.contains(&defaults_line));
    let expected = original.replace(&defaults_line, &edited_line);
    let baseline = ax_core::cartridge::export::build(&root)?.bytes().to_vec();
    let app = App::start(Some(&root))?;
    app.check(&format!(
        "{} and r.left.kind=='region' and r.left.mesh=='crane' and r.left.translation[1]==-2 and r.right.kind=='region' and r.right.mesh=='crane' and r.right.translation[1]==2 and r.studio.kind=='marker'",
        checks(1)
    ))?;
    for [field, ..] in values {
        app.check(&format!(
            "d.scene.fields.{field}.type=='number' and d.scene.fields.{field}.min==0 and d.scene.fields.{field}.max==65504"
        ))?;
    }
    app.click("node:studio")?;
    let labels = app.labels(SIZE)?;
    for [field, default, ..] in values {
        assert!(labels.contains(&format!("{field}   {default}")), "{labels}");
    }
    // Invalid values below and above the shared bounds leave the saved scene intact.
    for [field, default, _, invalid] in values {
        app.enter(&format!("field:{field}"), invalid)?;
        let message = app.state.get::<String>("message")?;
        assert!(
            message.starts_with(&format!("studio / {field}: "))
                && message.contains(&format!("studio.\"{field}\": outside declared range")),
            "{message}"
        );
        app.check(&format!(
            "not d.dirty and r.studio.properties.{field} == {default}"
        ))?;
        assert_eq!(app.source()?, original);
        app.dispatch("Escape", "", [0.; 2], SIZE)?;
    }
    let point_row = values.iter().find(|row| row[0] == "point").unwrap();
    let spot_row = values.iter().find(|row| row[0] == "spot").unwrap();
    let ambient_row = values.iter().find(|row| row[0] == "ambient").unwrap();
    // Both endpoints of the documented range are accepted.
    for (field, default, value) in [
        (point_row[0], point_row[1], "0"),
        (spot_row[0], spot_row[1], "65504"),
    ] {
        app.enter(&format!("field:{field}"), value)?;
        app.check(&format!(
            "d.dirty and r.studio.properties.{field} == {value}"
        ))?;
        app.click("undo")?;
        app.check(&format!(
            "not d.dirty and r.studio.properties.{field} == {default}"
        ))?;
    }
    // Escape cancels an entry without changing the document.
    app.click(&format!("field:{}", ambient_row[0]))?;
    app.dispatch("text", "0.9", [0.; 2], SIZE)?;
    app.dispatch("Escape", "", [0.; 2], SIZE)?;
    app.check(&format!("not d.dirty and {}", checks(1)))?;
    assert_eq!(app.source()?, original);
    // Edit all four intensities through the typed inspector.
    for [field, _, edited, _] in values {
        app.enter(&format!("field:{field}"), edited)?;
        app.check(&format!(
            "d.dirty and r.studio.properties.{field} == {edited}"
        ))?;
    }
    let labels = app.labels(SIZE)?;
    for [field, _, edited, _] in values {
        assert!(labels.contains(&format!("{field}   {edited}")), "{labels}");
    }
    app.click("undo")?;
    app.check(&format!(
        "d.dirty and r.studio.properties.{} == {}",
        spot_row[0], spot_row[1]
    ))?;
    app.click("redo")?;
    app.check(&format!(
        "d.dirty and r.studio.properties.{} == {}",
        spot_row[0], spot_row[2]
    ))?;
    for _ in 0..4 {
        app.click("undo")?;
    }
    app.check(&format!("not d.dirty and {}", checks(1)))?;
    for _ in 0..4 {
        app.click("redo")?;
    }
    app.check(&format!("d.dirty and {}", checks(2)))?;
    // A dirty scene cannot export and saved previews still use the saved defaults.
    app.click("export")?;
    app.check("s.dirty and not s.request and not s.panel")?;
    assert_eq!(
        app.state.get::<String>("message")?,
        "Save changes before export."
    );
    app.dispatch("Escape", "", [0.; 2], SIZE)?;
    assert_eq!(fs::read_to_string(&manifest)?, original);
    let preview = |app: &App| -> Result<Vec<u8>> {
        let (path, limits) = app
            .project
            .as_ref()
            .unwrap()
            .preview_sources()
            .map_err(|e| e.detail)?;
        let stage = projects::Scratch::new()?;
        let dir = stage.0.join("preview");
        let job =
            crate::devkit::Job::project(&path, &dir, false, Some((limits, Default::default())))?;
        Ok(job.candidate.bytes().to_vec())
    };
    assert_eq!(preview(&app)?, baseline);
    // Cancelling Save keeps both the file and the pending edits.
    let budgets = Budgets::new(32 << 20);
    let mut save = None;
    let save_button = app.point("save")?;
    for event in ["down", "up"] {
        app.deliver(event, "", save_button, SIZE, &budgets)?;
    }
    app.request_save(&mut save)?;
    app.check("s.saving and d.dirty and s.dirty")?;
    app.dispatch("Escape", "", [0.; 2], SIZE)?;
    app.check("s.request=='cancelSave'")?;
    app.request_save(&mut save)?;
    assert!(save.is_none());
    app.check("d.dirty and s.dirty and not s.saving and not s.capture")?;
    assert_eq!(fs::read_to_string(&manifest)?, original);
    // Save, then preview and export the same saved bytes through production paths.
    app.click("save")?;
    app.check(&format!(
        "not d.dirty and {} and r.left.mesh=='crane' and r.right.mesh=='crane'",
        checks(2)
    ))?;
    assert_eq!(fs::read_to_string(&manifest)?, expected);
    let edited = ax_core::cartridge::export::build(&root)?.bytes().to_vec();
    assert_ne!(edited, baseline);
    assert_eq!(preview(&app)?, edited);
    let out = scratch.0.join("studio.axrom");
    import::export(&root.canonicalize()?, &out, &mut std::io::sink())?;
    assert_eq!(fs::read(&out)?, edited);
    // Move the exported cartridge away from its project and inspect it there.
    let moved_dir = projects::Scratch::new()?;
    let moved = moved_dir.0.join("Moved.axrom");
    fs::rename(&out, &moved)?;
    let (report, _) = crate::devkit::inspect(&moved, |_| {})?;
    assert_eq!(report["scene"]["records"]["studio"]["kind"], "marker");
    assert_eq!(report["scene"]["records"]["left"]["kind"], "region");
    assert_eq!(report["scene"]["records"]["left"]["mesh"], "crane");
    assert_eq!(report["scene"]["records"]["right"]["kind"], "region");
    assert_eq!(report["scene"]["records"]["right"]["mesh"], "crane");
    // Reopening restores the saved intensities and the untouched crane records.
    drop(app);
    let reopened = App::start(Some(&root))?;
    reopened.check(&format!(
        "not d.dirty and {} and r.left.translation[1]==-2 and r.right.translation[1]==2",
        checks(2)
    ))?;
    assert_eq!(reopened.source()?, expected);
    reopened.click("node:studio")?;
    let labels = reopened.labels(SIZE)?;
    for [field, _, edited, _] in values {
        assert!(labels.contains(&format!("{field}   {edited}")), "{labels}");
    }
    Ok(())
}

#[test]
fn widget_identity_and_clip() -> Result<()> {
    let app = App::start(None)?;
    app.vm.run(|lua| {
        let widgets: Table = lua.load(include_str!("../../shared/widgets.luau")).eval()?;
        lua.load(
            r#"
            local ui = ...
            local rows, s = {n=0}, {focus='a'}
            ui.row(rows,'a','A',0,0,80,30,40,20)
            ui.row(rows,'b','B',0,30,80,30,40,60)
            ui.update(rows,s,'down',41,10)
            assert(not s.capture and not ui.update(rows,s,'up',41,10))
            ui.update(rows,s,'down',10,10)
            rows[1],rows[2] = rows[2],rows[1]
            assert(ui.update(rows,s,'Enter',0,0) == 'a' and s.capture == 'a')
            rows.n = 1
            ui.update(rows,s,'resize',0,0)
            assert(s.focus == 'b' and not s.capture)
            local list = {n=0}
            ui.row(list,'toolbar','Save',0,0,40,20,40,80,false,'toolbar')
            ui.row(list,'field','Link',0,30,40,20,40,80,false,'fields')
            ui.row(list,'other','Amount',0,60,40,20,40,80,false,'fields')
            ui.update(list,s,'down',10,70)
            list.n = 2
            assert(ui.update(list,s,'Enter',0,0)=='field' and not s.capture)
            list.n = 1
            assert(not ui.update(list,s,'Enter',0,0))
            list.n = 3
            list[2],list[3] = list[3],list[2]
            assert(ui.update(list,s,'Enter',0,0)=='field')
            ui.update(list,s,'down',10,40)
            ui.update(list,s,'Tab',0,0)
            list[2],list[3] = list[3],list[2]
            assert(ui.update(list,s,'up',10,40)=='field' and s.focus=='field' and not s.capture)
            for _,point in {{10,40},{40,10},{10,20},{-1,0}} do
                ui.update(list,s,'down',10,10)
                ui.update(list,s,'Tab',0,0)
                assert(not ui.update(list,s,'up',point[1],point[2]) and not s.capture)
                assert(not ui.update(list,s,'up',10,10))
            end
            for _,x in {39,40} do
                ui.update(list,s,'down',10,10)
                ui.update(list,s,'Down',0,0)
                assert(s.group=='fields' and s.capture=='toolbar')
                list.n = 1 -- No keyboard candidate remains, but the press survived.
                local action = ui.update(list,s,'up',x,19)
                assert(not s.capture)
                if x==39 then assert(action=='toolbar' and s.focus==action and s.group=='toolbar')
                else assert(not action) end
                list.n = 3
            end
            ui.update(list,s,'down',10,10)
            list.n = 0
            assert(not ui.update(list,s,'up',10,10) and not s.capture)
        "#,
        )
        .call::<()>(widgets)
    })?;
    Ok(())
}

fn materials(name: &str) -> Result<std::path::PathBuf> {
    let dir = std::env::var_os("CARGO_TARGET_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join(format!("{name}-{}", std::process::id()));
    fs::create_dir(&dir)?;
    for (src, dest) in [
        ("materials.toml", "ax.toml"),
        ("materials.luau", "main.luau"),
        ("mesh.json", "mesh.json"),
        ("session.json", "session.json"),
    ] {
        fs::copy(Path::new("examples/pickup").join(src), dir.join(dest))?;
    }
    Ok(dir)
}

#[test]
fn instance_references() -> Result<()> {
    let dir = materials("materials")?;
    let path = dir.join("ax.toml");
    let before = fs::read_to_string(&path)?;
    let app = App::start(Some(&dir))?;
    app.click("point:west")?;
    app.click("mesh")?;
    app.click("choose:")?;
    app.check("not r.west.mesh and r.east.mesh == 'pickup'")?;
    app.click("mesh")?;
    app.click("choose:pickup")?;
    app.check("r.west.mesh == 'pickup' and r.east.mesh == 'pickup'")?;
    app.click("undo")?;
    app.click("undo")?;
    app.check("not d.dirty")?;
    app.click("node:blue")?;
    for bad in ["0.5", "16777216"] {
        app.enter("field:base", bad)?;
        app.check("not d.dirty and r.blue.properties.base == 255 and s.message ~= ''")?;
        app.dispatch("Escape", "", [0.; 2], SIZE)?;
    }
    app.click("node:west")?;
    app.click("field:material")?;
    assert!(app.point("choose:lane").is_err());
    app.dispatch("Escape", "", [0.; 2], SIZE)?;
    app.check("not d.dirty and s.focus == 'field:material'")?;
    app.click("field:material")?;
    app.click("choose:red")?;
    app.check("r.west.properties.material == 'red' and r.east.properties.material == 'blue'")?;
    app.vm.run(|lua| {
        lua.load(
            r#"
        local d = project.read('ax.toml')
        local bad = d.source:gsub('material = "red"','material = "missing"',1)
        local ok,err = project.edit('ax.toml',d.revision,bad)
        assert(not ok and err.record == 'west' and err.field == 'material')
        assert(project.read('ax.toml').revision == d.revision)
    "#,
        )
        .exec()
    })?;
    app.click("undo")?;
    app.check("not d.dirty and r.west.properties.material == 'blue'")?;
    app.click("redo")?;
    app.click("save")?;
    drop(app);
    assert_eq!(
        fs::read_to_string(&path)?,
        before.replacen("material = \"blue\"", "material = \"red\"", 1)
    );
    let reopened = App::start(Some(&dir))?;
    reopened.check("r.west.properties.material == 'red' and r.east.properties.material == 'blue' and r.red.properties.base == 16711680 and r.blue.properties.base == 255 and r.west.mesh == r.east.mesh")?;
    assert_eq!(
        fs::read(dir.join("mesh.json"))?,
        include_bytes!("../../../examples/pickup/mesh.json")
    );
    if std::env::var_os("AX_WORKSHOP_TRACE").is_some() {
        println!("Project {}", dir.display());
    } else {
        fs::remove_dir_all(dir)?;
    }
    Ok(())
}

#[test]
#[ignore = "requires an offscreen GPU adapter"]
fn placed_viewport() -> Result<()> {
    let instance = w::Instance::new(w::InstanceDescriptor::new_without_display_handle());
    let (tx, rx) = std::sync::mpsc::channel();
    let (adapter, device, queue) = surface::device(&instance, None, false, move || {
        let _ = tx.send(());
    })?;
    let budgets = Budgets::new(32 << 20);
    let usage = adapter
        .get_texture_format_features(w::TextureFormat::Rgba8Unorm)
        .allowed_usages;
    let dir = materials("viewport")?;
    let bind = async |m: ax_core::cartridge::MeshAsset<'_>| {
        place_model(
            &device,
            &queue,
            usage,
            &budgets,
            &m,
            ax_graphics::Skinning::BindPose,
            true,
        )
        .await
    };
    let loaded = |root: &Path| -> Result<_> {
        let mut job = Opening::start(root, SOURCES, 2 << 20, || {}).map_err(|e| e.detail)?;
        loop {
            if let Some(ready) = App::opened(&mut job, bind)? {
                return Ok(ready);
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    };
    let (app, assets) = loaded(&dir)?;
    let format = w::TextureFormat::Rgba8UnormSrgb;
    let blit = Blit::new(&device, format, true);
    let upload = surface::Staging::for_bitmap(&device, &queue, &budgets, [])?;
    let bitmap = upload.install_bitmap(format, [])?;
    let sample_view = |app: &App,
                       assets: &[Placement<'_>],
                       size @ [width, height]: [u32; 2],
                       model: Option<&rom::Model<'_>>|
     -> Result<[[u8; 4]; 2]> {
        let room = assets.len() == 2;
        if model.is_none() && !room && !app.state.get::<bool>("assets")? {
            app.click("node:lane")?;
        }
        app.dispatch("resize", "", [0.; 2], size)?;
        let quads = app.dispatch("paint", "", [0.; 2], size)?;
        if model.is_none() {
            assert_eq!(
                app.state.get::<Table>("draws")?.raw_len(),
                if app.state.get::<bool>("assets")? {
                    1
                } else if room {
                    8
                } else {
                    2
                }
            );
        }
        let output = ax_graphics::texture(
            &device,
            size,
            format,
            w::TextureUsages::RENDER_ATTACHMENT | w::TextureUsages::COPY_SRC,
        );
        let view = output.create_view(&Default::default());
        let mut encoder = device.create_command_encoder(&Default::default());
        let prior = budgets.usage(Pool::PlannedGraphics).live;
        let displayed = budgets.usage(Pool::Display).live;
        let _charge = app
            .viewport(
                &device,
                &mut encoder,
                &view,
                (&blit, assets, model),
                size,
                &budgets,
            )?
            .unwrap();
        let dense = model.is_some_and(|m| m.placement.parts[0].0.mesh.triangles(1) == 1600);
        if dense {
            let bytes = budgets.usage(Pool::PlannedGraphics).live - prior;
            // A denser pose uses the same native preview target.
            let pixels = if size == SIZE { 1136 * 614 } else { 704 * 446 };
            let buffers = size_of::<Draw>() + size_of::<Surface>() + size_of::<[f32; 16]>();
            assert_eq!(bytes, MeshPass::VIEW_BYTES + buffers);
            assert_eq!(budgets.usage(Pool::Display).live - displayed, pixels * 12);
        }
        let mut ui = Frame::new(quads.len());
        ui.view(size, Canvas::new([0, 0, width, height], None), &quads);
        assert!(
            bitmap.draw(
                &device,
                &mut encoder,
                &view,
                &surface::hud_upload(&device, &ui)?
            ) > 0
        );
        // Sample above each label, inside the upper half of each diamond.

        let [left, top, span, h]: [u32; 4] = app.state.get("view")?;
        assert_eq!(
            budgets.usage(Pool::Display).live - displayed,
            span as usize * h as usize * 12
        );
        let center = left + span / 2;
        let points = if model.is_none() && !room && app.state.get::<bool>("assets")? {
            [(center, top + h / 2), (center + h / 2, top + h / 2)]
        } else if app.state.get::<bool>("assets")? && app.state.get::<f32>("angle")? != 0.25 {
            // At zoom 1.3 the cube covers the corner but the globe cannot
            // reach it. Only the rotated cube reaches the second point.
            [
                (center + h / 5, top + h / 2 - h * 16 / 100),
                (center + h * 28 / 100, top + h / 2),
            ]
        } else if app.state.get::<bool>("assets")? {
            [center - h / 10, center + h / 10].map(|x| (x, top + h / 2))
        } else if model.is_some_and(|m| m.placement.groups.iter().any(|g| g.joint.is_some())) {
            // Flight: two diamonds at ±3/16, rest Y=0 and half-Rise Y=1/8.
            // Fit spans x ±1/4 and y [-1/8, 3/16], centered at y=1/32.
            [
                (center - h * 28 / 100, top + h * 54 / 100),
                (center + h * 28 / 100, top + h * 37 / 100),
            ]
        } else if model.is_some_and(|m| m.placement.parts.len() > 1) {
            // Winch's hanging crate and crane base are separate child meshes.
            [
                (center - h / 10, top + h * 46 / 100),
                (center + h / 15, top + h * 3 / 4),
            ]
        } else if assets.is_empty() && model.is_some() {
            // The center stays covered; the narrowed globe no longer reaches the shoulder.
            [
                (center, top + h / 2),
                (center + h / 6, top + h / 2 - h / 10),
            ]
        } else if room {
            // Top view: (-1,-.6) is .85 along local X, beyond .75 but inside 1.
            [
                (center - h / 12, top + h / 2 - h / 20),
                (center - h / 10, top + h / 2 - h / 30),
            ]
        } else if model.is_some_and(|m| !m.poses.is_empty()) {
            // Half-extents (.5, 2.75, .125): centers at .5 ± 2 cos(.22)/(2 × 1.15 × 2.798).
            let rows = if dense { [20, 80] } else { [80, 20] };
            rows.map(|percent| (center, top + h * percent / 100))
        } else {
            [center - h / 6, center + h / 6].map(|x| (x, top + h / 2 - h / 10))
        };
        read_pair(&device, &queue, &output, encoder, points)
    };
    let scratch = projects::Scratch::new()?;
    let detached = projects::Scratch::new()?;
    let mut inspector = App::start(None)?;
    let load = |m: &ax_core::cartridge::MeshAsset<'_>| {
        rom::Model::load(&device, &queue, usage, &budgets, m)
    };
    {
        let winch = scratch.0.join("winch");
        crate::examples::EXAMPLES
            .iter()
            .find(|e| e.name == "winch")
            .unwrap()
            .copy(&winch)?;
        let path = winch.join("winch.axrom");
        crate::devkit::Job::export(&winch, &path)?.publish()?;
        let model = inspector.preview(Some(&path), load)?.unwrap();
        inspector.click("model")?;
        let [cargo, base] = sample_view(&inspector, &[], SIZE, Some(&model))?;
        assert!(cargo[0] > cargo[2].saturating_add(60) && base[2] > base[0].saturating_add(50));
        drop(model);

        // Mark only the hanging cargo unlit. Its original linear color
        // (.99, .08, .055) must match Console after tone mapping and sRGB.
        let source = winch.join("crane/mesh.glb");
        let bytes = fs::read(&source)?;
        let mut glb = gltf::Glb::from_slice(&bytes)?;
        let mut doc: serde_json::Value = serde_json::from_slice(&glb.json)?;
        assert_eq!(doc["materials"][5]["name"], "Cargo");
        doc["extensionsUsed"] = serde_json::json!(["KHR_materials_unlit"]);
        doc["materials"][5]["extensions"] = serde_json::json!({"KHR_materials_unlit": {}});
        glb.json = serde_json::to_vec(&doc)?.into();
        fs::write(source, glb.to_vec()?)?;
        crate::devkit::Job::export(&winch, &path)?.publish()?;
        let model = inspector.preview(Some(&path), load)?.unwrap();
        inspector.click("model")?;
        let [unlit, crane] = sample_view(&inspector, &[], SIZE, Some(&model))?;
        assert_eq!(crane, base);
        for (channel, expected) in unlit.into_iter().zip([187, 77, 65, 255]) {
            assert!(channel.abs_diff(expected) <= 1, "{unlit:?}");
        }

        // Select a magenta unlit finish for Cargo alone through one named
        // material variant, leaving the crane base and all other parts intact.
        let magenta = doc["materials"].as_array().unwrap().len();
        doc["materials"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({
                "name":"Magenta", "extensions":{"KHR_materials_unlit":{}},
                "pbrMetallicRoughness":{"baseColorFactor":[1,0,1,1]}
            }));
        doc["extensionsUsed"] =
            serde_json::json!(["KHR_materials_unlit", "KHR_materials_variants"]);
        doc["extensions"] = serde_json::json!({"KHR_materials_variants":{
            "variants":[{"name":"Magenta"}]}});
        let freight = doc["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .position(|node| node["name"] == "Freight")
            .unwrap();
        let cargo_mesh = doc["nodes"][freight]["mesh"].as_u64().unwrap() as usize;
        assert_eq!(
            doc["meshes"][cargo_mesh]["primitives"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(doc["meshes"][cargo_mesh]["primitives"][0]["material"], 5);
        doc["meshes"][cargo_mesh]["primitives"][0]["extensions"] = serde_json::json!({"KHR_materials_variants":{"mappings":[
                {"material":magenta,"variants":[0]}]}});
        glb.json = serde_json::to_vec(&doc)?.into();
        fs::write(winch.join("crane/mesh.glb"), glb.to_vec()?)?;
        let manifest = winch.join("ax.toml");
        fs::write(
            &manifest,
            format!(
                "{}\n[material_variants]\ncrane = \"Magenta\"\n",
                fs::read_to_string(&manifest)?
            ),
        )?;
        crate::devkit::Job::export(&winch, &path)?.publish()?;
        let model = inspector.preview(Some(&path), load)?.unwrap();
        inspector.click("model")?;
        let [magenta, crane] = sample_view(&inspector, &[], SIZE, Some(&model))?;
        assert_eq!(crane, base);
        for (channel, expected) in magenta.into_iter().zip([188, 0, 188, 255]) {
            assert!(channel.abs_diff(expected) <= 1, "{magenta:?}");
        }
    }
    {
        // The same Flight mesh is both a weighted kite and two rigid wings.
        // A prop comes first. Only the weighted kite uses the offset bind.
        let flight = scratch.0.join("flight");
        crate::examples::EXAMPLES
            .iter()
            .find(|e| e.name == "flight")
            .unwrap()
            .copy(&flight)?;
        let kite = flight.join("kite/mesh.gltf");
        let mut doc: serde_json::Value = serde_json::from_slice(&fs::read(&kite)?)?;
        doc["animations"].as_array_mut().unwrap().truncate(1);
        doc["nodes"] = serde_json::json!([
            {"mesh":0, "translation":[-0.1875,0,0]},
            {"name":"pivot", "children":[0,3]},
            {"mesh":0, "skin":0},
            {"mesh":0, "translation":[0.1875,0,0]}
        ]);
        doc["scenes"][0]["nodes"] = serde_json::json!([2, 1]);
        fs::write(&kite, doc.to_string())?;
        let mut bin = fs::read(kite.with_extension("bin"))?;
        bin[180..184].copy_from_slice(&(-0.0625f32).to_le_bytes());
        fs::write(kite.with_extension("bin"), &bin)?;
        let cart = flight.join("flight.axrom");
        crate::devkit::Job::export(&flight, &cart)?.publish()?;
        let model = inspector
            .preview(Some(&cart), |asset| {
                let short = Budgets::new(staging_bytes(3) - 1);
                let error = placement(
                    &device,
                    &queue,
                    usage,
                    &short,
                    asset,
                    ax_graphics::Skinning::BindPose,
                )
                .err();
                assert_eq!(error.as_deref(), Some("mesh_staging"));
                assert_eq!(short.usage(Pool::Resident).peak, 0);
                load(asset)
            })?
            .unwrap();
        assert_eq!(model.placement.parts.len(), 2);
        assert_eq!(model.placement.count, 3);
        inspector.click("model")?;
        let rest = sample_view(&inspector, &[], SIZE, Some(&model))?;
        inspector.click("pose")?;
        let raised = sample_view(&inspector, &[], SIZE, Some(&model))?;
        assert!(rest[0][0] > rest[1][0].saturating_add(40), "{rest:?}");
        assert_eq!(rest, [raised[1], raised[0]]);
        bin[48] = 1;
        fs::write(kite.with_extension("bin"), bin)?;
        let error = crate::devkit::Job::export(&flight, &cart).err().unwrap();
        assert!(error.to_string().contains("joint index"), "{error}");
    }
    let mut samples = Vec::new();
    for path in room_roms(&detached.0)? {
        let model = inspector.preview(Some(&path), load)?.unwrap();
        inspector.click("model")?;
        let block = sample_view(&inspector, &[], SIZE, Some(&model))?;
        drop(model);
        inspector.click("nextMesh")?;
        let model = inspector.preview(None, load)?.unwrap();
        let globe = sample_view(&inspector, &[], SIZE, Some(&model))?;
        drop(model);
        inspector.click("previousMesh")?;
        let model = inspector.preview(None, load)?.unwrap();
        assert_eq!(sample_view(&inspector, &[], SIZE, Some(&model))?, block);
        drop(model);
        inspector.click("nextMesh")?;
        // The globe needs more staging space than the block. A failed preview
        // must leave the selector usable without showing the previous model.
        let pressure = budgets
            .reserve(Pool::Temporary, budgets.remaining(Pool::Temporary) - 240)
            .unwrap();
        assert!(inspector.preview(None, load)?.is_none());
        assert!(
            inspector
                .labels(SIZE)?
                .contains("Preview unavailable: mesh_staging")
        );
        assert!(inspector.point("model").is_err());
        drop(pressure);
        inspector.click("previousMesh")?;
        let model = inspector.preview(None, load)?.unwrap();
        inspector.click("model")?;
        assert_eq!(sample_view(&inspector, &[], SIZE, Some(&model))?, block);
        samples.push((block, globe));
    }
    println!("ROM block / globe {samples:?}");
    assert_eq!(samples[0].0, samples[1].0);
    let [center, shoulder] = samples[1].1;
    assert!(center[0] > 100 && shoulder[0] < 60 && samples[0].1[1][0] > 100);
    let root = scratch.0.join("room");
    crate::examples::EXAMPLES
        .iter()
        .find(|e| e.name == "room")
        .unwrap()
        .copy(&root)?;
    let open = || -> Result<_> {
        let (room, props) = loaded(&root)?;
        room.click("node:plinth")?;
        room.click("high")?;
        Ok((room, props))
    };
    let reload = || -> Result<_> {
        let (room, props) = open()?;
        sample_view(&room, &props, SIZE, None)
    };
    let (room, props) = open()?;
    let sample = |app: &App| sample_view(app, &props, SIZE, None);
    let identity = |state: &str| -> Result<()> {
        use sha2::{Digest, Sha256};
        let cart = ax_core::cartridge::export::build(&root)?;
        println!("Room {state} ROM {:x}", Sha256::digest(cart.bytes()));
        Ok(())
    };
    let original = sample(&room)?;
    identity("base")?;
    let before = ax_core::cartridge::export::build(&root)?;
    for size in [[560, 540], SIZE] {
        room.click_at("assets", size)?;
        let block = sample_view(&room, &props, size, None)?;
        room.click_at("nextMesh", size)?;
        let globe = sample_view(&room, &props, size, None)?;
        assert_eq!(
            ax_core::cartridge::export::build(&root)?.bytes(),
            before.bytes()
        );
        room.click_at("previousMesh", size)?;
        assert_eq!(sample_view(&room, &props, size, None)?, block);
        for _ in 0..3 {
            room.click_at("orbit", size)?;
        }
        let turned = sample_view(&room, &props, size, None)?;
        println!("Assets {size:?} block {block:?}, globe {globe:?}, orbit {turned:?}");
        assert!(block[0][2] > 100 && globe[0][2] < 60);
        assert!(block[1][2] < 60 && turned[1][2] > 100);
        room.click_at("sceneBack", size)?;
        room.check("s.selected=='plinth' and s.angle==0 and not d.dirty and not s.running")?;
        assert_eq!(sample(&room)?, original);
    }
    room.click("node:stand")?;
    room.enter("translation1", "-3.6")?;
    let shifted = sample(&room)?;
    assert_eq!(shifted, [original[0]; 2]);
    room.click("save")?;
    identity("transform")?;
    assert_eq!(reload()?, shifted);
    room.click("undo")?;
    room.click("node:plinth")?;
    assert_eq!(sample(&room)?, original);
    room.click("save")?;
    identity("undo")?;
    room.enter("scale1", "2")?;
    let wide = sample(&room)?;
    println!("Room top {original:?} -> {wide:?}");
    assert_ne!(original[0], wide[0]);
    assert_eq!(original[1], wide[1]);
    assert!(
        wide.iter()
            .all(|p| p[2] > p[1] && p[1] > p[0].saturating_add(30))
    );
    room.click("undo")?;
    assert_eq!(sample(&room)?, original);
    room.click("redo")?;
    room.click("save")?;
    drop(room);
    assert_eq!(reload()?, wide);
    identity("scale")?;
    drop(props);
    let globe = root.join("globe/mesh.json");
    let source = fs::read(&globe)?;
    for (scale, offset) in [(1., 1000.), (1e-12, 0.)] {
        let mut data: serde_json::Value = serde_json::from_slice(&source)?;
        for p in data["positions"].as_array_mut().unwrap() {
            for i in 0..3 {
                p[i] = (p[i].as_f64().unwrap() * scale + if i == 1 { offset } else { 0. }).into();
            }
        }
        fs::write(&globe, data.to_string())?;
        let (app, fitted) = open()?;
        app.click("assets")?;
        app.click("nextMesh")?;
        app.click("orbit")?;
        let colors = sample_view(&app, &fitted, SIZE, None)?;
        assert!(
            colors.iter().all(|p| p[2] > 100 && p[2] > p[0]),
            "{colors:?}"
        );
        app.click("previousMesh")?;
        assert!(sample_view(&app, &fitted, SIZE, None)?[0][2] > 100);
        app.click("sceneBack")?;
        assert_eq!(sample_view(&app, &fitted, SIZE, None)?, wide);
    }
    let render =
        |app: &App, size, model: Option<&rom::Model<'_>>| sample_view(app, &assets, size, model);
    let sizes = [SIZE, [720, 600]];
    let before = [render(&app, sizes[0], None)?, render(&app, sizes[1], None)?];
    app.click("point:west")?;
    app.click("field:material")?;
    app.click("choose:red")?;
    app.click("save")?;
    drop(app);
    let reopened = App::start(Some(&dir))?;
    for (size, old) in sizes.into_iter().zip(before) {
        let current = render(&reopened, size, None)?;
        println!("{size:?} west/east RGBA {old:?} -> {current:?}");
        assert!(old.iter().all(|p| p[2] > p[0].max(p[1]).saturating_add(40)));
        assert!(current[0][0] > current[0][2].saturating_add(40));
        assert_eq!(current[1], old[1]);
    }
    let edit = variant("viewport-dirty", START)?;
    let mut viewer = App::start(Some(&edit))?;
    viewer.enter("field:target", "25")?;
    let scratch = projects::Scratch::new()?;
    let path = scratch.0.join("model.axrom");
    let mut source: serde_json::Value =
        serde_json::from_str(include_str!("../../../examples/pickup/mesh.json"))?;
    let mut lifted = source.clone();
    lifted["skin"] = serde_json::json!({"clip":"lift", "influences":vec![[[0,1]];5],
        "joints":[{"translation":[0,0,0],"rotation":[0,0,0,1],"scale":[1,1,1],
        "inverse_bind":[1,0,0,0, 0,1,0,0, 0,0,1,0, 0,0,0,1],
        "channels":[{"path":"translation","interpolation":"LINEAR","times":[0,0.5],"values":[[0,0,0],[0,4,0]]}]}]});
    // Same displayed lift, with local XY units compensated by the root.
    let mut scaled = lifted.clone();
    scaled["positions"] = serde_json::json!([
        [0, 750, 0],
        [-500, 0, 0],
        [0, -750, 0],
        [500, 0, 0],
        [0, 0, 0.25]
    ]);
    scaled["skin"]["joints"][0]["scale"] = serde_json::json!([0.001, 0.001, 1]);
    let mut offset = lifted.clone();
    for p in offset["positions"].as_array_mut().unwrap() {
        p[0] = (p[0].as_f64().unwrap() + 512.).into();
    }
    offset["skin"]["joints"][0]["inverse_bind"][12] = (-512).into();
    let mut blended = lifted.clone();
    let mut child = lifted["skin"]["joints"][0].clone();
    child["parent"] = 0.into();
    child["channels"] = serde_json::json!([]);
    let mut unused = child.clone();
    unused["translation"][0] = 65536.into();
    child["inverse_bind"][12] = (-512).into();
    blended["skin"]["joints"][0]["inverse_bind"][12] = 512.into();
    blended["skin"]["joints"]
        .as_array_mut()
        .unwrap()
        .extend([child, unused]);
    blended["skin"]["influences"] = serde_json::json!(vec![[(0, 0.5), (1, 0.5)]; 5]);
    let mut overflow = blended.clone();
    overflow["skin"]["joints"][2]["translation"][0] = f32::MAX.into();
    let mut collapsed = lifted.clone();
    collapsed["skin"]["joints"][0]["scale"] = serde_json::json!([0, 0, 0]);
    collapsed["skin"]["joints"][0]["channels"][0]["values"][1][1] = 0.into();
    let mut dense = lifted.clone();
    dense["skin"]["joints"][0]["channels"][0]["values"][1][1] = (-4).into();
    dense["triangles"] =
        serde_json::json!([[0, 1, 4], [1, 2, 4], [2, 3, 4], [3, 0, 4]].repeat(400));
    source["positions"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!([4096, 0, 0]));
    source["normals"] = serde_json::json!(vec![[0, 0, 1]; 6]);
    // One 129-pixel row needs 768 aligned bytes. Sample the second row
    // of both layers after retrying with room for just one row at a time.
    source["surface"] = serde_json::json!({
        "uv":vec![[0.75,0.75];6], "tangents":vec![[1,0,0,1];6],
        "images":{"size":[129,2],"layers":[vec![[255,0,0,255];258],vec![[0,0,255,255];258]]}
    });
    {
        use std::time::Duration;
        // Force a yield after each aligned row. Only the first row of the
        // first layer has transparency. The prior preview must remain drawable.
        let mut split = source.clone();
        split["surface"]["images"]["layers"][0][128][3] = 254.into();
        fs::write(dir.join("mesh.json"), split.to_string())?;
        let old = render(&reopened, SIZE, None)?;
        let live =
            || [Pool::Temporary, Pool::Display, Pool::Resident].map(|p| budgets.usage(p).live);
        let prior = live();
        let row = || {
            budgets
                .reserve(Pool::Temporary, budgets.remaining(Pool::Temporary) - 1024)
                .unwrap()
        };
        for action in ["cancel", "close", "pressure"] {
            let window = row();
            let mut job = Opening::start(&dir, SOURCES, 2 << 20, || {}).map_err(|e| e.detail)?;
            let start = Instant::now();
            while !job.uploading() {
                assert!(App::opened(&mut job, bind)?.is_none());
                assert!(start.elapsed() < Duration::from_secs(10));
                std::thread::sleep(Duration::from_millis(1));
            }
            assert!(budgets.remaining(Pool::Temporary) >= 768);
            drop(window);
            assert_eq!(render(&reopened, SIZE, None)?, old);
            match action {
                "cancel" => job.cancel(),
                "pressure" => {
                    let _busy = budgets
                        .reserve(Pool::Temporary, budgets.remaining(Pool::Temporary))
                        .unwrap();
                    assert_eq!(
                        App::opened(&mut job, bind).err().unwrap().to_string(),
                        "mesh_staging"
                    );
                }
                _ => (),
            }
            drop(job);
            assert_eq!(live(), prior);
        }
        let _window = row();
        let (_, retry) = loaded(&dir)?;
        let part = &retry[0].parts[0].0;
        for (layer, blended) in [(1, true), (2, false)] {
            let surface = Surface {
                maps: [layer, 0, 0, 0],
                ..Default::default()
            };
            let order = part.order(
                surface,
                Mat4::IDENTITY,
                Vec3::ZERO,
                glam::Mat3::IDENTITY,
                &[],
            )?;
            assert_eq!(order.blended, blended);
        }
    }
    // ROM inspection uploads only the selected model. Its paint can live
    // in another declaration that has already left the viewport.
    {
        let room = scratch.0.join("painted");
        copy_room(&room)?;
        let mut painted = source.clone();
        painted["surface"]["images"]["layers"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!(vec![[128, 128, 255, 255]; 258]));
        for name in ["block", "globe"] {
            fs::write(room.join(name).join("mesh.json"), painted.to_string())?;
        }
        crate::devkit::Job::export(&room, &path)?.publish()?;
        let first = viewer.preview(Some(&path), load)?.unwrap();
        viewer.click("model")?;
        viewer.click("layer")?;
        let red = render(&viewer, SIZE, Some(&first))?;
        drop(first);
        viewer.click("nextMesh")?;
        let second = viewer
            .preview(None, |asset| {
                let images = asset.parts[0].images.unwrap();
                assert!(images.pixels.is_empty());
                assert_eq!(asset.images.extra_bytes(images, 0), 3 * 129 * 2 * 4);
                load(asset)
            })?
            .unwrap();
        viewer.click("layer")?;
        assert!(red.iter().all(|p| p[0] > p[2]));
        assert_eq!(render(&viewer, SIZE, Some(&second))?, red);
    }
    let mut reference = None;
    let mut packed = offset.clone();
    packed["packing"] = serde_json::json!({"float":true});
    for (case, data) in [
        ("layers", source.to_string()),
        (
            "rig",
            include_str!("../../../examples/pickup/pose.json").into(),
        ),
        ("lift", lifted.to_string()),
        ("dense", dense.to_string()),
        ("scaled", scaled.to_string()),
        ("offset", offset.to_string()),
        ("blend", blended.to_string()),
        ("pose_range", overflow.to_string()),
        ("mesh scale", collapsed.to_string()),
        ("packed", packed.to_string()),
    ] {
        fs::write(dir.join("mesh.json"), data)?;
        if case == "dense" {
            let (project, props) = loaded(&dir)?;
            let size = [1280, 900];
            project.click_at("assets", size)?;
            let pixels = sample_view(&project, &props, size, None)?;
            let [_, _, w, h]: [u32; 4] = project.state.get("view")?;
            let faces = props[0].parts[0].0.mesh.triangles(1);
            assert_eq!(faces, 1600);
            println!("Dense project bind preview {w}x{h} {pixels:?}");
            assert_ne!(pixels[0], pixels[1]);
        }
        crate::devkit::Job::export(&dir, &path)?.publish()?;
        let loaded = viewer.preview(Some(&path), |m| {
            if matches!(case, "offset" | "layers") {
                let minimum = if case == "layers" {
                    768
                } else {
                    m.parts[0].geometry().len()
                };
                let before = budgets.remaining(Pool::Temporary);
                let pressure = budgets
                    .reserve(Pool::Temporary, before - minimum + 1)
                    .unwrap();
                assert_eq!(
                    rom::Model::load(&device, &queue, usage, &budgets, m)
                        .err()
                        .unwrap()
                        .to_string(),
                    "mesh_staging"
                );
                drop(pressure);
                assert_eq!(budgets.remaining(Pool::Temporary), before);
                if case == "layers" {
                    let _tight = budgets.reserve(Pool::Temporary, before - 1024).unwrap();
                    return load(m);
                }
            }
            load(m)
        })?;
        if matches!(case, "pose_range" | "mesh scale") {
            assert!(loaded.is_none());
            assert_eq!(
                viewer.state.get::<String>("message")?,
                format!("Preview unavailable: {case}")
            );
            viewer.check("s.romLine(0) and d.dirty and r.training.properties.target==25")?;
            continue;
        }
        let m = loaded.unwrap();
        viewer.click("model")?;
        if case == "layers" {
            viewer.click("layer")?;
            let red = render(&viewer, SIZE, Some(&m))?;
            viewer.click("layer")?;
            let blue = render(&viewer, SIZE, Some(&m))?;
            println!("ROM layers {red:?} -> {blue:?}");
            assert!(red.iter().all(|p| p[0] > p[2]) && blue.iter().all(|p| p[2] > p[0]));
        } else {
            assert_ne!(m.poses[0], m.poses[1]);
            let sample = || sizes.map(|size| render(&viewer, size, Some(&m)));
            let rest = sample();
            viewer.click("pose")?;
            assert_eq!(viewer.state.get::<usize>("pose")?, 1);
            let shifted = sample();
            println!("{case} {sizes:?}: {rest:?} -> {shifted:?}");
            let mut pixels = Vec::new();
            for (rest, shifted) in rest.into_iter().zip(shifted) {
                let (rest, shifted) = (rest?, shifted?);
                if case != "rig" {
                    assert_eq!(
                        m.placement.parts[0].0.mesh.triangles(2),
                        if case == "dense" { 3200 } else { 8 }
                    );
                    assert!(rest[0][0] > rest[1][0].saturating_add(40));
                    assert!(shifted[1][0] > shifted[0][0].saturating_add(40));
                    pixels.push([rest, shifted]);
                }
            }
            if case == "lift" {
                reference = Some(pixels);
            } else if !matches!(case, "dense" | "rig") {
                assert_eq!(Some(&pixels), reference.as_ref());
            }
            if case == "offset" {
                viewer.click("orbit")?;
                assert_eq!(viewer.state.get::<f32>("orbit")?, 0.25);
                let raised = sample();
                viewer.click("pose")?;
                for (a, b) in raised.into_iter().zip(sample()) {
                    let (a, b) = (a?, b?);
                    assert!(a[1][0] > a[0][0].saturating_add(40));
                    assert!(b[0][0] > b[1][0].saturating_add(40));
                }
            }
            viewer.click("model")?;
            viewer.check(
                "s.romLine(0) and not s.showMesh and d.dirty and r.training.properties.target==25",
            )?;
        }
    }
    drop(viewer);
    drop(assets);
    fs::remove_dir_all(edit)?;
    assert_eq!(budgets.usage(Pool::Resident).live, 0);
    assert_eq!(budgets.usage(Pool::Temporary).live, 0);
    assert_eq!(budgets.usage(Pool::PlannedGraphics).live, 0);
    assert_eq!(budgets.usage(Pool::Display).live, 0);
    assert!(rx.try_recv().is_err());
    fs::remove_dir_all(dir)?;
    Ok(())
}
