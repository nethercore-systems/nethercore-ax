//! Explicit, fixed-source hardware qualification. No path from a Game or CLI.
mod workload;
use super::*;
use crate::CartridgeSlot;
use ax_core::cartridge::{
    export,
    shader::{CacheStatus, CanvasCache, CanvasFrame, CanvasMaterial},
};
use std::fs;

const FORMAT: w::TextureFormat = w::TextureFormat::Bgra8UnormSrgb;
const VERTEX: &str = "fn canvas_vertex(v: Canvas) -> Canvas {
    var o = v;
    o.position.x = 0.25 + 0.75*v.position.x;
    o.uv.x = 1.0-v.uv.x;
    return o;
}";
const FRAGMENT: &str = "fn canvas_fragment(v: Canvas) -> vec4f {
    let a = ax_param_sheet(vec2f(0.0)).a;
    if a == ax_param_alpha() && ax_time() == 0.5 {
        return v.color * ax_param_tint();
    }
    return vec4f(0,0,1,1);
}";

const IDENTITY: &str = "fn canvas_fragment(v: Canvas) -> vec4f { return v.color; }";
const RED: &str = "1.0,0.0";

struct Hook<'a> {
    name: &'a str,
    source: &'a str,
    tint: &'a str,
    sheet: u32,
    extra: &'a str,
}

fn hook<'a>(name: &'a str, source: &'a str) -> Hook<'a> {
    Hook {
        name,
        source,
        tint: RED,
        sheet: 17,
        extra: "",
    }
}

fn cartridge(shaders: &[Hook<'_>], alpha: f32) -> Vec<u8> {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    for name in ["main.luau", "mesh.json"] {
        fs::copy(Path::new("examples/frames").join(name), dir.join(name)).unwrap();
    }
    fs::copy("examples/pickup/riders.png", dir.join("sheet.png")).unwrap();
    let mut config = fs::read_to_string("examples/frames/ax.toml").unwrap();
    config.push_str("\n[atlases]\n17=\"sheet.png\"\n");
    if shaders.iter().any(|s| s.sheet == 18) {
        let mut image =
            oxiarc_png::Encoder::new(fs::File::create(dir.join("alternate.png")).unwrap(), 1, 1);
        image.set_color(oxiarc_png::ColorType::Rgba);
        let mut writer = image.write_header().unwrap();
        writer
            .write_image_data(&[255, 255, 255, if alpha == 0.0 { 255 } else { 0 }])
            .unwrap();
        writer.finish().unwrap();
        config.push_str("18='alternate.png'\n");
    }
    for Hook {
        name,
        source,
        tint,
        sheet,
        extra,
    } in shaders
    {
        config.push_str(&format!("\n[shaders.{name}]\nfile=\"{name}.toml\"\n"));
        fs::write(
            dir.join(format!("{name}.toml")),
            format!(
                r#"version=1
domain="canvas"
source="""
{source}
"""
[parameters]
alpha={{default={{scalar={alpha:?}}}}}
ignored={{default={{texture2d=17}}}}
sheet={{default={{texture2d={sheet}}}}}
tint={{default={{color=[{tint},0.0,1.0]}}}}
{extra}
"#
            ),
        )
        .unwrap();
    }
    fs::write(dir.join("ax.toml"), config).unwrap();
    export::build(dir).unwrap().bytes().to_vec()
}

fn sample(
    device: &w::Device,
    queue: &w::Queue,
    budgets: &Budgets,
    bitmap: &Bitmap,
    material: Option<&mut CanvasMaterial<'_>>,
    reduced: bool,
    quad: canvas::Quad,
) -> Vec<[u8; 4]> {
    let size = [64, 16];
    let target = [0, 0, 64, 16];
    let display = if reduced { [0, 0, 129, 35] } else { target };
    let grid = Canvas::scaled(display, Some([16, 4]), Scale::Fit).on_target(display, target);
    let draws = [quad];
    let extra = material
        .as_ref()
        .map_or(0, |m| m.word_count() + canvas::Frame::HOOK_WORDS);
    let (mut frame, _charges) =
        surface::hud_frame(device, budgets, 1, grid.texels(&draws) + extra).unwrap();
    if let Some(material) = material {
        CanvasFrame::new(size, i32::from(crate::TICK_HZ / 2) - 1)
            .record(material, &mut frame, grid, &draws, &[])
            .unwrap();
    } else {
        frame.view(size, grid, &draws);
    }
    let data = surface::hud_upload(device, &frame).unwrap();
    let output = texture(device, size, FORMAT, U::RENDER_ATTACHMENT | U::COPY_SRC);
    let buffer = device.create_buffer(&w::BufferDescriptor {
        label: None,
        size: 64 * 16 * 4,
        usage: w::BufferUsages::MAP_READ | w::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    assert_eq!(
        bitmap.draw(
            device,
            &mut encoder,
            &output.create_view(&Default::default()),
            &data
        ),
        1
    );
    encoder.copy_texture_to_buffer(
        output.as_image_copy(),
        w::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: w::TexelCopyBufferLayout {
                bytes_per_row: Some(256),
                ..Default::default()
            },
        },
        output.size(),
    );
    queue.submit([encoder.finish()]);
    let rx = map_readback(&buffer);
    surface::drain(device).unwrap();
    map_ready(rx).unwrap();
    buffer
        .get_mapped_range(..)
        .unwrap()
        .chunks_exact(4)
        .map(|p| [p[2], p[1], p[0], p[3]])
        .collect()
}

#[test]
#[ignore = "requires the Linux software Vulkan profile"]
fn software_vulkan() -> std::result::Result<(), String> {
    let mut desc = w::InstanceDescriptor::new_without_display_handle();
    desc.backends = w::Backends::VULKAN;
    let instance = w::Instance::new(desc);
    let generation = Generation::default();
    let (adapter, device, queue) =
        surface::select_device(&instance, None, false, true, generation.failure_callback())
            .map_err(|why| format!("unsupported: {why}. Select a software Vulkan CPU adapter."))?;
    let info = adapter.get_info();
    assert_eq!(info.device_type, w::DeviceType::Cpu);
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    let mut statuses = vec![];
    let sprite = canvas::Quad {
        image: canvas::Image::Sprite(1, [1, 1, 2, 1]),
        dst: [0, 0, 16, 4],
        rgba: u32::MAX,
        clip: [1, 0, 15, 4],
    };
    // Exercise both inline cuts and the backing lookup with a clipped glyph.
    let label = canvas::Quad {
        image: canvas::Image::Glyph(canvas::LABEL_FONT, 'A' as u32),
        dst: [-3, -1, 20, 5],
        ..sprite
    };
    let mut draws = 0;
    let mut draw = |rom: &Rom<'_>, mut material: Option<CanvasMaterial<'_>>, reduced, quad| {
        draws += 1;
        let mut upload = surface::Staging::for_bitmap(&device, &queue, &b, rom.atlases()).unwrap();
        let bitmap = match &material {
            None => upload.bitmap(FORMAT, rom.atlases()).unwrap(),
            Some(m) => m
                .upload(&device, |image, pixels| {
                    upload.write_level(image, 0, pixels).map(drop)
                })
                .unwrap(),
        };
        sample(
            &device,
            &queue,
            &b,
            &bitmap,
            material.as_mut(),
            reduced,
            quad,
        )
    };
    let bytes = cartridge(&[hook("pulse", IDENTITY)], 0.0);
    slot.read_rom(&bytes[..], None).unwrap();
    let alpha = f32::from(slot.installed().unwrap().atlases().next().unwrap().pixels[3]) / 255.;
    let bytes = cartridge(
        &[
            hook("pulse", IDENTITY),
            hook("red", FRAGMENT),
            Hook {
                tint: "0.0,1.0",
                ..hook("green", FRAGMENT)
            },
            Hook {
                sheet: 18,
                ..hook("other", FRAGMENT)
            },
            hook("flip", VERTEX),
        ],
        alpha,
    );
    slot.read_rom(&bytes[..], None).unwrap();
    let rom = slot.installed().unwrap();
    let mut cache = CanvasCache::new(rom);
    for (reduced, quad) in [
        (false, sprite),
        (true, sprite),
        (false, label),
        (true, label),
    ] {
        let base = draw(rom, None, reduced, quad);
        assert!(base.iter().any(|p| p[3] == 255));
        let material = cache
            .prepare("pulse", &device, &info, FORMAT)
            .unwrap()
            .unwrap();
        statuses.push(material.status);
        assert_eq!(draw(rom, Some(material), reduced, quad), base);
    }
    // Installed code cannot bypass the current source and workspace
    // checks. A denied hit must neither submit nor spend a compile.
    {
        let _full = b
            .reserve(Pool::Temporary, b.remaining(Pool::Temporary))
            .unwrap();
        let error = cache
            .prepare("pulse", &device, &info, FORMAT)
            .err()
            .unwrap();
        assert_eq!(error.phase, "workspace");
        assert_eq!((cache.attempts(), cache.variants()), (1, 1));
    }
    let failure = cache
        .prepare("pulse", &device, &info, w::TextureFormat::Rgba8Uint)
        .err()
        .expect("integer target is incompatible");
    assert_eq!(failure.phase, "pipeline");
    println!("{failure}");
    println!("{}", serde_json::to_string(&failure).unwrap());
    let restored = cache
        .prepare("pulse", &device, &info, FORMAT)
        .unwrap()
        .unwrap();
    assert_eq!(restored.status, CacheStatus::Hit);
    assert_eq!(
        draw(rom, Some(restored), false, sprite),
        draw(rom, None, false, sprite)
    );
    for (id, expected) in [
        ("red", [255, 0, 0, 255]),
        ("green", [0, 255, 0, 255]),
        ("other", [0, 0, 255, 255]),
        ("flip", [128, 128, 128, 255]),
    ] {
        let mat = cache.prepare(id, &device, &info, FORMAT).unwrap().unwrap();
        statuses.push(mat.status);
        let pixels = draw(rom, Some(mat), true, sprite);
        let row = &pixels[8 * 64..9 * 64];
        assert_eq!(row[20], expected);
        assert_eq!((row[0], row[63]), ([0; 4], [0; 4]));
        if id == "flip" {
            assert_eq!(row[8], [0; 4]);
            assert_eq!(row[55], [255; 4]);
        }
    }
    use CacheStatus::*;
    // A new device must not receive the last device's cached object.
    let (_, other, _) =
        surface::select_device(&instance, None, false, true, generation.failure_callback())
            .unwrap();
    let rebuilt = cache
        .prepare("pulse", &other, &info, FORMAT)
        .unwrap()
        .unwrap();
    statuses.push(rebuilt.status);
    assert_eq!(
        statuses,
        [Miss, Hit, Hit, Hit, Miss, Hit, Hit, Miss, Replaced]
    );
    assert!(!generation.0.load(Ordering::SeqCst));
    println!(
        "{}",
        json!({"adapter":info.name,"driver":info.driver_info,"format":format!("{FORMAT:?}"),"cache":statuses,"recovered":true,"draws_checked":draws})
    );
    Ok(())
}
