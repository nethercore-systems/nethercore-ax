//! Pack the pickup variant through the same exporter, reader and Game as the Console.
use super::*;
use crate::{CartridgeSlot, Delivery, Game, Sample, ax_compile_worker, reserve_views};
use Pool::{PlannedGraphics, Resident, Temporary};
use ax_core::{cartridge::export, game::Context};
use sha2::{Digest, Sha256};
use std::fs;

fn source() -> Value {
    serde_json::from_str(include_str!("../../../examples/pickup/pose.json")).unwrap()
}

fn package(mesh: &Value, entry: &str) -> std::result::Result<export::Build, String> {
    let root = std::env::temp_dir().join(format!(
        "ax-pose-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    fs::create_dir(&root).unwrap();
    fs::copy("examples/pickup/ax.toml", root.join("ax.toml")).unwrap();
    fs::write(root.join("main.luau"), entry).unwrap();
    fs::write(root.join("mesh.json"), mesh.to_string()).unwrap();
    let result = export::build(&root);
    fs::remove_dir_all(root).unwrap();
    result
}

fn context() -> Context {
    ax_compile_worker();
    Context {
        version: 1,
        mode: "pickup-duel".into(),
        teams: vec![Some(1), Some(2)],
        seed: 2,
        params: [("spawn_distance".into(), 2)].into(),
    }
}

#[test]
fn admission_and_recovery() {
    let entry = include_str!("../../../examples/pickup/main.luau");
    for (path, value, error) in [
        ("/influences/0", json!([[2, 1]]), "index"),
        ("/influences/0", json!([[0, 0]]), "positive"),
        ("/influences/0", json!([[0, -1], [1, 2]]), "positive"),
        ("/influences/0", json!([[0, 0.6], [1, 0.5]]), "sum"),
        ("/influences/0", json!([[0, 0.5], [0, 0.5]]), "duplicate"),
        (
            "/influences/0",
            json!([[0, 1], [1, 1], [2, 1], [3, 1], [4, 1]]),
            "four",
        ),
        ("/influences", json!([]), "every vertex"),
        ("/joints/1/parent", json!(1), "parent"),
        ("/joints/1/parent", json!(null), "parent"),
        ("/joints/1/inverse_bind/0", json!(0), "inverse bind"),
        ("/joints/0/rotation/3", json!(0), "rotation"),
        ("/joints/0/channels/0/times", json!([1, 1]), "increasing"),
        ("/joints/0/channels/0/times", json!([-1, 1]), "nonnegative"),
        ("/joints/0/channels/0/path", json!("weights"), "morph"),
        (
            "/joints/0/channels/0/interpolation",
            json!("BEZIER"),
            "interpolation",
        ),
        ("/joints/1/channels/0/values", json!([[0, 0, 0]]), "cubic"),
        (
            "/joints/1/channels/1/path",
            json!("translation"),
            "duplicate",
        ),
        ("/clip", json!("../bad"), "ID"),
    ] {
        let mut mesh = source();
        *mesh["skin"].pointer_mut(path).unwrap() = value;
        let message = package(&mesh, entry).err().unwrap();
        assert!(message.contains(error), "{path}: {message}");
    }
    let good = package(&source(), entry).unwrap();
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    slot.read_rom(good.bytes(), None).unwrap();
    let live = || [Resident, PlannedGraphics, Temporary].map(|p| b.usage(p).live);
    let installed = [good.report().resident_bytes(), 432, 0];
    assert_eq!(live(), installed);
    let start = good.bytes().len() - good.report().meshes[0].stored;
    let stream = start + 37 + "pickup".len() + 4;
    let body = zstd::stream::decode_all(&good.bytes()[stream..good.bytes().len() - 32]).unwrap();
    let skin = 9 * 16 + 9 * 2;
    let binds = skin + 1 + "lift".len() + 4;
    let root = binds + 2 * 64;
    let keys = root + 45 + 2;
    for (at, word, cause) in [
        (9 * 16, 9, "mesh index"),
        (6, u32::MAX, "index"),
        (10, u32::MAX, "weight"),
        (10, 0, "weight"),
        (binds - 4, u32::MAX, "count"),
        (binds + 60, 0, "inverse bind"),
        (root, 0, "parent"),
        (keys, u32::MAX, "key count"),
        (keys + 4, f32::INFINITY.to_bits(), "times"),
        (keys + 12, f32::NAN.to_bits(), "finite"),
    ] {
        let mut raw = body.clone();
        raw[at..at + 4].copy_from_slice(&word.to_le_bytes());
        let mut bad = good.bytes()[..stream].to_vec();
        let mut encoder = zstd::bulk::Compressor::new(1).unwrap();
        encoder.include_checksum(true).unwrap();
        bad.extend(encoder.compress(&raw).unwrap());
        bad.extend(Sha256::digest(&bad[start..]));
        let message = slot.read_rom(&bad[..], None).unwrap_err().to_string();
        assert!(message.contains(cause), "{at}: {message}");
        assert_eq!(live(), installed);
    }
    for (pool, need) in [(Resident, installed[0]), (PlannedGraphics, 432)] {
        let hold = b.reserve(pool, (256 << 20) - 2 * need).unwrap();
        let one = b.reserve(pool, 1).unwrap();
        let before = live();
        assert!(
            slot.read_rom(good.bytes(), None)
                .unwrap_err()
                .to_string()
                .contains("budget")
        );
        assert_eq!(before, live());
        assert_eq!(
            slot.installed().unwrap().mesh().unwrap().skin.unwrap().clip,
            "lift"
        );
        drop(one);
        slot.read_rom(good.bytes(), None).unwrap();
        drop(hold);
    }
    assert_eq!(live(), installed);
    slot.unload();
    assert_eq!(live(), [0; 3]);
}

#[test]
fn weighted_pose_stays_within_projected_ordering_bounds() {
    let mut mesh = source();
    mesh["skin"]["influences"][8] = json!([[0, 0.25], [1, 0.75]]);
    let rom = package(&mesh, include_str!("../../../examples/pickup/main.luau")).unwrap();
    let budgets = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&budgets);
    slot.read_rom(rom.bytes(), None).unwrap();
    let asset = slot.installed().unwrap().mesh().unwrap();
    let bounds =
        surface::Footprint::new(&budgets, &asset, ax_graphics::Skinning::Animated, None).unwrap();
    let mut clip = Mat4::IDENTITY;
    clip.x_axis.w = 0.4;
    let mut pose = [[0.; 16]; 2];
    for time in [None, Some(0.75), Some(2.25)] {
        asset.skin.unwrap().sample(time, &mut pose).unwrap();
        let (visible, [lo, hi]) = bounds
            .project(
                clip,
                Vec3::ZERO,
                glam::Mat3::IDENTITY,
                &pose,
                Some([1920, 1080]),
            )
            .unwrap();
        let mut projected = asset
            .posed_triangles(&pose)
            .map(|face| face.map(|p| clip.project_point3(Vec3::from(p))));
        for face in asset.skinned_triangles() {
            let [a, b, c] = face.map(|(point, joints, weights)| {
                let mut p = Vec3::ZERO;
                for (j, w) in joints.into_iter().zip(weights) {
                    p +=
                        Mat4::from_cols_array(&pose[j as usize]).transform_point3(point.into()) * w;
                }
                clip.project_point3(p)
            });
            assert_eq!(projected.next(), Some([a, b, c]));
            for p in [a, b, c] {
                if p.abs().max_element() <= 1. && p.z >= 0. {
                    assert!(visible);
                }
                let p = p.truncate().clamp(Vec2::NEG_ONE, Vec2::ONE);
                assert!(lo.cmple(p).all() && hi.cmpge(p).all());
            }
        }
        assert!(projected.next().is_none());
    }
}

#[test]
fn authored_times_and_bind() {
    let entry = include_str!("../../../examples/pickup/main.luau");
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    let mut mesh = source();
    slot.read_rom(package(&mesh, entry).unwrap().bytes(), None)
        .unwrap();
    let asset = slot.installed().unwrap().mesh().unwrap();
    let skin = asset.skin.unwrap();
    let mut palette = [[0.; 16]; 2];
    // First vertex of the child marker, from the closed-form pickup-pose oracle.
    for (time, x, y) in [
        (None, 0.34, -0.19),
        (Some(0.), 0.39, -0.15),
        (Some(0.25), 0.39, -0.15),
        (Some(0.75), 0.3710615, 0.22971803),
        (Some(1.25), 0.46769553, 0.3355778),
        (Some(2.25), 0.133, 0.482),
        (Some(99.), 0.133, 0.482),
    ] {
        skin.sample(time, &mut palette).unwrap();
        let pose = Mat4::from_cols_array(&palette[1]);
        let authored = Vec3::new(0.34, -0.19, 0.);
        let p = pose.transform_point3(authored);
        assert!(p.distance(Vec3::new(x, y, 0.)) < 1e-6, "{time:?} {p}");
        // Only the vertex is quantized. Keep the animation oracle at full precision.
        let packed = pose.transform_point3(asset.positions().nth(3).unwrap().into());
        assert!(packed.distance(p) < 0.000012, "{time:?} {packed}");
    }
    assert!(skin.sample(Some(f32::NAN), &mut palette).is_err());
    assert!(skin.sample(None, &mut palette[..1]).is_err());
    // Recover after errors and seek back across the STEP key on a reused palette.
    skin.sample(Some(0.75), &mut palette).unwrap();
    let expected = palette;
    skin.sample(Some(1.75), &mut palette).unwrap();
    assert_ne!(palette, expected);
    skin.sample(Some(0.75), &mut palette).unwrap();
    assert_eq!(palette, expected);
    mesh["skin"]["joints"][1]["channels"] = json!([]);
    mesh["skin"]["joints"][0]["channels"] =
        json!([{"path":"translation","interpolation":"STEP","times":[0],"values":[[1,0,0]]}]);
    slot.read_rom(package(&mesh, entry).unwrap().bytes(), None)
        .unwrap();
    let held = slot.installed().unwrap().mesh().unwrap().skin.unwrap();
    for t in [-1., 0., 99.] {
        held.sample(Some(t), &mut palette).unwrap();
        assert_eq!(palette[0][12], 1.2);
    }
    // Component Hermite midpoint is (0,0,.5,.5), requiring normalization.
    mesh["skin"]["joints"][0]["channels"] = json!([{"path":"rotation","interpolation":"CUBICSPLINE","times":[0,2],
        "values":[[0,0,0,0],[0,0,0,1],[0,0,0,0],[0,0,0,0],[0,0,1,0],[0,0,0,0]]}]);
    slot.read_rom(package(&mesh, entry).unwrap().bytes(), None)
        .unwrap();
    let cubic = slot.installed().unwrap().mesh().unwrap().skin.unwrap();
    cubic.sample(Some(1.), &mut palette).unwrap();
    assert!(
        Mat4::from_cols_array(&palette[0])
            .transform_vector3(Vec3::X)
            .distance(Vec3::Y)
            < 1e-6
    );
    // Opposite cubic keys with zero tangents cancel exactly. No valid rotation.
    mesh["skin"]["joints"][0]["channels"][0]["values"][4] = json!([0, 0, 0, -1]);
    slot.read_rom(package(&mesh, entry).unwrap().bytes(), None)
        .unwrap();
    let singular = slot.installed().unwrap().mesh().unwrap().skin.unwrap();
    assert_eq!(
        singular.sample(Some(1.), &mut palette),
        Err("invalid sampled rotation")
    );
    singular.sample(Some(2.), &mut palette).unwrap();
}

#[test]
#[ignore = "release CPU pose measurement"]
fn sample_cost() {
    let entry = include_str!("../../../examples/pickup/main.luau");
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    slot.read_rom(package(&source(), entry).unwrap().bytes(), None)
        .unwrap();
    let skin = slot.installed().unwrap().mesh().unwrap().skin.unwrap();
    let mut palette = [[0.; 16]; 2];
    skin.sample(Some(0.), &mut palette).unwrap();
    const SAMPLES: usize = 10_000;
    let begin = Instant::now();
    for i in 0..SAMPLES {
        skin.sample(Some(i as f32 / 5000.), std::hint::black_box(&mut palette))
            .unwrap();
    }
    println!("{SAMPLES} two-joint samples: {:?}", begin.elapsed());
}

const ENTRY: &str = r#"
local n = 0
return {
    init = function() end,
    update = function()
        assert(ax.view() == nil)
        n += ax.input(1).held
        if n == 4 then ax.finish_match({scores={n, ax.random_u16()}}) end
    end,
    draw = function()
        ax.mesh(-0.5,0,0,65535)
        ax.mesh(0.5,0,0,16711680,"lift",n/4)
        n = 99
        ax.random_u16()
    end,
}
"#;

#[test]
fn packaged_cadence() {
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    let ctx = context();
    let mesh = source();
    for args in [
        "'other',0",
        "'lift'",
        "'lift',0/0",
        "'lift','1'",
        "'lift',1/0",
    ] {
        let bad = package(&mesh, &ENTRY.replace("\"lift\",n/4", args)).unwrap();
        slot.read_rom(bad.bytes(), None).unwrap();
        let mut g = Game::from_rom(slot.installed().unwrap(), &ctx, Delivery::Live).unwrap();
        assert!(g.draw(&[None]).is_err());
    }
    slot.read_rom(package(&mesh, ENTRY).unwrap().bytes(), None)
        .unwrap();
    let rom = slot.installed().unwrap();
    let skin = rom.mesh().unwrap().skin.unwrap();
    let mut baseline = None;
    for redraws in [[0, 0, 0, 0], [0, 1, 0, 1], [3, 2, 5, 4]] {
        let mut game = Game::from_rom(rom, &ctx, Delivery::Live).unwrap();
        let mut palette = [[0.; 16]; 2];
        for (i, count) in redraws.into_iter().enumerate() {
            let mut input = Sample::default();
            input.buttons.held = 1;
            let advance = ggrs::GgrsRequest::AdvanceFrame {
                inputs: vec![(input, ggrs::InputStatus::Confirmed); 2],
            };
            let mut step = Some((vec![advance], i as i32));
            game.dispatch(Duration::MAX, 1, |_| Ok(step.take().unwrap()), |_| {})
                .unwrap();
            for _ in 0..count {
                let view = game.draw(&[None]).unwrap();
                let time = (i + 1) as f32 / 4.;
                assert_eq!(view[0].meshes[1].motion, Motion::Clip(0, time));
                skin.sample(Some(time), &mut palette).unwrap();
            }
        }
        let result = game.confirmed_result().unwrap();
        assert_eq!(result.outcome.values[&1], 4);
        assert_eq!(game.last_confirmed(), Some(3));
        let mut common = [[0.; 16]; 2];
        skin.sample(Some(1.), &mut common).unwrap();
        if redraws[3] > 0 {
            assert_eq!(palette, common);
        }
        assert_eq!(baseline.get_or_insert_with(|| result.clone()), result);
        println!("draws={redraws:?} {result:?}");
    }
}

#[test]
#[ignore = "requires Vulkan or DX12"]
fn palette_pressure() {
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    slot.read_rom(package(&source(), ENTRY).unwrap().bytes(), None)
        .unwrap();
    let rom = slot.installed().unwrap();
    let mut g = Game::from_rom(rom, &context(), Delivery::Live).unwrap();
    let guard = reserve_views(&b, 1).unwrap();
    let gen_id = Generation::default();
    let mut frame = gen_id.record(-1, g.draw(&[None]).unwrap());
    let (_, mut art) = slot.take_media().unwrap();
    let mut scene = Scene::offscreen(&mut art, &b, gen_id).unwrap();
    let mut proof = Proof {
        check: false,
        dir: Path::new("."),
        artifacts: &mut vec![],
    };
    let live = || [Resident, PlannedGraphics, Temporary].map(|p| b.usage(p).live);
    let dynamic = MeshPass::VIEW_BYTES + 2 * (size_of::<Draw>() + 2 * 64);
    let costs = [
        (PlannedGraphics, 256 << 20, dynamic, "frame_memory"),
        // Two CPU command references and their coverage bounds live through encoding.
        (
            Temporary,
            32 << 20,
            2 * dynamic + 2 * size_of::<Command<'_>>(),
            "frame_staging",
        ),
    ];
    let pressure =
        costs.map(|(pool, max, need, _)| b.reserve(pool, max - b.usage(pool).live - need).unwrap());
    for (pool, _, need, reason) in costs {
        let one = b.reserve(pool, 1).unwrap();
        let before = live();
        let err = scene.frame(&frame, [64, 64], None, &mut proof).unwrap_err();
        assert_eq!(err.reason, reason);
        if pool == Temporary {
            assert_eq!(
                err.detail,
                Some(format!(
                    "Frame commands and uploads need {need} temporary bytes. {} available.",
                    need - 1
                ))
            );
        }
        assert_eq!(live(), before);
        println!("{pool:?} need={need} one short: {reason}");
        drop(one);
    }
    frame.views[0].meshes[1].motion = Motion::Clip(0, f32::NAN);
    assert_eq!(
        scene
            .frame(&frame, [64, 64], None, &mut proof)
            .unwrap_err()
            .reason,
        "pose_range"
    );
    assert_eq!(scene.submissions, 0);
    frame.views[0].meshes[1].motion = Motion::Clip(0, 0.75);
    scene.frame(&frame, [64, 64], None, &mut proof).unwrap();
    assert_eq!(scene.report["last_frame"]["palette_bytes"], 256);
    drop(pressure);
    assert_eq!(b.usage(Temporary).live, View::RECORDING_BYTES);
    assert_eq!(b.usage(PlannedGraphics).live, 432);

    // Even equal poses must occupy consecutive, independent GPU slices.
    let times = [None, None, Some(0.25), Some(0.25), Some(0.75)];
    let mut draw = frame.views[0].meshes[1];
    let skin = scene.assets[draw.asset].skin.unwrap();
    frame.views[0].meshes = times
        .map(|time| {
            draw.motion = time.map_or(Motion::Rest, |t| Motion::Clip(0, t));
            draw
        })
        .to_vec();
    let plan = scene
        .prepare_views(&frame.views, [64, 64], [64, 64], times.len() * 2 * 64)
        .unwrap();
    assert_eq!(plan.palettes.len(), times.len() * 2);
    for (i, time) in times.into_iter().enumerate() {
        let mut expected = [[0.; 16]; 2];
        skin.sample(time, &mut expected).unwrap();
        assert_eq!(plan.commands[i].palette_start as usize, i * 2);
        assert_eq!(plan.commands[i].pose(&plan.palettes, 2), expected);
    }
    drop((scene, frame, guard, g));
    drop(art);
    assert_eq!(live(), [0; 3]);
}
