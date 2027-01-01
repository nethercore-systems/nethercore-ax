//! Test-only observation. No guest hook, registration or dependency on a Luau CLI.
use super::{State, load};
use crate::{
    cartridge::export::document::{Access, Limits, Project},
    game::{Delivery, compiler, draw_tests},
    host::{Editor, Event, HostVm},
};
use mlua::ffi::*;
use serde_json::{Value, json};
use sha2::Digest;
use std::{collections::BTreeMap, ffi::CStr, fs, path::Path};

#[path = "access.rs"]
mod access;
use crate::game::conformance;
use access::{completed, diff, probe};
#[path = "classification.rs"]
mod classification;
#[path = "reference.rs"]
mod reference;
#[path = "signatures.rs"]
mod signatures;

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
            LUA_TFUNCTION if path.starts_with("ax.") || path == "random_u16" => {
                // Luau accepts a negative stack index for a rooted closure.
                // This observes the wrapper installed in the guest, not its source.
                let mut info: lua_Debug = std::mem::zeroed();
                assert_ne!(lua_getinfo(l, -1, c"a".as_ptr(), &mut info), 0, "{path}");
                row["signature"] = json!({"parameters":info.nparams,"variadic":info.isvararg != 0});
            }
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
        let base = [
            c"type",
            c"typeof",
            c"rawget",
            c"rawset",
            c"rawequal",
            c"ipairs",
            c"pcall",
            c"xpcall",
        ];
        let game = extra == Some(c"select");
        for name in [c"assert", c"error"]
            .into_iter()
            .chain(extra)
            .chain(base.into_iter().filter(|_| game))
        {
            lua_rawgetfield(l, -2, name.as_ptr());
            lua_rawgetfield(l, -2, name.as_ptr());
            let same = lua_iscfunction(l, -1) != 0 && lua_rawequal(l, -1, -2) != 0;
            lua_pop(l, 2);
            if !same {
                return Some(name);
            }
        }
        let libraries: &[&CStr] = if game {
            &[c"math", c"table", c"string", c"utf8", c"buffer"]
        } else if extra == Some(c"next") {
            &[c"string"]
        } else {
            return None;
        };
        for &library in libraries {
            lua_rawgetfield(l, -2, library.as_ptr());
            lua_rawgetfield(l, -2, library.as_ptr());
            if lua_type(l, -1) != LUA_TTABLE || lua_type(l, -2) != LUA_TTABLE {
                lua_pop(l, 2);
                return Some(library);
            }
            let mut same = true;
            lua_pushnil(l);
            while lua_next(l, -2) != 0 {
                // Numbers are pinned by value in access.rs. Game guards
                // conversion domains before calling these native functions.
                let guarded = game && lua_type(l, -2) == LUA_TSTRING && {
                    let key = CStr::from_ptr(lua_tostring(l, -2)).to_bytes();
                    library == c"buffer" && key != b"len"
                        || matches!(
                            (library.to_bytes(), key),
                            (b"math", b"random" | b"noise" | b"frexp" | b"ldexp")
                                | (
                                    b"string",
                                    b"byte"
                                        | b"sub"
                                        | b"char"
                                        | b"rep"
                                        | b"find"
                                        | b"match"
                                        | b"gmatch"
                                        | b"gsub"
                                        | b"split"
                                        | b"pack"
                                        | b"packsize"
                                        | b"unpack"
                                        | b"format"
                                        | b"lower"
                                        | b"upper"
                                        | b"reverse"
                                )
                                | (
                                    b"utf8",
                                    b"len" | b"offset" | b"char" | b"codepoint" | b"codes"
                                )
                                | (
                                    b"table",
                                    b"getn"
                                        | b"insert"
                                        | b"remove"
                                        | b"create"
                                        | b"move"
                                        | b"unpack"
                                        | b"concat"
                                        | b"find"
                                        | b"sort"
                                )
                        )
                };
                if guarded {
                    same &= lua_type(l, -1) == LUA_TFUNCTION && lua_iscfunction(l, -1) == 0;
                }
                if !(guarded || library == c"math" && lua_type(l, -1) == LUA_TNUMBER) {
                    lua_pushvalue(l, -2);
                    lua_rawget(l, -5);
                    let pattern = library == c"utf8" && lua_type(l, -1) == LUA_TSTRING;
                    same &=
                        (pattern || lua_iscfunction(l, -1) != 0) && lua_rawequal(l, -1, -2) != 0;
                    lua_pop(l, 1);
                }
                lua_pop(l, 1);
            }
            if library == c"string" {
                // Both profiles must use the guest table for string methods.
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
                lua_pop(l, 1);
            }
            lua_pop(l, 2);
            if !same {
                return Some(library);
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
        assert(not editor_clock and not project and not math.randomseed)
        assert(string.gsub and string.gsub == ("").gsub and not table.clear)
        local clone, len, fmt, label = table.clone, string.len, ("").format, tostring
        local count, at = utf8.len, utf8.offset
        local advance, name, cursor = utf8.codes("A💎")
        cursor = advance(name, cursor)
        local token = name:gmatch(utf8.charpattern)
        assert(token() == "A")
        local noise, split, scale = math.noise, math.frexp, math.ldexp
        assert(random_u16 == ax.random_u16)
        return {init=function() end, draw=function() end, update=function()
            assert(not project and not editor_clock)
            local code
            cursor, code = advance(name, cursor)
            assert(cursor == 2 and code == 0x1f48e and token() == "💎" and not token())
            assert(noise == math.noise and noise(0.1, -2.3, 4.7) == -0.2979402542114258)
            assert(split == math.frexp and scale == math.ldexp and 1/scale(split(-0.0)) == -math.huge)
            local x='x'
            for i=1,19 do x=x..x end
            local input = ax.input(1)
            local slots = table.pack(input, nil, ax.input(2))
            assert(slots.n == 3 and slots[1] == input and slots[2] == nil and slots[3].buttons)
            local copy = clone(slots[1])
            assert(copy.buttons == input.buttons)
            copy.buttons = nil
            assert(input.buttons and len(x) == 524288 and x:len() == len(x))
            assert(count(x) == 524288 and at(x, 524288) == 524288)
            local a, b = random_u16(), math.random(0,65535)
            assert(fmt("%d:%d", a, b) == label(a)..":"..label(b))
            assert(fmt("%s", x) == x)
            local middle = x:sub(2, -2)
            assert(middle:len() == 524286 and string.byte(middle, -1) == 120)
            ax.finish_match({scores={a, b}})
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
        let result = vm
            .update(&inputs, &mut Vec::new(), &mut Default::default())
            .unwrap()
            .unwrap();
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
fn utf8_scans_charge_the_view_and_recover_after_refusal() {
    use super::{Fault, Game, Stop};

    let mut game = draw_tests::start(
        r#"
        local text = "\255ü\255Z"
        local n, bad = utf8.len(text, "2.9", -2.9)
        assert(n == nil and bad == 4)
        n, bad = utf8.len(text, 3)
        assert(n == nil and bad == 3)
        assert(utf8.len(text, -4, 2) == 1 and utf8.len(text, -1) == 1)
        assert(utf8.len(text, 1, -0.9) == 0)
        local s = "\128"
        for i=1,19 do s=s..s end
        return {init=function() end, update=function() end, draw=function()
            -- len fails at the first byte, but offset walks back through all of them.
            local n, bad = utf8.len(s)
            assert(n == nil and bad == 1 and utf8.offset(s, 0, #s) == 1)
        end}
        "#,
        Delivery::Live,
    );
    let scans = 2 * (524288 / 64);
    game.vm.as_mut().unwrap().spent = Game::DRAW_WORK - scans;
    assert!(matches!(
        game.draw(&[None]),
        Err(Fault::Guest("draw", Some(Stop::Work)))
    ));
    game.vm.as_mut().unwrap().spent = 0;
    assert!(game.draw(&[None]).unwrap()[0].work_units >= scans);
}

#[test]
fn text_expansion_and_search_pay_before_native_work() {
    use super::{Fault, Game, Stop};

    let draw = |body: &str, refusal: bool| {
        let mut game = draw_tests::start(
            &format!(
                r#"
                local unit = 'x'
                local text = unit:rep(4096)
                local function skip() end
                return {{init=skip, update=skip, draw=function()
                    {body}
                end}}"#
            ),
            Delivery::Live,
        );
        if refusal {
            game.vm.as_mut().unwrap().spent = Game::DRAW_WORK - 64;
            assert!(matches!(
                game.draw(&[None]),
                Err(Fault::Guest("draw", Some(Stop::Work)))
            ));
            game.vm.as_mut().unwrap().spent = 0;
        }
        game.draw(&[None]).unwrap()[0].work_units
    };
    let repeat = |n| draw(&format!("unit:rep({n})"), n == 4096);
    assert_eq!(repeat(65), repeat(64) + 1);
    assert_eq!(repeat(4096), repeat(64) + 63);
    let find = |needle| draw(&format!("text:find('{needle}', 1, true)"), true);
    assert_eq!(find("xy"), find("y") + 64);
    assert!(draw("utf8.codes(text)", true) >= 64);
    assert!(draw("text:split('x')", true) >= 1024);
    assert!(draw("('c4096'):pack('')", true) >= 64);
    assert!(draw("text:match('^x+$')", true) >= 2 * 320);
    assert!(draw("text:gsub('^x', text)", true) >= 3 * 64);
    assert!(draw("text:gsub('x', text, 2)", true) >= 4 * 64);

    // With 63 bytes, every attempt costs pattern length + 1. A greedy
    // miss retries the suffix 64 times, including the empty prefix.
    let miss = |p| draw(&format!("unit:rep(63):match('{p}')"), false);
    assert_eq!(miss("^x*y") - miss("^y"), 65 * 5 - 3);
    let replace = |edges, value| {
        draw(
            &format!("text:gsub('^x', function() for i=1,{edges} do end; return {value} end)"),
            true,
        )
    };
    let base = replace(1, "text");
    assert_eq!(replace(101, "text") - base, 100);
    assert_eq!(base - replace(1, "unit"), 63);

    // A failed matcher cannot change the price of the next loop edge.
    let caught = |edges| {
        draw(
            &format!("assert(not pcall(string.match, text, '[')); for i=1,{edges} do end"),
            false,
        )
    };
    assert_eq!(caught(101) - caught(1), 100);
}

#[test]
fn byte_transforms_prepay_only_the_input_and_restore_after_refusal() {
    use super::{Fault, Game, Stop};

    #[cfg(target_os = "linux")]
    let caller = unsafe { libc::uselocale(std::ptr::null_mut()) };
    let draw = |input: &str| {
        let mut game = draw_tests::start(
            &format!(
                r#"
                local s = "i"
                for i=1,19 do s=s..s end
                local text = {input}
                local expected = tostring(text)
                local drawn = false
                local function skip() end
                return {{init=skip, update=skip, draw=function()
                    assert(not drawn)
                    drawn = true
                    local label = string.upper(text, s)
                    assert(string.lower(label, s) == expected and label:reverse(s) == label)
                end}}
            "#
            ),
            Delivery::Live,
        );
        if input == "s" {
            game.vm.as_mut().unwrap().spent = Game::DRAW_WORK - 3 * (524288 / 64);
            assert!(matches!(
                game.draw(&[None]),
                Err(Fault::Guest("draw", Some(Stop::Work)))
            ));
            #[cfg(target_os = "linux")]
            assert_eq!(unsafe { libc::uselocale(std::ptr::null_mut()) }, caller);
            game.vm.as_mut().unwrap().spent = 0;
        }
        game.draw(&[None]).unwrap()[0].work_units
    };
    let fixed = draw("''");
    assert_eq!(draw("77"), fixed + 3);
    assert_eq!(draw("s:sub(1,64)"), fixed + 3);
    assert_eq!(draw("s:sub(1,65)"), fixed + 6);
    assert_eq!(draw("s"), fixed + 3 * (524288 / 64));
    #[cfg(target_os = "linux")]
    assert_eq!(unsafe { libc::uselocale(std::ptr::null_mut()) }, caller);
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
    // Unmodified native packing does not interrupt even once for padding.
    check(
        &project,
        9998,
        "string.pack('c4096', '')",
        Some(&"\0".repeat(4096)),
    );

    let read = "project.read('ax.toml').source";
    let source = fs::read_to_string("examples/pickup/ax.toml").unwrap();
    // A tiny document costs one unit regardless of the file allowance.
    for owner in [&project, &project_with_input_limit(63 << 10)] {
        check(owner, 9997, read, Some(&source));
        check(owner, 9998, read, None);
    }

    // Keep the grant fixed. Grow the actual document by one byte across
    // the 63 KiB boundary without touching the sample on disk.
    for size in [63 << 10, (63 << 10) + 1] {
        let owner = project_with_input_limit(64 << 10);
        let (editor, _lease) = owner.grant(Access::Edit).unwrap();
        let padded = format!("{source:size$}");
        assert_eq!(padded.len(), size);
        editor.run(|lua| {
            lua.globals().set("padded", padded.as_str())?;
            lua.load("local d = project.read('ax.toml'); assert(project.edit('ax.toml', d.revision, padded))").exec()
        }).unwrap();
        check(&owner, 9934, read, Some(&padded));
        check(&owner, 9935, read, (size == 63 << 10).then_some(&padded));
        check(&owner, 9936, read, None);
    }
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
    if let Some(early) = probe(
        "Game",
        "update.1",
        "no result",
        vm.update(&inputs, &mut Vec::new(), &mut Default::default()),
    ) {
        panic!("{}", diff("Game", "update.1", Value::Null, json!(early)));
    }
    let result = probe(
        "Game",
        "update.2",
        "two read receipts",
        vm.update(&inputs, &mut Vec::new(), &mut Default::default()),
    );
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
    profiles.insert("Texture", texture(policy));
    profiles
}

fn texture(policy: &Value) -> Surface {
    use crate::cartridge::{
        budget::Budgets,
        generation::{self, Load, Recipe, Record, Slot},
    };
    let name = "Texture";
    let vm = HostVm::fixture(crate::host::Profile::System, false).unwrap();
    let env = vm
        .run(|lua| {
            let env = generation::texture_environment(lua)?;
            let trusted = lua.globals();
            for (group, names) in [
                ("math", &["floor", "isfinite", "lerp", "sqrt", "pow"][..]),
                (
                    "buffer",
                    &["create", "fill", "copy", "writeu8", "writeu32"][..],
                ),
            ] {
                let guest: mlua::Table = env.raw_get(group)?;
                let native: mlua::Table = trusted.raw_get(group)?;
                for &key in names {
                    let handle: mlua::Function = guest.raw_get(key)?;
                    let original: mlua::Function = native.raw_get(key)?;
                    let wrapped = group == "buffer" || key == "pow";
                    assert_eq!(handle == original, !wrapped, "{group}.{key}");
                }
            }
            for name in ["select", "type"] {
                assert!(
                    env.raw_get::<mlua::Function>(name)?
                        == trusted.raw_get::<mlua::Function>(name)?
                );
            }
            Ok(env)
        })
        .unwrap();
    let rows = editor(&vm, Some(env)).unwrap();
    access::installed(name, policy, &rows);

    let source = format!(
        "return function(job)
{}
buffer.writeu32(job.layers.base,0,checked)
end",
        access::reads(name, policy)
    );
    let limits = generation::Limits {
        records: 1,
        heap: 2 << 20,
        work: 10000,
        watchdog: crate::host::FIXTURE_WATCHDOG,
    };
    let recipe = Recipe {
        source: &source,
        size: [1, 1],
        layers: &[Slot::Base],
        params: &[],
        seed: None,
    };
    let pools = Budgets::new(32 << 20);
    let result = Load::new(&pools, limits, Default::default())
        .generate(&[Record {
            identity: [0; 32],
            recipe,
        }])
        .unwrap();
    let value = i32::from_le_bytes(result.layer(0, Slot::Base).unwrap().try_into().unwrap());
    let count = completed(name, Some(value)).unwrap();
    println!("{name}: {count} guest reads");
    rows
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

#[test]
fn game_operations_match_the_linked_interpreter() {
    // Run the same operations in an unmodified, freshly seeded upstream state
    // and at Game entry. Never derive expected results from the AX environment.
    let cases = r#"
        local raw = "A\0\255Z"
        assert(raw.byte == string.byte and raw.sub == string.sub)
        local lo, hi = raw:byte(2, 3)
        assert(lo == 0 and hi == 255 and string.sub(raw, -3, -2) == "\0\255")
        assert(raw:byte() == 65 and string.byte(raw, -1) == 90 and raw:sub(2, 1) == "")
        assert(select('#', raw:byte(5)) == 0 and select('#', string.byte(raw, nil, -1)) == 4)
        assert(string.byte(42, "2") == 50 and raw:sub(2.9, nil) == "\0\255Z")
        assert(raw:sub(-2147483648.5, 2147483647.5) == raw and raw:byte(0, 1) == 65)
        local bytes = "Dü中\0X"
        assert(raw.upper == string.upper and raw.lower == string.lower and raw.reverse == string.reverse)
        assert(("iI\0\255"):upper(false) == "II\0\255" and string.lower(bytes, {}) == "dü中\0x")
        assert(bytes:upper() == bytes and ("Ii"):lower() == "ii")
        assert(raw:reverse() == "Z\255\0A" and string.reverse("ü") == "\188\195")
        assert(string.upper(42) == "42" and string.lower(-3.5) == "-3.5" and string.reverse(123) == "321")
        assert(bytes.len == string.len and bytes:len() == 8 and string.len(bytes) == 8)
        assert(("\255\0\128"):len() == 3 and string.len("") == 0 and string.len(12345) == 5)
        local count, at = utf8.len, utf8.offset
        assert(count(bytes) == 5 and count(bytes, 2, 4) == 2 and utf8.len(123) == 3)
        assert(at(bytes, 0, 5) == 4 and at(bytes, -2) == 7 and at(bytes, 6) == 9)
        assert(at(bytes, -2147483648) == nil and at(bytes, 2147483647) == nil)
        assert(bytes:sub(1, utf8.offset(bytes, "3") - 1) == "Dü")
        local nbad, bad = count("ok\240\159\152")
        assert(nbad == nil and bad == 3)
        -- offset locates byte boundaries, even when len rejects the encoding.
        assert(count("\192\128X") == nil and at("\192\128X", 2) == 3)
        local label, fmt = tostring, ("").format
        assert(label(18) == "18" and label(-0.25) == "-0.25")
        assert(label(nil) == "nil" and label(false) == "false" and label(bytes) == bytes)
        assert(fmt == string.format and fmt("bell%d", 18) == "bell18")
        assert(("%02i:%02d • %s %%"):format(3, 7.9, bytes) == "03:07 • " .. bytes .. " %")
        assert(fmt("%* %* %* %#x %08X", true, nil, 0.125, 42, 65535) == "true nil 0.125 0x2a 0000FFFF")
        assert(fmt("%c%u/%o\0%d", 0, -1, 8, -0x8000000000000000) == "\00018446744073709551615/10\0-9223372036854775808")
        assert(#bytes == 8 and #raw == 4)
        local part = {visible=true}
        local cards, insert, remove = {}, table.insert, table.remove
        assert(select('#',remove(cards))==0)
        for i=1,68 do cards[#cards+1] = {id=i} end
        assert(select('#',insert(cards,2,part))==0)
        assert(table.getn(cards)==69 and cards[2]==part and remove(cards,2)==part)
        assert(select('#',remove(cards,69))==0)
        for i=1,68 do assert(cards[i].id==i) end
        insert(cards,part)
        assert(remove(cards)==part and #cards==68)
        local pack = table.pack
        assert(pack().n == 0 and pack("Jab", "Hook", "Kick").n == 3)
        local function pair() return part, nil end
        local slots = pack(part, false, nil, pair())
        assert(slots.n == 5 and slots[1] == slots[4] and slots[2] == false)
        assert(slots[3] == nil and slots[5] == nil)
        slots[6] = true
        assert(slots.n == 5)
        local original = {part, nil, part, lamp=part}
        original.self = original
        local copy = table.clone(original)
        local order = 0
        local names = {3, 8, nil, 4, other=7, [part]=5}
        for i, n in ipairs(names) do
            order = 10*order + n
            if i == 1 then names[3] = 6 end
        end
        assert(order == 3864)
        names[2] = nil
        local last = 0
        for i, n in ipairs(names) do
            assert(i == 1 and n == 3)
            last = i
        end
        assert(last == 1)
        assert(copy ~= original and copy.self == original and copy.lamp == part)
        assert(copy[1] == part and copy[2] == nil and copy[3] == part)
        copy.lamp = {visible=false}
        assert(original.lamp.visible and not copy.lamp.visible)
        local n = math.random()
        local a = math.random(37)
        local b = math.random(-100, 100)
        local t = {}
        assert(rawequal(rawset(t, 'self', t), t) and rawget(t, 'self') == t)
        assert(type(t) == 'table' and typeof(math.abs) == 'function')
        assert(math.isfinite(n) and math.isinf(math.huge) and math.isnan(math.nan))
        assert(math.sign(math.nan) == 0 and math.isnan(math.sqrt(-1)))
        assert(1 / math.sqrt(-0.0) == -math.huge and 1 / math.abs(-0.0) == math.huge)
        assert(1 / math.min(-0.0, 0) < 0 and 1 / math.max(0, -0.0) > 0)
        assert(math.min(3, -2, -4, 4) == -4 and math.max(-1, 4, 6, 5) == 6)
        assert(math.floor(-0.5) == -1 and math.ceil(-0.5) == 0)
        assert(math.round(-1.5) == -2 and math.round(1.5) == 2)
        assert(math.clamp(math.sqrt(3*3+4*4), 0, 4) == 4)
        assert(math.rad(180) == math.pi and math.deg(math.pi) == 180)
        local whole, part = math.modf(-3.25)
        assert(whole == -3 and part == -0.25)
        local tiny = 2.2250738585072014e-308 / 2
        assert(tiny > 0 and math.sqrt(tiny) > tiny and math.ceil(tiny) == 1)
        local least = tiny / 2251799813685248
        assert(least > 0 and (-least) % 2 == -least)
        -- Both direct and captured native calls. Rounding after each
        -- operation matters for these thresholds and the end of a slide.
        local blend, scale = math.lerp, math.map
        assert(math.lerp(1, -18, 0.1) < -0.9 and math.map(1, 0, 3, 0, 5) == 5/3)
        local p = 0.1
        assert(blend(1, -18, p) == -0.9000000000000001)
        assert(scale(1, 0, 3, 0, 5) > (1/3)*5)
        assert(blend(-math.huge, 7, 1) == 7 and 1/blend(1, -0.0, 1) == -math.huge)
        assert(blend(0, least, 0.5) == 0 and blend(1, 3, 2) == 5)
        assert(scale(1, 2, 0, 10, 20) == 15 and scale(-1, 0, 1, 10, 20) == 0)
        assert(math.isnan(scale(0, 0, 0, 0, 1)) and scale(1, 0, 0, 0, 1) == math.huge)
        assert(scale(1e308, 0, 1e308, 0, 2) == math.huge)
        local rem = math.fmod
        assert(math.fmod(-7, 3) == -1 and rem(7, -3) == 1)
        assert(1 / rem(-6, 3) == -math.huge and rem(-least, 2) == -least)
        assert(rem(9007199254740992, 3) == 2 and rem(1.7976931348623157e308, least) == 0)
        assert(rem(-1, math.huge) == -1 and math.isnan(rem(math.huge, 1)))
        assert(math.isnan(rem(1, 0)) and tostring(rem(0, 0)) == "nan")
        local t, d = {-7}, 3
        t[1] %= d
        assert(t[1] == 2 and '7' % -d == -2 and -7 % -3 == -1)
        assert(1 / (-6 % 3) == math.huge and 1 % 0.1 == 0 and 1e20 % d == 0)
        assert(math.isnan(1 % 0) and math.isnan(1 % math.huge) and math.isnan(math.nan % d))
        assert(1 % least == -math.huge)
        assert(math.sin('0', 5) == 0 and math.cos(0) == 1 and math.tan(0) == 0)
        assert(math.atan2(1, 0) == math.pi / 2 and math.atan2(-0.0, -1) == -math.pi)
        assert(1 / math.sin(-0.0) == -math.huge and 1 / math.atan2(-0.0, 1) == -math.huge)
        assert(math.sin(least) == least and math.asin(least) == least)
        assert(math.acos(1) == 0 and math.atan(math.huge) == math.pi / 2)
        assert(math.isnan(math.asin(2)) and math.isnan(math.acos(-2)))
        assert(math.isnan(math.tan(math.huge)) and math.isnan(math.atan2(math.nan, 1)))
        assert(math.pow("2", -3, 0) == .125 and math.pow(9, .5) == 3)
        assert(math.pow(-2, 3) == -8 and math.isnan(math.pow(-2, .5)))
        assert(1 / math.pow(-0.0, 3) == -math.huge and math.pow(-0.0, -2) == math.huge)
        assert(math.pow(2, -1074) == least and math.pow(2, 1024) == math.huge)
        assert(math.pow(math.nan, 0) == 1 and math.isnan(math.pow(math.nan, 1)))
        assert(math.floor(9007199254740992 + 1) == 9007199254740992)
        assert(bit32.band() == 0xffffffff and bit32.bor() == 0 and bit32.bxor() == 0)
        assert(bit32.btest() and not bit32.btest(7,2,4))
        assert(bit32.band(-1, 15.75, 21) == 5 and bit32.bnot(0) == 0xffffffff)
        assert(bit32.bor(1,2,4,8) == 15 and bit32.bxor(15,7,2) == 10)
        assert(bit32.countrz(0) == 32 and bit32.countlz(1) == 31)
        assert(bit32.byteswap(0x10203040) == 0x40302010)
        assert(bit32.lshift(1,32) == 0 and bit32.rshift(-1,32) == 0)
        assert(bit32.arshift(0x80000000,32) == 0xffffffff)
        assert(bit32.lrotate(1,-1) == 0x80000000 and bit32.rrotate(1,32) == 1)
        assert(bit32.extract(0x80000000,31) == 1 and bit32.extract(-1,0,32) == 0xffffffff)
        assert(bit32.replace(0,15,28,4) == 0xf0000000)
        local bits = bit32.replace(bit32.lrotate(-2.9, 33), 0, 4, 9)
    "#;
    let native = raw(&format!(
        "math.randomseed(2)\n{cases}\n\
         local t,u = {{}},{{}}\n\
         assert(tostring(t) ~= tostring(u) and string.format('%*', t) == tostring(t))\n\
         return {{probe={{n=n,a=a,b=b,bits=bits,next=math.random(0,65535)}}}}"
    ));
    let value = |k: &str| native[&format!("probe.{k}")]["value"].as_str().unwrap();
    let source = format!(
        "{cases}\nassert(n == {} and a == {} and b == {} and bits == {})\n\
         return {{init=function() assert(ax.random_u16() == {}) end, update=function() end, draw=function() end}}",
        value("n"),
        value("a"),
        value("b"),
        value("bits"),
        value("next"),
    );
    draw_tests::start(&source, Delivery::OfflineReplay);
}

// Only supported arguments reach the unguarded upstream interpreter.
fn check_native(cases: &str) {
    raw(&format!("{cases} return {{}}"));
    draw_tests::start(
        &format!("{cases} local function f() end return {{init=f, update=f, draw=f}}"),
        Delivery::OfflineReplay,
    );
}

#[test]
fn glyphs_and_literal_fields_match_the_linked_interpreter() {
    check_native(
        r#"
        local bytes, code = string.char, utf8.char
        assert(bytes() == "" and code() == "" and ("65"):char(0, 255.75) == "A\0\255")
        assert(bytes(0, "65.9", -0.5) == "\0A\0" and code("233") == "é")
        assert(code(0xd800) == "\237\160\128" and not utf8.len(code(0xd800)))
        local label = code(0, 65, 233, 0x2665, 0x1f48e, 0x10ffff)
        assert(label == "\0Aé♥💎\244\143\191\191")
        assert(utf8.codepoint(label, -8) == 0x1f48e)
        local a,b,c = utf8.codepoint(label, "2.5", 5)
        assert(a == 65 and b == 233 and c == 0x2665)
        assert(utf8.codepoint("\255A\255", 2) == 65 and utf8.codepoint(123) == 49)
        assert(select('#',utf8.codepoint(label, 3, 1)) == 0)
        local rebuilt = ""
        for pos, cp in utf8.codes(label) do
            assert(pos == #rebuilt + 1)
            rebuilt ..= code(cp)
        end
        assert(rebuilt == label)
        local advance, text, start = utf8.codes("éA\255")
        assert(text == "éA\255" and start == 0)
        local i, cp = advance(text, start)
        assert(i == 1 and cp == 233 and advance(text, i) == 3)
        assert(advance("a\128B", "1") == 3 and advance("A", false) == 1)
        assert(select('#',advance("A", 1)) == 0)
        assert(("A\0"):rep("2.9") == "A\0A\0" and string.rep(42, 2) == "4242")
        assert((""):rep(2147483647) == "" and ("x"):rep(-2) == "")
        local l,r = label:find("é♥", -13)
        assert(l == 3 and r == 7 and label:find("\0A") == 1)
        local find = string.find
        assert(find("a.b", ".", 1, true) == 2 and find(123,23) == 2)
        assert(find("ab", "", 3) == 3 and find("ab", "a", 4) == nil)
    "#,
    );
}

#[test]
fn pattern_captures_and_binary_fields_match_the_linked_interpreter() {
    check_native(
        r#"
        local row = "hp||42\0HP"
        local words = row:split("|")
        assert(#words == 3 and words[2] == "" and words[3] == "42\0HP")
        assert(("a,b,"):split()[3] == "" and ("é"):split("")[2] == "\169")
        assert(("a\0b\0"):split("\0b")[2] == "\0")
        local start, stop, n = string.find(row, "(%d+)%z", -5)
        assert(start == 5 and stop == 7 and n == "42")
        assert(("a\0b"):find("a\0.*") == 1 and ("Aa"):find("%a") == 1)
        assert(("one (two (3))"):match("%b()") == "(two (3))")
        assert(string.match("one one", "(%a+) %1") == "one")
        local next_field = ("ab"):gmatch("()")
        assert(next_field() == 1 and next_field() == 2 and next_field() == 3 and not next_field())
        local text, total = ("hi=7!"):gsub("(%a+)=(%d+)", "%%[%2:%1]%0")
        assert(text == "%[7:hi]hi=7!" and total == 1)
        assert(("ABCD"):gsub(".", {A="a", B=0, C=false}) == "a0CD")
        assert(("xy"):gsub("()", function(i) return i end) == "1x2y3")
        assert(("axb"):gsub(".", function(c)
            if c == "x" then return false end
            return c:gsub("%a", string.upper)
        end, "2") == "Axb")
        local a = string.pack("<!4BXhH", 1, 0x0203)
        assert(a == "\1\0\3\2" and #a == ("<!4BXhH"):packsize())
        local bytes = (">i2I3c3s2z"):pack(-2, 0x345678, "g", "a\0b", "!")
        assert(bytes == "\255\254\052\086\120g\0\0\0\3a\0b!\0")
        local i,j,k,l,m,at = string.unpack(">i2I3c3s2z", bytes, -#bytes)
        assert(i == -2 and j == 0x345678 and k == "g\0\0" and l == "a\0b" and m == "!" and at == #bytes+1)
        assert(string.packsize("lLjJTifdn") == 52 and string.packsize("B\0I") == 1)
        assert(("I16"):unpack(("I16"):pack("17.9")) == 17)
        local x,y,pos = ("<fd"):unpack("_"..string.pack("<fd", 1.25, -0.0), 2)
        assert(x == 1.25 and 1/y == -math.huge and pos == 14)
    "#,
    );
}

#[test]
fn protected_calls_match_the_linked_interpreter() {
    check_native(
        r#"
        local function values(...) return ... end
        local outer, inner, a, b, c = pcall(xpcall, values, error, 1, nil, 3)
        assert(outer and inner and a == 1 and b == nil and c == 3)
        assert(select('#', pcall(values)) == 1)
        local t = {}
        local ok, caught = pcall(function()
            t.changed = true
            error(t)
        end)
        assert(not ok and caught == t and t.changed)
        local seen
        local function handle(value)
            seen = value
            return t, "ignored"
        end
        local text = "VM work budget exhausted\0"
        local success, result, extra = xpcall(error, handle, text, 0)
        assert(not success and result == t and extra == nil and seen == text)
        local handled, why = xpcall(error, error, t)
        assert(not handled and why == "error in error handling")
        local failed, payload = pcall(error, false)
        assert(not failed and payload == false)
    "#,
    );
}

#[test]
fn native_table_operations_match_the_linked_interpreter() {
    check_native(
        r#"
        local child = {score=7}
        local a = table.create("4.9", child)
        assert(#a == 4 and a[4] == child and #table.create(8) == 0)
        assert(table.freeze(a) == a and table.isfrozen(a) and not table.isfrozen(child))
        local copy = table.clone(a)
        copy[2] = nil
        copy[4].score += 1
        assert(not table.isfrozen(copy) and a[2].score == 8)
        local find = table.find
        assert(find(copy, child)==1 and find(copy, child, 2)==nil)
        assert(find(copy, child, "3.75")==3 and find(copy, nil)==nil)
        assert(find({[90]=false}, false, 90)==90)
        local k = 2147483644
        local edge = {[k]=1,[k+1]=1,[k+2]=2,[k+3]=1}
        assert(find(edge,2,k)==k+2)
        edge[k+2] = nil
        assert(find(edge,2,k)==nil)

        local q = {1,2,3,4}
        local move = table.move
        assert(move(q,1,3,2)==q and table.concat(q,",")=="1,1,2,3")
        assert(move(q,2,4,1,q)==q and table.concat(q)=="1233")
        assert(move(q,4,1,1,a)==a)
        assert(move(copy,1,3,-1,q)==q and q[-1]==child and q[0]==nil and q[1]==child)
        assert(not rawequal(unpack, table.unpack))
        local b = table.pack(unpack(q,-1,1))
        assert(b.n==3 and b[1]==child and b[2]==nil and b[3]==child)
        assert(select('#', table.unpack(q,3,2))==0)
        assert(table.concat({"a",3,"b"},"\0","2.2")=="3\0b")
        assert(table.concat({},",",3,2)=="")

        local places = {20,1,8,3,8,2}
        assert(select('#', table.sort(places))==0 and table.concat(places)=="1238820")
        local words = {"a\0c", "a\0b", "a"}
        table.sort(words)
        assert(table.concat(words,"/")=="a/a\0b/a\0c")
        local lane, calls = {{time=4},{time=1},{time=3}}, 0
        table.sort(lane, function(x,y)
            calls += 1
            return x.time < y.time, 9
        end)
        assert(calls>0 and lane[1].time==1 and lane[2].time==3 and lane[3].time==4)
    "#,
    );
}

#[test]
fn native_table_ranges_and_comparisons_share_the_draw_budget() {
    use super::{Fault, Game, Stop};

    // Direct registration would charge the same four edges for either size.
    let vm = HostVm::new(2 << 20, 4, crate::host::FIXTURE_WATCHDOG).unwrap();
    for n in [1, 32768] {
        vm.run(|lua| {
            lua.load_std_libs(mlua::StdLib::TABLE)?;
            lua.load(format!(
                "local t=table.create({n},0); table.move(t,1,{n},1,t); return table.find(t,1)"
            ))
            .eval::<()>()
        })
        .unwrap();
    }

    let draw = |n, extra| {
        let mut game = draw_tests::start(
            &format!(
                r#"
                local n, extra = {n}, {extra}
                local function idle() end
                return {{init=idle, update=idle, draw=function()
                    local t = table.create(n, false)
                    table.move(t, 1, n, 1, {{}})
                    assert(select('#',unpack(t, 1, n)) == n)
                    local pair = {{4, 2}}
                    table.sort(pair, function(a,b)
                        for _=1,extra do end
                        return a < b
                    end)
                    assert(pair[1]==2)
                end}}"#
            ),
            Delivery::Live,
        );
        if extra == 1000 {
            game.vm.as_mut().unwrap().spent = Game::DRAW_WORK - 500;
            assert!(matches!(
                game.draw(&[None]),
                Err(Fault::Guest("draw", Some(Stop::Work)))
            ));
            game.vm.as_mut().unwrap().spent = 0;
        }
        game.draw(&[None]).unwrap()[0].work_units
    };
    let base = draw(32, 0);
    assert_eq!(draw(33, 0), base + 3);
    assert_eq!(draw(32, 1000), base + 1000);
}

#[test]
fn native_buffer_fields_match_the_linked_interpreter() {
    check_native(
        r#"
        local b = buffer.create("14")
        local alias = table.clone({[b]=b})[b]
        assert(type(b)=="buffer" and typeof(b)=="buffer" and rawequal(b, alias))
        assert(buffer.len(b)==14 and buffer.tostring(alias)==("\0"):rep(14))
        buffer.writei8(b, 0, -1)
        buffer.writeu16(alias, "1", 0xabcd)
        buffer.writei32(b, 3, -2)
        assert(buffer.readstring(b, 0, 7)=="\255\205\171\254\255\255\255")
        assert(buffer.readi8(b, 0)==-1 and buffer.readu8(b, 0)==255)
        assert(buffer.readi16(b, 1)==-21555 and buffer.readu16(b, 1)==0xabcd)
        assert(buffer.readu32(b, 3)==0xfffffffe and buffer.readi32(b, 3)==-2)
        buffer.writeu8(b, 0.75, "257.9")
        buffer.writei16(b, 1, 65535)
        assert(buffer.readu8(b,0)==1 and buffer.readi16(b,1)==-1)
        buffer.fill(b, 0, 511)
        buffer.writebits(b, 7, 32, 0x80000000)
        assert(buffer.readbits(b, 7, 32)==0x80000000)
        assert(buffer.readstring(b, 0, 5)=="\127\0\0\0\192")
        buffer.writebits(b, 111, 1, 2)
        buffer.writebits(b, 112, 0, -1)
        assert(buffer.readu8(b, 13)==127 and buffer.readbits(b, 112, 0)==0)

        buffer.writef32(b, 1, "1.25")
        buffer.writef64(b, 5, -0.0)
        assert(buffer.readstring(b, 1, 12)==string.pack("<fd", 1.25, -0.0))
        assert(buffer.readf32(b, 1)==1.25 and 1/buffer.readf64(b, 5)==-math.huge)
        buffer.writeu32(b, 1, 0x7fc01234)
        local nan = buffer.readf32(b, 1)
        assert(nan~=nan and buffer.readu32(b, 1)==0x7fc01234)
        local bits = "\1\0\0\0\0\0\248\127"
        buffer.writestring(b, 5, bits)
        nan = buffer.readf64(b, 5)
        assert(nan~=nan and buffer.readstring(b, 5, 8)==bits)

        local a = buffer.fromstring("abcd\0f")
        local saved = buffer.tostring(a)
        buffer.copy(a, 1, a, 0, 5)
        assert(buffer.tostring(a)=="aabcd\0" and saved=="abcd\0f")
        buffer.copy(a, 0, a, 1.75)
        assert(buffer.tostring(a)=="abcd\0\0")
        buffer.copy(b, 0, a)
        buffer.writestring(b, 1, "12!", 2)
        buffer.fill(b, 4.5, 65)
        assert(buffer.tostring(b)=="a12d"..("A"):rep(10))
        local empty = buffer.create(0)
        buffer.copy(empty, 0, b, 14)
        buffer.fill(empty, 0, 0)
        assert(buffer.readstring(empty, 0, 0)=="" and buffer.len(buffer.fromstring(""))==0)
    "#,
    );
}

#[test]
fn native_buffer_bulk_work_tracks_zeroing_and_copying() {
    use super::{Fault, Game, Stop};

    // The unguarded library completes in three calls and one return, even
    // when it clears and fills half a MiB. Revisit the debit if Luau polls.
    let vm = HostVm::new(2 << 20, 4, crate::host::FIXTURE_WATCHDOG).unwrap();
    for n in [1, 524288] {
        let end = vm.run(|lua| {
            lua.load_std_libs(mlua::StdLib::BUFFER)?;
            lua.load(format!(
                "local b=buffer.create({n}); buffer.fill(b,0,17); return buffer.readu8(b,{n}-1)"
            ))
            .eval::<u8>()
        });
        assert_eq!(end.unwrap(), 17);
    }

    let draw = |n| {
        let mut game = draw_tests::start(
            &format!(
                r#"
                local s = ("x"):rep({n})
                local function skip() end
                return {{init=skip, update=skip, draw=function()
                    local a = buffer.create({n})
                    local b = buffer.fromstring(s)
                    buffer.fill(b, 0, 0)
                    buffer.writestring(a, 0, s)
                    buffer.copy(b, 0, a)
                    assert(buffer.readstring(b, 0, {n})==s and buffer.tostring(b)==s)
                end}}"#
            ),
            Delivery::Live,
        );
        if n == 4096 {
            game.vm.as_mut().unwrap().spent = Game::DRAW_WORK - 256;
            assert!(matches!(
                game.draw(&[None]),
                Err(Fault::Guest("draw", Some(Stop::Work)))
            ));
            game.vm.as_mut().unwrap().spent = 0;
        }
        game.draw(&[None]).unwrap()[0].work_units
    };
    let fixed = draw(0);
    for n in [32u32, 33, 64, 65, 4096] {
        // fromstring both clears and copies each byte. Six other transfers.
        assert_eq!(draw(n), fixed + (2 * n).div_ceil(64) + 6 * n.div_ceil(64));
    }
}

#[test]
fn game_binary_scaling_keeps_signed_zero_and_rounds_subnormal_ties_to_even() {
    check_native(
        r#"
        local split, scale = math.frexp, math.ldexp
        local tiny = 2.2250738585072014e-308 / 4503599627370496
        local m, e = split(-tiny)
        assert(m == -0.5 and e == -1073 and scale(m, e) == -tiny)
        assert(scale(3*tiny, -1) == 2*tiny and scale(5*tiny, -1) == 2*tiny)
        assert(1/scale(-tiny, -1) == -math.huge and 1/scale(split(-0.0)) == -math.huge)
        assert(scale(1, -1.75) == 0.5 and scale(1, 1.75) == 2)
        assert(scale(1, -2147483648.75) == 0 and scale(-3, 2147483647.75) == -math.huge)
        assert(scale(math.huge, -2147483648) == math.huge and math.isnan(scale(0/0, 0)))
        "#,
    );
}

#[test]
fn game_noise_uses_the_same_native_cells_on_both_hosts() {
    check_native(
        r#"
        local noise = math.noise
        assert(noise(0.25) == 0.146484375 and noise(256.25, nil, nil) == noise(0.25))
        assert(noise(0.1, nil, -0.3) == noise(0.1, 0, -0.3))
        assert(noise(-0.25, 0) == -0.3017578125 and 1/noise(-0.0) == math.huge)
        -- No modulo before narrowing. A large translation loses the fraction.
        assert(noise(16777216.25) == 0 and noise(1.401298464324817e-45) > 0)
        assert(noise(-2147483776, -2.3, 4.7) == -0.21384263038635254)
        assert(noise(0.1, 2147483583.9999998, 4.7) == 0.03754377365112305)
        "#,
    );
}

#[test]
fn game_math_keeps_the_same_branch_on_both_hosts() {
    // One differing input per operation on the unmodified Luau builds (#342),
    // then a large range reduction. Keep expectations independent of the host.
    draw_tests::start(
        r#"
        local sin = math.sin
        local x = -math.pi / 4
        assert(not (sin(x) < -0.7071067811865475))
        assert(math.sin(-math.pi / 4) == -0.7071067811865475)
        assert(math.cos(-7.4912109375) == 0.354865963825864)
        assert(math.tan(-7.5869140625) == -3.6549220165896426)
        assert(math.asin(-0.994140625) == -1.4624902235184056)
        assert(math.acos(0.125) == 1.445468495626831)
        assert(math.atan(-7.9990234375) == -1.446426306403684)
        assert(math.atan2(-7.5693359375, -3.6171875) == -2.016586831711046)
        assert(sin(1.7976931348623157e308) == 0.004961954789184062)
        -- Native pow rounds the first square differently on Windows and the second on Linux.
        local pow = math.pow
        local a, b = -0.4543970439667102, 0.3618774029684835
        assert(pow(a, 2) == a * a and math.pow(b, 2) == b * b)
        return {init=function() end, update=function() end, draw=function() end}
        "#,
        Delivery::OfflineReplay,
    );
}

fn generate() -> Vec<u8> {
    let upstream = raw(PROBE);
    let (build, disabled, policy) = classification::expand(&upstream);
    let grants = profiles(&policy);
    access::verify(&policy, &grants).unwrap_or_else(|error| panic!("{error}"));
    // Only the effective Texture inputs. Target, test profile, Editor,
    // peer identity and unrelated Game grants do not change a project proof.
    let mut texture = build.clone();
    for key in ["target", "test_debug_assertions", "membership_sha256"] {
        texture.as_object_mut().unwrap().remove(key).unwrap();
    }
    texture["compiler"]
        .as_object_mut()
        .unwrap()
        .remove("Editor_and_document")
        .unwrap();
    let inputs = serde_json::to_vec(&(
        texture,
        &grants["Texture"],
        crate::cartridge::generation::POLICY,
    ))
    .unwrap();
    assert_eq!(
        format!("{:x}", sha2::Sha256::digest(inputs)),
        crate::cartridge::generation::QUALIFICATION,
        "review Texture behavior and meter before refreshing project qualification"
    );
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
    let generated: Value = serde_json::from_slice(&first).unwrap();
    let build = &generated["build"];
    let compiler = &build["compiler"];
    let actual = json!({
        "vector_width": build["vector_width"].clone(),
        "codegen": build["codegen"].clone(),
        "longjmp": build["longjmp"].clone(),
        "max_cstack": build["max_cstack"].clone(),
        "compiler": {
            "Game_and_probe": {
                "optimization_level": compiler["Game_and_probe"]["optimization"].clone(),
                "debug_level": compiler["debug"].clone(),
                "type_info_level": compiler["type_info"].clone(),
                "coverage_level": compiler["coverage"].clone(),
            },
            "Editor_and_document": {
                "optimization_level": compiler["Editor_and_document"]["optimization"].clone(),
                "debug_level": compiler["debug"].clone(),
                "type_info_level": compiler["type_info"].clone(),
                "coverage_level": compiler["coverage"].clone(),
            },
        },
    });
    let manifest = conformance::manifest();
    let linked = &manifest["linked"];
    let declared = json!({
        "vector_width": linked["vector_width"].clone(),
        "codegen": linked["codegen"].clone(),
        "longjmp": linked["longjmp"].clone(),
        "max_cstack": linked["max_cstack"].clone(),
        "compiler": linked["compiler"].clone(),
    });
    assert_eq!(
        declared, actual,
        "conformance manifest linked inventory differs from actual build JSON"
    );
    let target = std::env::var_os("CARGO_TARGET_DIR").unwrap_or_else(|| "target".into());
    fs::create_dir_all(&target).unwrap();
    let path = Path::new(&target).join(access::OUTPUT);
    if !path.try_exists().unwrap() {
        fs::write(&path, first).unwrap();
    }
    access::fresh(&second, &fs::read(path).unwrap()).unwrap_or_else(|error| panic!("{error}"));
}

fn transcript(rows: Surface) -> BTreeMap<String, Value> {
    conformance::filter_transcript(rows)
}

#[test]
fn shared_fragment_matches_raw_vm_and_typed_expectation() {
    let fragment = conformance::load_fragment();
    assert_eq!(fragment.slices.len(), 2, "shared arithmetic/closure slices");
    let actual = transcript(raw(&conformance::raw_source(&fragment.fixture)));
    conformance::check_transcript(&fragment.expected, &actual).unwrap_or_else(|e| panic!("{e}"));
    let empty = BTreeMap::new();
    let error = conformance::check_transcript(&empty, &actual).unwrap_err();
    assert!(error.contains("zero executed"), "{error}");
    for slice in &fragment.slices {
        assert!(slice["case"] == "basic.luau" || slice["case"] == "closure.luau");
        assert!(slice["start_line"].as_u64().unwrap() >= 1);
        assert!(slice["sha256"].as_str().unwrap().len() == 64);
    }
    println!(
        "shared fragment {}: {} raw rows, {} slices",
        fragment.id,
        actual.len(),
        fragment.slices.len()
    );
}

#[test]
fn harness_only_privileges_are_excluded_from_game() {
    crate::ax_compile_worker();
    let fragment = conformance::load_fragment();
    for excluded in [
        "collectgarbage",
        "loadstring",
        "getfenv",
        "setfenv",
        "print",
    ] {
        assert!(
            !fragment.fixture.contains(excluded),
            "fixture contains harness-only {excluded}"
        );
    }
    let manifest = conformance::manifest();
    let cases = manifest["corpus"]["cases"].as_array().unwrap();
    for privilege in ["collectgarbage", "loadstring"] {
        assert!(
            cases.iter().any(|c| c["class"] == "upstream_only"
                && c["reason"].as_str().unwrap().contains(privilege)),
            "missing upstream-only exclusion for {privilege}"
        );
    }
    // Base libraries in the locked raw state include _G but are not the upstream
    // harness: it registers collectgarbage/loadstring and silences print separately.
    let raw_rows = raw(
        "assert(type(_G) == 'table' and type(collectgarbage) == 'nil' and type(loadstring) == 'nil' and type(print) == 'function')\nreturn { ok = true }",
    );
    assert_eq!(raw_rows["ok"]["value"], json!(true));
    use crate::{
        cartridge::{Layout, Manifest, Mode},
        game::{Context, Game},
    };
    let manifest = Manifest {
        contract_version: 1,
        modes: &[Mode {
            id: "solo",
            layouts: &[Layout {
                players: 1,
                team_sizes: &[],
            }],
        }],
        expected_match_duration: None,
    };
    let context = Context {
        version: 1,
        mode: "solo".into(),
        teams: vec![None],
        seed: 1,
        params: Default::default(),
    };
    for (name, body) in [
        ("collectgarbage", "collectgarbage()"),
        ("print", "print('x')"),
    ] {
        let game = format!(
            "return {{ init = function() {body} end, update = function() end, draw = function() end }}"
        );
        let error = Game::start(&manifest, context.clone(), &game, Delivery::OfflineReplay)
            .err()
            .unwrap_or_else(|| panic!("Game exposed harness-only {name}"));
        assert!(error.contains("Game error during init"), "{name}: {error}");
        println!("{name} excluded from Game: {error}");
    }
    let source = "return { init = function() loadstring('return 1') end, update = function() end, draw = function() end }";
    let error = crate::game::check_source(source).unwrap_err().to_string();
    assert!(
        error.contains("reserves") && error.contains("loadstring"),
        "{error}"
    );
    println!("harness-only exclusion: {error}");
}

#[test]
fn budgeted_updates_collect_incrementally_and_restore() -> Result<(), String> {
    crate::ax_compile_worker();
    let context = crate::game::Context {
        version: 1,
        mode: "test".into(),
        teams: vec![None],
        seed: 0,
        params: BTreeMap::new(),
    };
    let diagnostics = super::Diagnostics::default();
    let source = r#"return {
        init = function() end,
        draw = function() end,
        update = function()
            local axis = ax.input(1).axis
            if axis == 1 then error('expected failure') end
            local size = 16384
            if axis >= 2 then size = 64 * 1024 end
            string.rep("a", size)
        end
    }"#;
    let mut vm = super::Vm::new(
        source,
        &context,
        None,
        None,
        Some(diagnostics.clone()),
        &[],
        0,
    )
    .map_err(String::from)?;
    let l = vm.l;
    let base = unsafe { super::diagnostic::luau_bytes(l) };
    assert_eq!(unsafe { lua_gc(l, LUA_GCISRUNNING, 0) }, 0);
    assert_eq!(diagnostics.update_luau_peak(), None);
    let small = crate::Sample::default();
    let mut heavy = small;
    heavy.vectors[0][0] = 2;
    let mut fault = small;
    fault.vectors[0][0] = 1;
    let mut expected = 0;
    let mut update = |vm: &mut super::Vm, sample: crate::Sample| -> Result<usize, String> {
        vm.update(&[sample], &mut Vec::new(), &mut Default::default())
            .map_err(String::from)?;
        assert_eq!(unsafe { lua_gc(vm.l, LUA_GCISRUNNING, 0) }, 0);
        let n = unsafe { super::diagnostic::luau_bytes(vm.l) };
        expected = expected.max(n);
        assert_eq!(diagnostics.update_luau_peak(), Some(expected));
        Ok(n)
    };
    let mut backlog = 0;
    for _ in 0..3 {
        backlog = update(&mut vm, small)?;
    }
    assert!(backlog > base + (8 << 10), "{base} {backlog}");
    let swept = update(&mut vm, heavy)?;
    assert!(swept < base + (8 << 10), "{base} {backlog} {swept}");
    let saved = update(&mut vm, small)?;
    assert!(saved > base + (8 << 10), "{base} {saved}");
    let image = vm.save();
    let mut straight = Vec::new();
    for _ in 0..12 {
        straight.push(update(&mut vm, small)?);
    }
    assert!(
        straight.windows(2).filter(|p| p[1] < p[0]).count() >= 2,
        "{straight:?}"
    );
    assert!(
        straight.iter().all(|&n| n >= base && n < base + (64 << 10)),
        "{straight:?}"
    );
    assert!(
        straight.iter().filter(|&&n| n < base + (8 << 10)).count() >= 2,
        "{straight:?}"
    );
    vm.restore(&image).map_err(|e| format!("restore: {e}"))?;
    assert_eq!(unsafe { lua_gc(l, LUA_GCISRUNNING, 0) }, 0);
    assert_eq!(unsafe { super::diagnostic::luau_bytes(l) }, saved);
    let mut restored = Vec::new();
    for _ in 0..12 {
        restored.push(update(&mut vm, small)?);
    }
    assert_eq!(restored, straight);
    let peak = diagnostics.update_luau_peak();
    assert!(
        vm.update(&[fault], &mut Vec::new(), &mut Default::default())
            .is_err()
    );
    assert_eq!(diagnostics.update_luau_peak(), peak);
    assert_eq!(unsafe { lua_gc(l, LUA_GCISRUNNING, 0) }, 0);
    Ok(())
}
