use super::*;

const FLAC: &[u8] = include_bytes!("../fixtures/opus/left.flac");
const MP3: &[u8] = include_bytes!("../fixtures/opus/left.mp3");
const VORBIS: &[u8] = include_bytes!("../fixtures/opus/left.ogg");
const CHANGE: &[u8] = include_bytes!("../fixtures/opus/change.mp3");
const ROWS: &str = "flac={source='one.flac',usage='music',loop=[12345,51234]}\n\
    mp3={source='two.mp3',usage='dialogue',loop=[12345,51234]}\n\
    ogg={source='three.ogg',usage='ambience',loop=[12345,51234]}\n\
    repeat={source='three.ogg',usage='dialogue',bitrate=64}\n";

fn pack(dir: &Path, mp3: &[u8]) {
    project(dir, ROWS);
    fs::write(dir.join("one.flac"), FLAC).unwrap();
    fs::write(dir.join("two.mp3"), mp3).unwrap();
    fs::write(dir.join("three.ogg"), VORBIS).unwrap();
}

#[test]
fn content_not_suffix() {
    let c = Case::empty("compressed-content");
    project(&c.root, VOICE);
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    for (data, channels, frames) in [
        (FLAC, 2, 60000),
        (MP3, 2, 60000),
        (VORBIS, 2, 60000),
        (CHANGE, 2, 60000),
        (include_bytes!("../fixtures/opus/mono.flac"), 1, 12000),
        (include_bytes!("../fixtures/opus/mono.mp3"), 1, 12000),
        (include_bytes!("../fixtures/opus/vorbis.ogg"), 1, 4800),
        (include_bytes!("../fixtures/opus/silence.flac"), 2, 48000),
    ] {
        fs::write(c.root.join("tone.opus"), data).unwrap();
        let cart = build(&c.root).unwrap();
        slot.read_rom(cart.bytes(), None).unwrap();
        let s = slot.installed().unwrap().stream("voice").unwrap();
        assert_eq!((s.channels, s.frames, s.pre_skip), (channels, frames, 120));
    }
}

fn rewrap_vorbis(p: &[Vec<u8>], end: u64) -> Vec<u8> {
    let mut w = PacketWriter::new(Vec::new());
    w.write_packet(&p[0][..], 1, EndPage, 0).unwrap();
    w.write_packet(&p[1][..], 1, NormalPacket, 0).unwrap();
    w.write_packet(&p[2][..], 1, EndPage, 0).unwrap();
    for packet in &p[3..p.len() - 1] {
        w.write_packet(&packet[..], 1, NormalPacket, 0).unwrap();
    }
    w.write_packet(&p.last().unwrap()[..], 1, EndStream, end)
        .unwrap();
    w.into_inner()
}

#[test]
fn vorbis_48khz() {
    let c = Case::with_project("vorbis-48", CONFIG, ENTRY);
    let dir = c.root.join("source");
    fs::create_dir(&dir).unwrap();
    project(
        &dir,
        "track={source='music.ogg',usage='music',loop=[1111,90000]}",
    );
    let path = dir.join("music.ogg");
    let dest = dir.join("game.axrom");
    let limits = Limits {
        input_bytes: 65536,
        history_bytes: 32768,
    };
    let mono = include_bytes!("../fixtures/opus/mono48.ogg").as_slice();
    let stereo = include_bytes!("../fixtures/opus/stereo48.ogg").as_slice();
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    for (source, channels) in [(mono, 1), (stereo, 2)] {
        fs::write(&path, source).unwrap();
        Project::open(&dir, limits).unwrap();
        export(&dir, true);
        slot.read_rom(fs::File::open(&dest).unwrap(), None).unwrap();
        let s = slot.installed().unwrap().stream("track").unwrap();
        assert_eq!((s.channels, s.frames, s.pre_skip), (channels, 96000, 120));
        assert_eq!(s.loop_frames, Some(1111..90000));
    }
    let good = hash(&dest);
    // Valid Ogg checksums, but the setup belongs to a different rate or layout.
    for other in [VORBIS, mono] {
        let mut p = packets(stereo);
        p[2] = packets(other).remove(2);
        fs::write(&path, rewrap_vorbis(&p, 96000)).unwrap();
        assert!(
            Project::open(&dir, limits)
                .err()
                .unwrap()
                .detail
                .contains("setup")
        );
        assert!(export(&dir, false).contains("setup"));
        assert_eq!(hash(&dest), good);
    }
    fs::write(path, stereo).unwrap();
    Project::open(&dir, limits).unwrap();
    export(&dir, true);
    assert_eq!(hash(&dest), good);
    fs::rename(dest, c.cwd.join("game.axrom")).unwrap();
    fs::remove_dir_all(dir).unwrap();
    assert_eq!(c.run("vorbis", "4", BOTH, 0)["result"], score(1, 0));
}

#[test]
fn moved_pack() {
    let c = Case::with_project("compressed-move", CONFIG, ENTRY);
    let dir = c.root.join("source");
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    let mut previous: Option<[String; 3]> = None;
    for data in [MP3, CHANGE] {
        fs::create_dir(&dir).unwrap();
        pack(&dir, data);
        let path = dir.join("game.axrom");
        let start = Instant::now();
        let report = export(&dir, true);
        let elapsed = start.elapsed();
        let rom = hash(&path);
        println!("ROM={rom} CLI={elapsed:?}\n{report}");
        assert!(report.contains("alias=ogg"));
        assert!(report.contains("source_decode_pcm16_bound=679764"));
        let bytes = fs::read(&path).unwrap();
        let stored = bytes.len() - frame::script_end(&bytes) - 12;
        assert!(report.contains(&format!("streams original=79596 packets=30909 index=768 loops=32 metadata=106 stored={stored} resident=31783")));
        assert_eq!(export(&dir, true), report);
        assert_eq!(hash(&path), rom);
        let moved = c.cwd.join("game.axrom");
        fs::rename(path, &moved).unwrap();
        fs::remove_dir_all(&dir).unwrap();
        slot.read_rom(fs::File::open(moved).unwrap(), None).unwrap();
        let cart = slot.installed().unwrap();
        let hashes = ["flac", "mp3", "ogg"].map(|id| {
            let s = cart.stream(id).unwrap();
            assert_eq!((s.frames, s.packet_count(), s.pre_skip), (60000, 63, 120));
            assert_eq!(s.loop_frames, Some(12345..51234));
            assert_eq!(s.seek(60000), None);
            assert_eq!(s.channels, 2);
            let mut decoder = ::opus::Decoder::new(48000, ::opus::Channels::Stereo).unwrap();
            let mut output = vec![0; s.packet_count() * 1920];
            for (n, dst) in output.chunks_exact_mut(1920).enumerate() {
                assert_eq!(
                    decoder.decode(s.packet(n).unwrap(), dst, false).unwrap(),
                    960
                );
            }
            let edit = id == "mp3" && data == CHANGE;
            let tone = |i: usize, lane, changed| {
                let hz = if changed { 887. } else { 443. };
                let (freq, gain) = if lane == 0 { (hz, 0.35) } else { (1331., 0.3) };
                32768. * gain * (std::f64::consts::TAU * freq * i as f64 / 48000.).sin()
            };
            let pcm = &output[240..120240];
            landmarks(pcm, |i, lane| tone(i, lane, edit));
            assert!(rms(pcm, 12345, 0, |i| tone(i, 0, !edit)) > 1.0);
            wav::digest(&s)
        });
        println!("payloads={hashes:?}");
        assert_eq!(wav::digest(&cart.stream("repeat").unwrap()), hashes[2]);
        if let Some([flac, mp3, ogg]) = previous {
            assert_eq!(hashes[0], flac);
            assert_ne!(hashes[1], mp3);
            assert_eq!(hashes[2], ogg);
        }
        previous = Some(hashes);
        assert_eq!(c.run(&rom[..8], "4", BOTH, 0)["result"], score(1, 0));
    }
}

fn rms(pcm: &[i16], start: usize, lane: usize, reference: impl Fn(usize) -> f64) -> f64 {
    let mut diff = 0.;
    let mut power = 0.;
    for i in start..start + 960 {
        let expected = reference(i);
        diff += (f64::from(pcm[2 * i + lane]) - expected).powi(2);
        power += expected.powi(2);
    }
    (diff / power).sqrt()
}

fn landmarks(pcm: &[i16], reference: impl Fn(usize, usize) -> f64) {
    assert_eq!(pcm.len(), 120000);
    for start in [0, 12345, 30000, 51234 - 960, 60000 - 960] {
        for lane in 0..2 {
            let error = rms(pcm, start, lane, |i| reference(i, lane));
            println!("frame={start} lane={lane} relative RMS={error:.5}");
            assert!(error < 0.15, "frame={start} lane={lane} RMS={error}");
            assert!(rms(pcm, start, lane, |i| reference(i, 1 - lane)) > 1.0);
        }
    }
}

#[test]
#[ignore = "independent source and packet decoding with FFmpeg"]
fn independent_decode() {
    let c = Case::empty("compressed-reference");
    let dir = &c.root;
    pack(dir, MP3);
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    let cart = build(dir).unwrap();
    slot.read_rom(cart.bytes(), None).unwrap();
    let mut headers = packets(TONE);
    headers[0][9] = 2;
    headers[0][10..12].copy_from_slice(&120u16.to_le_bytes());
    for (id, file) in [
        ("flac", "one.flac"),
        ("mp3", "two.mp3"),
        ("ogg", "three.ogg"),
    ] {
        let source = Command::new("ffmpeg")
            .args(["-v", "error", "-xerror", "-i"])
            .arg(dir.join(file))
            .args(["-ar", "48000", "-f", "s16le", "-"])
            .output()
            .unwrap();
        assert!(source.status.success());
        assert_eq!(source.stdout.len(), 240000);
        let s = slot.installed().unwrap().stream(id).unwrap();
        let audio: Vec<_> = (0..s.packet_count())
            .map(|i| s.packet(i).unwrap())
            .collect();
        let pcm = decode_pcm(
            &dir.join("ref.ogg"),
            &wrap(&headers[0], &headers[1], &audio, 60120),
        );
        println!("{id} vs FFmpeg");
        landmarks(&pcm, |i, lane| {
            let at = 2 * (2 * i + lane);
            f64::from(i16::from_le_bytes(
                source.stdout[at..at + 2].try_into().unwrap(),
            ))
        });
    }

    // A losslessly widened FLAC should produce the same Opus packets and ROM.
    let wide = dir.join("wide.flac");
    let status = Command::new("ffmpeg")
        .current_dir(dir)
        .args([
            "-v",
            "error",
            "-xerror",
            "-i",
            "one.flac",
            "-sample_fmt",
            "s32",
            "-bits_per_raw_sample",
            "24",
        ])
        .arg(&wide)
        .status()
        .unwrap();
    assert!(status.success());
    let master = fs::read(wide).unwrap();
    assert_eq!(((master[20] & 1) << 4) | (master[21] >> 4), 24 - 1);
    fs::write(dir.join("one.flac"), master).unwrap();
    assert_eq!(build(dir).unwrap().bytes(), cart.bytes());
}

#[test]
fn rejection_and_retry() {
    let c = Case::empty("compressed-retry");
    let dir = &c.root;
    pack(dir, MP3);
    let limits = Limits {
        input_bytes: FLAC.len(),
        history_bytes: 32768,
    };
    let catalog = Project::open(dir, limits).unwrap();
    let report = export(dir, true);
    let dest = dir.join("game.axrom");
    let good = hash(&dest);
    let check = |name: &str, bad: &[u8]| {
        fs::write(dir.join(name), bad).unwrap();
        let e = export(dir, false);
        assert!(e.contains(name), "{e}");
        assert!(catalog.reload().is_err());
        assert_eq!(hash(&dest), good);
    };
    for (name, data) in [("one.flac", FLAC), ("two.mp3", MP3), ("three.ogg", VORBIS)] {
        check(name, &data[..data.len() - 1]);
        check(name, &[data, data].concat());
        fs::write(dir.join(name), data).unwrap();
    }
    for at in [5, 18, 21, 25, 26, 43, 46] {
        let mut bad = FLAC.to_vec();
        bad[at] ^= 128;
        check("one.flac", &bad);
    }
    fs::write(dir.join("one.flac"), FLAC).unwrap();
    for at in [0, 36, 44, 47, 51, 156, 177, 178, 522] {
        let mut bad = MP3.to_vec();
        bad[at] ^= 128;
        check("two.mp3", &bad);
    }
    fs::write(dir.join("two.mp3"), MP3).unwrap();
    let mut p = packets(VORBIS);
    for end in [1, u64::MAX, 55125] {
        if end == 55125 {
            p[2][12] ^= 1;
        }
        check("three.ogg", &rewrap_vorbis(&p, end));
    }
    pack(dir, MP3);
    for field in ["loop=[0,60001]", "bitrate=129", "mono=1"] {
        project(dir, &ROWS.replace("loop=[12345,51234]", field));
        assert!(export(dir, false).contains("flac"));
        assert!(catalog.reload().is_err());
        assert_eq!(hash(&dest), good);
    }
    project(dir, ROWS);
    catalog.reload().unwrap();
    assert_eq!(export(dir, true), report);
    assert_eq!(hash(&dest), good);
}

#[test]
fn single_use_parity() {
    let c = Case::empty("compressed-single");
    let dir = &c.root;
    let rows = |second: bool| {
        format!(
            "one={{source='track.ogg',usage='music'}}\n{}",
            if second {
                "two={source='track.ogg',usage='dialogue'}\n"
            } else {
                ""
            }
        )
    };
    let budgets = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&budgets);
    for data in [FLAC, MP3, VORBIS] {
        fs::write(dir.join("track.ogg"), data).unwrap();
        project(dir, &rows(false));
        let single = build(dir).unwrap();
        let report = single.report().streams.to_string();
        let decode = single.report().streams.decode_work_bytes;
        slot.read_rom(single.bytes(), None).unwrap();
        let one = slot.installed().unwrap().stream("one").unwrap();
        let shape = (one.channels, one.frames, one.pre_skip);
        let digest = wav::digest(&one);
        slot.unload();
        project(dir, &rows(true));
        let multi = build(dir).unwrap();
        assert_eq!(multi.report().streams.decode_work_bytes, decode);
        let line = |text: &str| {
            text.lines()
                .find(|line| line.starts_with("opus track.ogg id=one "))
                .unwrap()
                .to_owned()
        };
        assert_eq!(line(&multi.report().streams.to_string()), line(&report));
        slot.read_rom(multi.bytes(), None).unwrap();
        let one = slot.installed().unwrap().stream("one").unwrap();
        assert_eq!((one.channels, one.frames, one.pre_skip), shape);
        assert_eq!(wav::digest(&one), digest);
        let assets = &multi.report().streams.assets;
        assert_eq!(assets.len(), 2);
        assert_eq!(assets[1].alias.as_deref(), Some("one"));
        slot.unload();
    }
    let bad = rewrap_vorbis(&packets(VORBIS), u64::MAX);
    fs::write(dir.join("track.ogg"), bad).unwrap();
    project(dir, &rows(false));
    assert!(
        build(dir)
            .err()
            .unwrap()
            .contains("invalid Vorbis granule or end trim")
    );
}

#[test]
fn shared_decode_distinct_recipes() {
    let c = Case::empty("compressed-recipes");
    pack(&c.root, MP3);
    project(
        &c.root,
        &format!("{ROWS}mono={{source='two.mp3',usage='dialogue',mono=true,bitrate=48}}\n"),
    );
    let cart = build(&c.root).unwrap();
    let report = &cart.report().streams;
    assert_eq!(report.decode_work_bytes, 679764);
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    slot.read_rom(cart.bytes(), None).unwrap();
    let rom = slot.installed().unwrap();
    let mono = rom.stream("mono").unwrap();
    assert_eq!((mono.channels, mono.frames), (1, 60000));
    assert_eq!(rom.stream("mp3").unwrap().channels, 2);
    assert_eq!(b.usage(Pool::Resident).live, cart.report().resident_bytes());
    slot.unload();
    assert_eq!(b.usage(Pool::Resident).live, 0);
}
