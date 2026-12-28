#[path = "compact_fixture.rs"]
mod compact_fixture;
use super::*;
use ax_core::cartridge::budget::{Budgets, CartridgeSlot, Pool::*};
use ax_core::cartridge::{StaticMesh, export::build};
use compact_fixture::fixture;
use glam::DVec3;
use std::io::Write;

fn word(b: &[u8]) -> usize {
    u32::from_le_bytes(b[..4].try_into().unwrap()) as usize
}

fn section(rom: &[u8]) -> usize {
    assert_eq!(&rom[..12], b"AXZ1\x03\0\x02\0\x23\0\0\0");
    assert_eq!(
        &rom[16..51],
        b"\x01\0\x01\0\0\0\0\0\0\x0bpickup-duel\x02\x02\0\x02\x02\x01\x01\x01\x04move\0"
    );
    55 + word(&rom[12..])
}

fn misses(indices: impl Iterator<Item = u32>) -> usize {
    let mut lru = Vec::new();
    let mut misses = 0;
    for i in indices {
        if !lru.contains(&i) {
            misses += 1;
        }
        lru.retain(|&x| x != i);
        lru.insert(0, i);
        lru.truncate(16);
    }
    misses
}

// XYZ metres, N and T degrees, UV texels, RGBA/channel, weight/lane, posed metres.
const LIMITS: [f64; 7] = [0.00005, 0.01, 0.01, 0.125, 0.000008, 0.00004, 0.00025];

fn compare(source: &Value, view: &StaticMesh<'_>, ordered: bool) -> ([f64; 7], [f64; 7]) {
    let skin = view.skin.is_some();
    let stride = if skin { 44 } else { 64 };
    let mut worst = [0f64; 7];
    let mut coarse = [0f64; 7];
    let angle = |a: DVec3, b: DVec3| a.cross(b).length().atan2(a.dot(b)).to_degrees();
    let q = |x: f64, scale: f64| (x * scale).round() / scale;
    let mut next = 0;
    for (corner, index) in view.indices().enumerate() {
        assert!(index <= next, "not in first-fetch order");
        next += u32::from(index == next);
        // The authored first half consists of all lower-right halves. The
        // optimized stream pairs each with its upper-left half, still CCW.
        let face = corner / 3;
        let original = if ordered {
            face
        } else {
            face / 2 + 20 * (face % 2)
        };
        let i = source["triangles"][original][corner % 3].as_u64().unwrap() as usize;
        let row = &view.vertices()[index as usize * stride..][..stride];
        let f = |k: usize| f64::from(f32::from_bits(word(&row[k * 4..]) as u32));
        let number = |v: &Value| f64::from(v.as_f64().unwrap() as f32);
        let xyz = &source["positions"][i];
        let p = DVec3::from_array(std::array::from_fn(|k| number(&xyz[k])));
        let got = DVec3::new(f(0), f(1), f(2));
        assert_eq!(got.z, 0.);
        worst[0] = worst[0].max(p.distance(got));
        coarse[0] = coarse[0].max((p.x - (1.8 * q((p.x + 0.9) / 1.8, 255.) - 0.9)).abs());
        if let Some(rig) = view.skin {
            let influences = source["skin"]["influences"][i].as_array().unwrap();
            let w: [f64; 4] =
                std::array::from_fn(|k| influences.get(k).map_or(0., |pair| number(&pair[1])));
            let weights: [f64; 4] = std::array::from_fn(|k| f(7 + k));
            assert!((weights.iter().sum::<f64>() - 1.).abs() <= 1e-6);
            for k in 0..4 {
                assert_eq!(
                    word(&row[12 + k * 4..]),
                    if k < influences.len() { k } else { 0 }
                );
                assert_eq!(w[k] > 0., weights[k] > 0.);
                worst[5] = worst[5].max((w[k] - weights[k]).abs());
                coarse[5] = coarse[5].max((w[k] - q(w[k], 255.)).abs());
            }
            for time in [None, Some(0.), Some(0.75), Some(2.)] {
                let mut palette = [[0.; 16]; 4];
                rig.sample(time, &mut palette).unwrap();
                let mut actual = DVec3::ZERO;
                let mut expected = DVec3::ZERO;
                let mut alternative = DVec3::ZERO;
                let mut sum = 0.;
                for (k, dy) in [0., 0.21, -0.17, 0.35].into_iter().enumerate() {
                    let point = p + DVec3::Y * (dy * f64::from(time.unwrap_or_default()) / 2.);
                    expected += point * w[k];
                    alternative += point * (q(sum + w[k], 255.) - q(sum, 255.));
                    sum += w[k];
                    actual += glam::Mat4::from_cols_array(&palette[k])
                        .transform_point3(got.as_vec3())
                        .as_dvec3()
                        * weights[k];
                }
                worst[6] = worst[6].max(expected.distance(actual));
                coarse[6] = coarse[6].max(expected.distance(alternative));
            }
        } else {
            let surface = &source["surface"];
            let sign = number(&surface["tangents"][i][3]);
            assert_eq!(f(11), sign);
            for (j, offset, a) in [
                (1, 3, DVec3::new(0.36, 0.48, 0.8)),
                (2, 8, DVec3::new(0.8, -0.6, 0.) * sign),
            ] {
                let b = DVec3::new(f(offset), f(offset + 1), f(offset + 2));
                worst[j] = worst[j].max(angle(a, b));
                coarse[j] = coarse[j].max(angle(
                    a,
                    DVec3::from_array(a.to_array().map(|x| q(x, 127.))),
                ));
            }
            let u = number(&surface["uv"][i][0]);
            let v = number(&surface["uv"][i][1]);
            worst[3] = worst[3].max((u - f(6)).hypot(v - f(7)) * 2048.);
            coarse[3] = coarse[3].max((u - (2.5 * q((u + 1.25) / 2.5, 255.) - 1.25)).abs() * 2048.);
            for k in 0..4 {
                let color = number(&surface["colors"][i][k]);
                worst[4] = worst[4].max((color - f(12 + k)).abs());
                coarse[4] = coarse[4].max((color - q(color, 255.)).abs());
            }
        }
    }
    assert_eq!(next as usize, view.positions().len());
    for j in 0..7 {
        assert!(worst[j] <= LIMITS[j], "component {j}: {worst:?}");
        if j == 0 || (j >= 5) == skin {
            assert!(coarse[j] > LIMITS[j], "insensitive control {j}: {coarse:?}");
        }
    }
    (worst, coarse)
}

#[test]
fn moved_compact_mesh() {
    check_moved_mesh(false);
}

#[test]
#[ignore = "release admission measurement"]
fn compact_mesh_admission_cost() {
    check_moved_mesh(true);
}

fn check_moved_mesh(measure: bool) {
    let mut c = Case::new(if measure {
        "compact-admission"
    } else {
        "compact"
    });
    c.command = "draw";
    for (name, skin) in [("barrier", false), ("pennant", true)] {
        let (entry, mut mesh) = fixture(skin);
        let mut reference = Vec::new();
        let mut ordered_misses = 0;
        for mode in ["ordered", "float", "auto"] {
            mesh["packing"] = json!({"independent":mode != "ordered", "float":mode != "auto"});
            c.export_mesh(PROJECT, &entry, &mesh.to_string());
            let bytes = fs::read(c.cwd.join("game.axrom")).unwrap();
            let at = section(&bytes);
            let record = &bytes[at..];
            let packed = mode == "auto";
            let stride = match (skin, packed) {
                (true, true) => 16,
                (false, true) => 24,
                (true, false) => 44,
                _ => 64,
            };
            assert_eq!(
                &record[..4],
                &[
                    12,
                    0,
                    if skin {
                        2
                    } else if packed {
                        0x84
                    } else {
                        4
                    },
                    stride
                ]
            );
            let r = c.run(&format!("{name}-{mode}"), "4", BOTH, 0);
            assert_eq!(r["result"], score(1, 0));
            let b = Budgets::new(32 << 20);
            let mut slot = CartridgeSlot::new(&b);
            if measure {
                const RUNS: u32 = 32;
                let start = Instant::now();
                for _ in 0..RUNS {
                    slot.read_rom(&bytes[..], None).unwrap();
                }
                let mean = start.elapsed() / RUNS;
                println!("{name}/{mode} admission_mean_{RUNS}={mean:?}");
            } else {
                // Install, then replace in the same slot before checking live charges.
                slot.read_rom(&bytes[..], None).unwrap();
                slot.read_rom(&bytes[..], None).unwrap();
            }
            let view = slot.installed().unwrap().mesh().unwrap();
            assert_eq!(view.positions().len(), if skin { 42 } else { 44 });
            assert_eq!(view.indices().len(), 120);
            assert_eq!(
                r["identity"]["mesh"]["geometry_sha256"],
                format!("{:x}", Sha256::digest(view.geometry()))
            );
            let upload = view.geometry().len() + if skin { 0 } else { 8 };
            assert_eq!(b.usage(PlannedGraphics).live, upload);
            let resident = b.usage(Resident).live - entry.len() - 35;
            let extra = if skin {
                9 + 4 * (109 + 38) + animation_index(4, 1, 4)
            } else {
                20
            };
            assert_eq!(resident, 43 + view.geometry().len() + extra);
            let (errors, coarse) = compare(&mesh, &view, mode == "ordered");
            let miss = misses(view.indices());
            writeln!(
                std::io::stdout().lock(),
                "{} {name}/{mode} sha256={:x} section={} rom={} resident={resident} upload={upload} vertices=80->{} index={} LRU16={miss} errors={errors:?} coarse={coarse:?}",
                std::env::consts::OS, Sha256::digest(&bytes), record.len(), bytes.len(),
                view.positions().len(), if packed { 16 } else { 32 }
            ).unwrap();
            if mode == "ordered" {
                ordered_misses = miss;
                continue;
            }
            assert!(miss < ordered_misses);
            if !packed {
                reference = bytes;
                continue;
            }
            assert_eq!(&reference[..at], &bytes[..at]);
            assert!(bytes.len() < reference.len());
            // Fixed complete-package parity checks on both CI hosts, plus
            // independently specified wire landmarks (no AX decoder).
            let digest = if skin {
                "37e33fe983724521387e134a98335546ab17c6d7df1ef60dcf78983d9063a99b"
            } else {
                "d1152f4019c39feab0bdbeaf1878200dea3cc0c538b3e7c7a41458e28d5a884d"
            };
            assert_eq!(format!("{:x}", Sha256::digest(&bytes)), digest);
            let start = if skin { 47 } else { 63 };
            let body = zstd::stream::decode_all(&record[start..record.len() - 32]).unwrap();
            assert_eq!(body.len(), word(&record[43..]));
            let indices = usize::from(stride) * view.positions().len();
            assert_eq!(
                &body[indices..indices + 12],
                &[0, 0, 1, 0, 2, 0, 0, 0, 2, 0, 3, 0]
            );
            if skin {
                assert_eq!(
                    &body[..16],
                    &[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 128, 0, 128, 0, 128]
                );
                assert_eq!(&body[22..26], &[0, 1, 2, 3]);
                for row in view.vertices().chunks_exact(44) {
                    let sum: f32 = row[28..]
                        .chunks_exact(4)
                        .map(|b| f32::from_bits(word(b) as u32))
                        .sum();
                    assert_eq!(sum, 1.);
                }
            } else {
                assert_eq!(
                    &record[47..63],
                    [-1.25f32, 1.25, 0., 1.]
                        .map(f32::to_le_bytes)
                        .as_flattened()
                );
                // First N=(9,12,20)/25, T=(4,-3,0)/5 in the upper hemisphere.
                let oct = |x: f64| ((x * 32767.).round() as i16).to_le_bytes();
                assert_eq!(&body[6..10], [oct(9. / 41.), oct(12. / 41.)].as_flattened());
                assert_eq!(&body[10..14], &[0; 4]);
                let code =
                    |i: usize| u16::from_le_bytes(body[24 * i + 14..][..2].try_into().unwrap());
                assert_eq!((code(0) >> 15, code(22) >> 15), (0, 1));
            }
            c.export_mesh(
                &PROJECT.replace("[[2], [2, 1, 1]]", "[[2, 1, 1], [2]]"),
                &entry,
                &mesh.to_string(),
            );
            assert_eq!(fs::read(c.cwd.join("game.axrom")).unwrap(), bytes);
        }
    }
}

#[test]
fn compact_mesh_refusal_and_recovery() {
    let c = Case::new("packed-recovery");
    for skin in [false, true] {
        // Measure each installation's own peak before applying pressure.
        let b = Budgets::new(32 << 20);
        let mut slot = CartridgeSlot::new(&b);
        let live = || [Resident, Temporary, PlannedGraphics].map(|pool| b.usage(pool).live);
        let (entry, source) = fixture(skin);
        c.export_mesh(PROJECT, &entry, &source.to_string());
        let good = fs::read(c.cwd.join("game.axrom")).unwrap();
        let at = section(&good);
        let end = good.len() - 32;
        let stream = at + if skin { 47 } else { 63 };
        let body = zstd::stream::decode_all(&good[stream..end]).unwrap();
        let indices = if skin { 42 * 16 } else { 44 * 24 };
        slot.read_rom(&good[..], None).unwrap();
        let prior = slot
            .installed()
            .unwrap()
            .mesh()
            .unwrap()
            .geometry()
            .to_vec();
        let charges = live();
        let mut reject = |mut candidate: Vec<u8>, why: &str| {
            candidate.extend(Sha256::digest(&candidate[at..]));
            let e = slot.read_rom(&candidate[..], None).unwrap_err();
            assert!(e.to_string().contains(why), "{why}: {e}");
            assert_eq!(live(), charges);
            assert_eq!(slot.installed().unwrap().mesh().unwrap().geometry(), prior);
        };
        for (offset, value, why) in [
            (0, 99, "version"),
            (4, u32::MAX, "counts"),
            (8, 119, "counts"),
            (12, f32::NAN.to_bits(), "bounds"),
            (24, (-2f32).to_bits(), "bounds"),
            (43, 1, "length"),
            (43, u32::MAX, "budget"),
            (43, body.len() as u32 + 1, "Zstd"),
        ] {
            let mut bad = good[..end].to_vec();
            bad[at + offset..][..4].copy_from_slice(&value.to_le_bytes());
            reject(bad, why);
        }
        let mut stride = good[..end].to_vec();
        stride[at + 3] += 1;
        reject(stride, "stride");
        reject(good[..end - 1].to_vec(), "Zstd");
        reject([&good[..end], &[0]].concat(), "Zstd");
        if !skin {
            let mut bad = good[..end].to_vec();
            bad[at + 47..][..4].copy_from_slice(&f32::INFINITY.to_le_bytes());
            reject(bad, "bounds");
        }
        let mut edits = vec![
            (4, 1, "flat"),
            (indices, 255, "index"),
            (indices, 1, "degenerate"),
        ];
        if skin {
            edits.extend([(6, 4, "joint"), (10, 1, "weights"), (23, 0, "duplicate")]);
        } else {
            edits.push((15, body[15] ^ 0x80, "seam"));
            // The first two corners disagree. A later invalid index must
            // not hide the seam, but an earlier invalid index wins.
            for (corner, why) in [(2, "seam"), (0, "index")] {
                let mut changed = body.clone();
                changed[15] ^= 0x80;
                changed[indices + 2 * corner] = 255;
                let mut bad = good[..stream].to_vec();
                bad.extend(frame::encode(&changed, 1));
                reject(bad, why);
            }
        }
        for (i, v, why) in edits {
            let mut changed = body.clone();
            changed[i] = v;
            let mut bad = good[..stream].to_vec();
            bad.extend(frame::encode(&changed, 1));
            reject(bad, why);
        }
        for pool in [Temporary, Resident, PlannedGraphics] {
            let cost = if pool == Temporary {
                b.usage(pool).peak
            } else {
                b.usage(pool).live
            };
            let pressure = b.reserve(pool, b.remaining(pool) - cost + 1).unwrap();
            let before = live();
            let err = slot.read_rom(&good[..], None).unwrap_err();
            assert!(err.to_string().contains("budget"));
            assert_eq!(live(), before);
            assert_eq!(slot.installed().unwrap().mesh().unwrap().geometry(), prior);
            drop(pressure);
        }
        c.put("game.axrom", &good[..good.len() - 1]);
        let refusal = c.run(if skin { "skin" } else { "surface" }, "4", BOTH, 3);
        assert_eq!(refusal["reason"], "admission");
        assert!(refusal["identity"].get("mesh").is_none());
        if skin {
            // Widen only the joint IDs. In the 28-byte layout even the
            // second row overlaps its 44-byte destination during decode.
            for width in [2, 4] {
                let mut widened = Vec::new();
                for row in body[..indices].chunks_exact(16) {
                    widened.extend_from_slice(&row[..6]);
                    for &joint in &row[6..10] {
                        widened.extend_from_slice(&u32::from(joint).to_le_bytes()[..width]);
                    }
                    widened.extend_from_slice(&row[10..]);
                }
                widened.extend_from_slice(&body[indices..]);
                let mut rom = good[..stream].to_vec();
                rom[at + 3] = (12 + 4 * width) as u8;
                rom[at + 43..at + 47].copy_from_slice(&(widened.len() as u32).to_le_bytes());
                rom.extend(frame::encode(&widened, 1));
                rom.extend(Sha256::digest(&rom[at..]));
                slot.read_rom(&rom[..], None).unwrap();
                assert_eq!(slot.installed().unwrap().mesh().unwrap().geometry(), prior);
                assert_eq!(live(), charges);
            }
        }
        slot.read_rom(&good[..], None).unwrap();
        assert_eq!(live(), charges);
        slot.unload();
        assert_eq!(live(), [0; 3]);
    }
}

#[test]
fn compact_mesh_requires_named_order_opt_in() {
    let c = Case::new("packing-object");
    let (entry, mut mesh) = fixture(false);
    mesh.as_object_mut().unwrap().remove("packing");
    fs::write(c.root.join("ax.toml"), PROJECT).unwrap();
    fs::write(c.root.join("main.luau"), entry).unwrap();
    let output = c.root.join("game.axrom");
    let export = |packing: &str, success: bool| {
        // Keep the raw field spelling so duplicate keys reach the parser.
        let source = mesh.to_string().replacen('{', &format!("{{{packing}"), 1);
        fs::write(c.root.join("mesh.json"), source).unwrap();
        let run = export_command().arg(&c.root).arg(&output).output().unwrap();
        assert_eq!(run.status.success(), success, "{packing}: {run:?}");
        if !success {
            assert!(String::from_utf8_lossy(&run.stderr).contains("mesh.json"));
        }
        fs::read(&output).unwrap()
    };
    let original = export("", true);
    assert_eq!(original[section(&original)], 12);
    let ordered = export(r#""packing":{},"#, true);
    assert_eq!(ordered, original);
    assert_eq!(export(r#""packing":{"independent":false},"#, true), ordered);
    for bad in [
        "[true,true]",
        "[true]",
        "[]",
        "[false,false,[]]",
        "null",
        "true",
        r#"{"independent":1}"#,
        r#"{"unknown":true}"#,
        r#"{"independent":false,"independent":true}"#,
    ] {
        assert_eq!(export(&format!(r#""packing":{bad},"#), false), ordered);
    }
    let sorted = export(r#""packing":{"independent":true},"#, true);
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    for (rom, in_order) in [(ordered, true), (sorted, false)] {
        slot.read_rom(&rom[..], None).unwrap();
        compare(&mesh, &slot.installed().unwrap().mesh().unwrap(), in_order);
    }
}

#[test]
fn compact_mesh_seams_tiny_lanes_and_last_good() {
    let c = Case::new("packed-source");
    let dir = &c.root;
    fs::write(dir.join("ax.toml"), PROJECT).unwrap();
    fs::write(dir.join("main.luau"), ENTRY).unwrap();
    let compile = |value: &Value| {
        fs::write(dir.join("mesh.json"), value.to_string()).unwrap();
        build(dir)
    };
    let encoding = |source: &Value| {
        compile(source)
            .unwrap()
            .report()
            .meshes
            .first()
            .unwrap()
            .encoding
    };
    let count = |source: &Value| {
        let candidate = compile(source).unwrap();
        let rom = candidate.bytes();
        let report = candidate.report();
        let m = report.meshes.first().unwrap();
        assert_eq!(m.stored, rom.len() - section(rom));
        let b = Budgets::new(32 << 20);
        let mut slot = CartridgeSlot::new(&b);
        slot.read_rom(rom, None).unwrap();
        assert_eq!(b.usage(Resident).live, report.resident_bytes());
        assert_eq!(b.usage(PlannedGraphics).live, m.planned_graphics);
        word(&rom[section(rom) + 4..])
    };
    let (_, surface) = fixture(false);
    let (_, skin) = fixture(true);
    for (field, value, vertices) in [
        ("/surface/uv/4/0", json!(-1.049999), 45),
        ("/surface/colors/4/0", json!(0.190001), 45),
        (
            "/skin/influences/4",
            json!([[0, 0.955001], [1, 0.009999], [2, 0.015], [3, 0.02]]),
            43,
        ),
        (
            "/skin/influences/4",
            json!([[1, 0.955], [0, 0.01], [2, 0.015], [3, 0.02]]),
            43,
        ),
    ] {
        let mut changed = if vertices == 45 {
            surface.clone()
        } else {
            skin.clone()
        };
        *changed.pointer_mut(field).unwrap() = value;
        assert_eq!(count(&changed), vertices, "{field}");
    }
    let mut partitioned = surface.clone();
    partitioned["packing"]["partitions"] = json!((0..40).collect::<Vec<_>>());
    assert_eq!(count(&partitioned), 120);
    let mut mirrored = surface.clone();
    for i in 0..4 {
        mirrored["surface"]["tangents"][i][3] = json!(-1);
    }
    assert_eq!(count(&mirrored), 46, "handedness alone splits an edge");
    let mut thin = surface.clone();
    for i in [0, 3] {
        thin["positions"][i][0] = json!(-0.810001);
    }
    assert_eq!(encoding(&thin), "compact-surface-v12");
    let mut tiled = surface.clone();
    tiled["surface"]["uv"][0][0] = json!(-100000);
    assert_eq!(encoding(&tiled), "compact-surface-v12");
    let mut tiny = skin.clone();
    tiny["skin"]["influences"][0] = json!([[0, 0.999999], [1, 0.000001]]);
    assert_eq!(encoding(&tiny), "compact-skin-v12");
    let mut large = skin.clone();
    large["skin"]["joints"][1]["channels"][0]["values"][1][1] = json!(500);
    assert_eq!(encoding(&large), "compact-skin-v12");
    let joint = skin["skin"]["joints"][1].clone();
    let mut many = skin.clone();
    many["skin"]["joints"]
        .as_array_mut()
        .unwrap()
        .resize(257, joint);
    many["skin"]["influences"][0] = json!([[256, 1]]);
    assert_eq!(encoding(&many), "compact-skin-v12");
    let wide = compile(&many).unwrap();
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    slot.read_rom(compile(&tiny).unwrap().bytes(), None)
        .unwrap();
    let first = slot.installed().unwrap().mesh().unwrap().vertices();
    assert_eq!(word(&first[16..]), 1);
    assert_eq!(f32::from_bits(word(&first[32..]) as u32), 1. / 32768.);
    slot.read_rom(wide.bytes(), None).unwrap();
    let mesh = slot.installed().unwrap().mesh().unwrap();
    assert_eq!(word(&mesh.vertices()[12..]), 256);
    let output = dir.join("last.axrom");
    compile(&skin).unwrap().publish(&output).unwrap();
    let old = fs::read(&output).unwrap();
    for (bad, reason) in [
        (
            json!([[0, 0.2], [1, 0.2], [2, 0.2], [3, 0.2], [4, 0.2]]),
            "one to four",
        ),
        (json!([[257, 1]]), "joint"),
        (json!([[0, 0.8]]), "sum"),
    ] {
        many["skin"]["influences"][0] = bad;
        let error = compile(&many).and_then(|b| b.publish(&output)).unwrap_err();
        assert!(error.contains(reason), "{error}");
        assert_eq!(fs::read(&output).unwrap(), old);
    }
    compile(&surface).unwrap().publish(&output).unwrap();
    assert_ne!(fs::read(&output).unwrap(), old);
    c.export_mesh(
        include_str!("../../examples/pickup/records.toml"),
        include_str!("../../examples/pickup/records.luau"),
        &surface.to_string(),
    );
    let r = c.run("scene", "4", "--neutral", 0);
    assert_eq!(r["identity"]["format"]["envelope"], 4);
    assert_eq!(r["identity"]["mesh"]["vertices"], 44);
}

#[test]
#[ignore = "requires a Vulkan or DX12 adapter"]
fn compact_mesh_retained_draw() {
    let mut c = Case::new("compact-gpu");
    c.command = "check-texture";
    c.put("both.bin", &script(b"PPHHRRPP")[..176]);
    for skin in [false, true] {
        let (entry, mut source) = fixture(skin);
        let mut reference = Vec::new();
        for float in [true, false] {
            source["packing"]["float"] = json!(float);
            c.export_mesh(PROJECT, &entry, &source.to_string());
            let name = format!("skin-{skin}-float-{float}");
            c.invoke(&name, "2", BOTH, 0);
            let out = c.cwd.join(&name);
            let r: Value =
                serde_json::from_slice(&fs::read(out.join("report.json")).unwrap()).unwrap();
            assert_eq!(r["result"], score(1, 0));
            let g = &r["graphics"];
            assert_eq!(g["mesh_uploads"], 1);
            assert_eq!(g["mesh_bytes"], if skin { 2328 } else { 3296 });
            assert!(
                g["unloaded"]
                    .as_object()
                    .unwrap()
                    .values()
                    .all(|v| v["live"] == 0)
            );
            let frames = r["artifacts"].as_array().unwrap();
            assert_eq!(frames.len(), 4);
            for (i, a) in frames.iter().enumerate() {
                let f = &a["frame"];
                assert_eq!(f["tick"], i % 2);
                assert_eq!(f["indexed_draws"], 2);
                let pixels = fs::read(out.join(a["path"].as_str().unwrap())).unwrap();
                assert_eq!(a["sha256"], format!("{:x}", Sha256::digest(&pixels)));
                let center = pixels.len() / 2 + f["size"][0].as_u64().unwrap() as usize;
                assert_ne!(&pixels[center..center + 4], &pixels[..4]);
                if float {
                    reference.push(pixels);
                } else {
                    let bad = pixels
                        .iter()
                        .zip(&reference[i])
                        .filter(|(a, b)| a.abs_diff(**b) > 1)
                        .count();
                    println!(
                        "{name} backend={} adapter={} rom={} frame={i} hash={} channels_over_one={bad}",
                        g["backend"], g["adapter"], r["identity"]["rom_sha256"], a["sha256"]
                    );
                    assert!(bad * 1000 < pixels.len());
                }
            }
            if skin {
                assert_ne!(frames[0]["sha256"], frames[1]["sha256"]);
                if !float {
                    // At both sizes, inspecting the following pose must not
                    // change the first picture or keep a second recording live.
                    c.put("both.bin", &script(b"PPHHRRPP")[..88]);
                    c.invoke("single", "1", BOTH, 0);
                    let single: Value = serde_json::from_slice(
                        &fs::read(c.cwd.join("single/report.json")).unwrap(),
                    )
                    .unwrap();
                    let first = single["artifacts"].as_array().unwrap();
                    assert_eq!(first.len(), 2);
                    for (a, b) in first.iter().zip(frames.iter().step_by(2)) {
                        assert_eq!(a["sha256"], b["sha256"]);
                        assert_eq!(
                            a["frame"]["charges"]["temporary"]["live"],
                            b["frame"]["charges"]["temporary"]["live"]
                        );
                    }
                }
            }
        }
    }
}
