use super::*;
use ax_graphics::{Lights, ShadowLight};

fn light(direction: Vec3) -> ShadowViews {
    ShadowViews::new(
        &[Some(ShadowLight::Directional(0)), None, None, None],
        &Lights::direct(direction),
        &[],
        Some([-Vec3::ONE, Vec3::ONE]),
    )
}

#[test]
fn caster_rows_follow_placements() {
    use std::fs;

    crate::ax_compile_worker();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::copy("examples/pickup/ax.toml", root.join("ax.toml")).unwrap();
    fs::copy("examples/pickup/pose.json", root.join("mesh.json")).unwrap();
    fs::write(
        root.join("main.luau"),
        r#"return {init=function() end, update=function() end, draw=function()
            local world = {1,0,0, 0,1,0, 0,0,1, 0,0,0}
            if ax.view().slot == 1 then
                ax.model("pickup", world, {cast_shadow=false})
            end
            ax.model("pickup", world)
            ax.model("pickup", world)
        end}"#,
    )
    .unwrap();
    let build = ax_core::cartridge::export::build(root).unwrap();
    let budgets = Budgets::new(32 << 20);
    let mut slot = crate::CartridgeSlot::new(&budgets);
    slot.read_rom(build.bytes(), Some(build.preview())).unwrap();
    let mut game = crate::Game::from_rom(
        slot.installed().unwrap(),
        build.preview(),
        crate::Delivery::Live,
    )
    .unwrap();
    let views = game.draw(&[Some(1), Some(2)]).unwrap();
    let [mut a, mut b]: [_; 2] = views.try_into().unwrap();
    assert_eq!((a.meshes.len(), b.meshes.len()), (3, 2));
    assert!(!a.meshes[0].casts_shadow());
    assert_ne!(a.meshes[1].motion, b.meshes[0].motion);
    // Removing the receiver shifts both identical casting poses.
    let stored = Content::snapshot(None, &a, light(Vec3::Z), &budgets).unwrap();
    a.joints[0][12] += 1.;
    assert!(stored.matches(&a, &mut light(Vec3::Z)));
    assert!(stored.matches(&b, &mut light(Vec3::Z)));

    // Two parts may share a palette on only one side of the comparison.
    a.meshes[2].motion = a.meshes[1].motion;
    let shared = Content::snapshot(Some(stored), &a, light(Vec3::Z), &budgets).unwrap();
    assert!(shared.matches(&b, &mut light(Vec3::Z)));
    b.joints.last_mut().unwrap()[12] += 0.25;
    assert!(!shared.matches(&b, &mut light(Vec3::Z)));
    let split = Content::snapshot(None, &b, light(Vec3::Z), &budgets).unwrap();
    assert!(!split.matches(&a, &mut light(Vec3::Z)));

    // Move the receiver between casters, then check both length mismatches.
    a.meshes.swap(0, 1);
    assert!(shared.matches(&a, &mut light(Vec3::Z)));
    a.meshes[1] = a.meshes[0];
    assert!(!shared.matches(&a, &mut light(Vec3::Z)));
    b.meshes.pop();
    assert!(!shared.matches(&b, &mut light(Vec3::Z)));
}

// A matching address into a view's pose table need not hold the same rows.
#[test]
fn depth_inputs() {
    let budgets = Budgets::new(32 << 20);
    let mut slot = crate::CartridgeSlot::new(&budgets);
    let mut game = crate::pickup(&mut slot);
    let mut view = game.draw(&[Some(1)]).unwrap().remove(0);
    view.meshes[0].motion = Motion::Joints { start: 0, count: 1 };
    view.joints.push(Mat4::IDENTITY.to_cols_array());
    let charge = size_of::<Content>() + view.meshes.len() * size_of::<MeshDraw>() + 64;
    let content = Content::snapshot(None, &view, light(Vec3::Z), &budgets).unwrap();
    assert_eq!(budgets.usage(Pool::Display).live, charge);
    view.camera = Some(View::DEFAULT_CAMERA);
    assert!(content.matches(&view, &mut light(Vec3::Z)));
    assert!(!content.matches(&view, &mut light(Vec3::X)));
    view.joints[0][12] += 0.25;
    assert!(!content.matches(&view, &mut light(Vec3::Z)));
    view.joints[0][12] -= 0.25;

    let original = view.meshes[0];
    for change in [
        MeshDraw {
            asset: original.asset + 1,
            ..original
        },
        MeshDraw {
            motion: Motion::Clip(0, 0.25),
            ..original
        },
        MeshDraw {
            surface: Surface {
                alpha_cutoff: 0.375,
                ..original.surface
            },
            ..original
        },
    ] {
        view.meshes[0] = change;
        assert!(!content.matches(&view, &mut light(Vec3::Z)));
    }
    let stored = content.meshes.as_ptr();
    let moved = Content::snapshot(Some(content), &view, light(Vec3::Z), &budgets).unwrap();
    assert_eq!(moved.meshes.as_ptr(), stored);
    assert!(moved.matches(&view, &mut light(Vec3::Z)));
    assert_eq!(budgets.usage(Pool::Display).peak, charge);
    drop(moved);
    assert_eq!(budgets.usage(Pool::Display).live, 0);

    let _full = budgets
        .reserve(Pool::Display, usize::MAX - charge + 1)
        .unwrap();
    assert!(Content::snapshot(None, &view, light(Vec3::Z), &budgets).is_none());
}

#[cfg(windows)]
#[test]
#[ignore = "requires a Windows desktop and GPU"]
fn live_depth() {
    use winit::platform::windows::EventLoopBuilderExtWindows;

    struct Probe<'a>(Host<'a>, bool);
    impl ApplicationHandler for Probe<'_> {
        fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent) {}
        fn resumed(&mut self, events: &ActiveEventLoop) {
            events.exit();
            let host = &mut self.0;
            host.start(events).unwrap();
            host.proof.check = false;
            let (window, native, scene) = host.active.as_mut().unwrap();
            let size = CHECK_SIZES[0];
            let frame = &mut host.frames[0];
            println!(
                "adapter={} backend={} size={size:?}",
                scene.report["adapter"], scene.report["backend"]
            );
            for view in &mut frame.views {
                view.lights = Some(Lights::direct(Vec3::new(1., 0., 3.)));
                view.shadows[0] = Some(ShadowLight::Directional(0));
                for draw in &mut view.meshes {
                    draw.standard = Some([0.5, 0., 0.5]);
                    draw.rgb = Some(0xdd8844);
                }
            }
            for case in ["static", "camera", "moving"] {
                let mut cpu = Vec::new();
                let mut gpu = Vec::new();
                let mut draws = Vec::new();
                for i in 0..145 {
                    let delta = (i % 2) as f32 * 0.125;
                    for view in &mut frame.views {
                        let mut camera = View::DEFAULT_CAMERA;
                        camera[7] = 0.1;
                        if case == "camera" {
                            camera[0] += delta;
                        }
                        view.camera = Some(camera);
                        view.meshes[0].offset[0] =
                            -0.25 + if case == "moving" { delta } else { 0. };
                    }
                    if i == 2 {
                        scene.monitor =
                            Some(monitor::Monitor::measuring(&scene.device, &scene.queue));
                    }
                    let before = scene.submissions;
                    scene
                        .frame(frame, size, Some((window, native)), &mut host.proof)
                        .unwrap();
                    assert_eq!(scene.submissions, before + 1);
                    if i < 2 {
                        let last = &scene.report["last_frame"];
                        println!(
                            "{case} {i} {} draws={} shadow_draws={} upload={} charges={}",
                            last["shadows"],
                            last["indexed_draws"],
                            last["shadow_draws"],
                            last["frame_upload_bytes"],
                            last["charges"]
                        );
                        assert_eq!(last["presented"], true);
                        let hit = before != 0 && !(case == "moving" && i == 1);
                        let depths = if hit { "previous_frame" } else { "first" };
                        assert_eq!(last["shadows"]["views"], json!([depths, "reused"]));
                        assert_eq!(last["shadows"]["passes"], usize::from(!hit));
                        assert_eq!(last["shadow_draws"], usize::from(!hit));
                        assert_eq!(last["shadows"]["upload_bytes"], if hit { 160 } else { 432 });
                    } else if i >= 25 {
                        let (sample, time) = scene.monitor.as_ref().unwrap().sample().unwrap();
                        cpu.push(sample.cpu.as_nanos());
                        draws.push(sample.draws);
                        if let Some(ms) = time {
                            gpu.push((ms * 1e6).round() as u64);
                        }
                    }
                }
                println!("{case} draws={draws:?} cpu_ns={cpu:?} gpu_ns={gpu:?}");
                assert!(
                    draws
                        .iter()
                        .all(|&n| n == if case == "moving" { 3 } else { 2 })
                );
                scene.monitor = None;
            }
            // Two cameras share one array. Compare the last camera's pixels
            // across reversed lights and check that the final writer wins.
            let mut reference = Vec::new();
            for (step, pairs, expected) in [
                (1, [[0, 1], [1, 0]], ["first", "reused"]),
                (2, [[1, 0], [0, 1]], ["previous_frame", "reused"]),
                (
                    3,
                    [[0, 1], [1, 2]],
                    ["previous_frame", "projections_changed"],
                ),
                (4, [[0, 1], [0, 1]], ["first", "draws_changed"]),
            ] {
                for (i, view) in frame.views.iter_mut().enumerate() {
                    view.camera = None;
                    view.meshes[0].offset[0] = if step == 4 && i == 1 { 0.125 } else { -0.25 };
                    let mut lights = Lights::default();
                    for j in pairs[i] {
                        let direction = [Vec3::new(-1., 0., 2.), Vec3::new(0., 1., 3.), Vec3::X][j];
                        lights
                            .add_directional(direction, Vec3::splat(if j == 0 { 3.5 } else { 0.5 }))
                            .unwrap();
                    }
                    view.lights = Some(lights);
                    view.shadows[1] = Some(ShadowLight::Directional(1));
                }
                scene
                    .frame(frame, size, Some((window, native)), &mut host.proof)
                    .unwrap();
                let last = &scene.report["last_frame"];
                assert_eq!(last["shadows"]["views"], json!(expected));
                assert_eq!(last["shadows"]["passes"], [2, 0, 2, 4][step - 1]);
                let picture = last_picture(scene);
                if step == 1 {
                    reference = picture;
                } else {
                    assert_eq!(reference == picture, step == 2);
                }
            }
            for view in &mut frame.views {
                view.shadows = [None; ax_graphics::SHADOW_LIMIT];
                view.meshes[0].offset[0] = -0.25;
            }
            scene
                .frame(frame, size, Some((window, native)), &mut host.proof)
                .unwrap();
            assert!(scene.attachments.as_ref().unwrap().shadows.is_none());
            assert!(last_picture(scene) != reference);

            // An upload refusal drops the old depth. Recovery and a resize
            // must both redraw, even though the recorded inputs match.
            for view in &mut frame.views {
                view.shadows[0] = Some(ShadowLight::Directional(0));
            }
            for (i, reason) in [
                "first",
                "previous_frame",
                "refuse",
                "first",
                "previous_frame",
                "first",
            ]
            .into_iter()
            .enumerate()
            {
                let size = if i == 5 {
                    let size = CHECK_SIZES[1];
                    let _ = window.request_inner_size(PhysicalSize::<u32>::from(size));
                    native.reconfigure = true;
                    size
                } else {
                    size
                };
                let _pressure = (reason == "refuse").then(|| {
                    let pool = Pool::PlannedGraphics;
                    let color = scene.report["last_frame"]["charges"]["planned_graphics"]["live"]
                        .as_u64()
                        .unwrap() as usize
                        - 160;
                    let extra = color - host.budgets.usage(pool).live;
                    host.budgets
                        .reserve(pool, host.budgets.remaining(pool) - extra)
                        .unwrap()
                });
                scene
                    .frame(frame, size, Some((window, native)), &mut host.proof)
                    .unwrap();
                let shadows = &scene.report["last_frame"]["shadows"];
                if reason == "refuse" {
                    assert_eq!(shadows["fallback"], "frame_memory");
                    assert_eq!(shadows["passes"], 0);
                } else {
                    assert_eq!(shadows["fallback"], Value::Null);
                    assert_eq!(shadows["views"], json!([reason, "reused"]));
                }
            }
            self.1 = true;
        }
    }

    let budgets = Budgets::new(32 << 20);
    let mut slot = crate::CartridgeSlot::new(&budgets);
    let mut game = crate::pickup(&mut slot);
    let (_, mut art) = slot.take_media().unwrap();
    let generation = Generation::default();
    let mut frames = [generation
        .draw(
            &mut game,
            &[Some(1), Some(2)],
            Screen::new(CHECK_SIZES[0]),
            &budgets,
        )
        .unwrap()];
    let mut artifacts = Vec::new();
    let proof = Proof {
        check: true,
        dir: Path::new("."),
        artifacts: &mut artifacts,
    };
    let mut probe = Probe(
        Host::new(&mut art, &budgets, generation, &mut frames, proof),
        false,
    );
    EventLoop::builder()
        .with_any_thread(true)
        .build()
        .unwrap()
        .run_app(&mut probe)
        .unwrap();
    assert!(probe.1);
    drop(probe);
    assert_eq!(budgets.usage(Pool::Display).live, 0);
}

// The live target still holds the final camera's linear color. Use its normal
// display conversion without making the swapchain or the Game readable.
#[cfg(windows)]
fn last_picture(scene: &Scene<'_>) -> Vec<u8> {
    let source = &scene.attachments.as_ref().unwrap().scene.color;
    let [width, height] = [source.texture().width(), source.texture().height()];
    let device = &scene.device;
    let image = texture(
        device,
        [width, height],
        scene.format,
        U::RENDER_ATTACHMENT | U::COPY_SRC,
    );
    let view = image.create_view(&Default::default());
    let source = scene.blit.source(device, source);
    let stride = surface::pitch(width);
    let buffer = device.create_buffer(&w::BufferDescriptor {
        size: (stride * height as usize) as u64,
        usage: w::BufferUsages::COPY_DST | w::BufferUsages::MAP_READ,
        label: None,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_render_pass(&w::RenderPassDescriptor {
            color_attachments: &[Some(attachment(&view, w::Color::BLACK))],
            ..Default::default()
        });
        scene
            .blit
            .draw(&mut pass, &source, [0., 0., width as f32, height as f32]);
    }
    encoder.copy_texture_to_buffer(
        image.as_image_copy(),
        w::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: w::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(stride as u32),
                rows_per_image: None,
            },
        },
        image.size(),
    );
    scene.queue.submit([encoder.finish()]);
    let rx = map_readback(&buffer);
    scene.drain().unwrap();
    map_ready(rx).unwrap();
    buffer.get_mapped_range(..).unwrap().to_vec()
}
