//! Two square markers, one at a rigid end effector and one with four weights.
use super::*;
use ax_core::cartridge::budget::{Budgets, CartridgeSlot, Pool::*};
use ax_core::cartridge::export::document::{Limits, Project};
use glam::{DVec2, Mat4, Vec3};
use std::io::Write;

const GAME: &str = r#"local n = 0
return {
    init = function() end,
    update = function()
        assert(ax.view() == nil and n < 6)
        n += 1
        if n == 2 then ax.finish_match({scores={n,0}}) end
    end,
    draw = function()
        if n == 1 then
            ax.mesh(0,0,0,16777215)
        elseif ax.view().slot == 1 then
            local times = {0,0.5,0.749,0.75,2,3}
            ax.mesh(0,0,0,16777215,"clip-0",times[n])
        else
            local times = {0,0.25,1.5,1.5,2.5,3}
            ax.mesh(0,0,0,16777215,"clip-1",times[n])
        end
        n = 99
    end,
}
"#;

fn floats(values: &[f32]) -> Vec<u8> {
    values.iter().copied().flat_map(f32::to_le_bytes).collect()
}

fn fixture() -> (Value, Vec<u8>) {
    // Node order, skin palette and parent-first order are deliberately different.
    let mut doc = json!({
        "asset":{"version":"2.0"}, "scenes":[{"nodes":[0,2]}],
        "nodes":[
            {"mesh":0,"skin":0},
            {"name":"tip","translation":[0.25,0.125,0]},
            {"name":"base","translation":[-0.25,-0.125,0.125],"children":[4,3,5]},
            {"name":"counter","translation":[0,-0.25,0]},
            {"name":"pivot","translation":[0.375,0.125,0],"children":[1]},
            {"name":"spare"}
        ],
        "meshes":[{"primitives":[{"attributes":{"POSITION":0,"JOINTS_0":2,"WEIGHTS_0":3,
            "JOINTS_1":4,"WEIGHTS_1":5},"indices":1}]}],
        "skins":[{"joints":[1,2,3,4,5],"skeleton":2,"inverseBindMatrices":6}],
        "animations":[
            {"name":"Turn & snap","samplers":[
                {"input":7,"output":8,"interpolation":"LINEAR"},
                {"input":9,"output":10,"interpolation":"STEP"},
                {"input":7,"output":11}],
             "channels":[{"sampler":1,"target":{"node":1,"path":"translation"}},
                         {"sampler":0,"target":{"node":4,"path":"rotation"}},
                         {"sampler":2,"target":{"node":3,"path":"translation"}}]},
            {"name":"Slide","samplers":[{"input":12,"output":13,"interpolation":"CUBICSPLINE"},
                {"input":14,"output":15}],
             "channels":[{"sampler":0,"target":{"node":2,"path":"translation"}},
                         {"sampler":1,"target":{"node":4,"path":"scale"}}]}
        ]
    });
    let mut data = Vec::new();
    let mut views = vec![];
    let mut accessors = vec![];
    let mut add = |kind: &str, component: u32, count: usize, bytes: Vec<u8>| {
        accessors.push(
            json!({"bufferView":views.len(),"type":kind,"componentType":component,"count":count}),
        );
        views.push(json!({"buffer":0,"byteOffset":data.len(),"byteLength":bytes.len()}));
        data.extend(bytes);
    };
    let mut points = vec![];
    for (x, y) in [(0.625, 0.125), (-0.375, -0.5)] {
        for (u, v) in [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)] {
            points.extend([x + u / 16., y + v / 16., 0.125]);
        }
    }
    add("VEC3", 5126, 8, floats(&points));
    add("SCALAR", 5121, 12, vec![0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7]);
    add(
        "VEC4",
        5121,
        8,
        [[0, 0, 0, 0].repeat(4), [1, 3, 0, 2].repeat(4)].concat(),
    );
    add(
        "VEC4",
        5126,
        8,
        [
            floats(&[0., 1., 0., 0.]).repeat(4),
            floats(&[0.125, 0.25, 0.5, 0.125]).repeat(4),
        ]
        .concat(),
    );
    add("VEC4", 5121, 8, vec![0; 32]);
    add("VEC4", 5126, 8, vec![0; 128]);
    let mut binds = vec![];
    for (x, y) in [
        (0.375, 0.125),
        (-0.25, -0.125),
        (-0.25, -0.375),
        (0.125, 0.),
        (-0.25, -0.125),
    ] {
        binds.extend([
            1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., -x, -y, -0.125, 1.,
        ]);
    }
    add("MAT4", 5126, 5, floats(&binds));
    add("SCALAR", 5126, 2, floats(&[0., 2.]));
    let q = std::f32::consts::FRAC_1_SQRT_2;
    add("VEC4", 5126, 2, floats(&[0., 0., 0., 1., 0., 0., -q, -q]));
    add("SCALAR", 5126, 3, floats(&[0., 0.75, 2.]));
    add(
        "VEC3",
        5126,
        3,
        floats(&[0.25, 0.125, 0., 0.25, 0.375, 0., 0.25, 0.25, 0.]),
    );
    add("VEC3", 5126, 2, floats(&[0., -0.25, 0., -0.5, -0.25, 0.]));
    add("SCALAR", 5126, 3, floats(&[0., 0.5, 2.5]));
    let mut spline = vec![];
    for (incoming, outgoing) in [(0., 0.5), (-0.5, -0.5), (0.5, 0.)] {
        spline.extend([incoming, 0., 0., -0.25, -0.125, 0.125, outgoing, 0., 0.]);
    }
    add("VEC3", 5126, 9, floats(&spline));
    add("SCALAR", 5126, 2, floats(&[0., 2.5]));
    add("VEC3", 5126, 2, floats(&[1., 1., 1., 1.5, 1., 1.]));
    accessors[0]["min"] = json!([-0.4375, -0.5625, 0.125]);
    accessors[0]["max"] = json!([0.6875, 0.1875, 0.125]);
    for i in [7, 9, 12, 14] {
        accessors[i]["min"] = json!([0]);
        accessors[i]["max"] = if i < 12 { json!([2]) } else { json!([2.5]) };
    }
    doc["buffers"] = json!([{"byteLength":data.len()}]);
    doc["accessors"] = json!(accessors);
    doc["bufferViews"] = json!(views);
    (doc, data)
}

fn source(dir: &Path, name: &str, mut doc: Value, data: &[u8]) {
    if name == "mesh.glb" {
        fs::write(dir.join(name), glb::pack(&doc.to_string(), data)).unwrap();
    } else {
        doc["buffers"][0]["uri"] = json!("mesh.bin");
        fs::write(dir.join(name), doc.to_string()).unwrap();
        fs::write(dir.join("mesh.bin"), data).unwrap();
    }
}

fn project(c: &Case, name: &str) -> PathBuf {
    let dir = c.root.join("source");
    fs::create_dir(&dir).unwrap();
    fs::write(
        dir.join("ax.toml"),
        format!("mesh_source='{name}'\n{PROJECT}"),
    )
    .unwrap();
    fs::write(dir.join("main.luau"), GAME).unwrap();
    let (doc, data) = fixture();
    source(&dir, name, doc, &data);
    dir
}

fn export(dir: &Path, rom: &Path) -> String {
    let out = export_command().arg(dir).arg(rom).output().unwrap();
    assert!(out.status.success(), "{out:?}");
    String::from_utf8(out.stdout).unwrap()
}

// Independent closed forms. The two Hermite arcs have equal endpoints and
// opposite slopes, hence displacement = slope * interval * u * (1-u).
const TIMES: [[f32; 6]; 2] = [
    [0., 0.5, 0.749, 0.75, 2., 3.],
    [0., 0.25, 1.5, 1.5, 2.5, 3.],
];
const METRES: f64 = 0.000002;
const PIXELS: f64 = 1.;
const ROM: &str = "f5de603a0751ad1d8eea953034f17218be418db0445e8525ac1fa1561b3a0f48";

fn centers(clip: usize, time: f64) -> [DVec2; 2] {
    // Independent panel centers on the 16-bit position grid. The inner
    // edges are 1/9 and 1/6 of the X and Y spans from the outer edges.
    // Both Y midpoints round upwards, so the upper panel is one unit shorter.
    let half = |y| DVec2::new(1.125 * 7282., 0.75 * y) / (2. * 65535.);
    let tip = DVec2::new(0.6875, 0.1875) - half(10922.);
    let patch = DVec2::new(-0.4375, -0.5625) + half(10923.);
    if clip == 1 {
        let t = time.min(2.5);
        let dx = if t <= 0.5 {
            t * (0.5 - t)
        } else {
            -0.25 * (t - 0.5) * (2.5 - t)
        };
        return [
            tip + DVec2::X * (dx + t / 10.),
            patch + DVec2::X * (dx - 0.75 * t / 10.),
        ];
    }
    let t = time.min(2.);
    let rise = if t < 0.75 {
        0.
    } else if t < 2. {
        0.25
    } else {
        0.125
    };
    let (s, c) = (t * std::f64::consts::FRAC_PI_4).sin_cos();
    let turn = |p: DVec2| {
        DVec2::new(
            0.125 + c * (p.x - 0.125) - s * p.y,
            s * (p.x - 0.125) + c * p.y,
        )
    };
    let end = |p| turn(p + DVec2::Y * rise);
    [
        end(tip),
        (patch * 2. - DVec2::X * (t / 4.) + turn(patch) * 2. + end(patch) * 4.) / 8.,
    ]
}

fn measured(mesh: &ax_core::cartridge::StaticMesh<'_>, clip: usize, t: Option<f32>) -> [DVec2; 2] {
    let mut palette = [[0.; 16]; 5];
    mesh.skin
        .unwrap()
        .sample_clip(clip, t, &mut palette)
        .unwrap();
    let mut sums = [Vec3::ZERO; 2];
    for (i, row) in mesh.vertices().chunks_exact(44).enumerate() {
        let word = |j: usize| u32::from_le_bytes(row[4 * j..4 * j + 4].try_into().unwrap());
        let p = Vec3::from_array(std::array::from_fn(|j| f32::from_bits(word(j))));
        for k in 0..4 {
            let m = Mat4::from_cols_array(&palette[word(k + 3) as usize]);
            sums[i / 4] += m.transform_point3(p) * f32::from_bits(word(k + 7));
        }
    }
    sums.map(|p| {
        assert!((p.z / 4. - 0.125).abs() < METRES as f32);
        p.truncate().as_dvec2() / 4.
    })
}

#[test]
fn skinned_hierarchy_reads() {
    let mut c = Case::new("skin-reads");
    c.command = "draw";
    let dir = c.root.join("source");
    let cart = c.cwd.join("game.axrom");
    let (mut doc, data) = fixture();
    let mut manifest = PROJECT.replace("mesh = \"pickup\"", "") + "\n[meshes]\n";
    for id in ["hero", "rival"] {
        let folder = dir.join(id);
        fs::create_dir_all(&folder).unwrap();
        if id == "rival" {
            doc.as_object_mut().unwrap().remove("animations");
        }
        source(&folder, "mesh.glb", doc.clone(), &data);
        manifest.push_str(&format!("{id}='{id}/mesh.glb'\n"));
    }
    fs::write(dir.join("ax.toml"), manifest).unwrap();

    // Same skeleton, but only the hero has clips. Drive the rival with an
    // edited pose without reading its hierarchy or relying on a clip index.
    let code = r#"
local rig = ax.nodes("hero")
assert(rig.count == 5 and rig[rig.index.tip].parent == rig.index.pivot)
assert(rig[rig.index.pivot].parent == rig.index.base and rig[rig.index.tip].translation[1] == 0.25)
local function draw()
    local w = {1,0,0,0,1,0,0,0,1,3,0,0}
    local pose = ax.sample_pose("hero", "Turn & snap", 0.75)
    local a = ax.model("hero", w, {clips={["Turn & snap"]=0.75}})
    local b = ax.model("rival", w, {pose=pose})
    for i=1,12 do assert(a.tip[i] == b.tip[i]) end
    pose[rig.index.base].translation[3] += 1
    local moved = ax.model("rival", w, {pose=pose,visible=false})
    assert(moved.tip[12] == b.tip[12] + 1)
end
return {init=function() end, update=function() end, draw=draw}
"#;
    let run = |name: &str, source: &str| {
        fs::write(dir.join("main.luau"), source).unwrap();
        export(&dir, &cart);
        c.run(name, "1", "--neutral", 0)
    };
    let direct = run("direct", code);
    fs::remove_file(&cart).unwrap();
    let both = run(
        "alias",
        &code.replace(
            "local rig = ax.nodes(\"hero\")",
            "local get = ax.nodes\nlocal rig = get(\"rival\")",
        ),
    );
    // The hero has inline clips. The rest-only rival uses the model directory.
    // Both owners must still resolve after the geometry is released.
    let budgets = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&budgets);
    slot.read_rom(fs::File::open(&cart).unwrap(), None).unwrap();
    let (_, mut art) = slot.take_media().unwrap();
    let before = art.upload_bytes();
    let mut expected = [[0.; 16]; 5];
    art.playback_skins()
        .next()
        .unwrap()
        .unwrap()
        .sample_clip(0, Some(0.75), &mut expected)
        .unwrap();
    art.finish_upload();
    assert!(art.upload_bytes() < before);
    let mut playback = art.playback_skins();
    let mut actual = [[0.; 16]; 5];
    let hero = playback.next().unwrap().unwrap();
    assert_eq!(hero.clip_count(), 2);
    hero.sample_clip(0, Some(0.75), &mut actual).unwrap();
    assert_eq!(expected, actual);
    assert_eq!(playback.next().unwrap().unwrap().clip_count(), 0);
    assert!(playback.next().is_none());

    let a = &direct["limits"]["load"];
    let b = &both["limits"]["load"];
    assert_eq!(a["model_nodes"], 10);
    assert_eq!(a["setup_work"], b["setup_work"]);
    // Even five frozen joint rows cost more than half a KiB.
    assert!(
        a["luau_bytes"].as_u64().unwrap() + 512 < b["luau_bytes"].as_u64().unwrap(),
        "{a} vs {b}"
    );
}

#[test]
fn skinned_variable_clip_directory() {
    for name in ["mesh.gltf", "mesh.glb"] {
        let mut c = Case::new("variable-clips");
        let dir = project(&c, name);
        let cart = c.cwd.join("game.axrom");
        let (mut doc, data) = fixture();
        let turn = doc["animations"][0].clone();
        let slide = doc["animations"][1].clone();
        let budgets = Budgets::new(32 << 20);
        let mut slot = CartridgeSlot::new(&budgets);
        c.command = "draw";
        // A character can reach the game before an artist makes its first clip.
        doc.as_object_mut().unwrap().remove("animations");
        source(&dir, name, doc.clone(), &data);
        export(&dir, &cart);
        slot.read_rom(fs::File::open(&cart).unwrap(), None).unwrap();
        let skin = slot.installed().unwrap().mesh().unwrap().skin.unwrap();
        assert_eq!(skin.clip_count(), 0);
        assert!(skin.bindings().next().is_none());
        skin.sample(None, &mut [[0.; 16]; 5]).unwrap();
        assert!(skin.sample(Some(0.), &mut [[0.; 16]; 5]).is_err());
        c.run("rest", "1", "--neutral", 0);

        assert!(c.inspect().get("animation_index_bytes").is_none());
        for count in [1, 2, 3, 256] {
            // Reuse a single sampler for the identical intervening holds.
            let mut animations = vec![
                json!({"name":"Hold", "samplers":[turn["samplers"][0]],
                "channels":[turn["channels"][1]]});
                count
            ];
            if count == 1 {
                // Keep all accessor references live in the single animation.
                let mut combined = turn.clone();
                for channel in slide["channels"].as_array().unwrap() {
                    let mut channel = channel.clone();
                    channel["sampler"] = json!(channel["sampler"].as_u64().unwrap() + 3);
                    combined["channels"].as_array_mut().unwrap().push(channel);
                }
                combined["samplers"]
                    .as_array_mut()
                    .unwrap()
                    .extend(slide["samplers"].as_array().unwrap().iter().cloned());
                animations[0] = combined;
            } else {
                animations[0] = turn.clone();
                animations[count - 1] = slide.clone();
            }
            doc["animations"] = json!(animations);
            source(&dir, name, doc.clone(), &data);
            fs::write(
                dir.join("main.luau"),
                GAME.replace(
                    "n = 99",
                    r#"local pivot = ax.nodes("pickup").index.pivot
        local rest = ax.sample_pose("pickup")
        local moving = ax.sample_pose("pickup", "clip-1", 0.5)
        assert(rest[pivot].scale[1] == 1 and math.abs(moving[pivot].scale[1] - 1.1) < 0.000001)
        n = 99"#,
                )
                .replace("clip-1", &format!("clip-{}", count - 1)),
            )
            .unwrap();
            export(&dir, &cart);
            slot.read_rom(&fs::read(&cart).unwrap()[..], None).unwrap();
            let mesh = slot.installed().unwrap().mesh().unwrap();
            let skin = mesh.skin.unwrap();
            assert_eq!(skin.clip_count(), count);
            let keys: Vec<_> = skin.bindings().collect();
            assert_eq!(keys.len(), count);
            if count == 256 {
                assert!(keys[1..255].iter().all(|id| id == &keys[1]));
            }
            assert!(
                skin.sample_clip(count, Some(0.5), &mut [[0.; 16]; 5])
                    .is_err()
            );
            if count > 1 {
                for (index, reference) in [(0, 0), (count - 1, 1)] {
                    for (a, e) in measured(&mesh, index, Some(0.5))
                        .into_iter()
                        .zip(centers(reference, 0.5))
                    {
                        assert!(a.distance(e) <= METRES);
                    }
                }
            }
            let run = c.run(&format!("clips-{count}"), "2", "--neutral", 0);
            // The combined clip has all five channels. Otherwise Slide is
            // always last with two, regardless of the intervening holds.
            let active = if count == 1 { 5 } else { 2 };
            assert_eq!(
                run["limits"]["draw_breakdown"][0]["model"],
                (1 + 6 * 5) + (1 + 7 * 5 + active)
            );
        }
        let good = hash(&cart);
        doc["animations"].as_array_mut().unwrap().push(turn);
        source(&dir, name, doc, &data);
        let rejected = export_command().arg(&dir).arg(&cart).output().unwrap();
        assert!(!rejected.status.success());
        assert!(String::from_utf8_lossy(&rejected.stderr).contains("byte clip index"));
        assert_eq!(hash(&cart), good);
        c.run("last-good", "2", "--neutral", 0);
    }
}

#[test]
fn skinned_gltf_moved() {
    let mut c = Case::new("skinned");
    let mut baseline = None;
    for name in ["mesh.gltf", "mesh.glb"] {
        let dir = project(&c, name);
        Project::open(
            &dir,
            Limits {
                input_bytes: 8192,
                history_bytes: 8192,
            },
        )
        .unwrap();
        let cart = dir.join("game.axrom");
        let report = export(&dir, &cart);
        let bytes = fs::read(&cart).unwrap();
        assert_eq!(export(&dir, &cart), report);
        assert_eq!(fs::read(&cart).unwrap(), bytes);
        let input = hash(dir.join(name));
        let bin = if name == "mesh.gltf" {
            hash(dir.join("mesh.bin"))
        } else {
            "embedded".into()
        };
        let digest = hash(&cart);
        assert_eq!(digest, ROM);
        if name == "mesh.gltf" {
            assert_eq!(
                input,
                "98a9abe5c0cd8ae5d14147ef2b79a01a8e212996b0ef20aa8f20e37f9e6a6ff7"
            );
            assert_eq!(
                bin,
                "de57d1f1b1899fe5ea1538b929c4bf32e13343152e6100e8731ea3f5dcfbe106"
            );
        } else {
            assert_eq!(
                input,
                "53d9946b74c28cbd6ffeaad42d90be5725afb96dd642479ebd8e9e94512cb89a"
            );
        }
        writeln!(
            std::io::stdout().lock(),
            "{} {name} sha256={input} bin={bin} builds=2 rom={digest}\n{report}",
            std::env::consts::OS
        )
        .unwrap();
        assert_eq!(baseline.get_or_insert_with(|| bytes.clone()), &bytes);
        fs::rename(cart, c.cwd.join("game.axrom")).unwrap();
        fs::remove_dir_all(dir).unwrap();
        let view = c.inspect();
        assert_eq!(view["mesh"]["compression"], "zstd");
        assert_eq!(view["mesh"]["clips"]["ids"], json!(["clip-0", "clip-1"]));
        assert_eq!(
            view["mesh"]["clips"]["named"],
            json!([["Turn & snap", 2.0], ["Slide", 2.5]])
        );
        c.command = "run";
        let off = c.run(&format!("off-{name}"), "6", "--neutral", 0);
        c.command = "draw";
        let on = c.run(&format!("on-{name}"), "6", "--neutral", 0);
        assert_eq!(on["result"], score(2, 0));
        assert_eq!(off["result"], on["result"]);
        assert_eq!(
            off["identity"]["inputs_sha256"],
            on["identity"]["inputs_sha256"]
        );
        let b = Budgets::new(32 << 20);
        let mut slot = CartridgeSlot::new(&b);
        let start = Instant::now();
        slot.read_rom(&bytes[..], None).unwrap();
        let elapsed = start.elapsed();
        let mesh = slot.installed().unwrap().mesh().unwrap();
        let skin = mesh.skin.unwrap();
        assert!(skin.clip_ids().eq(["clip-0", "clip-1"]));
        assert!(
            skin.named()
                .unwrap()
                .eq([("Turn & snap", 2.), ("Slide", 2.5)])
        );
        assert_eq!(skin.joint_count(), 5);
        assert_eq!(
            mesh.bounds,
            [[-0.4375, -0.5625, 0.125], [0.6875, 0.1875, 0.125]]
        );
        assert_eq!(
            mesh.indices().collect::<Vec<_>>(),
            [0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7]
        );
        assert_eq!(b.usage(PlannedGraphics).live, 8 * 44 + 12 * 4);
        // Header, geometry, two clocks, five named joints and five tracks.
        let labels = ["base", "pivot", "tip", "counter", "spare"];
        for (i, name) in labels.iter().enumerate() {
            assert_eq!(&view["mesh"]["joints"][i]["name"], name);
        }
        assert_eq!(view["mesh"]["joints"][2]["parent"], 2);
        let names = 4 + labels.iter().map(|n| 4 + n.len()).sum::<usize>();
        let decoded =
            43 + 400 + (6 + 11 + 6 + 5) + 4 + names + 5 * (64 + 46) + (46 + 54 + 38 + 126 + 38);
        let index = animation_index(5, 2, 5);
        assert_eq!(view["animation_index_bytes"], index);
        assert_eq!(b.usage(Resident).live, 35 + GAME.len() + decoded + index);
        assert!(report.contains(&format!("resident={decoded} planned_gpu=400")));
        assert_eq!(b.usage(Temporary).live, 0);
        let mut worst = 0f64;
        for (clip, times) in TIMES.iter().enumerate() {
            for time in [None, Some(0.)]
                .into_iter()
                .chain(times.iter().copied().map(Some))
            {
                let expected = centers(clip, time.unwrap_or_default().into());
                let actual = measured(&mesh, clip, time);
                for (a, e) in actual.into_iter().zip(expected) {
                    worst = worst.max(a.distance(e));
                    assert!(a.distance(e) <= METRES, "{clip} {time:?}: {a} != {e}");
                }
            }
        }
        println!(
            "{name} worst_m={worst} admission={elapsed:?} scratch_peak={}",
            b.usage(Temporary).peak
        );
        slot.unload();
        for pool in [Resident, Temporary, PlannedGraphics] {
            assert_eq!(b.usage(pool).live, 0);
        }
    }
}

fn offset(doc: &Value, view: usize) -> usize {
    doc["bufferViews"][view]["byteOffset"].as_u64().unwrap() as usize
}

#[test]
fn skinned_attachment_after_unload() {
    ax_compile_worker();
    // Inline and shared skins have different owners after the ROM unloads.
    attachment_after_unload(1);
    attachment_after_unload(2);
    attachment_after_unload(3);
}

fn attachment_after_unload(parts: usize) {
    use ax_core::game::{Context, Delivery, Game, Motion};
    let c = Case::new("skinned-attachment");
    let dir = project(&c, "mesh.glb");
    let (mut doc, data) = fixture();
    doc["nodes"][1]["children"] = json!([6]);
    doc["nodes"][5]["rotation"] = json!([0., -0.0, 0., 1.]);
    doc["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name":"grip","translation":[0.125,0,0]}));
    if parts == 2 {
        let piece = doc["meshes"][0].clone();
        doc["meshes"].as_array_mut().unwrap().push(piece);
        doc["nodes"]
            .as_array_mut()
            .unwrap()
            .push(json!({"mesh":1,"skin":0}));
        doc["scenes"][0]["nodes"] = json!([0, 2, 7]);
    } else if parts == 3 {
        // One rigid piece instanced at two different points on the skin.
        doc["meshes"].as_array_mut().unwrap().push(json!({
            "primitives":[{"attributes":{"POSITION":0},"indices":1}]
        }));
        doc["nodes"][6]["mesh"] = json!(1);
        doc["nodes"][6]["children"] = json!([7]);
        doc["nodes"].as_array_mut().unwrap().push(json!({
            "mesh":1,"name":"cap","translation":[0.,0.5,0.],"scale":[2.,1.,1.]
        }));
    }
    source(&dir, "mesh.glb", doc, &data);
    fs::write(
        dir.join("main.luau"),
        r#"
local rig = ax.nodes("pickup")
local tip = rig.index.tip
assert(rig.count == (if rig.index.cap then 7 else 6) and rig[tip].parent == rig.index.pivot)
assert(rig[rig.index.grip].parent == tip)
assert(1 / rig[rig.index.spare].rotation[2] < 0 and 1 / rig[tip].rotation[2] > 0)
local function draw()
    local world = {1,0,0,0,1,0,0,0,1,3,0,0}
    local localPose = ax.sample_pose("pickup", "Turn & snap", 0.75)
    local a = ax.model("pickup", world, {pose=localPose})
    assert(a.tip == a[tip] and a.tip[10] > 2)
    for j=1,3 do
        assert(math.abs(a.grip[9+j] - (a.tip[9+j] + .125*a.tip[j])) < .000001)
    end
    localPose[tip].translation[3] += 1
    local b = ax.model("pickup", world, {pose=localPose})
    assert(b.tip[12] == a.tip[12] + 1 and b.pivot[12] == a.pivot[12])
    -- Hidden copies keep the socket, without adding meshes or skin palettes.
    local clip = ax.model("pickup", world, {visible=false, clips={["Turn & snap"]=0.75}})
    local edited = ax.model("pickup", world, {visible=false, pose=localPose, glow=1})
    assert(edited.grip == edited[rig.index.grip])
    for i=1,12 do
        assert(a.grip[i] == clip.grip[i] and b.grip[i] == edited.grip[i])
    end
    localPose[tip].scale[1] = 2
    assert(localPose[rig.index.grip].scale[1] == 1 and rig[tip].scale[1] == 1)
end
return {init=function() end, update=function() end, draw=draw}
"#,
    )
    .unwrap();
    let cart = c.cwd.join("game.axrom");
    export(&dir, &cart);
    let ctx = Context {
        version: 1,
        mode: "pickup-duel".into(),
        teams: vec![Some(1), Some(2)],
        seed: 7,
        params: [("spawn_distance".into(), 2)].into(),
    };
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    if parts == 3 {
        // Exercise admission after the checksum, including a reference to
        // the wrist's inverse bind instead of the unbound attachment row.
        let good = fs::read(&cart).unwrap();
        let at = good.len() - c.inspect()["models"]["stored"].as_u64().unwrap() as usize;
        let raw = zstd::stream::decode_all(&good[at + 4..good.len() - 32]).unwrap();
        for (offset, value, reason) in [
            (28, 23u32, "placement table"),
            (32, 1, "placement order"),
            (40, 2, "placement order"),
            (44, 0, "vertex layout"),
            (52, 3, "attachment joint"),
            (52, u32::MAX, "attachment joint"),
        ] {
            let mut directory = raw.clone();
            directory[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
            let mut bytes = good[..at + 4].to_vec();
            bytes.extend(frame::encode(&directory, 1));
            bytes.extend(Sha256::digest(&bytes[at..]));
            let error = slot.read_rom(&bytes[..], None).unwrap_err();
            assert!(error.to_string().contains(reason), "{error}");
            assert_eq!(b.usage(Resident).live, 0);
        }
        // A highly compressible row can refer to the same prop many times.
        // Inspection must retain the directory, not a transform per reference.
        let copies = 1 << 18;
        let mut directory = raw[..48].to_vec();
        directory.extend(raw[40..48].repeat(copies));
        directory.extend(&raw[48..]);
        let len = directory.len() as u32;
        directory[..4].copy_from_slice(&(len - 4).to_le_bytes());
        directory[28..32].copy_from_slice(&(24 + 8 * copies as u32).to_le_bytes());
        let mut large = good[..at].to_vec();
        large.extend(len.to_le_bytes());
        large.extend(frame::encode(&directory, 1));
        large.extend(Sha256::digest(&large[at..]));
        slot.read_rom(large.as_slice(), None).unwrap();
        let asset = slot.installed().unwrap().assets().next().unwrap();
        assert!(asset.groups.is_empty());
        assert_eq!(asset.placements().len(), copies + 3);
        fs::write(&cart, large).unwrap();
        assert_eq!(
            c.inspect()["models"]["assets"]["pickup"]["placements"],
            copies + 3
        );
        fs::write(&cart, good).unwrap();
    }
    slot.read_rom(fs::File::open(cart).unwrap(), Some(&ctx))
        .unwrap();
    let rom = slot.installed().unwrap();
    let mesh = rom.mesh().unwrap();
    let without_geometry = rom.upload_bytes() - mesh.geometry().len();
    let skin = mesh.skin.unwrap();
    let joints = if parts == 3 { 7 } else { 6 };
    for (index, link) in skin.placements().enumerate() {
        assert_eq!(skin.placement(index), Some(link));
    }
    assert_eq!(skin.placement(skin.placements().len()), None);
    assert_eq!(skin.placement(usize::MAX), None);
    let mut reference = vec![[0.; 16]; joints];
    skin.sample_clip(0, Some(0.75), &mut reference).unwrap();
    let mut rest = vec![[0.; 16]; joints];
    skin.sample(None, &mut rest).unwrap();
    assert_ne!(rest, reference);
    let check_palette = |part: ax_core::cartridge::Skin<'_>| {
        let mut palette = vec![[0.; 16]; joints];
        part.sample(None, &mut palette).unwrap();
        assert_eq!(palette, rest);
        part.sample_clip(0, Some(0.75), &mut palette).unwrap();
        assert_eq!(palette, reference);
    };
    let resident = b.usage(Resident).live;
    let mut game = Game::from_rom(rom, &ctx, Delivery::Live).unwrap();
    assert_eq!(b.usage(Resident).live, resident);
    let mut view = game.draw(&[Some(1)]).unwrap().remove(0);
    assert_eq!(view.meshes.len(), parts * 2);
    assert_eq!(view.joints.len(), 2 * joints);
    let physical = parts.min(2);
    for (i, draw) in view.meshes.iter().enumerate() {
        assert_eq!(draw.asset, (i % parts).min(physical - 1));
        assert_eq!(
            draw.motion,
            Motion::Joints {
                start: (i / parts * joints) as _,
                count: joints as _
            }
        );
    }
    let before = view.joints.clone();
    skin.apply_binds(&mut view.joints[..joints]).unwrap();
    assert_eq!(view.joints[..joints], reference);
    // See the original posed geometry before upload. Playback then needs
    // just the animation in the same primitive order.
    assert_eq!(rom.meshes().count(), physical);
    for part in rom.meshes() {
        check_palette(part.skin.unwrap());
    }
    assert!(
        rom.meshes()
            .filter(|mesh| mesh.has_weights())
            .all(|mesh| mesh.posed_triangles(&reference).next().is_some())
    );
    if parts == 3 {
        let prop = rom.meshes().nth(1).unwrap();
        assert!(!prop.has_weights());
        assert_eq!(prop.skinned_triangles().count(), 0);
        assert_eq!(skin.placements().next(), Some((0, None)));
        assert_eq!(skin.placements().len(), 3);
        // The wrist's inverse bind must not cancel its translation on either
        // attachment. Use the unbound wrist from each independent pose.
        for pose in before.chunks_exact(joints) {
            let tip = Mat4::from_cols_array(&pose[2]);
            let grip = tip * Mat4::from_translation(Vec3::X * 0.125);
            let cap = grip
                * Mat4::from_translation(Vec3::Y * 0.5)
                * Mat4::from_scale(Vec3::new(2., 1., 1.));
            let mut palette = pose.to_vec();
            skin.apply_binds(&mut palette).unwrap();
            for ((part, row), world) in skin.placements().skip(1).zip([grip, cap]) {
                assert_eq!(part, 1);
                let transform = Mat4::from_cols_array(&palette[row.unwrap()]);
                for local in prop.triangles().flatten() {
                    let actual = transform.transform_point3(local.into());
                    let expected = world.transform_point3(local.into());
                    assert!(
                        expected.distance(actual) < METRES as f32,
                        "{expected:?} != {actual:?}"
                    );
                }
            }
        }
    }
    let (_, mut art) = slot.take_media().unwrap();
    art.finish_upload();
    assert_eq!(art.meshes().count(), 0);
    assert_eq!(art.playback_skins().count(), physical);
    assert!(art.upload_bytes() <= without_geometry);
    for skin in art.playback_skins() {
        check_palette(skin.unwrap());
    }
    drop(art);
    let retained = b.usage(Resident).live;
    assert!(retained > 0);
    assert_eq!(b.usage(PlannedGraphics).live, 0);
    assert_eq!(game.draw(&[Some(1)]).unwrap()[0].joints, before);
    let report = c.inspect();
    let index = animation_index(joints, 2, 5);
    assert_eq!(report["animation_index_bytes"], index);
    if parts == 1 {
        // Clip bindings must not pin the original vertex and index buffers.
        assert!(retained <= without_geometry + index);
    } else {
        let models = &report["models"];
        assert_eq!(
            (retained - index) as u64,
            models["decoded"].as_u64().unwrap() + models["prepared"].as_u64().unwrap()
        );
    }
    drop(game);
    assert_eq!(b.usage(Resident).live, 0);
}

#[test]
fn skinned_sample_rejects_spline_overflow_before_submission() {
    let mut c = Case::new("skin-overflow");
    let dir = project(&c, "mesh.glb");
    let (mut doc, mut data) = fixture();
    // A 16-second interval multiplies the outgoing x tangent by two at
    // its midpoint. Both authored translations and tangents are finite.
    let last = offset(&doc, 12) + 2 * 4;
    data[last..last + 4].copy_from_slice(&16.5f32.to_le_bytes());
    doc["accessors"][12]["max"] = json!([16.5]);
    let tangent = offset(&doc, 13) + 5 * 12;
    data[tangent..tangent + 4].copy_from_slice(&3e38f32.to_le_bytes());
    source(&dir, "mesh.glb", doc, &data);
    fs::write(
        dir.join("main.luau"),
        r#"local n = 0
return {init=function() end, update=function() n += 1 end, draw=function()
    ax.sample_pose("pickup", "Slide", 0.5)
    ax.sample_pose("pickup", "Slide", 16.5)
    if n == 2 then ax.sample_pose("pickup", "Slide", 8.5) end
end}"#,
    )
    .unwrap();
    export(&dir, &c.cwd.join("game.axrom"));
    c.command = "draw";
    c.run("endpoints", "1", "--neutral", 0);
    c.invoke("midpoint", "2", "--neutral", 4);
    let report: Value =
        serde_json::from_slice(&fs::read(c.cwd.join("midpoint/report.json")).unwrap()).unwrap();
    assert_eq!(report["phase"], "draw");
    assert_eq!(report["reason"], "guest_error");
    assert_eq!(report["last_confirmed"], 1);
}

#[test]
fn skinned_gltf_admission() {
    let mut c = Case::new("rig-admission");
    let dir = project(&c, "mesh.glb");
    let cart = c.cwd.join("game.axrom");
    export(&dir, &cart);
    let good = fs::read(&cart).unwrap();
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    slot.read_rom(&good[..], None).unwrap();
    let live = || [Resident, Temporary, PlannedGraphics].map(|p| b.usage(p).live);
    let charges = live();
    let at = good.len() - c.inspect()["mesh"]["stored"].as_u64().unwrap() as usize;
    assert_eq!(&good[at..at + 4], &[12, 0, 6, 16]);
    let stream = at + 43 + 4;
    let body = zstd::stream::decode_all(&good[stream..good.len() - 32]).unwrap();
    // Repair both checksums so the reader must inspect clips and joint names.
    let second = 8 * 16 + 12 * 2 + 2 + "Turn & snap".len() + 4;
    let names = second + 2 + "Slide".len() + 4 + 4;
    for (pos, byte, reason) in [
        (names, 1, "missing joint names"),
        (names + 8, 255, "UTF-8"),
        (second + 1, 255, "truncated"),
        (second + 2, 255, "clip name"),
        (second + 2 + "Slide".len(), 1, "duration"),
    ] {
        let mut bad = body.clone();
        bad[pos] = byte;
        let mut bytes = good[..stream].to_vec();
        bytes.extend(frame::encode(&bad, 1));
        bytes.extend(Sha256::digest(&bytes[at..]));
        let error = slot.read_rom(&bytes[..], None).unwrap_err();
        assert!(error.to_string().contains(reason), "{error}");
        assert_eq!(live(), charges);
        assert_eq!(
            slot.installed()
                .unwrap()
                .mesh()
                .unwrap()
                .skin
                .unwrap()
                .named()
                .unwrap()
                .nth(1)
                .unwrap(),
            ("Slide", 2.5)
        );
    }
    for p in [Resident, Temporary, PlannedGraphics] {
        let pressure = b.reserve(p, b.remaining(p)).unwrap();
        let error = slot.read_rom(&good[..], None).unwrap_err();
        assert!(error.to_string().contains("budget"), "{error}");
        drop(pressure);
        assert_eq!(live(), charges);
    }
    let (mut doc, data) = fixture();
    let before = c.inspect()["mesh"]["clips"]["bindings"].clone();
    assert_ne!(before[0], before[1]);
    doc["animations"][0]["name"] = json!("Slide");
    doc["animations"][0]["channels"]
        .as_array_mut()
        .unwrap()
        .reverse();
    source(&dir, "mesh.glb", doc.clone(), &data);
    export(&dir, &cart);
    slot.read_rom(&fs::read(&cart).unwrap()[..], None).unwrap();
    let mesh = slot.installed().unwrap().mesh().unwrap();
    assert_eq!(
        mesh.skin.unwrap().named().unwrap().collect::<Vec<_>>(),
        [("Slide", 2.), ("Slide", 2.5)]
    );
    assert_ne!(measured(&mesh, 0, Some(0.5)), measured(&mesh, 1, Some(0.5)));
    c.command = "draw";
    c.run("duplicate-label", "2", "--neutral", 0);
    assert_eq!(c.inspect()["mesh"]["clips"]["bindings"], before);
    doc["animations"].as_array_mut().unwrap().reverse();
    source(&dir, "mesh.glb", doc, &data);
    let bound = GAME
        .replace("clip-0", before[0].as_str().unwrap())
        .replace("clip-1", before[1].as_str().unwrap());
    fs::write(dir.join("main.luau"), &bound).unwrap();
    export(&dir, &cart);
    assert_eq!(
        c.inspect()["mesh"]["clips"]["bindings"],
        json!([before[1], before[0]])
    );
    c.run("reordered", "2", "--neutral", 0);
    fs::write(dir.join("main.luau"), GAME.replace("clip-1", "Slide")).unwrap();
    export(&dir, &cart);
    c.invoke("label-not-id", "2", "--neutral", 4);
}

#[test]
fn skinned_gltf_unused_layout() {
    let c = Case::empty("skin-layout");
    let cart = c.root.join("game.axrom");
    let limits = Limits {
        input_bytes: 8192,
        history_bytes: 8192,
    };
    for name in ["mesh.gltf", "mesh.glb"] {
        let dir = project(&c, name);
        let (mut doc, mut data) = fixture();
        doc["meshes"][0]["primitives"][0]["material"] = json!(0);
        for (attr, kind, row) in [
            ("NORMAL", "VEC3", &[0., 0., 1.][..]),
            ("TANGENT", "VEC4", &[1., 0., 0., 1.]),
            ("TEXCOORD_0", "VEC2", &[0., 0.]),
        ] {
            let id = doc["accessors"].as_array().unwrap().len();
            doc["meshes"][0]["primitives"][0]["attributes"][attr] = json!(id);
            doc["accessors"]
                .as_array_mut()
                .unwrap()
                .push(json!({"bufferView":id,"componentType":5126,"type":kind,"count":8}));
            let bytes = floats(row).repeat(8);
            doc["bufferViews"]
                .as_array_mut()
                .unwrap()
                .push(json!({"buffer":0,"byteOffset":data.len(),"byteLength":bytes.len()}));
            data.extend(bytes);
        }
        doc["materials"] = json!([{
            "pbrMetallicRoughness":{"baseColorTexture":{"index":0},"metallicRoughnessTexture":{"index":0}},
            "normalTexture":{"index":0}
        }]);
        doc["textures"] = json!([{"sampler":0,"source":0}]);
        doc["samplers"] = json!([{"minFilter":9728,"magFilter":9728}]);
        // One RGBA pixel, red 128 or 129. Only IDAT and its CRC differ.
        let pixel = |edited| {
            let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x06\0\0\0\x1f\x15\xc4\x89\0\0\0\rIDAT".to_vec();
            png.extend(if edited {
                b"x\x9cchl\xf8\xff\x1f\0\x06\x86\x03\0\xddBv/"
            } else {
                b"x\x9cchh\xf8\xff\x1f\0\x06\x82\x02\xff\xb3\xbeQ3"
            });
            png.extend(b"\0\0\0\0IEND\xaeB`\x82");
            png
        };
        let image = data.len();
        if name == "mesh.glb" {
            let id = doc["bufferViews"].as_array().unwrap().len();
            doc["images"] = json!([{"bufferView":id,"mimeType":"image/png"}]);
            doc["bufferViews"]
                .as_array_mut()
                .unwrap()
                .push(json!({"buffer":0,"byteOffset":image,"byteLength":pixel(false).len()}));
            data.extend(pixel(false));
            data.resize(data.len().next_multiple_of(4), 0);
        } else {
            doc["images"] = json!([{"uri":"image0.png"}]);
            fs::write(dir.join("image0.png"), pixel(false)).unwrap();
        }
        doc["buffers"][0]["byteLength"] = json!(data.len());
        source(&dir, name, doc.clone(), &data);
        Project::open(&dir, limits).unwrap();
        export(&dir, &cart);
        let good = fs::read(&cart).unwrap();
        if name == "mesh.glb" {
            data[image..image + pixel(true).len()].copy_from_slice(&pixel(true));
        } else {
            fs::write(dir.join("image0.png"), pixel(true)).unwrap();
        }
        source(&dir, name, doc.clone(), &data);
        let edited = c.root.join("edited.axrom");
        export(&dir, &edited);
        let expected = fs::read(edited).unwrap();
        assert_ne!(expected, good);
        // Type, component, count, view shift, accessor offset, stride, length, valid.
        for (kind, component, count, shift, offset, stride, len, valid) in [
            ("MAT3", 5121, 2, 0, 0, Some(11), 22, false),
            ("MAT3", 5121, 2, 0, 0, Some(12), 22, false),
            ("MAT3", 5121, 2, 0, 0, None, 22, false),
            ("MAT3", 5121, 1, 0, 0, Some(8), 11, false),
            ("MAT3", 5121, 1, 1, 0, None, 11, false),
            ("MAT3", 5123, 1, 0, 2, None, 24, false),
            ("SCALAR", 5126, 2, 0, 0, Some(5), 9, false),
            ("SCALAR", 5126, 1, 0, 1, None, 5, false),
            ("SCALAR", 5126, 1, 3, 1, None, 5, false),
            ("SCALAR", 5126, 1, 1, 0, None, 4, false),
            ("SCALAR", 5126, 1, 0, 0, Some(256), 4, false),
            ("SCALAR", 5121, 1, 0, 0, Some(1), 1, false),
            ("SCALAR", 5121, 1, 1, usize::MAX, None, 1, false),
            ("MAT2", 5121, 2, 0, 0, None, 13, false),
            ("MAT2", 5121, 2, 0, 0, None, 14, true),
            ("MAT3", 5121, 2, 0, 0, Some(12), 23, true),
            ("MAT3", 5121, 2, 0, 0, None, 23, true),
            ("MAT3", 5123, 2, 0, 0, None, 46, true),
            ("SCALAR", 5126, 2, 0, 4, Some(252), 260, true),
            ("SCALAR", 5126, 2, 0, 0, Some(4), 8, true),
        ] {
            let mut case = doc.clone();
            let mut bytes = data.clone();
            let views = case["bufferViews"].as_array_mut().unwrap();
            let id = views.len();
            let mut view = json!({"buffer":0,"byteOffset":data.len()+shift,"byteLength":len});
            if let Some(s) = stride {
                view["byteStride"] = json!(s);
            }
            views.push(view);
            case["accessors"].as_array_mut().unwrap().push(json!({
                "bufferView":id,"type":kind,"componentType":component,"count":count,"byteOffset":offset
            }));
            bytes.resize(data.len() + shift + len, 0);
            case["buffers"][0]["byteLength"] = json!(bytes.len());
            source(&dir, name, case, &bytes);
            let catalog = Project::open(&dir, limits);
            let out = export_command().arg(&dir).arg(&cart).output().unwrap();
            let actual = fs::read(&cart).unwrap();
            if valid {
                catalog.unwrap();
                assert!(out.status.success(), "{out:?}");
                assert_eq!(actual, expected);
            } else {
                let error = catalog.err().expect("catalog accepted invalid layout");
                assert!(error.detail.starts_with(name) && error.detail.contains("accessor"));
                assert_eq!(out.status.code(), Some(1));
                assert!(
                    String::from_utf8(out.stderr)
                        .unwrap()
                        .contains(&error.detail)
                );
                assert_eq!(actual, good);
            }
        }
        fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn skinned_gltf_refusal_and_recovery() {
    let mut c = Case::new("skinned-reject");
    let (doc, data) = fixture();
    for name in ["mesh.gltf", "mesh.glb"] {
        let dir = project(&c, name);
        let cart = dir.join("game.axrom");
        export(&dir, &cart);
        let reject = |reason: &str| {
            let out = export_command().arg(&dir).arg(&cart).output().unwrap();
            let error = String::from_utf8(out.stderr).unwrap();
            assert_eq!(out.status.code(), Some(1), "{reason}: {error}");
            assert!(
                error.contains("mesh.") && error.contains(reason),
                "{reason}: {error}"
            );
            assert_eq!(hash(&cart), ROM);
            println!("{}", error.trim());
        };
        if name == "mesh.gltf" {
            fs::remove_file(dir.join("mesh.bin")).unwrap();
            reject("mesh.bin:1: missing; restore file");
            fs::File::create(dir.join("mesh.bin"))
                .unwrap()
                .set_len(16_777_217)
                .unwrap();
            reject("oversized");
            let text = fs::read_to_string(dir.join(name)).unwrap();
            fs::write(dir.join(name), text.replace("mesh.bin", "../mesh.bin")).unwrap();
            reject("disallowed buffer URI");
        } else {
            let mut escape = doc.clone();
            escape["buffers"][0]["uri"] = json!("../mesh.bin");
            source(&dir, name, escape, &data);
            reject("remove buffer URI");
            let mut truncated = fs::read(dir.join(name)).unwrap();
            truncated.pop();
            fs::write(dir.join(name), truncated).unwrap();
            reject("GLB length");
        }
        // Untextured skin: neither declaration changes the sampled data.
        let mut unused = doc.clone();
        let mut extra = doc["accessors"][8].clone();
        extra["bufferView"] = json!(999);
        unused["accessors"].as_array_mut().unwrap().push(extra);
        let mut output = doc.clone();
        output["accessors"][8]["max"] = json!([1, 1, 1, 1]);
        for variant in [unused, output] {
            source(&dir, name, variant, &data);
            export(&dir, &cart);
            assert_eq!(hash(&cart), ROM);
        }
        let primitive = &doc["meshes"][0]["primitives"][0];
        let mut split = doc.clone();
        split["meshes"][0]["primitives"] = json!([primitive, primitive]);
        source(&dir, name, split.clone(), &data);
        let multi = dir.join("split.axrom");
        export(&dir, &multi);
        let budgets = Budgets::new(32 << 20);
        let mut slot = CartridgeSlot::new(&budgets);
        let multi = fs::File::open(multi).unwrap();
        let size = multi.metadata().unwrap().len() as usize;
        let package = ax_core::cartridge::budget::Packages::default()
            .read(multi, size)
            .unwrap()
            .unwrap();
        slot.read_rom(&package[..], None).unwrap();
        let rom = slot.installed().unwrap();
        let mut assets = rom.assets();
        let rig = assets.next().unwrap();
        assert!(assets.next().is_none());
        assert_eq!(rig.parts.len(), 2);
        // Workshop displays the bind pose from the same admitted ROM.
        let mut preview = ax_core::cartridge::Preview::read(&package, 32 << 20).unwrap();
        let model = preview.next_asset().unwrap();
        assert_eq!(model.id, rig.id);
        assert_eq!(model.parts.len(), rig.parts.len());
        for (i, part) in rig.parts.iter().enumerate() {
            assert_eq!(model.parts[i].skin_part, Some(i));
            assert_eq!(measured(&model.parts[i], 0, None), measured(part, 0, None));
            assert_eq!(part.skin_part, Some(i));
            for (a, e) in measured(part, 1, Some(0.5))
                .into_iter()
                .zip(centers(1, 0.5))
            {
                assert!(a.distance(e) <= METRES);
            }
        }
        assert!(preview.next_asset().is_none());
        split["meshes"][0]["primitives"][1]["attributes"]
            .as_object_mut()
            .unwrap()
            .remove("WEIGHTS_0");
        source(&dir, name, split, &data);
        reject("pair JOINTS_0 and WEIGHTS_0");
        for (pointer, value, reason) in [
            ("/nodes/0/skin", json!(1), "skin 0"),
            ("/skins/0/joints/0", json!(2), "duplicate joint"),
            ("/nodes/4/children", json!([2]), "cyclic"),
            ("/accessors/6/count", json!(4), "inverse bind"),
            ("/accessors/7/max", json!([3]), "animation time min/max"),
            (
                "/accessors/8/bufferView",
                json!(999),
                "invalid bufferView index",
            ),
            ("/accessors/8/count", json!(1), "TRS keys"),
            (
                "/bufferViews/13/byteLength",
                json!(100),
                "exceeds bufferView",
            ),
            ("/animations/1/name", json!(" "), "clip name"),
            (
                "/animations/0/channels/0/target/node",
                json!(0),
                "target a joint",
            ),
            (
                "/animations/0/channels/0/target/path",
                json!("weights"),
                "morph-weight",
            ),
            (
                "/animations/1/samplers/0/interpolation",
                json!("BEZIER"),
                "interpolation",
            ),
            (
                "/animations/1/channels/1/sampler",
                json!(9),
                "sampler index",
            ),
            (
                "/animations/1/channels/1/target/path",
                json!("translation"),
                "duplicate joint channel",
            ),
            (
                "/animations/1/channels/0/target",
                json!([2, "translation"]),
                "named objects",
            ),
        ] {
            let mut bad = doc.clone();
            *bad.pointer_mut(pointer).unwrap() = value;
            if reason == "duplicate joint channel" {
                bad["animations"][1]["channels"][1]["target"]["node"] = json!(2);
            }
            source(&dir, name, bad, &data);
            reject(reason);
        }
        // Normalize joint and animation values at import, keeping the
        // canonical ROM and the sign of the second rotation key.
        let mut rounded = doc.clone();
        rounded["nodes"][0]["rotation"] = json!([0., 0., 0., -1.0002]);
        rounded["nodes"][4]["rotation"] = json!([0., 0., 0., 0.99995]);
        let mut keys = data.clone();
        let at = offset(&doc, 8);
        keys[at + 12..at + 16].copy_from_slice(&1.00005f32.to_le_bytes());
        let q = -std::f32::consts::FRAC_1_SQRT_2 * 1.0002;
        keys[at + 24..at + 32].copy_from_slice(&floats(&[q, q]));
        source(&dir, name, rounded, &keys);
        export(&dir, &cart);
        assert_eq!(hash(&cart), ROM);
        let mut required = doc.clone();
        required["extensionsRequired"] = json!(["EXT_missing"]);
        source(&dir, name, required, &data);
        reject("EXT_missing");
        for (view, start, edit, reason) in [
            (2, 1, vec![255], "joint index"),
            (3, 4, floats(&[0.5]), "sum"),
            (3, 4, floats(&[-1.]), "positive weights"),
            (3, 4, floats(&[f32::NAN]), "weight"),
            (5, 64, floats(&[0.0625]), "more than four"),
            (6, 0, floats(&[0.]), "inverse bind"),
            (8, 12, floats(&[0.]), "unit XYZW"),
            (9, 4, floats(&[0.]), "increasing"),
            (13, 24, floats(&[f32::INFINITY]), "tangent"),
        ] {
            let mut bad = data.clone();
            let at = offset(&doc, view) + start;
            bad[at..at + edit.len()].copy_from_slice(&edit);
            if view == 5 {
                bad[offset(&doc, 4) + 16] = 4;
                let at = offset(&doc, 3) + 64;
                bad[at..at + 4].copy_from_slice(&0.0625f32.to_le_bytes());
            }
            source(&dir, name, doc.clone(), &bad);
            reject(reason);
        }
        fs::copy(&cart, c.cwd.join("game.axrom")).unwrap();
        c.command = "draw";
        assert_eq!(
            c.run(&format!("last-{name}"), "2", "--neutral", 0)["result"],
            score(2, 0)
        );
        let mut unused = data.clone();
        unused[offset(&doc, 2)] = 255;
        // Move one real fourth influence across the set boundary. The zero
        // lane in front of it must neither count nor affect the packed bytes.
        unused.swap(offset(&doc, 2) + 19, offset(&doc, 4) + 17);
        for i in 0..4 {
            unused.swap(offset(&doc, 3) + 76 + i, offset(&doc, 5) + 68 + i);
        }
        source(&dir, name, doc.clone(), &unused);
        export(&dir, &cart);
        assert_eq!(hash(&cart), ROM);
        fs::remove_dir_all(dir).unwrap();
    }
}

// Each view has a white rigid marker above the horizontal axis and a
// four-weight marker below it. Measure all covered pixel centres, no ROI fit.
fn landmarks(raw: &[u8], width: usize, height: usize) -> [DVec2; 4] {
    assert_eq!(raw.len(), width * height * 4);
    let mut sums = [(DVec2::ZERO, 0); 4];
    for (i, pixel) in raw.chunks_exact(4).enumerate() {
        assert_eq!(pixel[3], 255);
        if pixel[..3].iter().all(|&v| v > 150) {
            let (x, y) = (i % width, i / width);
            let side = usize::from(x >= width / 2);
            let point = DVec2::new((x % (width / 2)) as f64 + 0.5, y as f64 + 0.5);
            let (sum, count) = &mut sums[2 * side + usize::from(y >= height / 2)];
            *sum += point;
            *count += 1;
        } else {
            assert_eq!(pixel, &raw[..4]);
        }
    }
    sums.map(|(sum, count)| {
        assert!(count >= 100, "missing marker: {count} pixels");
        sum / f64::from(count)
    })
}

#[test]
#[ignore = "requires a Vulkan or DX12 adapter; set AX_RIG_OUT to a fresh directory to keep evidence"]
fn skinned_gltf_readback() {
    let mut c = Case::new("rig-gpu");
    let proof = std::env::var_os("AX_RIG_OUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| c.root.join("proof"));
    fs::create_dir(&proof).unwrap();
    let expected = [0, 1].map(|clip| TIMES[clip].map(|t| centers(clip, t.into())));
    for case in ["mesh.gltf", "mesh.glb", "wrong-clip", "no-bind", "weights"] {
        let valid = case.starts_with("mesh.");
        let dir = project(&c, if valid { case } else { "mesh.glb" });
        if case == "wrong-clip" {
            fs::write(dir.join("main.luau"), GAME.replace("clip-0", "clip-1")).unwrap();
        } else if !valid {
            let (mut doc, mut data) = fixture();
            if case == "no-bind" {
                doc["skins"][0]
                    .as_object_mut()
                    .unwrap()
                    .remove("inverseBindMatrices");
            } else {
                let start = offset(&doc, 3) + 64;
                data[start..start + 64]
                    .copy_from_slice(&floats(&[0.5, 0.25, 0.125, 0.125]).repeat(4));
            }
            source(&dir, "mesh.glb", doc, &data);
        }
        let first = dir.join("first.axrom");
        let second = dir.join("second.axrom");
        let report = export(&dir, &first);
        assert_eq!(export(&dir, &second), report);
        assert_eq!(hash(&first), hash(&second));
        assert_eq!(hash(&first) == ROM, valid);
        fs::write(dir.join("export.txt"), report).unwrap();
        fs::rename(second, c.cwd.join("game.axrom")).unwrap();
        fs::rename(dir, proof.join(case)).unwrap();
        for &count in if valid { &[2, 4, 6][..] } else { &[2][..] } {
            let label = format!("{case}-{count}");
            let ticks = count.to_string();
            c.command = "run";
            let off = c.run(&format!("off-{label}"), &ticks, "--neutral", 0);
            c.command = "check-texture";
            c.invoke(&label, &ticks, "--neutral", 0);
            let out = c.cwd.join(&label);
            let r: Value =
                serde_json::from_slice(&fs::read(out.join("report.json")).unwrap()).unwrap();
            assert_eq!(r["result"], score(2, 0));
            for key in ["result", "forward", "last_confirmed", "attempts"] {
                assert_eq!(r[key], off[key]);
            }
            for key in ["rom_sha256", "inputs_sha256", "player_sha256"] {
                assert_eq!(r["identity"][key], off["identity"][key]);
            }
            let g = &r["graphics"];
            assert_eq!(g["mesh_uploads"], 1);
            assert_eq!(g["mesh_bytes"], 400);
            for pool in ["resident", "temporary", "planned_graphics"] {
                assert_eq!(g["unloaded"][pool]["live"], 0);
            }
            let frames = r["artifacts"].as_array().unwrap();
            assert_eq!(frames.len(), 4);
            for (i, a) in frames.iter().enumerate() {
                let f = &a["frame"];
                let tick = count - 2 + i % 2;
                assert_eq!(f["tick"], tick);
                assert_eq!(f["indexed_draws"], 2);
                assert_eq!(f["palette_bytes"], 2 * 5 * 64);
                let [w, h] = [[640, 256], [768, 320]][i / 2];
                assert_eq!(f["size"], json!([w, h]));
                let path = out.join(a["path"].as_str().unwrap());
                assert_eq!(a["sha256"], hash(&path));
                let got = landmarks(&fs::read(path).unwrap(), w, h);
                let errors: [f64; 4] = std::array::from_fn(|j| {
                    let p = expected[j / 2][tick][j % 2];
                    let px = DVec2::new(
                        w as f64 / 4. + p.x * h as f64 / 2.,
                        (1. - p.y) * h as f64 / 2.,
                    );
                    got[j].distance(px)
                });
                println!(
                    "{label} {} {w} tick={tick} {} errors_px={errors:?} gpu_ns={}",
                    g["backend"], a["sha256"], f["gpu_ns"]
                );
                if valid {
                    assert!(errors.into_iter().all(|e| e <= PIXELS));
                } else if tick == 1 {
                    assert!(errors[usize::from(case == "weights")] > 5. * PIXELS);
                }
            }
        }
        fs::rename(
            c.cwd.join("game.axrom"),
            proof.join(format!("{case}.axrom")),
        )
        .unwrap();
    }
    fs::rename(&c.cwd, proof.join("play")).unwrap();
}
