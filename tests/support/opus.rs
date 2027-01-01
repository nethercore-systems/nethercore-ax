use super::trackers::{CONFIG, export, fixtures};
use super::*;
use ax_core::cartridge::{
    MAX_PACKAGED_BYTES,
    budget::{Budgets, CartridgeSlot, Pool},
    export::{
        build,
        document::{Access, Limits, Project},
    },
    opus::{Stream, Usage},
};
use ogg::{
    PacketReader,
    PacketWriteEndInfo::{EndPage, EndStream, NormalPacket},
    PacketWriter,
};
use std::io::Cursor;

const PAIR: &[u8] = include_bytes!("../fixtures/opus/pair.opus");
const TONE: &[u8] = include_bytes!("../fixtures/opus/tone.opus");
const EDIT: &[u8] = include_bytes!("../fixtures/opus/edit.opus");
const MUSIC: &str = "pair={source='pair.ogg',usage='music',loop=[12345,81234]}\n";
const VOICE: &str = "voice={source='tone.opus',usage='dialogue'}\n";

#[path = "compressed.rs"]
mod compressed;
#[path = "wav.rs"]
mod wav;

fn project(dir: &Path, rows: &str) {
    fs::write(dir.join("ax.toml"), format!("{CONFIG}[streams]\n{rows}")).unwrap();
    fs::write(dir.join("main.luau"), ENTRY).unwrap();
}

fn identity(s: &Stream, expected: &str, sizes: &[usize]) {
    let mut digest = Sha256::new();
    assert_eq!(s.packet_count(), sizes.len());
    for (i, &size) in sizes.iter().enumerate() {
        let p = s.packet(i).unwrap();
        assert_eq!(p.len(), size, "packet {i}");
        digest.update(p);
    }
    assert_eq!(format!("{:x}", digest.finalize()), expected);
    assert!(s.packet(sizes.len()).is_none());
    assert!(s.packet(usize::MAX).is_none());
    assert_eq!(s.seek(s.frames), None);
    let start = Instant::now();
    let mut max = (0, 0);
    for frame in 0..s.frames {
        let (first, skip) = s.seek(frame).unwrap();
        let target = frame + u32::from(s.pre_skip);
        assert_eq!(first * 960 + skip as usize, target as usize);
        assert!(first == 0 || skip >= 3840);
        assert!(skip < 4800);
        let last = target as usize / 960;
        max.0 = max.0.max(last + 1 - first);
        max.1 = max.1.max(s.packet(last).unwrap().len());
    }
    println!(
        "{} seeks {:?}, max packets={} largest read={}",
        s.frames,
        start.elapsed(),
        max.0,
        max.1
    );
    assert_eq!(max, (5, *sizes.iter().max().unwrap()));
}

#[test]
fn delta_indexes_preserve_packets_and_alias_loops() {
    let c = Case::empty("opus-delta");
    let dir = &c.root;
    project(
        dir,
        &format!("{VOICE}repeat={{source='tone.opus',usage='ambience',loop=[100,11111]}}\n{MUSIC}"),
    );
    let parts = packets(TONE);
    let audio = parts[2..]
        .iter()
        .map(Vec::as_slice)
        .cycle()
        .take(1201)
        .collect::<Vec<_>>();
    fs::write(
        dir.join("tone.opus"),
        wrap(&parts[0], &parts[1], &audio, audio.len() as u64 * 960),
    )
    .unwrap();
    fs::write(dir.join("pair.ogg"), PAIR).unwrap();
    let candidate = build(dir).unwrap();
    let good = candidate.bytes();
    let start = frame::script_end(good) + 4;
    assert_eq!(&good[start..start + 4], b"AXO1");
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    slot.read_rom(good, None).unwrap();
    let rom = slot.installed().unwrap();
    let exact = rom.stream("voice").unwrap();
    let alias = rom.stream("repeat").unwrap();
    assert_eq!(exact.loop_frames, None);
    assert_eq!(alias.loop_frames, Some(100..11111));
    for (i, &packet) in audio.iter().enumerate() {
        assert_eq!(exact.packet(i), Some(packet));
        assert!(std::ptr::eq(
            exact.packet(i).unwrap(),
            alias.packet(i).unwrap()
        ));
    }
    assert_eq!(exact.packet_count(), audio.len());
    let end = good.len() - 8 - 32;
    let mut raw = zstd::stream::decode_all(&good[start + 4..end]).unwrap();
    // First payload, just after the three named rows, its size and stream header.
    let first = 1 + 3 * 11 + "pairrepeatvoice".len() + 4 + 11;
    raw[first + 4..first + 8].fill(255);
    let mut payload = b"AXO1".to_vec();
    payload.extend(frame::encode(&raw, 1));
    let mut bad = good[..start - 4].to_vec();
    bad.extend((payload.len() as u32 + 32).to_le_bytes());
    bad.extend(&payload);
    bad.extend(Sha256::digest(&payload));
    bad.extend(&good[end + 32..]);
    let err = slot.read_rom(bad.as_slice(), None).unwrap_err();
    assert!(err.to_string().contains("Opus"), "{err}");
    assert_eq!(
        slot.installed()
            .unwrap()
            .stream("voice")
            .unwrap()
            .packet(1200),
        Some(audio[1200])
    );
    assert_eq!(
        b.usage(Pool::Resident).live,
        candidate.report().resident_bytes()
    );
    assert_eq!(b.usage(Pool::Temporary).live, 0);
    slot.read_rom(good, None).unwrap();
}

#[test]
fn moved_recordings() {
    let case = Case::with_project("opus", CONFIG, ENTRY);
    assert_eq!(case.run("plain", "4", BOTH, 0)["result"], score(1, 0));
    let dir = case.root.join("source");
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    for (file, raw, rom, packets, lengths) in [
        (
            TONE,
            "3b9c61e598fadb4900a3db073957ddbd3dbc39191b5203b28522705dbe87c606",
            "09c64e68a050d9cc4c3c2bd783a253a256a5517319b0817ed6281b23de85c189",
            "9e4f8aad287b6e214567aaacd6c5c6e71a5610c4e8142e17387a4eefba664f8b",
            [
                307, 168, 175, 175, 176, 177, 174, 175, 175, 176, 178, 177, 317,
            ],
        ),
        (
            EDIT,
            "5f4e1ef2d485d4efa3c21b79a2105ad4b698f28352edeaeb9bf52693c2ee299b",
            "03db1c2dcf117d03e6d9dd38603e2ec4613231e1acf7795f9aae65c6ea467a4a",
            "4d3603fe74508a7abe35c831943c771499b40a3ebec37c6e4fe2d416ba447e58",
            [
                317, 181, 186, 184, 182, 186, 182, 186, 186, 185, 186, 187, 284,
            ],
        ),
    ] {
        fs::create_dir(&dir).unwrap();
        project(&dir, &format!("{MUSIC}{VOICE}"));
        fs::write(dir.join("tone.opus"), file).unwrap();
        fs::write(dir.join("pair.ogg"), PAIR).unwrap();
        assert_eq!(hash(dir.join("tone.opus")), raw);
        assert_eq!(
            hash(dir.join("pair.ogg")),
            "23fe6c6374275946a649d8e4dc5c44c0b6d6d5344a1c1de974cc83eb02cb1d1c"
        );
        let path = dir.join("game.axrom");
        let report = export(&dir, true);
        assert_eq!(hash(&path), rom);
        project(&dir, &format!("{VOICE}{MUSIC}"));
        assert_eq!(export(&dir, true), report);
        assert_eq!(hash(&path), rom);
        let out = case.cwd.join("game.axrom");
        fs::rename(path, &out).unwrap();
        fs::remove_dir_all(&dir).unwrap();
        let bytes = fs::read(out).unwrap();
        let start = Instant::now();
        for _ in 0..32 {
            slot.read_rom(bytes.as_slice(), None).unwrap();
            slot.unload();
        }
        println!(
            "{rom} admission+unload {:?} temporary={} {report}",
            start.elapsed() / 32,
            b.usage(Pool::Temporary).peak
        );
        slot.read_rom(bytes.as_slice(), None).unwrap();
        let cart = slot.installed().unwrap();
        let s = cart.stream("pair").unwrap();
        assert_eq!(
            (s.channels, s.pre_skip, s.frames, s.usage),
            (2, 120, 96624, Usage::Music)
        );
        assert_eq!(s.loop_frames, Some(12345..81234));
        let mut sizes = vec![479, 358, 341, 364, 352, 352, 356, 341, 364, 363];
        sizes.extend([362, 358, 351, 364, 363].repeat(18));
        sizes.push(477);
        identity(
            &s,
            "7a062bd0cfbb8fb9de043bc49963779c21a39ffb664c96e619e20153acb48840",
            &sizes,
        );
        let voice = cart.stream("voice").unwrap();
        assert_eq!(
            (voice.channels, voice.pre_skip, voice.frames, voice.usage),
            (1, 312, 12000, Usage::Dialogue)
        );
        assert_eq!(voice.loop_frames, None);
        identity(&voice, packets, &lengths);
        assert_eq!(
            b.usage(Pool::Resident).live,
            33 + ENTRY.len()
                + zstd::stream::decode_all(&bytes[frame::script_end(&bytes) + 4..bytes.len() - 40])
                    .unwrap()
                    .len()
        );
        assert!(report.contains(&format!("final={} ", bytes.len())));
        let run = case.run(&rom[..8], "4", BOTH, 0);
        assert_eq!(run["identity"]["format"]["envelope"], 6);
        assert_eq!(run["result"], score(1, 0));
        slot.unload();
    }
}

// Rewrap actual frames with the upstream writer, not the AX source reader.
fn wrap(head: &[u8], tags: &[u8], packets: &[&[u8]], end: u64) -> Vec<u8> {
    let mut w = PacketWriter::new(Vec::new());
    w.write_packet(head, 7, EndPage, 0).unwrap();
    w.write_packet(tags, 7, EndPage, 0).unwrap();
    for (i, &p) in packets.iter().enumerate() {
        let n = i + 1;
        let (flag, pos) = if n == packets.len() {
            (EndStream, end)
        } else if n % 50 == 0 {
            (EndPage, n as u64 * 960)
        } else {
            (NormalPacket, n as u64 * 960)
        };
        w.write_packet(p, 7, flag, pos).unwrap();
    }
    w.into_inner()
}

fn packets(source: &[u8]) -> Vec<Vec<u8>> {
    let mut r = PacketReader::new(Cursor::new(source));
    let mut all = Vec::new();
    while let Some(p) = r.read_packet().unwrap() {
        all.push(p.data);
    }
    all
}

#[test]
#[ignore = "independent reference: requires FFmpeg with libopus"]
fn reference_decode() {
    let c = Case::empty("opus-reference");
    let dir = &c.root;
    let path = dir.join("pair.ogg");
    let decode = |bytes: &[u8]| decode_pcm(&path, bytes);
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    for source in [PAIR, TONE, EDIT] {
        let pcm = decode(source);
        project(dir, &format!("{MUSIC}{VOICE}"));
        fs::write(&path, PAIR).unwrap();
        fs::write(
            dir.join("tone.opus"),
            if source == PAIR { TONE } else { source },
        )
        .unwrap();
        let cart = build(dir).unwrap();
        slot.read_rom(cart.bytes(), None).unwrap();
        let id = if source == PAIR { "pair" } else { "voice" };
        let s = slot.installed().unwrap().stream(id).unwrap();
        let channels = usize::from(s.channels);
        assert_eq!(pcm.len(), channels * s.frames as usize);
        let mut parts = packets(source);
        let audio: Vec<_> = (0..s.packet_count())
            .map(|i| s.packet(i).unwrap())
            .collect();
        let end = u64::from(s.frames) + u64::from(s.pre_skip);
        assert_eq!(decode(&wrap(&parts[0], &parts[1], &audio, end)), pcm);
        // The original left and right tones have different crossing counts.
        let mut landmarks = vec![0, s.frames / 2, s.frames - 480];
        if let Some(range) = &s.loop_frames {
            landmarks.extend([range.start, range.end - 480]);
            for (channel, expected) in [(0, 440), (1, 1320)] {
                let crossings = pcm[channel..]
                    .iter()
                    .step_by(2)
                    .skip(4800)
                    .take(48000)
                    .collect::<Vec<_>>()
                    .windows(2)
                    .filter(|w| *w[0] < 0 && *w[1] >= 0)
                    .count();
                assert!(crossings.abs_diff(expected) <= 1, "{crossings}");
            }
        }
        // Reset without container pre-skip: discard exactly what AX requested.
        parts[0][10..12].fill(0);
        for frame in landmarks {
            let (first, skip) = s.seek(frame).unwrap();
            let n = (skip as usize + 480).div_ceil(960);
            let window = decode(&wrap(
                &parts[0],
                &parts[1],
                &audio[first..first + n],
                n as u64 * 960,
            ));
            let actual = &window[skip as usize * channels..][..480 * channels];
            let expected = &pcm[frame as usize * channels..][..480 * channels];
            let error = actual
                .iter()
                .zip(expected)
                .map(|(&a, &b)| f64::from(a.abs_diff(b)).powi(2))
                .sum::<f64>();
            let signal = expected.iter().map(|&v| f64::from(v).powi(2)).sum::<f64>();
            println!(
                "{id} frame={frame} first={first} discard={skip} relative RMS={:.5}",
                (error / signal).sqrt()
            );
            assert!(signal > 0.0 && error < 0.01 * signal);
        }
    }
}

fn decode_pcm(path: &Path, bytes: &[u8]) -> Vec<i16> {
    fs::write(path, bytes).unwrap();
    let out = Command::new("ffmpeg")
        .args(["-v", "error", "-xerror", "-c:a", "libopus", "-i"])
        .arg(path)
        .args(["-f", "s16le", "-"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{:?}", out.stderr);
    out.stdout
        .chunks_exact(2)
        .map(|b| i16::from_le_bytes([b[0], b[1]]))
        .collect::<Vec<_>>()
}

#[test]
fn refusals_and_replacement() {
    let c = Case::empty("opus-bad");
    let dir = &c.root;
    project(dir, VOICE);
    let path = dir.join("tone.opus");
    assert!(export(dir, false).contains("tone.opus"));
    fs::write(&path, TONE).unwrap();
    export(dir, true);
    let output = dir.join("game.axrom");
    let good = fs::read(&output).unwrap();
    let parts = packets(TONE);
    let mut bad = TONE.to_vec();
    *bad.last_mut().unwrap() ^= 1;
    let mut head = parts[0].clone();
    let mut vendor = parts[1].clone();
    vendor[12] = 255;
    head[10..12].copy_from_slice(&960u16.to_le_bytes());
    let mut serial = TONE.to_vec();
    serial[47 + 14] ^= 1;
    let mut sequence = TONE.to_vec();
    sequence[47 + 18] ^= 1;
    let mut duration = PacketWriter::new(Vec::new());
    duration.write_packet(&parts[0][..], 7, EndPage, 0).unwrap();
    duration.write_packet(&parts[1][..], 7, EndPage, 0).unwrap();
    duration
        .write_packet(&parts[2][..], 7, EndPage, 959)
        .unwrap();
    duration
        .write_packet(&parts[3][..], 7, EndStream, 1920)
        .unwrap();
    for (source, why) in [
        (serial, "serial"),
        (sequence, "sequence"),
        (duration.into_inner(), "duration"),
        (wrap(b"\x01vorbis", &parts[1], &[&parts[2]], 960), "Vorbis"),
        (TONE[..TONE.len() - 1].to_vec(), "truncated"),
        (bad, "checksum"),
        (wrap(&parts[0], &vendor, &[&parts[2]], 960), "vendor UTF-8"),
        ([TONE, TONE].concat(), "chained"),
        (wrap(&head, &parts[1], &[&parts[2]], 960), "pre-skip"),
        (wrap(&parts[0], &parts[1], &[&parts[2]], 961), "trim"),
        (wrap(&parts[0], &parts[1], &[&parts[2]], 312), "trim"),
        (wrap(&parts[0], &parts[1], &[&[0xfb, 1]], 960), "20 ms"),
        (wrap(&parts[0], &parts[1], &[&[0xfc, 1]], 960), "channels"),
        (wrap(&parts[0], b"OpusTags", &[&parts[2]], 960), "truncated"),
    ] {
        fs::write(&path, source).unwrap();
        let message = export(dir, false);
        assert!(
            message.contains("tone.opus") && message.contains(why),
            "{message}"
        );
        assert_eq!(fs::read(&output).unwrap(), good);
    }
    fs::write(&path, TONE).unwrap();
    for row in [
        "source='../tone.opus',usage='music'",
        "source='con.opus',usage='music'",
        "source='tone.opus',usage='effect'",
        "source='tone.opus',usage='music',bitrate=64",
        "source='tone.opus',usage='music',loop=[0,12001]",
        "source='tone.opus',usage='music',loop=[5,5]",
    ] {
        project(dir, &format!("voice={{{row}}}"));
        assert!(build(dir).err().unwrap().contains("voice"));
    }
    project(dir, VOICE);
    let candidate = build(dir).unwrap();
    assert_eq!(candidate.bytes(), good);
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    slot.read_rom(good.as_slice(), None).unwrap();
    let peak = b.usage(Pool::Temporary).peak;
    let live = candidate.report().resident_bytes();
    // One directory row (17 bytes including count), body length, header, index.
    let start = frame::script_end(&good) + 4;
    let end = good.len() - 8 - 32;
    let mut damaged = good.clone();
    damaged[end - 1] ^= 1;
    assert!(
        slot.read_rom(damaged.as_slice(), None)
            .unwrap_err()
            .to_string()
            .contains("checksum")
    );
    assert!(slot.read_rom(&good[..end], None).is_err());
    for at in [0, 1, 7, 8, 16, 20, 21, 23, 27, 31, 35, 87] {
        let mut raw = zstd::stream::decode_all(&good[start..end]).unwrap();
        raw[at] = 255;
        let encoded = frame::encode(&raw, 1);
        let mut bad = good[..start - 4].to_vec();
        bad.extend(((encoded.len() + 32) as u32).to_le_bytes());
        bad.extend(&encoded);
        bad.extend(Sha256::digest(&encoded));
        bad.extend(&good[end + 32..]);
        assert!(slot.read_rom(bad.as_slice(), None).is_err(), "{at}");
        assert_eq!(
            slot.installed().unwrap().stream("voice").unwrap().frames,
            12000
        );
        assert_eq!(b.usage(Pool::Temporary).live, 0);
        assert_eq!(b.usage(Pool::Resident).live, live);
    }
    let exact = b.reserve(Pool::Temporary, (32 << 20) - peak).unwrap();
    let one = b.reserve(Pool::Temporary, 1).unwrap();
    assert!(
        slot.read_rom(good.as_slice(), None)
            .unwrap_err()
            .is_host_error()
    );
    drop(one);
    let pressure = b
        .reserve(Pool::Resident, b.remaining(Pool::Resident) - live)
        .unwrap();
    let one = b.reserve(Pool::Resident, 1).unwrap();
    assert!(
        slot.read_rom(good.as_slice(), None)
            .unwrap_err()
            .to_string()
            .contains("resident")
    );
    drop(one);
    slot.read_rom(good.as_slice(), None).unwrap();
    drop((pressure, exact));
    slot.unload();
    for pool in [Pool::Temporary, Pool::Resident, Pool::PlannedGraphics] {
        assert_eq!(b.usage(pool).live, 0);
    }
}

#[test]
fn mixed_catalog() {
    let c = Case::with_project("opus-mixed", CONFIG, ENTRY);
    let dir = &c.root.join("project");
    fs::create_dir(dir).unwrap();
    let records = include_str!("../../examples/pickup/records.toml");
    fs::write(dir.join("mesh.json"), MESH).unwrap();
    fs::write(dir.join("main.luau"), ENTRY).unwrap();
    let song = &fixtures()[0].1;
    fs::write(dir.join("song.mod"), song).unwrap();
    fs::write(dir.join("tone.opus"), TONE).unwrap();
    fs::write(dir.join("copy.ogg"), TONE).unwrap();
    let base = format!("{records}\n[trackers]\nsong='song.mod'\n[streams]\n{VOICE}");
    let rows = "a={source='tone.opus',usage='ambience',loop=[0,12000]}\nb={source='copy.ogg',usage='music'}";
    let config = dir.join("ax.toml");
    fs::write(&config, format!("{base}{rows}")).unwrap();
    let limits = Limits {
        input_bytes: 4096,
        history_bytes: 8192,
    };
    let p = Project::open(dir, limits).unwrap();
    let (vm, _lease) = p.grant(Access::Edit).unwrap();
    vm.run(|lua| lua.load(r#"
        local t = project.list().assets
        assert(t.a == 'tone.opus' and t.voice == t.a and t.b == 'copy.ogg' and t.song == 'song.mod')
        local d = project.read('ax.toml')
        local ok, e = project.edit('ax.toml', d.revision, (string.gsub(d.source,'ambience','music')))
        assert(not ok and e.code == 'scope')
    "#).exec()).unwrap();
    let cart = build(dir).unwrap();
    let report = cart.report();
    cart.publish(&c.cwd.join("game.axrom")).unwrap();
    assert!(
        report
            .to_string()
            .contains("streams original=5458 packets=2550 index=56 loops=24")
    );
    assert_eq!(report.to_string().matches("alias=a").count(), 2);
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    slot.read_rom(cart.bytes(), None).unwrap();
    assert_eq!(b.usage(Pool::Resident).live, report.resident_bytes());
    let rom = slot.installed().unwrap();
    assert_eq!(rom.mesh().unwrap().id, "pickup");
    assert_eq!(rom.tracker("song").unwrap(), song);
    let a = rom.stream("a").unwrap();
    assert_eq!(a.loop_frames, Some(0..12000));
    for id in ["b", "voice"] {
        let alias = rom.stream(id).unwrap();
        assert_eq!(alias.loop_frames, None);
        assert!(std::ptr::eq(a.packet(0).unwrap(), alias.packet(0).unwrap()));
    }
    fs::write(dir.join("tone.opus"), PAIR).unwrap();
    assert_eq!(p.reload().unwrap_err().code, "limit");
    fs::write(dir.join("tone.opus"), TONE).unwrap();
    p.reload().unwrap();
    for (id, other) in [("pickup", "mesh = \"pickup\""), ("song", "[trackers].song")] {
        fs::write(
            &config,
            format!("{base}{id}={{source='tone.opus',usage='music'}}"),
        )
        .unwrap();
        assert!(build(dir).is_err());
        let diagnostic = export(dir, false);
        let here = base.lines().count() + 1;
        let there = if id == "song" { here - 3 } else { 3 };
        assert!(
            diagnostic.contains(&format!(
                "ax.toml:{here}: [streams].{id} conflicts with {other} at ax.toml:{there}."
            )),
            "{diagnostic}"
        );
    }
    fs::remove_dir_all(dir).unwrap();
    let view = c.inspect();
    assert_eq!(view["packaged"], report.final_bytes);
    assert_eq!(view["resident"], report.resident_bytes());
    assert_eq!(view["entry"]["stored"], report.compressed_bytes);
    assert_eq!(view["scene"]["stored"], report.scene_stored);
    assert_eq!(view["scene"]["decoded"], report.scene_bytes);
    assert_eq!(view["scene"]["records"]["west"]["mesh"], "pickup");
    assert_eq!(view["trackers"]["stored"], report.trackers.stored);
    assert_eq!(
        view["trackers"]["assets"]["song"],
        json!({"format":"MOD","stored":52,"decoded":2140})
    );
    assert_eq!(view["streams"]["stored"], report.streams.stored);
    assert_eq!(view["streams"]["resident"], report.streams.resident);
    assert_eq!(
        view["streams"]["assets"]["a"]["packed"],
        12 + 15 + 2550 + 56
    );
    assert_eq!(
        view["streams"]["assets"]["voice"],
        json!({"alias":"a","packed":16,"usage":"dialogue","loop":null,
            "channels":1,"sample_rate":48000,"frames":12000})
    );
    assert_eq!(view["streams"]["assets"]["a"]["usage"], "ambience");
    assert_eq!(view["streams"]["assets"]["a"]["loop"], json!([0, 12000]));
    assert_eq!(c.run("mixed", "4", BOTH, 0)["result"], score(1, 0));
}

#[test]
fn catalog_work() {
    let c = Case::empty("opus-work");
    let mut rows = String::new();
    for i in 0..255 {
        rows.push_str(&format!("s{i}={{source='a.opus',usage='music'}}\n"));
    }
    fs::write(c.root.join("a.opus"), TONE).unwrap();
    fs::write(c.root.join("b.opus"), TONE).unwrap();
    // The same declared path can switch readers without a manifest change.
    project(&c.root, &rows);
    let path = c.root.join("a.opus");
    fs::write(&path, include_bytes!("../fixtures/media-kit/pickup.wav")).unwrap();
    let p = Project::open(
        &c.root,
        Limits {
            input_bytes: 4900 * 1024,
            history_bytes: 32768,
        },
    )
    .unwrap();
    let (vm, _lease) = p.grant(Access::Read).unwrap();
    let list = || vm.run(|lua| lua.load("assert(project.list().assets.s254)").exec());
    list().unwrap();
    fs::write(&path, TONE).unwrap();
    list().unwrap();
    let rejected = || {
        vm.run(|lua| {
            lua.load("local t,e=project.list() assert(not t and e.detail:find('a.opus',1,true))")
                .exec()
        })
        .unwrap();
    };
    fs::write(&path, vec![0; TONE.len()]).unwrap();
    rejected();
    fs::write(&path, TONE).unwrap();
    list().unwrap();

    // A recording editor can keep writing to one open file. Preserve the
    // reader signature and size, corrupt a packet, then restore it in place.
    {
        use std::io::{Seek, Write};
        let mut editor = fs::OpenOptions::new().write(true).open(&path).unwrap();
        let mut bad = TONE.to_vec();
        bad[TONE.len() / 2] ^= 1;
        for _ in 0..2 {
            editor.rewind().unwrap();
            editor.write_all(&bad).unwrap();
            rejected();
            editor.rewind().unwrap();
            editor.write_all(TONE).unwrap();
            list().unwrap();
        }
    }

    for (text, limit) in [
        (rows.clone(), 4000),
        (rows.replacen("a.opus", "b.opus", 1), 4000),
        (rows, 4900),
    ] {
        project(&c.root, &text);
        let limits = Limits {
            input_bytes: limit * 1024,
            history_bytes: 32768,
        };
        let p = Project::open(&c.root, limits).unwrap();
        let (vm, _lease) = p.grant(Access::Read).unwrap();
        let result = vm.run(|lua| {
            lua.load("assert(project.list().assets.s254 == 'a.opus')")
                .exec()
        });
        result.unwrap();
        // Ten small lists fit. With only 2,500 units left, the 2,550
        // declared stream visits alone exhaust the same callback budget.
        let repeat = |edges| {
            vm.run(|lua| {
                lua.load(format!(
                    "for i=1,{edges} do end; for i=1,10 do assert(project.list()) end"
                ))
                .exec()
            })
        };
        repeat(0).unwrap();
        let err = repeat(7500).unwrap_err();
        assert_eq!(err.downcast_ref(), Some(&ax_core::host::Stop::Work));
    }
}

#[test]
fn ceiling() {
    let c = Case::empty("opus-cap");
    let dir = &c.root;
    let p = packets(TONE);
    // A long recording built from actual Opus packets used to fill the
    // download by itself. Its packed index and packets now exceed 16 MiB.
    let count = MAX_PACKAGED_BYTES / 179 + 1;
    let audio = vec![p[4].as_slice(); count];
    fs::write(
        dir.join("tone.opus"),
        wrap(&p[0], &p[1], &audio, count as u64 * 960),
    )
    .unwrap();
    fs::write(dir.join("theme.wav"), wav::wave(44100, 2, 440)).unwrap();
    let sample = format!("{}[samples]\nfx='theme.wav'\n", wav::THEME);
    for extra in ["", wav::THEME, &sample] {
        let rows = format!("[streams]\n{VOICE}{extra}");
        super::trackers::check_ceiling(dir, &rows, |cart| {
            assert_eq!(cart.stream("voice").unwrap().packet_count(), count);
            if !extra.is_empty() {
                assert_eq!(cart.stream("theme").unwrap().frames, 48019);
            }
            if extra.contains("[samples]") {
                assert_eq!(cart.sample("fx").unwrap().frames, 44117);
            }
        });
    }

    // A high-bitrate recording can still dominate the download. Use real
    // stereo packets and a noise loop longer than the compression window.
    use ::opus::{Application, Bitrate, Channels, Encoder};
    let mut encoder = Encoder::new(48000, Channels::Stereo, Application::Audio).unwrap();
    encoder.set_bitrate(Bitrate::Bits(480_000)).unwrap();
    encoder.set_complexity(0).unwrap();
    let mut seed = 12345u32;
    let mut noise = Vec::new();
    for _ in 0..2048 {
        let pcm: [i16; 1920] = std::array::from_fn(|_| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 16) as i16
        });
        noise.push(encoder.encode_vec(&pcm, 1276).unwrap());
    }
    let music = packets(PAIR);
    let audio = noise
        .iter()
        .map(Vec::as_slice)
        .cycle()
        .take(18_432)
        .collect::<Vec<_>>();
    fs::write(
        dir.join("tone.opus"),
        wrap(&music[0], &music[1], &audio, audio.len() as u64 * 960),
    )
    .unwrap();
    project(dir, VOICE);
    let cart = build(dir).unwrap();
    assert!(cart.bytes().len() > MAX_PACKAGED_BYTES);
    let over = cart.bytes().len() - MAX_PACKAGED_BYTES;
    assert!(
        cart.report()
            .to_string()
            .contains(&format!("over={over}\ntone.opus: shorten"))
    );
    let dest = dir.join("game.axrom");
    let last = hash(&dest);
    assert!(cart.publish(&dest).is_err());
    assert_eq!(hash(&dest), last);
}
