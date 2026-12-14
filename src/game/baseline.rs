//! Test-only observation. No guest hook, registration or dependency on a Luau CLI.
use super::{State, load};
use crate::{
    cartridge::export::document::{Access, Limits, Project},
    game::{Delivery, compiler, draw_tests},
    host::{Editor, Event, HostVm},
};
use mlua::ffi::*;
use serde_json::{Value, json};
use std::{collections::BTreeMap, ffi::CStr, fs, path::Path};

#[path = "classification.rs"]
mod classification;

type Surface = BTreeMap<String, Value>;

fn number(n: f64) -> String {
    if n.is_nan() {
        "nan".into()
    } else {
        n.to_string()
    }
}

// The caller owns a live, quiescent state and a rooted value on top. No __index,
// tostring, or guest iteration. Only ancestors break recursion: aliases expand too.
unsafe fn walk(l: State, path: &str, ancestors: &mut Vec<usize>, rows: &mut Surface) {
    unsafe {
        assert_ne!(lua_checkstack(l, 8), 0);
        let ty = lua_type(l, -1);
        let kind = CStr::from_ptr(lua_typename(l, ty)).to_str().unwrap();
        let mut row = json!({"kind":kind});
        match ty {
            LUA_TFUNCTION => row["signature"] = json!("unknown"),
            LUA_TBOOLEAN => row["value"] = json!(lua_toboolean(l, -1) != 0),
            LUA_TNUMBER => row["value"] = json!(number(lua_tonumber(l, -1))),
            LUA_TVECTOR => {
                let v = lua_tovector(l, -1);
                row["value"] = json!(
                    (0..3)
                        .map(|i| number((*v.add(i)).into()))
                        .collect::<Vec<_>>()
                );
            }
            LUA_TSTRING => {
                let mut len = 0;
                let p = lua_tolstring(l, -1, &mut len);
                // utf8.charpattern is binary, not UTF-8.
                row["bytes"] = json!(std::slice::from_raw_parts(p.cast::<u8>(), len));
            }
            LUA_TTABLE => {
                row["readonly"] = json!(lua_getreadonly(l, -1) != 0);
                let id = lua_topointer(l, -1) as usize;
                if let Some(i) = ancestors.iter().position(|x| *x == id) {
                    row["ancestor"] = json!(i);
                } else {
                    ancestors.push(id);
                    lua_pushnil(l);
                    while lua_next(l, -2) != 0 {
                        assert_eq!(lua_type(l, -2), LUA_TSTRING, "non-name key at {path}");
                        let key = CStr::from_ptr(lua_tostring(l, -2)).to_str().unwrap();
                        assert_eq!(key.len(), lua_objlen(l, -2));
                        assert!(!key.contains('.'));
                        let child = if path == "$" {
                            key.to_owned()
                        } else {
                            format!("{path}.{key}")
                        };
                        walk(l, &child, ancestors, rows);
                        lua_pop(l, 1);
                    }
                    ancestors.pop();
                }
            }
            _ => panic!("unhandled {kind} at {path}"),
        }
        assert!(rows.insert(path.into(), row).is_none(), "duplicate {path}");
    }
}

unsafe fn observe(l: State) -> Surface {
    let mut rows = Surface::new();
    // Same primitive lookup routes even in environments with no string global.
    unsafe {
        walk(l, "$", &mut vec![], &mut rows);
        lua_pushliteral(l, c"");
        lua_pushvector(l, 0., 0., 0.);
        lua_pushnumber(l, 1.);
        lua_pushboolean(l, 1);
        lua_pushnil(l);
        for name in [
            "nil",
            "boolean",
            "number",
            "vector",
            "string",
            "environment",
        ] {
            if lua_getmetatable(l, -1) != 0 {
                walk(l, &format!("@meta.{name}"), &mut vec![], &mut rows);
                lua_pop(l, 1);
            }
            lua_pop(l, 1);
        }
    }
    rows
}

fn raw(source: &str) -> Surface {
    let code = compiler().compile(source).unwrap();
    // Fresh upstream allocator/state, no mlua bootstrap or AX bindings. Compile
    // only this test's constants. Drop closes even on a failed assertion.
    struct Raw(State);
    impl Drop for Raw {
        fn drop(&mut self) {
            unsafe { lua_close(self.0) }
        }
    }
    unsafe {
        let l = luaL_newstate();
        assert!(!l.is_null());
        let _owner = Raw(l);
        luaL_openlibs(l);
        load(l, c"baseline", &code, 0);
        assert_eq!(lua_pcall(l, 0, 1, 0), 0);
        let mut rows = observe(l);
        lua_pushvalue(l, LUA_GLOBALSINDEX);

        let mut globals = Surface::new();
        walk(l, "$", &mut vec![], &mut globals);
        rows.remove("$");
        for (key, value) in globals {
            assert!(rows.insert(key, value).is_none());
        }
        rows
    }
}

// Trusted globals and installed guest environment are rooted, in that order.
// Compare values, not C entry points (distinct closures can share a function).
unsafe fn mismatch(l: State, extra: Option<&'static CStr>) -> Option<&'static CStr> {
    unsafe {
        for name in [c"assert", c"error"].into_iter().chain(extra) {
            lua_rawgetfield(l, -2, name.as_ptr());
            lua_rawgetfield(l, -2, name.as_ptr());
            let same = lua_iscfunction(l, -1) != 0 && lua_rawequal(l, -1, -2) != 0;
            lua_pop(l, 2);
            if !same {
                return Some(name);
            }
        }
        if extra == Some(c"next") {
            // Direct and method calls must use the very same upstream library.
            lua_rawgetfield(l, -2, c"string".as_ptr());
            lua_rawgetfield(l, -2, c"string".as_ptr());
            lua_pushliteral(l, c"");
            let mut same = lua_rawequal(l, -2, -3) != 0;
            if lua_getmetatable(l, -1) != 0 {
                lua_rawgetfield(l, -1, c"__index".as_ptr());
                same &= lua_rawequal(l, -1, -4) != 0;
                lua_pop(l, 2);
            } else {
                same = false;
            }
            lua_pop(l, 3);
            if !same {
                return Some(c"string");
            }
        }
        None
    }
}

fn editor(vm: &HostVm, env: Option<mlua::Table>) -> Result<Surface, &'static CStr> {
    let mut rows = None;
    vm.run(|lua| unsafe {
        let (trusted, guest, extra) = match env {
            Some(handler) => (lua.globals(), handler, None),
            None => (
                lua.named_registry_value::<mlua::Table>("ax.trusted")?,
                lua.globals(),
                Some(c"next"),
            ),
        };
        lua.exec_raw::<()>((trusted, guest), |l| {
            rows = Some(match mismatch(l, extra) {
                Some(name) => Err(name),
                None => Ok(observe(l)),
            });
            lua_settop(l, 0);
        })
    })
    .unwrap();
    rows.unwrap()
}

fn project() -> Project {
    Project::open(
        Path::new("examples/pickup"),
        Limits {
            input_bytes: 65536,
            history_bytes: 65536,
        },
    )
    .unwrap()
}

#[test]
fn inconsistent_common_grant_is_detected() {
    let project = project();
    let (vm, _lease) = project.grant(Access::Read).unwrap();
    editor(&vm, None).unwrap();
    // Still a native function with the expected name and kind, but the wrong value.
    vm.run(|lua| lua.load("assert = error").exec()).unwrap();
    assert_eq!(editor(&vm, None).unwrap_err(), c"assert");
}

#[test]
fn restore_replays_game_rng_not_document_state() {
    let mut game = draw_tests::start(
        r#"
        assert(not editor_clock and not project and not string and not math)
        assert(random_u16 == ax.random_u16)
        return {init=function() end, draw=function() end, update=function()
            ax.finish_match({scores={random_u16(), ax.random_u16()}})
        end}
    "#,
        Delivery::OfflineReplay,
    );
    let project = project();
    let (doc, lease) = project.grant(Access::Read).unwrap();
    let vm = game.vm.as_mut().unwrap();
    let image = vm.save();
    let inputs = [crate::Sample::default(); 2];
    let before = vm.update(&inputs).unwrap().unwrap();
    doc.run(|lua| lua.load("cached = project.read; marker = 42").exec())
        .unwrap();
    drop(lease);
    vm.restore(&image).unwrap();
    assert_eq!(vm.update(&inputs).unwrap().unwrap(), before);
    drop(game);
    doc.run(|lua| {
        lua.load("local _, e = cached('ax.toml'); assert(e.code == 'expired' and marker == 42)")
            .exec()
    })
    .unwrap();
}

#[test]
fn document_library_is_protected_but_globals_are_local() {
    let project = project();
    let (vm, _lease) = project.grant(Access::Read).unwrap();
    vm.run(|lua| lua.load("marker = 42").exec()).unwrap();
    for write in ["string.sub = error", "project.read = error"] {
        let err = vm.run(|lua| lua.load(write).exec()).unwrap_err();
        assert!(err.to_string().contains("readonly"), "{err}");
    }
    vm.run(|lua| {
        lua.load("assert(marker == 42 and ('abc'):sub(2) == 'bc')")
            .exec()
    })
    .unwrap();
    let err = vm
        .run(|lua| lua.load("while true do end").exec())
        .unwrap_err();
    assert_eq!(err.downcast_ref(), Some(&crate::host::Stop::Work));
    assert!(vm.run(|_| Ok(())).is_err());
    let (fresh, _owner) = project.grant(Access::Edit).unwrap();
    fresh
        .run(|lua| {
            lua.load("assert(not marker and project.read('ax.toml'))")
                .exec()
        })
        .unwrap();
}

fn profiles() -> BTreeMap<&'static str, Surface> {
    let game = draw_tests::start(
        include_str!("../../examples/pickup/main.luau"),
        Delivery::OfflineReplay,
    );
    let l = game.vm.as_ref().unwrap().l;
    // ax.init holds the actual guest closure, unlike the update/draw wrappers.
    let game_rows = unsafe {
        lua_pushvalue(l, LUA_GLOBALSINDEX);
        lua_rawgetfield(l, LUA_REGISTRYINDEX, c"ax.init".as_ptr());
        lua_getfenv(l, -1);
        lua_remove(l, -2);
        assert_eq!(mismatch(l, Some(c"select")), None);
        let rows = observe(l);
        lua_pop(l, 1);
        rows
    };
    let mut profiles = BTreeMap::from([("Game", game_rows)]);
    let source = "return function() if editor_clock then assert(editor_clock() >= 0) end end";
    assert!(
        matches!(Editor::start(source,false,true),Err(e) if e.to_string().contains("editor clock not granted"))
    );
    for (name, allow, request) in [
        ("Editor.off", false, false),
        ("Editor.unrequested", true, false),
        ("Editor.on", true, true),
    ] {
        let mut app = Editor::start(source, allow, request).unwrap();
        app.dispatch(Event::Redraw).unwrap();
        let (vm, handler) = app.active_handler();
        profiles.insert(
            name,
            editor(vm, Some(handler.environment().unwrap())).unwrap(),
        );
    }
    let project = project();
    for (name, access) in [
        ("Document.read", Access::Read),
        ("Document.edit", Access::Edit),
        ("Document.save", Access::EditAndSave),
    ] {
        let (vm, _lease) = project.grant(access).unwrap();
        let mut rows = editor(&vm, None).unwrap();
        // Invalid scope distinguishes a granted operation from denial before
        // validation, without ever modifying or saving the example project.
        for op in ["list", "read", "edit", "undo", "redo", "save"] {
            let code = format!("local _, e = project.{op}('outside'); return e.code");
            let result = vm.run(|lua| lua.load(&code).call::<String>(())).unwrap();
            rows.get_mut(&format!("project.{op}")).unwrap()["invalid_scope"] = json!(result);
        }
        profiles.insert(name, rows);
    }
    profiles
}

const PROBE: &str = r#"
local v = vector.create(1,2,3)
local out = {
    method = ('abc'):sub(2), component = v.X, sum = (v + v).z,
    product = (v * 3).Y, floor = 7 // 2, length = #'abc', concat = 'a' .. 'b',
    comparison = 1 < 2, negation = -v, power = 2 ^ 3, modulo = 7 % 3,
    types = {nothing=typeof(nil), boolean=typeof(true), number=typeof(1), text=typeof(''),
        object=typeof({}), callable=typeof(assert), thread=typeof(coroutine.create(function() end)),
        vector=typeof(v), buffer=typeof(buffer.create(1)), userdata=typeof(newproxy())}
}
return {['@runtime']=out}
"#;

#[test]
fn aliases_and_cycles() {
    let rows = raw("local t = {n=-0.0}; t.self=t; return {a=t,b=t}");
    for key in ["a", "b"] {
        assert_eq!(rows[&format!("{key}.n")]["value"], "-0");
        assert_eq!(rows[&format!("{key}.self")]["ancestor"], 1);
    }
    assert_eq!(rows["_G"]["ancestor"], 0);
    assert_eq!(rows["math.huge"]["value"], "inf");
    assert_eq!(rows["math.nan"]["value"], "nan");
    assert_eq!(number(f64::NEG_INFINITY), "-inf");
}

fn generate() -> Vec<u8> {
    let upstream = raw(PROBE);
    let grants = profiles();
    let (build, disabled, policy) = classification::expand(&upstream, &grants);
    for (profile, rows) in &grants {
        let doc = profile.starts_with("Document.");
        for (path, rule) in policy[profile].as_object().unwrap() {
            let denied = rule["decision"] == "intentionally denied";
            // Document operations refuse at call time. Pending next and string
            // routes are preserved observations, not newly supported features.
            let present = if doc && path.starts_with("project.") {
                let expected = if denied { "denied" } else { "scope" };
                assert_eq!(rows[path]["invalid_scope"], expected, "{profile}:{path}");
                true
            } else if rule["decision"] == "pending qualification" {
                doc && (matches!(path.as_str(), "next" | "string" | "@meta.string")
                    || path.starts_with("string.")
                    || path.starts_with("@meta.string."))
            } else {
                !denied
            };
            assert_eq!(rows.contains_key(path), present, "{profile}:{path}");
            if present && rule["kind"] == "table" {
                let writable = doc && matches!(path.as_str(), "$" | "@meta.string");
                assert_eq!(rows[path]["readonly"], !writable, "{profile}:{path}");
            }
        }
    }
    serde_json::to_vec_pretty(&json!({
        "schema":1,"build":build,"feature_off":disabled,
        "static_types":"not runtime entries; no type checker linked",
        "System":"inactive pending #119; not tested",
        "observations":{"upstream":upstream,"variants":grants,"Editor.refused":"editor clock not granted"},
        "policy":policy
    })).unwrap()
}

#[test]
fn game_author_help() {
    let profiles = profiles();
    let game = &profiles["Game"];
    let mut shipped = Vec::new();
    for (path, row) in game {
        if path.starts_with("ax.") || path == "random_u16" {
            assert_eq!(row["kind"], "function", "{path}");
            shipped.push(path.clone());
        }
    }

    // One field per line in the declared ax table; include standalone aliases.
    let definitions = include_str!("../../docs/ax-game.d.luau");
    let fields = definitions.split_once("declare ax: {").unwrap().1;
    let mut declared: Vec<_> = fields
        .lines()
        .take_while(|line| line.trim() != "}")
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("--"))
        .map(|line| format!("ax.{}", line.split_once(": (").unwrap().0))
        .collect();
    for line in definitions
        .lines()
        .filter_map(|s| s.trim().strip_prefix("declare "))
    {
        if line != "ax: {" {
            declared.push(line.split_once(": (").unwrap().0.to_owned());
        }
    }
    declared.sort();
    assert_eq!(declared, shipped, "Game definitions");

    let mut documented: Vec<_> = include_str!("../../docs/game-api.md")
        .lines()
        .filter_map(|line| {
            line.strip_prefix("| `")?
                .split_once('(')
                .map(|(name, _)| name)
        })
        .collect();
    documented.sort();
    assert_eq!(documented, shipped, "Game examples");
}

#[test]
fn inventory() {
    let first = generate();
    let second = generate();
    assert!(first == second, "non-deterministic Luau baseline");
    fs::create_dir_all("target").unwrap();
    fs::write("target/luau-baseline.json", first).unwrap();
}
