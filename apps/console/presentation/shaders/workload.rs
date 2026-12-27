//! Fixed Canvas workload v1, pinned in docs/render-measurements.md.
use super::super::timer::Timer;
use super::*;
use ax_core::{
    Sample,
    game::{Context, Delivery, Game},
    input::DigitalSample,
};
use ggrs::{GgrsRequest, InputStatus};
use sha2::{Digest, Sha256};

const SPARK: &str = "fn canvas_fragment(v:Canvas)->vec4f{return vec4f(v.color.rbg,v.color.a);}";
const HEAVY: &str = "fn shade(v:vec4f)->vec4f {
    var c=v; for(var i=0u;i<44u;i++){c=c*0.99;} return abs(abs(abs(abs(abs(abs(c))))));
}
fn canvas_fragment(v:Canvas)->vec4f {return shade(v.color);}";

fn fixture() -> Vec<u8> {
    // Use every declared texture, split between stages. Repeat one atlas so
    // this isolates binding pressure from the size of the texture payload.
    let mut parameters = "tail={default={vec3=[1.0,0.0,0.0]}}\n".to_owned();
    for i in 0..62 {
        parameters.push_str(&format!("p{i}={{default={{vec4=[1.0,0.0,0.0,1.0]}}}}\n"));
    }
    let mut vertex = "ax_param_sheet(v.uv)".to_owned();
    let mut fragment = "ax_param_ignored(v.uv)".to_owned();
    for i in 0..13 {
        parameters.push_str(&format!("img{i}={{default={{texture2d=17}}}}\n"));
        let stage = if i < 6 { &mut vertex } else { &mut fragment };
        stage.push_str(&format!("+ax_param_img{i}(v.uv)"));
    }
    let limit = format!(
        "fn canvas_vertex(v:Canvas)->Canvas {{return Canvas(v.position,v.uv,({vertex})/7.0);}}
fn canvas_fragment(v:Canvas)->vec4f {{return ({fragment})/8.0;}}"
    );
    cartridge(
        &[
            hook("fog", IDENTITY),
            hook("spark", SPARK),
            Hook {
                extra: &parameters,
                ..hook("full", &limit)
            },
            hook("heavy", HEAVY),
            hook("flip", VERTEX),
            hook("tint", FRAGMENT),
            hook(
                "pulse",
                "fn canvas_fragment(v:Canvas)->vec4f{return v.color*ax_time();}",
            ),
            hook(
                "fade",
                "fn canvas_fragment(v:Canvas)->vec4f{return v.color*ax_param_alpha();}",
            ),
            hook(
                "ninth",
                "fn canvas_fragment(v:Canvas)->vec4f{return v.color*0.5;}",
            ),
        ],
        1.0,
    )
}

// Replay the same confirmed inputs through the public Frames entry. The
// trusted workload can only execute after the VM has returned from draw.
fn play(rom: &Rom<'_>, present: impl FnOnce()) -> ([u8; 32], ax_core::game::MatchResult) {
    let context = Context {
        version: 1,
        mode: "pickup-duel".into(),
        teams: vec![Some(1), Some(2)],
        seed: 2,
        params: [("spawn_distance".into(), 2)].into(),
    };
    let mut game = Game::from_rom(rom, &context, Delivery::OfflineReplay).unwrap();
    game.trace_inputs().unwrap();
    let mut present = Some(present);
    for tick in 0..=61 {
        let sample = Sample {
            buttons: DigitalSample {
                held: u64::from(tick >= 60),
                ..Default::default()
            },
            ..Default::default()
        };
        game.dispatch(
            Duration::from_secs(1),
            1,
            |_| {
                Ok((
                    vec![GgrsRequest::AdvanceFrame {
                        inputs: vec![(sample, InputStatus::Confirmed); 2],
                    }],
                    tick,
                ))
            },
            |_| {},
        )
        .unwrap();
        if tick == 59 {
            assert_eq!(game.draw(&[Some(1)]).unwrap().len(), 1);
            present.take().unwrap()();
        }
    }
    let result = game.confirmed_result().unwrap();
    assert_eq!(result.tick, 61);
    (game.confirmed_inputs_sha256().unwrap(), result.clone())
}

fn layers(right: i32) -> [Vec<canvas::Quad>; 2] {
    let quad = |dst, rgba| canvas::Quad {
        image: canvas::Image::Sprite(1, [1, 1, 1, 1]),
        dst,
        rgba,
        clip: [16, 10, right, 170],
    };
    let mut fog = Vec::new();
    for i in 0..10 {
        for j in 0..6 {
            fog.push(quad([32 * i - 8, 30 * j - 12, 48, 48], 0xff000080));
        }
    }
    let mut sparks = Vec::new();
    for i in 0..16 {
        for j in 0..9 {
            sparks.push(quad([20 * i - 2, 20 * j - 4, 24, 24], 0x0000ff80));
        }
    }
    sparks.extend_from_within(..);
    [fog, sparks]
}

struct Probe<'a> {
    device: &'a w::Device,
    queue: &'a w::Queue,
    budgets: &'a Budgets,
    timer: Option<Timer>,
}

impl Probe<'_> {
    fn run(
        &mut self,
        size: [u32; 2],
        label: &str,
        draws: &[(&Bitmap, &canvas::Uploaded<'_>, usize)],
        timed: bool,
    ) -> w::Texture {
        let Self {
            device,
            queue,
            timer,
            ..
        } = self;
        let output = texture(device, size, FORMAT, U::RENDER_ATTACHMENT | U::COPY_SRC);
        let view = output.create_view(&Default::default());
        let mut samples = Vec::new();
        for i in 0..if timed { 105 } else { 1 } {
            let start = Instant::now();
            let mut encoder = device.create_command_encoder(&Default::default());
            drop(encoder.begin_render_pass(&w::RenderPassDescriptor {
                color_attachments: &[Some(attachment(&view, w::Color::BLACK))],
                ..Default::default()
            }));
            let measured = timer.as_ref().is_some_and(|t| t.begin(&mut encoder));
            for &(bitmap, data, batches) in draws {
                assert_eq!(bitmap.draw(device, &mut encoder, &view, data), batches);
            }
            if measured {
                timer.as_ref().unwrap().resolve(&mut encoder);
            }
            queue.submit([encoder.finish()]);
            let cpu_ns = start.elapsed().as_nanos();
            if measured {
                timer.as_mut().unwrap().submitted();
            }
            surface::drain(device).unwrap();
            let gpu_ns = timer
                .as_mut()
                .and_then(Timer::collect)
                .map(|ms| (ms * 1e6).round() as u64);
            if i >= 5 {
                samples.push((cpu_ns, gpu_ns));
            }
        }
        if timed {
            println!("{}", json!({"case":label,"size":size,"cpu_gpu_ns":samples}));
        }
        output
    }

    fn check(&self, target: &w::Texture, scale: u32, right: u32, green: bool) {
        let buffer = self.device.create_buffer(&w::BufferDescriptor {
            label: None,
            size: 12,
            usage: w::BufferUsages::MAP_READ | w::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        for (i, x) in [15, 23, right].into_iter().enumerate() {
            encoder.copy_texture_to_buffer(
                w::TexelCopyTextureInfo {
                    origin: w::Origin3d {
                        x: x * scale,
                        y: 12 * scale,
                        z: 0,
                    },
                    ..target.as_image_copy()
                },
                w::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: w::TexelCopyBufferLayout {
                        offset: i as u64 * 4,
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
        self.queue.submit([encoder.finish()]);
        let rx = map_readback(&buffer);
        surface::drain(self.device).unwrap();
        map_ready(rx).unwrap();
        let bytes = buffer.get_mapped_range(..).unwrap();
        assert_eq!(&bytes[..4], &[0, 0, 0, 255]);
        assert_eq!(&bytes[8..], &[0, 0, 0, 255]);
        // BGRA sRGB. One red layer, two half-alpha green (ordinary: blue).
        let expected = if green {
            [0, 225, 99, 255]
        } else {
            [225, 0, 99, 255]
        };
        assert!(
            bytes[4..8]
                .iter()
                .zip(expected)
                .all(|(&a, b)| a.abs_diff(b) <= 2),
            "{:?}",
            &bytes[4..8]
        );
    }

    fn scene(
        &mut self,
        scale: u32,
        right: i32,
        mut effects: [(&mut CanvasMaterial<'_>, &Bitmap); 2],
        ordinary: &Bitmap,
    ) {
        let size = [320 * scale, 180 * scale];
        let grid = || Canvas::scaled([0, 0, size[0], size[1]], Some([320, 180]), Scale::Fit);
        let layers = layers(right);
        let mut ledger = CanvasFrame::new(size, 59);
        let expected = match right {
            290 => [103000, 126720],
            291 => [103500, 127104],
            304 => [108000, 133632],
            _ => unreachable!(),
        };
        let target_pixels = expected.map(|n: u64| n * u64::from(scale).pow(2));
        let mut frames = Vec::new();
        let mut refusal = None;
        for (i, (material, _)) in effects.iter_mut().enumerate() {
            let draws = &layers[i];
            let extra = material.word_count() + draws.len() * canvas::Frame::HOOK_WORDS;
            let make = || {
                surface::hud_frame(
                    self.device,
                    self.budgets,
                    draws.len(),
                    grid().texels(draws) + extra,
                )
                .unwrap()
            };
            {
                let (mut alone, _charges) = make();
                assert_eq!(
                    CanvasFrame::new(size, 59).record(material, &mut alone, grid(), draws, &[]),
                    Ok(target_pixels[i])
                );
            }
            let (mut frame, charges) = make();
            match ledger.record(material, &mut frame, grid(), draws, &[]) {
                Ok(pixels) => assert_eq!(pixels, target_pixels[i]),
                Err(reason) => {
                    assert_eq!(i, 1);
                    assert_eq!(reason.quantity, "frame coverage");
                    assert_eq!(reason.requested, (expected[0] + expected[1]) * 16);
                    assert_eq!(reason.allowed, 4 * 1280 * 720);
                    assert_eq!((frame.bytes(), frame.texel_bytes()), (0, 0));
                    frame.view(size, grid(), draws);
                    refusal = Some(reason);
                }
            }
            frames.push((frame, charges));
        }
        let fallback = refusal.is_some();
        assert_eq!(fallback, right != 290);
        let [a, b] = [0, 1].map(|i| surface::hud_upload(self.device, &frames[i].0).unwrap());
        let spark = if fallback { ordinary } else { effects[1].1 };
        let output = self.run(
            size,
            "overlap",
            &[(effects[0].1, &a, 1), (spark, &b, 1)],
            !fallback,
        );
        self.check(&output, scale, right as u32, !fallback);
        println!(
            "{}",
            json!({"size":size,"right":right,"pixel_boxes":target_pixels,"fallback":fallback,"refusal":refusal,"memory":usage(self.budgets)})
        );
        if scale == 1 && !fallback {
            let [a, b] = layers.map(|draws| {
                let (mut frame, charges) = surface::hud_frame(
                    self.device,
                    self.budgets,
                    draws.len(),
                    grid().texels(&draws),
                )
                .unwrap();
                frame.view(size, grid(), &draws);
                (frame, charges)
            });
            let [a, b] = [&a.0, &b.0].map(|f| surface::hud_upload(self.device, f).unwrap());
            let output = self.run(
                size,
                "ordinary",
                &[(ordinary, &a, 1), (ordinary, &b, 1)],
                true,
            );
            self.check(&output, scale, right as u32, false);
        }
    }

    fn install(&self, rom: &Rom<'_>, m: &CanvasMaterial<'_>) -> Bitmap {
        let mut upload =
            surface::Staging::for_bitmap(self.device, self.queue, self.budgets, rom.atlases())
                .unwrap();
        let bitmap = m
            .upload(self.device, |image, pixels| {
                upload.write_level(image, 0, pixels).map(drop)
            })
            .unwrap();
        self.queue.submit([]);
        surface::drain(self.device).unwrap();
        bitmap
    }

    fn tiles(&mut self, material: &mut CanvasMaterial<'_>, bitmap: &Bitmap) {
        let size = [320, 180];
        let grid = || Canvas::new([0, 0, 320, 180], Some(size));
        let mut tiles: Vec<_> = (0..4096)
            .map(|i| canvas::Quad {
                image: canvas::Image::Sprite(1, [1, 1, 1, 1]),
                dst: [5 * (i % 64), 2 * (i / 64), 5, 2],
                rgba: u32::MAX,
                clip: [0, 0, 320, 180],
            })
            .collect();
        let words = material.word_count() + tiles.len() * canvas::Frame::HOOK_WORDS;
        for (label, batches) in [("tiles", 1), ("split", 4096)] {
            let (mut frame, _charges) =
                surface::hud_frame(self.device, self.budgets, tiles.len(), words).unwrap();
            let mut ledger = CanvasFrame::new(size, 59);
            assert_eq!(
                ledger.record(material, &mut frame, grid(), &tiles, &[]),
                Ok(40960)
            );
            // Another view of the same frame shares this allowance. Refuse
            // the first extra quad before it can change the second stream.
            let (mut other, other_charges) = surface::hud_frame(
                self.device,
                self.budgets,
                1,
                material.word_count() + canvas::Frame::HOOK_WORDS,
            )
            .unwrap();
            let view = || Canvas::new([160, 0, 160, 180], None);
            let err = ledger
                .record(material, &mut other, view(), &tiles[..1], &[])
                .unwrap_err();
            assert_eq!(err.quantity, "frame shader draws");
            assert_eq!((err.requested, err.allowed), (4097, 4096));
            assert_eq!((other.bytes(), other.texel_bytes()), (0, 0));
            other.view(size, view(), &tiles[..1]);
            assert_ne!(other.bytes(), 0);
            drop((other, other_charges));
            println!(
                "{}",
                json!({"case":label,"batches":batches,"refusal":err,"memory":usage(self.budgets)})
            );
            let data = surface::hud_upload(self.device, &frame).unwrap();
            self.run(size, label, &[(bitmap, &data, batches)], true);
            for t in tiles.iter_mut().step_by(2) {
                t.clip[3] = 179;
            }
        }
    }

    fn pressure(&mut self, rom: &Rom<'_>, id: &str, m: &mut CanvasMaterial<'_>) {
        let size = [320, 180];
        let grid = || Canvas::scaled([0, 0, 320, 180], Some(size), Scale::Fit);
        let bitmap = self.install(rom, m);
        let mut quad = canvas::Quad {
            image: canvas::Image::Sprite(1, [1, 1, 1, 1]),
            dst: [0, 0, 160, 90],
            rgba: u32::MAX,
            clip: [0, 0, 320, 180],
        };
        let (mut frame, _charges) = surface::hud_frame(
            self.device,
            self.budgets,
            1,
            m.word_count() + canvas::Frame::HOOK_WORDS,
        )
        .unwrap();
        let mut ledger = CanvasFrame::new(size, 59);
        if id == "full" {
            // Eight fragment samples over two possible triangles exhaust
            // the allowance. The six vertices also read seven times each.
            let error = ledger
                .record(m, &mut frame, grid(), &[quad], &[])
                .unwrap_err();
            assert_eq!(error.quantity, "frame samples");
            assert_eq!(error.requested, error.allowed + 42);
            quad.dst[2] -= 1;
        }
        assert_eq!(
            ledger.record(m, &mut frame, grid(), &[quad], &[]),
            Ok(quad.dst[2] as u64 * 90)
        );
        let data = surface::hud_upload(self.device, &frame).unwrap();
        self.run(size, id, &[(&bitmap, &data, 1)], true);
    }
}

#[test]
#[ignore = "requires the Linux software Vulkan profile"]
fn canvas_work_v1() -> std::result::Result<(), String> {
    crate::ax_compile_worker();
    let mut desc = w::InstanceDescriptor::new_without_display_handle();
    desc.backends = w::Backends::VULKAN;
    let instance = w::Instance::new(desc);
    let generation = Generation::default();
    let (adapter, device, queue) =
        surface::select_device(&instance, None, true, true, generation.failure_callback())
            .map_err(|why| format!("unsupported: {why}. Select a software Vulkan CPU adapter."))?;
    let info = adapter.get_info();
    assert_eq!(info.device_type, w::DeviceType::Cpu);
    let budgets = Budgets::new(32 << 20);
    let mut probe = Probe {
        device: &device,
        queue: &queue,
        budgets: &budgets,
        timer: Timer::new(&device, &queue),
    };
    let bytes = fixture();
    println!("{}", json!({"rom":format!("{:x}",Sha256::digest(&bytes))}));
    let mut slot = CartridgeSlot::new(&budgets);
    println!(
        "{}",
        json!({"adapter":info.name,"driver":info.driver_info,"before":usage(&budgets),"cache_bytes":size_of::<CanvasCache<'_>>(),"timestamps":probe.timer.is_some()})
    );
    slot.read_rom(&bytes[..], None).unwrap();
    {
        let rom = slot.installed().unwrap();
        let mut cache = CanvasCache::new(rom);
        let mut prepare = |id: &str, expected| {
            let start = Instant::now();
            let m = cache.prepare(id, &device, &info, FORMAT).unwrap().unwrap();
            let elapsed = start.elapsed().as_nanos();
            assert_eq!(m.status, expected);
            if expected == CacheStatus::Miss {
                println!(
                    "{}",
                    json!({"shader":id,"prepare_ns":elapsed,"memory":usage(&budgets)})
                );
            }
            (m, elapsed)
        };
        let (mut a, _) = prepare("fog", CacheStatus::Miss);
        let (mut b, _) = prepare("spark", CacheStatus::Miss);
        let mut warm = Vec::new();
        for i in 0..105 {
            let (_, ns) = prepare(if i % 2 == 0 { "fog" } else { "spark" }, CacheStatus::Hit);
            if i >= 5 {
                warm.push(ns);
            }
        }
        println!("{}", json!({"hit_ns":warm}));
        let fog = probe.install(rom, &a);
        let spark = probe.install(rom, &b);
        let ordinary = surface::Staging::for_bitmap(&device, &queue, &budgets, rom.atlases())
            .unwrap()
            .install_bitmap(FORMAT, rom.atlases())
            .unwrap();
        let control = play(rom, || {});
        let observed = play(rom, || {
            for scale in [1, 4, 6, 12] {
                for right in [291, 304, 290] {
                    probe.scene(scale, right, [(&mut a, &fog), (&mut b, &spark)], &ordinary);
                }
            }
        });
        assert_eq!(observed, control);
        println!("{}", json!({"confirmed":control.1.tick,"inputs":control.0}));
        probe.tiles(&mut a, &fog);
        assert_eq!((cache.variants(), cache.attempts()), (2, 2));
        for id in ["full", "heavy", "flip", "tint", "pulse", "fade"] {
            let start = Instant::now();
            let mut m = cache.prepare(id, &device, &info, FORMAT).unwrap().unwrap();
            assert_eq!(m.status, CacheStatus::Miss);
            println!(
                "{}",
                json!({"shader":id,"prepare_ns":start.elapsed().as_nanos(),"memory":usage(&budgets)})
            );
            if matches!(id, "full" | "heavy") {
                probe.pressure(rom, id, &mut m);
            }
        }
        let refuse = cache
            .prepare("ninth", &device, &info, FORMAT)
            .err()
            .unwrap();
        assert!(
            refuse
                .reason
                .contains("installed pipeline variants (9 requested, 8 allowed)")
        );
        assert_eq!((cache.variants(), cache.attempts()), (8, 8));
        assert_eq!(
            cache
                .prepare("fog", &device, &info, FORMAT)
                .unwrap()
                .unwrap()
                .status,
            CacheStatus::Hit
        );
    }
    slot.unload();
    println!("{}", json!({"unload":usage(&budgets)}));
    slot.read_rom(&bytes[..], None).unwrap();
    {
        let rom = slot.installed().unwrap();
        let mut cache = CanvasCache::new(rom);
        assert_eq!(
            cache
                .prepare("fog", &device, &info, FORMAT)
                .unwrap()
                .unwrap()
                .status,
            CacheStatus::Miss
        );
        let mut failures = Vec::new();
        for _ in 0..15 {
            let start = Instant::now();
            let error = cache
                .prepare("fog", &device, &info, w::TextureFormat::Rgba8Uint)
                .err()
                .unwrap();
            failures.push(start.elapsed().as_nanos());
            assert_eq!(error.phase, "pipeline");
        }
        let error = cache
            .prepare("spark", &device, &info, FORMAT)
            .err()
            .unwrap();
        assert!(
            error
                .reason
                .contains("pipeline compile attempts (17 requested, 16 allowed)")
        );
        assert_eq!((cache.variants(), cache.attempts()), (1, 16));
        println!(
            "{}",
            json!({"failed_ns":failures,"refusal":error.reason,"memory":usage(&budgets)})
        );
        let mut good = cache
            .prepare("fog", &device, &info, FORMAT)
            .unwrap()
            .unwrap();
        assert_eq!(good.status, CacheStatus::Hit);
        probe.pressure(rom, "recovered", &mut good);
    }
    slot.unload();
    let next = cartridge(&[hook("fog", IDENTITY)], 1.0);
    slot.read_rom(&next[..], None).unwrap();
    {
        let mut fresh = CanvasCache::new(slot.installed().unwrap());
        assert_eq!(
            fresh
                .prepare("fog", &device, &info, FORMAT)
                .unwrap()
                .unwrap()
                .status,
            CacheStatus::Miss
        );
    }
    slot.unload();
    surface::drain(&device).unwrap();
    for pool in [
        Pool::Resident,
        Pool::Temporary,
        Pool::PlannedGraphics,
        Pool::Display,
    ] {
        assert_eq!(budgets.usage(pool).live, 0);
    }
    println!("{}", json!({"after":usage(&budgets)}));
    assert!(!generation.0.load(Ordering::SeqCst));
    Ok(())
}
