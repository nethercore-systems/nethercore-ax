//! bitmap-hud-v1: independent top-down RGBA oracle for the Console's BGRA sink.
use super::*;
use crate::{CartridgeSlot, Delivery, Game, ax_compile_worker, reserve_views};
use ax_core::{cartridge::export, game::Context};
use std::fs;

#[test]
fn split_views_cover_each_column_once() {
    for count in 1..=ax_core::input::MAX_SLOTS {
        let n = count as u32;
        for width in [n, n + 1, 639, 640, 641, 768] {
            let span = width.div_ceil(n);
            let mut edge = 0;
            for i in 0..count {
                let [x, _, w, _] = Viewports::new(count, false).rect([width, 256], i);
                assert_eq!(x, edge);
                assert!((width / n..=span).contains(&w));
                assert!(x + span <= width);
                edge += w;
            }
            assert_eq!(edge, width);
        }
    }
}

// Distinct adjacent cells make a one-pixel leak visible. Read every
// pixel on the GPU path used to present a reduced frame, including seams.
fn split_edges(scene: &Scene<'_>) {
    let device = &scene.device;
    let blit = Blit::regions(device, scene.format);
    for (width, height, views, cols, rows) in [
        (1923u32, 1u32, 2, 2, 1),
        (642, 1, 2, 2, 1), // One middle texel belongs to the second view only.
        (1919, 1, 3, 3, 1),
        (1597, 1, 4, 4, 1),
        (4095, 1, 16, 16, 1),
        (641, 359, 3, 2, 2),
        (639, 361, 4, 2, 2),
        (707, 311, 16, 4, 4),
    ] {
        let display = [width, height];
        let reduced = display.map(|v| v.div_ceil(2));
        let layout = Viewports::new(views, rows > 1);
        let colors = |[w, h]: [u32; 2]| {
            (0..w * h)
                .map(|i| {
                    let col = ((i % w + 1) * cols - 1) / w;
                    let row = ((i / w + 1) * rows - 1) / h;
                    if row * cols + col >= views as u32 {
                        [0, 0, 0, 255]
                    } else {
                        [255 * (col % 2) as u8, 255 * (row % 2) as u8, 255, 255]
                    }
                })
                .collect::<Vec<_>>()
        };
        let input = texture(
            device,
            reduced,
            scene.format,
            U::TEXTURE_BINDING | U::COPY_DST,
        );
        let output = texture(
            device,
            display,
            scene.format,
            U::RENDER_ATTACHMENT | U::COPY_SRC,
        );
        scene.queue.write_texture(
            input.as_image_copy(),
            colors(reduced).as_flattened(),
            w::TexelCopyBufferLayout {
                bytes_per_row: Some(reduced[0] * 4),
                ..Default::default()
            },
            input.size(),
        );
        let pitch = (width * 4).next_multiple_of(w::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = device.create_buffer(&w::BufferDescriptor {
            label: None,
            size: u64::from(pitch) * u64::from(height),
            usage: w::BufferUsages::MAP_READ | w::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        let regions = region_buffer(device, display, reduced, layout).unwrap();
        let source = blit.source(device, &input.create_view(&Default::default()));
        {
            let out = output.create_view(&Default::default());
            let mut pass = encoder.begin_render_pass(&w::RenderPassDescriptor {
                color_attachments: &[Some(attachment(&out, w::Color::BLACK))],
                ..Default::default()
            });
            blit.draw_regions(&mut pass, &source, &regions);
        }
        encoder.copy_texture_to_buffer(
            output.as_image_copy(),
            w::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: w::TexelCopyBufferLayout {
                    bytes_per_row: Some(pitch),
                    ..Default::default()
                },
            },
            output.size(),
        );
        scene.queue.submit([encoder.finish()]);
        let rx = map_readback(&buffer);
        scene.drain().unwrap();
        map_ready(rx).unwrap();
        let bytes = buffer.get_mapped_range(..).unwrap();
        let pixels = bytes
            .chunks_exact(pitch as usize)
            .flat_map(|row| row.chunks_exact(4).take(width as usize));
        for (i, (actual, expected)) in pixels.zip(colors(display)).enumerate() {
            assert_eq!(actual, expected, "{display:?}, {views} views, pixel {i}");
        }
        println!("backing {reduced:?} -> {display:?}, {views} views without leaks");
    }
}

const ENTRY: &str = r#"
local function noop() end
return {init=noop, update=noop, draw=function()
    ax.canvas(320,180)
    ax.sprite(99,1,1,1,1,0,0,320,180,4294967295)
    ax.sprite(1,1,1,1,1,0,0,320,180,255)
    ax.sprite(1,1,1,1,1,16,24,112,88,4278190208)
    ax.sprite(2,1,1,1,1,64,48,112,88,65535)
    ax.sprite(1,1,1,1,1,96,72,112,88,16711808)
    ax.sprite(1,1,1,2,1,224,24,80,48,4294967295)
    ax.text(99,"8",0,0,4294967295)
    ax.text(1,"1☃ 2",224,96,4294967295,{225,97,253,105})
    ax.text(1,"8",224,120,4294967295,{224,120,224,130})
    ax.text(1,"8",312,170,4294967295)
end}
"#;

// At pixel centers in the logical grid. The atlas guard is magenta, never sampled.
fn expected([w, h]: [u32; 2], reversed: bool, unclipped: bool) -> Vec<u8> {
    let (scale, top) = match (w, h) {
        (640, 480) => (2., 60.),
        (240, 135) => (0.75, 0.),
        _ => unreachable!(),
    };
    let encode = |v: f64| {
        (255.
            * if v <= 0.0031308 {
                12.92 * v
            } else {
                1.055 * v.powf(1. / 2.4) - 0.055
            })
        .round() as u8
    };
    let clear = [0.024, 0.031, 0.044].map(|v| encode(v / (1. + v)));
    let mut rgba = Vec::new();
    for row in 0..h {
        let y = (row as f64 + 0.5 - top) / scale;
        for col in 0..w {
            let x = (col as f64 + 0.5) / scale;
            let inside = |l, t, r, b| x >= l && x < r && y >= t && y < b;
            let mut color = if inside(0., 0., 320., 180.) {
                [0; 3]
            } else {
                clear
            };
            let red = inside(16., 24., 128., 112.);
            let blue = inside(64., 48., 176., 136.);
            let green = inside(96., 72., 208., 160.);
            let a = 128. / 255.;
            let mut rgb = [0.; 3];
            if red {
                rgb[0] = a;
            }
            for channel in if reversed { [1, 2] } else { [2, 1] } {
                if [red, green, blue][channel] {
                    rgb = rgb.map(|c| c * (1. - a));
                    rgb[channel] = a;
                }
            }
            if red || blue || green {
                color = rgb.map(encode);
            }
            if inside(224., 24., 304., 72.) {
                color = if x < 264. { [255; 3] } else { [128; 3] };
            }
            // Rows of 3-bit ink, independently spelling the expected run, including the blank cell.
            for (left, upper, rows) in [
                (224., 96., [2, 6, 2, 2, 7]),
                (232., 96., [7, 5, 5, 5, 7]),
                (248., 96., [7, 1, 7, 4, 7]),
                (312., 170., [7, 5, 7, 5, 7]),
            ] {
                if inside(left, upper, left + 6., upper + 10.)
                    && (upper == 170. || unclipped || inside(225., 97., 253., 105.))
                {
                    let bit = 4 >> ((x - left) / 2.) as usize;
                    if rows[((y - upper) / 2.) as usize] & bit != 0 {
                        color = [255; 3];
                    }
                }
            }
            rgba.extend(color);
            rgba.push(255);
        }
    }
    rgba
}

fn compare(actual: &[u8], reference: &[u8], width: u32) -> usize {
    assert_eq!(actual.len(), reference.len());
    let mut bad = 0;
    let mut worst = (0, 0, 0, 0);
    for (i, (&a, &b)) in actual.iter().zip(reference).enumerate() {
        let error = a.abs_diff(b);
        bad += usize::from(error > if i % 4 == 3 { 0 } else { 1 });
        if error > worst.0 {
            worst = (error, i, a, b);
        }
    }
    let (max, i, a, b) = worst;
    let pixel = i as u32 / 4;
    println!(
        "channels={} bad={bad} max={max} xy=({}, {}) channel={} observed={a} expected={b}",
        actual.len(),
        pixel % width,
        pixel / width,
        i % 4
    );
    bad
}

#[test]
#[ignore = "requires Vulkan or DX12 and a fresh AX_HUD_OUT path"]
fn reference_hud() {
    ax_compile_worker();
    let root = std::path::PathBuf::from(std::env::var_os("AX_HUD_OUT").expect("set AX_HUD_OUT"));
    fs::create_dir(&root).unwrap();
    let context = Context {
        version: 1,
        mode: "pickup-duel".into(),
        teams: vec![Some(1), Some(2)],
        seed: 2,
        params: [("spawn_distance".into(), 2)].into(),
    };
    let instance = w::Instance::new(w::InstanceDescriptor::new_without_display_handle());
    for variant in ["base", "reordered", "unclipped"] {
        let dir = root.join(variant);
        fs::create_dir(&dir).unwrap();
        for name in ["ax.toml", "mesh.json"] {
            fs::copy(Path::new("examples/pickup").join(name), dir.join(name)).unwrap();
        }
        let mut lines: Vec<_> = ENTRY.lines().collect();
        if variant == "reordered" {
            lines.swap(7, 8);
        }
        let mut entry = lines.join("\n");
        if variant == "unclipped" {
            entry = entry.replace(",{225,97,253,105}", "");
        }
        fs::write(dir.join("main.luau"), entry).unwrap();
        let build = export::build(&dir).unwrap();
        fs::write(dir.join("hud.axrom"), build.bytes()).unwrap();
        let b = Budgets::new(32 << 20);
        let mut slot = CartridgeSlot::new(&b);
        slot.read_rom(build.bytes(), Some(&context)).unwrap();
        let rom = slot.installed().unwrap();
        let mut game = Game::from_rom(rom, &context, Delivery::OfflineReplay).unwrap();
        let charge = reserve_views(&b, 1).unwrap();
        let generation = Generation::default();
        let frame = generation.record(-1, game.draw(&[Some(1)]).unwrap());
        let (_, mut art) = slot.take_media().unwrap();
        let (mut scene, _) = Scene::open(&instance, None, &mut art, &b, true, generation).unwrap();
        if variant == "base" {
            split_edges(&scene);
        }
        let mut artifacts = vec![];
        for size in [[640, 480], [240, 135]] {
            let mut proof = Proof {
                check: true,
                dir: &dir,
                artifacts: &mut artifacts,
            };
            scene.frame(&frame, size, None, &mut proof).unwrap();
            let receipt = artifacts.last().unwrap();
            println!("{variant}: {receipt}");
            let mut bytes = fs::read(dir.join(receipt["path"].as_str().unwrap())).unwrap();
            assert_eq!(files::hash(&bytes), receipt["sha256"]);
            for px in bytes.chunks_exact_mut(4) {
                px.swap(0, 2);
            }
            let oracle = expected(size, variant == "reordered", variant == "unclipped");
            fs::write(dir.join(format!("expected-{}.rgba", size[0])), &oracle).unwrap();
            if variant != "base" {
                assert!(compare(&bytes, &expected(size, false, false), size[0]) > 0);
            }
            assert_eq!(compare(&bytes, &oracle, size[0]), 0);
            let metrics = &receipt["frame"]["hud"];
            assert_eq!(metrics["missing_sprite"], 1);
            assert_eq!(metrics["missing_font"], 1);
            assert_eq!(metrics["invalid_region"], 0);
            assert_eq!(
                metrics["batches"],
                if variant == "unclipped" { 4 } else { 5 }
            );
            assert_eq!(metrics["texture_upload"], size[0] == 640);
            assert_eq!(metrics["texture_bytes"], 25_952);
            assert_eq!(metrics["instance_bytes"], 9 * 52);
        }
        #[cfg(desktop)]
        if variant == "base" {
            monitor_uploads(&mut scene);
        }
        let mut report = scene.report.clone();
        report["artifacts"] = json!(artifacts);
        drop(scene);
        drop(frame);
        drop(charge);
        drop(game);
        drop(art);
        for p in [Pool::Resident, Pool::Temporary, Pool::PlannedGraphics] {
            assert_eq!(b.usage(p).live, 0);
        }
        report["unloaded"] = usage(&b);
        println!(
            "{} {} {}",
            report["adapter"], report["backend"], report["unloaded"]
        );
        files::publish(&dir, &serde_json::to_vec_pretty(&report).unwrap()).unwrap();
    }
}

#[cfg(desktop)]
fn monitor_uploads(scene: &mut Scene<'_>) {
    let mut monitor = monitor::Monitor::default();
    let now = Instant::now();
    let b = scene.budgets;
    let available = b.remaining(Pool::Temporary);
    let display = b.usage(Pool::Display).live;
    monitor.cycle();
    // Unchanged rows need no staging. A resize or refresh must replace them.
    for (ms, width, reuse) in [
        (0, 960, false),
        (8, 960, true),
        (16, 801, false),
        (300, 801, false),
        (308, 801, true),
    ] {
        let t = now + Duration::from_millis(ms);
        monitor.finish(t, monitor::Rendering::default());
        scene.overlay.prepare_monitor(&mut monitor, t, None);
        let target = ax_graphics::texture(
            &scene.device,
            [width, 540],
            scene.format,
            w::TextureUsages::RENDER_ATTACHMENT,
        );
        let mut encoder = scene.device.create_command_encoder(&Default::default());
        let pressure = reuse.then(|| b.reserve(Pool::Temporary, available).unwrap());
        let guards = scene
            .overlay
            .draw(
                Panel::Monitor(&monitor.quads),
                (&scene.device, &scene.queue),
                &mut encoder,
                &target,
                scene.bitmap.as_ref().map(|(font, ..)| font),
                b,
            )
            .unwrap();
        assert_eq!(guards.is_none(), reuse);
        scene.queue.submit([encoder.finish()]);
        scene.drain().unwrap();
        drop((guards, pressure));
        assert_eq!(b.remaining(Pool::Temporary), available);
        assert!(b.usage(Pool::Display).live > display);
    }
    monitor.cycle();
    monitor.cycle();
    scene
        .overlay
        .prepare_monitor(&mut monitor, now + Duration::from_secs(1), None);
    assert_eq!(b.usage(Pool::Display).live, display);
}

#[test]
#[ignore = "requires Vulkan or DX12"]
fn admission() {
    use Pool::{PlannedGraphics, Resident, Temporary};
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    let mut game = crate::pickup(&mut slot);
    let recording = reserve_views(&b, 1).unwrap();
    let generation = Generation::default();
    let mut frame = generation.record(-1, game.draw(&[Some(1)]).unwrap());
    let view = &mut frame.views[0];
    view.meshes.clear();
    view.hud.push(canvas::Quad {
        image: canvas::Image::Glyph(1, 49),
        dst: [0, 0, 6, 10],
        rgba: u32::MAX,
        clip: [0, 0, 64, 64],
    });
    let instance = w::Instance::new(w::InstanceDescriptor::new_without_display_handle());
    let (_, mut art) = slot.take_media().unwrap();
    let (mut scene, _) = Scene::open(&instance, None, &mut art, &b, false, generation).unwrap();
    let mut proof = Proof {
        check: false,
        dir: Path::new("."),
        artifacts: &mut vec![],
    };
    let live = || [Resident, PlannedGraphics, Temporary].map(|p| b.usage(p).live);
    let before = live();
    let costs = [
        (Resident, 256 << 20, 25_952, "bitmap_resident"),
        (PlannedGraphics, 256 << 20, 52 + 25_952, "frame_memory"),
        (
            Temporary,
            32 << 20,
            canvas::Frame::CPU_PER_QUAD + 52 + 107 * 256,
            "bitmap_staging",
        ),
    ];
    let pressure = costs
        .map(|(pool, limit, need, _)| b.reserve(pool, limit - b.usage(pool).live - need).unwrap());
    for (pool, _, need, reason) in costs {
        let one = b.reserve(pool, 1).unwrap();
        let held = live();
        let err = scene.frame(&frame, [64, 64], None, &mut proof).unwrap_err();
        println!(
            "{pool:?} need={need} available={} refused={}",
            need - 1,
            err.reason
        );
        assert_eq!(err.reason, reason);
        assert_eq!(live(), held);
        assert!(scene.bitmap.is_none() && scene.submissions == 0);
        drop(one);
    }
    scene.frame(&frame, [64, 64], None, &mut proof).unwrap();
    drop(pressure);
    assert_eq!(
        live(),
        [
            before[0] + 25_952,
            before[1] + 25_952,
            View::RECORDING_BYTES
        ]
    );
    assert_eq!(scene.submissions, 1);
    println!("exact fit: before={before:?} retained={:?}", live());
    // These two sprites resolve to one visible instance at 720p and
    // two at 4K. Reinstall the bitmap under the same pressure at both.
    scene.bitmap = None;
    let view = &mut frame.views[0];
    view.canvas = Some([3840, 2160]);
    let sprite = canvas::Quad {
        image: canvas::Image::Sprite(1, [1, 1, 1, 1]),
        dst: [0, 0, 3, 3],
        rgba: u32::MAX,
        clip: [0, 0, 3840, 2160],
    };
    let small = canvas::Quad {
        dst: [0, 0, 1, 1],
        ..sprite
    };
    let exact = b
        .reserve(
            PlannedGraphics,
            b.remaining(PlannedGraphics) - 25_952 - 2 * 52,
        )
        .unwrap();
    for (size, visible) in [([1280, 720], 52), ([3840, 2160], 104)] {
        frame.views[0].hud = vec![small];
        let tight = b.reserve(Resident, b.remaining(Resident) - 25_951).unwrap();
        assert_eq!(
            scene
                .frame(&frame, size, None, &mut proof)
                .unwrap_err()
                .reason,
            "bitmap_resident"
        );
        drop(tight);
        frame.views[0].hud.push(sprite);
        let tight = b.reserve(PlannedGraphics, 52).unwrap();
        assert_eq!(
            scene
                .frame(&frame, size, None, &mut proof)
                .unwrap_err()
                .reason,
            "frame_memory"
        );
        drop(tight);
        scene.frame(&frame, size, None, &mut proof).unwrap();
        let hud = &scene.report["last_frame"]["hud"];
        assert_eq!(hud["planned_bytes"], 104);
        assert_eq!(hud["instance_bytes"], visible);
        scene.bitmap = None;
    }
    drop(exact);
    drop(scene);
    drop(frame);
    drop(recording);
    drop(game);
    drop(art);
    assert_eq!(live(), [0; 3]);
}
