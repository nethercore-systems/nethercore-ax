//! Reviewed membership and decisions, independent of which globals a host installs.
use super::{Surface, Value, json, signatures};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    process::Command,
};

// Common.h stores each registered name as a C string. Check the unmodified
// image: even referencing FValue::list pulls extra archive members into the link.
// The independent symbol digest below guards against incidental string matches.
fn flags(root: &Path) -> Surface {
    let mut candidates = Surface::new();
    for part in [
        "VM", "Ast", "Bytecode", "Compiler", "Common", "Config", "Require", "Inliner",
    ] {
        for file in fs::read_dir(root.join(part).join("src")).unwrap() {
            let file = file.unwrap().path();
            if file.extension().is_none_or(|e| e != "cpp") {
                continue;
            }
            for line in fs::read_to_string(file).unwrap().lines() {
                let Some((prefix, args)) = line.split_once("VARIABLE(") else {
                    continue;
                };
                if !prefix.starts_with("LUAU_") || !prefix.contains("FAST") {
                    continue;
                }
                let args = args.split_once(')').unwrap().0;
                let (name, default) = args.split_once(',').unwrap_or((args, "false"));
                insert(&mut candidates, name, json!(default.trim())).unwrap();
            }
        }
    }
    let shortest = candidates.keys().map(String::len).min().unwrap();
    let image = fs::read(std::env::current_exe().unwrap()).unwrap();
    let mut flags = Surface::new();
    // The preceding bytes need not end in NUL. Avoid decoding a whole binary
    // as text or rescanning debug information once per candidate.
    for bytes in image.split_inclusive(|b| *b == 0) {
        if bytes.len() > shortest && bytes.last() == Some(&0) {
            for (name, value) in &candidates {
                if bytes[..bytes.len() - 1].ends_with(name.as_bytes()) {
                    flags.insert(name.clone(), value.clone());
                }
            }
        }
    }
    // Independent test and Console PDB publics and Linux nm: sorted FFlag/DFFlag/FInt/DFInt
    // names, LF-separated without a trailing newline. Counts alone missed a swap.
    let names = flags.keys().cloned().collect::<Vec<_>>();
    assert_eq!(
        format!("{:x}", Sha256::digest(names.join("\n"))),
        "9f2e1ac2987b963e56584d3842dd44c1237dcd3abbc20862a1ecff4fc83b28ae",
        "review linked flag membership: {names:?}"
    );
    flags
}

fn build() -> (Value, PathBuf) {
    let target = std::env::consts::ARCH.to_owned() + "-" + std::env::consts::OS;
    let version = Command::new("rustc").arg("-vV").output().unwrap();
    let version = String::from_utf8(version.stdout).unwrap();
    let host = version
        .lines()
        .find_map(|s| s.strip_prefix("host: "))
        .unwrap();
    assert!(
        host.starts_with(std::env::consts::ARCH) && host.contains(std::env::consts::OS),
        "native tests only: {target}"
    );
    let output = Command::new(env!("CARGO"))
        .args([
            "metadata",
            "--offline",
            "--locked",
            "--format-version",
            "1",
            "--filter-platform",
            host,
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "locked Cargo metadata unavailable");
    let meta: Value = serde_json::from_slice(&output.stdout).unwrap();
    let lock = toml_edit::Document::parse(include_str!("../../Cargo.lock")).unwrap();
    let mut chain = json!({});
    let mut src = PathBuf::new();
    for name in ["mlua", "mlua-sys", "luau0-src", "libm"] {
        let mut packages = meta["packages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["name"] == name);
        let pkg = packages.next().unwrap();
        assert!(packages.next().is_none());
        let node = meta["resolve"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["id"] == pkg["id"])
            .unwrap();
        let entry = lock["package"]
            .as_array_of_tables()
            .unwrap()
            .iter()
            .find(|p| {
                p["name"].as_str() == Some(name) && p["version"].as_str() == pkg["version"].as_str()
            })
            .unwrap();
        chain[name] = json!({"version":pkg["version"],"features":node["features"],"checksum":entry["checksum"].as_str().unwrap()});
        if name == "luau0-src" {
            src = Path::new(pkg["manifest_path"].as_str().unwrap())
                .parent()
                .unwrap()
                .join("luau/VM/src");
        }
    }
    assert_eq!(
        chain["luau0-src"]["checksum"],
        "ab2f621c6f730cd6bce953ba86144e1c3acd1e7b4f0032bfac14d31ea2c9fb34",
        "review registrations and flags on upgrade"
    );
    assert_eq!(chain["mlua"]["features"], json!(["luau"]));
    assert_eq!(chain["libm"]["features"], json!(["arch", "default"]));
    // A package bump alone must not bless new tokens, productions or AST nodes.
    let ast = src.ancestors().nth(2).unwrap().join("Ast");
    for (path, expected) in [
        (
            "src/Lexer.cpp",
            "b6b3c51611cc33224df397c2d64899d9f2969b92941b96b0b15011e9bf8bdd7b",
        ),
        (
            "src/Parser.cpp",
            "9c0ec3ed7fd4c3acf74e7dffb0f5ab662ab8c2fb0425bb8af9197028d78a9bb5",
        ),
        (
            "include/Luau/Ast.h",
            "f8d63ddaf6e62165764a599f038b987fd7f69807357555b232770e00a74906a0",
        ),
    ] {
        let digest = Sha256::digest(fs::read(ast.join(path)).unwrap());
        assert_eq!(
            format!("{digest:x}"),
            expected,
            "review {path} against game/source/corpus.rs"
        );
    }
    assert_eq!(chain["mlua-sys"]["features"], json!(["luau", "luau0-src"]));
    (
        json!({"target":host,"packages":chain,"vector_width":3,"codegen":false,"max_cstack":1000000,
        "test_debug_assertions":cfg!(debug_assertions),"longjmp":false,
        "flag_source":"FValue names in linked image, symbol-set checked; Common.h defaults, no AX overrides or mlua JIT",
        "flags":flags(src.ancestors().nth(2).unwrap()),
        "compiler":{"Game_and_probe":{"optimization":0},"Editor_and_document":{"optimization":1},"debug":1,"coverage":0,"type_info":0,"other":"mlua Compiler::new defaults"}}),
        src,
    )
}

// Only the locked VM's literal luaL_Reg declarations. Include the alternate
// arrays, then account explicitly for their gates and out-of-array bindings.
fn registrations(src: &Path) -> (BTreeSet<String>, Surface) {
    let mut expected = BTreeSet::new();
    let mut disabled = Surface::new();
    for (file, lib) in [
        ("base", ""),
        ("bit", "bit32"),
        ("buf", "buffer"),
        ("class", "class"),
        ("coro", "coroutine"),
        ("db", "debug"),
        ("math", "math"),
        ("os", "os"),
        ("str", "string"),
        ("tab", "table"),
        ("utf8", "utf8"),
        ("vec", "vector"),
    ] {
        let text = fs::read_to_string(src.join(format!("l{file}lib.cpp"))).unwrap();
        if lib == "class" {
            disabled.insert(lib.into(), json!("DebugLuauUserDefinedClassesRuntime"));
        } else if !lib.is_empty() {
            expected.insert(lib.into());
        }
        for block in text.split("static const luaL_Reg ").skip(1) {
            for name in block
                .split_once("};")
                .unwrap()
                .0
                .lines()
                .filter_map(|s| s.trim().strip_prefix("{\"")?.split_once('"').map(|p| p.0))
            {
                let path = if lib.is_empty() {
                    name.to_owned()
                } else {
                    format!("{lib}.{name}")
                };
                let gate = match lib {
                    "class" => Some("DebugLuauUserDefinedClassesRuntime"),
                    "buffer" if block.starts_with("buffervectorlib") => {
                        Some(if name.ends_with('4') {
                            "DebugLuauBufferVectorLibrary && width=4"
                        } else {
                            "DebugLuauBufferVectorLibrary"
                        })
                    }
                    "coroutine" if name == "finally" => Some("LuauCoroutineFinally"),
                    _ => None,
                };
                if let Some(gate) = gate {
                    disabled.insert(path, json!(gate));
                } else {
                    expected.insert(path);
                }
            }
        }
    }
    expected.extend("_G _VERSION ipairs pairs pcall xpcall unpack coroutine.resume math.pi math.huge math.nan math.e math.phi math.sqrt2 math.tau utf8.charpattern vector.zero vector.one".split_whitespace().map(str::to_owned));
    (expected, disabled)
}

fn reconcile(
    expected: &BTreeSet<String>,
    disabled: &Surface,
    actual: &Surface,
) -> Result<(), String> {
    for path in actual.keys() {
        if disabled.contains_key(path) {
            return Err(format!("feature-off: {path}"));
        }
        if !expected.contains(path) {
            return Err(format!("unclassified: {path}"));
        }
    }
    for path in expected {
        if !actual.contains_key(path) {
            return Err(format!("stale: {path}"));
        }
    }
    Ok(())
}

fn decision(profile: &str, path: &str) -> Value {
    let game = profile == "Game";
    let doc = profile.starts_with("Document.");
    let family = path.split('.').next().unwrap();
    let (status, group, reason, evidence) = match path {
        "$" if doc => (
            "modified",
            "environment",
            "writable document globals",
            "tests/support/document.rs",
        ),
        "$" => (
            "modified",
            "environment",
            "host-selected frozen environment",
            "ADR 0010",
        ),
        "assert" | "error" => (
            "supported",
            "base",
            "protected call diagnostics",
            "src/host.rs; src/game/authority.luau; document.rs",
        ),
        "pcall" | "xpcall" if game => (
            "supported",
            "base",
            "Luau catches guest errors while Game retains host stops",
            "#348; docs/core-vm.md",
        ),
        "pcall" | "xpcall" => (
            "pending qualification",
            "base",
            "HostVm can lose an allocator refusal caught inside Luau",
            "#348; src/host.rs",
        ),
        "math.pow" if profile == "Texture" => (
            "modified",
            "texture",
            "use the same deterministic scalar power as Game",
            "src/host/scalar.rs",
        ),
        "select" | "type" | "math" | "math.isfinite" | "math.floor" | "math.sqrt" | "math.lerp"
        | "buffer"
            if profile == "Texture" =>
        {
            (
                "supported",
                "texture",
                "fixed work in a disposable texture invocation",
                "src/cartridge/generation/guest.rs",
            )
        }
        "buffer.writeu8" | "buffer.writeu32" if profile == "Texture" => (
            "modified",
            "texture",
            "guard the native cast before the upstream write",
            "src/cartridge/generation/call.luau",
        ),
        "buffer.create" | "buffer.copy" | "buffer.fill" if profile == "Texture" => (
            "modified",
            "texture",
            "charge the entire byte range before the upstream operation",
            "src/cartridge/generation/guest.rs",
        ),
        "select" if game => (
            "supported",
            "base",
            "Game argument selection",
            "src/host.rs",
        ),
        "type" | "typeof" | "rawequal" | "rawget" | "rawset" if game => (
            "supported",
            "base",
            "value inspection and raw access preserve read-only tables",
            "docs/core-vm.md #341",
        ),
        "ipairs" if game => (
            "modified",
            "table",
            "native ordered prefix in direct for loops only",
            "docs/core-vm.md #343",
        ),
        "table" if game => (
            "modified",
            "table",
            "read-only subset of the pinned library",
            "docs/core-vm.md #343",
        ),
        "table.getn" | "table.insert" | "table.remove" if game => (
            "modified",
            "table",
            "fixed integer probes for sparse borders and metered native shifts",
            "docs/core-vm.md #343",
        ),
        "table.clone" | "table.pack" if game => (
            "supported",
            "table",
            "shallow copies and counted lists within the Game heap",
            "docs/core-vm.md #343",
        ),
        "table.freeze" | "table.isfrozen" if game => (
            "supported",
            "table",
            "native shallow protection, with a separate visited set for draw views",
            "docs/core-vm.md #343",
        ),
        "table.create" | "table.move" | "table.find" if game => (
            "modified",
            "table",
            "check integer conversion and prepay the native range or search bound",
            "docs/core-vm.md #343",
        ),
        "table.concat" | "table.unpack" | "unpack" if game => (
            "modified",
            "table",
            "use the Game list boundary for an omitted end and charge bytes or entries",
            "docs/core-vm.md #343",
        ),
        "table.sort" if game => (
            "modified",
            "table",
            "native sort on a dense snapshot with metered comparisons and checked writeback",
            "docs/core-vm.md #343",
        ),
        "next" | "pairs" | "table.foreach" if game => (
            "pending qualification",
            "table",
            "object-key traversal exposes allocation order",
            "docs/core-vm.md #343",
        ),
        "rawlen" if game => (
            "pending qualification",
            "table",
            "identical writes can give different native sparse borders on independent heaps",
            "docs/core-vm.md #343",
        ),
        "table.foreachi" if game => (
            "pending qualification",
            "table",
            "callbacks observe the native sparse border fixed at entry",
            "docs/core-vm.md #343",
        ),
        "table.clear" | "table.maxn" if game => (
            "pending qualification",
            "table",
            "unpolled scans include empty allocated slots",
            "docs/core-vm.md #343",
        ),
        "string" | "@meta.string" | "@meta.string.__index" if game => (
            "modified",
            "string",
            "global and method lookup share one read-only string library",
            "docs/core-vm.md #344",
        ),
        "string.len" | "@meta.string.__index.len" if game => (
            "supported",
            "string",
            "native byte length",
            "docs/core-vm.md #344",
        ),
        "string.byte" | "string.sub" | "@meta.string.__index.byte" | "@meta.string.__index.sub"
            if game =>
        {
            (
                "modified",
                "string",
                "native byte ranges with checked signed index conversion",
                "docs/core-vm.md #344",
            )
        }
        "string.lower"
        | "string.upper"
        | "string.reverse"
        | "@meta.string.__index.lower"
        | "@meta.string.__index.upper"
        | "@meta.string.__index.reverse"
            if game =>
        {
            (
                "modified",
                "string",
                "native byte transforms with prepaid scans and C locale case rules",
                "docs/core-vm.md #344",
            )
        }
        "string.char" | "@meta.string.__index.char" | "utf8.char" if game => (
            "modified",
            "string",
            "native constructors with checked numeric conversions",
            "docs/core-vm.md #344",
        ),
        "string.rep" | "@meta.string.__index.rep" if game => (
            "modified",
            "string",
            "checked count and prepaid output before native repetition",
            "docs/core-vm.md #344",
        ),
        "string.find"
        | "string.match"
        | "string.gmatch"
        | "string.gsub"
        | "@meta.string.__index.find"
        | "@meta.string.__index.match"
        | "@meta.string.__index.gmatch"
        | "@meta.string.__index.gsub"
            if game =>
        {
            (
                "modified",
                "string",
                "native search, captures and substitutions with metered attempts and output",
                "docs/core-vm.md #344",
            )
        }
        "string.split" | "@meta.string.__index.split" if game => (
            "modified",
            "string",
            "native delimiter split with prepaid scan and field storage",
            "docs/core-vm.md #344",
        ),
        "string.pack"
        | "string.unpack"
        | "string.packsize"
        | "@meta.string.__index.pack"
        | "@meta.string.__index.unpack"
        | "@meta.string.__index.packsize"
            if game =>
        {
            (
                "modified",
                "string",
                "native binary layouts with checked conversions and prepaid work",
                "docs/core-vm.md #344",
            )
        }
        "utf8" if game => (
            "modified",
            "utf8",
            "read-only text library with guarded byte positions",
            "docs/core-vm.md #344",
        ),
        "utf8.len" | "utf8.offset" | "utf8.codepoint" if game => (
            "modified",
            "utf8",
            "native scans with checked signed indices and prepaid work",
            "docs/core-vm.md #344",
        ),
        "utf8.charpattern" if game => (
            "supported",
            "utf8",
            "native byte pattern for iterating valid text",
            "docs/core-vm.md #344",
        ),
        "utf8.codes" if game => (
            "modified",
            "utf8",
            "native iterator with checked cursor and prepaid text scan",
            "docs/core-vm.md #344",
        ),
        "tostring" if game => (
            "modified",
            "formatting",
            "native scalar text without object identity",
            "docs/core-vm.md #344",
        ),
        "string.format" | "@meta.string.__index.format" if game => (
            "modified",
            "formatting",
            "checked integer, text and scalar formats",
            "docs/core-vm.md #344",
        ),
        "math" if game => (
            "modified",
            "math",
            "read-only subset of the pinned library",
            "docs/core-vm.md #342",
        ),
        "math.abs" | "math.ceil" | "math.floor" | "math.round" | "math.clamp" | "math.min"
        | "math.max" | "math.sign" | "math.sqrt" | "math.modf" | "math.deg" | "math.rad"
        | "math.isfinite" | "math.isinf" | "math.isnan" | "math.huge" | "math.nan" | "math.e"
        | "math.phi" | "math.sqrt2" | "math.tau" | "math.pi" | "math.lerp" | "math.map"
        | "math.fmod"
            if game =>
        {
            (
                "supported",
                "math",
                "native scalar operations and constants",
                "docs/core-vm.md #342",
            )
        }
        "math.sin" | "math.cos" | "math.tan" | "math.asin" | "math.acos" | "math.atan"
        | "math.atan2" | "math.pow"
            if game =>
        {
            (
                "modified",
                "math",
                "Luau arguments with a shared scalar libm for angles and powers",
                "docs/core-vm.md #342",
            )
        }
        "math.frexp" if game => (
            "modified",
            "math",
            "native binary decomposition of finite numbers",
            "docs/core-vm.md #342",
        ),
        "math.ldexp" if game => (
            "modified",
            "math",
            "native binary scaling with a checked signed exponent",
            "docs/core-vm.md #342",
        ),
        "math.noise" if game => (
            "modified",
            "math",
            "native noise with numeric coordinates checked before rounding to signed cells",
            "docs/core-vm.md #342",
        ),
        "math.random" if game => (
            "modified",
            "random",
            "checked numeric bounds on the session stream",
            "docs/core-vm.md #342",
        ),
        "math.randomseed" if game => (
            "intentionally denied",
            "random",
            "only the host seeds Game",
            "src/game/authority.luau",
        ),
        "buffer" if game => (
            "modified",
            "buffer",
            "read-only library for mutable bytes in the Game arena",
            "docs/core-vm.md #346",
        ),
        "buffer.len" if game => (
            "supported",
            "buffer",
            "native stored byte length",
            "docs/core-vm.md #346",
        ),
        "buffer.create" | "buffer.fromstring" | "buffer.tostring" | "buffer.readstring"
        | "buffer.writestring" | "buffer.copy" | "buffer.fill"
            if game =>
        {
            (
                "modified",
                "buffer",
                "check lengths and prepay native zeroing and transfers",
                "docs/core-vm.md #346",
            )
        }
        "buffer.readi8" | "buffer.readu8" | "buffer.readi16" | "buffer.readu16"
        | "buffer.readi32" | "buffer.readu32" | "buffer.writei8" | "buffer.writeu8"
        | "buffer.writei16" | "buffer.writeu16" | "buffer.writei32" | "buffer.writeu32"
        | "buffer.readbits" | "buffer.writebits" | "buffer.readf32" | "buffer.readf64"
        | "buffer.writef32" | "buffer.writef64"
            if game =>
        {
            (
                "modified",
                "buffer",
                "native fields with checked indices, integer casts and finite float writes",
                "docs/core-vm.md #346",
            )
        }
        "bit32" | "bit32.arshift" | "bit32.band" | "bit32.bnot" | "bit32.bor" | "bit32.btest"
        | "bit32.bxor" | "bit32.byteswap" | "bit32.countlz" | "bit32.countrz" | "bit32.extract"
        | "bit32.lrotate" | "bit32.lshift" | "bit32.replace" | "bit32.rrotate" | "bit32.rshift"
            if game =>
        {
            (
                "modified",
                "bit32",
                "checked numeric operands before native integer conversion",
                "docs/core-vm.md #345",
            )
        }
        "editor_clock" if profile == "Editor.on" => (
            "supported",
            "clock",
            "requested elapsed-time grant",
            "src/host.rs",
        ),
        "editor_clock" => (
            "intentionally denied",
            "clock",
            "no requested and authorized clock",
            "ADR 0010",
        ),
        "ax.random_u16" | "random_u16" if game => (
            "modified",
            "random",
            signatures::find(path).unwrap().phase,
            "src/game/authority.luau",
        ),
        _ if family == "ax" && game => (
            "supported",
            "Game API",
            signatures::find(path).map_or("read-only Game API and context", |call| call.phase),
            "src/game/authority.luau",
        ),
        _ if matches!(family, "ax" | "random_u16") || (family == "project" && !doc) => (
            "intentionally denied",
            "role",
            "other role's service",
            "ADR 0008",
        ),
        "project.save" if profile != "Document.save" => (
            "intentionally denied",
            "document",
            "save not granted",
            "document.rs: Project::grant",
        ),
        "project.edit" | "project.undo" | "project.redo" if profile == "Document.read" => (
            "intentionally denied",
            "document",
            "read-only lease",
            "document.rs: Project::grant",
        ),
        _ if family == "project" => (
            "supported",
            "document",
            "scoped document lease",
            "ADR 0011; document.rs: Project::grant",
        ),
        "os.difftime" => (
            "pending qualification",
            "time arithmetic",
            "pure difference; no clock read, not yet qualified",
            "#350",
        ),
        "os" | "os.clock" | "os.date" | "os.time" => (
            "intentionally denied",
            "ambient time",
            "no ambient time or calendar; Editor clock is a separate grant",
            "ADR 0008; src/host.rs",
        ),
        "debug" | "debug.info" | "debug.traceback" => (
            "intentionally denied",
            "diagnostics",
            "no guest stack inspection",
            "#350",
        ),
        "print" => (
            "intentionally denied",
            "output",
            "no host log grant",
            "#350",
        ),
        "gcinfo" => (
            "intentionally denied",
            "GC counter",
            "host heap usage is not guest input",
            "#350",
        ),
        "collectgarbage" => (
            "intentionally denied",
            "GC control",
            "collection belongs to the host",
            "#350",
        ),
        "newproxy" => (
            "pending qualification",
            "proxy",
            "userdata identity and lifetime unqualified",
            "#350",
        ),
        "_G" | "getfenv" | "setfenv" => (
            "intentionally denied",
            "globals",
            "host selects the guest environment",
            "ADR 0008",
        ),
        "tostring" | "string.format" | "@meta.string.__index.format" => (
            "pending qualification",
            "formatting",
            "object identity text is not a stable representation",
            "#350",
        ),
        "load" | "loadstring" => (
            "intentionally denied",
            "dynamic code",
            "no guest compiler grant",
            "docs/machine.md",
        ),
        "require" | "loadfile" | "dofile" | "io" | "package" => (
            "intentionally denied",
            "host loading",
            "no filesystem loader; #217 fixed imports link offline",
            "ADR 0014",
        ),
        _ => (
            "pending qualification",
            family,
            "no family-wide qualification inferred from registration",
            "#333; docs/machine.md: Questions to settle with evidence",
        ),
    };
    let mut row = json!({"decision":status,"group":group,"rationale":reason,"evidence":evidence});
    if status == "pending qualification" {
        row["exit"] = json!(match path {
            "pcall" | "xpcall" =>
                "retain a caught memory stop at host return and check the profile's grants",
            "next" | "pairs" | "table.foreach" if game =>
                "prove stable ordered keys across allocations or enforce an ordered domain",
            "rawlen" if game =>
                "match Game length on the sparse control across independent heaps and hosts",
            "table.foreachi" if game =>
                "use a bounded upstream traversal with the Game endpoint and callback mutations",
            "table.clear" | "table.maxn" if game =>
                "meter allocated capacity before repeated scans of an emptied table",
            _ if game =>
                "#336 bounded cost and restored state, deterministic replay and #340 access checks",
            _ => "#336 metering and cancellation, explicit grant review and #340 access checks",
        });
    }
    row
}

fn insert(rows: &mut Surface, path: &str, row: Value) -> Result<(), String> {
    if rows.insert(path.to_owned(), row).is_some() {
        return Err(format!("duplicate: {path}"));
    }
    Ok(())
}

pub(super) const RESERVED: [&str; 5] = ["require", "loadstring", "loadfile", "dofile", "class"];
pub(super) const MEMBERSHIP: &str =
    "8df65b9b9216a0ab39155650191c8da04a92f1e2b3ba436714224471e08558c1";
pub(super) const PROFILES: [&str; 9] = [
    "Game",
    "Editor.off",
    "Editor.unrequested",
    "Editor.on",
    "Document.read",
    "Document.edit",
    "Document.save",
    "System",
    "Texture",
];

pub(super) fn expand(up: &Surface) -> (Value, Surface, Value) {
    let (mut build, src) = build();
    let (names, disabled) = registrations(&src);
    let globals = up
        .iter()
        .filter(|(k, _)| !k.starts_with('@') && *k != "$")
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    reconcile(&names, &disabled, &globals).unwrap();
    for gate in disabled.values() {
        let flag = gate.as_str().unwrap().split_whitespace().next().unwrap();
        assert_eq!(build["flags"][flag], "false", "review gate {flag}");
    }
    // AX-only paths come from the reviewed contract, never a guest observation.
    let mut paths: BTreeMap<_, _> = up
        .iter()
        .map(|(k, v)| (k.as_str(), v["kind"].as_str().unwrap()))
        .collect();
    for path in "ax project editor_clock random_u16
        project.list project.read project.edit project.undo project.redo project.save"
        .split_whitespace()
        .chain(signatures::GAME.iter().map(|call| call.path))
    {
        let kind = if matches!(path, "ax" | "project") {
            "table"
        } else {
            "function"
        };
        assert!(paths.insert(path, kind).is_none(), "duplicate: {path}");
    }
    // Negative controls, not registrations in the linked VM.
    let extras = [
        "collectgarbage",
        "load",
        "loadstring",
        "require",
        "loadfile",
        "dofile",
        "io",
        "package",
    ];
    for name in extras {
        let kind = if matches!(name, "io" | "package") {
            "table"
        } else {
            "function"
        };
        assert!(paths.insert(name, kind).is_none(), "now upstream: {name}");
    }
    let pin = format!("{:x}", Sha256::digest(serde_json::to_vec(&paths).unwrap()));
    assert_eq!(pin, MEMBERSHIP, "unreviewed path/kind membership");
    build["membership_sha256"] = json!(pin);
    let mut policy = json!({});
    for profile in PROFILES {
        let mut rows = Surface::new();
        for (path, kind) in &paths {
            let mut row = decision(profile, path);
            row["kind"] = json!(kind);
            row["origin"] = json!(if up.contains_key(*path) {
                "upstream"
            } else if extras.contains(path) {
                "CLI/embedding only"
            } else {
                "AX"
            });
            insert(&mut rows, path, row).unwrap();
        }
        assert_eq!(rows.len(), paths.len());
        policy[profile] = json!(rows);
    }
    println!(
        "{} upstream, {} paths x {} variants, {} feature-off",
        up.len(),
        paths.len(),
        PROFILES.len(),
        disabled.len()
    );
    (build, disabled, policy)
}

#[test]
fn drift_controls() {
    let names = BTreeSet::from(["string.sub".to_owned()]);
    let off = Surface::from([("class".into(), json!("flag"))]);
    let mut rows = Surface::new();
    assert_eq!(
        reconcile(&names, &off, &rows).unwrap_err(),
        "stale: string.sub"
    );
    insert(&mut rows, "string.sub", decision("Game", "string.sub")).unwrap();
    reconcile(&names, &off, &rows).unwrap();
    assert_eq!(
        insert(&mut rows, "string.sub", decision("Game", "string.sub")).unwrap_err(),
        "duplicate: string.sub"
    );
    rows.insert("string.new".into(), json!(null));
    assert_eq!(
        reconcile(&names, &off, &rows).unwrap_err(),
        "unclassified: string.new"
    );
    rows.insert("class".into(), json!(null));
    assert_eq!(
        reconcile(&names, &off, &rows).unwrap_err(),
        "feature-off: class"
    );
}
