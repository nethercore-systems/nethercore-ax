//! Headless authoring through the same Luau operations in separate trusted VMs.
use super::{Case, MESH, export_command, glb, hash, score};
use ax_core::{
    cartridge::export::document::{Access, Limits, Project},
    host::{HostVm, Profile},
};
use serde_json::json;
use std::{env, fs, process::Command, time::Instant};

const EDIT: &str = include_str!("../../examples/pickup/edit.luau");
const RECORDS: &str = include_str!("../../examples/pickup/records.toml");
const RULES: &str = include_str!("../../examples/pickup/records.luau");
pub(super) const LIMITS: Limits = Limits {
    input_bytes: 8192,
    history_bytes: 8192,
};

pub(super) fn run(vm: &HostVm, code: &str) {
    vm.run(|lua| lua.load(code).set_name("document-check").exec())
        .unwrap();
}

const READ: &str = r#"
    assert(require == nil and loadstring == nil and io == nil and os == nil and getfenv == nil)
    name = 'ax.toml'
    local catalog = assert(project.list())
    assert(catalog.documents[1] == name and catalog.documents[2] == nil)
    assert(next(catalog.assets) == 'pickup' and catalog.assets.pickup == 'mesh.json')
    assert(next(catalog.assets, 'pickup') == nil)
    function read() return assert(project.read(name)) end
    function check(amount, mesh, x, dirty)
        local d = read()
        local r = d.scene.records
        assert(d.dirty == dirty and d.scene.fields.amount.max == 40)
        assert(r.west.properties.amount == amount and r.west.mesh == mesh)
        assert(r.west.parent == 'lane' and r.west.translation[1] == x)
        assert(r.east.properties.amount == 10 and r.east.mesh == 'pickup')
        assert(r.west.properties['pickup type'] == 'healthpack' and r.lane.properties.start == 'west')
        return d
    end
    function reject(code, value, err)
        assert(value == nil and err.code == code, code)
        return err
    end
"#;

#[test]
fn gltf_input_limits_match_catalog_and_export() {
    use ax_core::cartridge::export::build_with_limit;
    let c = Case::new("gltf-limits");
    let dir = c.root.join("source");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("main.luau"), RULES).unwrap();
    fs::write(
        dir.join("ax.toml"),
        format!("mesh_source='mesh.gltf'\n{RECORDS}"),
    )
    .unwrap();
    let asset = dir.join("mesh.gltf");
    let text = include_str!("../../examples/pickup/mesh.gltf");
    let data = include_bytes!("../../examples/pickup/mesh.bin");
    fs::write(dir.join("mesh.bin"), data).unwrap();
    let open = |input_bytes| {
        Project::open(
            &dir,
            Limits {
                input_bytes,
                ..LIMITS
            },
        )
    };
    let reject = |cap, code: &str, expected: &str| {
        let err = open(cap).err().unwrap();
        assert_eq!(err.code, code);
        assert_eq!(err.detail, format!("mesh.gltf: {expected}"));
        assert_eq!(build_with_limit(&dir, cap).err().unwrap(), err.detail);
    };
    let mut padded = text.as_bytes().to_vec();
    padded.resize(65536, b' ');
    fs::write(&asset, &padded).unwrap();
    let total = 65536 + data.len();
    open(total).unwrap();
    reject(
        total - 1,
        "limit",
        "buffers[0].byteLength 84 exceeds 83 bytes; reduce the buffer and update byteLength",
    );
    let original = build_with_limit(&dir, total).unwrap();
    // Two independent models fit one at a time. Each still needs room for
    // its own JSON and BIN together.
    for name in ["pickup", "spare"] {
        let folder = dir.join(name);
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("mesh.gltf"), &padded).unwrap();
        fs::write(folder.join("mesh.bin"), data).unwrap();
    }
    let pair = RECORDS.replacen("mesh = \"pickup\"", "", 1)
        + "\n[meshes]\npickup='pickup/mesh.gltf'\nspare='spare/mesh.gltf'\n";
    fs::write(dir.join("ax.toml"), pair).unwrap();
    let project = open(total).unwrap();
    let (vm, _lease) = project.grant(Access::Edit).unwrap();
    run(
        &vm,
        "local m=assert(project.list()).assets assert(m.pickup and m.spare)",
    );
    assert_eq!(
        build_with_limit(&dir, total).unwrap().report().meshes.len(),
        2
    );
    fs::write(
        dir.join("ax.toml"),
        format!("mesh_source='mesh.gltf'\n{RECORDS}"),
    )
    .unwrap();
    reject(
        8192,
        "limit",
        "input exceeds JSON allowance of 8192 bytes (at least 8193 bytes); reduce source size",
    );
    padded.push(b' ');
    fs::write(&asset, &padded).unwrap();
    reject(
        total,
        "limit",
        "buffers[0].byteLength 84 exceeds 83 bytes; reduce the buffer and update byteLength",
    );
    let cap = (1 << 20) + data.len();
    padded.resize(1 << 20, b' ');
    fs::write(&asset, &padded).unwrap();
    open(cap).unwrap();
    assert_eq!(
        build_with_limit(&dir, cap).unwrap().bytes(),
        original.bytes()
    );
    padded.push(b' ');
    fs::write(&asset, padded).unwrap();
    reject(
        cap,
        "limit",
        "buffers[0].byteLength 84 exceeds 83 bytes; reduce the buffer and update byteLength",
    );
    open(cap + 1).unwrap();
    assert_eq!(
        build_with_limit(&dir, cap + 1).unwrap().bytes(),
        original.bytes()
    );
    fs::write(
        &asset,
        text.replace(r#""byteLength": 84"#, r#""byteLength": 0"#),
    )
    .unwrap();
    reject(
        total,
        "limit",
        "buffers[0].byteLength is zero; provide a nonempty buffer and set its matching byte length",
    );
    let bin = fs::OpenOptions::new()
        .write(true)
        .open(dir.join("mesh.bin"))
        .unwrap();
    fs::write(&asset, text).unwrap();
    bin.set_len(16_777_217).unwrap();
    reject(
        total,
        "invalid",
        "mesh.bin oversized (at least 85 bytes); restore the matching file: buffers[0].byteLength requires exactly 84 bytes",
    );
    fs::write(
        &asset,
        text.replace(r#""byteLength": 84"#, r#""byteLength": 16777216"#),
    )
    .unwrap();
    let cap = 32 << 20;
    reject(
        cap,
        "invalid",
        "mesh.bin oversized (at least 16777217 bytes); restore the matching file: buffers[0].byteLength requires exactly 16777216 bytes",
    );
    bin.set_len(16_777_216).unwrap();
    open(cap).unwrap();
    build_with_limit(&dir, cap).unwrap();
    bin.set_len(16_777_217).unwrap();
    fs::write(
        &asset,
        text.replace(r#""byteLength": 84"#, r#""byteLength": 16777217"#),
    )
    .unwrap();
    open(cap).unwrap();
    assert_eq!(
        build_with_limit(&dir, cap).unwrap().bytes(),
        original.bytes()
    );
    fs::write(
        &asset,
        text.replace(r#""byteLength": 84"#, r#""byteLength": 16777216"#),
    )
    .unwrap();
    bin.set_len(16_777_215).unwrap();
    reject(
        cap,
        "invalid",
        "mesh.bin truncated (16777215 bytes); restore the matching file: buffers[0].byteLength requires exactly 16777216 bytes",
    );
}

#[test]
fn gltf_catalog_and_cold_console_share_the_declared_source() {
    assert_eq!(catalog_console("mesh.gltf"), catalog_console("mesh.glb"));
}

fn catalog_console(source: &str) -> String {
    let c = Case::new(source);
    let dir = c.root.join("source");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("main.luau"), RULES).unwrap();
    fs::write(
        dir.join("ax.toml"),
        format!("mesh_source='{source}'\n{RECORDS}"),
    )
    .unwrap();
    let asset = dir.join(source);
    let data = include_bytes!("../../examples/pickup/mesh.bin");
    if source == "mesh.glb" {
        let packed = glb::pack(&glb::pickup().replace("0.75", "0.375"), data);
        fs::write(&asset, vec![0; LIMITS.input_bytes + 1]).unwrap();
        assert_eq!(Project::open(&dir, LIMITS).err().unwrap().code, "limit");
        fs::write(&asset, packed).unwrap();
    } else {
        let text = include_str!("../../examples/pickup/mesh.gltf");
        fs::write(&asset, text.replace("0.75", "0.375")).unwrap();
        fs::write(dir.join("mesh.bin"), data).unwrap();
    }
    let project = Project::open(&dir, LIMITS).unwrap();
    let (vm, _lease) = project.grant(Access::Edit).unwrap();
    run(
        &vm,
        &format!("assert(project.list().assets.pickup == '{source}')"),
    );
    run(
        &vm,
        r#"
        local d = project.read('ax.toml')
        local ok, err = project.edit('ax.toml', d.revision, (string.gsub(d.source, '^.-\n', '')))
        assert(not ok and err.code == 'scope')
    "#,
    );
    let cart = dir.join("game.axrom");
    let export = || export_command().arg(&dir).arg(&cart).output().unwrap();
    assert!(export().status.success());
    let good = hash(&cart);
    assert!(export().status.success());
    assert_eq!(hash(&cart), good);
    if source == "mesh.glb" {
        fs::write(&asset, b"glTF").unwrap();
        run(
            &vm,
            "local t,e = project.list(); assert(not t and e.code == 'invalid' and string.find(e.detail, 'mesh.glb', 1, true))",
        );
        assert!(!export().status.success());
        assert_eq!(hash(&cart), good);
        fs::remove_file(asset).unwrap();
    } else {
        // Restoring the modification time must not disguise a same-size edit.
        let sidecar = dir.join("mesh.bin");
        let time = fs::metadata(&sidecar).unwrap().modified().unwrap();
        let mut other = *data;
        other[0] ^= 1;
        fs::write(&sidecar, other).unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(&sidecar)
            .unwrap()
            .set_modified(time)
            .unwrap();
        run(
            &vm,
            "local t,e=project.list(); assert(not t and e.code=='invalid' and e.detail:find('mesh.bin changed',1,true))",
        );
        fs::write(dir.join("mesh.bin"), data).unwrap();
        run(&vm, "assert(project.list().assets.pickup == 'mesh.gltf')");
        fs::remove_file(dir.join("mesh.bin")).unwrap();
    }
    run(
        &vm,
        "local t,e = project.list(); assert(not t and e.code == 'io')",
    );
    assert!(!export().status.success());
    fs::rename(cart, c.cwd.join("game.axrom")).unwrap();
    fs::remove_dir_all(dir).unwrap();
    let r = c.run("gltf", "4", "--neutral", 0);
    assert_eq!(r["identity"]["rom_sha256"], good);
    assert_eq!(r["identity"]["mesh"]["id"], "pickup");
    assert_eq!(
        r["identity"]["mesh"]["bounds"],
        json!([[-0.5, -0.375, 0.0], [0.5, 0.375, 0.25]])
    );
    // The records game collects both markers on the first update.
    let mut expected = score(25, 10);
    expected["tick"] = json!(0);
    assert_eq!(r["result"], expected);
    println!("{source} last-good typed ROM {good}: {}", r["result"]);
    good
}

#[test]
fn shared_material_document() {
    use ax_core::cartridge::export::{build, validate};
    let c = Case::new("material-document");
    let dir = &c.cwd;
    let path = dir.join("ax.toml");
    fs::write(&path, RECORDS).unwrap();
    fs::write(dir.join("main.luau"), RULES).unwrap();
    fs::write(dir.join("mesh.json"), MESH).unwrap();
    let ordinary = build(dir).unwrap();
    let schema = r#"
[generators.tiles]
version = 1
dependencies = ["sample"]
[generators.tiles.params]
columns = { type="integer", default=2, min=1, max=256 }
light = { type="integer", default=[255, 0, 188, 0], min=0, max=255 }

[generators.deck]
version = 1
seeded = true
[generators.deck.params]
worn = { type="boolean", default=false }
gain = { type="number", default=0.5 }
"#;
    fs::write(&path, format!("{RECORDS}{schema}")).unwrap();
    // No generator is required to open the project, even after binding it.
    let project = Project::open(dir, LIMITS).unwrap();
    let (vm, _lease) = project.grant(Access::EditAndSave).unwrap();
    run(&vm, READ);
    run(
        &vm,
        r#"
        function edit(source)
            assert(project.edit(name, read().revision, source))
            return read()
        end
        function save() assert(project.save(name, read().revision)) end
        function check_pair(east, west)
            local d = read()
            local function columns(r)
                assert(r.mesh == "pickup")
                return d.materials[r.materials["1"]].params.columns
            end
            assert(columns(d.scene.records.east) == east and columns(d.scene.records.west) == west)
            assert(d.materials.landing.mode == "load" and d.materials.landing.last_bake == nil)
            return d
        end
        edit(read().source .. [[

[materials.landing]
generator = "tiles"
version = 1
width = 512
height = 512
layers = { base = "rgba8" }
params = { columns = 2 }
[materials.deck]
generator = "deck"
version = 1
width = 16
height = 8
seed = 4294967295
params = { worn = true, gain = 0.25 }
layers = { orm="rgba8", normal="rgba8", emissive="rgba8", specular="rgba8", transmission="rgba8" }
]])
        save()
    "#,
    );
    // An unbound recipe never participates in ordinary export or loads a script.
    fs::write(dir.join("tiles.luau"), "this is not a module").unwrap();
    assert_eq!(build(dir).unwrap().bytes(), ordinary.bytes());
    run(
        &vm,
        r#"
        local bound, n = read().source:gsub('mesh = "pickup"\ntranslation',
            'mesh = "pickup"\nmaterials = { 1 = "landing" }\ntranslation')
        assert(n == 2)
        assert(read().generators.tiles.params.light.default[1] == 255)
        edit(bound:gsub("255, 0, 188", "232, -0.0, 188"))
        edit(check_pair(2, 2).source:gsub("columns = 2", "columns = 4"))
        check_pair(4, 4)
        save()
    "#,
    );
    project.reload().unwrap();
    run(
        &vm,
        r#"
        local shared = check_pair(4, 4)
        assert(not shared.dirty and shared.generators.tiles.dependencies[1] == "sample")
        local light = shared.generators.tiles.params.light.default
        assert(light[1] == 232 and light[2] == 0 and 1 / light[2] > 0 and light[3] == 188)
        assert(shared.source:find("-0.0", 1, true))
        local deck = shared.materials.deck
        assert(deck.seed == 4294967295 and deck.params.worn and deck.params.gain == 0.25)
        shared.materials.landing.params.columns = 17
        check_pair(4, 4)
        local _, start = shared.source:find("[materials.landing]", 1, true)
        local finish = shared.source:find("[materials.deck]", start + 1, true)
        copy = shared.source:gsub('1 = "landing"', '1 = "west-tile"', 1)
            .. "\n[materials.west-tile]" .. shared.source:sub(start + 1, finish - 1)
            .. 'mode = "bake"\nlast_bake = "landing-r3"\n'
        local fork = edit(copy)
        pending = edit(copy:gsub("columns = 4 }\nmode", "columns = 8 }\nmode"))
        check_pair(4, 8)
        save()
        assert(project.undo(name, read().revision))
        local split = check_pair(4, 4)
        assert(split.source == fork.source and split.dirty)
        reject("stale", project.edit(name, fork.revision, shared.source))
        assert(project.undo(name, split.revision))
        local undone = check_pair(4, 4)
        assert(undone.source == shared.source and not undone.materials["west-tile"])
        assert(project.redo(name, undone.revision))
    "#,
    );
    run(
        &vm,
        r#"
        local before = read()
        local function bad(find, replacement, code)
            local i, j = copy:find(find, 1, true)
            assert(i, find)
            local candidate = copy:sub(1, i-1) .. replacement .. copy:sub(j+1)
            return reject(code or "invalid", project.edit(name, before.revision, candidate))
        end
        bad("version = 1", "version = 2")
        bad("version = 1\nwidth", "version = 2\nwidth")
        bad('["sample"]', '["sample", "sample"]')
        bad('["sample"]', '["tiles"]')
        bad('generator = "tiles"', 'generator = "missing"')
        bad('mesh = "pickup"\nmaterials', "materials")
        bad('1 = "landing"', '0 = "landing"')
        bad('1 = "landing"', '1 = "missing"')
        bad('base = "rgba8"', 'unknown = "rgba8"')
        bad('base = "rgba8"', 'base = "rgba"')
        bad("seed = 4294967295", "")
        bad("seed = 4294967295", "seed = 4294967296")
        bad("width = 512", "width = 512\nseed = 0")
        bad("width = 512", "width = 0")
        bad("width = 512\nheight = 512", "width = 4294967295\nheight = 4294967295")
        bad('mode = "bake"', 'mode = "auto"')
        bad('mode = "bake"', 'pixels = [32, 64, 96]')
        bad('last_bake = "landing-r3"', 'last_bake = 3')
        bad("max=256", "max=257", "scope")
        bad("[232, -0.0, 188, 0]", "[232, 188]", "scope")
        bad("default=2,", "default=0,")
        bad("worn = true", "worn = 1")
        bad("gain = 0.25", "gain = inf")
        bad("columns = 4", "light = [1, 2, 3]")
        bad("columns = 4", "light = [1, 2, 3, 256]")
        bad("columns = 4", "columns = 2.5")
        local err = bad("columns = 4", "columns = 257")
        assert(err.context == "materials" and err.record == "landing" and err.field == "columns")
        reject("invalid", project.edit(name, before.revision, copy .. "\n[materials.landing]\n"))
        assert(read().source == copy and read().revision == before.revision)
        assert(project.redo(name, before.revision))
        assert(read().source == pending.source and not read().dirty)
        assert(project.undo(name, read().revision))
    "#,
    );
    project.reload().unwrap();
    run(
        &vm,
        r#"
        local d = check_pair(4, 8)
        local west = d.materials["west-tile"]
        assert(not d.dirty and west.mode == "bake" and west.last_bake == "landing-r3")
        reject("history_empty", project.undo(name, d.revision))
        reject("history_empty", project.redo(name, d.revision))
    "#,
    );
    let error = build(dir).err().unwrap();
    assert!(
        error.starts_with("ax.toml:")
            && error.contains("landing (load)")
            && error.contains("UVs and tangents")
            && error.contains("slot 1"),
        "{error}"
    );
    let check = validate(dir, None, false).project.unwrap();
    assert_eq!(check.issues.len(), 1);
    assert_eq!(check.issues[0].detail, error);
    // Reopen in a fresh Editor. Clearing the last binding restores ordinary export.
    let reopened = Project::open(dir, LIMITS).unwrap();
    let (editor, _grant) = reopened.grant(Access::EditAndSave).unwrap();
    run(&editor, READ);
    run(
        &editor,
        r#"
        local d = read()
        assert(d.materials["west-tile"].last_bake == "landing-r3")
        local clear, n = d.source:gsub("materials = { 1 = [^}]+}", "materials = {}")
        assert(n == 2 and project.edit(name, d.revision, clear))
        assert(project.save(name, read().revision))
    "#,
    );
    assert_eq!(build(dir).unwrap().bytes(), ordinary.bytes());
}

fn authoring_command(dir: &std::path::Path, rom: &std::path::Path) -> Command {
    let mut cmd = Command::new(super::DEVKIT);
    cmd.env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .arg("script")
        .arg(dir)
        .arg("choose.luau")
        .arg(rom);
    cmd
}

fn tool_reply(out: std::process::Output, ok: bool) -> serde_json::Value {
    assert_eq!(out.status.code(), Some(if ok { 0 } else { 1 }), "{out:?}");
    assert!(out.stdout.len() < 16384);
    let reply: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(reply["version"], 1);
    assert_eq!(reply["ok"], ok);
    reply
}

#[test]
fn explicit_authoring_tool() {
    use std::process::Stdio;
    let c = Case::empty("explicit-tool");
    fs::create_dir(&c.cwd).unwrap();
    let dir = c.root.join("source");
    fs::create_dir(&dir).unwrap();
    let file = dir.join("ax.toml");
    let script = dir.join("choose.luau");
    let rom = c.cwd.join("game.axrom");
    let manifest = RECORDS.replace("\"number\"", "{ type = 'number', min = 1, max = 40 }");
    fs::write(dir.join("main.luau"), RULES).unwrap();
    fs::write(dir.join("mesh.json"), MESH).unwrap();
    c.put("session.json", super::SESSION);
    let command = || authoring_command(&dir, &rom);
    let tool = r#"
        assert(not require and not os and not io and not ax)
        -- Repeated small reads must not spend the whole host file grant.
        for i = 1, 512 do
            assert(project.read("ax.toml").scene.records.west.properties.amount == 25)
        end
        local seed = 17
        local d = assert(project.read("ax.toml"))
        local value = 1 + (seed * 7) % 40
        local text = d.source:gsub("amount = 25", "amount = "..value, 1)
        assert(project.edit("ax.toml", d.revision, text))
    "#;
    fs::write(&script, tool).unwrap();
    let create = || {
        fs::write(&file, &manifest).unwrap();
        let result = tool_reply(command().output().unwrap(), true);
        assert_eq!(result["build"]["rom_sha256"], hash(&rom));
        assert_eq!(
            result["build"]["rom_bytes"],
            fs::metadata(&rom).unwrap().len()
        );
        assert_eq!(result["build"]["saved"], true);
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            manifest.replace("amount = 25", "amount = 40")
        );
        result
    };
    assert_eq!(create(), create());
    let previous = hash(&rom);
    fs::write(&file, &manifest).unwrap();
    let intact = || {
        assert_eq!(hash(&rom), previous);
        assert_eq!(fs::read_to_string(&file).unwrap(), manifest);
        assert!(!file.with_added_extension("partial").exists());
        assert!(!rom.with_added_extension("partial").exists());
    };
    for (tail, code) in [
        ("project.read('../other.toml')", "scope"),
        (
            "project.save('ax.toml', project.read('ax.toml').revision)",
            "denied",
        ),
        ("error(string.rep('!', 65536))", "script"),
        ("return false", "script"),
    ] {
        fs::write(&script, format!("{tool}\n{tail}")).unwrap();
        let refusal = tool_reply(command().output().unwrap(), false);
        assert_eq!(refusal["error"]["code"], code, "{refusal}");
        if code == "scope" {
            assert_eq!(refusal["error"]["field"], "../other.toml");
        }
        intact();
    }

    fs::write(&script, format!("{tool}\nwhile true do end")).unwrap();
    let mut child = command()
        .arg("--cancel-on-eof")
        .stderr(Stdio::piped())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert!(child.try_wait().unwrap().is_none());
    drop(child.stdin.take());
    let reply = tool_reply(child.wait_with_output().unwrap(), false);
    assert_eq!(reply["error"]["code"], "cancelled", "{reply}");
    intact();

    fs::write(&script, tool).unwrap();
    for path in [&file, &rom] {
        let pending = path.with_added_extension("partial");
        fs::write(&pending, "other job").unwrap();
        let reply = tool_reply(command().output().unwrap(), false);
        assert_eq!(reply["error"]["code"], "publish", "{reply}");
        assert_eq!(fs::read_to_string(&pending).unwrap(), "other job");
        fs::remove_file(pending).unwrap();
        intact();
    }
    fs::write(dir.join("main.luau"), "invalid syntax").unwrap();
    let reply = tool_reply(command().output().unwrap(), false);
    assert_eq!(reply["error"]["code"], "compile", "{reply}");
    intact();

    // An ordinary export ignores the unselected tool. Both games run cold.
    fs::write(dir.join("main.luau"), RULES).unwrap();
    fs::write(&script, "error('never run')").unwrap();
    let edited = c.run("edited", "4", "--neutral", 0);
    let mut want = score(40, 10);
    want["tick"] = json!(0);
    assert_eq!(edited["result"], want);
    let out = export_command().arg(&dir).arg(&rom).output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let original = c.run("ordinary", "4", "--neutral", 0);
    want["outcome"]["values"]["1"] = json!(25);
    assert_eq!(original["result"], want);
    assert_eq!(
        edited["identity"]["inputs_sha256"],
        original["identity"]["inputs_sha256"]
    );
}

#[test]
fn tool_bakes_edited_material() {
    let c = Case::empty("tool-finish");
    fs::create_dir(&c.cwd).unwrap();
    let dir = c.root.join("winch");
    let copy = Command::new(super::DEVKIT)
        .current_dir(&c.root)
        .args(["copy", "winch", "winch"])
        .output()
        .unwrap();
    assert!(copy.status.success(), "{copy:?}");
    for file in ["checker.luau", "grid.luau", "paint.luau", "rgba8.luau"] {
        fs::copy(
            std::path::Path::new("authoring/textures").join(file),
            dir.join(file),
        )
        .unwrap();
    }
    // Use the actual public recipe and its authoring tool.
    let guide = include_str!("../../docs/texture-generation.md");
    let sample = |section: &str, fence: &str| {
        guide
            .split_once(section)
            .unwrap()
            .1
            .split_once(fence)
            .unwrap()
            .1
            .split_once("```")
            .unwrap()
            .0
    };
    let recipe = sample("## Check scale and seams", "```toml")
        .replace("[materials.scale]", "[materials.scale]\nmode = 'bake'");
    let file = dir.join("ax.toml");
    let manifest = fs::read_to_string(&file).unwrap().replace(
        "mesh = \"crane\"",
        "mesh = \"crane\"\nmaterials = { 2 = 'scale' }",
    ) + &recipe;
    let script = dir.join("choose.luau");
    let tool = sample("## Bake a material", "```luau");
    let rom = c.cwd.join("game.axrom");
    let bake = |ok| {
        tool_reply(
            authoring_command(&dir, &rom)
                .args(["--bake", "scale"])
                .output()
                .unwrap(),
            ok,
        )
    };
    fs::write(&script, tool).unwrap();
    let create = || {
        fs::write(&file, &manifest).unwrap();
        let report = bake(true);
        assert_eq!(report["build"]["rom_sha256"], hash(&rom));
        let product = &report["build"]["bake"];
        assert_eq!(product["material"], "scale");
        let key = product["revision"].as_str().unwrap();
        assert!(fs::read_to_string(&file).unwrap().contains(key));
        let bytes = fs::read(dir.join(format!("{key}.axbake"))).unwrap();
        let (_, pixels) = bytes.split_at(bytes.iter().position(|&b| b == b'\n').unwrap() + 1);
        let (base, orm) = pixels.split_at(128 * 128 * 4);
        let cell = |x: usize| (2 * x + 1) * 14 / 256;
        for (i, rgba) in base.chunks_exact(4).enumerate() {
            let even = (cell(i % 128) + cell(i / 128)).is_multiple_of(2);
            assert_eq!(
                rgba,
                if even {
                    [28, 44, 156, 255]
                } else {
                    [240, 213, 24, 255]
                }
            );
        }
        assert_eq!(orm, [255, 255, 0, 255].repeat(128 * 128));
        report
    };
    assert_eq!(create(), create());
    assert_eq!(bake(true)["build"]["saved"], false);
    let saved = hash(&file);
    let prior = hash(&rom);
    fs::write(
        &script,
        r#"
        local d = assert(project.read("ax.toml"))
        local text = d.source:gsub("cells = 14", "cells = 65")
        return project.edit("ax.toml", d.revision, text)
    "#,
    )
    .unwrap();
    let issue = &bake(false)["error"];
    assert_eq!(issue["context"], "materials");
    assert_eq!(issue["record"], "scale");
    assert_eq!(issue["field"], "cells");
    assert_eq!(hash(&file), saved);
    assert_eq!(hash(&rom), prior);
    // A stored reference must export without invoking even a now-invalid tool.
    fs::write(&script, "not valid").unwrap();
    let out = export_command().arg(&dir).arg(&rom).output().unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(hash(&rom), prior);
}

#[test]
fn records_room_colliders_are_independent_of_visual_meshes() {
    let room = include_str!("../../examples/pickup/room.toml");
    let shapes = r#"
[scene.records.plinth.shape]
kind = "box"
id = 1
category = 1
half = [0.75, 0.6, 0.25]

[scene.records.pickup.shape]
kind = "ball"
id = 2
category = 1
radius = 0.5

[scene.records.fence]
kind = "region"
translation = [5,5,0]
[scene.records.fence.shape]
kind = "compound"
id = 8
category = 7
[[scene.records.fence.shape.children]]
kind = "capsule"
id = 9
axis = [0,1,0]
radius = 1
category = 2
[[scene.records.fence.shape.children]]
kind = "box"
id = 1
half = [1,2,1]
category = 1
[[scene.records.fence.shape.children]]
kind = "hull"
id = 6
category = 4
translation = [2,0,0]
points = [[0,-1,-1],[0,1,-1],[0,0,1],[1,0,0]]

[scene.records.wall]
kind = "region"
translation = [9,5,0]
[scene.records.wall.shape]
kind = "mesh"
id = 7
category = 3
vertices = [[0,-2,-2],[0,2,-2],[0,2,2],[0,-2,2]]
faces = [[5,1,2,3],[3,1,3,4]]
"#;
    let entry = r#"
        local plinth, pickup = ax.record("plinth"), ax.record("pickup")
        assert(plinth.mesh == "block" and pickup.mesh == "globe")
        assert(not ax.record("cube").shape and not ax.record("floor").shape)
        local fence, wall = ax.record("fence"), ax.record("wall")
        assert(not wall.mesh and wall.shape.parts == 2 and fence.shape.category == 7)
        assert(plinth.properties.base == 0x00ccff and plinth.shape.kind == "box")
        local tick = 0
        return {init=function() end,draw=function() end,update=function()
            local function ray(origin,targets,mask)
                return ax.query({"ray",3,origin,{1,0,0},12,targets,mask,{},3,"normal"})
            end
            local hits = assert(ray({-4,0.6,0},{plinth.shape},1))
            assert(math.abs(hits[1][1] - 2.046447) < 0.001 and hits[1][2] == 1)
            local orb = assert(ray({-4,1.1,0},{pickup.shape},1))
            assert(orb[1][1] == 3.5 and orb[1][2] == 2)
            local origin = {0,5,0}
            local scene = {wall.shape,fence.shape}
            local both = assert(ray(origin,scene,3))
            assert(#both == 2 and both[1][2] == 8 and both[1].part == 1)
            assert(both[2][1] == 9 and both[2].part == 3)
            local tip = assert(ray(origin,scene,4))[1]
            assert(tip.part == 6 and math.abs(tip[1] - 7) < 0.001)
            local named = assert(ax.query_group({dimension=3,targets=scene,rows={
                {origin=origin,direction={1,0,0},distance=10,mask=2,exclude={},normal=true,limit=1},
                {origin=origin,motion={10,0,0},body={"capsule",{0,0.5,0},1},mask=2,exclude={8},limit=1}
            }}))
            assert(named[1].part == 9 and named[2].id == 7 and math.abs(named[2].fraction - 0.8) < 0.001)
            local rival = {"ball",6,3,{10,5,0},1}
            assert(ray(origin,{wall.shape,rival},3)[1][2] == 6)
            rival[2] = 7
            local bad,why = ray(origin,{rival,wall.shape},3)
            assert(not bad and why == "invalid")
            local fake = {kind="mesh", id=7, category=3}
            assert(not ray(origin,{fake},3))
            assert(not ax.query({"ray",2,{0,5},{1,0},12,scene,3,{},1}))
            tick+=1
            if tick==2 then ax.finish_match({scores={named[1].part,both[2].part}}) end
        end}
    "#;
    let files: &[(&str, &[u8])] = &[
        (
            "block/mesh.json",
            include_bytes!("../../examples/pickup/block/mesh.json"),
        ),
        (
            "globe/mesh.json",
            include_bytes!("../../examples/pickup/globe/mesh.json"),
        ),
    ];
    let source = format!("{room}{shapes}");
    let c = Case::with_sources("room-shapes", &source, entry, files);
    let records = &c.inspect()["scene"]["records"];
    assert!(records["cube"].get("shape").is_none());
    assert_eq!(
        records["wall"]["shape"],
        json!({"kind":"mesh","id":7,"category":3,"min":[9.,3.,-2.],"max":[9.,7.,2.],"parts":2})
    );
    let report = c.run("colliders", "2", "--neutral", 0);
    assert_eq!(report["result"], score(9, 3));

    // Edit the same source through the shared Luau document path. Keep
    // nested tuples and leave a successful edit untouched on failure.
    for &(name, bytes) in files {
        let path = c.root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    let config = c.root.join("ax.toml");
    fs::write(&config, room).unwrap();
    let project = Project::open(&c.root, LIMITS).unwrap();
    let (editor, _lease) = project.grant(Access::EditAndSave).unwrap();
    editor
        .run(|lua| lua.globals().set("shapes", shapes))
        .unwrap();
    run(
        &editor,
        r#"
        local function read() return assert(project.read("ax.toml")) end
        local d=read()
        assert(project.edit("ax.toml",d.revision,d.source .. shapes))
        d=read()
        local r=d.scene.records
        assert(r.wall.shape.vertices[2][3] == -2 and r.wall.shape.faces[1][1] == 5)
        assert(r.fence.shape.children[1].axis[2] == 1)
        local ok,e=project.edit("ax.toml",d.revision,(d.source:gsub("3,1,3,4","3,1,3,0")))
        assert(not ok and e.record == "wall" and e.field == "shape" and read().revision == d.revision)
        assert(project.save("ax.toml",d.revision))
    "#,
    );
    let saved = fs::read_to_string(config).unwrap();
    assert_eq!(saved, source);
    c.export_sources(&saved, entry, files);
    assert_eq!(
        hash(c.cwd.join("game.axrom")),
        report["identity"]["rom_sha256"]
    );
    println!(
        "AX room shapes {} {}",
        report["identity"]["rom_sha256"], report["limits"]["peak_update_work"]
    );
}

#[test]
fn records_document_round_trip() {
    let c = Case::new("document");
    let dir = c.root.join("source");
    fs::create_dir(&dir).unwrap();
    let path = dir.join("ax.toml");
    let mesh = dir.join("mesh.json");
    let rom = c.cwd.join("game.axrom");
    // Only one catalog entry exists. Start west unassigned, then bind it to east's mesh.
    let bounded = RECORDS.replace("\"number\"", "{ type = 'number', min = 1, max = 40 }");
    let source = bounded.replace("parent = \"lane\"\nmesh = \"pickup\"", "parent = \"lane\"");
    let expected = bounded
        .replace("amount = 25", "amount = 40")
        .replace("[2, 1, 3]", "[1, 1, 3]");
    fs::write(&path, &source).unwrap();
    fs::write(&mesh, MESH).unwrap();
    // The same Game asserts the resolved binding in both moved ROMs.
    let rules = RULES.replace(
        "west.mesh == \"pickup\" and east.mesh == west.mesh",
        "east.mesh == 'pickup' and west.mesh == (if west.properties.amount == 25 then nil else 'pickup')",
    );
    fs::write(dir.join("main.luau"), rules).unwrap();
    let bake = || {
        let cart = dir.join("game.axrom");
        let out = export_command().arg(&dir).arg(&cart).output().unwrap();
        assert!(out.status.success(), "{out:?}");
        let report = String::from_utf8(out.stdout).unwrap();
        assert!(report.contains("mesh mesh.json id=pickup encoding=compact-static-v12"));
        println!("{report}");
        fs::rename(cart, &rom).unwrap();
    };
    bake();
    let good = fs::read(&rom).unwrap();
    let project = Project::open(&dir, LIMITS).unwrap();
    let (command, _owner) = project.grant(Access::EditAndSave).unwrap();
    let (script, lease) = project.grant(Access::EditAndSave).unwrap();
    let (reader, _read) = project.grant(Access::Read).unwrap();
    let (editor, _edit) = project.grant(Access::Edit).unwrap();
    for profile in [
        Profile::Game,
        Profile::System,
        Profile::Editor { allow_clock: false },
    ] {
        run(
            &HostVm::fixture(profile, false).unwrap(),
            "assert(project == nil)",
        );
    }
    for vm in [&command, &script, &reader, &editor] {
        run(vm, READ);
        run(
            vm,
            "initial = check(25, nil, 2, false); initial.scene.records.west.mesh = 'fake'",
        );
    }
    run(
        &reader,
        "reject('denied', project.edit(name, initial.revision, initial.source)); reject('denied', project.save(name, initial.revision))",
    );
    run(
        &script,
        r#"
        for _, p in {'../ax.toml', '/ax.toml', 'C:/ax.toml', 'x\\ax.toml', 'ax.toml:stream', 'mesh.json', 'ax.toml\0'} do
            reject('scope', project.read(p))
            reject('scope', project.edit(p, initial.revision, initial.source))
            reject('scope', project.save(p, initial.revision))
        end
        cached = project.edit
    "#,
    );
    let start = Instant::now();
    editor
        .run(|lua| lua.load(EDIT).eval::<bool>())
        .map(|ok| assert!(ok))
        .unwrap();
    println!(
        "grouped Luau edit {:?}, {} -> {} bytes",
        start.elapsed(),
        source.len(),
        expected.len()
    );
    for vm in [&reader, &editor] {
        run(
            vm,
            r#"
            local current = check(40, 'pickup', 1, true)
            local ops = {save = project.save}
            reject('denied', ops.save(name, current.revision))
            assert(read().revision == current.revision and read().dirty)
        "#,
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), source);
    }
    run(
        &reader,
        r#"
        local d = read()
        reject('denied', project.undo(name, d.revision))
        reject('denied', project.edit(name, d.revision, initial.source))
        assert(read().revision == d.revision and read().source == d.source)
    "#,
    );
    run(
        &script,
        r#"
        edited = check(40, 'pickup', 1, true)
        reject('stale', project.edit(name, initial.revision, initial.source))
        reject('stale', project.undo(name, initial.revision))
        assert(project.undo(name, edited.revision))
        before = check(25, nil, 2, false)
        assert(before.source == initial.source)
        assert(before.revision ~= initial.revision and before.revision ~= edited.revision)
        mismatches = ''
        function invalid(find, replacement, source)
            local text, count = (source or edited.source):gsub(find, replacement, 1)
            assert(count == 1, find)
            local e = reject('invalid', project.edit(name, before.revision, text))
            local d = read()
            assert(d.revision == before.revision and d.source == before.source and d.dirty == before.dirty)
            return e
        end
        function bad(find, replacement, record, field)
            local e = invalid(find, replacement)
            if e.record ~= record or e.field ~= field then
                mismatches ..= '\n' .. (record or '-') .. '|' .. field .. ' got '
                    .. (e.record or '-') .. '|' .. (e.field or '-')
            end
        end
        bad('amount = 40', 'amount = "40"', 'west', 'amount')
        bad('amount = 10', 'amount = 41', 'east', 'amount')
        bad('start = "west"', 'start = "gone"', 'lane', 'start')
    "#,
    );
    run(
        &script,
        r#"
        -- east sorts first, but can be a descendant outside the cycle.
        local chain = edited.source:gsub('parent = "lane"\n', '')
            :gsub('records%.east%]', 'records.east]\nparent = "lane"')
            :gsub('records%.lane%]', 'records.lane]\nparent = "west"')
        for _, id in {'east', 'lane', 'west'} do
            local e = invalid('records%.' .. id .. '%]\n.-kind',
                'records.' .. id .. ']\nparent = "' .. id .. '"\nkind', chain)
            if e.record ~= id or e.field ~= 'parent' or not e.detail:find('cyclic') then
                mismatches ..= '\nwrong self-cycle: ' .. id
            end
        end
        local function cycle()
            return invalid('records%.west%]', 'records.west]\nparent = "lane"', chain)
        end
        local edge = cycle()
        if not ((edge.record == 'lane' or edge.record == 'west') and edge.field == 'parent'
            and edge.detail:find('cyclic') and cycle().record == edge.record) then
            mismatches ..= '\nwrong edge for lane-west cycle'
        end
        local missing = invalid('parent = "west"', 'parent = "absent"', chain)
        assert(missing.record == 'lane' and missing.field == 'parent' and missing.detail:find('unknown parent'))
    "#,
    );
    run(
        &script,
        r#"
        bad('parent = "lane"\nmesh = "pickup"', 'parent = "lane"\nmesh = "lost"', 'west', 'mesh')
        bad('records%.east', 'records.East', 'East', 'id')
        bad('records%.west', 'records.West', 'West', 'id')
        bad('%[scene.records.west%]', '[scene.records]\nwest = 7\n[scene.records.extra]', 'west', 'record')
        bad('properties = {[^}]+}', 'properties = 7', 'west', 'properties')
        bad('%[scene.fields%].-%[scene.records.west%]', '[scene]\nfields = 7\n[scene.records.west]', nil, 'fields')
        bad('max = 40', 'max = 0', nil, 'amount')
        bad('"pickup type" = "string"', '"pickup type" = 7', nil, 'pickup type')
        bad('start = "record"', '" " = "record"', nil, ' ')
        bad('amount = 40', '"sha256:notes" = 40', 'west', 'sha256:notes')
        local function addresses(key)
            local id = invalid('records%.east', 'records."' .. key .. '"')
            local prop = invalid('amount = 40', '"' .. key .. '" = 40')
            assert(id.context == 'records' and prop.context == 'properties')
            assert(id.field == 'id' and prop.record == 'west' and id.record == prop.field)
            assert(#id.record <= 255 and #id.detail < 512 and #prop.detail < 512)
            return id.record
        end
        local digest = addresses(string.rep('x', 4000))
        if addresses(digest) == digest then
            mismatches ..= '\nliteral key aliases a digest address'
        end
    "#,
    );
    run(
        &script,
        r#"
        for _, prefix in {string.rep('x', 255), string.rep('é', 128)} do
            local previous
            for _, suffix in {'a', 'b'} do
                local key = '"' .. prefix .. suffix .. '"'
                local e = invalid('amount = 40', key .. ' = 40')
                local declaration = invalid('start = "record"', key .. ' = "record"')
                if not (e.record == 'west' and e.field == declaration.field and e.field ~= previous
                    and #e.field <= 255 and #e.detail < 512) then
                    mismatches ..= '\nwrong long property address: ' .. (e.field or '-')
                end
                previous = e.field
            end
        end
        for _, key in {'a', 'b'} do
            bad('%[scene.fields%]', '[scene]\n' .. key .. ' = 1\n[scene.fields]', nil, key)
            bad('contract = 1', key .. ' = 1', nil, key)
        end
        bad('%[modes%].*', 'scene = 9\n[modes]\nduel = [[2]]', nil, 'scene')
        bad('contract = 1', 'contract = 2', nil, 'contract')
        bad('main.luau', 'other.luau', nil, 'entry')
        bad('mesh = "pickup"', 'mesh = "../other"', nil, 'mesh')
        bad('%[modes%]', 'duration_seconds = -1\n[modes]', nil, 'duration_seconds')
        bad('%[modes%].*', 'modes = 7', nil, 'modes')
        bad('pickup%-duel', 'Pickup-duel', nil, 'Pickup-duel')
        bad('pickup%-duel = [^\n]+', 'pickup-duel = 7', nil, 'pickup-duel')
        bad('%[2, 1, 1%]', '[3, 1, 1]', nil, 'pickup-duel')
        bad('%[2, 1, 1%]', '[2]', nil, 'pickup-duel')
        bad('actions = [^\n]+', 'actions = 7', nil, 'actions')
        bad('"button"', '"invalid"', nil, 'actions')
        bad('"move"', '""', nil, 'actions')
        local syntax = invalid('contract = 1', 'contract = ]')
        assert(syntax.context == nil and syntax.record == nil and syntax.field == nil and syntax.detail:find('ax.toml:1:', 1, true))
        local long = string.rep('é', 300)
        local id = invalid('records%.east', 'records."' .. long .. '"')
        local other = invalid('records%.east', 'records."' .. long .. 'x"')
        local key = invalid('start = "record"', '"' .. long .. '" = "record"')
        assert(#id.detail < 512 and #key.detail < 512)
        if not (id.record and other.record and id.record ~= other.record and key.field
            and #id.record <= 255 and #other.record <= 255 and #key.field <= 255) then
            mismatches ..= '\nmissing, ambiguous or oversized address'
        end
        reject('scope', project.edit(name, before.revision, edited.source:gsub('max = 40', 'max = 99')))
        reject('limit', project.edit(name, before.revision, string.rep(' ', 8193)))
    "#,
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), source);
    assert_eq!(fs::read(&rom).unwrap(), good);
    fs::remove_file(&mesh).unwrap();
    run(&script, "reject('io', project.redo(name, before.revision))");
    fs::write(&mesh, MESH).unwrap();
    run(
        &reader,
        "local d = read(); reject('denied', project.redo(name, d.revision)); assert(read().revision == d.revision)",
    );
    run(
        &script,
        r#"
        assert(project.redo(name, before.revision))
        after = check(40, 'pickup', 1, true)
        assert(after.revision ~= edited.revision and after.source == edited.source)
        assert(mismatches == '', mismatches)
    "#,
    );
    fs::write(&mesh, "{}").unwrap();
    run(
        &script,
        "reject('invalid', project.undo(name, after.revision))",
    );
    fs::write(&mesh, MESH).unwrap();
    drop(lease);
    run(
        &script,
        "reject('expired', project.list()); reject('expired', project.read(name)); reject('expired', cached(name, after.revision, initial.source)); reject('expired', project.save(name, after.revision))",
    );
    let stage = dir.join("ax.toml.partial");
    fs::write(&stage, "other writer").unwrap();
    run(
        &command,
        "pending = check(40, 'pickup', 1, true); reject('io', project.save(name, pending.revision)); assert(read().dirty and read().source == pending.source)",
    );
    assert_eq!(fs::read_to_string(&stage).unwrap(), "other writer");
    assert_eq!(fs::read_to_string(&path).unwrap(), source);
    let old = Project::open(&dir, LIMITS).unwrap();
    let (old_reader, _old) = old.grant(Access::Read).unwrap();
    run(&old_reader, READ);
    run(&old_reader, "check(25, nil, 2, false)");
    assert_eq!(fs::read(&rom).unwrap(), good);
    let first = c.run("last-good", "4", "--neutral", 0);
    fs::remove_file(stage).unwrap();
    run(
        &command,
        "assert(project.save(name, pending.revision)); check(40, 'pickup', 1, false)",
    );
    drop(project);
    run(&command, "reject('expired', project.read(name))");
    assert_eq!(fs::read_to_string(&path).unwrap(), expected);
    let reopened = Project::open(&dir, LIMITS).unwrap();
    let (fresh, _fresh) = reopened.grant(Access::Read).unwrap();
    run(&fresh, READ);
    run(&fresh, "check(40, 'pickup', 1, false)");
    println!(
        "reopened west=40 mesh=pickup east=10 mesh=pickup catalog pickup=mesh.json source_sha256={}",
        hash(&path)
    );
    bake();
    fs::remove_dir_all(&dir).unwrap();
    let moved = c.run("moved", "4", "--neutral", 0);
    for (r, tick, amount) in [(&first, 0, 25), (&moved, 2, 40)] {
        let mut want = score(amount, 10);
        want["tick"] = json!(tick);
        println!("expected {want}, actual {r}");
        assert_eq!(r["result"], want);
        assert_eq!(r["identity"]["mesh"]["id"], "pickup");
    }
    for key in ["player_sha256", "rules_sha256", "inputs_sha256", "mesh"] {
        assert_eq!(first["identity"][key], moved["identity"][key]);
    }
}

#[test]
fn records_document_field_context() {
    let c = Case::empty("context");
    assert_eq!(c.root.read_dir().unwrap().count(), 0);
    let path = c.root.join("ax.toml");
    let source = "contract=1
entry='main.luau'
mesh='pickup'
[modes]
mesh=[[2]]
[scene.fields]
parent='record'
mesh='record'
[scene.records.east]
kind='marker'
parent='lane'
mesh='pickup'
properties={parent='west',mesh='west'}
[scene.records.lane]
kind='region'
[scene.records.west]
kind='marker'
";
    fs::write(&path, source).unwrap();
    fs::write(c.root.join("mesh.json"), MESH).unwrap();
    let project = Project::open(&c.root, LIMITS).unwrap();
    let (vm, _lease) = project.grant(Access::EditAndSave).unwrap();
    run(&vm, READ);
    run(
        &vm,
        r#"
        local d = read()
        local pending = d.source:gsub("parent='west'", "parent='lane'")
        assert(project.edit(name, d.revision, pending))
        assert(project.undo(name, read().revision))
        local before = read()
        local errors = ''
        local function bad(find, replacement, context, field, record, line, reason)
            local candidate, count = d.source:gsub(find, replacement, 1)
            assert(count == 1, find)
            local e = reject('invalid', project.edit(name, before.revision, candidate))
            local x = read()
            assert(x.source == d.source and not x.dirty and x.revision == before.revision)
            assert(e.record == record and e.field == field, e.detail)
            if line then assert(e.detail:find('ax.toml:' .. line .. ':', 1, true), e.detail) end
            if reason then assert(e.detail:find(reason, 1, true), e.detail) end
            if e.context ~= context then errors ..= '\n' .. context .. ':' .. field .. ' got ' .. (e.context or '-') end
        end
        bad("parent='lane'", "parent='gone'", 'record', 'parent', 'east', 11)
        bad("parent='west'", "parent='gone'", 'properties', 'parent', 'east', 13)
        bad("mesh='pickup'\nproperties", "mesh='gone'\nproperties", 'record', 'mesh', 'east')
        bad("mesh='west'", "mesh='gone'", 'properties', 'mesh', 'east')
        bad("mesh='pickup'", 'mesh=7', 'root', 'mesh')
        bad('%[modes%]', "[samples]\n'pickup'='bell.wav'\n[modes]", 'samples', 'id', 'pickup', 5,
            '[samples].pickup conflicts with mesh = "pickup" at ax.toml:3')
        bad('mesh=%[%[2%]%]', 'mesh=7', 'modes', 'mesh')
        bad('%[scene.fields%]', '[scene]\nmesh=7\n[scene.fields]', 'scene', 'mesh')
        bad("mesh='record'", 'mesh=7', 'fields', 'mesh', nil, 8)
        bad("mesh='record'", "mesh={type='number',min=1}", 'fields', 'mesh', nil, 8, 'missing max')
        bad("mesh='record'", "mesh={type='number',max=1}", 'fields', 'mesh', nil, 8, 'missing min')
        bad('%[scene.records.east%].-%[scene.records.lane%]', '[scene.records]\neast=7\n[scene.records.lane]', 'records', 'record', 'east')
        bad("parent='lane'", 'record=7', 'record', 'record', 'east')
        bad("parent='lane'", 'translation=[1e100,0,0]', 'records', 'transform', 'east')
        bad("parent='lane'", 'transform=7', 'record', 'transform', 'east')
        assert(project.redo(name, before.revision))
        assert(read().source == pending and read().dirty)
        assert(errors == '', errors)
    "#,
    );
    assert_eq!(fs::read_to_string(path).unwrap(), source);
}

#[test]
fn records_document_restart() {
    // Use two fresh hosts: another test in this process could already have
    // advanced a process-local counter, masking a collision on first open.
    const PHASE: &str = "AX_TEST_DOCUMENT_RESTART";
    let newer = RECORDS.replace("amount = 10", "amount = 18");
    let Ok(phase) = env::var(PHASE) else {
        let c = Case::new("restart");
        let path = c.root.join("ax.toml");
        let host = |phase: &str| {
            let output = Command::new(env::current_exe().unwrap())
                .args(["--exact", "document::records_document_restart"])
                .env(PHASE, phase)
                .current_dir(&c.root)
                .output()
                .unwrap();
            assert!(output.status.success(), "{phase}: {output:?}");
        };
        fs::write(&path, RECORDS).unwrap();
        fs::write(c.root.join("mesh.json"), MESH).unwrap();
        host("read");
        fs::write(&path, &newer).unwrap();
        c.export(&newer, RULES);
        let rom = c.cwd.join("game.axrom");
        let good = hash(&rom);
        host("retry");
        assert_eq!(
            fs::read_to_string(path).unwrap(),
            newer.replace("amount = 25", "amount = 32")
        );
        assert_eq!(hash(rom), good);
        return;
    };

    let dir = env::current_dir().unwrap();
    assert!(
        dir.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("ax-console-restart-")
    );
    let project = Project::open(&dir, LIMITS).unwrap();
    let (vm, _lease) = project.grant(Access::EditAndSave).unwrap();
    run(&vm, READ);
    if phase == "read" {
        let (revision, source) = vm
            .run(|lua| {
                lua.load("local d = read(); return d.revision, d.source")
                    .eval::<(String, String)>()
            })
            .unwrap();
        assert_eq!(source, RECORDS);
        fs::write("prior", revision).unwrap();
        fs::write("pending", source.replace("amount = 25", "amount = 32")).unwrap();
        return;
    }
    assert_eq!(phase, "retry");
    for key in ["prior", "pending"] {
        vm.run(|lua| lua.globals().set(key, fs::read_to_string(key).unwrap()))
            .unwrap();
    }
    run(
        &vm,
        r#"
        local before = read()
        reject('stale', project.edit(name, prior, pending))
        reject('stale', project.save(name, prior))
        local d = read()
        assert(not d.dirty and d.source == before.source and d.revision == before.revision)
        assert(d.scene.records.east.properties.amount == 18 and d.revision ~= prior)
        reject('history_empty', project.undo(name, d.revision))
        reject('history_empty', project.redo(name, d.revision))
    "#,
    );
    assert_eq!(fs::read_to_string("ax.toml").unwrap(), newer);
    run(
        &vm,
        r#"
        local fresh = read()
        assert(project.edit(name, fresh.revision, fresh.source:gsub('amount = 25', 'amount = 32', 1)))
        local edited = read()
        assert(edited.dirty and edited.revision ~= fresh.revision)
        assert(project.save(name, edited.revision))
        assert(not read().dirty)
    "#,
    );
}

#[test]
fn records_document_history_and_external_change() {
    let c = Case::empty("history");
    assert_eq!(c.root.read_dir().unwrap().count(), 0);
    let path = c.root.join("ax.toml");
    let source = RECORDS.replace("\"number\"", "{ type = 'number', min = 1, max = 40 }");
    fs::write(&path, &source).unwrap();
    fs::write(c.root.join("mesh.json"), MESH).unwrap();
    let limits = Limits {
        history_bytes: source.len() * 2,
        ..LIMITS
    };
    let project = Project::open(&c.root, limits).unwrap();
    let (vm, lease) = project.grant(Access::EditAndSave).unwrap();
    run(&vm, READ);
    run(
        &vm,
        r#"
        function set(amount)
            local d = read()
            assert(project.edit(name, d.revision, d.source:gsub('amount = %d+', 'amount = ' .. amount, 1)))
        end
        set(26); set(27)
        assert(project.undo(name, read().revision))
        local d = check(26, 'pickup', 2, true)
        reject('history_empty', project.undo(name, d.revision))
        reject('history_limit', project.edit(name, d.revision, d.source .. ' '))
        assert(project.redo(name, d.revision)); check(27, 'pickup', 2, true)
        assert(project.undo(name, read().revision)); set(28)
        pending = check(28, 'pickup', 2, true)
        reject('history_empty', project.redo(name, pending.revision))
    "#,
    );
    let poll = |mut save: ax_core::cartridge::export::document::Save| loop {
        match save.poll() {
            Ok(false) => std::thread::yield_now(),
            Ok(true) => panic!("published a stale or revoked save"),
            Err(e) => break e.code,
        }
    };
    let (_, read) = project.grant(Access::Read).unwrap();
    assert_eq!(read.save(&project.revision()).err().unwrap().code, "denied");
    let (_, owner) = project.grant(Access::EditAndSave).unwrap();
    let revoked = owner.save(&project.revision()).unwrap();
    drop(owner);
    assert_eq!(poll(revoked), "expired");
    let earlier = lease.save(&project.revision()).unwrap();
    run(&vm, "assert(project.undo(name, pending.revision))");
    assert_eq!(poll(earlier), "stale");
    run(
        &vm,
        "assert(project.redo(name, read().revision)); pending=read()",
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), source);
    let external = source.replace("amount = 25", "amount = 31");
    let replacement = c.root.join("replacement");
    fs::write(&replacement, &external).unwrap();
    let pending = lease.save(&project.revision()).unwrap();
    fs::rename(replacement, &path).unwrap();
    assert_eq!(poll(pending), "external");
    run(
        &vm,
        r#"
        reject('external', project.save(name, pending.revision))
        reject('external', project.undo(name, pending.revision))
        reject('external', project.edit(name, pending.revision, pending.source))
        assert(read().source == pending.source and read().dirty)
    "#,
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), external);
    project.reload().unwrap();
    run(
        &vm,
        r#"
        local d = check(31, 'pickup', 2, false)
        reject('stale', project.save(name, pending.revision))
        reject('history_empty', project.undo(name, d.revision))
        reject('history_empty', project.redo(name, d.revision))
    "#,
    );
    println!(
        "history={} bytes: oldest evicted, oversized edit refused, reload=31",
        limits.history_bytes
    );
}

#[test]
fn records_document_group_at_development_record_bound() {
    let c = Case::empty("group");
    assert_eq!(c.root.read_dir().unwrap().count(), 0);
    let mut text = String::from(
        "contract=1\nentry='main.luau'\n[modes]\nduel=[[2]]\n[scene.fields]\nframes='number'\nfollow='record'\n[scene.records]\n",
    );
    for i in 0..255 {
        let frames = match i {
            0 => 2,
            1 => 5,
            _ => 9,
        };
        text.push_str(&format!(
            "jab{i}={{kind='marker', properties={{frames={frames}, follow='jab1'}}}}\n"
        ));
    }
    let path = c.root.join("ax.toml");
    fs::write(&path, &text).unwrap();
    let limits = Limits {
        input_bytes: text.len(),
        history_bytes: text.len() * 2,
    };
    let project = Project::open(&c.root, limits).unwrap();
    let (vm, _lease) = project.grant(Access::Edit).unwrap();
    let start = Instant::now();
    run(
        &vm,
        r#"
        name = 'ax.toml'
        function check(a, b)
            local d = assert(project.read(name))
            local r = d.scene.records
            assert(r.jab0.properties.frames == a and r.jab1.properties.frames == b)
            assert(r.jab0.properties.follow == 'jab1' and r.jab254.properties.frames == 9)
            return d
        end
        assert(next(project.list().assets) == nil)
        local d = check(2, 5)
        local both = d.source:gsub('frames=2', 'frames=3', 1):gsub('frames=5', 'frames=6', 1)
        assert(project.edit(name, d.revision, both))
    "#,
    );
    // Dispatch each subsequent command separately under the same VM limits.
    run(&vm, "assert(project.undo(name, check(3, 6).revision))");
    run(&vm, "assert(project.redo(name, check(2, 5).revision))");
    run(
        &vm,
        r#"
        local ok, e = project.save(name, check(3, 6).revision)
        assert(not ok and e.code == 'denied')
    "#,
    );
    println!(
        "255 records, {} source bytes, group + undo + redo + reads {:?}",
        text.len(),
        start.elapsed()
    );
    // The longest possible tail leads to a single self-parent at the end.
    let mut cycle =
        String::from("contract=1\nentry='main.luau'\n[modes]\nduel=[[2]]\n[scene.records]\n");
    for i in 0..255 {
        cycle.push_str(&format!(
            "jab{i}={{kind='marker',parent='jab{}'}}\n",
            (i + 1).min(254)
        ));
    }
    vm.run(|lua| lua.globals().set("cycle", cycle)).unwrap();
    run(
        &vm,
        r#"
        local d = check(3, 6)
        local ok, e = project.edit(name, d.revision, cycle)
        assert(not ok and e.code == 'invalid' and e.record == 'jab254' and e.field == 'parent', e.detail)
        assert(check(3, 6).revision == d.revision)
    "#,
    );
    assert_eq!(fs::read_to_string(path).unwrap(), text);
}
