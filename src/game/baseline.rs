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

#[path = "access.rs"]
mod access;
use access::{completed, diff, probe};
#[path = "classification.rs"]
mod classification;
#[path = "reference.rs"]
mod reference;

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
                    if path != "$" && lua_getmetatable(l, -1) != 0 {
                        walk(l, &format!("{path}.@meta"), ancestors, rows);
                        lua_pop(l, 1);
                    }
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
            // The protected copy retains each upstream closure. Its primitive
            // lookup route must alias the guest table, not the trusted one.
            lua_rawgetfield(l, -2, c"string".as_ptr());
            lua_rawgetfield(l, -2, c"string".as_ptr());
            if lua_type(l, -1) != LUA_TTABLE {
                lua_pop(l, 2);
                return Some(c"string");
            }
            let mut same = true;
            lua_pushnil(l);
            while lua_next(l, -2) != 0 {
                lua_pushvalue(l, -2);
                lua_rawget(l, -5);
                same &= lua_iscfunction(l, -1) != 0 && lua_rawequal(l, -1, -2) != 0;
                lua_pop(l, 2);
            }
            lua_pushliteral(l, c"");
            if lua_getmetatable(l, -1) != 0 {
                lua_rawgetfield(l, -1, c"__index".as_ptr());
                let alias = lua_rawequal(l, -1, -4) != 0;
                lua_pop(l, 2);
                if !alias {
                    lua_pop(l, 3);
                    return Some(c"@meta.string.__index");
                }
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
    project_with_input_limit(65536)
}

fn project_with_input_limit(input_bytes: usize) -> Project {
    Project::open(
        Path::new("examples/pickup"),
        Limits {
            input_bytes,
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
fn method_only_drift() {
    let project = project();
    let (vm, _lease) = project.grant(Access::Read).unwrap();
    vm.run(|lua| {
        let methods = lua.create_table()?;
        methods.raw_set("sub", lua.globals().raw_get::<mlua::Function>("error")?)?;
        lua.type_metatable::<mlua::LuaString>()
            .unwrap()
            .raw_set("__index", methods)?;
        lua.load("assert(string.sub('abc',2) == 'bc' and ('abc').sub == error)")
            .exec()
    })
    .unwrap();
    assert_eq!(editor(&vm, None).unwrap_err(), c"@meta.string.__index");
}

#[test]
fn restore_replays_game_rng_not_document_state() {
    let mut game = draw_tests::start(
        r#"
        assert(not editor_clock and not project and not string and not math)
        assert(random_u16 == ax.random_u16)
        return {init=function() end, draw=function() end, update=function()
            local x='x'
            for i=1,19 do x=x..x end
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
    let update = |vm: &mut super::Vm| {
        let result = vm.update(&inputs).unwrap().unwrap();
        // Quiescent VM: these queries neither allocate nor advance the GC.
        unsafe {
            assert_eq!(lua_gc(vm.l, LUA_GCISRUNNING, 0), 0);
            assert!(lua_gc(vm.l, LUA_GCCOUNT, 0) < 512);
        }
        result
    };
    let before = update(vm);
    doc.run(|lua| lua.load("cached = project.read; marker = 42").exec())
        .unwrap();
    drop(lease);
    vm.restore(&image).unwrap();
    assert_eq!(update(vm), before);
    drop(game);
    doc.run(|lua| {
        lua.load("local _, e = cached('ax.toml'); assert(e.code == 'expired' and marker == 42)")
            .exec()
    })
    .unwrap();
}

#[test]
fn document_protected_setup_can_cross_the_checked_threshold() {
    use crate::host::Stop;
    const LIMIT: usize = 2 << 20;
    let project = Project::open(
        Path::new("examples/queries"),
        Limits {
            input_bytes: 65536,
            history_bytes: 65536,
        },
    )
    .unwrap();
    let sample = |lists: usize, bytes: usize| {
        let (vm, _lease) = project.grant(Access::Read).unwrap();
        let result = vm.run(|lua| {
            let (len, name) = lua
                .load(
                    "local n,size=...; local s=string.rep('a',size); local catalog; \
                 for i=1,n do catalog=project.list() end; return #s, catalog.documents[1]",
                )
                .call::<(usize, String)>((lists, bytes))?;
            assert_eq!(len, bytes);
            assert_eq!(name, "ax.toml");
            Ok(lua.used_memory()) // before HostVm collects
        });
        match result {
            Ok(before) => {
                let after = vm.run(|lua| Ok(lua.used_memory())).unwrap();
                assert!(after < LIMIT && after < before);
                Some(before)
            }
            Err(err) => {
                assert_eq!(err.downcast_ref(), Some(&Stop::Memory), "{err}");
                let stopped = vm
                    .run::<()>(|_| panic!("reentered stopped VM"))
                    .unwrap_err();
                assert_eq!(stopped.downcast_ref(), Some(&Stop::Memory));
                None
            }
        }
    };
    // Calibrate the large string on this build. Locate a helper page growth
    // without pinning the page size or the call that triggers it.
    let probe = LIMIT / 2;
    let fit = probe + LIMIT - sample(1, probe).unwrap();
    assert_eq!(sample(1, fit), Some(LIMIT));
    assert_eq!(sample(1, fit + 1), None);
    assert!((2..=32).any(|n| sample(n, fit).is_some_and(|before| before > LIMIT)));
}

#[test]
fn document_native_work_shares_the_callback_budget() {
    let project = project();
    let (vm, _lease) = project.grant(Access::Read).unwrap();
    // The iterator's cursor and subject survive a collection in this VM only.
    vm.run(|lua| {
        lua.load("scan = ('ab'):gmatch('.'); assert(scan() == 'a')")
            .exec()
    })
    .unwrap();
    vm.run(|lua| lua.load("assert(scan() == 'b' and scan() == nil)").exec())
        .unwrap();
    // A native substitution re-enters Luau. Each replacement must see the
    // same allowance, not a new host entry or an unmetered nested callback.
    let replace = |edges| {
        format!(
            "return (string.gsub('ab', '.', function(c) for i=1,{edges} do end; return c..c end))"
        )
    };
    assert_eq!(
        vm.run(|lua| lua.load(replace(4000)).eval::<String>())
            .unwrap(),
        "aabb"
    );
    let err = vm.run(|lua| lua.load(replace(5000)).exec()).unwrap_err();
    assert_eq!(err.downcast_ref(), Some(&crate::host::Stop::Work));
    assert!(vm.run::<()>(|_| panic!("reentered stopped VM")).is_err());

    let (fresh, _lease) = project.grant(Access::Read).unwrap();
    fresh
        .run(|lua| lua.load("assert(scan == nil)").exec())
        .unwrap();
    // Stops latch. Use a fresh grant for each independent boundary.
    let check = |owner: &Project, edges: u32, expression: &str, expected: Option<&str>| {
        let (vm, _lease) = owner.grant(Access::Read).unwrap();
        let code = format!("for i=1,{edges} do end; return {expression}");
        let result = vm.run(|lua| lua.load(&code).eval::<String>());
        match expected {
            Some(value) => assert_eq!(result.unwrap(), value, "{code}"),
            None => assert_eq!(
                result.unwrap_err().downcast_ref(),
                Some(&crate::host::Stop::Work),
                "{code}"
            ),
        }
    };
    // No replacement callback: call + initial match + return, plus one
    // native interrupt for each recursive suffix attempt (including empty).
    for (subject, pattern, cost) in [
        ("aaa", "^b", 3),
        ("aaa", "^a*b", 7),
        ("aaa", "^a-b", 7),
        ("aaaaaa", "^a*b", 10),
        ("aaaaaa", "^a-b", 10),
    ] {
        let expr = format!("(string.gsub('{subject}', '{pattern}', 'x'))");
        check(&project, 10000 - cost, &expr, Some(subject));
        check(&project, 10001 - cost, &expr, None);
    }

    let read = "project.read('ax.toml').source";
    let source = fs::read_to_string("examples/pickup/ax.toml").unwrap();
    check(&project, 9933, read, Some(&source));
    check(&project, 9934, read, Some(&source));
    // 64 units left after the call: a 63-unit read also fits the return.
    check(
        &project_with_input_limit(63 << 10),
        9935,
        read,
        Some(&source),
    );
    check(&project, 9935, read, None); // return interrupt
    check(&project, 9936, read, None); // native reservation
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

fn identity(profile: &str, path: &CStr) -> ! {
    let error = access::diff(
        profile,
        path.to_str().unwrap(),
        json!("same native value or alias"),
        json!("different or absent"),
    );
    panic!("{error}")
}

fn editor_batch(
    name: &str,
    allow: bool,
    request: bool,
    policy: &Value,
    reads: &str,
) -> Result<Surface, Value> {
    // Only the test handler knows this receipt. Dispatch still discards returns.
    let source = format!(
        r#"
        local clock = editor_clock
        local done, captured, direct
        return function(event)
            if event == nil then return done, captured, direct end
            {reads}
            if clock then captured, direct = clock(), editor_clock() end
            done = checked
        end"#
    );
    let mut app = probe(
        name,
        "start",
        "active handler",
        Editor::start(&source, allow, request),
    );
    let (vm, handler) = app.active_handler();
    let rows = editor(vm, Some(handler.environment().unwrap()))
        .unwrap_or_else(|path| identity(name, path));
    access::installed(name, policy, &rows);
    probe(
        name,
        "redraw",
        "guest lookups and clock calls succeed",
        app.dispatch(Event::Redraw),
    );
    let (vm, handler) = app.active_handler();
    let (count, captured, direct): (Option<i32>, Option<f64>, Option<f64>) = probe(
        name,
        "receipt",
        "read count and clock samples",
        vm.run(|_| handler.call(())),
    );
    let count = completed(name, count)?;
    for (path, sample) in [
        ("editor_clock.captured", captured),
        ("editor_clock.direct", direct),
    ] {
        if !request && sample.is_some() {
            return Err(diff(name, path, Value::Null, json!(sample)));
        }
        if request && !sample.is_some_and(|v| v.is_finite() && v >= 0.) {
            return Err(diff(
                name,
                path,
                json!("finite seconds >= 0"),
                json!(sample),
            ));
        }
    }
    println!("{name}: {count} guest reads");
    Ok(rows)
}

#[test]
fn editor_receipt_controls() {
    let policy = classification::expand(&raw(PROBE)).2;
    let off = "Editor.unrequested";
    let injected = format!("{}\ncaptured = 1", access::reads(off, &policy));
    let error = editor_batch(off, true, false, &policy, &injected).unwrap_err();
    assert_eq!(error["path"], "editor_clock.captured");
    println!("{error}");
    let name = "Editor.on";
    let reads = access::reads(name, &policy);
    for (batch, path, want, got) in [
        (
            format!("if clock then return end\n{reads}"),
            "guest.reads",
            json!(48),
            Value::Null,
        ),
        (
            reads.replacen("checked += 1", "", 1),
            "guest.reads",
            json!(48),
            json!(47),
        ),
        (
            format!("local clock = function() return -1.0 end\n{reads}"),
            "editor_clock.captured",
            json!("finite seconds >= 0"),
            json!(-1.0),
        ),
    ] {
        let error = editor_batch(name, true, true, &policy, &batch).unwrap_err();
        assert_eq!(error["profile"], name);
        assert_eq!(error["path"], path);
        assert_eq!(error["expected"], want);
        assert_eq!(error["actual"], got);
        let command = error["reproduce"].as_str().unwrap();
        assert!(command.contains("--lib game::vm::baseline"));
        assert_eq!(command.contains("--release"), !cfg!(debug_assertions));
        println!("{error}");
    }
}

fn profiles(policy: &Value) -> BTreeMap<&'static str, Surface> {
    let mut game = access::game(policy);
    let l = game.vm.as_ref().unwrap().l;
    // ax.init holds the actual guest closure, unlike the update/draw wrappers.
    let game_rows = unsafe {
        lua_pushvalue(l, LUA_GLOBALSINDEX);
        lua_rawgetfield(l, LUA_REGISTRYINDEX, c"ax.init".as_ptr());
        lua_getfenv(l, -1);
        lua_remove(l, -2);
        if let Some(path) = mismatch(l, Some(c"select")) {
            identity("Game", path);
        }
        // Import names are now refused even by Game::start. Preserve the
        // independent nil lookup through the actual guest environment.
        for key in [c"require", c"loadstring", c"dofile", c"loadfile", c"class"] {
            lua_getfield(l, -1, key.as_ptr());
            let kind = lua_type(l, -1);
            if kind != LUA_TNIL {
                panic!(
                    "{}",
                    diff(
                        "Game",
                        key.to_str().unwrap(),
                        json!("nil"),
                        json!({"lua_type":kind})
                    )
                );
            }
            lua_pop(l, 1);
        }
        let rows = observe(l);
        lua_pop(l, 1);
        rows
    };
    access::installed("Game", policy, &game_rows);
    let mut profiles = BTreeMap::from([("Game", game_rows)]);
    let vm = game.vm.as_mut().unwrap();
    let inputs = [crate::Sample::default(); 2];
    if let Some(early) = probe("Game", "update.1", "no result", vm.update(&inputs)) {
        panic!("{}", diff("Game", "update.1", Value::Null, json!(early)));
    }
    let result = probe("Game", "update.2", "two read receipts", vm.update(&inputs));
    for tick in [1, 2] {
        let count = result.as_ref().and_then(|r| r.values.get(&tick)).copied();
        let count = completed("Game", count).unwrap_or_else(|error| panic!("{error}"));
        println!("Game update {tick}: {count} guest reads");
    }
    let source = "return function() end";
    let refusal = Editor::start(source, false, true)
        .err()
        .map(|e| e.to_string());
    if !refusal
        .as_deref()
        .is_some_and(|e| e.contains("editor clock not granted"))
    {
        panic!(
            "{}",
            diff(
                "Editor.refused",
                "start",
                json!("editor clock not granted"),
                json!(refusal)
            )
        );
    }
    for (name, allow, request) in [
        ("Editor.off", false, false),
        ("Editor.unrequested", true, false),
        ("Editor.on", true, true),
    ] {
        let reads = access::reads(name, policy);
        let rows = editor_batch(name, allow, request, policy, &reads)
            .unwrap_or_else(|error| panic!("{error}"));
        profiles.insert(name, rows);
    }
    let name = "System";
    let reads = access::reads(name, policy);
    let (vm, handler) =
        HostVm::system(&format!("return function() {reads} return checked end")).unwrap();
    let rows = editor(&vm, Some(handler.environment().unwrap())).unwrap();
    access::installed(name, policy, &rows);
    let count = completed(name, vm.run(|_| handler.call(())).unwrap()).unwrap();
    println!("{name}: {count} guest reads");
    profiles.insert(name, rows);
    let project = project();
    for (name, access) in [
        ("Document.read", Access::Read),
        ("Document.edit", Access::Edit),
        ("Document.save", Access::EditAndSave),
    ] {
        let (vm, _lease) = probe(name, "grant", "active document", project.grant(access));
        let mut rows = editor(&vm, None).unwrap_or_else(|path| identity(name, path));
        access::installed(name, policy, &rows);
        let source = access::reads(name, policy)
            + r#"
            local sub, read = string.sub, project.read
            local byte = string.byte
            assert(string.byte('Ax',2) == 120 and byte('Ax') == 65 and ('Ax'):byte(2) == 120)
            assert(string.sub('abcd',2,3) == 'bc' and sub('abc',-1) == 'c' and ('abc'):sub(2) == 'bc')
            local k,v = next({only=7}); assert(k == 'only' and v == 7)
            assert(read('ax.toml').dirty == false and project.list().documents[1] == 'ax.toml')
            return checked
        "#;
        let count = probe(
            name,
            "document.reads",
            "string, next and project assertions pass",
            vm.run(|lua| lua.load(source).call::<Option<i32>>(())),
        );
        let count = completed(name, count).unwrap_or_else(|error| panic!("{error}"));
        println!("{name}: {count} guest reads");
        // Invalid scope distinguishes a granted operation from denial before
        // validation, without ever modifying or saving the example project.
        for op in ["list", "read", "edit", "undo", "redo", "save"] {
            let code = format!("local _, e = project.{op}('outside'); return e.code");
            let result = probe(
                name,
                &format!("project.{op}"),
                "scope or denial code",
                vm.run(|lua| lua.load(&code).call::<String>(())),
            );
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
    let (build, disabled, policy) = classification::expand(&upstream);
    let grants = profiles(&policy);
    access::verify(&policy, &grants).unwrap_or_else(|error| panic!("{error}"));
    serde_json::to_vec_pretty(&json!({
        "schema":1,"build":build,"feature_off":disabled,
        "static_types":"not runtime entries; no type checker linked",
        "System":"bundled launcher; local selection requests are handler results, not globals",
        "observations":{"upstream":upstream,"variants":grants,"Editor.refused":"editor clock not granted"},
        "policy":policy
    })).unwrap()
}

#[test]
fn inventory() {
    let first = generate();
    let second = generate();
    access::fresh(&first, &second).unwrap_or_else(|error| panic!("{error}"));
    reference::check(&first, &second);
    let target = std::env::var_os("CARGO_TARGET_DIR").unwrap_or_else(|| "target".into());
    fs::create_dir_all(&target).unwrap();
    let path = Path::new(&target).join(access::OUTPUT);
    if !path.try_exists().unwrap() {
        fs::write(&path, first).unwrap();
    }
    access::fresh(&second, &fs::read(path).unwrap()).unwrap_or_else(|error| panic!("{error}"));
}
