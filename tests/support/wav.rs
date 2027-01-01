//! Original MIT OR Apache-2.0 PCM fixtures. Integer triangles keep inputs portable.
use super::*;

pub(super) const THEME: &str = "theme={source='theme.wav',usage='music',loop=[12345,41234]}\n";

fn tone(i: u32, rate: u32, hz: u32) -> i16 {
    let phase = (i * hz % rate) * 48000 / rate;
    (phase.abs_diff(24000) as i32 - 12000) as i16
}

pub(super) fn wave(rate: u32, channels: u16, left: u32) -> Vec<u8> {
    let frames = rate + 17;
    let stride = channels * 2;
    let bytes = frames * u32::from(stride);
    let mut v = b"RIFF".to_vec();
    v.extend((bytes + 36).to_le_bytes());
    v.extend(b"WAVEfmt \x10\0\0\0\x01\0");
    v.extend(channels.to_le_bytes());
    v.extend(rate.to_le_bytes());
    v.extend((rate * u32::from(stride)).to_le_bytes());
    v.extend(stride.to_le_bytes());
    v.extend(b"\x10\0data");
    v.extend(bytes.to_le_bytes());
    for i in 0..frames {
        v.extend(tone(i, rate, left).to_le_bytes());
        if channels == 2 {
            v.extend(tone(i, rate, 1320).to_le_bytes());
        }
    }
    v
}

pub(super) fn digest(s: &Stream) -> String {
    let mut hash = Sha256::new();
    for n in 0..s.packet_count() {
        hash.update(s.packet(n).unwrap());
    }
    format!("{:x}", hash.finalize())
}

#[test]
fn moved_wav() {
    let case = Case::with_project("wav", CONFIG, ENTRY);
    let dir = case.root.join("source");
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    for (hz, expected) in [
        (
            440,
            "307054e17f3ffcd85cba15baf876eb645dc0b443a2878b6440ca75a738d0eccf",
        ),
        (
            880,
            "5e39175cf4c27b7f28dae4ee31eb47a2129bca933666ab7b07357ea130731ab0",
        ),
    ] {
        fs::create_dir(&dir).unwrap();
        project(&dir, &format!("{THEME}{VOICE}"));
        fs::write(dir.join("tone.opus"), TONE).unwrap();
        fs::write(dir.join("theme.wav"), wave(44100, 2, hz)).unwrap();
        let path = dir.join("game.axrom");
        let start = Instant::now();
        let report = export(&dir, true);
        let elapsed = start.elapsed();
        let rom = hash(&path);
        assert_eq!(rom, expected);
        let stored = fs::metadata(&path).unwrap().len() as usize
            - frame::script_end(&fs::read(&path).unwrap())
            - 12;
        assert!(report.contains(&format!("streams original=179241 packets=10921 index=264 loops=16 metadata=79 stored={stored} resident=11248")));
        println!(
            "{hz} Hz source={} ROM={rom} CLI={elapsed:?}\n{report}",
            hash(dir.join("theme.wav"))
        );
        project(&dir, &format!("{VOICE}{THEME}"));
        assert_eq!(export(&dir, true), report);
        assert_eq!(hash(&path), rom);
        let moved = case.cwd.join("game.axrom");
        fs::rename(path, &moved).unwrap();
        fs::remove_dir_all(&dir).unwrap();
        slot.read_rom(fs::File::open(moved).unwrap(), None).unwrap();
        let cart = slot.installed().unwrap();
        let s = cart.stream("theme").unwrap();
        assert_eq!(
            (s.channels, s.pre_skip, s.frames, s.packet_count()),
            (2, 120, 48019, 51)
        );
        assert_eq!(s.loop_frames, Some(12345..41234));
        assert_eq!(s.seek(48018), Some((46, 3978)));
        assert_eq!(s.seek(48019), None);
        println!("theme packets={}", digest(&s));
        assert_eq!(
            digest(&cart.stream("voice").unwrap()),
            "9e4f8aad287b6e214567aaacd6c5c6e71a5610c4e8142e17387a4eefba664f8b"
        );
        assert_eq!(case.run(&rom[..8], "4", BOTH, 0)["result"], score(1, 0));
        slot.unload();
    }
}

#[test]
fn settings_and_recovery() {
    let c = Case::empty("wav-settings");
    let dir = &c.root;
    let path = dir.join("theme.wav");
    let dest = dir.join("game.axrom");
    let original = wave(48000, 2, 440);
    fs::write(&path, &original).unwrap();
    fs::write(dir.join("copy.ogg"), &original).unwrap();
    let rows = format!(
        "{THEME}wide={{source='theme.wav',usage='music',bitrate=128}}\nz={{source='theme.wav',usage='dialogue',bitrate=64}}\nzz={{source='copy.ogg',usage='ambience'}}"
    );
    project(dir, &rows);
    let report = export(dir, true);
    let good = hash(&dest);
    assert_eq!(report.matches("alias=theme").count(), 2);
    assert!(report.contains("streams original=384224 "));
    let cart = build(dir).unwrap();
    let assets = &cart.report().streams.assets;
    assert!(assets[1].packets > assets[0].packets);
    assert_eq!(assets[1].original, 0);
    assert_eq!(
        cart.report().streams.resident,
        1 + assets
            .iter()
            .map(|a| 11 + a.id.len() + a.packets + a.index + if a.alias.is_none() { 15 } else { 0 })
            .sum::<usize>()
    );
    let budgets = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&budgets);
    slot.read_rom(cart.bytes(), None).unwrap();
    assert_eq!(
        budgets.usage(Pool::Resident).live,
        cart.report().resident_bytes()
    );
    let rom = slot.installed().unwrap();
    assert_eq!(rom.stream("z").unwrap().loop_frames, None);
    assert_eq!(rom.stream("theme").unwrap().frames, 48017);
    let limits = Limits {
        input_bytes: original.len(),
        history_bytes: 4096,
    };
    let catalog = Project::open(dir, limits).unwrap();
    for at in [0, 4, 8, 12, 16, 20, 22, 24, 28, 32, 34, 36, 40] {
        let mut bad = original.clone();
        bad[at] ^= 128;
        fs::write(&path, bad).unwrap();
        assert!(export(dir, false).contains("theme.wav"));
        assert!(catalog.reload().is_err());
        assert_eq!(hash(&dest), good);
    }
    fs::write(&path, &original[..original.len() - 1]).unwrap();
    assert!(export(dir, false).contains("theme.wav"));
    fs::write(&path, &original).unwrap();
    for field in [
        "usage='music',bitrate=31",
        "usage='music',bitrate=129",
        "usage='music',bitrate=64.0",
        "usage='music',mono=1",
        "usage='music',loop=[0,48018]",
        "usage='effect'",
    ] {
        project(dir, &format!("theme={{source='theme.wav',{field}}}"));
        assert!(export(dir, false).contains("theme"));
        assert_eq!(hash(&dest), good);
    }
    project(dir, &rows);
    catalog.reload().unwrap();
    assert_eq!(export(dir, true), report);
    assert_eq!(hash(&dest), good);
}

#[test]
fn tagged_master() {
    use ax_core::cartridge::export::{SourceLimits, document::Inputs};
    let c = Case::empty("tagged-master");
    let dir = &c.root.canonicalize().unwrap();
    let path = dir.join("theme.wav");
    let original = include_bytes!("../fixtures/media-kit/pickup.wav");
    fs::write(&path, original).unwrap();
    project(
        dir,
        "intro={source='theme.wav',usage='music',loop=[0,6309]}\nvoice={source='theme.wav',usage='dialogue',bitrate=32}",
    );
    let limits = SourceLimits {
        pcm_bytes: original.len() + 10,
        ..4096.into()
    };
    let catalog = Project::open_with_sources(dir, limits, 8192).unwrap();
    let (plain, reads) = Inputs::compile(dir, limits).unwrap();
    reads.verify(dir, limits).unwrap();
    // Add an odd-sized padded chunk before data. Retain both trailing tags.
    let mut padded = original.to_vec();
    padded.splice(36..36, *b"JUNK\x01\0\0\0.\0");
    padded[4..8].copy_from_slice(&((original.len() + 2) as u32).to_le_bytes());
    fs::write(&path, &padded).unwrap();
    catalog.reload().unwrap();
    let (cart, mut reads) = Inputs::compile(dir, limits).unwrap();
    assert_eq!(plain.bytes(), cart.bytes());
    assert_eq!(cart.report().streams.assets[0].original, padded.len());
    reads.verify(dir, limits).unwrap();
    reads.verify_for_refresh(dir, limits, None).unwrap();
    reads.recheck_refresh(dir, limits).unwrap();
    // A changed channel count can also invalidate the header. Both callers
    // should still identify the file that changed while the worker ran.
    for at in [22, 44, 58, padded.len() - 1] {
        padded[at] ^= 1;
        fs::write(&path, &padded).unwrap();
        assert!(
            reads
                .verify(dir, limits)
                .unwrap_err()
                .contains("theme.wav changed")
        );
        let message = reads.recheck_refresh(dir, limits).unwrap_err();
        assert!(message.contains("theme.wav changed"), "{message}");
        let message = reads.verify_for_refresh(dir, limits, None).unwrap_err();
        assert!(message.contains("theme.wav changed"), "{message}");
        padded[at] ^= 1;
    }
    for bad in [*b"data\x02\0\0\0", *b"LIST\xff\xff\xff\xff"] {
        padded[36..44].copy_from_slice(&bad);
        fs::write(&path, &padded).unwrap();
        assert!(catalog.reload().is_err());
        assert!(build(dir).err().unwrap().contains("theme.wav"));
    }
}

#[test]
fn explicit_recording_grants() {
    use ax_core::cartridge::export::{SourceLimits, document::Inputs};
    let c = Case::empty("explicit-recording-grants");
    let dir = &c.root.canonicalize().unwrap();
    let flac = include_bytes!("../fixtures/opus/left.flac");
    let wav = include_bytes!("../fixtures/media-kit/pickup.wav");
    // Content selects the reader. Only RIFF/WAVE may rely on the PCM grant.
    let reduced = SourceLimits {
        pcm_bytes: flac.len().max(wav.len()),
        ..4096.into()
    };
    let wide = SourceLimits {
        extra_media: flac.len(),
        ..reduced
    };
    let path = dir.join("theme.wav");
    fs::write(&path, flac).unwrap();
    project(dir, "theme={source='theme.wav',usage='music'}\n");
    let (_, mut reads) = Inputs::compile(dir, wide).unwrap();
    reads.verify_for_refresh(dir, wide, None).unwrap();
    for error in [
        reads.verify(dir, reduced).unwrap_err(),
        reads.verify_for_refresh(dir, reduced, None).unwrap_err(),
        reads.recheck_refresh(dir, reduced).unwrap_err(),
    ] {
        assert!(
            error.contains("theme.wav") && error.contains("allowance"),
            "{error}"
        );
    }
    // A WAV named like a compressed source still receives the same PCM grant.
    fs::remove_file(&path).unwrap();
    let path = dir.join("theme.flac");
    fs::write(&path, wav).unwrap();
    project(dir, "theme={source='theme.flac',usage='music'}\n");
    let (_, mut reads) = Inputs::compile(dir, reduced).unwrap();
    reads.verify(dir, reduced).unwrap();
    reads.verify_for_refresh(dir, reduced, None).unwrap();
    reads.recheck_refresh(dir, reduced).unwrap();
}

#[test]
fn catalog_and_export_share_a_recording_across_recipes() {
    let c = Case::empty("wav-work");
    let dir = &c.root;
    let mut data = wave(48000, 1, 440);
    data.resize(44 + 2 * 48000 * 16, 0);
    data[4..8].copy_from_slice(&(36u32 + 2 * 48000 * 16).to_le_bytes());
    data[40..44].copy_from_slice(&(2u32 * 48000 * 16).to_le_bytes());
    fs::write(dir.join("theme.wav"), &data).unwrap();
    let limits = Limits {
        input_bytes: data.len(),
        history_bytes: 32768,
    };
    let rows = |shared: bool| {
        (32..=128)
            .map(|n| {
                let rate = if shared { 64 } else { n };
                format!("s{n}={{source='theme.wav',usage='music',bitrate={rate}}}\n")
            })
            .collect::<String>()
    };
    project(dir, &rows(false));
    // The catalog only reads headers, even for 97 distinct conversions.
    Project::open(dir, limits).unwrap();
    project(dir, &rows(true));
    Project::open(dir, limits).unwrap();
    let cart = build(dir).unwrap();
    assert_eq!(
        cart.report()
            .streams
            .assets
            .iter()
            .filter(|a| a.alias.is_some())
            .count(),
        96
    );
}

#[test]
fn channel_matrix() {
    check_matrix(false);
}

#[test]
#[ignore = "independent reference: requires FFmpeg with libopus"]
fn landmarks() {
    check_matrix(true);
}

fn check_matrix(reference: bool) {
    let c = Case::empty(if reference {
        "wav-reference"
    } else {
        "wav-matrix"
    });
    let dir = &c.root;
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    for (rate, channels, hz, mix) in [
        (44100, 2, 440, false),
        (44100, 2, 880, false),
        (48000, 2, 440, false),
        (44100, 2, 440, true),
        (48000, 1, 440, false),
        (44100, 1, 440, false),
    ] {
        project(dir, &THEME.replace('}', &format!(",mono={mix}}}")));
        fs::write(dir.join("theme.wav"), wave(rate, channels, hz)).unwrap();
        let cart = build(dir).unwrap();
        slot.read_rom(cart.bytes(), None).unwrap();
        let s = slot.installed().unwrap().stream("theme").unwrap();
        let ch = if mix { 1 } else { channels as usize };
        let frames = if rate == 44100 { 48019 } else { 48017 };
        assert_eq!(
            (s.channels as usize, s.frames, s.pre_skip),
            (ch, frames, 120)
        );
        assert_eq!(s.packet_count(), 51);
        assert_eq!(s.loop_frames, Some(12345..41234));
        if !reference {
            assert_eq!(build(dir).unwrap().bytes(), cart.bytes());
            continue;
        }
        let mut headers = packets(TONE);
        headers[0][9] = s.channels;
        headers[0][10..12].copy_from_slice(&s.pre_skip.to_le_bytes());
        let audio: Vec<_> = (0..s.packet_count())
            .map(|i| s.packet(i).unwrap())
            .collect();
        let pcm = decode_pcm(
            &dir.join("ref.ogg"),
            &wrap(&headers[0], &headers[1], &audio, u64::from(s.frames) + 120),
        );
        assert_eq!(pcm.len(), frames as usize * ch);
        let range = s.loop_frames.unwrap();
        assert_eq!(range, 12345..41234);
        for start in [0, range.start, 24000, range.end - 960, frames - 960] {
            for lane in 0..ch {
                let rms = |left, right| {
                    let mut err = 0.;
                    let mut power = 0.;
                    for i in start..start + 960 {
                        let l = f64::from(tone(i, 48000, left));
                        let r = f64::from(tone(i, 48000, right));
                        let expected = if mix {
                            (l + r) / 2.
                        } else if lane == 0 {
                            l
                        } else {
                            r
                        };
                        err += (f64::from(pcm[i as usize * ch + lane]) - expected).powi(2);
                        power += expected.powi(2);
                    }
                    (err / power).sqrt()
                };
                let error = rms(hz, 1320);
                println!(
                    "{rate} Hz {channels}ch mix={mix} {hz}Hz frame={start} lane={lane} RMS={error:.5}"
                );
                assert!(error < 0.10);
                if !mix {
                    assert!(rms(1320, hz) > 1.0);
                }
                if lane == 0 {
                    assert!(rms(if hz == 440 { 880 } else { 440 }, 1320) > 0.7);
                }
            }
        }
    }
}

#[test]
fn master_precision() {
    use wav_io::header::{SampleFormat, WavHeader};

    let c = Case::empty("master-precision");
    let dir = &c.root;
    project(
        dir,
        "a={source='take.wav',usage='music'}\n[samples]\nb='take.wav'",
    );
    let path = dir.join("take.wav");
    // Odd length exercises the pad after the final 24-bit sample. Play
    // the same recording as a resident effect and a streamed track.
    let mut samples: Vec<_> = (0..5797)
        .map(|i| f32::from(tone(i, 44100, 440)) / 32768.)
        .collect();
    let mut h = WavHeader::new_mono_i16_cd();
    fs::write(&path, wav_io::write_to_bytes(&h, &samples).unwrap()).unwrap();
    let reference = build(dir).unwrap();
    h.bits_per_sample = 24;
    let mut wide = wav_io::write_to_bytes(&h, &samples).unwrap();
    // The extensible header used by FFmpeg for a mono 24-bit master.
    wide[16..20].copy_from_slice(&40u32.to_le_bytes());
    wide[20..22].copy_from_slice(&0xfffeu16.to_le_bytes());
    wide.splice(
        36..36,
        *b"\x16\0\x18\0\x04\0\0\0\x01\0\0\0\0\0\x10\0\x80\0\0\xaa\0\x38\x9b\x71",
    );
    let riff_len = (wide.len() - 8) as u32;
    wide[4..8].copy_from_slice(&riff_len.to_le_bytes());
    fs::write(&path, &wide).unwrap();
    assert_eq!(build(dir).unwrap().bytes(), reference.bytes());
    wide[44] = 3; // A 24-bit word cannot carry an IEEE float.
    fs::write(&path, wide).unwrap();
    assert!(build(dir).err().unwrap().contains("take.wav"));
    h.bits_per_sample = 32;
    h.sample_format = SampleFormat::Float;
    fs::write(&path, wav_io::write_to_bytes(&h, &samples).unwrap()).unwrap();
    assert_eq!(build(dir).unwrap().bytes(), reference.bytes());
    *samples.last_mut().unwrap() = f32::NAN;
    fs::write(&path, wav_io::write_to_bytes(&h, &samples).unwrap()).unwrap();
    assert!(build(dir).err().unwrap().contains("nonfinite WAV sample"));
}

#[test]
fn sample_bank() {
    let c = Case::empty("sample-bank");
    let dir = &c.root;
    let master = wave(48000, 2, 440);
    fs::write(dir.join("theme.wav"), &master).unwrap();
    let rows = format!(
        "{THEME}[samples]\na={{source='theme.wav', sample_rate=24000}}\nb={{source='theme.wav', sample_rate=24000, loop=[100,24009]}}\nc={{source='theme.wav',mono=true}}"
    );
    project(dir, &rows);
    let cart = build(dir).unwrap();
    let bytes = cart.bytes();
    let report = cart.report();
    let effects = &report.samples;
    assert_eq!(report.streams.assets[0].original, master.len());
    assert!(effects.assets.iter().all(|a| a.original == 0));
    assert_eq!(effects.pcm_bytes, (24009 * 2 + 48017) * 2);
    assert_eq!(
        effects.stored,
        37 + effects.assets.iter().map(|a| a.stored).sum::<usize>()
    );
    assert_eq!(build(dir).unwrap().bytes(), bytes);
    let budgets = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&budgets);
    slot.read_rom(bytes, None).unwrap();
    let rom = slot.installed().unwrap();
    assert_eq!(rom.stream("theme").unwrap().frames, 48017);
    let a = rom.sample("a").unwrap();
    let b = rom.sample("b").unwrap();
    assert_eq!((a.frames, a.sample_rate, a.channels), (24009, 24000, 2));
    assert_eq!(a.pcm.as_ptr(), b.pcm.as_ptr());
    assert_eq!(
        (a.loop_frames, b.loop_frames, b.alias),
        (None, Some(100..24009), Some("a"))
    );
    assert_eq!(rom.sample("c").unwrap().channels, 1);
    let live = report.resident_bytes();
    assert_eq!(budgets.usage(Pool::Resident).live, live);
    let pressure = budgets
        .reserve(Pool::Resident, budgets.remaining(Pool::Resident) - live + 1)
        .unwrap();
    assert!(
        slot.read_rom(bytes, None)
            .unwrap_err()
            .to_string()
            .contains("resident")
    );
    drop(pressure);
    // Scene admission precedes the PCM reservation. Even with exactly
    // enough space for the sound bank, report the malformed scene first.
    let scene = frame::encode(&[0, 0], 1);
    let mut damaged = bytes.to_vec();
    let at = damaged.len() - 12; // empty scene, atlas and mesh count
    assert_eq!(damaged[at..], [0; 12]);
    damaged[at..at + 4].copy_from_slice(&(scene.len() as u32).to_le_bytes());
    damaged.splice(at + 4..at + 4, scene);
    let audio = report.streams.resident + effects.resident;
    let pressure = budgets
        .reserve(Pool::Resident, budgets.remaining(Pool::Resident) - audio)
        .unwrap();
    let err = slot.read_rom(damaged.as_slice(), None).unwrap_err();
    assert!(
        err.to_string().contains("invalid scene record count"),
        "{err}"
    );
    drop(pressure);
    assert_eq!(budgets.usage(Pool::Resident).live, live);
    // Mutate a valid export and repair the checksum to reach the structural reader.
    let start = frame::script_end(bytes) + 4;
    let sample = start + 5 + 14 + 4;
    let end = start + effects.stored - 32;
    let alias = start + 5 + effects.assets[0].stored;
    let raw = zstd::stream::decode_all(&bytes[sample..alias]).unwrap();
    assert_eq!(raw.len(), effects.assets[0].compiled);
    let mut reject = |mut damaged: Vec<u8>, at| {
        let end = damaged.len() - (bytes.len() - end);
        damaged[start - 4..start].copy_from_slice(&((end - start + 32) as u32).to_le_bytes());
        let digest = Sha256::digest(&damaged[start..end]);
        damaged[end..end + 32].copy_from_slice(&digest);
        let error = slot.read_rom(damaged.as_slice(), None).unwrap_err();
        assert!(!error.is_host_error(), "{at}");
        assert_eq!(
            slot.installed().unwrap().sample("b").unwrap().alias,
            Some("a")
        );
        assert_eq!(budgets.usage(Pool::Resident).live, live);
        assert_eq!(budgets.usage(Pool::Temporary).live, 0);
        error.to_string()
    };
    // Corrupt bank metadata separately from the QOA bytes inside the frame.
    for (at, bad) in [
        (start, 2),
        (start + 1, 255),
        (sample - 4, 1),
        (alias + 2, 2),
        (alias + 13, 1),
    ] {
        let mut damaged = bytes.to_vec();
        damaged[at] = bad;
        reject(damaged, at);
    }
    for (at, bad) in [
        (0, 0),
        (4, 255),
        (8, 3),
        (9, 255),
        (12, 0),
        (14, 0),
        (raw.len() - 1, 1),
    ] {
        let mut damaged = bytes.to_vec();
        assert_ne!(raw[at], bad);
        frame::edit(&mut damaged, sample, |qoa| qoa[at] = bad);
        reject(damaged, at);
    }
    // A bad last block precedes both the owner's loop check and the next
    // alias. Header-only planning must still report the original QOA fault.
    for at in [sample - 5, alias + 2] {
        let mut damaged = bytes.to_vec();
        damaged[at] = 2;
        frame::edit(&mut damaged, sample, |qoa| *qoa.last_mut().unwrap() = 1);
        assert!(reject(damaged, at).contains("invalid or truncated static QOA sample"));
    }
    slot.read_rom(bytes, None).unwrap();
    slot.unload();
    assert_eq!(budgets.usage(Pool::Resident).live, 0);
}

#[test]
#[ignore = "independent QOA decode using FFmpeg"]
fn qoa_landmarks() {
    let c = Case::empty("qoa-reference");
    let dir = &c.root;
    fs::write(dir.join("theme.wav"), wave(44100, 2, 440)).unwrap();
    let qoa = dir.join("check.qoa");
    for (rate, mono) in [
        (16000, false),
        (22050, false),
        (44100, false),
        (48000, false),
        (24000, true),
    ] {
        project(
            dir,
            &format!(
                "{THEME}[samples]\nfx={{source='theme.wav',sample_rate={rate},mono={mono},loop=[1234,12345]}}"
            ),
        );
        let cart = build(dir).unwrap();
        let fx = &cart.report().samples.assets[0];
        let start = frame::script_end(cart.bytes()) + 4 + 5;
        let offset = start + 13 + fx.id.len() + 4;
        let data = zstd::stream::decode_all(&cart.bytes()[offset..start + fx.stored]).unwrap();
        assert_eq!(data.len(), fx.compiled);
        fs::write(&qoa, data).unwrap();
        let output = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-nostdin", "-i"])
            .arg(&qoa)
            .args(["-f", "s16le", "-"])
            .output()
            .unwrap();
        assert!(output.status.success());
        let budgets = Budgets::new(32 << 20);
        let mut slot = CartridgeSlot::new(&budgets);
        slot.read_rom(cart.bytes(), None).unwrap();
        let s = slot.installed().unwrap().sample("fx").unwrap();
        assert_eq!(s.frames, (44117u32 * rate).div_ceil(44100));
        let channels = if mono { 1 } else { 2 };
        assert_eq!(s.channels as usize, channels);
        assert_eq!(output.stdout.len(), s.pcm.len() * 2);
        assert!(
            output
                .stdout
                .chunks_exact(2)
                .zip(s.pcm)
                .all(|(b, v)| b == v.to_le_bytes())
        );
        for start in [0, 1234, 12345, s.frames - 512] {
            for (channel, hz) in [440, 1320].into_iter().take(channels).enumerate() {
                let mut signal = 0.;
                let mut error = 0.;
                for i in start..start + 512 {
                    let mut ideal = f64::from(tone(i, rate, hz));
                    if mono {
                        ideal = (ideal + f64::from(tone(i, rate, 1320))) * 0.5;
                    }
                    signal += ideal * ideal;
                    error += (f64::from(s.pcm[i as usize * channels + channel]) - ideal).powi(2);
                }
                let rms = (error / signal).sqrt();
                println!(
                    "QOA {rate} Hz mono={mono} lane={channel} start={start} relative RMS={rms:.4}"
                );
                assert!(rms < 0.20);
            }
        }
    }
}
