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
    let plan = block["canvas_admission_bytes"].as_u64().unwrap() as usize;
    assert!((1..=128).contains(&plan));
    assert_eq!(block["resident"], report.shader_bytes + plan);
    assert_eq!(block["assets"][0]["parameters"][2]["label"], "Intensity");
    assert!(report.to_string().contains("shaders (source"));
    assert!(report.to_string().contains(&format!(
        "shader pulse.toml id=pulse original={} compiled=",
        DEFINITION.len()
    )));
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    let pressure = b
        .reserve(
            Pool::Resident,
            b.remaining(Pool::Resident) - report.resident_bytes() + 1,
        )
        .unwrap();
    assert!(
        slot.read_rom(cart.bytes(), None)
            .unwrap_err()
            .to_string()
            .contains("resident budget")
    );
    drop(pressure);
    assert_eq!(b.usage(Pool::Resident).live, 0);
    let fit = b
        .reserve(
            Pool::Resident,
            b.remaining(Pool::Resident) - report.resident_bytes(),
        )
        .unwrap();
    slot.read_rom(cart.bytes(), None).unwrap();
    assert_eq!(b.remaining(Pool::Resident), 0);
    drop(fit);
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
    slot.read_rom(cart.bytes(), None).unwrap();
    let (bank, mut art) = slot.take_media().unwrap();
    drop(bank);
    art.finish_upload();
    assert_eq!(b.usage(Pool::Resident).live, report.shader_bytes);
    drop(art);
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
fn attach_typed_changes_to_ordered_hud_ranges() {
    let ctx = context(7);
    let root = project();
    let dir = root.path();
    fs::write(
        dir.join("ax.toml"),
        format!("{CONFIG}\n[shaders.wash]\nfile='wash.toml'"),
    )
    .unwrap();
    fs::write(
        dir.join("wash.toml"),
        DEFINITION.replace("canvas", "screen"),
    )
    .unwrap();
    script(
        root.path(),
        r#"
        local m = ax.shader("pulse")
        local a = m.instance()
        local lit, gain = m.parameter("lit"), m.parameter("gain")
        local function stamp(effect)
            ax.sprite(1,1,1,1,1,1,1,8,8,0xffffffff,nil,effect)
        end
        stamp(nil)
        m.set(lit, true)
        m.set(gain, 0.25)
        a.set(lit, false)
        stamp(a)
        ax.canvas(320,180)
        m.set(gain, 0.75)
        -- An invalid shader or partial label must leave no rows behind.
        local wash = ax.shader("wash")
        for _, bad in ipairs({table.clone(a), wash}) do
            assert(not pcall(stamp, bad))
            assert(not pcall(ax.text, 2, "Z", 0, 0, 0xffffffff, nil, nil, bad))
        end
        assert(not pcall(ax.text, 2, "Z"..string.char(255), 0, 0, 0xffffffff))
        assert(not pcall(ax.text, 2, "ZY", 2147483647, 0, 0xffffffff))
        ax.text(2, "AB", 0,0,0xffffffff,nil,"left",a)
        ax.text(2, "", 0,0,0xffffffff,nil,nil,m)
        a.set(lit, nil)
        stamp(a)
        m.set(lit, nil)
        m.set(gain, nil)
        stamp(m)
        stamp(nil)
    "#,
    );
    let cart = export::build(root.path()).unwrap();
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    slot.read_rom(cart.bytes(), None).unwrap();
    let mut game = Game::from_rom(slot.installed().unwrap(), &ctx, Delivery::Live).unwrap();
    let views = game.draw(&[Some(1), Some(2)]).unwrap();
    assert_eq!(views.len(), 2);
    for view in &views {
        assert_eq!((view.canvas_start, view.hud.len()), (2, 7));
        let effects = &view.effects;
        let ranges: Vec<_> = effects
            .runs
            .iter()
            .map(|r| (r.shader, r.quads.clone(), r.edits.clone()))
            .collect();
        assert_eq!(
            ranges,
            [
                (0, 1..2, 0..2),
                (0, 2..4, 2..4),
                (0, 4..5, 4..6),
                (0, 5..6, 6..6)
            ]
        );
        assert_eq!(effects.edits.len(), 6);
        assert_ne!(effects.edits[0..2], effects.edits[2..4]);
        assert_ne!(effects.edits[2..4], effects.edits[4..6]);
    }
    assert_eq!(game.draw(&[Some(1), Some(2)]).unwrap(), views);
}

#[test]
fn invalid_draw_inputs() {
    let ctx = context(7);
    let root = project();
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    for line in [
        "ax.sprite(1,1,1,1,1,0,0,1,1,0xffffffff,nil,table.clone(a))",
        "ax.text(2,'A',1,1,0xffffffff,nil,nil,{})",
        "a.set(table.clone(gain),0.5)",
        "a.set(gain,false)",
        "a.set(gain,2)",
        "a.set(sheet,18)",
        "a.set(tint,{1,2,3})",
        "m.parameter('missing')",
        "ax.shader('pulse').set(gain,1)",
        "m.screen('display')",
        "a.set(m.parameter('steps'),1.5)",
    ] {
        script(root.path(), &format!("{DRAW}\n{line}"));
        let cart = export::build(root.path()).unwrap();
        slot.read_rom(cart.bytes(), None).unwrap();
        let mut game = Game::from_rom(slot.installed().unwrap(), &ctx, Delivery::Live).unwrap();
        assert!(game.draw(&[Some(1)]).is_err(), "{line}");
    }
    // Non-Canvas assets can still be reflected, but cannot shade a HUD.
    script(
        root.path(),
        "ax.text(2, 'A', 0, 0, 0xffffffff, nil, nil, ax.shader('pulse'))",
    );
    for domain in ["surface", "screen", "canvas"] {
        fs::write(
            root.path().join("pulse.toml"),
            DEFINITION.replace("canvas", domain),
        )
        .unwrap();
        let cart = export::build(root.path()).unwrap();
        slot.read_rom(cart.bytes(), None).unwrap();
        let mut game = Game::from_rom(slot.installed().unwrap(), &ctx, Delivery::Live).unwrap();
        assert_eq!(
            game.draw(&[Some(1)]).is_ok(),
            domain == "canvas",
            "{domain}"
        );
    }
}

#[test]
fn screen_effects_are_checked_and_frozen_per_view() {
    use ax_core::cartridge::shader::ScreenStage;
    let root = project();
    let ctx = context(7);
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    let set = |source: &str| {
        fs::write(
            root.path().join("pulse.toml"),
            definition(source).replace("domain=\"canvas\"", "domain=\"screen\""),
        )
        .unwrap()
    };
    for (source, why) in [
        (
            "fn screen() -> vec4f { return vec4f(1); }",
            "fn screen(v: Screen)",
        ),
        (
            "fn screen(v: Screen) -> vec4f { return textureLoad(ax_previous, vec2u(0), 0); }",
            "accessors",
        ),
        (
            "fn screen(v: Screen) -> vec4f { var c=vec4f(0); for(var i=0u;i<9u;i++){ c+=ax_input(v.uv); } return c; }",
            "stage samples",
        ),
    ] {
        set(source);
        let issue = export::build(root.path()).err().unwrap();
        assert!(issue.to_string().contains(why), "{issue}");
    }
    set(
        "fn screen(v: Screen) -> vec4f { return mix(ax_input(v.uv), ax_param_sheet(v.uv), ax_param_gain()); }",
    );
    for (body, valid) in [
        ("m.screen('scene')", false),
        ("m.screen('hdr'); ax.view('grid')", false),
        ("m.screen('hdr'); a.screen('hdr')", false),
        ("a.screen('display'); m.screen('display')", false),
        (
            "a.set(g,0.25); a.screen('display'); m.set(g,0.75); m.screen('hdr'); a.set(g,1)",
            true,
        ),
    ] {
        script(
            root.path(),
            &format!(
                "local m=ax.shader('pulse'); local a=m.instance(); local g=m.parameter('gain'); {body}"
            ),
        );
        let cart = export::build(root.path()).unwrap();
        slot.read_rom(cart.bytes(), None).unwrap();
        let mut game = Game::from_rom(slot.installed().unwrap(), &ctx, Delivery::Live).unwrap();
        let result = game.draw(&[Some(1), Some(2)]);
        assert_eq!(result.is_ok(), valid, "{body} {result:?}");
        if let Ok(views) = result {
            assert_eq!(views.len(), 2);
            for v in views {
                let e = &v.effects;
                assert!(e.runs.is_empty());
                assert_eq!(e.screen.len(), 2);
                assert_eq!(e.screen[0].stage, ScreenStage::Display);
                assert_eq!(e.screen[1].stage, ScreenStage::Hdr);
                assert_eq!(e.screen[0].edits, 0..1);
                assert_eq!(e.screen[1].edits, 1..2);
                assert_ne!(e.edits[0], e.edits[1]);
            }
        }
    }
}

#[test]
fn surface_materials_snapshot_once_per_imported_slot() {
    let root = project();
    let dir = root.path();
    fs::create_dir(dir.join("crane")).unwrap();
    fs::copy("examples/winch/crane/mesh.glb", dir.join("crane/mesh.glb")).unwrap();
    fs::write(
        dir.join("ax.toml"),
        format!("{CONFIG}\n[models]\ncrane='crane/mesh.glb'\n"),
    )
    .unwrap();
    let set = |source: &str| {
        fs::write(
            dir.join("pulse.toml"),
            definition(source).replace("domain=\"canvas\"", "domain=\"surface\""),
        )
        .unwrap();
    };
    for (source, why) in [
        (
            "fn surface() -> vec4f { return vec4f(1); }",
            "fn surface(v: Surface)",
        ),
        (
            "fn surface(v: Surface) -> Surface { let raw = ax_data.eye; return v; }",
            "accessors",
        ),
        (
            "fn surface(v: Surface) -> Surface { let raw = frame.eye; return v; }",
            "frame",
        ),
        (
            "fn light(v: Light) -> vec4f {return vec4f(v.standard,1);}",
            "fn light(v: Light) -> vec3f",
        ),
        (
            "fn slope(x:f32)->f32{return fwidth(x);}
             fn light(v:Light)->vec3f{return v.standard * slope(v.normal.x);}",
            "use derivatives in surface",
        ),
        (
            "fn light(v: Light) -> vec3f { return shadow_maps[0]; }",
            "shadow_maps",
        ),
    ] {
        set(source);
        let issue = export::build(dir).err().unwrap();
        assert!(issue.to_string().contains(why), "{issue}");
    }
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    // Light alone cannot read UVs. Preserve the smaller smooth rows.
    set("fn light(v: Light) -> vec3f {return v.standard;}");
    let plain = export::build(dir).unwrap();
    slot.read_rom(plain.bytes(), None).unwrap();
    assert!(slot.installed().unwrap().meshes().all(|m| !m.has_surface()));
    // Short aliases are legal in author code and cannot redirect the
    // engine's unsigned indexing or the fragment input declarations.
    set("alias vec2u = vec2i;
         fn surface(v: Surface) -> Surface {
        var s = v;
        s.albedo = ax_param_sheet(v.uv).rgb;
        s.emission = abs(refract(-v.view, v.normal, 0.67)) * ax_time();
        s.roughness = ax_param_gain() + fwidth(v.uv.x);
        return s;
    }
    fn light(v: Light) -> vec3f {
        return v.standard + v.albedo * saturate(dot(v.normal, v.direction));
    }");
    script(
        dir,
        "
        local m = ax.shader('pulse')
        local a, g = m.instance(), m.parameter('gain')
        local w = {1,0,0,0,1,0,0,0,1,0,0,0}
        local options = {materials = {Ivory = {shader = a, tint = 0xff8800}}}
        m.set(g, 0.5)
        ax.mesh('crane', w, nil, options)
        a.set(g, 0.75)
        ax.model('crane', w, options)
        a.set(g, 1)
        ax.mesh('crane', w)",
    );
    let cart = export::build(dir).unwrap();
    slot.read_rom(cart.bytes(), None).unwrap();
    // Winch supplies TEXCOORD_0 on rigid primitives with no image maps.
    assert!(slot.installed().unwrap().meshes().all(|m| m.has_surface()));
    let mut game = Game::from_rom(slot.installed().unwrap(), &context(7), Delivery::Live).unwrap();
    let views = game.draw(&[Some(1)]).unwrap();
    let v = &views[0];
    assert_eq!(v.effects.surfaces.len(), 2);
    assert_ne!(v.effects.edits[0], v.effects.edits[1]);
    for i in 0..2 {
        let e = &v.effects.surfaces[i];
        assert_eq!(e.edits, i..i + 1);
        let mut found = 0;
        for d in &v.meshes[i * 16..(i + 1) * 16] {
            if let Some(f) = d.factors {
                assert_eq!(f.tint, 0xff8800);
                assert_eq!(d.shader(), Some(i));
                found += 1;
            }
        }
        assert_eq!(found, 3);
    }
    assert!(v.meshes[32..].iter().all(|d| d.shader().is_none()));
}

fn definition(source: &str) -> String {
    DEFINITION.replace("fn pulse(x: f32) -> f32 { return x; }", source)
}

#[test]
fn validate_at_export_and_untrusted_load() {
    let temp = project();
    let root = temp.path();
    let file = root.join("pulse.toml");
    // An asset ID is never evidence of an entry point, even if it looks like one.
    fs::write(
        root.join("ax.toml"),
        CONFIG.replace("[shaders.pulse]", "[shaders.canvas_vertex]"),
    )
    .unwrap();
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    let placeholder = format!("{:256}", "fn pulse() {}");
    fs::write(&file, definition(&placeholder)).unwrap();
    let good = export::build(root).unwrap();
    slot.read_rom(good.bytes(), None).unwrap();
    let live = b.usage(Pool::Resident).live;
    // The name in a comment and the preceding helper must not affect the location.
    let compute = "// fn run() {}\n// note\nfn gain()->f32{return 1.;}\n@compute @workgroup_size(1) fn run() {}";
    let vertex = "// fn run() {}\nfn gain()->f32{return 1.;}\n@vertex fn run() {}";
    let fragment = "// fn run() {}\n@fragment fn run() {\n    return;\n}";
    for (phase, source) in [
        ("admission", compute),
        ("ir", vertex),
        ("admission", fragment),
        ("parse", "fn broken( {"),
        (
            "parse",
            "fn canvas_fragment(v: Canvas) -> vec4f { return missing_tint; }",
        ),
        (
            "parse",
            "fn canvas_fragment(v:Canvas)->vec4f{return textureLoad(ax_atlas, vec2u(0), 0);}",
        ),
        (
            "parse",
            "alias AxVaryings = f32; fn canvas_fragment(v:Canvas)->vec4f{return v.color;}",
        ),
        (
            "parse",
            "const ax_atlas = 1; fn canvas_fragment(v:Canvas)->vec4f{return v.color;}",
        ),
        (
            "parse",
            "struct AxVaryings { value:f32 } fn canvas_fragment(v:Canvas)->vec4f{return v.color;}",
        ),
        (
            "admission",
            "fn ax_texel(){ loop {} } fn canvas_fragment(v:Canvas)->vec4f{return v.color;}",
        ),
        (
            "parse",
            "fn fragment() {} fn canvas_fragment(v: Canvas) -> vec4f { return v.color; }",
        ),
        (
            "parse",
            "fn ax_time()->f32{return 1.;} fn canvas_fragment(v:Canvas)->vec4f{return v.color;}",
        ),
        ("ir", "fn wrong() -> f32 { return; }"),
        (
            "admission",
            "fn mix(a:vec2f,b:vec2f,w:vec2f)->vec2f{return b;} fn canvas_fragment(v:Canvas)->vec4f{return v.color;}",
        ),
        (
            "admission",
            "fn mix(a:f32,b:f32)->f32{return a+b;} fn canvas_fragment(v:Canvas)->vec4f{return v.color;}",
        ),
        (
            "admission",
            "const mix=2u; fn canvas_fragment(v:Canvas)->vec4f{return v.color;}",
        ),
        (
            "admission",
            "struct mix {a:f32} fn canvas_fragment(v:Canvas)->vec4f{return v.color;}",
        ),
        (
            "admission",
            "// built-in in a comment: mix\nalias mix=vec2f; fn canvas_fragment(v:Canvas)->vec4f{return v.color;}",
        ),
        (
            "admission",
            "// uses an atlas\nfn clamp(a:f32,b:f32,c:f32)->f32{return a;} fn canvas_fragment(v:Canvas)->vec4f{return v.color;}",
        ),
        (
            "admission",
            "fn clamp(x:vec2f,l:vec2f,h:vec2f)->vec2f{return x;} fn canvas_fragment(v:Canvas)->vec4f{return v.color;}",
        ),
        (
            "admission",
            "@vertex fn main() -> @builtin(position) vec4f {return vec4f(0);}",
        ),
        ("admission", "fn global() -> u32 { return ax_data[0]; }"),
        ("admission", "override strength: f32 = 1.;"),
        ("admission", "fn write(i: ptr<function, u32>) {*i=1u;}"),
        (
            "admission",
            "fn spin(n:u32) { for (var i=0u; i<n; i++) {} }",
        ),
        (
            "admission",
            "fn spin() { var i=0u; let old=i; for (; old<4u; i++) {} }",
        ),
        ("admission", "fn spin() { var i=0u; while i < 3u {} }"),
        (
            "admission",
            "fn slope(p:vec2f)->vec2f{return dpdx(p);} fn canvas_vertex(v:Canvas)->Canvas{var o=v; o.uv=slope(o.uv); return o;}",
        ),
        (
            "admission",
            "@fragment fn other() -> @location(0) vec4f { return vec4f(1.0); }",
        ),
        ("admission", "@compute @workgroup_size(1) fn run() {}"),
        (
            "admission",
            "@group(0) @binding(1) var tex: texture_2d<f32>;",
        ),
        ("admission", "@group(1) @binding(2) var<uniform> gain: f32;"),
        (
            "admission",
            "@group(1) @binding(2) var<storage,read_write> a: array<f32>; fn put() { a[0]=1.0; }",
        ),
        (
            "admission",
            "@group(1) @binding(2) var<storage,read_write> a: atomic<u32>; fn add() { atomicAdd(&a,1u); }",
        ),
        ("admission", "fn spin() { loop {} }"),
        (
            "admission",
            "fn spin() { for (var i=0u; i<8u; i++) { i=0u; } }",
        ),
        ("admission", "fn spin() { for (var i=0u; i<8u; i+=0u) {} }"),
        (
            "admission",
            "fn spin() { for (var i=0u; i<8u; i++) { for (var j=0u; j<2u; j++) { i=0u; } } }",
        ),
        (
            "admission",
            "fn canvas_fragment(v: Canvas) -> vec4f { discard; }",
        ),
        (
            "admission",
            "fn canvas_vertex(v: Canvas) -> Canvas { var u = v; u.uv = dpdx(u.uv); return u; }",
        ),
        (
            "admission",
            "fn canvas_fragment(v: Canvas) -> vec2f { return v.uv; }",
        ),
    ] {
        assert!(source.len() <= placeholder.len());
        let replacement = format!("{source:256}");
        fs::write(&file, definition(&replacement)).unwrap();
        let err = export::build(root).err().expect(source);
        assert!(
            err.contains(phase) && err.contains("pulse.toml") && err.contains("canvas"),
            "{source}: {err}"
        );
        let project = export::validate(root, None, false).project.unwrap();
        let location = project.issues[0].shader.as_ref().unwrap();
        assert_eq!(location.phase, phase, "{source}");
        assert_eq!(location.coordinate_space, "file", "{source}");
        let line = if let Some((_, stage, line, column)) = [
            (compute, "compute", 4, 32),
            (vertex, "vertex", 3, 12),
            (fragment, "fragment", 2, 14),
        ]
        .into_iter()
        .find(|v| v.0 == source)
        {
            assert_eq!(location.stage, stage);
            assert_eq!(location.entry, "run");
            assert_eq!(location.column, Some(column), "{source}");
            line
        } else if source.starts_with("//") {
            2
        } else {
            1
        };
        assert_eq!(location.line, Some(4 + line), "{source}");
        assert_eq!(location.shader, "canvas_vertex");
        if source.starts_with("const ax_atlas") {
            assert_eq!(location.column, Some(7));
            assert!(location.reason.contains("rename"));
        }
        if source.contains("mix")
            || source.contains("clamp")
            || source.starts_with("fn fragment(")
            || source.starts_with("fn ax_time(")
        {
            assert!(location.reason.contains("rename"), "{source}: {location}");
        }
        if phase == "parse" {
            assert_eq!(location.stage, "module");
            assert_eq!(location.entry, "unknown");
        }
        let mut bad = good.bytes().to_vec();
        let at = frame::script_end(&bad) + 4;
        frame::edit(&mut bad, at, |raw| {
            let pos = raw
                .windows(placeholder.len())
                .position(|s| s == placeholder.as_bytes())
                .unwrap();
            raw[pos..pos + placeholder.len()].copy_from_slice(replacement.as_bytes());
        });
        let err = slot.read_rom(&bad[..], None).unwrap_err();
        assert!(err.to_string().contains(phase), "{source}: {err}");
        let issue = err.shader_issue().unwrap();
        assert_eq!(issue.coordinate_space, "source");
        assert_eq!(issue.line, Some(line));
        assert_eq!(issue.stage, location.stage);
        assert_eq!(issue.entry, location.entry);
        assert_eq!(issue.column, location.column);
        assert_eq!(issue.manifest_sha256, location.manifest_sha256);
        assert_eq!(issue.reason, location.reason);
        assert_eq!(b.usage(Pool::Resident).live, live);
        assert_eq!(
            slot.installed()
                .unwrap()
                .shaders()
                .next()
                .unwrap()
                .source
                .trim(),
            "fn pulse() {}"
        );
        slot.read_rom(good.bytes(), None).unwrap();
    }
}

#[test]
fn maps_the_bad_statement_inside_a_hook() {
    let root = project();
    let def = definition("fn canvas_fragment(v:Canvas) -> vec4f {\n    return;\n}");
    for newline in ["\n", "\r\n"] {
        fs::write(root.path().join("pulse.toml"), def.replace('\n', newline)).unwrap();
        let result = export::validate(root.path(), None, false).project.unwrap();
        let issue = result.issues[0].shader.as_ref().unwrap();
        assert_eq!(issue.phase, "ir");
        assert_eq!(issue.stage, "fragment");
        assert_eq!(issue.entry, "canvas_fragment");
        assert_eq!(issue.location(), "pulse.toml:6:5");
    }
}

#[test]
fn accept_independent_canvas_stages_and_helpers() {
    let temp = project();
    let root = temp.path();
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    let vertex = "fn canvas_vertex(v: Canvas) -> Canvas {
        var o=v; o.uv.x=1.0-o.uv.x; return o;
    }";
    let fragment = "fn noise(p: vec2f) -> f32 {
        var x=0.0;
        for (var i=0u; i<3u; i++) {
            x += fract(sin(dot(p,vec2f(1,2))+f32(i)));
        }
        return x/3.0;
    }
    fn canvas_fragment(v: Canvas) -> vec4f {
        let t=ax_param_sheet(v.uv);
        let d=fwidth(v.uv);
        if ax_param_lit() && ax_param_steps()>0 {
            return v.color * ax_param_tint() + t * noise(d + ax_param_origin()) * ax_param_gain();
        }
        return ax_param_bounds() + vec4f(ax_param_axis(), ax_time());
    }";
    for source in [
        vertex.to_string(),
        fragment.to_string(),
        format!("{vertex}\n{fragment}"),
        format!(
            "// fn mix()\nfn mixer(mix:f32)->f32 {{return mix;}}\nfn fade()->f32 {{return mix(0.0,1.0,mixer(0.5));}}\n{fragment}"
        ),
        format!("alias vec2u = vec2i;\n{fragment}"),
        format!("fn light(x:f32)->f32{{return x;}}\n{fragment}"),
        format!("fn abs(x:f32)->f32{{return x;}}\n{fragment}"),
        "fn mix(a:f32,b:f32)->f32{return a+b;}".to_string(),
    ] {
        fs::write(root.join("pulse.toml"), definition(&source)).unwrap();
        let cart = export::build(root).unwrap();
        slot.read_rom(cart.bytes(), None).unwrap();
        let shader = slot.installed().unwrap().shaders().next().unwrap();
        assert_eq!(shader.source.trim(), source);
    }
}

#[test]
fn active_hook_limits_at_export_and_load() {
    let root = project();
    let file = root.path().join("pulse.toml");
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    let mut boundary = |stage: &str, good: String, over: String, reason: &str| {
        fs::write(&file, &good).unwrap();
        let cart = export::build(root.path()).unwrap();
        slot.read_rom(cart.bytes(), None).unwrap();
        let live = b.usage(Pool::Resident).live;
        fs::write(&file, &over).unwrap();
        assert!(export::build(root.path()).err().unwrap().contains(reason));
        let validation = export::validate(root.path(), None, false).project.unwrap();
        let author = validation.issues[0].shader.as_ref().unwrap();
        assert_eq!(author.stage, stage);
        assert_eq!(author.entry, format!("canvas_{stage}"));
        assert_eq!(author.phase, "admission");
        assert_eq!(author.coordinate_space, "file");
        assert!(author.reason.contains(reason), "{author}");

        // The same declarations are legal for reflection alone. Activate
        // the hook only in the repacked ROM to test the untrusted reader.
        fs::write(&file, over.replace("fn canvas_", "fn helper_")).unwrap();
        let mut bad = export::build(root.path()).unwrap().bytes().to_vec();
        let at = frame::script_end(&bad) + 4;
        frame::edit(&mut bad, at, |raw| {
            let pos = raw.windows(10).position(|s| s == b"fn helper_").unwrap();
            raw[pos..pos + 10].copy_from_slice(b"fn canvas_");
        });
        let error = slot.read_rom(&bad[..], None).unwrap_err();
        let rom = error.shader_issue().unwrap();
        assert_eq!(rom.reason, author.reason);
        assert_eq!(rom.stage, stage);
        assert_eq!(rom.entry, author.entry);
        assert_eq!(rom.coordinate_space, "source");
        assert_eq!(rom.line.map(|n| n + 4), author.line);
        assert_eq!(rom.column, author.column);
        assert_eq!(b.usage(Pool::Resident).live, live);
        assert_eq!(b.usage(Pool::Temporary).live, 0);
        slot.read_rom(cart.bytes(), None).unwrap();
    };
    let identity = definition("fn canvas_fragment(v:Canvas)->vec4f{return v.color;}");
    // The existing mixed declaration uses 64 value bytes and one texture.
    let mut values = identity.clone();
    for i in 0..60 {
        values.push_str(&format!("v{i}={{default={{vec4=[1.0,0.0,0.0,1.0]}}}}\n"));
    }
    boundary(
        "fragment",
        values.clone(),
        values + "extra={default={bool=true}}\n",
        "parameter bytes (1028 requested, 1024 allowed)",
    );
    let mut textures = identity;
    for i in 0..14 {
        textures.push_str(&format!("v{i}={{default={{texture2d=17}}}}\n"));
    }
    boundary(
        "fragment",
        textures.clone(),
        textures + "extra={default={texture2d=17}}\n",
        "texture slots (16 requested, 15 allowed)",
    );
    for (stage, pad) in [("vertex", 2), ("fragment", 6)] {
        let hook = |value: &str| {
            if stage == "vertex" {
                format!(
                    "fn canvas_vertex(v:Canvas)->Canvas {{return Canvas(v.position,v.uv,{value});}}"
                )
            } else {
                format!("fn canvas_fragment(v:Canvas)->vec4f {{return {value};}}")
            }
        };
        // Both nested loop multiplicities and the helper's sample matter.
        let sampled = |value: &str| {
            let helpers = "fn read_one(p:vec2f)->vec4f {return ax_param_sheet(p);}
                fn layer(p:vec2f)->vec4f {
                    var c=vec4f(0.);
                    for(var i=0u;i<2u;i++) {
                        for(var j=0u;j<4u;j++) { c+=read_one(p); }
                    }
                    return c;
                }";
            definition(&format!("{helpers}\n{}", hook(value)))
        };
        boundary(
            stage,
            sampled("layer(v.uv)"),
            sampled("layer(v.uv)+read_one(v.uv)"),
            "stage samples (9 requested, 8 allowed)",
        );
        // 44 iterations at 11 units, with 26 vertex or 22 fragment setup
        // and control units. Each additional abs costs one unit.
        let arithmetic = |n| {
            definition(&format!(
                "fn shade(v:vec4f)->vec4f {{var c=v; for(var i=0u;i<44u;i++){{c=c*0.99;}} return {}c{};}}\n{}",
                "abs(".repeat(n),
                ")".repeat(n),
                hook("shade(v.color)")
            ))
        };
        boundary(
            stage,
            arithmetic(pad),
            arithmetic(pad + 1),
            "stage operations (513 requested, 512 allowed)",
        );
    }
}
