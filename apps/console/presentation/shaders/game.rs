//! Exercise Game attachment, one upload and fallback across two local views.
use super::*;
use crate::{Delivery, Game, reserve_views};
use ax_core::game::Context;

const PALETTE: &str = "fn canvas_fragment(v: Canvas) -> vec4f {
    let ink = ax_param_tint();
    return vec4f(select(vec3f(0,1,1),ink.rgb,v.color.r>0.5), ink.a*v.color.a);
}";
const DISK: &str = "fn canvas_fragment(v: Canvas) -> vec4f {
    let d = length(v.uv - vec2f(0.5)) - 0.4;
    return vec4f(1,1,0,1.0-smoothstep(-0.02,0.02,d));
}";
const SHEET: &str = "fn canvas_fragment(v: Canvas) -> vec4f {
    let a = ax_param_sheet(vec2f(0)).a;
    return vec4f(a,0,1.0-a,1);
}";

const DRAW: &str = r#"
local function noop() end
local function draw()
    local view=ax.view("split")
    ax.canvas(320,180)
    local m=ax.shader("palette")
    local ink=m.parameter("tint")
    local a=m.instance()
    local function stamp(x,y,w,h,rgba,sw,effect,clip)
        ax.sprite(1,1,1,sw,1,x,y,w,h,rgba,clip,effect)
    end
    a.set(ink,{0,1,0,1})
    if view.slot==2 then
        -- All four fit in an empty ledger. The first view already spent
        -- some coverage, so the fourth must draw with the normal pipeline.
        local flat=ax.shader("flat")
        for i=1,4 do stamp(0,0,320,180,0xffffffff,1,flat,nil) end
        stamp(4,4,4,4,0xffffffff,1,a,nil)
        stamp(8,4,4,4,0xffff00ff,1,nil,nil)
        return
    end
    stamp(0,0,320,180,0x000000ff,1,nil,nil)
    stamp(4,60,16,8,0xffffffff,2,m,nil)
    stamp(24,60,16,8,0xffffffff,2,a,nil)
    stamp(56,60,16,8,0xffffffff,2,ax.shader("flip"),nil)
    stamp(80,60,16,16,0xffffffff,1,ax.shader("disk"),nil)
    ax.text(1,"88",104,60,0xffffffff,nil,"left",a)
    local clip={12,10,54,44}
    stamp(8,8,32,32,0xffffff80,1,m,clip)
    stamp(24,8,32,32,0xffffff80,1,a,clip)
    stamp(24,8,32,32,0xffffffff,1,ax.shader("disk"),{0,0,0,0})
    m.set(ink,{0,0,1,1})
    a.set(ink,nil)
    stamp(32,20,20,28,0xffffff80,1,a,clip)
    local b=ax.shader("sheet")
    local tex,unused=b.parameter("sheet"),b.parameter("ignored")
    stamp(120,60,16,16,0xffffffff,1,b,nil)
    b.set(unused,18)
    stamp(136,60,16,16,0xffffffff,1,b,nil)
    b.set(tex,18)
    stamp(152,60,16,16,0xffffffff,1,b,nil)
    b.set(tex,nil)
    stamp(168,60,16,16,0xffffffff,1,b,nil)
    stamp(190,60,10,6,0xffff00ff,1,nil,nil)
    stamp(200,60,10,6,0xff00ffff,1,nil,nil)
end
return {init=noop,update=noop,draw=draw}
"#;

#[test]
#[ignore = "requires the Linux software Vulkan profile"]
fn attached_game() {
    crate::ax_compile_worker();
    let root = project(
        &[
            hook("palette", PALETTE),
            hook("flip", VERTEX),
            hook("disk", DISK),
            hook(
                "flat",
                "fn canvas_fragment(v:Canvas)->vec4f {return vec4f(1,0,0,1);}",
            ),
            hook("sheet", SHEET),
            // Declare a second real atlas; this inactive helper gets no pipeline.
            Hook {
                sheet: 18,
                ..hook("helper", "fn helper() {}")
            },
        ],
        0.0,
    );
    fs::write(root.path().join("main.luau"), DRAW).unwrap();
    let cart = export::build(root.path()).unwrap();
    let ctx = Context {
        version: 1,
        mode: "pickup-duel".into(),
        teams: vec![Some(1), Some(2)],
        seed: 2,
        params: [("spawn_distance".into(), 2)].into(),
    };
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    slot.read_rom(cart.bytes(), Some(&ctx)).unwrap();
    let mut game =
        Game::from_rom(slot.installed().unwrap(), &ctx, Delivery::OfflineReplay).unwrap();
    let charge = reserve_views(&b, 2).unwrap();
    let generation = Generation::default();
    let frame = generation.record(-1, game.draw(&[Some(1), Some(2)]).unwrap());
    let (_, mut art) = slot.take_media().unwrap();
    let mut desc = w::InstanceDescriptor::new_without_display_handle();
    desc.backends = w::Backends::VULKAN;
    let instance = w::Instance::new(desc);
    let (mut scene, _) = Scene::open(&instance, None, &mut art, &b, true, generation).unwrap();
    assert_eq!(scene.report["device_type"], "Cpu");
    assert_eq!(scene.report["cpu_artwork"]["atlases_uploaded"], 2);
    let mut artifacts = Vec::new();
    for scale in [1, 2, 1] {
        let size = [640 * scale, 180 * scale];
        scene
            .frame(
                &frame,
                size,
                None,
                &mut Proof {
                    check: true,
                    dir: root.path(),
                    artifacts: &mut artifacts,
                },
            )
            .unwrap();
        let asset = artifacts.last().unwrap();
        let bytes = fs::read(root.path().join(asset["path"].as_str().unwrap())).unwrap();
        let hud = &asset["frame"]["hud"];
        let install = &scene.report["canvas_shaders"];
        println!(
            "{}",
            json!({"size":size,"install":install,"hud":hud,"sha256":asset["sha256"]})
        );
        assert_eq!(install["attempts"], 5);
        assert_eq!(install["variants"], 5);
        assert_eq!(hud["texture_upload"], false);
        assert_eq!(hud["batches"], 14);
        assert_eq!(hud["instance_bytes"], 22 * 52);
        let stats = &hud["effects"];
        assert_eq!(stats["fallback_quads"], 1);
        assert_eq!(stats["first_refusal"]["shader"], "flat");
        assert_eq!(
            stats["first_refusal"]["limit"]["quantity"],
            "frame coverage"
        );
        assert_eq!(scene.format, FORMAT);
        // BGRA readback, top-left origin. RGB is straight display sRGB here
        // because every sample has an opaque background.
        let check = |x: u32, y: u32, rgb: [u8; 3]| {
            let i = 4 * ((y * size[0] + x) * scale) as usize;
            let sample = [bytes[i + 2], bytes[i + 1], bytes[i]];
            assert!(
                sample.iter().zip(rgb).all(|(&a, b)| a.abs_diff(b) <= 2),
                "{x},{y}: {sample:?} vs {rgb:?}"
            );
            assert_eq!(bytes[i + 3], 255);
        };
        let red = [255, 0, 0];
        let green = [0, 255, 0];
        let blue = [0, 0, 255];
        check(6, 62, red);
        check(16, 62, [0, 255, 255]);
        check(26, 62, green);
        check(58, 62, [0; 3]);
        check(62, 62, [128; 3]);
        check(70, 62, [255; 3]);
        check(81, 61, [0; 3]);
        check(88, 68, [255, 255, 0]);
        check(104, 60, green);
        check(11, 10, [0; 3]);
        check(12, 10, [188, 0, 0]);
        check(24, 11, [137, 188, 0]);
        check(33, 22, [99, 137, 188]);
        check(33, 44, [0; 3]);
        check(120, 60, blue);
        check(136, 60, blue);
        check(152, 60, red);
        check(168, 60, blue);
        check(192, 64, [255, 255, 0]);
        check(206, 64, [255, 0, 255]);
        check(340, 60, [255; 3]);
        check(325, 5, green);
        check(329, 5, [255, 255, 0]);
    }
    assert_eq!(artifacts[0]["sha256"], artifacts[2]["sha256"]);
    drop(scene);
    drop((frame, charge, game, art));
    for p in [
        Pool::Resident,
        Pool::Temporary,
        Pool::PlannedGraphics,
        Pool::Display,
    ] {
        assert_eq!(b.usage(p).live, 0);
    }
}
