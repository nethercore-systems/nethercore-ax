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

fn editor(vm: &HostVm, env: Option<mlua::Table>) -> Surface {
    let mut rows = None;
    vm.run(|lua| unsafe {
        // exec_raw roots the table for this protected call; observe pops it.
        lua.exec_raw::<()>(env.unwrap_or_else(|| lua.globals()), |l| {
            rows = Some(observe(l))
        })
    })
    .unwrap();
    rows.unwrap()
}

fn profiles() -> BTreeMap<&'static str, Surface> {
    let game = draw_tests::start(
        include_str!("../../examples/pickup/main.luau"),
        Delivery::OfflineReplay,
    );
    let l = game.vm.as_ref().unwrap().l;
    // ax.init holds the actual guest closure, unlike the update/draw wrappers.
    let game_rows = unsafe {
        lua_rawgetfield(l, LUA_REGISTRYINDEX, c"ax.init".as_ptr());
        lua_getfenv(l, -1);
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
        profiles.insert(name, editor(vm, Some(handler.environment().unwrap())));
    }
    let project = Project::open(
        Path::new("examples/pickup"),
        Limits {
            input_bytes: 65536,
            history_bytes: 65536,
        },
    )
    .unwrap();
    for (name, access) in [
        ("Document.read", Access::Read),
        ("Document.edit", Access::Edit),
        ("Document.save", Access::EditAndSave),
    ] {
        let (vm, _lease) = project.grant(access).unwrap();
        let mut rows = editor(&vm, None);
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
    serde_json::to_vec_pretty(&json!({
        "schema":1,"build":build,"feature_off":disabled,
        "static_types":"not runtime entries; no type checker linked",
        "System":"inactive pending #119; not tested",
        "observations":{"upstream":upstream,"variants":grants,"Editor.refused":"editor clock not granted"},
        "policy":policy
    })).unwrap()
}

#[test]
fn inventory() {
    let first = generate();
    let second = generate();
    assert!(first == second, "non-deterministic Luau baseline");
    fs::create_dir_all("target").unwrap();
    fs::write("target/luau-baseline.json", first).unwrap();
}
