//! pickup-rollback-v1: the result carries the gameplay trace even without draw().
use super::*;

fn fixture() -> TempDir {
    let receipts = prepare();
    let root = receipts.path();
    let project = root.join("source");
    fs::create_dir(&project).unwrap();
    for name in ["ax.toml", "mesh.json"] {
        fs::copy(Path::new("examples/pickup").join(name), project.join(name)).unwrap();
    }
    // Keep the ordinary movement, pickup and reset. Delay the result to encode
    // all four post-update rows, independent of draw and the Console's observer.
    let pickup = include_str!("../../examples/pickup/main.luau")
        .replace("ax.finish_match({scores = score})", "")
        .replace(
            "ax.mesh(-0.25, 0, 1, tint)",
            "ax.mesh(s.x[1] + 1, 0, 1, 16711680)",
        )
        .replace(
            "ax.mesh(0.25, 0, 0, 16711680)",
            r#"if s.x[1] == s.pickup or s.x[2] == s.pickup then
            local left = s.score[1] == 1
            ax.mesh(if left then -1 else 1, 0, 0, if left then 65535 else 16776960)
            ax.sprite(1,1,1,1,1, if left then 8 else 616, 8,16,16,4294967295)
        end"#,
        );
    let entry = format!("local function entry()\n{pickup}\nend\n")
        + r#"
local cart = entry()
local update, n, trace = cart.update, 0, {0,0}
cart.update = function()
    assert(ax.view() == nil)
    update()
    n += 1
    local s = cart.sample
    assert(s.pickup == 0)
    for i = 1,2 do
        assert(s.x[i] >= -2 and s.x[i] <= 2 and s.score[i] >= 0 and s.score[i] <= 1)
        trace[i] = 100 * trace[i] + 10 * (2 + s.x[i]) + s.score[i]
    end
    if n == 4 then ax.finish_match({scores=trace}) end
end
return cart
"#;
    fs::write(project.join("main.luau"), entry).unwrap();
    let play = root.join("play");
    fs::create_dir(&play).unwrap();
    ax_core::cartridge::export::build(&project)
        .unwrap()
        .publish(&play.join("pickup.axrom"))
        .unwrap();
    for name in ["duel.json", "actions.json", "wait", "move"] {
        fs::copy(root.join(name), play.join(name)).unwrap();
    }
    receipts
}

fn exercise(root: &Path, option: &str, late: bool, swap: bool) {
    let launch = |seat| {
        let name = format!(
            "seat-{seat}-{}-{late}-{swap}",
            option.trim_start_matches('-')
        );
        Console::with_options(
            root,
            &name,
            ["--bind", "0"],
            "duel.json",
            if seat == 1 { "wait" } else { "move" },
            (4, late.then_some(1)),
            &[option],
        )
    };
    let (mut a, mut b) = (launch(1), launch(2));
    let ports = [a.port(), b.port()];
    let key = ticket();
    a.provision(u8::from(swap), 1, ports[1], &key);
    b.provision(u8::from(!swap), 2, ports[0], &key);
    for (console, corrected) in [(&mut a, false), (&mut b, late)] {
        let r = console.finish(0);
        match option {
            "--no-draw" => peer_limits(&r, "disabled", u16::MAX),
            "--check-slow" => peer_limits(&r, "slow", 8),
            "--check-texture" => peer_limits(&r, "texture", 8),
            _ => unreachable!(),
        }
        assert_eq!(r["last_confirmed"], 3);
        assert_eq!(r["forward"], 4);
        for field in ["restores", "max_depth", "resimulated"] {
            assert_eq!(r[field], u8::from(corrected));
        }
        assert_eq!(r["peer"]["publications"], 1);
        assert_eq!(r["result"]["tick"], 3);
        // (-1,1), (-1,0), (-2,2), (-1,1); score 0:1 starting at tick 1.
        assert_eq!(
            r["result"]["outcome"]["values"],
            json!({"1":10_10_00_10,"2":30_21_41_31})
        );
        let frames = r["artifacts"].as_array().unwrap();
        if option == "--no-draw" {
            assert!(frames.is_empty() && r.get("graphics").is_none());
            assert_eq!(r["peer"]["trace_sha256"], Value::Null);
            assert_eq!(r["peer"]["confirmed"], json!([]));
            continue;
        }
        assert_eq!(r["graphics"]["mesh_uploads"], 1);
        assert_eq!(r["graphics"]["format"], "Bgra8UnormSrgb");
        let unloaded = &r["graphics"]["unloaded"];
        assert_eq!(unloaded["resident"]["live"], 0);
        assert_eq!(unloaded["planned_graphics"]["live"], 0);
        // The receipt must leave the rest of the pool for geometry at upload.
        // A single spectator scratch view plus this small mesh fits below two.
        assert!(
            r["graphics"]["upload_charges"]["temporary"]["live"]
                .as_u64()
                .unwrap()
                < 2 * ax_core::game::View::RECORDING_BYTES as u64
        );
        // Every Pickup draw emits five rectangles. Even a corrected texture
        // run retains no mesh, HUD or unused scratch capacity in the receipt.
        let rows = if option == "--check-texture" { 4 } else { 0 };
        let bytes = rows * size_of::<Vec<[i32; 5]>>()
            + (rows + usize::from(late)) * 5 * size_of::<[i32; 5]>();
        assert_eq!(unloaded["temporary"]["live"], bytes);
        let expected: &[i32] = match (option, late) {
            ("--check-slow", false) => &[1, 3],
            ("--check-slow", true) => &[1, 1, 2, 3],
            (_, false) => &[0, 0, 1, 1, 2, 2, 3, 3],
            (_, true) => &[0, 0, 1, 1, 1, 2, 2, 3, 3],
        };
        assert_eq!(frames.len(), expected.len());
        let mut uploaded = false;
        let mut last_ns = 0;
        for (i, (artifact, &tick)) in frames.iter().zip(expected).enumerate() {
            let predicted = late && tick == 1 && expected.get(i + 1) == Some(&1);
            let wrong = corrected && predicted;
            let f = &artifact["frame"];
            assert_eq!(f["predicted"], predicted);
            let ns = f["presentation_ns"].as_u64().unwrap();
            assert!(ns >= last_ns);
            last_ns = ns;
            assert_eq!(f["tick"], tick);
            assert_eq!(f["submission"], i + 1);
            assert_eq!(f["instances"], 1);
            assert_eq!(f["indexed_draws"], 1);
            assert_eq!(f["presented"], false);
            assert_eq!(f["size"], json!([640, 256]));
            if tick == 1 {
                assert_eq!(f["hud"]["texture_upload"], !uploaded);
                assert_eq!(f["hud"]["instance_bytes"], 52);
                uploaded = true;
            } else {
                assert!(f.get("hud").is_none());
            }
            let bytes = fs::read(console.dir.join(format!("frame-{}.raw", i + 1))).unwrap();
            assert_eq!(artifact["sha256"], format!("{:x}", Sha256::digest(&bytes)));
            if wrong {
                // The discarded frame must fail the corrected oracle.
                let stale = mismatches(&bytes, tick, false);
                println!("discarded prediction vs corrected: {stale} wrong pixels");
                assert!(stale > 0);
            }
            assert_eq!(
                mismatches(&bytes, tick, wrong),
                0,
                "tick={tick} predicted_left={wrong}"
            );
        }
    }
}

// Full top-down BGRA8 image. Diamond radii 64,96 px. One code of
// conversion tolerance, exact alpha. No edge mask or captured golden.
fn mismatches(bytes: &[u8], tick: i32, wrong: bool) -> usize {
    let (cx, tint) = match (tick, wrong) {
        (1, true) => (192, [188, 188, 0, 255]),
        (1, false) => (448, [0, 188, 188, 255]),
        (2, _) => (192, [0, 0, 188, 255]),
        _ => (320, [0, 0, 188, 255]),
    };
    let flash = if wrong { 8 } else { 616 };
    let [b, g, r] = [0.044_f64, 0.031, 0.024]
        .map(|v| (255. * (1.055 * (v / (1. + v)).powf(1. / 2.4) - 0.055)).round() as u8);
    assert_eq!(bytes.len(), 640 * 256 * 4);
    let mut errors = 0;
    for (i, px) in bytes.chunks_exact(4).enumerate() {
        let (x, y) = (i as i32 % 640, i as i32 / 640);
        let expected = if tick == 1 && (flash..flash + 16).contains(&x) && (8..24).contains(&y) {
            [255; 4]
        } else if 3 * (2 * x + 1 - 2 * cx).abs() + 2 * (2 * y + 1 - 256).abs() < 384 {
            tint
        } else {
            [b, g, r, 255]
        };
        if px
            .iter()
            .zip(expected)
            .enumerate()
            .any(|(c, (&a, b))| a.abs_diff(b) > u8::from(c < 3))
        {
            errors += 1;
        }
    }
    errors
}

#[test]
fn disabled() {
    let receipts = fixture();
    let root = receipts.path().join("play");
    for late in [false, true] {
        exercise(&root, "--no-draw", late, false);
    }
}

#[test]
#[ignore = "requires a Vulkan or DX12 adapter"]
fn textures() {
    let receipts = fixture();
    let root = receipts.path().join("play");
    for option in ["--no-draw", "--check-slow", "--check-texture"] {
        for late in [false, true] {
            for swap in [false, true] {
                exercise(&root, option, late, swap);
            }
        }
    }
}
