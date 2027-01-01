use super::{
    budget::{Budgets, CartridgeSlot, Pool::*},
    *,
};
use crate::game::Context;
use std::{
    fs::{self, File},
    io::{Read, Seek, Write},
    time::{Duration, Instant},
};

// ADR 0004, transcribed independently of the codec. No newline after the source.
const GOLDEN: &[u8] = b"AXCR\x01\0\x01\0\x11\0\0\0\x43\0\0\0\
    \x01\0\x01\0\0\0\0\0\0\x04duel\x01\x02\0\
    local function noop() end; return {init=noop,update=noop,draw=noop}";
const ENTRY: &str = "local function noop() end; return {init=noop,update=noop,draw=noop}";

fn session(mode: &str, teams: Vec<Option<u8>>) -> Context {
    Context {
        version: 1,
        mode: mode.into(),
        teams,
        seed: 42,
        params: Default::default(),
    }
}

#[test]
fn structure_checks_native_data_without_compiling_the_entry() {
    let structure = check_structure(GOLDEN).unwrap();
    assert_eq!(structure.envelope_version, 1);
    assert_eq!(structure.manifest_version, 1);
    assert!(!structure.has_actions);
    assert_eq!(structure.packaged_bytes, GOLDEN.len());
    assert_eq!(structure.planned_resident_bytes, GOLDEN.len() - 16);
    assert_eq!(structure.planned_graphics_bytes, 0);
    assert_eq!(structure.deferred_texture_jobs, 0);

    let mut changed = GOLDEN.to_vec();
    changed[33..].fill(b'('); // Text, but not a program.
    assert_eq!(check_structure(changed.as_slice()).unwrap(), structure);
    changed[33] = 0;
    let invalid = check_structure(changed.as_slice()).unwrap_err();
    assert!(!invalid.is_host_error() && invalid.to_string().contains("expected text source"));

    let mut input = std::io::repeat(0).take(LIMITS.packaged_bytes as u64 + 2);
    let oversized = check_structure(&mut input).unwrap_err();
    assert!(!oversized.is_host_error() && oversized.to_string().contains("exceeds"));
    assert_eq!(input.limit(), 1);
}

#[test]
fn independent_golden_and_changed_entry() {
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    let duel = session("duel", vec![None; 2]);
    slot.read_rom(GOLDEN, Some(&duel)).unwrap();
    let rom = slot.installed().unwrap();
    assert_eq!(rom.source(), ENTRY);
    assert_eq!(rom.contract_version(), 1);
    assert_eq!(rom.expected_match_duration(), None);
    let mut seen = 0;
    rom.visit_modes(|mode| {
        seen += 1;
        assert_eq!(mode.id, "duel");
        assert_eq!(mode.layouts.len(), 1);
        assert_eq!(mode.layouts[0].players, 2);
        assert!(mode.layouts[0].team_sizes.is_empty());
        validate_manifest(&Manifest {
            contract_version: rom.contract_version(),
            modes: &[mode],
            expected_match_duration: rom.expected_match_duration(),
        })
        .unwrap();
    })
    .unwrap();
    assert_eq!(seen, 1);
    let mut changed = GOLDEN.to_vec();
    changed[33..].fill(b' ');
    changed[33..45].copy_from_slice(b"error('ran')");
    slot.read_rom(changed.as_slice(), None).unwrap();
    assert_eq!(
        slot.installed().unwrap().source().trim_end(),
        "error('ran')"
    );
}

#[test]
fn reject_escapes_before_resident_allocation() {
    for (at, value, expected) in [
        (25, 255, "ROM @25: expected 1-32 mode ID bytes; re-export"),
        (30, 65, "ROM @30: expected 1-64 layouts; re-export"),
    ] {
        let mut bad = GOLDEN.to_vec();
        bad[at] = value;
        assert!(check_packaged_size(&bad).is_ok());
        let b = Budgets::new(32 << 20);
        let mut slot = CartridgeSlot::new(&b);
        for _ in 0..2 {
            let error = slot.read_rom(bad.as_slice(), None).unwrap_err();
            assert_eq!(error.to_string(), expected);
            assert_eq!(b.usage(Resident).peak, 0);
            assert_eq!(b.usage(Temporary).live, 0);
            assert!(slot.installed().is_none());
        }
    }
}

fn with_manifest(records: &[u8]) -> Vec<u8> {
    let mut bytes = GOLDEN[..25].to_vec();
    bytes.extend_from_slice(records);
    let m = u32::try_from(bytes.len() - 16).unwrap();
    bytes[8..12].copy_from_slice(&m.to_le_bytes());
    bytes.extend_from_slice(ENTRY.as_bytes());
    bytes
}

#[test]
fn manifest_records_require_exact_slices() {
    // AX normally checks lengths before bitcode sees them. Exercise the codec's
    // own consumption of each schema-1 record, including one byte of its neighbor.
    fn exact<'a, T: bitcode::Decode<'a>>(bytes: &'a [u8]) {
        let len = bytes.len() - 1;
        for end in 0..len {
            assert!(bitcode::decode::<T>(&bytes[..end]).is_err());
        }
        bitcode::decode::<T>(&bytes[..len]).unwrap();
        assert!(bitcode::decode::<T>(bytes).is_err());
    }
    exact::<(u16, u16, u8, u16, u16)>(&GOLDEN[16..26]);
    exact::<(&str, u8)>(&GOLDEN[25..32]);
    exact::<(u8, u8)>(&GOLDEN[31..34]);
    exact::<u8>(&[1, 2]);

    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    for (records, expected) in [
        (&b"\x04duel"[..], "ROM @25: truncated record; re-export"),
        (b"\x04duel\x01\x02", "ROM @31: missing layouts; re-export"),
        (
            b"\x04duel\x01\x02\0\0",
            "ROM @33: trailing manifest data; re-export",
        ),
    ] {
        let bytes = with_manifest(records);
        let err = slot.read_rom(bytes.as_slice(), None).unwrap_err();
        assert_eq!(err.to_string(), expected);
        assert_eq!(b.usage(Resident).peak, 0);
        assert_eq!(b.usage(Temporary).live, 0);
    }
    slot.read_rom(GOLDEN, None).unwrap();
}

#[test]
fn in_budget_corruption_never_reaches_resident_allocation() {
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    let mut reject = |bytes: &[u8]| {
        check_packaged_size(bytes).unwrap();
        let err = slot.read_rom(bytes, None).unwrap_err().to_string();
        assert!(err.len() < 120 && !err.contains("duel") && !err.contains("noop"));
        assert_eq!(b.usage(Resident).peak, 0);
        assert_eq!(b.usage(Temporary).live, 0);
    };
    for end in 0..GOLDEN.len() {
        reject(&GOLDEN[..end]);
    }
    reject(&[GOLDEN, GOLDEN].concat());
    for (at, value) in [
        (0, 0),
        (4, 2),
        (7, 1),
        (8, 13),
        (8, 18),
        (12, 0),
        (12, 66),
        (12, 68),
        (16, 2),
        (18, 0),
        (18, 2),
        (19, 1),
        (20, 2),
        (21, 1),
        (24, 1),
        (25, 0),
        (25, 32),
        (25, 33),
        (26, b'A'),
        (27, b'!'),
        (28, 255),
        (30, 0),
        (30, 2),
        (30, 255),
        (31, 0),
        (31, 17),
        (32, 1),
        (32, 3),
        (33, 6),
        (33, 14),
        (33, 27),
        (34, 0),
        (99, 255),
    ] {
        let mut bytes = GOLDEN.to_vec();
        bytes[at] = value;
        reject(&bytes);
    }
    for at in [8, 12] {
        let mut bytes = GOLDEN.to_vec();
        bytes[at..at + 4].fill(255);
        reject(&bytes);
    }
    // Correct outer lengths, including trailing data inside the manifest.
    for records in [
        &b"\x01a\x01\x02\0\0"[..],
        b"\x01a\x02\x02\0\x02\0",
        b"\x01a\x02\x03\0\x02\0",
        b"\x01a\x01\x03\x02\x02\x01",
        b"\x01a\x01\x03\x02\0\x03",
        b"\x01a\x01\x03\x02\x01\x01",
        b"\x01a\x01\x02\xff",
        b"\x01a\x01\x02\x02\x01",
        b"\x01a\x01\x02\0AXCR",
        b"\x01a\x02\x03\x02\x01\x02\x03\0",
    ] {
        reject(&with_manifest(records));
    }
    for first in [b'a', b'b'] {
        let mut bytes = with_manifest(b"\x01a\x01\x01\0\x01a\x01\x02\0");
        bytes[18] = 2;
        bytes[26] = first;
        reject(&bytes);
    }
    let compiled = mlua::chunk::Compiler::new().compile(ENTRY).unwrap();
    for code in [
        &compiled[..],
        b"\x09\x03duel",
        b"\x0a\x01duel",
        b"\x09\x04duel",
        b" \x1bLua",
        b"\x1bLua",
        b"\x00",
        b"",
    ] {
        let mut bytes = GOLDEN[..33].to_vec();
        bytes[12..16].copy_from_slice(&u32::try_from(code.len()).unwrap().to_le_bytes());
        bytes.extend_from_slice(code);
        reject(&bytes);
    }
}

#[test]
fn match_complete_layout_and_advisory_duration() {
    let mut bytes = with_manifest(b"\x01a\x01\x01\0\x04duel\x03\x02\0\x03\0\x03\x02\x01\x02");
    bytes[18] = 2;
    bytes[20] = 1;
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    let teams = session("duel", vec![Some(42), Some(7), Some(42)]);
    for seconds in [0u32, 0x12345678, u32::MAX] {
        bytes[21..25].copy_from_slice(&seconds.to_le_bytes());
        slot.read_rom(bytes.as_slice(), Some(&teams)).unwrap();
        let rom = slot.installed().unwrap();
        assert_eq!(
            rom.expected_match_duration(),
            Some(Duration::from_secs(seconds.into()))
        );
        let mut ids = Vec::new();
        rom.visit_modes(|m| {
            ids.push(m.id.to_owned());
            if m.id == "duel" {
                assert_eq!(m.layouts.len(), 3);
                assert_eq!(m.layouts[2].team_sizes, &[1, 2]);
            }
        })
        .unwrap();
        assert_eq!(ids, ["a", "duel"]);
    }
    for ctx in [session("a", vec![None]), session("duel", vec![None; 3])] {
        slot.read_rom(bytes.as_slice(), Some(&ctx)).unwrap();
    }
    for ctx in [
        Context {
            version: 2,
            ..teams.clone()
        },
        session("no", vec![None]),
        session("a", vec![None; 2]),
        session("duel", vec![None; 17]),
        session("duel", vec![Some(1), None, Some(1)]),
        session("duel", vec![Some(0); 3]),
        session("duel", vec![Some(1); 3]),
        session("duel", vec![Some(1), Some(2)]),
        Context {
            params: [("Bad".into(), 1)].into(),
            ..teams.clone()
        },
    ] {
        let err = slot.read_rom(bytes.as_slice(), Some(&ctx)).unwrap_err();
        assert!(err.to_string().ends_with("choose a supported session"));
    }
}

#[test]
fn actual_files_stop_at_first_byte_over_cap() {
    let dir = std::env::var_os("TMPDIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let path = dir.join(format!("ax-rom-{}.bin", std::process::id()));
    let mut file = File::create_new(&path).unwrap();
    let mut bytes = GOLDEN.to_vec();
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    for size in [100usize, 16_777_215, 16_777_216, 16_777_217] {
        bytes.resize(size, b' ');
        bytes[12..16].copy_from_slice(&u32::try_from(size - 33).unwrap().to_le_bytes());
        file.rewind().unwrap();
        file.write_all(&bytes).unwrap();
        assert_eq!(file.metadata().unwrap().len(), size as u64);
        file.rewind().unwrap();
        let start = Instant::now();
        let result = slot.read_rom(&mut file, None);
        let elapsed = start.elapsed();
        assert_eq!(file.stream_position().unwrap(), size as u64);
        println!(
            "file {size} bytes: {result:?} in {elapsed:?}; resident {:?}, temporary {:?}",
            b.usage(Resident),
            b.usage(Temporary)
        );
        if size <= 16_777_216 {
            result.unwrap();
            assert_eq!(slot.installed().unwrap().source().as_bytes(), &bytes[33..]);
            assert_eq!(b.usage(Resident).live, size - 16);
        } else {
            assert_eq!(
                result.unwrap_err().to_string(),
                "ROM @16777216: exceeds 16777216 bytes; reduce the package"
            );
            assert_eq!(slot.installed().unwrap().source().len(), 16_777_183);
        }
        assert_eq!(b.usage(Temporary).live, 0);
    }
    drop(file);
    fs::remove_file(path).unwrap();
    assert_eq!(b.usage(Resident).peak, 16_777_215 + 16_777_216 - 32);
    // Bad magic: prove size wins and no second excess byte is read.
    let mut input = std::io::repeat(0).take(16_777_218);
    let fresh = Budgets::new(32 << 20);
    let err = CartridgeSlot::new(&fresh)
        .read_rom(&mut input, None)
        .unwrap_err();
    assert!(err.to_string().contains("exceeds"));
    assert_eq!(input.limit(), 1);
    assert_eq!(fresh.usage(Temporary).peak, 16_777_217);
    assert_eq!(fresh.usage(Resident).peak, 0);
}

#[test]
fn allocation_errors_survive_sample_decoding() {
    struct Starved;
    impl Read for Starved {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::ErrorKind::OutOfMemory.into())
        }
    }

    // Force a capacity error without requesting any addressable allocation.
    let mut bank = samples::Bank::default();
    let pcm = bank.decode(&[], usize::MAX, None).unwrap_err();
    let stream = qoa::read(Starved, 0, None).unwrap_err();
    for error in [pcm, stream] {
        let error = error.in_rom(16);
        assert!(error.is_host_error());
        assert!(error.to_string().contains("free memory"));
    }
}

#[test]
fn failed_replacement_unwinds_and_retries_at_exact_fit() {
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    slot.read_rom(GOLDEN, None).unwrap();
    let peak = b.usage(Temporary).peak;
    assert!(peak > 16_777_217 && peak < 16_777_217 + 4096);
    assert_eq!(b.usage(Resident).live, 84);
    let mut next = GOLDEN.to_vec();
    let separator = next.iter().position(|&byte| byte == b';').unwrap();
    next[separator] = b'\n';
    let full = LIMITS.resident_bytes;
    let assets = b.reserve(Resident, full - 168).unwrap();
    let scratch = b.reserve(Temporary, (32 << 20) - peak).unwrap();
    for (pool, expected) in [
        (
            Temporary,
            "ROM @0: temporary budget exceeded; free scratch and retry",
        ),
        (
            Resident,
            "ROM @16: resident budget exceeded; free assets and retry",
        ),
    ] {
        let over = b.reserve(pool, 1).unwrap();
        let before = [Resident, Temporary].map(|p| b.usage(p).live);
        let err = slot.read_rom(next.as_slice(), None).unwrap_err();
        assert_eq!(err.to_string(), expected);
        assert_eq!([Resident, Temporary].map(|p| b.usage(p).live), before);
        assert_eq!(slot.installed().unwrap().source(), ENTRY);
        drop(over);
    }
    // A complete-looking prefix followed by an I/O error is not EOF.
    struct FailedRead;
    impl Read for FailedRead {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("private stream detail"))
        }
    }
    let err = slot
        .read_rom(next.as_slice().chain(FailedRead), None)
        .unwrap_err();
    assert!(err.is_host_error());
    assert_eq!(
        check_structure(next.as_slice().chain(FailedRead)).unwrap_err(),
        err
    );
    assert_eq!(
        err.to_string(),
        "ROM @100: read failed; retry with a complete file"
    );
    assert!(slot.read_rom(&GOLDEN[..99], None).is_err());
    assert_eq!(slot.installed().unwrap().source(), ENTRY);
    slot.read_rom(next.as_slice(), None).unwrap();
    assert_eq!(slot.installed().unwrap().source().as_bytes(), &next[33..]);
    drop((assets, scratch));
    assert_eq!(b.usage(Resident).peak, full);
    assert_eq!(b.usage(Temporary).peak, 32 << 20);
    assert_eq!(b.usage(PlannedGraphics).peak, 0);
    slot.unload();
    assert_eq!(b.usage(Resident).live, 0);
    assert_eq!(b.usage(Temporary).live, 0);
    slot.read_rom(GOLDEN, None).unwrap();
    assert_eq!(slot.installed().unwrap().source(), ENTRY);
}

#[test]
fn maximum_counts_share_one_mode_of_scratch() {
    let mut records = Vec::new();
    for index in 0..256 {
        records.push(32);
        records.extend_from_slice(format!("m{index:031}").as_bytes());
        records.push(64);
        for p in [1u8, 13, 14, 15, 16] {
            records.extend([p, 0]);
            for t in (1..=p).rev() {
                records.extend([p, t]);
                records.extend(std::iter::repeat_n(1, usize::from(t - 1)));
                records.push(p - t + 1);
            }
        }
    }
    let mut bytes = with_manifest(&records);
    bytes[18..20].copy_from_slice(&256u16.to_le_bytes());
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    slot.read_rom(GOLDEN, None).unwrap();
    let peak = b.usage(Temporary).peak;
    let ctx = session(&format!("m{:031}", 255), (1..=16).map(Some).collect());
    let start = Instant::now();
    slot.read_rom(bytes.as_slice(), Some(&ctx)).unwrap();
    println!(
        "256 modes x 64 layouts: {} bytes in {:?}; resident {:?}, temporary {:?}",
        bytes.len(),
        start.elapsed(),
        b.usage(Resident),
        b.usage(Temporary)
    );
    let mut count = 0;
    slot.installed()
        .unwrap()
        .visit_modes(|mode| count += mode.layouts.len())
        .unwrap();
    assert_eq!(count, 16_384);
    assert_eq!(b.usage(Temporary).peak, peak);
    assert_eq!(b.usage(Resident).live, bytes.len() - 16);
    bytes[18] = 1; // 257 modes, with plenty of space for the minimum records.
    let err = slot.read_rom(bytes.as_slice(), None).unwrap_err();
    assert!(err.to_string().starts_with("ROM @18: invalid mode count"));
}
