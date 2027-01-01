//! Tracker import, playback and seeking with generated modules and AX scores.
//! The original AX fixtures (MIT OR Apache-2.0) use one note and a looping
//! 32-frame square wave.
use super::*;
use ax_core::cartridge::{
    LIMITS, MAX_PACKAGED_BYTES,
    budget::{Budgets, CartridgeSlot, Pool},
    export::{
        build,
        document::{Access, Limits, Project},
    },
};

pub(super) fn fixtures() -> [(&'static str, Vec<u8>); 4] {
    let mut wave = [64u8; 32];
    wave[16..].fill(192);
    let mut module = vec![0; 2108];
    module[43] = 16;
    module[45] = 64;
    module[49] = 16;
    module[950] = 1;
    module[951] = 127;
    module[1080..1088].copy_from_slice(b"M.K.\x01\xac\x10\0");
    module.extend(wave);

    let mut s3m = vec![0; 272];
    s3m[28..30].copy_from_slice(&[26, 16]);
    s3m[32..44].copy_from_slice(&[2, 0, 1, 0, 1, 0, 0, 0, 0x20, 0x13, 2, 0]);
    s3m[44..52].copy_from_slice(b"SCRM\x40\x06\x7d\xb0");
    s3m[65..96].fill(255);
    s3m[97..102].copy_from_slice(&[255, 7, 0, 12, 0]);
    s3m[112] = 1;
    s3m[126] = 17;
    s3m[128] = 32;
    s3m[136] = 32;
    s3m[140] = 64;
    s3m[143..146].copy_from_slice(&[1, 0xab, 0x20]);
    s3m[188..197].copy_from_slice(b"SCRS\x45\x00\x20\x40\x01");
    s3m.extend(wave.map(|x| x ^ 128));

    let mut xm = vec![0; 336];
    xm[..17].copy_from_slice(b"Extended Module: ");
    xm[37] = 26;
    xm[38..58].copy_from_slice(b"AX original fixture ");
    xm[58..65].copy_from_slice(&[4, 1, 20, 1, 0, 0, 1]);
    xm[68..80].copy_from_slice(&[2, 0, 1, 0, 1, 0, 1, 0, 6, 0, 125, 0]);
    xm.extend([9, 0, 0, 0, 0, 64, 0, 132, 0, 49, 1, 0, 0, 0]);
    xm.extend([128; 127]);
    let mut instrument = [0; 263];
    instrument[..2].copy_from_slice(&263u16.to_le_bytes());
    instrument[27] = 1;
    instrument[29] = 40;
    xm.extend(instrument);
    let mut sample = [0; 40];
    sample[0] = 32;
    sample[8] = 32;
    sample[12..16].copy_from_slice(&[64, 0, 1, 128]);
    xm.extend(sample);
    let mut previous = 0;
    for value in wave {
        xm.push(value.wrapping_sub(previous));
        previous = value;
    }

    let mut it = vec![0; 358];
    it[..4].copy_from_slice(b"IMPM");
    it[32..45].copy_from_slice(&[2, 0, 0, 0, 1, 0, 1, 0, 20, 2, 20, 2, 1]);
    it[48..53].copy_from_slice(&[128, 48, 6, 125, 128]);
    it[64..128].fill(32);
    it[128..192].fill(64);
    it[193..200].copy_from_slice(&[255, 202, 0, 0, 0, 26, 1]);
    it[202..206].copy_from_slice(b"IMPS");
    it[219..222].copy_from_slice(&[64, 17, 64]);
    it[248..251].copy_from_slice(&[1, 32, 32]);
    it[258] = 32;
    it[262..264].copy_from_slice(&8363u16.to_le_bytes());
    it[274..276].copy_from_slice(&358u16.to_le_bytes());
    it[282..286].copy_from_slice(&[68, 0, 64, 0]);
    it[290..294].copy_from_slice(&[129, 3, 60, 1]);
    it.extend(wave);
    [("mod", module), ("s3m", s3m), ("xm", xm), ("it", it)]
}

pub(super) const CONFIG: &str =
    "contract=1\nentry='main.luau'\nactions=[['move','button']]\n[modes]\npickup-duel=[[2,1,1]]\n";

pub(super) fn export(dir: &Path, ok: bool) -> String {
    let out = export_command()
        .arg(dir)
        .arg(dir.join("game.axrom"))
        .output()
        .unwrap();
    assert_eq!(out.status.success(), ok, "{out:?}");
    String::from_utf8(if ok { out.stdout } else { out.stderr }).unwrap()
}

#[test]
fn shared_module_frames_keep_each_native_song_and_reject_bad_boundaries() {
    let c = Case::empty("tracker-shared");
    let dir = &c.root;
    fs::write(dir.join("main.luau"), ENTRY).unwrap();
    fs::write(
        dir.join("ax.toml"),
        format!("{CONFIG}[trackers]\na='a.it'\nb='b.it'\nc='a.it'\n"),
    )
    .unwrap();

    // A related pair, distinct titles and odd lengths, crossing a prediction band.
    let mut sample = fixtures()[3].1.clone();
    sample.truncate(358);
    let n = 131_117u32;
    sample[250..254].copy_from_slice(&n.to_le_bytes());
    let mut seed = 42u32;
    for _ in 0..n {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        sample.push((seed >> 24) as u8);
    }
    let mut other = sample.clone();
    other[4] = b'B';
    *other.last_mut().unwrap() ^= 31;
    fs::write(dir.join("a.it"), &sample).unwrap();
    fs::write(dir.join("b.it"), &other).unwrap();
    let packed = build(dir).unwrap();
    let bytes = packed.bytes();
    let start = frame::script_end(bytes) + 4;
    let data = start + 10;
    assert_eq!(&bytes[data + 8..data + 12], b"AXT1");
    assert!(packed.report().trackers.stored < sample.len() + 4096);
    assert!(packed.to_string().contains("frame_source=a"));
    let budgets = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&budgets);
    slot.read_rom(bytes, None).unwrap();
    let live = budgets.usage(Pool::Resident).live;
    assert_eq!(live, packed.report().resident_bytes());
    assert_eq!(
        slot.installed().unwrap().tracker("b"),
        Some(other.as_slice())
    );
    let a = slot.installed().unwrap().tracker("a").unwrap();
    assert!(std::ptr::eq(
        a,
        slot.installed().unwrap().tracker("c").unwrap()
    ));
    assert_eq!(a, sample);
    // Reseal after lying about the member count, transform and inner lengths.
    let end = bytes.len() - 4 - 32;
    let original = zstd::stream::decode_all(&bytes[data + 14..end]).unwrap();
    for (count, mode, len) in [(0, 0, 0), (3, 0, 0), (2, 2, 0), (2, 0, u32::MAX), (2, 0, 9)] {
        let mut raw = original.clone();
        if len != 0 {
            raw[..4].copy_from_slice(&len.to_le_bytes());
        }
        let frame = frame::encode(&raw, 9);
        let mut block = bytes[start..data + 4].to_vec();
        block.extend((frame.len() as u32 + 6).to_le_bytes());
        block.extend(b"AXT1");
        block.extend([count, mode]);
        block.extend(frame);
        let mut bad = bytes[..start - 4].to_vec();
        bad.extend((block.len() as u32 + 32).to_le_bytes());
        bad.extend(&block);
        bad.extend(Sha256::digest(&block));
        bad.extend([0; 4]);
        assert!(slot.read_rom(bad.as_slice(), None).is_err());
        assert_eq!(
            slot.installed().unwrap().tracker("b"),
            Some(other.as_slice())
        );
        assert_eq!(budgets.usage(Pool::Temporary).live, 0);
        assert_eq!(budgets.usage(Pool::Resident).live, live);
    }
    slot.read_rom(bytes, None).unwrap();

    // A single slowly varying signal wins with word prediction alone.
    // Cross the reset boundary and retain an unmatched last byte.
    let mut word = 0u16;
    for pair in sample[358..].chunks_exact_mut(2) {
        word = word.wrapping_add(u16::from(pair[0] & 15)).wrapping_sub(8);
        pair.copy_from_slice(&word.to_le_bytes());
    }
    *sample.last_mut().unwrap() = 0xeb;
    fs::write(
        dir.join("ax.toml"),
        format!("{CONFIG}[trackers]\na='a.it'\n"),
    )
    .unwrap();
    fs::write(dir.join("a.it"), &sample).unwrap();
    let solo = build(dir).unwrap();
    let bytes = solo.bytes();
    let tag = frame::script_end(bytes) + 4 + 4 + 8;
    assert_eq!(&bytes[tag..tag + 6], b"AXT1\x01\x01");
    slot.read_rom(bytes, None).unwrap();
    assert_eq!(
        slot.installed().unwrap().tracker("a"),
        Some(sample.as_slice())
    );
    slot.unload();
    assert_eq!(budgets.usage(Pool::Resident).live, 0);
}

#[test]
fn native_trackers() {
    // Check both the original module and the complete exported ROM on each host.
    let expected = [
        (
            "083ab83f00a81c326b5679c43c090e779516361f794aad846f135268ef5a9fac",
            "5c53f1075deccdd966e6afd99fd3ab38ea8b25f6cf858e9bf976c3e663c039b4",
        ),
        (
            "cbf1c54595981117442da19662830a651b58ee7088d1805ce4d6245cc10c7191",
            "ae2cda27c50d8a5f5252e3c1ff1c12ac3644fe3e71de1264dbdbb092d5e9070a",
        ),
        (
            "53d355b39b735aa8dd0cbb7a9b8ed0413a4e01b1b0eb1fb5edf00cfc881ee0c9",
            "535b8c6dcc8052052d22ed9e208809a71889eb9588a20c281063e228e73bc1ac",
        ),
        (
            "6abd525bb2eb6fa0bef170461ea283e57fd584e9f85d97bea9c3df1066f08acb",
            "f9fe733cc16045414d54d28990b9be3129e1b8152ddb9a39dbe0306f760e0fb3",
        ),
    ];
    for ((ext, data), (raw, packed)) in fixtures().into_iter().zip(expected) {
        let case = Case::with_project(ext, CONFIG, ENTRY);
        assert_eq!(case.run("plain", "4", BOTH, 0)["result"], score(1, 0));
        let dir = case.root.join("source");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("main.luau"), ENTRY).unwrap();
        let name = format!("theme.{ext}");
        fs::write(dir.join(&name), &data).unwrap();
        let config = format!("{CONFIG}[trackers]\ntheme='{name}'\n");
        fs::write(dir.join("ax.toml"), &config).unwrap();
        let source = hash(dir.join(&name));
        let report = export(&dir, true);
        let rom = dir.join("game.axrom");
        let bytes = fs::read(&rom).unwrap();
        let identity = hash(&rom);
        assert_eq!(source, raw);
        assert_eq!(identity, packed);
        assert!(report.contains(&format!("format={}", ext.to_ascii_uppercase())));
        println!("{ext} {source} {identity} {report}");
        assert_eq!(export(&dir, true), report);
        assert_eq!(fs::read(&rom).unwrap(), bytes);
        fs::write(dir.join(&name), &data[..data.len() - 1]).unwrap();
        assert!(export(&dir, false).contains(&name));
        assert_eq!(fs::read(&rom).unwrap(), bytes);
        fs::rename(&rom, case.cwd.join("game.axrom")).unwrap();
        fs::remove_dir_all(dir).unwrap();
        let installed = fs::read(case.cwd.join("game.axrom")).unwrap();
        let b = Budgets::new(32 << 20);
        let mut slot = CartridgeSlot::new(&b);
        let start = Instant::now();
        for _ in 0..32 {
            slot.read_rom(installed.as_slice(), None).unwrap();
            assert_eq!(
                slot.installed().unwrap().tracker("theme"),
                Some(data.as_slice())
            );
            slot.unload();
        }
        println!(
            "{ext} admission {:?} resident={} scratch={}",
            start.elapsed() / 32,
            b.usage(Pool::Resident).peak,
            b.usage(Pool::Temporary).peak
        );
        assert_eq!(b.usage(Pool::Resident).live, 0);
        assert_eq!(
            b.usage(Pool::Resident).peak,
            ENTRY.len() + 33 + 8 + 9 + data.len()
        );
        assert_eq!(b.usage(Pool::Temporary).live, 0);
        assert_eq!(b.usage(Pool::PlannedGraphics).peak, 0);
        let r = case.run("native", "4", BOTH, 0);
        assert_eq!(r["identity"]["format"]["envelope"], 5);
        assert_eq!(r["result"], score(1, 0));
    }
}

// The four different scores, order changes and upstream reference procedure
// live in tests/fixtures/trackers. Exercise a moved ROM without other audio.
#[test]
fn play_the_score_and_jump_to_its_second_order() {
    for (source, playing, seek) in [
        (
            "lantern.mod",
            "31bcc2e2062db257fcb2bcf5b6e742187ab892b0215492083710f6addfd90e37",
            "dd25f1fc966900fd51a9991fd304c5179b62639a2a1ab91bb8c1503e8b304a86",
        ),
        (
            "signal.s3m",
            "5ac232453bba0fef6cef9f0612d8339f295f73990a66caee17c014a7bfb590c7",
            "4dd29f84cbae171a806b8b591c9571bbf30f01d41bff50e9871f5854b95bfd00",
        ),
        (
            "riverside.xm",
            "40a959152766a2ebe0aaae29f5aae00010df66214807f460b908883cc169ca98",
            "fb285ffec05b412923313c007142591b80fa620edc0c3643e625780d29f28754",
        ),
        (
            "all-clear.it",
            "4a14478e42bee8e469c9487635bcdf96321cd5da500669269dbee20e20ddf3b9",
            "40bd4114fc60234b27fe8e28a836a81aaef3039e4d211476f7279b04a4d8aee0",
        ),
    ] {
        let c = Case::empty(source);
        fs::create_dir(&c.cwd).unwrap();
        c.put("session.json", SESSION);
        let dir = c.root.join("source");
        fs::create_dir(&dir).unwrap();
        fs::copy(
            Path::new("tests/fixtures/trackers").join(source),
            dir.join(source),
        )
        .unwrap();
        fs::write(
            dir.join("ax.toml"),
            format!("{CONFIG}[trackers]\nscore='{source}'\n"),
        )
        .unwrap();
        // A persistent request every update must not retrigger the intro.
        let repeat = "ax.music(1, 'score', {loop=true})";
        let mut cases = vec![
            ("loop", repeat, playing),
            (
                "jump",
                "if not duel.started then ax.music(1, 'score', {seek=1}) duel.started=true end",
                seek,
            ),
        ];
        if source == "lantern.mod" {
            cases.push(("padding", repeat, playing));
        }
        cases.push(("variant", repeat, playing));
        for (name, command, expected) in cases {
            if name == "padding" {
                // Same loop, with a full pattern's worth of sample bytes.
                // An unused order must not shift the start of the instrument.
                let path = dir.join(source);
                let mut song = fs::read(&path).unwrap();
                song[42..44].copy_from_slice(&512u16.to_be_bytes());
                song[954] = 2;
                song.extend_from_slice(&song[song.len() - 32..].repeat(31));
                fs::write(path, song).unwrap();
            } else if name == "variant" {
                // Same scores and waveforms in alternate native encodings.
                let mut song = fs::read(Path::new("tests/fixtures/trackers").join(source)).unwrap();
                match source {
                    "lantern.mod" => song[1080..1084].copy_from_slice(b"4CHN"),
                    "signal.s3m" | "riverside.xm" => {
                        if source == "signal.s3m" {
                            song[112 + 31] |= 4; // 16-bit, lengths in frames.
                        } else {
                            // OpenMPT can write just the two orders it uses.
                            song[60..64].copy_from_slice(&22u32.to_le_bytes());
                            song.drain(82..336);
                            let header = song.len() - 32 - 40;
                            song[header + 14] |= 16 | 32; // Stereo 16-bit.
                            song[header] = 128; // Length and loop in bytes.
                            song[header + 8] = 128;
                        }
                        let pcm = song.split_off(song.len() - 32);
                        song.extend(pcm.into_iter().flat_map(|sample| [0, sample]));
                        if source == "riverside.xm" {
                            song.extend_from_within(song.len() - 64..);
                            song.extend_from_slice(b"XTPMSTPM");
                        }
                    }
                    "all-clear.it" => {
                        // The same 32 samples as one IT 2.14 compressed block.
                        song[208 + 18] |= 8;
                        song.truncate(728);
                        song.extend([
                            36, 0, 0, 40, 36, 240, 167, 47, 64, 131, 7, 8, 240, 197, 155, 247, 207,
                            128, 128, 123, 236, 216, 221, 19, 96, 224, 223, 188, 120, 248, 16, 60,
                            104, 16, 64, 159, 191, 4,
                        ]);
                    }
                    _ => unreachable!(),
                }
                fs::write(dir.join(source), song).unwrap();
            }
            let entry = ENTRY.replace(
                "update = function()",
                &format!("update = function()\n{command}"),
            );
            fs::write(dir.join("main.luau"), entry).unwrap();
            export(&dir, true);
            fs::rename(dir.join("game.axrom"), c.cwd.join("game.axrom")).unwrap();
            c.invoke(name, "900", "--neutral --audio 0..900", 0);
            let take = c.cwd.join(name);
            let wav = fs::read(take.join("mix.wav")).unwrap();
            let pcm = &wav[44..];
            assert_eq!(pcm.len(), 360000 * 4);
            let frames = if name == "jump" { 153600 } else { 360000 };
            assert_eq!(
                format!("{:x}", Sha256::digest(&pcm[..frames * 4])),
                expected,
                "{source} {name}"
            );
            assert!(pcm[frames * 4..].iter().all(|&v| v == 0));
            let report: Value =
                serde_json::from_slice(&fs::read(take.join("report.json")).unwrap()).unwrap();
            let music = &report["audio"]["music"];
            assert_eq!(music["starts"], 1);
            assert_eq!(music["wraps"], u32::from(name != "jump"));
            assert_eq!(music["seeks"], u32::from(name == "jump"));
            assert_eq!(music["errors"], 0);
            assert_eq!(music["refused"], 0);
        }
    }
}

// Reframe a single module independently, so a valid digest and a valid Zstd
// stream cannot mask a missing reader-side structural check.
fn replace_block(rom: &[u8], data: &[u8], edit: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
    let word = |at| u32::from_le_bytes(rom[at..at + 4].try_into().unwrap()) as usize;
    let mut result = rom[..20 + word(8) + word(12)].to_vec();
    result[4] = 5;
    let compressed = frame::encode(data, 9);
    let mut block = b"\x01\x05theme\x00".to_vec();
    block.extend((data.len() as u32).to_le_bytes());
    block.extend((compressed.len() as u32).to_le_bytes());
    block.extend(compressed);
    edit(&mut block);
    result.extend(((block.len() + 32) as u32).to_le_bytes());
    result.extend(&block);
    result.extend(Sha256::digest(&block));
    result.extend([0; 4]);
    result
}

#[test]
fn catalog_work_counts_shared_tracker_sources_once() {
    let c = Case::empty("catalog-work");
    let it = &fixtures()[3].1;
    let mut config = format!("{CONFIG}[trackers]\n");
    for i in 0..9 {
        fs::write(c.root.join(format!("s{i}.it")), it).unwrap();
        config.push_str(&format!("id{i}='s0.it'\n"));
    }
    let check = |text: &str, input_bytes, edges, ok| {
        fs::write(c.root.join("ax.toml"), text).unwrap();
        let p = Project::open(
            &c.root,
            Limits {
                input_bytes,
                history_bytes: 8192,
            },
        )
        .unwrap();
        let (vm, _grant) = p.grant(Access::Read).unwrap();
        let list = vm.run(|lua| {
            lua.load(format!(
                "for i=1,{edges} do end; assert(project.list().assets.id0 == 's0.it')"
            ))
            .exec()
        });
        let read = vm.run(|lua| lua.load("assert(project.read('ax.toml').source)").exec());
        println!("limit={input_bytes} edges={edges} list={list:?} read={read:?}");
        assert_eq!((list.is_ok(), read.is_ok()), (ok, ok));
        if !ok {
            assert!(format!("{list:?}").contains("Work"));
        }
    };
    check(&config, 8192, 0, true);
    check(config.split_once("id8").unwrap().0, 1 << 20, 0, true);
    check(&config, 1 << 20, 0, true);
    // A cached module costs one file check even when 255 IDs share it.
    check(&config, 4900 * 1024, 0, true);
    let mut many = config.clone();
    for i in 9..255 {
        many.push_str(&format!("id{i}='s0.it'\n"));
    }
    check(&many, 4900 * 1024, 0, true);
    // A larger input grant is free. 300 units still cover 255 IDs and
    // one cached file check. With 250 units even the IDs cannot fit.
    check(&many, 10_001 * 1024, 9700, true);
    check(&many, 10_001 * 1024, 9750, false);
    for i in 1..9 {
        config = config.replace(&format!("id{i}='s0"), &format!("id{i}='s{i}"));
    }
    check(&config, 1 << 20, 0, true);
}

#[test]
fn mod_titles_can_start_with_xm_or_it_signatures() {
    let c = Case::with_project("tracker-title", CONFIG, ENTRY);
    let base = fs::read(c.cwd.join("game.axrom")).unwrap();
    let dir = c.root.join("source");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("main.luau"), ENTRY).unwrap();
    fs::write(
        dir.join("ax.toml"),
        format!("{CONFIG}[trackers]\ntheme='song.mod'\n"),
    )
    .unwrap();
    let limits = Limits {
        input_bytes: 8192,
        history_bytes: 8192,
    };
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    for (i, title) in [b"Extended Module: ".as_slice(), b"IMPM"]
        .into_iter()
        .enumerate()
    {
        let mut song = fixtures()[0].1.clone();
        song[..title.len()].copy_from_slice(title);
        fs::write(dir.join("song.mod"), &song).unwrap();
        let framed = replace_block(&base, &song, |_| {});
        let catalog = Project::open(&dir, limits);
        let built = build(&dir);
        let admitted = slot.read_rom(framed.as_slice(), None);
        println!(
            "catalog={:?} export={:?} admission={admitted:?}",
            catalog.as_ref().err(),
            built.as_ref().err()
        );
        let project = catalog.unwrap();
        let good = built.unwrap();
        assert_eq!(good.report().trackers.assets[0].format, "MOD");
        assert_eq!(good.bytes(), framed);
        admitted.unwrap();
        song[950] = 0;
        fs::write(dir.join("song.mod"), &song).unwrap();
        assert!(project.reload().is_err());
        assert!(build(&dir).is_err());
        assert!(
            slot.read_rom(replace_block(&base, &song, |_| {}).as_slice(), None)
                .is_err()
        );
        song[950] = 1;
        assert_eq!(slot.installed().unwrap().tracker("theme").unwrap(), song);
        good.publish(&c.cwd.join("game.axrom")).unwrap();
        assert_eq!(
            c.run(&format!("title{i}"), "4", BOTH, 0)["result"],
            score(1, 0)
        );
    }
}

#[test]
fn different_encodings_cannot_hide_duplicate_tracker_payloads() {
    let c = Case::with_project("canonical-tracker", CONFIG, ENTRY);
    let base = fs::read(c.cwd.join("game.axrom")).unwrap();
    let it = &fixtures()[3].1;
    let pair = |second: Option<&[u8]>| {
        replace_block(&base, it, |block| {
            block.splice(..8, *b"\x02\x01a\0\x01b\0");
            if let Some(data) = second {
                block[6] = 1;
                // Different Zstd encodings must not disguise equal native bytes.
                let compressed = frame::encode(data, 0);
                assert_ne!(&block[15..], compressed);
                block.extend((data.len() as u32).to_le_bytes());
                block.extend((compressed.len() as u32).to_le_bytes());
                block.extend(compressed);
            }
        })
    };
    let shared = pair(None);
    let duplicate = pair(Some(it));
    let mut edited = it.clone();
    *edited.last_mut().unwrap() ^= 1;
    let distinct = pair(Some(&edited));
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    slot.read_rom(shared.as_slice(), None).unwrap();
    let shared_cost = b.usage(Pool::Resident).live;
    assert_eq!(shared_cost, ENTRY.len() + 33 + 7 + 9 + it.len());
    let result = slot.read_rom(duplicate.as_slice(), None);
    println!(
        "shared={shared_cost} duplicate={result:?} live={}",
        b.usage(Pool::Resident).live
    );
    assert!(
        result
            .unwrap_err()
            .to_string()
            .contains("duplicate tracker payload")
    );
    assert_eq!(b.usage(Pool::Resident).live, shared_cost);
    assert_eq!(slot.installed().unwrap().tracker("b").unwrap(), it);
    assert_eq!(b.usage(Pool::Temporary).live, 0);
    slot.read_rom(distinct.as_slice(), None).unwrap();
    assert_eq!(b.usage(Pool::Resident).live, shared_cost + 9 + it.len());
    assert_eq!(slot.installed().unwrap().tracker("b").unwrap(), edited);
    assert_eq!(slot.installed().unwrap().tracker("a").unwrap(), it);
    slot.unload();
    assert_eq!(b.usage(Pool::Resident).live, 0);
    let peak = b.usage(Pool::Temporary).peak;
    let exact = Budgets::new(peak);
    let mut retry = CartridgeSlot::new(&exact);
    let one = exact.reserve(Pool::Temporary, 1).unwrap();
    assert!(
        retry
            .read_rom(distinct.as_slice(), None)
            .unwrap_err()
            .is_host_error()
    );
    drop(one);
    retry.read_rom(distinct.as_slice(), None).unwrap();
    retry.unload();
    assert_eq!(exact.usage(Pool::Temporary).live, 0);
    assert_eq!(exact.usage(Pool::Resident).live, 0);
    c.put("game.axrom", duplicate);
    assert_eq!(c.run("duplicate", "4", BOTH, 3)["reason"], "admission");
    c.put("game.axrom", distinct);
    assert_eq!(c.run("distinct", "4", BOTH, 0)["result"], score(1, 0));
}

#[test]
fn malformed_and_retry() {
    let c = Case::empty("bad-tracker");
    let dir = &c.root;
    fs::write(dir.join("main.luau"), ENTRY).unwrap();
    let manifest = |name: &str| {
        fs::write(
            dir.join("ax.toml"),
            format!("{CONFIG}[trackers]\ntheme='{name}'\n"),
        )
        .unwrap()
    };
    for name in [
        "../song.it",
        "audio/../song.it",
        "audio//song.it",
        "audio/aux/song.it",
        "dir\\song.it",
        "c:foo.it",
        "aux.it",
        "com1.it",
        "a.it:stream",
        "/song.it",
        "missing.it",
    ] {
        manifest(name);
        assert!(build(dir).err().unwrap().contains("theme"));
    }
    manifest("song.it");
    let path = dir.join("song.it");
    let original = fixtures()[3].1.clone();
    fs::write(&path, &original).unwrap();
    let good = build(dir).unwrap();
    let bytes = good.bytes();
    assert_eq!(replace_block(bytes, &original, |_| {}), bytes);
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    slot.read_rom(bytes, None).unwrap();
    let resident = good.report().resident_bytes();
    let peak = b.usage(Pool::Temporary).peak;
    let mut refuse = |bad: &[u8]| {
        assert!(slot.read_rom(bad, None).is_err());
        assert_eq!(
            slot.installed().unwrap().tracker("theme"),
            Some(original.as_slice())
        );
        assert_eq!(b.usage(Pool::Resident).live, resident);
        assert_eq!(b.usage(Pool::Temporary).live, 0);
    };
    for ((_, data), changes) in fixtures().into_iter().zip([
        [(950, 0), (43, 255), (49, 17), (1084, 32)],
        [(96, 2), (126, 0), (136, 33), (196, 2)],
        [(80, 1), (740, 255), (748, 33), (346, 2)],
        [(192, 1), (274, 0), (258, 33), (293, 2)],
    ]) {
        fs::write(&path, &data).unwrap();
        assert_eq!(
            build(dir).unwrap().bytes(),
            replace_block(bytes, &data, |_| {})
        );
        for (at, value) in changes {
            let mut bad = data.clone();
            bad[at] = value;
            fs::write(&path, &bad).unwrap();
            assert!(build(dir).err().unwrap().contains("song.it"));
            refuse(&replace_block(bytes, &bad, |_| {}));
        }
        refuse(&replace_block(bytes, &data[..data.len() - 1], |_| {}));
    }
    // All 255 pattern slots can exist even though order values 254 and 255
    // are reserved. The player counts the terminator toward its order limit.
    let mut s3m = fixtures()[1].1.clone();
    s3m[36] = 255;
    s3m[96..102].fill(0);
    s3m.splice(96..96, [0; 768]); // Move the body by 48 paragraphs.
    s3m[126 + 768] += 48;
    for n in [255u16, 256] {
        s3m[32..34].copy_from_slice(&n.to_le_bytes());
        let end = 96 + usize::from(n) - 1;
        s3m[end - 1..end + 5].copy_from_slice(&[0, 255, 7 + 48, 0, 12 + 48, 0]);
        fs::write(&path, &s3m).unwrap();
        let player = ax_tracker::Player::open(&s3m, "S3M", 256 << 20);
        if n == 255 {
            player.unwrap().0.seek(253).unwrap();
            build(dir).unwrap();
        } else {
            assert!(matches!(player, Err(ax_tracker::Error::Decode)));
            assert!(build(dir).err().unwrap().contains("255 orders"));
            refuse(&replace_block(bytes, &s3m, |_| {}));
        }
    }
    let mut xm = fixtures()[2].1.clone();
    xm.extend(b"XTPM\x01");
    fs::write(&path, &xm).unwrap();
    assert_eq!(
        build(dir).unwrap().bytes(),
        replace_block(bytes, &xm, |_| {})
    );
    xm.truncate(xm.len() - 2);
    refuse(&replace_block(bytes, &xm, |_| {}));
    let mut external = original.clone();
    external[248] = 0x80;
    fs::write(&path, &external).unwrap();
    assert!(build(dir).err().unwrap().contains("embedded"));
    refuse(&replace_block(bytes, &external, |_| {}));
    // The module loader tolerates a short compressed block as silence. Its
    // decoder rejects it, even when the declared byte count fits exactly.
    // Fail the first block, the partial block after 32K frames, then the
    // right channel after a valid 16-bit left channel. Zero deltas are valid.
    for (flags, frames, prefix) in [(8, 32u32, 0u16), (8, 32768 + 32, 36864), (14, 32, 68)] {
        let mut short = original[..358].to_vec();
        short[220] |= flags;
        short[250..254].copy_from_slice(&frames.to_le_bytes());
        if prefix != 0 {
            short.extend(prefix.to_le_bytes());
            short.resize(short.len() + usize::from(prefix), 0);
        }
        short.extend([1, 0, 1]);
        fs::write(&path, &short).unwrap();
        assert!(build(dir).err().unwrap().contains("compressed sample"));
        refuse(&replace_block(bytes, &short, |_| {}));
    }
    let mut short = original.clone();
    short[220] |= 14; // 16-bit stereo expands one frame past the resident pool.
    let frames = u32::try_from(LIMITS.resident_bytes / 4 + 1).unwrap();
    short[250..254].copy_from_slice(&frames.to_le_bytes());
    fs::write(&path, &short).unwrap();
    assert!(build(dir).err().unwrap().contains("resident"));
    refuse(&replace_block(bytes, &short, |_| {}));
    refuse(&replace_block(bytes, &original, |v| v[7] = 1));
    refuse(&replace_block(bytes, &original, |v| v[8..12].fill(255)));
    refuse(&replace_block(bytes, &original, |v| v[8] -= 1));
    refuse(&replace_block(bytes, &original, |v| v[16] ^= 1));
    refuse(&replace_block(bytes, &original, |v| v.push(0)));
    refuse(&bytes[..bytes.len() - 1]);
    let mut corrupt = bytes.to_vec();
    corrupt[bytes.len() - 5] ^= 1;
    refuse(&corrupt);
    let scratch = b.reserve(Pool::Temporary, (32 << 20) - peak + 1).unwrap();
    assert!(slot.read_rom(bytes, None).unwrap_err().is_host_error());
    assert_eq!(b.usage(Pool::Temporary).live, (32 << 20) - peak + 1);
    drop(scratch);
    let exact = b.reserve(Pool::Temporary, (32 << 20) - peak).unwrap();
    let pressure = b
        .reserve(Pool::Resident, b.remaining(Pool::Resident) - resident)
        .unwrap();
    let one = b.reserve(Pool::Resident, 1).unwrap();
    assert!(
        slot.read_rom(bytes, None)
            .unwrap_err()
            .to_string()
            .contains("resident")
    );
    drop(one);
    fs::write(&path, &original).unwrap();
    assert_eq!(build(dir).unwrap().bytes(), bytes);
    slot.read_rom(bytes, None).unwrap();
    drop((exact, pressure));

    // A spare pattern number at the end must not become a seek target.
    let mut padded = original;
    padded[44] |= 0x40;
    padded[193] = 1;
    fs::write(&path, padded).unwrap();
    let padded = build(dir).unwrap();
    slot.read_rom(padded.bytes(), None).unwrap();
    assert!(matches!(
        slot.installed().unwrap().audio().music().next(),
        Some(("theme", ax_core::cartridge::Track::Module { orders: 1, .. }))
    ));
    slot.unload();
    for pool in [Pool::Resident, Pool::Temporary, Pool::PlannedGraphics] {
        assert_eq!(b.usage(pool).live, 0);
    }
}

#[test]
fn aliases_and_catalog() {
    let c = Case::empty("tracker-alias");
    let dir = &c.root;
    let records = include_str!("../../examples/pickup/records.toml");
    let config = |rows: &str| {
        fs::write(
            dir.join("ax.toml"),
            format!("{records}\n[trackers]\n{rows}"),
        )
        .unwrap()
    };
    fs::write(dir.join("main.luau"), ENTRY).unwrap();
    fs::write(dir.join("mesh.json"), MESH).unwrap();
    let mut song = fixtures()[0].1.clone();
    fs::write(dir.join("a.mod"), &song).unwrap();
    fs::write(dir.join("b.mod"), &song).unwrap();
    config("a='a.mod'\nb='b.mod'\nc='a.mod'");
    let first = build(dir).unwrap();
    let report = first.report();
    assert_eq!(report.trackers.resident, 10 + 9 + song.len());
    assert_eq!(report.trackers.stored, 10 + 8 + 52 + 32);
    assert!(
        report
            .to_string()
            .contains("trackers original=4280 compiled=2140 stored=102 metadata=50 resident=2159")
    );
    assert_eq!(report.to_string().matches("alias=a").count(), 2);
    assert_eq!(
        report
            .to_string()
            .matches("source_bytes=2140 compiled_bytes=2140")
            .count(),
        3
    );
    config("c='a.mod'\nb='b.mod'\na='a.mod'");
    assert_eq!(build(dir).unwrap().bytes(), first.bytes());
    fs::create_dir_all(dir.join("audio/scores")).unwrap();
    let changed = dir.join("audio/scores/b.mod");
    fs::rename(dir.join("b.mod"), &changed).unwrap();
    config("c='a.mod'\nb='audio/scores/b.mod'\na='a.mod'");
    assert_eq!(build(dir).unwrap().bytes(), first.bytes());
    let limits = Limits {
        input_bytes: 8192,
        history_bytes: 8192,
    };
    let project = Project::open(dir, limits).unwrap();
    let (vm, _lease) = project.grant(Access::Edit).unwrap();
    vm.run(|lua| lua.load(r#"
        local assets = project.list().assets
        assert(assets.a == 'a.mod' and assets.b == 'audio/scores/b.mod' and assets.pickup == 'mesh.json')
        local d = project.read('ax.toml')
        local ok, err = project.edit('ax.toml', d.revision, (string.gsub(d.source, 'audio/scores/b.mod', 'a.mod')))
        assert(not ok and err.code == 'scope')
    "#).exec()).unwrap();
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    slot.read_rom(first.bytes(), None).unwrap();
    assert_eq!(b.usage(Pool::Resident).live, report.resident_bytes());
    let rom = slot.installed().unwrap();
    assert!(std::ptr::eq(
        rom.tracker("a").unwrap(),
        rom.tracker("b").unwrap()
    ));
    assert_eq!(rom.mesh().unwrap().id, "pickup");
    fs::write(&changed, vec![0; 8193]).unwrap();
    assert_eq!(project.reload().unwrap_err().code, "limit");
    *song.last_mut().unwrap() ^= 1;
    fs::write(&changed, &song).unwrap();
    let edited_hash = hash(&changed);
    let control_hash = hash(dir.join("a.mod"));
    println!("changed sample {edited_hash}, control {control_hash}");
    assert_ne!(edited_hash, control_hash);
    project.reload().unwrap();
    let second = build(dir).unwrap();
    assert_ne!(first.bytes(), second.bytes());
    slot.read_rom(second.bytes(), None).unwrap();
    let rom = slot.installed().unwrap();
    assert_eq!(rom.tracker("b").unwrap(), song);
    assert_eq!(
        format!("{:x}", Sha256::digest(rom.tracker("b").unwrap())),
        edited_hash
    );
    assert_eq!(
        format!("{:x}", Sha256::digest(rom.tracker("a").unwrap())),
        control_hash
    );
    assert_eq!(rom.tracker("a").unwrap(), fixtures()[0].1);
    assert_eq!(rom.tracker("c"), rom.tracker("a"));
    assert_eq!(rom.tracker("absent"), None);
    assert_eq!(
        b.usage(Pool::Resident).live,
        report.resident_bytes() + 9 + song.len()
    );
    config("pickup='a.mod'");
    assert!(build(dir).is_err());
}

#[test]
fn tracker_ceiling() {
    let c = Case::empty("tracker-limit");
    check_ceiling(&c.root, "", |_| {});
}

// The tracker directory carries an uncompressed ID. Vary only its length to
// hit three adjacent final sizes, even when the soundtrack compresses well.
pub(super) fn check_ceiling(dir: &Path, audio: &str, check: impl Fn(&ax_core::cartridge::Rom<'_>)) {
    fs::write(dir.join("main.luau"), ENTRY).unwrap();
    fs::write(dir.join("ax.toml"), format!("{CONFIG}{audio}")).unwrap();
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    let base = build(dir).unwrap();
    if !audio.is_empty() {
        assert!(base.report().packed_bytes() > MAX_PACKAGED_BYTES);
        assert!(base.bytes().len() < MAX_PACKAGED_BYTES);
        slot.read_rom(base.bytes(), None).unwrap();
        check(slot.installed().unwrap());
    }
    let overhead = base.bytes().len();
    drop(base);
    let mut song = fixtures()[3].1.clone();
    song.truncate(358);
    let mut seed = 12345u32;
    // Leave space for directory, Zstd block headers, and a short mode-neutral ID.
    let n = MAX_PACKAGED_BYTES - overhead - 820;
    song[250..254].copy_from_slice(&(n as u32).to_le_bytes());
    for _ in 0..n {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        song.push(seed as u8);
    }
    fs::write(dir.join("song.it"), &song).unwrap();
    let output = dir.join("game.axrom");
    let mut last = String::new();
    let export = |id: &str| {
        fs::write(
            dir.join("ax.toml"),
            format!("{CONFIG}{audio}\n[trackers]\n{id}='song.it'"),
        )
        .unwrap();
        build(dir).unwrap()
    };
    let len = MAX_PACKAGED_BYTES + 1 - export("t").bytes().len();
    assert!((2..=31).contains(&len), "boundary ID length {len}");
    for size in MAX_PACKAGED_BYTES - 1..=MAX_PACKAGED_BYTES + 1 {
        let id = "t".repeat(len + size - MAX_PACKAGED_BYTES);
        let candidate = export(&id);
        let report = candidate.report();
        println!("{report}");
        assert_eq!(candidate.bytes().len(), size);
        assert_eq!(report.final_bytes, size);
        if size <= MAX_PACKAGED_BYTES {
            candidate.publish(&output).unwrap();
            assert_eq!(output.metadata().unwrap().len(), size as u64);
            slot.read_rom(fs::File::open(&output).unwrap(), None)
                .unwrap();
            assert_eq!(slot.installed().unwrap().tracker(&id).unwrap(), song);
            check(slot.installed().unwrap());
            last = hash(&output);
        } else {
            assert!(
                report
                    .to_string()
                    .contains("over=1\nsong.it: trim unused module samples")
            );
            assert!(candidate.publish(&output).is_err());
            assert_eq!(hash(&output), last);
            assert!(slot.read_rom(candidate.bytes(), None).is_err());
            slot.read_rom(fs::File::open(&output).unwrap(), None)
                .unwrap();
            check(slot.installed().unwrap());
        }
    }
}
