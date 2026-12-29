use super::*;
use crate::launcher::Launcher;
use std::fs;

// Each square covers one physical pixel. Seats share a 501-wide HDR target,
// but only the second owns column 500. The last pixel of seat two at y=200
// must not contribute to the first seat on the next frame.
const DRAW: &str = r#"
local function noop() end
local function draw()
    local v=ax.view("split")
    ax.camera("orthographic",{0,0,0},{0,0,-1},v.height,.1,10)
    if v.width < 500 then
        if v.slot == 1 then ax.light("sky",{id="studio",intensity=1}) end
        return
    end
    ax.light("ambient",{intensity=0})
    ax.light("directional",{toward={0,0,1},intensity=4})
    local function panel(x,y,w,h,z,paint)
        ax.mesh("panel",{w/2,0,0, 0,h/2,0, 0,0,1,
            x+(w-v.width)/2,(v.height-h)/2-y,z},paint)
    end
    panel(0,0,v.width,v.height,-3,{base=0,metallic=1,emission={1/16,1/8,.25}})
    local hot={base=0,metallic=1,emission={16,4,.25}}
    if v.slot==1 then
        panel(499,100,1,1,-2,hot)
        panel(100,300,1,1,-2,hot)
        panel(100,350,1,1,-2,{base=0,metallic=1,emission={4,1,.25}})
        panel(100,400,1,1,-2,hot)
        ax.text(1,"8",94,400,0xff00ffff)
        ax.sprite(1,1,1,1,1,101,400,1,1,0x07df2dff)
        panel(100,450,1,1,-2,{base=0xffffff,metallic=1,roughness=.5})
        -- Sweep the edge across one pixel without assuming sample positions.
        panel(200,500,4,17,-2,{base=0,metallic=1,emission={0,.125,.25}})
        panel(300,500,4,17,-2,{base=0,metallic=1,emission={0,.125,.25}})
        for i=0,16 do
            panel(200,500+i,1+i/16,1,-1,{base=0,metallic=1,emission={8,3,1}})
            panel(300,500+i,1+i/16,1,-1,{base=0,metallic=1,emission={8,3,1}})
        end
        -- A cyan pane forces a backdrop copy. The nearer translucent
        -- square then fills only the samples missed by the second edge.
        panel(330,480,40,40,-2.75,{base=0,metallic=1,emission={8,3,1}})
        ax.mesh("pane",{24,0,0, 0,16,0, 0,0,1, 350-v.width/2,v.height/2-500,-2.5})
        panel(300,500,4,17,-1.5,{base=0,metallic=1,opacity=.5,emission={16,5.875,1.75}})
    else
        panel(0,150,1,1,-2,hot)
        panel(500,200,1,1,-2,hot)
    end
end
return {init=noop, update=noop, draw=draw}
"#;

fn panels(root: &Path) {
    fs::write(
        root.join("ax.toml"),
        r#"
        contract=1
        entry="main.luau"
        actions=[["move","button"]]
        [modes]
        pair=[[2]]
        [meshes]
        panel="panel/mesh.json"
        pane="pane/mesh.gltf"
        [skies.studio]
        px="sky.png"
        nx="sky.png"
        py="sky.png"
        ny="sky.png"
        pz="sky.png"
        nz="sky.png"
    "#,
    )
    .unwrap();
    fs::create_dir(root.join("panel")).unwrap();
    fs::write(
        root.join("panel/mesh.json"),
        r#"{"positions":[[-1,-1,0],[1,-1,0],[1,1,0],[-1,1,0]],"triangles":[[0,1,2],[0,2,3]]}"#,
    )
    .unwrap();
    let pane = root.join("pane");
    fs::create_dir(&pane).unwrap();
    let mut doc: Value =
        serde_json::from_slice(&fs::read("examples/pickup/mesh.gltf").unwrap()).unwrap();
    let mut bin = fs::read("examples/pickup/mesh.bin").unwrap();
    doc["bufferViews"]
        .as_array_mut()
        .unwrap()
        .push(json!({"buffer":0,"byteOffset":bin.len(),"byteLength":60}));
    doc["accessors"]
        .as_array_mut()
        .unwrap()
        .push(json!({"bufferView":2,"componentType":5126,"count":5,"type":"VEC3"}));
    for _ in 0..5 {
        bin.extend([0_f32, 0., 1.].into_iter().flat_map(f32::to_le_bytes));
    }
    doc["buffers"][0]["byteLength"] = json!(bin.len());
    doc["meshes"][0]["primitives"][0]["attributes"]["NORMAL"] = json!(2);
    doc["meshes"][0]["primitives"][0]["material"] = json!(0);
    doc["extensionsUsed"] = json!(["KHR_materials_transmission"]);
    doc["materials"] = json!([{"doubleSided":true,
        "pbrMetallicRoughness":{"baseColorFactor":[0,1,1,1],"roughnessFactor":1,"metallicFactor":0},
        "extensions":{"KHR_materials_transmission":{"transmissionFactor":1}}
    }]);
    fs::write(pane.join("mesh.gltf"), doc.to_string()).unwrap();
    fs::write(pane.join("mesh.bin"), bin).unwrap();
    // The same uniform studio sky as the offline Room resize check.
    let mut image = oxiarc_png::Encoder::new(fs::File::create(root.join("sky.png")).unwrap(), 8, 8);
    image.set_color(oxiarc_png::ColorType::Rgb);
    let mut writer = image.write_header().unwrap();
    writer.write_image_data(&[180; 8 * 8 * 3]).unwrap();
    writer.finish().unwrap();
}

#[test]
#[ignore = "requires a Vulkan or DX12 adapter"]
fn launcher_bloom_is_view_local() {
    crate::ax_compile_worker();
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path();
    panels(root);
    fs::write(root.join("main.luau"), DRAW).unwrap();
    let path = root.join("test.axrom");
    ax_core::cartridge::export::build(root)
        .unwrap()
        .publish(&path)
        .unwrap();
    let budgets = Budgets::new(32 << 20);
    let mut menu = Launcher::new(&budgets).unwrap();
    menu.open_library(root);
    menu.select(path).unwrap();
    menu.click("graphics", None);
    let mut targets = vec![];
    for requested in [1, 2, 4] {
        let off = Target::Live(menu.local_player().live);
        assert_eq!(off.samples(), requested);
        menu.click("bloom", None);
        let on = Target::Live(menu.local_player().live);
        menu.click("bloom", None);
        targets.push((off, on, Target::Live(menu.local_player().live)));
        menu.click("msaa", None);
    }
    menu.click("return", None);
    let mut baseline = None;
    menu.play(|menu, mut game, _, _| {
        let size = [1001, 607];
        let generation = Generation::default();
        let frame = generation.draw(&mut game, &[Some(1), Some(2)], Screen::new(size), &budgets)?;
        let (_, mut art) = menu.media();
        let (off, on, again) = targets.remove(0);
        let mut scene = Scene::offscreen_target(&mut art, &budgets, generation, off)?;
        let mode = scene.sampling;
        let samples = mode.actual();
        assert!(samples == mode.requested || (samples == 1 && mode.fallback().is_some()));
        let dir = root.join(mode.requested.to_string());
        fs::create_dir(&dir).unwrap();
        assert_eq!(scene.report["mesh_pipelines"], scene.report["shadow_pipelines"].as_u64().unwrap() * (1 + u64::from(samples > 1)));
        let mut artifacts = vec![];
        // The player chooses a pipeline at window creation. Replay one
        // recording on the same device through those exact selections.
        for target in [None, Some(on), Some(again)] {
            if let Some(target) = target {
                scene.blit = target.blit(&scene.device, scene.format);
            }
            scene.frame(
                &frame,
                size,
                None,
                &mut Proof {
                    check: true,
                    dir: &dir,
                    artifacts: &mut artifacts,
                },
            )?;
        }
        let [off, on, again] = artifacts.as_slice() else {
            panic!()
        };
        assert_eq!(off["sha256"], again["sha256"]);
        let reference = &off["frame"];
        assert_eq!(reference["transmission"]["instances"], json!([1,0]));
        assert_eq!(reference["mesh_passes"], 3);
        let bytes = reference["charges"]["display"]["live"].as_u64().unwrap();
        let extra = (Targets::scene_bytes_per_pixel(false, samples) - 12) * 501 * 607;
        let initial = baseline.get_or_insert((bytes, reference["charges"]["planned_graphics"]["live"].clone(), off["sha256"].clone(), reference["hdr"]["sha256"].clone()));
        assert_eq!(bytes, initial.0 + extra as u64);
        assert_eq!(reference["charges"]["planned_graphics"]["live"], initial.1);
        eprintln!("{} {} requested {}x actual {samples}x {:?} setup_us {} display {bytes} gpu_ns off/on/off {:?}",
            scene.report["adapter"], scene.report["backend"], mode.requested, mode.fallback(),
            scene.report["setup_us"], artifacts.iter().map(|a| &a["frame"]["gpu_ns"]).collect::<Vec<_>>());
        assert!(reference["hdr"]["sha256"].is_string());
        for check in [&on["frame"], &again["frame"]] {
            assert_eq!(reference["hdr"]["sha256"], check["hdr"]["sha256"]);
            assert_eq!(
                reference["charges"]["display"]["live"],
                check["charges"]["display"]["live"]
            );
            for key in [
                "mesh_passes",
                "bind_groups",
                "indexed_draws",
                "frame_upload_bytes",
            ] {
                assert_eq!(reference[key], check[key]);
            }
        }
        for (asset, enabled) in [(off, false), (on, true)] {
            let bytes = fs::read(dir.join(asset["path"].as_str().unwrap())).unwrap();
            let check = |x: usize, y: usize, rgb: [u8; 3]| {
                let i = (1001 * y + x) * 4;
                let got = [bytes[i + 2], bytes[i + 1], bytes[i]];
                assert!(
                    got.iter().zip(rgb).all(|(a, b)| a.abs_diff(b) <= 1),
                    "{enabled} {x},{y}: {got:?} vs {rgb:?}"
                );
            };
            let dark = [69, 94, 124];
            if !enabled {
                // Resolve linear radiance before tone mapping. Resolving the
                // already encoded endpoints would give red 121 at half coverage.
                let colors = [[0,94,124],[213,180,150],[231,205,167],[238,217,179],[242,225,188]];
                let mut covered = 0;
                let mut partial = false;
                for y in 500..=516 {
                    let i = (y * 1001 + 201) * 4;
                    let red = bytes[i+2];
                    let at = (0..=4).step_by(4 / samples as usize)
                        .find(|&k| red.abs_diff(colors[k][0]) <= 1)
                        .unwrap_or_else(|| panic!("unexpected {samples}x red {red} at {y}"));
                    assert!(at >= covered);
                    partial |= (1..4).contains(&at);
                    covered = at;
                    check(201, y, colors[at]);
                    check(301, y, colors[4]);
                }
                check(201, 500, colors[0]);
                assert_eq!(covered, 4);
                assert_eq!(partial, samples > 1);
                let i = (500 * 1001 + 350) * 4;
                assert!(bytes[i+2] < 100 && bytes[i+1] > 190 && bytes[i] > 150, "{:?}", &bytes[i..i+4]);
            }
            for (x, y) in [(499, 100), (500, 150), (1000, 200), (100, 300)] {
                check(x, y, [248, 231, 124]);
            }
            for (x, y) in [(500, 100), (499, 150), (499, 200), (103, 300)] {
                check(x, y, dark);
            }
            // At one pixel the red halo adds (16-1)*4/256 to 1/16
            // before x/(1+x) and sRGB conversion. A white metal square
            // lit head-on reflects 4/(4*pi*.5^4) without emission.
            check(100, 350, [231, 188, 124]);
            check(100, 450, [236; 3]);
            for (x, y, lit) in [
                (101, 300, [132, 107, 124]),
                (101, 301, [109, 101, 124]),
                (102, 300, [92, 97, 124]),
                (101, 350, [88, 94, 124]),
                (101, 450, [94, 111, 134]),
            ] {
                check(x, y, if enabled { lit } else { dark });
            }
            // Opaque ink and sprite flank the bright pixel at (100, 400).
            let i = (400 * 1001 + 100) * 4;
            assert_eq!(&bytes[i - 4..i], &[255, 0, 255, 255]);
            // The sprite's linear UNORM tint encodes to sRGB on the BGRA target.
            assert_eq!(&bytes[i + 4..i + 8], &[117, 240, 46, 255]);
        }
        let mut proof = Proof { check: true, dir: &dir, artifacts: &mut artifacts };
        if samples > 1 {
            // Exercise the exact live pressure decision without exhausting a
            // device. Reuse this installation and the original recording.
            assert!(!scene.sampling.try_single(size, "device_error"));
            assert!(scene.sampling.try_single(size, "target_memory"));
            assert!(!scene.sampling.try_single(size, "target_memory"));
            scene.frame(&frame, size, None, &mut proof)?;
            let reduced = proof.artifacts.last().unwrap();
            assert_eq!(reduced["sha256"], initial.2);
            assert_eq!(reduced["frame"]["hdr"]["sha256"], initial.3);
            assert_eq!(scene.sampling.fallback(), Some("display memory"));
        }
        let resized = [981, 607];
        let sky = scene.generation.draw(&mut game, &[Some(1), Some(2)], Screen::new(resized), &budgets)?;
        scene.frame(&sky, resized, None, &mut proof)?;
        assert_eq!(scene.sampling.actual(), samples);
        let empty = proof.artifacts.last().unwrap();
        assert_eq!(empty["frame"]["indexed_draws"], 0);
        assert_eq!(empty["frame"]["sky_draws"], 1);
        let bytes = fs::read(dir.join(empty["path"].as_str().unwrap())).unwrap();
        // The second seat must resolve its own clear, even with no draws.
        for row in bytes.chunks_exact(981 * 4) {
            let (sky, clear) = row.split_at(490 * 4);
            assert!(sky.chunks_exact(4).all(|p| p[..3].iter().all(|v| v.abs_diff(152) <= 1)));
            assert!(clear.chunks_exact(4).all(|p| p == &bytes[490 * 4..491 * 4]));
            assert!(clear[0] < 100);
        }
        scene.frame(&frame, size, None, &mut proof)?;
        assert_eq!(proof.artifacts[0]["sha256"], proof.artifacts.last().unwrap()["sha256"]);
        Ok(!targets.is_empty())
    })
    .unwrap();
    assert_eq!(budgets.usage(Pool::Display).live, 0);
}

#[test]
#[ignore = "requires a Vulkan or DX12 adapter"]
fn screen_after_resolve_and_game_hud() {
    crate::ax_compile_worker();
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path();
    panels(root);
    let file = root.join("ax.toml");
    let manifest = fs::read_to_string(&file).unwrap();
    fs::write(file, manifest + "\n[shaders.lens]\nfile='lens.toml'\n").unwrap();
    fs::write(
        root.join("lens.toml"),
        r#"version=1
domain="screen"
source="""
fn screen(v: Screen) -> vec4f {
    if ax_param_swap() {
        return ax_input((v.position + vec2f(1,0)) / v.size).bgra;
    }
    return ax_input(v.uv) * vec4f(0.5,1,1,1);
}
"""
[parameters]
swap={default={bool=false}}
"#,
    )
    .unwrap();
    // Fit selects effects only. This fixture uses physical pixel HUD draws,
    // so the ordinary picture is otherwise identical at both settings.
    let script = DRAW.replace(
        "    ax.camera",
        r#"    if v.fit and v.slot==1 then
        local m=ax.shader("lens")
        local k=m.parameter("swap")
        local a=m.instance()
        a.set(k,true)
        a.screen("display")
        a.set(k,false)
        m.screen("hdr")
    end
    ax.camera"#,
    );
    fs::write(root.join("main.luau"), script).unwrap();
    let path = root.join("test.axrom");
    ax_core::cartridge::export::build(root)
        .unwrap()
        .publish(&path)
        .unwrap();
    let b = Budgets::new(32 << 20);
    let mut menu = Launcher::new(&b).unwrap();
    menu.open_library(root);
    menu.select(path).unwrap();
    menu.click("graphics", None);
    for choice in ["bloom", "msaa", "msaa"] {
        menu.click(choice, None);
    }
    let mut target = Some(Target::Live(menu.local_player().live));
    menu.click("return", None);
    menu.play(|menu, mut game, _, _| {
        let size = [1001, 607];
        let seats = [Some(1), Some(2)];
        let generation = Generation::default();
        let ordinary = generation.draw(&mut game, &seats, Screen::new(size), &b)?;
        let fitted = generation.draw(
            &mut game,
            &seats,
            Screen {
                size,
                scale: Scale::Fit,
            },
            &b,
        )?;
        let (_, mut art) = menu.media();
        let mut scene = Scene::offscreen_target(&mut art, &b, generation, target.take().unwrap())?;
        let mut artifacts = Vec::new();
        let mut proof = Proof {
            check: true,
            dir: root,
            artifacts: &mut artifacts,
        };
        assert_eq!(scene.report["screen_shaders"]["variants"], 2);
        assert_eq!(scene.sampling.requested, 4);
        scene.frame(&ordinary, size, None, &mut proof)?;
        let base = &proof.artifacts[0]["frame"];
        assert!(base.get("screen").is_none());
        // Leave exactly the ordinary planned bytes free. Both optional
        // uploads must decline without changing the image or allocating targets.
        let used = base["charges"]["planned_graphics"]["live"]
            .as_u64()
            .unwrap() as usize;
        let room = used - b.usage(Pool::PlannedGraphics).live;
        let pressure = b
            .reserve(
                Pool::PlannedGraphics,
                b.remaining(Pool::PlannedGraphics) - room,
            )
            .unwrap();
        scene.scale = Scale::Fit;
        scene.frame(&fitted, size, None, &mut proof)?;
        drop(pressure);
        let declined = &proof.artifacts[1]["frame"]["screen"];
        assert_eq!(declined["fallbacks"], 2);
        assert_eq!(declined["passes"], 0);
        assert_eq!(declined["scratch_bytes"], 0);
        assert_eq!(
            declined["first_refusal"]["reason"],
            "screen graphics memory"
        );
        assert_eq!(proof.artifacts[0]["sha256"], proof.artifacts[1]["sha256"]);
        scene.frame(&fitted, size, None, &mut proof)?;
        let active = &proof.artifacts[2];
        let m = &active["frame"];
        assert_eq!(m["screen"]["passes"], 2);
        assert_eq!(m["screen"]["scratch_bytes"], (501 * 8 + 1001 * 4) * 607);
        assert_eq!(m["transmission"]["instances"], json!([1, 0]));
        let pixels = fs::read(root.join(active["path"].as_str().unwrap())).unwrap();
        let pixel = |x: usize, y: usize| {
            let i = (y * 1001 + x) * 4;
            [pixels[i + 2], pixels[i + 1], pixels[i]]
        };
        let check = |x, y, want: [u8; 3]| {
            let got = pixel(x, y);
            assert!(
                got.iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 1),
                "{x},{y} {got:?} vs {want:?}"
            );
        };
        // At x=101, bloom adds (8-1)*4/256 to 1/32 AFTER the HDR hook.
        // The display shader reads that neighbor even when it is HUD ink.
        check(100, 300, [124, 107, 99]);
        check(100, 400, [117, 240, 46]);
        check(98, 400, [255, 0, 255]);
        check(499, 100, [124, 231, 242]);
        check(499, 150, [124, 94, 49]);
        check(500, 100, [69, 94, 124]);
        check(500, 150, [248, 231, 124]);
        let [r, g, blue] = pixel(349, 500);
        assert!(r > 150 && g > 190 && blue < 100);
        // Read the graded scene, including the sweep through partial coverage.
        let hdr = &m["hdr"];
        let pitch = hdr["stride"].as_u64().unwrap() as usize;
        let data = fs::read(root.join(hdr["path"].as_str().unwrap())).unwrap();
        let mut partial = false;
        for y in 500..=516 {
            let i = pitch * y + 201 * 8;
            let red = u16::from_le_bytes([data[i], data[i + 1]]);
            assert!(matches!(red, 0 | 0x3c00 | 0x4000 | 0x4200 | 0x4400)); // 0, 1, 2, 3, 4
            partial |= red != 0 && red != 0x4400;
        }
        assert_eq!(partial, scene.sampling.actual() > 1);
        // Exercise the reduced target used in interactive play, before the
        // host upscales. A requested offscreen capture never selects this path.
        scene.render(&fitted, size, 2, None, &mut proof, Duration::ZERO)?;
        let small = &proof.artifacts[3]["frame"];
        assert_eq!(small["render_size"], json!([501, 304]));
        assert_eq!(small["screen"]["scratch_bytes"], (251 * 8 + 501 * 4) * 304);
        assert_eq!(small["screen"]["fallbacks"], 0);
        assert_eq!(b.usage(Pool::Display).live, 0);
        eprintln!(
            "{} {}x full {}, reduced {}",
            scene.report["adapter"],
            scene.sampling.actual(),
            proof.artifacts[2]["frame"]["screen"],
            small["screen"]
        );
        Ok(false)
    })
    .unwrap();
    drop(menu);
    for pool in [
        Pool::Resident,
        Pool::PlannedGraphics,
        Pool::Temporary,
        Pool::Display,
    ] {
        assert_eq!(b.usage(pool).live, 0, "{pool:?}");
    }
}

#[test]
#[ignore = "requires a Vulkan or DX12 adapter"]
fn rejected_shadow_projection_does_not_charge_surface_work() {
    crate::ax_compile_worker();
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path();
    panels(root);
    let file = root.join("pane/mesh.gltf");
    let mut doc: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    doc.as_object_mut().unwrap().remove("extensionsUsed");
    doc["materials"] = json!([{"alphaMode":"MASK","doubleSided":true}]);
    fs::write(file, doc.to_string()).unwrap();
    fs::write(
        root.join("ax.toml"),
        r#"contract=1
entry="main.luau"
actions=[["move","button"]]
[modes]
pair=[[2]]
[models]
pane="pane/mesh.gltf"
[shaders.finish]
file="finish.toml""#,
    )
    .unwrap();
    fs::write(
        root.join("finish.toml"),
        r#"version=1
domain="surface"
source="fn surface(v:Surface)->Surface { return v; }""#,
    )
    .unwrap();
    fs::write(
        root.join("main.luau"),
        r#"
local function noop() end
local function draw()
    ax.view("shared")
    ax.camera("orthographic",{0,0,0},{0,0,-1},8,.1,10)
    for _,angle in ipairs({1e-19,1}) do
        ax.light("spot",{position={0,0,0},direction={0,0,-1},range=8,outer=angle,shadows=true})
    end
    ax.mesh("pane",{1,0,0,0,1,0,0,0,1,0,0,-3},nil,{materials={[1]={shader=ax.shader("finish")}}})
    ax.mesh("pane",{1,0,0,0,1,0,0,0,1,1e21,0,-3})
end
return {init=noop, update=noop, draw=draw}
"#,
    )
    .unwrap();
    let path = root.join("test.axrom");
    ax_core::cartridge::export::build(root)
        .unwrap()
        .publish(&path)
        .unwrap();
    let b = Budgets::new(32 << 20);
    let mut menu = Launcher::new(&b).unwrap();
    menu.open_library(root);
    menu.select(path).unwrap();
    menu.play(|menu, mut game, _, _| {
        let size = [160, 96];
        let generation = Generation::default();
        let mut frame = generation.draw(&mut game, &[Some(1), Some(2)], Screen::new(size), &b)?;
        let (_, mut art) = menu.media();
        let mut scene = Scene::offscreen(&mut art, &b, generation)?;
        let mut artifacts = Vec::new();
        let mut proof = Proof {
            check: true,
            dir: root,
            artifacts: &mut artifacts,
        };
        let far = frame.views[0].meshes.pop().unwrap();
        scene.frame(&frame, size, None, &mut proof)?;
        assert_eq!(proof.artifacts[0]["frame"]["surface"]["draws"], 3);
        // Only the distant caster overflows the narrow spot. Its rejection
        // must undo the near panel's work before assigning the next layer.
        frame.views[0].meshes.push(far);
        scene.frame(&frame, size, None, &mut proof)?;
        frame.views[0].shadows[0] = frame.views[0].shadows[1].take();
        scene.frame(&frame, size, None, &mut proof)?;
        let [_, bad, good] = &proof.artifacts[..] else {
            unreachable!()
        };
        assert_eq!(bad["frame"]["shadows"]["fallback"], "projection");
        assert_eq!(good["frame"]["shadows"]["passes"], 1);
        assert_eq!(good["frame"]["surface"]["draws"], 2);
        assert_eq!(good["frame"]["surface"]["fallbacks"], 0);
        assert_eq!(bad["frame"]["surface"], good["frame"]["surface"]);
        assert_eq!(bad["sha256"], good["sha256"]);
        Ok(false)
    })
    .unwrap();
}

// These are the same five imported material placements at every setting.
// Picking Fit here selects the optional finishes, not different geometry.
#[test]
#[ignore = "requires a Vulkan or DX12 adapter"]
fn surface_finishes_survive_pressure_and_sample_changes() {
    crate::ax_compile_worker();
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path();
    panels(root);
    let file = root.join("ax.toml");
    // Named and numbered finish controls use the imported model's slots.
    let mut manifest = fs::read_to_string(&file)
        .unwrap()
        .replace("pane=", "[models]\npane=");
    manifest.push_str("\n[atlases]\n17='sky.png'\n");
    for i in 1..=5 {
        manifest.push_str(&format!("\n[shaders.paint{i}]\nfile='paint{i}.toml'\n"));
        fs::write(
            root.join(format!("paint{i}.toml")),
            format!(
                r#"version=1
domain="surface"
source="""
fn surface(v:Surface)->Surface {{
    var s=v;
    s.emission=vec3f({i},0,0);
    return s;
}}
// Only the forward layout may bind this map.
fn light(v:Light)->vec3f {{
    return v.standard * ax_param_ramp(vec2f(0)).rgb;
}}
"""
[parameters]
ramp={{default={{texture2d=17}}}}
"#
            ),
        )
        .unwrap();
    }
    fs::write(file, manifest).unwrap();
    fs::write(
        root.join("main.luau"),
        r#"
local function noop() end
local function draw()
    local v=ax.view("shared")
    ax.camera("orthographic",{0,0,0},{0,0,-1},96,.1,10)
    ax.light("directional",{toward={0,0,1},intensity=1,shadows=true})
    for i,name in ipairs({"paint1","paint2","paint3","paint4","paint5"}) do
        local world={28,0,0, 0,32,0, 0,0,1, 32*(i-3),0,-2}
        local options=if v.fit then {materials={[1]={shader=ax.shader(name)}}} else nil
        ax.mesh("pane",world,nil,options)
    end
end
return {init=noop, update=noop, draw=draw}
"#,
    )
    .unwrap();
    let path = root.join("test.axrom");
    ax_core::cartridge::export::build(root)
        .unwrap()
        .publish(&path)
        .unwrap();
    let b = Budgets::new(32 << 20);
    let mut menu = Launcher::new(&b).unwrap();
    menu.open_library(root);
    menu.select(path).unwrap();
    menu.click("graphics", None);
    for _ in 0..2 {
        menu.click("msaa", None);
    }
    let mut target = Some(Target::Live(menu.local_player().live));
    menu.click("return", None);
    menu.play(|menu, mut game, _, _| {
        let size = [160, 96];
        let seats = [Some(1), Some(2)];
        let generation = Generation::default();
        let plain = generation.draw(&mut game, &seats, Screen::new(size), &b)?;
        let active = generation.draw(
            &mut game,
            &seats,
            Screen {
                size,
                scale: Scale::Fit,
            },
            &b,
        )?;
        let (_, mut art) = menu.media();
        let mut scene = Scene::offscreen_target(&mut art, &b, generation, target.take().unwrap())?;
        let mut artifacts = Vec::new();
        let mut proof = Proof {
            check: true,
            dir: root,
            artifacts: &mut artifacts,
        };
        scene.frame(&plain, size, None, &mut proof)?;
        let base = &proof.artifacts[0]["frame"];
        assert!(base.get("surface").is_none());
        let samples = scene.sampling.actual();
        let used = base["charges"]["planned_graphics"]["live"]
            .as_u64()
            .unwrap() as usize;
        let room = used - b.usage(Pool::PlannedGraphics).live;
        let pressure = b
            .reserve(
                Pool::PlannedGraphics,
                b.remaining(Pool::PlannedGraphics) - room,
            )
            .unwrap();
        scene.scale = Scale::Fit;
        scene.frame(&active, size, None, &mut proof)?;
        drop(pressure);
        let declined = &proof.artifacts[1]["frame"]["surface"];
        assert_eq!(declined["fallbacks"], 5, "{declined}");
        assert_eq!(
            declined["first_refusal"]["reason"],
            "surface graphics memory"
        );
        assert_eq!(declined["attempts"], 0);
        assert_eq!(proof.artifacts[0]["sha256"], proof.artifacts[1]["sha256"]);
        for frame in 0..4 {
            if frame == 2 && samples > 1 {
                assert!(scene.sampling.try_single(size, "target_memory"));
            }
            scene.frame(&active, size, None, &mut proof)?;
            let m = &proof.artifacts.last().unwrap()["frame"];
            let stats = &m["surface"];
            assert_eq!(stats["fallbacks"], 0, "{stats}");
            assert_eq!(stats["batches"], 5);
            assert_eq!(stats["light_pixels"], stats["samples"]);
            assert!(stats["samples"].as_u64().unwrap() > 0);
            assert_eq!(m["transmission"]["instances"], json!([5]));
            let expected = if frame >= 2 && samples > 1 { 15 } else { 10 };
            assert_eq!(stats["attempts"], expected, "{m}");
            assert_eq!(stats["variants"], expected);
            let hdr = &m["hdr"];
            let pitch = hdr["stride"].as_u64().unwrap() as usize;
            let bytes = fs::read(root.join(hdr["path"].as_str().unwrap())).unwrap();
            for (i, min) in [0x3c00, 0x4000, 0x4200, 0x4400, 0x4500]
                .into_iter()
                .enumerate()
            {
                let offset = 48 * pitch + (16 + 32 * i) * 8;
                let red = u16::from_le_bytes([bytes[offset], bytes[offset + 1]]);
                assert!((min..0x7c00).contains(&red), "{i} red={red:#x}");
            }
            eprintln!(
                "{} {}x encode {} ns {stats}",
                scene.report["adapter"],
                scene.sampling.actual(),
                m["mesh_encode_ns"]
            );
        }
        Ok(false)
    })
    .unwrap();
    drop(menu);
    for pool in [
        Pool::Resident,
        Pool::PlannedGraphics,
        Pool::Temporary,
        Pool::Display,
    ] {
        assert_eq!(b.usage(pool).live, 0, "{pool:?}");
    }
}
