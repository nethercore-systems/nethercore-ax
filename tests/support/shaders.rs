use super::{Delivery, Game, context, frame};
use ax_core::cartridge::{
    budget::{Budgets, CartridgeSlot, Pool},
    export, inspect_mesh,
    shader::{Domain, Value},
};
use std::fs;

const CONFIG: &str = r#"
contract=1
entry="main.luau"
[modes]
race=[[2]]
[atlases]
17="hud.png"
[shaders.pulse]
file="pulse.toml"
"#;
const DEFINITION: &str = r#"
version=1
domain="canvas"
source="""
fn pulse(x: f32) -> f32 { return x; }
"""
[parameters]
gain={default={scalar=0.25},min=0,max=1,label="Intensity"}
origin={default={vec2=[1.0,2.0]}}
axis={default={vec3=[1.0,0.0,0.0]}}
bounds={default={vec4=[0.0,0.0,8.0,8.0]}}
tint={default={color=[1.0,0.5,0.0,1.0]}}
steps={default={integer=8},min=1,max=32}
lit={default={bool=true}}
sheet={default={texture2d=17}}
"#;
const DRAW: &str = r#"
local m = ax.shader("pulse")
local a,b = m.instance(),m.instance()
local gain = m.parameter("gain")
assert(gain.kind=="scalar" and gain.default==0.25 and gain==m.parameter("gain"))
assert(a.get(gain)==0.25)
a.set(gain,0.5)
m.set(gain,1)
assert(a.get(gain)==0.5 and b.get(gain)==1 and m.get(gain)==1)
a.set(gain,nil)
assert(a.get(gain)==1)
local lit=m.parameter("lit")
a.set(lit,false)
assert(a.get(lit)==false and b.get(lit))
local sheet=m.parameter("sheet")
b.set(sheet,17)
assert(b.get(sheet)==17)
local tint=m.parameter("tint")
local v={0.5,0.0,0.0,1.0}
a.set(tint,v)
v[1]=0
assert(a.get(tint)[1]==0.5 and b.get(tint)[1]==1)
assert(m.get(m.parameter("origin"))[2]==2 and m.get(m.parameter("axis"))[1]==1)
assert(m.get(m.parameter("bounds"))[3]==8 and m.get(m.parameter("steps"))==8)
"#;
fn project() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    fs::copy("examples/pickup/riders.png", dir.join("hud.png")).unwrap();
    fs::write(dir.join("ax.toml"), CONFIG).unwrap();
    fs::write(dir.join("pulse.toml"), DEFINITION).unwrap();
    script(dir, DRAW);
    root
}
fn script(dir: &std::path::Path, body: &str) {
    fs::write(dir.join("main.luau"),format!("local function noop() end\nreturn {{init=noop,update=noop,draw=function()\n{body}\nend}}")).unwrap();
}

#[test]
fn round_trip() {
    let ctx = context(7);
    let root = project();
    let cart = export::build(root.path()).unwrap();
    let report = cart.report();
    let inspect = inspect_mesh(cart.bytes(), |_| {}).unwrap();
    let block = &inspect["shader_block"];
    assert_eq!(block["stored"], report.shader_stored);
    assert_eq!(block["decoded"], report.shader_bytes);
    assert_eq!(block["assets"][0]["parameters"][2]["label"], "Intensity");
    assert!(report.to_string().contains("shaders (source"));
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    slot.read_rom(cart.bytes(), None).unwrap();
    assert_eq!(report.resident_bytes(), b.usage(Pool::Resident).live);
    let rom = slot.installed().unwrap();
    assert_eq!(rom.envelope_version(), 13);
    let s = rom.shaders().next().unwrap();
    assert_eq!((s.domain, s.version, s.id), (Domain::Canvas, 1, "pulse"));
    assert!(s.source.starts_with("fn pulse"));
    let p = s.parameter("gain").unwrap();
    assert_eq!(
        (p.min, p.max, p.default),
        (Some(0.), Some(1.), Value::Scalar(0.25))
    );
    assert!(p.check(Value::Integer(1), |_| true).is_err());
    let mut game = Game::from_rom(rom, &ctx, Delivery::Live).unwrap();
    slot.unload();
    assert_eq!(b.usage(Pool::Resident).live, report.shader_bytes);
    for _ in 0..2 {
        game.draw(&[Some(1)]).unwrap();
    }
    drop(game);
    assert_eq!(b.usage(Pool::Resident).live, 0);
}

#[test]
fn refuse_and_recover() {
    let root = project();
    let dir = root.path();
    let cart = export::build(dir).unwrap();
    for (from, to, why) in [
        ("version=1", "version=2", "version 2"),
        ("scalar=0.25", "scalar=2.0", "gain"),
        ("scalar=0.25", "scalar=inf", "gain"),
        ("texture2d=17", "texture2d=18", "sheet"),
        ("integer=8", "integer=0", "steps"),
        ("gain=", "Bad=", "name"),
        ("lit=", "gain=", "gain"),
        ("bool=true", "bool=2", "pulse"),
        ("vec2=[1.0,2.0]", "vec2=[1.0,2.0,nan]", "origin"),
        ("vec3=[1.0,0.0,0.0]", "vec3=[1.0,0.0,0.0,1.0]", "axis"),
        (
            "vec4=[0.0,0.0,8.0,8.0]",
            "vec4=[0.0,0.0,8.0,8.0,false]",
            "bounds",
        ),
        (
            "color=[1.0,0.5,0.0,1.0]",
            "color=[1.0,0.5,0.0,1.0,2.0]",
            "tint",
        ),
        ("vec2=[1.0,2.0]", "vec2=[1.0]", "origin"),
    ] {
        fs::write(dir.join("pulse.toml"), DEFINITION.replace(from, to)).unwrap();
        let error = export::build(dir).err().expect(to);
        assert!(error.contains(why), "{to}: {error}");
    }
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    slot.read_rom(cart.bytes(), None).unwrap();
    let live = b.usage(Pool::Resident).live;
    for (offset, word, reason) in [
        (0, u32::MAX, "texture"),
        (4, 18, "texture"),
        (12, 0, "directory"),
        (25, 2, "version 2"),
    ] {
        let mut bad = cart.bytes().to_vec();
        let at = frame::script_end(&bad) + 4;
        frame::edit(&mut bad, at, |raw| {
            raw[offset..offset + 4].copy_from_slice(&word.to_le_bytes())
        });
        let e = slot.read_rom(&bad[..], None).unwrap_err();
        assert!(e.to_string().contains(reason), "{offset}: {e}");
        assert_eq!(b.usage(Pool::Resident).live, live);
        assert_eq!(slot.installed().unwrap().shaders().count(), 1);
        slot.read_rom(cart.bytes(), None).unwrap();
    }
    for (needle, word, why) in [
        (&b"Intensity"[..], f32::NAN.to_bits(), "gain"),
        (&b"Intensity"[..], 2f32.to_bits(), "gain"),
    ] {
        let mut bad = cart.bytes().to_vec();
        let at = frame::script_end(&bad) + 4;
        frame::edit(&mut bad, at, |raw| {
            let pos = raw
                .windows(needle.len())
                .position(|part| part == needle)
                .unwrap();
            raw[pos - 4..pos].copy_from_slice(&word.to_le_bytes());
        });
        assert!(
            slot.read_rom(&bad[..], None)
                .unwrap_err()
                .to_string()
                .contains(why)
        );
    }
    slot.unload();
    let _hold = b
        .reserve(Pool::Resident, b.remaining(Pool::Resident) - live + 1)
        .unwrap();
    assert!(slot.read_rom(cart.bytes(), None).is_err());
}

#[test]
fn shader_ids_share_the_asset_namespace_on_load() {
    let root = project();
    let dir = root.path();
    fs::copy("examples/pickup/mesh.json", dir.join("mesh.json")).unwrap();
    let config = CONFIG.replace("[modes]", "mesh='token'\n[modes]");
    fs::write(
        dir.join("ax.toml"),
        config.replace("[shaders.pulse]", "[shaders.token]"),
    )
    .unwrap();
    assert!(export::build(dir).err().unwrap().contains("conflicts"));
    fs::write(dir.join("ax.toml"), config).unwrap();
    let cart = export::build(dir).unwrap();
    let mut bad = cart.bytes().to_vec();
    let at = frame::script_end(&bad) + 4;
    frame::edit(&mut bad, at, |raw| {
        let pos = raw.windows(5).position(|s| s == b"pulse").unwrap();
        raw[pos..pos + 5].copy_from_slice(b"token");
    });
    let budgets = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&budgets);
    slot.read_rom(cart.bytes(), None).unwrap();
    let error = slot.read_rom(bad.as_slice(), None).unwrap_err();
    assert!(error.to_string().contains("shader ID token"), "{error}");
    assert_eq!(
        slot.installed().unwrap().shaders().next().unwrap().id,
        "pulse"
    );
    assert_eq!(
        budgets.usage(Pool::Resident).live,
        cart.report().resident_bytes()
    );
    slot.read_rom(cart.bytes(), None).unwrap();
}

#[test]
fn replacement_uses_its_own_declarations() {
    let ctx = context(7);
    let root = project();
    let dir = root.path();
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    let first = export::build(dir).unwrap();
    slot.read_rom(first.bytes(), None).unwrap();
    let mut old = Game::from_rom(slot.installed().unwrap(), &ctx, Delivery::Live).unwrap();
    fs::write(
        dir.join("pulse.toml"),
        DEFINITION.replace("scalar=0.25", "scalar=0.125"),
    )
    .unwrap();
    script(dir, &DRAW.replace("0.25", "0.125"));
    let next = export::build(dir).unwrap();
    slot.read_rom(next.bytes(), None).unwrap();
    let mut current = Game::from_rom(slot.installed().unwrap(), &ctx, Delivery::Live).unwrap();
    old.draw(&[Some(1)]).unwrap();
    current.draw(&[Some(1)]).unwrap();
    drop((old, current));
    assert_eq!(b.usage(Pool::Resident).live, next.report().resident_bytes());
    slot.unload();
    assert_eq!(b.usage(Pool::Resident).live, 0);
}

#[test]
fn invalid_draw_inputs() {
    let ctx = context(7);
    let root = project();
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    for line in [
        "a.set(table.clone(gain),0.5)",
        "a.set(gain,false)",
        "a.set(gain,2)",
        "a.set(sheet,18)",
        "a.set(tint,{1,2,3})",
        "m.parameter('missing')",
        "ax.shader('pulse').set(gain,1)",
        "a.set(m.parameter('steps'),1.5)",
    ] {
        script(root.path(), &format!("{DRAW}\n{line}"));
        let cart = export::build(root.path()).unwrap();
        slot.read_rom(cart.bytes(), None).unwrap();
        let mut game = Game::from_rom(slot.installed().unwrap(), &ctx, Delivery::Live).unwrap();
        assert!(game.draw(&[Some(1)]).is_err(), "{line}");
    }
}
