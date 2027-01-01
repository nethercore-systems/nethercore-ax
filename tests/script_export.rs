use ax_core::cartridge::{
    LIMITS,
    budget::{Budgets, CartridgeSlot, Pool::*},
    export::build,
};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

#[path = "support/frame.rs"]
mod frame;

// Independent schema-1 record and Python compression.zstd "hello" vector.
const V2: &[u8] = b"AXZ1\x02\0\x01\0\x11\0\0\0\x12\0\0\0\
    \x01\0\x01\0\0\0\0\0\0\x04duel\x01\x02\0\
    \x05\0\0\0\x28\xb5\x2f\xfd\x24\x05\x29\x00\x00\x68\x65\x6c\x6c\x6f\xa3\x6d\x9f\x88";

#[test]
fn compressed_admission_is_exact_and_recoverable() {
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    slot.read_rom(V2, None).unwrap();
    assert_eq!(slot.installed().unwrap().source(), "hello");
    assert_eq!(b.usage(Resident).live, 22);
    let peak = b.usage(Temporary).peak;
    println!("compressed admission temporary peak {peak}");
    assert!(peak >= 16_777_217 + zstd::zstd_safe::DCtx::create().sizeof());
    let scratch = b.reserve(Temporary, (32 << 20) - peak).unwrap();
    let assets = b.reserve(Resident, b.remaining(Resident) - 22).unwrap();
    for pool in [Temporary, Resident] {
        let over = b.reserve(pool, 1).unwrap();
        let before = [Temporary, Resident].map(|p| b.usage(p).live);
        let error = slot.read_rom(V2, None).unwrap_err();
        assert!(error.to_string().contains("budget"));
        assert_eq!(error.is_host_error(), matches!(pool, Temporary));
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
        (12, 17),
        (12, 19),
        (25, 255),
        (33, 0),
        (33, 4),
        (33, 6),
        (37, 0),
        (41, 0x20),
        (54, 0),
    ] {
        let mut bad = V2.to_vec();
        bad[at] = value;
        assert!(
            !slot.read_rom(&bad[..], None).unwrap_err().is_host_error(),
            "{at}"
        );
    }
    // Valid Zstd streams still need both the frame checksum and content size.
    let mut unknown = zstd::stream::write::Encoder::new(Vec::new(), 1).unwrap();
    unknown.include_checksum(true).unwrap();
    std::io::Write::write_all(&mut unknown, b"hello").unwrap();
    for frame in [
        zstd::bulk::compress(b"hello", 1).unwrap(),
        unknown.finish().unwrap(),
    ] {
        let mut cart = V2[..37].to_vec();
        cart[12] = frame.len() as u8;
        cart.extend(frame);
        assert!(slot.read_rom(cart.as_slice(), None).is_err());
    }
    let mut old = V2.to_vec();
    old[..4].copy_from_slice(b"AXCR");
    assert!(
        slot.read_rom(old.as_slice(), None)
            .unwrap_err()
            .to_string()
            .contains("Re-export")
    );
    for extra in [&b"x"[..], &V2[37..]] {
        let mut bad = V2.to_vec();
        bad.extend(extra);
        bad[12] += extra.len() as u8;
        assert!(slot.read_rom(&bad[..], None).is_err());
    }
    for source in [&b"\xff"[..], b"\x09\x03duel", b" \x1bLua", b"x\0"] {
        let mut bad = V2[..37].to_vec();
        bad.extend(frame::encode(source, 1));
        bad[12] = (bad.len() - 37) as u8;
        bad[33] = source.len() as u8;
        assert!(slot.read_rom(&bad[..], None).is_err());
    }
    let mut bomb = V2.to_vec();
    bomb[33..37].copy_from_slice(&u32::try_from(LIMITS.resident_bytes).unwrap().to_le_bytes());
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
        .join(format!("ax-devkit-{name}-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("ax.toml"), PROJECT).unwrap();
    fs::write(dir.join("main.luau"), ENTRY).unwrap();
    dir
}

fn cli(dir: &Path, output: &Path, success: bool) -> String {
    let run = Command::new(env!("CARGO_BIN_EXE_ax-devkit"))
        .arg("export")
        .arg(dir)
        .arg(output)
        .output()
        .unwrap();
    let text = String::from_utf8([run.stdout, run.stderr].concat()).unwrap();
    assert_eq!(run.status.success(), success, "{text}");
    text
}

#[test]
fn sky_names_share_only_identical_ordered_faces_and_mips() {
    let dir = project("sky-shared");
    let faces = ["px", "nx", "py", "ny", "pz", "nz"];
    for (i, name) in faces.iter().enumerate() {
        let mut png = oxiarc_png::Encoder::new(
            File::create(dir.join(format!("{name}.png"))).unwrap(),
            32,
            32,
        );
        png.set_color(oxiarc_png::ColorType::Rgb);
        let mut image = png.write_header().unwrap();
        let codes = (0..32 * 32 * 3)
            .map(|j| (j * 7 + j / 19 + i * 31) as u8)
            .collect::<Vec<_>>();
        image.write_image_data(&codes).unwrap();
        image.finish().unwrap();
    }
    fs::copy(dir.join("px.png"), dir.join("copy.png")).unwrap();
    let mut config = PROJECT.to_owned();
    for (name, first, second) in [
        ("a", "px", "nx"),
        ("b", "copy", "nx"),
        ("c", "nx", "px"),
        ("d", "px", "nx"),
    ] {
        config.push_str(&format!("\n[skies.{name}]\npx='{first}.png'\nnx='{second}.png'\npy='py.png'\nny='ny.png'\npz='pz.png'\nnz='nz.png'\n"));
    }
    fs::write(dir.join("ax.toml"), config).unwrap();
    let packed = build(&dir).unwrap();
    fs::remove_dir_all(dir).unwrap();
    let cost = packed.report();
    let pixels = 6 * 4 * (32 * 32 + 16 * 16 + 8 * 8 + 4 * 4);
    assert_eq!(cost.skies.pixels, 2 * pixels);
    assert_eq!(cost.planned_graphics(), 2 * pixels);
    assert_eq!(cost.to_string().matches(" alias=a").count(), 2);
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    slot.read_rom(packed.bytes(), None).unwrap();
    assert_eq!(b.usage(Resident).live, cost.resident_bytes());
    let (_, mut art) = slot.take_media().unwrap();
    let rows = art.skies().collect::<Vec<_>>();
    assert_eq!(rows.len(), 4);
    for i in [1, 3] {
        assert!(std::ptr::eq(rows[0].2, rows[i].2));
    }
    assert_eq!(rows[0].2.len(), pixels);
    assert_eq!(rows[0].2[0], 0);
    assert_eq!(rows[2].2[0], 31);
    let names = [("a", 32), ("b", 32), ("c", 32), ("d", 32)];
    assert!(art.sky_names().eq(names));
    art.finish_upload();
    assert!(art.skies().next().is_none());
    assert!(art.sky_names().eq(names));
    assert_eq!(b.usage(Resident).live, cost.skies.directory);
    drop(art);
    assert_eq!(b.usage(Resident).live + b.usage(PlannedGraphics).live, 0);
}

#[test]
fn sky_only_cartridge_releases_pixels_after_upload_and_can_be_reloaded() {
    let dir = project("sky");
    let faces = ["px", "nx", "py", "ny", "pz", "nz"];
    let mut config = format!("{PROJECT}\n[skies.harbour]\n");
    for (i, name) in faces.iter().enumerate() {
        config.push_str(&format!("{name} = '{name}.png'\n"));
        let mut png =
            oxiarc_png::Encoder::new(File::create(dir.join(format!("{name}.png"))).unwrap(), 8, 8);
        png.set_color(oxiarc_png::ColorType::Rgb);
        let mut image = png.write_header().unwrap();
        image.write_image_data(&[30 * i as u8; 8 * 8 * 3]).unwrap();
        image.finish().unwrap();
    }
    let pixels = 6 * (8 * 8 + 4 * 4) * 4;
    // Reuse one face within a second sky. The first sky owns the source
    // bytes, but the changed cube needs its own full set of levels.
    let mut shared = format!("{config}\n[skies.noon]\n");
    let mut limits = ax_core::cartridge::export::SourceLimits::from(usize::MAX);
    limits.artwork_bytes = 0;
    for name in faces {
        shared.push_str(&format!("{name} = 'px.png'\n"));
        limits.artwork_bytes += fs::read(dir.join(format!("{name}.png"))).unwrap().len();
    }
    fs::write(dir.join("ax.toml"), shared).unwrap();
    let both = ax_core::cartridge::export::build_with_limit(&dir, limits).unwrap();
    assert_eq!(both.report().skies.original, limits.artwork_bytes);
    assert_eq!(both.report().skies.pixels, pixels * 2);
    assert!(both.to_string().contains(&format!(
        "sky id=noon original=0 compiled={pixels} stored=shared"
    )));
    fs::write(
        dir.join("ax.toml"),
        format!("{config}\n[atlases]\n3='px.png'\n"),
    )
    .unwrap();
    let mixed = build(&dir).unwrap();
    assert!(
        mixed
            .to_string()
            .contains("atlas px.png id=3 source_alias=sky.harbour original=shared compiled=256")
    );
    assert_eq!(mixed.report().planned_graphics(), pixels + 256);
    fs::write(dir.join("ax.toml"), config).unwrap();
    let build = build(&dir).unwrap();
    fs::remove_dir_all(dir).unwrap();
    assert_eq!(build.report().planned_graphics(), pixels);
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    let bytes = build.bytes();
    slot.read_rom(bytes, None).unwrap();
    let pools = [Resident, PlannedGraphics, Temporary];
    let used = || pools.map(|pool| b.usage(pool).live);
    assert_eq!(used(), [build.report().resident_bytes(), pixels, 0]);
    for pool in [PlannedGraphics, Resident] {
        let pressure = b
            .reserve(pool, b.remaining(pool) - b.usage(pool).live + 1)
            .unwrap();
        let before = used();
        assert!(
            slot.read_rom(bytes, None)
                .unwrap_err()
                .to_string()
                .contains("budget")
        );
        assert_eq!(used(), before);
        drop(pressure);
    }
    let (_, mut art) = slot.take_media().unwrap();
    let (_, side, data) = art.skies().next().unwrap();
    assert_eq!((side, data.len()), (8, pixels));
    for (i, face) in data[..6 * 8 * 8 * 4].chunks_exact(8 * 8 * 4).enumerate() {
        assert_eq!(face[0], i as u8 * 30);
    }
    art.finish_upload();
    assert_eq!(art.sky_names().next(), Some(("harbour", 8)));
    assert!(art.skies().next().is_none());
    assert_eq!(used(), [build.report().skies.directory, pixels, 0]);
    drop(art);
    assert_eq!(used(), [0; 3]);
    slot.read_rom(bytes, None).unwrap();
    slot.unload();
    assert_eq!(used(), [0; 3]);
}

#[test]
fn devkit_matches_direct_build_and_failed_publication() {
    let dir = project("devkit");
    let output = dir.join("game.axrom");
    let good = build(&dir).unwrap();
    assert_eq!(cli(&dir, &output, true), format!("{}\n", good.report()));
    assert_eq!(good.to_string(), good.report().to_string());
    assert_eq!(fs::read(&output).unwrap(), good.bytes());
    assert_eq!(good.report().final_bytes, good.bytes().len());
    fs::write(dir.join("main.luau"), "return 7").unwrap();
    let edit = build(&dir).unwrap();
    assert_ne!(edit.bytes(), good.bytes());
    let stage = output.with_added_extension("partial");
    fs::write(&stage, "busy").unwrap();
    let reason = edit.publish(&output).unwrap_err();
    assert!(cli(&dir, &output, false).contains(&reason));
    assert_eq!(fs::read(&output).unwrap(), good.bytes());
    assert_eq!(fs::read(&stage).unwrap(), b"busy");
    fs::remove_file(stage).unwrap();
    cli(&dir, &output, true);
    assert_eq!(fs::read(&output).unwrap(), edit.bytes());
    fs::write(dir.join("main.luau"), "return )").unwrap();
    let error = build(&dir).err().unwrap();
    assert!(cli(&dir, &output, false).contains(&error));
    assert_eq!(fs::read(&output).unwrap(), edit.bytes());

    fs::write(dir.join("main.luau"), ENTRY).unwrap();
    fs::write(
        dir.join("ax.toml"),
        format!("{PROJECT}[atlases]\n3='riders.png'\n"),
    )
    .unwrap();
    let original = fs::copy("examples/pickup/riders.png", dir.join("riders.png")).unwrap();
    let atlas = build(&dir).unwrap();
    let full = cli(&dir, &output, true);
    assert_eq!(full, format!("{atlas}\n"));
    let row = format!("atlas riders.png id=3 original={original} compiled=512 stored=shared\n");
    assert_eq!(full.matches(&row).count(), 1);
    assert_eq!(full, format!("{}\n", atlas.report()));

    fs::write(
        dir.join("ax.toml"),
        format!("{PROJECT}[atlases]\n4='riders.png'\n3='riders.png'\n"),
    )
    .unwrap();
    let shared = build(&dir).unwrap().to_string();
    assert_eq!(shared.matches(&row).count(), 1);
    assert!(shared.contains(
        "atlas riders.png id=4 source_alias=atlas.3 original=shared compiled=512 stored=shared"
    ));
    assert!(shared.contains("planned_gpu=1024"));

    let manifest = |name| {
        fs::write(
            dir.join("ax.toml"),
            format!("{PROJECT}[atlases]\n3='{name}'\n"),
        )
        .unwrap()
    };
    fs::create_dir_all(dir.join("ui/hud")).unwrap();
    fs::rename(dir.join("riders.png"), dir.join("ui/hud/riders.png")).unwrap();
    manifest("ui/hud/riders.png");
    assert_eq!(build(&dir).unwrap().bytes(), atlas.bytes());
    for name in [
        "ui//riders.png",
        "ui/./riders.png",
        "../riders.png",
        "/riders.png",
        "ui/../riders.png",
        "aux/riders.png",
        "ui/nul.png",
        r"ui\riders.png",
        "c:/riders.png",
    ] {
        manifest(name);
        assert!(
            build(&dir).err().unwrap().contains("project-relative"),
            "{name}"
        );
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("ui", dir.join("alias")).unwrap();
        manifest("alias/hud/riders.png");
        assert!(build(&dir).err().unwrap().contains("links are not allowed"));
    }
    assert_eq!(fs::read(&output).unwrap(), atlas.bytes());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn independent_writer_bytes() {
    // Independent Zstd frame generated with Python compression.zstd and checksum_flag=1.
    let expected = b"AXZ1\x02\0\x01\0\x11\0\0\0\x15\0\0\0\
        \x01\0\x01\0\0\0\0\0\0\x04duel\x01\x02\0\
        \x08\0\0\0\x28\xb5\x2f\xfd\x24\x08\x41\x00\x00\x72\x65\x74\x75\x72\x6e\x20\x37\xef\x52\xf4\x66";
    let dir = project("identity");
    fs::write(dir.join("main.luau"), "return 7").unwrap();
    let output = dir.join("game.axrom");
    let report = cli(&dir, &output, true);
    println!("{report}");
    assert_eq!(fs::read(&output).unwrap(), expected);
    assert!(report.contains("main.luau: remove unused text"));
    // Independent known output for both declaration orders, not just equality
    // between two local builds. Same source, different manifest and duration.
    let prefix = b"AXZ1\x02\0\x01\0\x1d\0\0\0\x15\0\0\0\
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
    for _ in 0..22_364_119 {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        source.push(char::from(b'0' + (seed & 63) as u8));
    }
    fs::write(dir.join("main.luau"), &source).unwrap();
    const EXACT: &str = "duel-123456789012";
    for (id, n) in [
        ("duel-12345678901", 16_777_215usize),
        (EXACT, 16_777_216),
        ("duel-1234567890123", 16_777_217),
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
    // Add the actual mesh to the exact-fit script. Its checksum counts too.
    let config = PROJECT.replace("duel", EXACT);
    fs::write(dir.join("ax.toml"), format!("mesh='pickup'\n{config}")).unwrap();
    fs::copy("examples/pickup/mesh.json", dir.join("mesh.json")).unwrap();
    let report = cli(&dir, &output, false);
    assert!(report.contains("encoding=compact-static-v12") && report.contains("over=135"));
    assert_eq!(fs::read(&output).unwrap(), good);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn per_console_limits_are_checked_against_each_match_layout() {
    use ax_core::{
        game::Context,
        peer::{Endpoint, Setup},
    };
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("main.luau"), ENTRY).unwrap();
    let export = |limit: &str| {
        fs::write(dir.path().join("ax.toml"),
            format!("max_local_players = {limit}\nactions=[]\ncontract=1\nentry='main.luau'\n[modes]\narena=[[8],[16]]\ncoop=[[2],[4]]\n")).unwrap();
        build(dir.path())
    };
    for bad in ["0", "6", "-1", "1.5", "true", "{}", "{arena=0}", "{typo=1}"] {
        assert!(
            export(bad).err().unwrap().contains("max_local_players"),
            "{bad}"
        );
    }
    assert_eq!(
        export("1").unwrap().bytes(),
        export("{coop=1, arena=1}").unwrap().bytes()
    );
    let cart = export("{arena=4, coop=1}").unwrap();
    let budgets = Budgets::new(32 << 20);
    let admit = |mode: &str, groups: &[u8]| {
        let seats: Vec<_> = (1..).zip(groups.iter().copied()).collect();
        let ctx = Context {
            version: 1,
            mode: mode.into(),
            seed: 1,
            teams: vec![None; groups.len()],
            params: Default::default(),
        };
        for peer in 0..=*groups.iter().max().unwrap() {
            Setup::new(
                &budgets,
                cart.bytes(),
                &ctx,
                &seats,
                Endpoint { peer, session: 1 },
                [1; 32],
            )?;
        }
        Ok::<_, String>(())
    };
    admit("coop", &[0, 1, 2, 3]).unwrap();
    assert!(admit("coop", &[0, 0, 1, 1]).is_err());
    admit("arena", &[0, 0, 0, 0, 1, 1, 2, 3]).unwrap();
    admit("arena", &[0, 1, 0, 0, 1, 2, 0, 1, 2, 2, 2, 3, 3, 3, 3, 1]).unwrap();
    admit("arena", &(0..16).collect::<Vec<_>>()).unwrap();
    for owners in [
        [0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3],
        [0, 0, 0, 0, 1, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3],
    ] {
        assert!(
            admit("arena", &owners)
                .unwrap_err()
                .contains("local players")
        );
    }
    // Neither a gap in the supported counts nor a new Console grants another slot.
    assert!(admit("arena", &[0, 1, 2, 3]).is_err());
    assert!(
        admit(
            "arena",
            &[0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4]
        )
        .is_err()
    );
    let mut slot = CartridgeSlot::new(&budgets);
    for invalid in [0, 6] {
        let mut bytes = cart.bytes().to_vec();
        let first = 16 + 9 + 2 + "arena".len();
        assert_eq!(bytes[first], 4);
        bytes[first] = invalid;
        assert!(
            slot.read_rom(bytes.as_slice(), None)
                .unwrap_err()
                .to_string()
                .contains("max_local_players")
        );
    }
}

#[test]
fn cartridge_defaults_are_canonical_and_session_overrides_win() {
    use ax_core::game::Context;
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    fs::write(dir.join("main.luau"), ENTRY).unwrap();
    let export = |params: &str| {
        fs::write(
            dir.join("ax.toml"),
            format!("title = 'Duel'\nactions = []\ndefault_params = {params}\n{PROJECT}"),
        )
        .unwrap();
        build(dir)
    };
    let cart = export("{ z = -2147483648, a = 2147483647 }").unwrap();
    assert_eq!(cart.manifest_version(), 8);
    assert_eq!(
        cart.bytes(),
        export("{ a = 2147483647, z = -2147483648 }")
            .unwrap()
            .bytes()
    );
    for invalid in ["true", "{ a = 1.5 }", "{ a = 2147483648 }", "{ '!' = 1 }"] {
        assert!(export(invalid).is_err(), "{invalid}");
    }
    let budgets = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&budgets);
    let mut ctx = Context {
        version: 1,
        mode: "duel".into(),
        teams: vec![None; 2],
        seed: 1,
        params: Default::default(),
    };
    slot.read_rom(cart.bytes(), Some(&ctx)).unwrap();
    let rom = slot.installed().unwrap();
    assert_eq!(rom.title(), Some("Duel"));
    assert_eq!(rom.manifest_version(), cart.manifest_version());
    assert_eq!(rom.resolve_params(&ctx).params["a"], i32::MAX);
    ctx.params.insert("a".into(), 0);
    assert_eq!(
        rom.resolve_params(&ctx).params,
        [("a".into(), 0), ("z".into(), i32::MIN)].into()
    );
    assert_eq!(ctx.params.len(), 1);
    ctx.params.extend((1..=31).map(|i| (format!("p{i}"), i)));
    assert!(
        slot.read_rom(cart.bytes(), Some(&ctx))
            .unwrap_err()
            .is_session_error()
    );
    let bytes = cart.bytes();
    let start = bytes.windows(3).position(|b| b == b"\x02\x01a").unwrap();
    for (offset, value) in [(0, 0), (0, 33), (1, 255), (8, b'a'), (8, b'!')] {
        let mut malformed = bytes.to_vec();
        malformed[start + offset] = value;
        assert!(slot.read_rom(&malformed[..], None).is_err());
    }
    assert_eq!(slot.installed().unwrap().title(), Some("Duel"));
}

#[test]
fn action_help_shares_manifest_storage_across_input_sessions() {
    let root = tempfile::tempdir().unwrap();
    let help = "Block incoming shots. ".repeat(2048);
    fs::write(root.path().join("main.luau"), ENTRY).unwrap();
    fs::write(
        root.path().join("ax.toml"),
        format!(
            "actions=[['block','button']]\n{PROJECT}[controls]\nblock={{description='{help}'}}\n"
        ),
    )
    .unwrap();
    let cart = build(root.path()).unwrap();
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    slot.read_rom(cart.bytes(), None).unwrap();
    let rom = slot.installed().unwrap();
    let manifest = u32::from_le_bytes(cart.bytes()[8..12].try_into().unwrap()) as usize;
    let charged = manifest + rom.source().len();
    let text = rom.action_description(0).unwrap();
    assert_eq!(text, help);
    assert_eq!(rom.action_description(1), None);
    let inputs = [(); 2].map(|_| rom.actions().unwrap().unwrap());
    for input in &inputs {
        assert_eq!(
            input.recording_json(),
            cart.actions().unwrap().recording_json()
        );
    }
    assert!(std::ptr::eq(rom.action_description(0).unwrap(), text));
    assert_eq!(b.usage(Resident).live, charged);
    assert_eq!(b.usage(Temporary).live, 0);
    let mut bad = cart.bytes().to_vec();
    bad[16 + manifest - 1] = 0xff;
    assert!(slot.read_rom(&bad[..], None).is_err());
    assert_eq!(
        slot.installed().unwrap().action_description(0),
        Some(help.as_str())
    );
    slot.unload();
    assert_eq!(b.usage(Resident).live, 0);
    assert_eq!(inputs[0], inputs[1]);
}

#[test]
fn display_title_does_not_supply_actions() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    fs::write(dir.join("main.luau"), ENTRY).unwrap();
    let budgets = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&budgets);
    for actions in ["", "actions = []\n"] {
        let title = "Café 春";
        let source = format!("title = '{title}'\n{actions}{PROJECT}");
        fs::write(dir.join("ax.toml"), source).unwrap();
        let cart = build(dir).unwrap();
        let bytes = cart.bytes();
        slot.read_rom(bytes, None).unwrap();
        let rom = slot.installed().unwrap();
        assert_eq!(rom.title(), Some(title));
        assert_eq!(rom.actions().unwrap().is_none(), actions.is_empty());
        let end = 16 + u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
        assert_eq!(&bytes[end - title.len()..end], title.as_bytes());
        for bad in [b'\n', 0xff] {
            let mut malformed = bytes.to_vec();
            malformed[end - title.len()] = bad;
            assert!(slot.read_rom(&malformed[..], None).is_err());
            assert_eq!(slot.installed().unwrap().title(), Some(title));
        }
    }
}

#[test]
fn editable_duel_and_reordered_declarations() {
    let dir = project("duel");
    let output = dir.join("game.axrom");
    let report = cli(Path::new("examples/duel"), &output, true);
    println!("{report}");
    let first = fs::read(&output).unwrap();
    assert_eq!(first.len(), 246);
    assert!(report.contains("final=246 remaining=16776970"));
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
fn records_reject_invalid_shapes_before_replacing_a_game() {
    let dir = project("shapes");
    let config = dir.join("ax.toml");
    let output = dir.join("game.axrom");
    let source = format!(
        "{PROJECT}{}",
        r#"
[scene.records.gate]
kind="region"
[scene.records.gate.shape]
kind="compound"
id=101
category=1
[[scene.records.gate.shape.children]]
kind="ball"
id=11
radius=2
[[scene.records.gate.shape.children]]
kind="box"
id=12
half=[1,2,3]
[scene.records.ramp]
kind="region"
[scene.records.ramp.shape]
kind="hull"
id=102
category=1
points=[[0,0,0],[0,1,0],[1,0,0],[0,0,1]]
[scene.records.wall]
kind="region"
[scene.records.wall.shape]
kind="mesh"
id=103
category=1
vertices=[[0,0,0],[1,0,0],[0,1,0]]
faces=[[17,1,2,3]]
"#
    );
    fs::write(&config, &source).unwrap();
    cli(&dir, &output, true);
    let good = fs::read(&output).unwrap();
    fs::write(
        &config,
        source.replace("[0,0,0],[0,1,0]", "[0,1,0],[0,0,0],[0,0,0]"),
    )
    .unwrap();
    cli(&dir, &output, true);
    assert_eq!(fs::read(&output).unwrap(), good);
    for (from, to, why) in [
        ("id=103", "id=102", "duplicate scene shape"),
        ("id=12", "id=11", "unique child"),
        ("half=[1,2,3]", "half=[1,0,3]", "half extents"),
        ("radius=2", "radius=inf", "radius"),
        ("kind=\"ball\"", "kind=\"compound\"", "compound child"),
        ("[0,0,1]", "[1,1,0]", "noncoplanar"),
        ("17,1,2,3", "17,1,2,4", "triangle index"),
        ("17,1,2,3", "17,1,2,1", "degenerate"),
        ("category=1", "category=-1", "category"),
    ] {
        fs::write(&config, source.replacen(from, to, 1)).unwrap();
        let fault = cli(&dir, &output, false);
        assert!(
            fault.contains("ax.toml:") && fault.contains("shape") && fault.contains(why),
            "{fault}"
        );
        assert_eq!(fs::read(&output).unwrap(), good);
    }
    fs::remove_dir_all(dir).unwrap();

    let budgets = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&budgets);
    slot.read_rom(&good[..], None).unwrap();
    let usage = || [Resident, PlannedGraphics, Temporary].map(|p| budgets.usage(p).live);
    let live = usage();
    let at = frame::script_end(&good) + 4;
    // Edit the uncompressed fields, then re-encode the frame with a valid checksum.
    let mut reject = |change: &dyn Fn(&mut [u8]), why: &str| {
        let mut bad = good.clone();
        frame::edit(&mut bad, at, change);
        let error = ax_core::cartridge::check_structure(&bad[..]).err().unwrap();
        assert!(
            !error.is_host_error() && error.to_string().contains(why),
            "{error}"
        );
        let error = slot.read_rom(&bad[..], None).unwrap_err();
        assert!(
            !error.is_host_error() && error.to_string().contains(why),
            "{error}"
        );
        assert_eq!(slot.installed().unwrap().source(), ENTRY);
        assert_eq!(usage(), live);
    };
    reject(&|data| data[0] |= 4, "scene");
    let at_shape = |data: &[u8], id| {
        let key = [id, 0, 0, 0, 1, 0, 0, 0];
        data.windows(key.len()).position(|w| w == key).unwrap()
    };
    reject(
        &|data| data[at_shape(data, 101) + 13 + 8] = 5,
        "compound child",
    );
    for (id, offset, value, why) in [
        (101, 9, 0, "at least one part"),
        (101, 13 + 25, 11, "unique child"),
        (101, 13 + 21, 0, "radius"),
        (102, 9, f32::INFINITY.to_bits(), "coordinate"),
        (102, 37, u32::MAX, "truncated"),
        (102, 41 + 12 + 8, 0, "unique hull"),
        (103, 0, 102, "duplicate scene shape"),
        (103, 9, u32::MAX, "truncated"),
        (103, 53, 0, "part ID"),
        (103, 65, 7, "triangle index"),
        (103, 65, 1, "degenerate"),
    ] {
        reject(
            &|data| {
                let pos = at_shape(data, id) + offset;
                data[pos..pos + 4].copy_from_slice(&value.to_le_bytes());
            },
            why,
        );
    }
    slot.read_rom(&good[..], None).unwrap();
    slot.unload();
    assert_eq!(usage(), [0; 3]);
}

#[test]
fn records_validate_before_publish_and_resident_allocation() {
    let dir = project("records");
    let output = dir.join("game.axrom");
    let source = include_str!("../examples/pickup/records.toml");
    let entry = include_str!("../examples/pickup/records.luau");
    let config = dir.join("ax.toml");
    fs::write(&config, source).unwrap();
    fs::write(dir.join("main.luau"), entry).unwrap();
    fs::copy("examples/pickup/mesh.json", dir.join("mesh.json")).unwrap();
    let start = Instant::now();
    let report = cli(&dir, &output, true);
    let export_time = start.elapsed();
    let good = fs::read(&output).unwrap();
    // Developer bounds validate the source; they do not change the ROM schema.
    let bounded = source.replace("\"number\"", "{ type = 'number', min = 10, max = 25 }");
    fs::write(&config, &bounded).unwrap();
    cli(&dir, &output, true);
    assert_eq!(fs::read(&output).unwrap(), good);
    for invalid in [
        bounded.replace("amount = 25", "amount = 26"),
        bounded.replace("amount = 10", "amount = 9"),
        bounded.replace("min = 10", "min = 26"),
        bounded.replace("max = 25", "max = nan"),
    ] {
        fs::write(&config, invalid).unwrap();
        assert!(cli(&dir, &output, false).contains("amount"));
        assert_eq!(fs::read(&output).unwrap(), good);
    }
    for (from, to, cause) in [
        ("records.west", "records.east", "duplicate"),
        ("records.east", "records.East", "ID"),
        ("\"marker\"", "\"body\"", "kind"),
        ("parent = \"lane\"", "parent = 'absent'", "parent"),
        (
            "kind = \"region\"",
            "kind = 'region'\nparent = 'west'",
            "cyclic",
        ),
        ("[2, 1, 3]", "[nan, 1, 3]", "translation"),
        ("[2, 1, 3]", "[1e100, 1, 3]", "transform"),
        ("[0, 2, 0, 0]", "[0, 0, 0, 0]", "rotation"),
        ("scale = [2, 1, 1]", "scale = [0, 1, 1]", "scale"),
        ("amount = 25", "amount = '25'", "finite number"),
        ("amount = 25", "extra = 25", "undeclared"),
        ("\"number\"", "\"integer\"", "declaration"),
        ("\"healthpack\"", "10", "expected string"),
        ("start = \"west\"", "start = 'north'", "unknown record"),
        ("mesh = \"pickup\"", "mesh = 'other'", "unknown mesh"),
    ] {
        fs::write(&config, source.replacen(from, to, 1)).unwrap();
        let err = cli(&dir, &output, false);
        assert!(err.contains("ax.toml:") && err.contains(cause), "{err}");
        assert_eq!(fs::read(&output).unwrap(), good);
    }
    let (prefix, rows) = source.split_once("[scene.records.west]").unwrap();
    let (west, rest) = rows.split_once("[scene.records.east]").unwrap();
    fs::write(
        &config,
        format!("{prefix}[scene.records.east]{rest}\n[scene.records.west]{west}"),
    )
    .unwrap();
    cli(&dir, &output, true);
    assert_eq!(fs::read(&output).unwrap(), good);
    fs::remove_dir_all(dir).unwrap();

    let budgets = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&budgets);
    let start = Instant::now();
    slot.read_rom(good.as_slice(), None).unwrap();
    let admission = start.elapsed();
    let word = |at| u32::from_le_bytes(good[at..at + 4].try_into().unwrap()) as usize;
    let len_at = frame::script_end(&good);
    let len = word(len_at);
    let at = len_at + 4;
    assert_eq!(good.len(), at + len + 135);
    let scene = zstd::stream::decode_all(&good[at..at + len]).unwrap();
    let raw = scene.len();
    let resident = entry.len() + 35 + raw + 151;
    assert!(report.contains(&format!(
        "scene ax.toml compiled={raw} stored={len} resident={raw}"
    )));
    assert!(report.contains(&format!("container=24 resident={resident} upload=108")));
    let live = || [Resident, PlannedGraphics, Temporary].map(|p| budgets.usage(p).live);
    assert_eq!(live(), [resident, 108, 0]);
    let peak = budgets.usage(Temporary).peak;
    println!(
        "records export={export_time:?} admission={admission:?} temporary_peak={peak} sha256={:x}\n{report}",
        Sha256::digest(&good)
    );
    let baseline = budgets.usage(Resident);
    let mut reject = |bytes: &[u8], cause: &str| {
        let err = slot.read_rom(bytes, None).unwrap_err().to_string();
        assert!(
            err.contains(cause) && err.len() < 120,
            "{err}, expected {cause}"
        );
        // A compressed scene needs its own destination to validate. No
        // other resident payloads should be acquired on this failing path.
        assert!(budgets.usage(Resident).peak <= baseline.live + raw);
        assert_eq!(live(), [resident, 108, 0]);
        assert_eq!(slot.installed().unwrap().source(), entry);
    };
    reject(&good[..at + len], "mesh");
    let mut bad = good.clone();
    bad[len_at..at].copy_from_slice(&u32::MAX.to_le_bytes());
    reject(&bad, "scene length");
    let directory =
        b"\x01\x03\x04east\x04lane\x04west\x03\x06amount\x01\x0bpickup type\x02\x05start\x03";
    assert!(scene.starts_with(directory));
    let east = directory.len();
    let basis = east + b"\x01\x06pickup".len();
    let props = basis + 48;
    let lane = props + 1 + 10 + 3 + "healthpack".len();
    assert_eq!(&scene[lane..lane + 2], &[2, 0]);
    for (offset, replacement, cause) in [
        (1, &[255][..], "count"),
        (2, &[255], "scene"),
        (3, b"East", "ID"),
        (8, b"east", "ID"),
        (east - 1, &[0], "declaration"),
        (east, &[0], "kind"),
        (east + 2, b"absent", "mesh"),
        (basis, &[0; 12], "transform"),
        (basis + 36, &f32::INFINITY.to_le_bytes(), "transform"),
        (props, &[255], "count"),
        (props + 1, &[3], "field"),
        (props + 2, &[2], "mistyped"),
        (props + 3, &f64::NAN.to_le_bytes(), "number"),
        (props + 11, &[0], "unordered"),
        (props + 14, &[255], "text"),
        (lane + 53, &[3], "unknown scene record"),
    ] {
        let mut bad = good.clone();
        frame::edit(&mut bad, at, |raw| {
            raw[offset..offset + replacement.len()].copy_from_slice(replacement)
        });
        reject(&bad, cause);
    }
    for (pool, free) in [
        (Resident, budgets.remaining(Resident) - resident),
        (Temporary, (32 << 20) - peak),
    ] {
        let pressure = budgets.reserve(pool, free).unwrap();
        let over = budgets.reserve(pool, 1).unwrap();
        let before = live();
        assert!(
            slot.read_rom(good.as_slice(), None)
                .unwrap_err()
                .to_string()
                .contains("budget")
        );
        assert_eq!(live(), before);
        drop(over);
        slot.read_rom(good.as_slice(), None).unwrap();
        drop(pressure);
        assert_eq!(live(), [resident, 108, 0]);
    }
    slot.unload();
    assert_eq!(live(), [0; 3]);
}

#[path = "support/glb.rs"]
mod glb;

fn check_pickup<'a>(
    budgets: &'a Budgets,
    good: &[u8],
    format: &str,
    export: Duration,
    report: &str,
) -> CartridgeSlot<'a, ax_core::cartridge::Rom<'a>> {
    assert_eq!(good, build(Path::new("examples/pickup")).unwrap().bytes());
    // Parent × child maps (x,y,z) to (.5-x/4, .75-3y/8, z/4) metres.
    let mut slot = CartridgeSlot::new(budgets);
    let start = Instant::now();
    slot.read_rom(good, None).unwrap();
    let admission = start.elapsed();
    assert_pickup_geometry(&slot.installed().unwrap().mesh().unwrap());
    writeln!(
        std::io::stdout().lock(),
        "{format} {} sha256={:x} export={export:?} admission={admission:?} temporary_peak={}\n{report}",
        std::env::consts::OS,
        Sha256::digest(good),
        budgets.usage(Temporary).peak
    )
    .unwrap();
    slot
}

fn assert_pickup_geometry(view: &ax_core::cartridge::StaticMesh<'_>) {
    assert_eq!(view.id, "pickup");
    let x = 0.5f32 / 65535.;
    let y = 0.75f32 / 65535.;
    assert!(view.positions().eq([
        [x, 0.75, 0.],
        [-0.5, y, 0.],
        [x, y, 0.25],
        [x, -0.75, 0.],
        [0.5, y, 0.]
    ]));
    assert!(view.indices().eq([0, 1, 2, 1, 3, 2, 3, 4, 2, 4, 0, 2]));
    assert_eq!(view.bounds, [[-0.5, -0.75, 0.], [0.5, 0.75, 0.25]]);
}

fn reverse_faces(dir: &Path, write: impl Fn(&[u8])) {
    let data = include_bytes!("../examples/pickup/mesh.bin");
    let mut reversed = *data;
    for face in reversed[60..].chunks_exact_mut(6) {
        face.swap(0, 2);
    }
    write(&reversed);
    let cart = build(dir).unwrap();
    let budgets = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&budgets);
    slot.read_rom(cart.bytes(), None).unwrap();
    let mesh = slot.installed().unwrap().mesh().unwrap();
    assert!(mesh.indices().eq([0, 1, 2, 3, 0, 2, 4, 3, 2, 1, 4, 2]));
    assert_eq!(mesh.positions().next().unwrap()[0], -0.5);
    write(data);
}

fn check_attribute_recovery(dir: &Path, text: &str, write: impl Fn(&str)) {
    let output = dir.join("game.axrom");
    let good = fs::read(&output).unwrap();
    let tagged = text.replace(
        r#""mesh": 0"#,
        r#""mesh": 0, "extras":{"scene_id":"bank_n","camera":null,"weights":[[4294967296]]}"#,
    );
    assert_ne!(tagged, text);
    write(&tagged);
    assert_eq!(build(dir).unwrap().bytes(), good);
    for field in [
        r#""camera":0"#,
        r#""name":null"#,
        r#""extra":{}"#,
        r#""extras":{}"#,
    ] {
        write(&tagged.replace(r#""mesh": 0"#, &format!(r#""mesh": 0,{field}"#)));
        assert!(build(dir).is_err(), "{field}");
    }
    let changed = text.replace("0.75", "0.375");
    for bindings in [
        r#""POSITION":0,"POSITION":1"#,
        r#""POSITION":1,"POSITION":0"#,
        r#""POSITION":0,"POS\u0049TION":1"#,
        r#""NORMAL":0,"POSITION":1,"NORMAL":1"#,
    ] {
        write(&changed.replace(r#""POSITION": 1"#, bindings));
        let message = cli(dir, &output, false);
        println!("{bindings}: {}", message.trim_end());
        assert!(message.contains("duplicate"), "{message}");
        assert_eq!(fs::read(&output).unwrap(), good);
    }
    write(&changed);
    cli(dir, &output, true);
    let edited = fs::read(output).unwrap();
    assert_ne!(edited, good);
    println!("recovered changed ROM {:x}", Sha256::digest(edited));
}

#[test]
fn gltf_packed_export_and_recovery() {
    let dir = project("glb");
    let output = dir.join("game.axrom");
    let asset = dir.join("mesh.glb");
    let config = include_str!("../examples/pickup/ax.toml");
    fs::write(
        dir.join("ax.toml"),
        format!("mesh_source='mesh.glb'\n{config}"),
    )
    .unwrap();
    fs::copy("examples/pickup/main.luau", dir.join("main.luau")).unwrap();
    let text = glb::pickup();
    let data = include_bytes!("../examples/pickup/mesh.bin");
    let packed = glb::pack(&text, data);
    fs::write(&asset, &packed).unwrap();
    let start = Instant::now();
    let report = cli(&dir, &output, true);
    let export = start.elapsed();
    let good = fs::read(&output).unwrap();
    assert!(report.contains(&format!(
        "mesh mesh.glb id=pickup encoding=compact-static-v12 original={} compiled=151 stored=135 resident=151 planned_gpu=108",
        packed.len()
    )));
    let budgets = Budgets::new(32 << 20);
    let mut slot = check_pickup(&budgets, &good, "glb", export, &report);
    reverse_faces(&dir, |bytes| {
        fs::write(&asset, glb::pack(&text, bytes)).unwrap()
    });
    assert_eq!(cli(&dir, &output, true), report);
    assert_eq!(fs::read(&output).unwrap(), good);

    // Valid alternatives in the root must never rescue a malformed GLB.
    for file in ["mesh.json", "mesh.gltf", "mesh.bin"] {
        fs::copy(format!("examples/pickup/{file}"), dir.join(file)).unwrap();
    }
    let reject = |bytes: &[u8], reason: &str| {
        fs::write(&asset, bytes).unwrap();
        let message = cli(&dir, &output, false);
        println!("{}", message.trim_end());
        assert!(
            message.contains("mesh.glb:") && message.contains(reason),
            "{message}"
        );
        assert_eq!(fs::read(&output).unwrap(), good);
    };
    let bin = packed.len() - data.len() - 8;
    reject(&packed[..11], "header");
    reject(&packed[..packed.len() - 1], "length");
    for (offset, word, why) in [
        (0, *b"GLTF", "header"),
        (4, 1u32.to_le_bytes(), "header"),
        (8, 0u32.to_le_bytes(), "GLB length"),
        (12, 3u32.to_le_bytes(), "aligned"),
        (16, *b"BIN\0", "JSON"),
        (bin, 88u32.to_le_bytes(), "truncated"),
        (bin, 80u32.to_le_bytes(), "trailing"),
        (bin, 83u32.to_le_bytes(), "aligned"),
        (bin + 4, *b"JSON", "BIN"),
    ] {
        let mut bad = packed.clone();
        bad[offset..offset + 4].copy_from_slice(&word);
        reject(&bad, why);
    }
    let mut bad = glb::pack(&format!(" {}", text.trim_end()), data);
    let last = bad.len() - data.len() - 9;
    assert_eq!(bad[last], b' ');
    bad[last] = b'\t';
    reject(&bad, "space padding");
    for (from, to, why) in [
        (
            "\"asset\":",
            r#""extensionsRequired":["EXT_missing"],"asset":"#,
            "EXT_missing",
        ),
        (
            "\"byteLength\": 84",
            r#""uri":"../mesh.bin","byteLength":84"#,
            "URI",
        ),
        ("\"indices\": 0", r#""indices":0,"material":0"#, "material"),
        ("\"indices\": 0", r#""indices":4294967296"#, "index"),
        ("\"buffer\": 0", r#""buffer":1"#, "buffer 0"),
        ("\"count\": 12", r#""count":0"#, "count"),
        (
            "\"byteLength\": 60",
            r#""byteLength":60,"byteStride":8"#,
            "stride",
        ),
        ("\"byteLength\": 84", "\"byteLength\": 85", "byteLength"),
        ("\"byteLength\": 84", "\"byteLength\": 80", "padding"),
        ("\"byteLength\": 84", "\"byteLength\": 83", "bufferView"),
        (
            "\"byteLength\": 84",
            "\"byteLength\": 134217729",
            "byteLength",
        ),
    ] {
        reject(&glb::pack(&text.replace(from, to), data), why);
    }
    let large = " ".repeat((1 << 20) - text.trim_end().len()) + text.trim_end();
    fs::write(&asset, glb::pack(&large, data)).unwrap();
    assert_eq!(build(&dir).unwrap().bytes(), good);
    fs::write(&asset, glb::pack(&(" ".to_owned() + &large), data)).unwrap();
    assert_eq!(build(&dir).unwrap().bytes(), good);
    // Only the declared buffer, never its alignment bytes, is addressable.
    let padded_text = text.replace("\"byteLength\": 84", "\"byteLength\": 85");
    let mut padded = glb::pack(&padded_text, &[&data[..], &[42]].concat());
    fs::write(&asset, &padded).unwrap();
    assert_eq!(build(&dir).unwrap().bytes(), good);
    *padded.last_mut().unwrap() = 1;
    reject(&padded, "padding");
    slot.read_rom(File::open(&output).unwrap(), None).unwrap();
    fs::write(&asset, packed).unwrap();
    assert_eq!(cli(&dir, &output, true), report);
    assert_eq!(fs::read(output).unwrap(), good);
    check_attribute_recovery(&dir, &text, |s| {
        fs::write(&asset, glb::pack(s, data)).unwrap()
    });
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn gltf_static_mesh_export_and_recovery() {
    let dir = project("gltf");
    let output = dir.join("game.axrom");
    let asset = dir.join("mesh.gltf");
    let buffer = dir.join("mesh.bin");
    let text = include_str!("../examples/pickup/mesh.gltf");
    let data = include_bytes!("../examples/pickup/mesh.bin");
    let config = include_str!("../examples/pickup/ax.toml");
    fs::write(
        dir.join("ax.toml"),
        format!("mesh_source='mesh.gltf'\n{config}"),
    )
    .unwrap();
    fs::copy("examples/pickup/main.luau", dir.join("main.luau")).unwrap();
    fs::write(&asset, text).unwrap();
    fs::write(&buffer, data).unwrap();
    let start = Instant::now();
    let report = cli(&dir, &output, true);
    let export = start.elapsed();
    let good = fs::read(&output).unwrap();
    assert!(report.contains(&format!(
        "mesh mesh.gltf id=pickup encoding=compact-static-v12 original={} compiled=151 stored=135 resident=151 planned_gpu=108",
        text.len() + data.len()
    )));
    let budgets = Budgets::new(32 << 20);
    let mut slot = check_pickup(&budgets, &good, "gltf", export, &report);
    reverse_faces(&dir, |bytes| fs::write(&buffer, bytes).unwrap());
    assert_eq!(cli(&dir, &output, true), report);
    assert_eq!(fs::read(&output).unwrap(), good);
    // The same five points, with leading padding in each 16-byte stride.
    for (component, width) in [(5121, 1), (5125, 4)] {
        let mut doc: serde_json::Value = serde_json::from_str(text).unwrap();
        let mut bytes = Vec::new();
        for point in data[..60].chunks_exact(12) {
            bytes.extend([0xff; 4]);
            bytes.extend(point);
        }
        for &index in data[60..].iter().step_by(2) {
            bytes.extend(&u32::from(index).to_le_bytes()[..width]);
        }
        doc["accessors"][0]["componentType"] = component.into();
        doc["accessors"][1]["byteOffset"] = 4.into();
        doc["bufferViews"][0]["byteStride"] = 16.into();
        doc["bufferViews"][0]["byteLength"] = 80.into();
        doc["bufferViews"][1]["byteOffset"] = 80.into();
        doc["bufferViews"][1]["byteLength"] = (12 * width).into();
        doc["buffers"][0]["byteLength"] = bytes.len().into();
        fs::write(&asset, doc.to_string()).unwrap();
        fs::write(&buffer, bytes).unwrap();
        assert_eq!(build(&dir).unwrap().bytes(), good);
    }
    fs::write(&buffer, data).unwrap();
    // The same half turn with exporter rounding or a length that underflows when squared.
    let tiny_turn = "[0, 0, 2e-162, 0]";
    for rotation in ["[0, 0, 1.00005, 0]", tiny_turn] {
        let turned = text.replace("[0, 0, 1, 0]", rotation);
        assert_ne!(turned, text);
        fs::write(&asset, turned).unwrap();
        assert_eq!(build(&dir).unwrap().bytes(), good);
    }
    // The legacy file must never mask a bad explicitly selected asset.
    fs::copy("examples/pickup/mesh.json", dir.join("mesh.json")).unwrap();
    let reject = |reason: &str| {
        let message = cli(&dir, &output, false);
        assert!(
            message.contains("mesh.") && message.contains(reason),
            "{message}"
        );
        assert_eq!(fs::read(&output).unwrap(), good);
    };
    for (key, replacement, reason) in [
        (
            "\"asset\":",
            r#""extensionsRequired":["EXT_missing"],"asset":"#,
            "EXT_missing",
        ),
        (
            "\"indices\": 0",
            "\"indices\": 0, \"material\": 0",
            "material",
        ),
        (
            "\"POSITION\": 1",
            "\"POSITION\": 1, \"NORMAL\": 0",
            "NORMAL",
        ),
        ("\"mesh\": 0", "\"mesh\": 0, \"skin\": 0", "skin"),
        ("\"mesh\": 0", "\"mesh\": 1, \"mesh\": 0", "duplicate"),
        ("\"mesh\": 0", r#""mesh":4294967296"#, "index"),
        ("\"buffer\": 0", r#""buffer":1"#, "buffer 0"),
        ("\"mesh\": 0", r#""mesh":0,"unexpected":1"#, "unexpected"),
        (
            "\"POSITION\": 1",
            r#""POSITION":1,"COLOR_0":1"#,
            "COLOR_0: missing NORMAL",
        ),
        (
            "\"POSITION\": 1",
            r#""POSITION":1,"COLOR_1":1"#,
            "mesh 0 primitive 0: unsupported vertex attribute \"COLOR_1\"",
        ),
        ("\"count\": 12", r#""count":0"#, "count"),
        (
            "\"byteLength\": 60",
            r#""byteLength":60,"byteStride":0"#,
            "stride",
        ),
        ("\"mesh\": 0", "\"mesh\": 0, \"matrix\": []", "matrix"),
        ("\"nodes\": [1]", "\"nodes\": [0, 1]", "one scene root"),
        ("\"children\": [0]", "\"children\": [1]", "cyclic"),
        ("[0, 0, 1, 0]", "[0, 0, 0, 0]", "rotation"),
        ("[4, 4, 1]", "[4, 4, 0]", "bounds"),
        ("\"count\": 5", "\"count\": 18446744073709551615", "count"),
        ("\"byteLength\": 60", "\"byteLength\": 59", "bufferView"),
        ("\"byteOffset\": 60", "\"byteOffset\": 64", "bufferView"),
        ("\"byteOffset\": 60", "\"byteOffset\": 59", "alignment"),
        ("\"byteOffset\": 60", "\"byteOffset\": 56", "overlapping"),
        (
            "\"byteLength\": 84",
            "\"byteLength\": 134217729",
            "byteLength",
        ),
    ] {
        fs::write(&asset, text.replacen(key, replacement, 1)).unwrap();
        reject(reason);
    }
    let mut doc: serde_json::Value = serde_json::from_str(text).unwrap();
    let primitive = doc["meshes"][0]["primitives"][0].clone();
    doc["meshes"][0]["primitives"] = serde_json::json!([primitive, primitive]);
    fs::write(&asset, doc.to_string()).unwrap();
    // Both primitives can share the accessors. A malformed second primitive
    // must still fail before it can replace the last good single-mesh cart.
    let pair = build(&dir).unwrap();
    // The same rotation must also survive as a retained model node.
    let mut tiny = doc.clone();
    tiny["nodes"][0]["rotation"] = serde_json::from_str(tiny_turn).unwrap();
    fs::write(&asset, tiny.to_string()).unwrap();
    assert_eq!(build(&dir).unwrap().bytes(), pair.bytes());
    fs::write(&asset, doc.to_string()).unwrap();
    slot.read_rom(pair.bytes(), None).unwrap();
    let rom = slot.installed().unwrap();
    assert_eq!(rom.envelope_version(), 9);
    let mut groups = rom.assets();
    let pickup = groups.next().unwrap();
    assert_eq!(pickup.parts.len(), 2);
    assert_eq!(pickup.groups[0].parts, 0..2);
    assert!(groups.next().is_none());
    drop(groups);
    // Reseal the directory so the ownership checks run past the checksum.
    let at = pair.bytes().len() - pair.report().model_stored;
    let raw = zstd::stream::decode_all(&pair.bytes()[at + 4..pair.bytes().len() - 32]).unwrap();
    let live = || [Resident, Temporary, PlannedGraphics].map(|p| budgets.usage(p).live);
    let before = live();
    for (offset, word) in [(4, 1u32), (8, 0), (20, 1), (24, 1), (24, 3)] {
        let mut dir = raw.clone();
        dir[offset..offset + 4].copy_from_slice(&word.to_le_bytes());
        let mut cart = pair.bytes()[..at + 4].to_vec();
        cart.extend(frame::encode(&dir, 1));
        cart.extend(Sha256::digest(&cart[at..]));
        assert!(slot.read_rom(cart.as_slice(), None).is_err());
        assert_eq!(before, live());
        assert_eq!(slot.installed().unwrap().meshes().count(), 2);
    }
    doc["meshes"][0]["primitives"][1]["indices"] = serde_json::json!(999);
    fs::write(&asset, doc.to_string()).unwrap();
    reject("accessor index");
    for uri in [
        "../mesh.bin",
        "..%2fmesh.bin",
        r"..\\mesh.bin",
        "file:///mesh.bin",
        "https://invalid/mesh.bin",
        "mesh.bin:stream",
        "data:;base64,AAAA",
    ] {
        fs::write(&asset, text.replace("mesh.bin", uri)).unwrap();
        reject("disallowed buffer URI");
    }
    // An explicit caller grant still bounds one complete source bundle.
    File::create(&asset).unwrap().set_len(8193).unwrap();
    let error = ax_core::cartridge::export::build_with_limit(&dir, 8192)
        .err()
        .unwrap();
    assert!(
        error.contains("exceeds JSON allowance of 8192 bytes"),
        "{error}"
    );
    assert_eq!(fs::read(&output).unwrap(), good);
    fs::write(&asset, text).unwrap();
    fs::remove_file(&buffer).unwrap();
    reject("mesh.bin:1: missing; restore file");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&output, &buffer).unwrap();
        reject("not a link");
        fs::remove_file(&buffer).unwrap();
    }
    fs::write(&buffer, &data[..83]).unwrap();
    reject("truncated");
    File::create(&buffer).unwrap().set_len(16_777_217).unwrap();
    reject("oversized");
    for (at, byte, reason) in [
        (60, 5, "out of range"),
        (
            62,
            0,
            "mesh 0 primitive 0: triangle 0 (indices 0, 0, 4): degenerate mesh face",
        ),
        (11, 127, "bounds"),
    ] {
        let mut bad = *data;
        bad[at] = byte;
        fs::write(&buffer, bad).unwrap();
        reject(reason);
    }
    // The first two corners remain distinct locally but round together after baking.
    let distant = text.replace("[-0.5, 0, -0.25]", "[67108864, 67108864, -0.25]");
    fs::write(&asset, distant).unwrap();
    fs::write(&buffer, data).unwrap();
    reject("mesh 0 primitive 0: triangle 0 (indices 0, 1, 4): degenerate mesh face");
    fs::write(&asset, text).unwrap();
    let mut invalid = *data;
    invalid[..4].copy_from_slice(&f32::NAN.to_le_bytes());
    fs::write(&buffer, invalid).unwrap();
    reject("non-finite");
    fs::write(&buffer, data).unwrap();
    slot.read_rom(File::open(&output).unwrap(), None).unwrap();
    assert_eq!(cli(&dir, &output, true), report);
    assert_eq!(fs::read(&output).unwrap(), good);
    check_attribute_recovery(&dir, text, |s| fs::write(&asset, s).unwrap());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn room_directory_identity_and_recovery() {
    let dir = project("room");
    let config = include_str!("../examples/pickup/room.toml");
    let manifest = dir.join("ax.toml");
    fs::write(&manifest, config).unwrap();
    fs::write(
        dir.join("main.luau"),
        include_bytes!("../examples/pickup/room.luau"),
    )
    .unwrap();
    for id in ["block", "globe"] {
        fs::create_dir(dir.join(id)).unwrap();
        fs::copy(
            format!("examples/pickup/{id}/mesh.json"),
            dir.join(id).join("mesh.json"),
        )
        .unwrap();
    }
    let original = build(&dir).unwrap();
    let bytes = original.bytes();
    // Scene diagnostics must identify the edited key, not the first scene table.
    for (from, to, expected) in [
        (
            "pickup-duel",
            "duelN",
            "invalid mode ID \"duelN\": 'N' at position 5",
        ),
        (
            "records.north",
            "records.bankN",
            "invalid record ID \"bankN\": 'N' at position 5",
        ),
        ("records.north", "records.\"bank.1\"", "'.'"),
        ("records.north", "records.1bank", "'1'"),
        ("records.north", "records.\"\"", "empty"),
        (
            "records.north",
            "records.abcdefghijklmnopqrstuvwxyz1234567",
            "33 bytes",
        ),
        ("base = { type", "base = { unknown", "declaration"),
        ("kind = \"region\"", "kind = \"vehicle\"", "kind"),
        (
            "base = 0x207575",
            "base = 0x1000000",
            "outside declared range",
        ),
    ] {
        let line = config.lines().position(|s| s.contains(from)).unwrap() + 1;
        let source = config.replacen(from, to, 1);
        fs::write(&manifest, source).unwrap();
        let error = build(&dir).err().unwrap();
        assert!(
            error.starts_with(&format!("ax.toml:{line}:")) && error.contains(expected),
            "{error}"
        );
        if from == "records.north" || from == "pickup-duel" {
            assert!(
                error.contains("1-32") && error.contains("[a-z][a-z0-9_-]*"),
                "{error}"
            );
        }
    }
    let block = "block = \"block/mesh.json\"";
    let globe = "globe = \"globe/mesh.json\"";
    fs::write(
        &manifest,
        config.replace(&format!("{block}\n{globe}"), &format!("{globe}\n{block}")),
    )
    .unwrap();
    assert_eq!(build(&dir).unwrap().bytes(), bytes);
    for bad in [
        config.replace(globe, ""),
        config.replace("globe/mesh.json", "../mesh.json"),
        config.replace(globe, block),
    ] {
        fs::write(&manifest, bad).unwrap();
        assert!(build(&dir).is_err());
    }
    fs::write(
        &manifest,
        config
            .replace(globe, "")
            .replace("mesh = \"globe\"", "mesh = \"block\""),
    )
    .unwrap();
    let single = build(&dir).unwrap();
    fs::write(&manifest, config).unwrap();
    fs::write(
        dir.join("globe/mesh.json"),
        include_str!("../examples/pickup/globe/mesh.json").replace("0.850651", "0.9"),
    )
    .unwrap();
    let edited = build(&dir).unwrap();
    fs::remove_dir_all(dir).unwrap();
    let budgets = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&budgets);
    let live = || [Resident, Temporary, PlannedGraphics].map(|p| budgets.usage(p).live);
    let geometry = |slot: &CartridgeSlot<'_, ax_core::cartridge::Rom<'_>>| {
        slot.installed()
            .unwrap()
            .meshes()
            .map(|m| (m.id.to_owned(), m.geometry().to_vec()))
            .collect::<Vec<_>>()
    };
    slot.read_rom(bytes, None).unwrap();
    assert_eq!(slot.installed().unwrap().envelope_version(), 7);
    let good = geometry(&slot);
    assert_eq!((&*good[0].0, &*good[1].0), ("block", "globe"));
    let costs = [original.report().resident_bytes(), 0, 624];
    assert_eq!(live(), costs);
    for cart in [&single, &original] {
        let isolated = Budgets::new(32 << 20);
        let mut fresh = CartridgeSlot::new(&isolated);
        let available = cart.report().planned_graphics();
        let _fill = isolated
            .reserve(
                PlannedGraphics,
                isolated.remaining(PlannedGraphics) - available,
            )
            .unwrap();
        let last = isolated.reserve(PlannedGraphics, 1).unwrap();
        assert!(fresh.read_rom(cart.bytes(), None).is_err());
        assert_eq!(isolated.usage(Resident).peak, 0);
        drop(last);
        fresh.read_rom(cart.bytes(), None).unwrap();
        assert_eq!(isolated.remaining(PlannedGraphics), 0);
    }
    for (pool, bytes_needed) in [(Resident, costs[0]), (PlannedGraphics, costs[2])] {
        let spare = budgets.remaining(pool) - bytes_needed;
        let fill = budgets.reserve(pool, spare).unwrap();
        let last = budgets.reserve(pool, 1).unwrap();
        let prior = live();
        assert!(slot.read_rom(bytes, None).is_err());
        assert_eq!(geometry(&slot), good);
        assert_eq!(live(), prior);
        drop(last);
        slot.read_rom(bytes, None).unwrap();
        drop(fill);
        assert_eq!(live(), costs);
    }
    // Directory = count, (length, record) x 2; lengths include digests.
    let meshes = &original.report().meshes;
    let count = bytes.len() - (4 + 4 + meshes[0].stored + 4 + meshes[1].stored);
    assert_eq!(&bytes[count..count + 4], &2u32.to_le_bytes());
    for offset in [
        count,
        count + 4,
        count + 8 + meshes[0].stored,
        bytes.len() - 1,
    ] {
        let mut bad = bytes.to_vec();
        bad[offset] ^= 0xff;
        assert!(slot.read_rom(&bad[..], None).is_err());
        assert_eq!(geometry(&slot), good);
        assert_eq!(live(), costs);
    }
    slot.read_rom(edited.bytes(), None).unwrap();
    let changed = geometry(&slot);
    assert_eq!(changed[0], good[0]);
    assert_ne!(changed[1], good[1]);
    slot.read_rom(single.bytes(), None).unwrap();
    assert_eq!(geometry(&slot), good[..1]);
    assert_eq!(live()[2], 240);
    slot.read_rom(bytes, None).unwrap();
    assert_eq!(geometry(&slot), good);
    assert_eq!(live(), costs);
    drop(slot);
    assert_eq!(live(), [0; 3]);
}

#[test]
fn static_mesh_clean_exports_and_recovery() {
    let dir = project("mesh");
    let publish = dir.join("publish");
    fs::create_dir(&publish).unwrap();
    let output = publish.join("game.axrom");
    let start = Instant::now();
    let report = cli(Path::new("examples/pickup"), &output, true);
    let export_time = start.elapsed();
    let good = fs::read(&output).unwrap();
    let source = include_str!("../examples/pickup/main.luau");
    let mesh = include_str!("../examples/pickup/mesh.json");
    let config = "mesh='pickup'\nactions=[['move','button']]\nentry='main.luau'\ncontract=1\n[modes]\npickup-duel=[[2,1,1],[2]]\n[default_params]\nspawn_distance=60";
    let asset = dir.join("mesh.json");
    fs::write(dir.join("main.luau"), source).unwrap();
    fs::write(dir.join("ax.toml"), config).unwrap();
    assert!(cli(&dir, &output, false).contains("mesh.json"));
    assert_eq!(fs::read(&output).unwrap(), good);
    for invalid in [
        "[[[0,0,0],[1,0,0],[0,1,0]],[[0,1,2]]]".into(),
        mesh.replace("0.25", "1e80"),
        mesh.replace("[0, 1, 4]", "[1, 1, 4]"),
        mesh.replace("[3, 0, 4]", "[3, 0, 5]"),
        mesh.replace("[3, 0, 4]", "[3, 0]"),
        mesh.replace("\"positions\"", "\"skin\": [], \"positions\""),
    ] {
        fs::write(&asset, invalid).unwrap();
        assert!(cli(&dir, &output, false).contains("mesh.json"));
        assert_eq!(fs::read(&output).unwrap(), good);
    }
    fs::write(&asset, mesh).unwrap();
    fs::write(
        dir.join("ax.toml"),
        config.replace("'pickup'", "'../pickup'"),
    )
    .unwrap();
    assert!(cli(&dir, &output, false).contains("ax.toml:1:"));
    assert_eq!(fs::read(&output).unwrap(), good);
    fs::write(dir.join("ax.toml"), config).unwrap();
    let second = publish.join("clean.axrom");
    cli(&dir, &second, true);
    assert_eq!(fs::read(&second).unwrap(), good);
    fs::write(dir.join("ax.toml"), config.replace("'pickup'", "'token-2'")).unwrap();
    let renamed = build(&dir).unwrap();
    fs::write(dir.join("ax.toml"), config).unwrap();
    fs::write(&asset, mesh.replace("0.25", "0.5")).unwrap();
    cli(&dir, &output, true);
    let edited = fs::read(&output).unwrap();
    assert_ne!(edited, good);
    fs::remove_dir_all(dir).unwrap();

    let budgets = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&budgets);
    let start = Instant::now();
    slot.read_rom(good.as_slice(), None).unwrap();
    let read_time = start.elapsed();
    let rom = slot.installed().unwrap();
    assert_eq!(rom.source(), source);
    assert_eq!(rom.envelope_version(), 3);
    let view = rom.mesh().unwrap();
    assert_pickup_geometry(&view);
    let c = u32::from_le_bytes(good[12..16].try_into().unwrap()) as usize;
    let manifest = 35 + 1 + 1 + "spawn_distance".len() + 4;
    assert_eq!(good.len(), 20 + manifest + c + 135);
    assert!(report.contains(&format!(
        "mesh mesh.json id=pickup encoding=compact-static-v12 original={} compiled=151 stored=135 resident=151 planned_gpu=108",
        mesh.len()
    )));
    let resident = source.len() + manifest + 151;
    assert!(report.contains(&format!("container=20 resident={resident} upload=108")));
    assert!(report.contains(&format!(
        "final={} remaining={}",
        good.len(),
        16_777_216 - good.len()
    )));
    let peak = budgets.usage(Temporary).peak;
    let pools = [Resident, Temporary, PlannedGraphics];
    let live = || pools.map(|p| budgets.usage(p).live);
    assert_eq!(live(), [resident, 0, 108]);
    // Visible in both hosts' normal captured test runs, without a sidecar.
    writeln!(
        std::io::stdout().lock(),
        "compact-static-v12 {} sha256={:x} edited={:x} export={export_time:?} admission={read_time:?} temporary_peak={peak}\n{report}",
        std::env::consts::OS, Sha256::digest(&good), Sha256::digest(&edited)
    ).unwrap();
    let old = view.geometry().to_vec();
    // Reseal Pickup as a group whose second part is missing. A bogus
    // directory must not acquire any of the replacement mesh's storage.
    let mut bad = good.clone();
    let start = 20 + manifest + c;
    assert_eq!(bad[start], 12);
    bad[start] = 13;
    let stream = start + 37 + "pickup".len() + 4;
    bad.splice(stream..stream, [0, 2, 0, 0, 0]);
    let seal = bad.len() - 32;
    let digest = Sha256::digest(&bad[start..seal]);
    bad[seal..].copy_from_slice(&digest);
    let prior_peak = budgets.usage(Resident).peak;
    let err = slot.read_rom(bad.as_slice(), None).unwrap_err();
    assert!(
        err.to_string().contains("invalid packed mesh group"),
        "{err}"
    );
    assert_eq!(budgets.usage(Resident).peak, prior_peak);
    assert_eq!(live(), [resident, 0, 108]);
    assert_eq!(slot.installed().unwrap().mesh().unwrap().geometry(), old);

    for (pool, available) in [
        (Temporary, (32 << 20) - peak),
        (Resident, budgets.remaining(Resident) - resident),
        (PlannedGraphics, budgets.remaining(PlannedGraphics) - 108),
    ] {
        let pressure = budgets.reserve(pool, available).unwrap();
        let over = budgets.reserve(pool, 1).unwrap();
        let before = live();
        let err = slot.read_rom(edited.as_slice(), None).unwrap_err();
        assert!(err.to_string().contains("budget"));
        assert_eq!(live(), before);
        assert_eq!(slot.installed().unwrap().mesh().unwrap().geometry(), old);
        drop(over);
        slot.read_rom(edited.as_slice(), None).unwrap();
        let raised = slot.installed().unwrap().mesh().unwrap();
        assert_eq!(raised.id, "pickup");
        assert_eq!(
            raised.positions().nth(2),
            Some([0.5 / 65535., 0.75 / 65535., 0.5])
        );
        assert_eq!(raised.bounds[1], [0.5, 0.75, 0.5]);
        drop(pressure);
        slot.read_rom(good.as_slice(), None).unwrap();
        assert_eq!(live(), [resident, 0, 108]);
    }
    slot.read_rom(renamed.bytes(), None).unwrap();
    let token = slot.installed().unwrap().mesh().unwrap();
    assert_eq!(token.id, "token-2");
    assert_eq!(token.geometry(), old);
    slot.unload();
    assert_eq!(live(), [0; 3]);
}

#[test]
fn surface_mesh_charges_and_recovers() {
    let dir = project("surface");
    fs::write(dir.join("ax.toml"), format!("mesh='m'\n{PROJECT}")).unwrap();
    let source = r#"{"positions":[[0,0,0],[1,0,0],[0,1,0]],"triangles":[[0,1,2]],
        "normals":[[0,0,1],[0,0,1],[0,0,1]],
        "surface":{"uv":[[-1,0],[2,0],[0,1]],"tangents":[[1,0,0,1],[1,0,0,1],[1,0,0,1]],
        "images":{"size":[2,1],"layers":[[[8,16,32,64],[128,128,255,255]]]}}}"#;
    let asset = dir.join("mesh.json");
    let output = dir.join("game.axrom");
    fs::write(&asset, source).unwrap();
    let report = cli(&dir, &output, true);
    let good = fs::read(&output).unwrap();
    let geometry = 3 * 64 + 12;
    let upload = geometry + 8;
    let payload = 38 + geometry + 12 + 8;
    let at = 20 + 17 + u32::from_le_bytes(good[12..16].try_into().unwrap()) as usize;
    assert!(report.contains(&format!("resident={payload} planned_gpu={upload}")));
    assert_eq!(&good[at..at + 4], &[12, 0, 4, 16]);
    for bad in [
        source.replace("[2,1]", "[1,1]"),
        source.replace("[1,0,0,1]", "[0,0,1,1]"),
        source.replace("[-1,0]", "[1e80,0]"),
        source.replace("\"uv\"", "\"colors\":[],\"uv\""),
    ] {
        fs::write(&asset, bad).unwrap();
        assert!(cli(&dir, &output, false).contains("mesh.json"));
        assert_eq!(fs::read(&output).unwrap(), good);
    }
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    slot.read_rom(good.as_slice(), None).unwrap();
    let live = || [Resident, Temporary, PlannedGraphics].map(|p| b.usage(p).live);
    let resident = 17 + ENTRY.len() + payload;
    let original = slot
        .installed()
        .unwrap()
        .mesh()
        .unwrap()
        .geometry()
        .to_vec();
    assert_eq!(&original[48..64], &1f32.to_le_bytes().repeat(4));
    let stream = at + 38 + 4 + 16;
    let body = zstd::stream::decode_all(&good[stream..good.len() - 32]).unwrap();
    let images = 3 * 16 + 3 * 2;
    for (offset, value) in [
        (images, 0u32),
        (images + 4, u32::MAX),
        (images + 8, u32::MAX),
        (6, 0x8000),
        (16 + 14, 0x8000),
    ] {
        let mut bad = good[..stream].to_vec();
        let mut raw = body.clone();
        raw[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        bad.extend(frame::encode(&raw, 1));
        bad.extend(Sha256::digest(&bad[at..]));
        let err = slot.read_rom(&bad[..], None).unwrap_err();
        assert!(!err.to_string().contains("checksum"));
        assert_eq!(live(), [resident, 0, upload]);
    }
    fs::write(&asset, source.replace("8,16,32,64", "9,16,32,64")).unwrap();
    cli(&dir, &output, true);
    let changed = fs::read(&output).unwrap();
    let first_texel = |slot: &CartridgeSlot<'_, ax_core::cartridge::Rom<'_>>| {
        let mesh = slot.installed().unwrap().mesh().unwrap();
        mesh.images.unwrap().pixels[0]
    };
    for (pool, cost) in [(Resident, resident), (PlannedGraphics, upload)] {
        let pressure = b.reserve(pool, b.remaining(pool) - cost).unwrap();
        let over = b.reserve(pool, 1).unwrap();
        let before = live();
        assert!(
            slot.read_rom(&changed[..], None)
                .unwrap_err()
                .to_string()
                .contains("budget")
        );
        assert_eq!(live(), before);
        assert_eq!(first_texel(&slot), 8);
        assert_eq!(
            slot.installed().unwrap().mesh().unwrap().geometry(),
            original
        );
        drop(over);
        slot.read_rom(&changed[..], None).unwrap();
        assert_eq!(first_texel(&slot), 9);
        slot.read_rom(&good[..], None).unwrap();
        assert_eq!(first_texel(&slot), 8);
        drop(pressure);
        assert_eq!(live(), [resident, 0, upload]);
    }
    slot.unload();
    assert_eq!(live(), [0; 3]);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn static_mesh_winding_survives_cancellation() {
    let dir = project("winding");
    for name in ["ax.toml", "main.luau", "mesh.json"] {
        fs::copy(Path::new("examples/pickup").join(name), dir.join(name)).unwrap();
    }
    let output = dir.join("game.axrom");
    cli(&dir, &output, true);
    let good = fs::read(&output).unwrap();
    let at = frame::script_end(&good);
    let budgets = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&budgets);
    slot.read_rom(good.as_slice(), None).unwrap();
    let destinations = || [Resident, PlannedGraphics].map(|p| budgets.usage(p));
    let baseline = destinations();
    let original = slot
        .installed()
        .unwrap()
        .mesh()
        .unwrap()
        .geometry()
        .to_vec();

    // The first lies on y = 3x. The second has nonzero area in stored
    // binary32. Neither the origin nor which side faces us affects admission.
    for (positions, bounds, flat) in [
        (
            "[[1,3,0],[0,0,0],[6.938893903907228e-17,2.0816681711721685e-16,0]]",
            [0f32, 0., 0., 1., 3., 0.],
            true,
        ),
        (
            "[[1,1,0],[5e-17,0,0],[8e-17,5e-17,0]]",
            [5e-17, 0., 0., 1., 1., 0.],
            false,
        ),
        ("[[0,0,0],[1,0,0],[0,1,0]]", [0., 0., 0., 1., 1., 0.], false),
        ("[[0,0,0],[0,0,1],[1,0,0]]", [0., 0., 0., 1., 0., 1.], false),
        ("[[0,0,0],[0,1,0],[0,0,1]]", [0., 0., 0., 0., 1., 1.], false),
    ] {
        let xyz: [[f32; 3]; 3] = serde_json::from_str(positions).unwrap();
        let valid = !flat;
        for mut indices in [[0u32, 1, 2], [1, 0, 2]] {
            for _ in 0..3 {
                let json = format!(r#"{{"positions":{positions},"triangles":[{indices:?}]}}"#);
                fs::write(dir.join("mesh.json"), json).unwrap();
                // Frame an explicit float control even when the exporter refuses.
                let mut rom = good[..at].to_vec();
                rom.extend([12, 0, 1, 12, 3, 0, 0, 0, 3, 0, 0, 0]);
                rom.extend(bounds.into_iter().flat_map(f32::to_le_bytes));
                rom.extend(b"\x06pickup");
                let mut body: Vec<_> = xyz
                    .into_iter()
                    .flatten()
                    .flat_map(f32::to_le_bytes)
                    .collect();
                body.extend(indices.into_iter().flat_map(u32::to_le_bytes));
                rom.extend((body.len() as u32).to_le_bytes());
                rom.extend(frame::encode(&body, 1));
                rom.extend(Sha256::digest(&rom[at..]));
                let admission = slot.read_rom(rom.as_slice(), None);
                let report = cli(&dir, &output, valid);
                let installed = slot.installed().unwrap().mesh().unwrap();
                if valid {
                    admission.unwrap();
                    assert!(installed.indices().eq(indices));
                    slot.read_rom(&fs::read(&output).unwrap()[..], None)
                        .unwrap();
                    let view = slot.installed().unwrap().mesh().unwrap();
                    for (p, i) in view.positions().zip(indices) {
                        for (x, y) in p.into_iter().zip(xyz[i as usize]) {
                            assert!((x - y).abs() <= 1.5 / 65535.);
                        }
                    }
                } else {
                    assert!(report.contains("degenerate"));
                    assert!(admission.unwrap_err().to_string().contains("degenerate"));
                    assert_eq!(destinations().map(|u| u.live), baseline.map(|u| u.live));
                    assert_eq!(fs::read(&output).unwrap(), good);
                    assert_eq!(installed.geometry(), original);
                }
                assert_eq!(budgets.usage(Temporary).live, 0);
                println!("flat={flat} {indices:?}: export and admission accepted={valid}");
                indices.rotate_left(1);
            }
        }
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn static_mesh_preflight_before_reservations() {
    let build = build(Path::new("examples/pickup")).unwrap();
    let good = build.bytes();
    let at = good.len() - build.report().meshes[0].stored;
    assert_eq!(&good[at..at + 12], &[12, 0, 1, 6, 5, 0, 0, 0, 12, 0, 0, 0]);
    assert_eq!(&good[at + 36..at + 43], b"\x06pickup");
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    slot.read_rom(good, None).unwrap();
    let baseline = b.usage(Resident);
    let plan = b.usage(PlannedGraphics);
    let mut reject = |bytes: &[u8], cause: &str| {
        let err = slot.read_rom(bytes, None).unwrap_err().to_string();
        assert!(err.contains(cause) && err.len() < 120, "{err}");
        assert_eq!(b.usage(Resident), baseline);
        assert_eq!(b.usage(PlannedGraphics), plan);
        assert_eq!(b.usage(Temporary).live, 0);
        let old = slot.installed().unwrap().mesh().unwrap();
        assert_pickup_geometry(&old);
    };
    for end in at..good.len() {
        reject(&good[..end], &format!("ROM @{at}:"));
    }
    reject(&[good, &[0]].concat(), "checksum");
    reject(&[good, &good[at..]].concat(), "checksum");
    let mut damaged = good.to_vec();
    damaged[at + 47] ^= 1;
    reject(&damaged, "checksum");
    for (offset, value, cause) in [
        (0, u32::from_le_bytes([2, 0, 12, 0]), "version"),
        (0, u32::from_le_bytes([12, 0, 1, 17]), "stride"),
        (4, u32::MAX, "counts"),
        (8, 0, "counts"),
        (8, 11, "counts"),
        (8, u32::MAX, "counts"),
        (12, f32::NEG_INFINITY.to_bits(), "bounds"),
        (32, f32::NAN.to_bits(), "bounds"),
        (24, (-0.75f32).to_bits(), "bounds"),
        (36, 255, "ID"),
        (37, 0, "ID"),
        (43, 53, "length"),
    ] {
        let mut bad = good.to_vec();
        let m = &mut bad[at..];
        m[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        // Even a matching checksum must not authorize invalid geometry.
        let (payload, seal) = m.split_at_mut(m.len() - 32);
        seal.copy_from_slice(&Sha256::digest(&*payload));
        reject(&bad, cause);
    }
    // A malformed header never allocates. Invalid decoded indices and
    // false extrema can only be checked once the vertex stream is available.
    let body = zstd::stream::decode_all(&good[at + 47..good.len() - 32]).unwrap();
    assert_eq!(body.len(), 5 * 6 + 12 * 2);
    for (offset, value, why) in [
        (2, 0u16, "bounds"),
        (16, 0, "bounds"),
        (52, 5, "index"),
        (30, u16::MAX, "index"),
        (30, 1, "degenerate"),
        (30, 2, "degenerate"),
    ] {
        let mut raw = body.clone();
        raw[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
        let mut bad = good[..at + 47].to_vec();
        bad.extend(frame::encode(&raw, 1));
        bad.extend(Sha256::digest(&bad[at..]));
        let error = slot.read_rom(&bad[..], None).unwrap_err();
        assert!(error.to_string().contains(why), "{error}");
        assert_eq!(b.usage(Resident).live, baseline.live);
        assert_eq!(b.usage(PlannedGraphics).live, plan.live);
        assert_pickup_geometry(&slot.installed().unwrap().mesh().unwrap());
    }
    let mut corrupt_script = good.to_vec();
    corrupt_script[at - 1] ^= 1;
    assert!(
        slot.read_rom(corrupt_script.as_slice(), None)
            .unwrap_err()
            .to_string()
            .contains("Zstd")
    );
    assert_eq!(b.usage(PlannedGraphics).peak, 216);
    assert_eq!(b.usage(PlannedGraphics).live, 108);
    assert_eq!(b.usage(Resident).live, baseline.live);
    assert_eq!(b.usage(Temporary).live, 0);
    assert_pickup_geometry(&slot.installed().unwrap().mesh().unwrap());
    slot.read_rom(good, None).unwrap();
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
        (
            "[[2]]",
            "[[3,2,1],\n[2],[3,1,2]]",
            "ax.toml:5: duplicate layout in mode 'duel' at rows 1 and 3. Keep one row. Team size order does not matter. Assign seats with the session's teams array.",
        ),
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
        "--!strict\n--!optimize 2",
        "--!strict\n--!native",
        "-- hello\n@native local function f() end",
        "-- hello\nfor k in {} do end",
        "-- hello\nlocal n=#{ipairs}",
        "-- hello\nlocal s=`{#{ipairs} }`",
        "-- hello\nlocal n=2; n^=1",
        "-- hello\n-- bare\rCR",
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
