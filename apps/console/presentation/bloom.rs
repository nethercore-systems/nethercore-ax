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
    else
        panel(0,150,1,1,-2,hot)
        panel(500,200,1,1,-2,hot)
    end
end
return {init=noop, update=noop, draw=draw}
"#;

#[test]
#[ignore = "requires a Vulkan or DX12 adapter"]
fn launcher_bloom_is_view_local() {
    crate::ax_compile_worker();
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path();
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
    "#,
    )
    .unwrap();
    fs::create_dir(root.join("panel")).unwrap();
    fs::write(
        root.join("panel/mesh.json"),
        r#"{"positions":[[-1,-1,0],[1,-1,0],[1,1,0],[-1,1,0]],"triangles":[[0,1,2],[0,2,3]]}"#,
    )
    .unwrap();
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
    let mut targets = vec![Target::Live(menu.local_player().live)];
    for _ in 0..2 {
        menu.click("bloom", None);
        targets.push(Target::Live(menu.local_player().live));
    }
    menu.click("return", None);
    menu.play(|menu, mut game, _, _| {
        let size = [1001, 607];
        let generation = Generation::default();
        let frame = generation.draw(&mut game, &[Some(1), Some(2)], Screen::new(size), &budgets)?;
        let (_, mut art) = menu.media();
        let mut scene = Scene::offscreen(&mut art, &budgets, generation)?;
        let mut artifacts = vec![];
        // The player chooses a pipeline at window creation. Replay one
        // recording on the same device through those exact selections.
        for target in targets.drain(..) {
            scene.blit = target.blit(&scene.device, scene.format);
            scene.frame(
                &frame,
                size,
                None,
                &mut Proof {
                    check: true,
                    dir: root,
                    artifacts: &mut artifacts,
                },
            )?;
        }
        let [off, on, again] = artifacts.as_slice() else {
            panic!()
        };
        assert_eq!(off["sha256"], again["sha256"]);
        let reference = &off["frame"];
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
            let bytes = fs::read(root.join(asset["path"].as_str().unwrap())).unwrap();
            let check = |x: usize, y: usize, rgb: [u8; 3]| {
                let i = (1001 * y + x) * 4;
                let got = [bytes[i + 2], bytes[i + 1], bytes[i]];
                assert!(
                    got.iter().zip(rgb).all(|(a, b)| a.abs_diff(b) <= 1),
                    "{enabled} {x},{y}: {got:?} vs {rgb:?}"
                );
            };
            let dark = [69, 94, 124];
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
        Ok(false)
    })
    .unwrap();
    assert_eq!(budgets.usage(Pool::Display).live, 0);
}
