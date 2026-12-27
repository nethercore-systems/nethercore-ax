use super::*;
use ax_core::{
    cartridge::budget::{Budgets, CartridgeSlot, Pool},
    game::{Context, Delivery, Game},
};

const MAIN: &str = "--@import a left\n--@import b right\n--@import shared counter\nassert(a == 1 and b == 2 and shared() == 3)\n";
const SIDE: &str = "--@module game 1\n--@import nextValue counter\nreturn nextValue()";
const COUNTER: &str = "--@module game 1\n--!strict\nassert(not editor_clock and not project and not io and not os and not debug)\nlocal n: number = 0\nreturn function(): number n += 1 return n end -- once";

#[test]
fn idiomatic_game() {
    let prefix = r#"--!strict
--[=[
--@import fake missing
--!native
]=]
type Box<T> = {value: T}
local function box<T>(x: T): Box<typeof(x)> return {value=x} end
local counter = box(0b10)
function counter:add(n: number)
    for i = 1, n do
        if i == 2 then continue end
        self.value += 0x1
    end
end
counter:add(3)
local text = [==[require('absent')
--@module editor 1
--@import fake missing]==] -- trailing comment isn't an import
assert(text == "require('absent')\n--@module editor 1\n--@import fake missing")
local points = if (counter.value :: number) == 4 then 3_0e-1 else 0
assert(`{counter.value} at 100%: {points}` == string.format("%d at 100%%: %d", 4, points))
"#;
    let entry = format!(
        "{prefix}{}",
        ENTRY.replace("score[slot] += 1", "score[slot] += points")
    );
    let c = Case::with_project("idiomatic", PROJECT, &entry);
    let console = hash(CONSOLE);
    assert_eq!(c.run("typed", "4", BOTH, 0)["result"], score(3, 0));
    c.export(PROJECT, &entry.replace("3_0e-1", "5_0e-1"));
    assert_eq!(c.run("edited", "4", BOTH, 0)["result"], score(5, 0));
    assert_eq!(hash(CONSOLE), console);
}

#[test]
fn directive_prefixes_are_verbatim_comments() {
    let entry = format!(
        "--@important keep this note\r\n--@moduleName pickup\n--@imports are handled elsewhere\n{ENTRY}"
    );
    let c = Case::with_project("directive-prefixes", PROJECT, &entry);
    let budgets = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&budgets);
    slot.read_rom(fs::File::open(c.cwd.join("game.axrom")).unwrap(), None)
        .unwrap();
    assert_eq!(slot.installed().unwrap().source(), entry);
    assert_eq!(c.run("comments", "4", BOTH, 0)["result"], score(1, 0));
}

#[test]
fn import_errors_point_to_the_declaration() {
    let c = Case::new("import-errors");
    let cart = c.cwd.join("game.axrom");
    let before = hash(&cart);
    c.put("ax.toml", PROJECT);
    c.put("mesh.json", MESH);
    c.put(
        "main.luau",
        format!("--@import face face\nassert(face == 7)\n{ENTRY}"),
    );
    c.put("tally.luau", "--@module game 1\nreturn 7");
    let export = || export_command().arg(&c.cwd).arg(&cart).output().unwrap();
    for directive in [
        "--@import end tally",
        "--@import require tally",
        "--@import class tally",
        "--@import a,b tally",
        "--@import ... tally",
        "--@import 2points tally",
        "--@import score.total tally",
        "--@import points Tally",
        "--@import end tally\nreturn end",
        "--@import require tally\nreturn require",
        "--@import class tally\nreturn class",
        "--@module game 1",
        "--@module game 2",
        "--@import",
        "--@import points tally extra",
    ] {
        c.put("face.luau", format!("--@module game 1\n{directive}"));
        let out = export();
        let err = String::from_utf8_lossy(&out.stderr);
        println!("{directive}: {err}");
        if directive == "--@import a,b tally" {
            assert!(err.contains("invalid import binding"), "{err}");
        } else if directive == "--@import points Tally" {
            assert!(err.contains("import ID"), "{err}");
        }
        assert!(
            !out.status.success() && err.contains("main -> face") && err.contains("face.luau:2:"),
            "{err}"
        );
        assert_eq!(hash(&cart), before);
    }
    c.put(
        "face.luau",
        "--@module game 1\n--@import _points2 tally\nreturn _points2",
    );
    assert!(export().status.success());
    assert_eq!(c.run("points", "4", BOTH, 0)["result"], score(1, 0));
    // A chunk gets no varargs, even when the linker passes named dependencies.
    let check = "local maybe = ...\nassert(maybe == nil)";
    c.put(
        "main.luau",
        format!("--@import face face\n{check}\nassert(face == 7)\n{ENTRY}"),
    );
    c.put("face.luau", format!("--@module game 1\n{check}\nreturn 7"));
    let out = export();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(c.run("varargs", "4", BOTH, 0)["result"], score(1, 0));
}

#[test]
fn linked_register_errors_point_to_the_import_or_local() {
    let c = Case::new("registers");
    c.put("ax.toml", PROJECT);
    c.put("mesh.json", MESH);
    c.put(
        "main.luau",
        format!("--@import face face\nassert(face == 1)\n{ENTRY}"),
    );
    let cart = c.cwd.join("game.axrom");
    let export = |body: &str| {
        c.put("face.luau", format!("--@module game 1\n{body}return a0"));
        export_command().arg(&c.cwd).arg(&cart).output().unwrap()
    };
    let mut imports = String::new();
    let mut locals = String::new();
    for i in 0..200 {
        c.put(&format!("m{i}.luau"), "--@module game 1\nreturn 1");
        imports.push_str(&format!("--@import a{i} m{i}\n"));
        locals.push_str(&format!("local a{i} = 1\n"));
    }
    c.put("base.luau", "--@module game 1\nreturn 1");
    for (name, good, bad, binding) in [
        (
            "imports",
            &imports,
            format!("{imports}--@import a200 base\n"),
            "a200",
        ),
        (
            "locals",
            &locals,
            format!("--@import unused base\n{locals}"),
            "a199",
        ),
    ] {
        let out = export(good);
        assert!(out.status.success(), "{out:?}");
        let before = hash(&cart);
        let out = export(&bad);
        let err = String::from_utf8_lossy(&out.stderr);
        println!("{name} {before}: {err}");
        assert!(
            !out.status.success()
                && err.contains("main -> face")
                && err.contains("face.luau:202:")
                && err.contains(binding),
            "{err}"
        );
        assert_eq!(hash(&cart), before);
        assert_eq!(c.run(name, "4", BOTH, 0)["result"], score(1, 0));
    }
    // Above 255 Luau reports the whole parameter list, not a named local.
    let before = hash(&cart);
    imports.push_str("-- skip this line when counting bindings\n");
    for i in 200..257 {
        c.put(&format!("m{i}.luau"), "--@module game 1\nreturn 1");
        imports.push_str(&format!("--@import a{i} m{i}\n"));
        if i >= 254 {
            let out = export(&imports);
            let err = String::from_utf8_lossy(&out.stderr);
            let expected = if i == 254 {
                "face.luau:203:"
            } else {
                "face.luau:258:"
            };
            assert!(
                !out.status.success() && err.contains("main -> face") && err.contains(expected),
                "{err}"
            );
            assert_eq!(hash(&cart), before);
        }
    }
}

#[test]
fn linked_game_modules() {
    ax_compile_worker();
    let c = Case::empty("modules");
    fs::create_dir(&c.cwd).unwrap();
    let project = c.root.join("source");
    let file = |name: &str| project.join(format!("{name}.luau"));
    let cart = project.join("out.axrom");
    let export = || {
        export_command()
            .current_dir(&c.cwd)
            .arg(&project)
            .arg(&cart)
            .output()
            .unwrap()
    };
    let moved = c.cwd.join("game.axrom");
    c.put("counter.luau", "error('wrong root')");
    for attempt in 0..2 {
        fs::create_dir(&project).unwrap();
        fs::write(project.join("ax.toml"), PROJECT).unwrap();
        fs::write(project.join("mesh.json"), MESH).unwrap();
        fs::write(
            file("main"),
            format!(
                "{MAIN}{}",
                ENTRY.replace("score[slot] += 1", "score[slot] += shared()")
            ),
        )
        .unwrap();
        for name in ["left", "right"] {
            fs::write(file(name), SIDE).unwrap();
        }
        fs::write(file("counter"), COUNTER).unwrap();
        if attempt == 0 {
            fs::write(file("tool"), "--@module editor 1\nerror('tool-only')").unwrap();
            fs::write(file("unused"), [0, 1]).unwrap();
        }
        let start = Instant::now();
        let out = export();
        assert!(out.status.success(), "{out:?}");
        println!(
            "export {:?} {} {}",
            start.elapsed(),
            hash(&cart),
            String::from_utf8_lossy(&out.stdout)
        );
        if attempt == 0 {
            fs::rename(&cart, &moved).unwrap();
        } else {
            assert_eq!(fs::read(&cart).unwrap(), fs::read(&moved).unwrap());
            for (text, reason) in [
                ("--@module game 1\n--@import x absent", "counter -> absent"),
                (
                    "--@module game 1\n--@import x left",
                    "counter -> left: cycle",
                ),
                (
                    "--@module game 1\n--@import x left\n--@import x right",
                    "ambiguous",
                ),
                ("--@module editor 1\nerror('tool-only')", "game"),
                (
                    "--@module game 1\n--@import x left\n--@import y left",
                    "ambiguous",
                ),
                ("return 1", "revision"),
                ("--@module game 2\nerror('incompatible')", "revision"),
                ("--@module game 1\n--@import x ../outside", "ID"),
                (
                    "--@module game 1\nreturn require('tool')",
                    "counter.luau:2: Game reserves require",
                ),
                (
                    "--@module game 1\r\nlocal path={1,2}\r\nfor _,i in path do end",
                    "counter.luau:3: Game supports ordered arrays with for i, value in ipairs(items) do",
                ),
                ("--@module game 1\n--!native\nreturn 1", "counter.luau:2:"),
                (
                    "--@module game 1\ntype A = typeof(`{ipairs}`)",
                    "counter.luau:2:",
                ),
                (
                    "--@module game 1\ntype A = typeof(`id {2^3}`)",
                    "counter.luau:2:",
                ),
                (
                    "--@module game 1\ntype F = () -> (number, typeof(#{ipairs}))",
                    "counter.luau:2:",
                ),
                (
                    "--@module game 1\n--[[ok]]\nlocal x = #(2^3)",
                    "counter.luau:3:",
                ),
                ("\x1bLua", "bytecode"),
            ] {
                fs::write(file("counter"), text).unwrap();
                let out = export();
                let err = String::from_utf8_lossy(&out.stderr);
                print!("{err}");
                assert!(
                    !out.status.success()
                        && err.contains("main -> left -> counter")
                        && err.contains(reason),
                    "{err}"
                );
                assert_eq!(hash(&cart), hash(&moved));
            }
            // Fill the former 64 KiB allowance with authored source alone.
            // Generated factories must still run in the moved cartridge.
            let padding = 65536
                - fs::metadata(file("main")).unwrap().len() as usize
                - 2 * SIDE.len()
                - COUNTER.len();
            fs::write(file("counter"), format!("{COUNTER}{}", "x".repeat(padding))).unwrap();
            let over = export();
            assert!(over.status.success(), "{over:?}");
            assert_ne!(hash(&cart), hash(&moved));
            fs::copy(&cart, &moved).unwrap();
            fs::write(file("counter"), "--@module game 1\nerror('only at launch')").unwrap();
            assert!(export().status.success());
            assert_ne!(hash(&cart), hash(&moved));
            fs::rename(&cart, c.root.join("trap.axrom")).unwrap();
        }
        fs::remove_dir_all(&project).unwrap();
    }
    fs::remove_file(c.cwd.join("counter.luau")).unwrap();
    c.put("session.json", SESSION);
    c.put("move.json", SCHEMA);
    c.put("both.bin", script(b"PPHHRRPP"));
    let r = c.run("linked", "4", BOTH, 0);
    assert_eq!(r["result"], score(4, 0));
    println!("Console {}", r["identity"]["player_sha256"]);
    let ctx = Context {
        version: 1,
        mode: "pickup-duel".into(),
        teams: vec![Some(1), Some(2)],
        seed: 2,
        params: [("spawn_distance".into(), 2)].into(),
    };
    let budgets = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&budgets);
    slot.read_rom(fs::File::open(&moved).unwrap(), Some(&ctx))
        .unwrap();
    let rom = slot.installed().unwrap();
    assert!(rom.source().len() > 65536);
    assert_eq!(rom.source().matches(COUNTER).count(), 1);
    assert!(!rom.source().contains("tool-only"));
    // Manifest plus the pickup mesh and the complete expanded entry.
    assert_eq!(
        budgets.usage(Pool::Resident).live,
        35 + 151 + rom.source().len()
    );
    let start = Instant::now();
    let _first = Game::from_rom(rom, &ctx, Delivery::Live).unwrap();
    let _second = Game::from_rom(rom, &ctx, Delivery::Live).unwrap();
    println!(
        "two live Games {:?}; linked bytes {}; result {}",
        start.elapsed(),
        rom.source().len(),
        r["result"]
    );
    slot.unload();
    assert_eq!(budgets.usage(Pool::Resident).live, 0);
    fs::copy(c.root.join("trap.axrom"), &moved).unwrap();
    let trap = c.run("trap", "4", BOTH, 4);
    assert_eq!(trap["phase"], "load");
    assert_eq!(trap["initialized"], false);
}
