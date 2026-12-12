use ax_bench::cartridge::{
    budget::{Budgets, CartridgeSlot, Pool::*},
    export::build,
};
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

// Independently specified schema-1 records and the standard zlib "hello" vector.
const V2: &[u8] = b"AXCR\x02\0\x01\0\x11\0\0\0\x0d\0\0\0\
    \x01\0\x01\0\0\0\0\0\0\x04duel\x01\x02\0\
    \x05\0\0\0\x78\x9c\xcb\x48\xcd\xc9\xc9\x07\x00\x06\x2c\x02\x15";

#[test]
fn compressed_admission_is_exact_and_recoverable() {
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    slot.read_rom(V2, None).unwrap();
    assert_eq!(slot.installed().unwrap().source(), "hello");
    assert_eq!(b.usage(Resident).live, 22);
    let peak = b.usage(Temporary).peak;
    println!("compressed admission temporary peak {peak}");
    assert!(peak >= 16_777_217 + size_of::<miniz_oxide::inflate::core::DecompressorOxide>());
    let scratch = b.reserve(Temporary, (32 << 20) - peak).unwrap();
    let assets = b.reserve(Resident, (128 << 20) - 44).unwrap();
    for pool in [Temporary, Resident] {
        let over = b.reserve(pool, 1).unwrap();
        let before = [Temporary, Resident].map(|p| b.usage(p).live);
        assert!(
            slot.read_rom(V2, None)
                .unwrap_err()
                .to_string()
                .contains("budget")
        );
        assert_eq!([Temporary, Resident].map(|p| b.usage(p).live), before);
        assert_eq!(slot.installed().unwrap().source(), "hello");
        drop(over);
    }
    slot.read_rom(V2, None).unwrap();
    drop((assets, scratch));
    for end in 0..V2.len() {
        assert!(slot.read_rom(&V2[..end], None).is_err());
    }
    for (at, value) in [
        (4, 3),
        (12, 12),
        (12, 14),
        (25, 255),
        (33, 0),
        (33, 4),
        (33, 6),
        (37, 0),
        (49, 0),
    ] {
        let mut bad = V2.to_vec();
        bad[at] = value;
        assert!(slot.read_rom(&bad[..], None).is_err(), "{at}");
    }
    for extra in [&b"x"[..], &V2[37..]] {
        let mut bad = V2.to_vec();
        bad.extend(extra);
        bad[12] += extra.len() as u8;
        assert!(slot.read_rom(&bad[..], None).is_err());
    }
    for source in [&b"\xff"[..], b"\x09\x03duel", b" \x1bLua", b"x\0"] {
        let mut bad = V2[..37].to_vec();
        bad.extend(miniz_oxide::deflate::compress_to_vec_zlib(source, 1));
        bad[12] = (bad.len() - 37) as u8;
        bad[33] = source.len() as u8;
        assert!(slot.read_rom(&bad[..], None).is_err());
    }
    let mut bomb = V2.to_vec();
    bomb[33..37].copy_from_slice(&(128u32 << 20).to_le_bytes());
    assert!(
        slot.read_rom(&bomb[..], None)
            .unwrap_err()
            .to_string()
            .contains("resident budget")
    );
    assert_eq!(slot.installed().unwrap().source(), "hello");
    assert_eq!(b.usage(Temporary).live, 0);
    assert_eq!(b.usage(Resident).live, 22);
    slot.read_rom(V2, None).unwrap();
    slot.unload();
    assert_eq!(b.usage(Resident).live, 0);
}

const PROJECT: &str = "contract = 1\nentry = 'main.luau'\n[modes]\nduel = [[2]]\n";
const ENTRY: &str = include_str!("../examples/duel/main.luau");

fn project(name: &str) -> PathBuf {
    let dir = std::env::var_os("TMPDIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join(format!("ax-export-{name}-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("ax.toml"), PROJECT).unwrap();
    fs::write(dir.join("main.luau"), ENTRY).unwrap();
    dir
}

fn cli(dir: &Path, output: &Path, success: bool) -> String {
    let run = Command::new(env!("CARGO_BIN_EXE_ax-export"))
        .arg(dir)
        .arg(output)
        .output()
        .unwrap();
    let text = String::from_utf8([run.stdout, run.stderr].concat()).unwrap();
    assert_eq!(run.status.success(), success, "{text}");
    text
}

#[test]
fn independent_writer_bytes() {
    // Fixed DEFLATE payload from `printf 'return 7' | gzip -n` (strip 10 + 8),
    // zlib fast header and Adler A=760, B=3813. No AX or miniz encoder as oracle.
    let expected = b"AXCR\x02\0\x01\0\x11\0\0\0\x10\0\0\0\
        \x01\0\x01\0\0\0\0\0\0\x04duel\x01\x02\0\
        \x08\0\0\0\x78\x01\x2b\x4a\x2d\x29\x2d\xca\x53\x30\x07\x00\x0e\xe5\x02\xf8";
    let dir = project("identity");
    fs::write(dir.join("main.luau"), "return 7").unwrap();
    let output = dir.join("game.axrom");
    let report = cli(&dir, &output, true);
    println!("{report}");
    assert_eq!(fs::read(&output).unwrap(), expected);
    assert!(report.contains("main.luau: remove unused text"));
    // Independent known output for both declaration orders, not just equality
    // between two local builds. Same source, different manifest and duration.
    let prefix = b"AXCR\x02\0\x01\0\x1d\0\0\0\x10\0\0\0\
        \x01\0\x02\0\x01\x78\x56\x34\x12\x01a\x01\x01\0\
        \x05teams\x03\x02\0\x03\0\x03\x02\x01\x02";
    for modes in [
        "teams=[[3,2,1],[2],[3]]\na=[[1]]",
        "a=[[1]]\nteams=[[3],[2],[3,1,2]]",
    ] {
        let project =
            format!("contract=1\nentry='main.luau'\nduration_seconds=0x12345678\n[modes]\n{modes}");
        fs::write(dir.join("ax.toml"), project).unwrap();
        cli(&dir, &output, true);
        assert_eq!(
            fs::read(&output).unwrap(),
            [&prefix[..], &expected[33..]].concat()
        );
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn inclusive_finished_file_sizes() {
    let dir = project("boundary");
    let output = dir.join("game.axrom");
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    // High-entropy printable line comment: real compiler input, no trailer or padding.
    let mut source = format!("{ENTRY}--");
    let mut good = Vec::new();
    let mut seed = 12345u32;
    for _ in 0..22_249_366 {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        source.push(char::from(b'0' + (seed & 63) as u8));
    }
    fs::write(dir.join("main.luau"), &source).unwrap();
    for (id, n) in [
        ("duel-123456789", 16_777_215usize),
        ("duel-1234567890", 16_777_216),
        ("duel-12345678901", 16_777_217),
    ] {
        let config = PROJECT.replace("duel", id);
        fs::write(dir.join("ax.toml"), &config).unwrap();
        let start = Instant::now();
        let report = cli(&dir, &output, n <= 16_777_216);
        println!("{id} export {:?}: {report}", start.elapsed());
        let m = 13 + id.len();
        assert!(report.contains(&format!("final={n} ")));
        assert!(report.contains(&format!(
            "metadata ax.toml original={} compiled={m} stored={m}",
            config.len()
        )));
        assert!(report.contains(&format!(
            "container=20 resident={} upload=0",
            source.len() + m
        )));
        assert!(report.contains(&format!(
            "code main.luau original={} compiled=563 stored={}",
            source.len(),
            n - m - 20
        )));
        if n > 16_777_216 {
            assert!(report.contains("over=1") && report.contains("main.luau: remove unused text"));
            let rejected = build(&dir).unwrap();
            let path = dir.join("refused.bin");
            fs::write(&path, rejected.bytes()).unwrap();
            assert_eq!(path.metadata().unwrap().len(), n as u64);
            assert!(
                slot.read_rom(File::open(path).unwrap(), None)
                    .unwrap_err()
                    .to_string()
                    .contains("exceeds")
            );
            assert_eq!(fs::read(&output).unwrap(), good);
        } else {
            assert!(report.contains(&format!("remaining={}", 16_777_216 - n)));
            assert_eq!(output.metadata().unwrap().len(), n as u64);
            let start = Instant::now();
            slot.read_rom(File::open(&output).unwrap(), None).unwrap();
            println!(
                "read {:?}, resident {:?}, temporary {:?}",
                start.elapsed(),
                b.usage(Resident),
                b.usage(Temporary)
            );
            assert_eq!(b.usage(Resident).live, source.len() + m);
            assert!(slot.installed().unwrap().source() == source);
            good = fs::read(&output).unwrap();
        }
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn editable_duel_and_reordered_declarations() {
    let dir = project("duel");
    let output = dir.join("game.axrom");
    let report = cli(Path::new("examples/duel"), &output, true);
    println!("{report}");
    let first = fs::read(&output).unwrap();
    assert_eq!(first.len(), 243);
    assert!(report.contains("final=243 remaining=16776973"));
    let budgets = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&budgets);
    slot.read_rom(File::open(&output).unwrap(), None).unwrap();
    let rom = slot.installed().unwrap();
    assert_eq!(rom.contract_version(), 1);
    assert_eq!(rom.source(), ENTRY);
    assert_eq!(rom.expected_match_duration(), None);
    assert_eq!(
        &first[16..44],
        b"\x01\0\x01\0\0\0\0\0\0\x0bpickup-duel\x02\x02\0\x02\x02\x01\x01"
    );

    let path = dir.join("ax.toml");
    fs::write(
        &path,
        "entry='main.luau'\ncontract=1\n[modes]\npickup-duel=[[2,1,1],[2]]",
    )
    .unwrap();
    fs::write(dir.join("tool.luau"), "error('not Game code')").unwrap();
    let second = dir.join("other.axrom");
    cli(&dir, &second, true);
    assert_eq!(fs::read(&second).unwrap(), first);
    let changed = ENTRY.replace("{-2, 2}", "{-1, 1}");
    fs::write(dir.join("main.luau"), &changed).unwrap();
    cli(&dir, &output, true);
    assert_ne!(fs::read(&output).unwrap(), first);
    slot.read_rom(File::open(&output).unwrap(), None).unwrap();
    assert_eq!(slot.installed().unwrap().source(), changed);

    for seconds in [None, Some(0u32), Some(0x12345678), Some(u32::MAX)] {
        let hint = seconds.map_or(String::new(), |s| format!("duration_seconds={s}\n"));
        let config = format!("contract=1\nentry='main.luau'\n{hint}[modes]\n");
        fs::write(&path, format!("{config}teams=[[3,2,1],[2],[3]]\na=[[1]]")).unwrap();
        cli(&dir, &output, true);
        fs::write(&path, format!("{config}a=[[1]]\nteams=[[3],[2],[3,1,2]]")).unwrap();
        cli(&dir, &second, true);
        assert_eq!(fs::read(&output).unwrap(), fs::read(&second).unwrap());
        slot.read_rom(File::open(&second).unwrap(), None).unwrap();
        let rom = slot.installed().unwrap();
        assert_eq!(
            rom.expected_match_duration(),
            seconds.map(|s| Duration::from_secs(s.into()))
        );
        let mut rows = Vec::new();
        rom.visit_modes(|mode| {
            for layout in mode.layouts {
                rows.push((
                    mode.id.to_owned(),
                    layout.players,
                    layout.team_sizes.to_vec(),
                ));
            }
        })
        .unwrap();
        assert_eq!(
            rows,
            [
                ("a".into(), 1, vec![]),
                ("teams".into(), 2, vec![]),
                ("teams".into(), 3, vec![]),
                ("teams".into(), 3, vec![1, 2])
            ]
        );
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn refusals_preserve_the_last_good_file() {
    let dir = project("refusal");
    let output = dir.join("game.axrom");
    let config = dir.join("ax.toml");
    let entry = dir.join("main.luau");
    cli(&dir, &output, true);
    let good = fs::read(&output).unwrap();
    let reject = |location: &str| {
        let diagnostic = cli(&dir, &output, false);
        assert!(diagnostic.contains(location), "{diagnostic}");
        assert_eq!(fs::read(&output).unwrap(), good);
    };
    for (from, to, location) in [
        ("contract = 1", "contract = 2", "ax.toml:1:"),
        ("duel", "Bad", "ax.toml:4:"),
        ("[[2]]", "[]", "ax.toml:4:"),
        ("[[2]]", "[[17]]", "ax.toml:4:"),
        ("[[2]]", "[[2],\n[3,1,1]]", "ax.toml:5:"),
        ("[[2]]", "[[2,2,0]]", "ax.toml:4:"),
        ("[[2]]", "[[3,2,1],\n[3,1,2]]", "ax.toml:5: duplicate"),
        ("[[2]]", "[[2]]\nduel=[[3]]", "ax.toml:5:"),
        (
            "[modes]",
            "duration_seconds=4294967296\n[modes]",
            "ax.toml:3:",
        ),
        ("[modes]", "tool='main.luau'\n[modes]", "ax.toml:3:"),
        ("[modes]", "[editor]\n[modes]", "ax.toml:3:"),
    ] {
        fs::write(&config, PROJECT.replace(from, to)).unwrap();
        reject(location);
    }
    for name in [
        "../main.luau",
        "C:/main.luau",
        "/main.luau",
        "..\\main.luau",
        "tools/run.luau",
        "main.luau:stream",
        "main.luac",
        "other.luau",
    ] {
        fs::write(&config, PROJECT.replace("main.luau", name)).unwrap();
        reject("ax.toml:2:");
    }
    fs::write(&config, PROJECT).unwrap();
    fs::remove_file(&entry).unwrap();
    reject("main.luau:1:");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&config, &entry).unwrap();
        reject("main.luau:1:");
        fs::remove_file(&entry).unwrap();
    }
    let code = mlua::chunk::Compiler::new().compile(ENTRY).unwrap();
    for input in [
        &code[..],
        b" \x09\x03duel",
        b" \x1bLua",
        b"\xff",
        b"",
        b"x\0",
    ] {
        fs::write(&entry, input).unwrap();
        reject("main.luau:1:");
    }
    for input in [
        "local n=1\nlocal = 2",
        "-- require\nlocal f=require",
        "-- hello\nloadstring('')",
    ] {
        fs::write(&entry, input).unwrap();
        reject("main.luau:2:");
    }
    fs::write(&entry, "-- require('tool')\nerror('require')").unwrap();
    let stage = output.with_extension("axrom.partial");
    fs::write(&stage, "not ours").unwrap();
    reject("cannot create");
    assert_eq!(fs::read_to_string(&stage).unwrap(), "not ours");
    fs::remove_file(stage).unwrap();
    assert!(cli(&dir, &entry, false).contains(".axrom output"));
    cli(&dir, &output, true);
    assert_ne!(fs::read(&output).unwrap(), good);
    fs::remove_dir_all(dir).unwrap();
}
