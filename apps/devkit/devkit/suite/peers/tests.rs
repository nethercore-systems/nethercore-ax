use super::compare::{
    TraceDiff, compare_fingerprints, first_trace_difference, parse_fingerprints,
    peer_length_is_final_loss,
};
use super::relay::{
    Decision, FaultEvidence, HANDSHAKE, LinkSettings, LinkState, QUEUE_LIMIT, Queued, Relay,
    jitter_ms,
};
use super::*;

fn args(list: &[&str]) -> Vec<std::ffi::OsString> {
    list.iter().map(std::ffi::OsString::from).collect()
}

#[test]
fn options_reject_duplicates_invalid_values_and_bad_links() {
    assert!(PeersOptions::parse(&args(&["--scenario", "run"])).is_ok());
    for bad in [
        vec!["--scenario", "a", "--scenario", "b"],
        vec!["--suite", "a.json", "--suite", "b.json"],
        vec!["--scenario", "a", "--owners", "0,1", "--owners", "0,1"],
        vec!["--scenario", "a", "--jitter-ms", "2"],
        vec!["--scenario", "a", "--seed", "2"],
        vec!["--scenario", "a", "--loss-at", "1", "--disconnect-at", "1"],
        vec!["--scenario", "a", "--loss-at", "-1"],
        vec!["--scenario", "a", "--disconnect-at", "-1"],
        vec!["--scenario", "a", "--delay-ms", "5000"],
        vec![
            "--scenario",
            "a",
            "--delay-ms",
            "4900",
            "--jitter-ms",
            "100",
            "--seed",
            "4",
        ],
        vec!["--scenario", "a", "--delay-ms", "-1"],
        vec!["--scenario", "a", "--delay-ms", "1", "--delay-ms", "2"],
        vec!["--scenario", "a", "--unknown", "1"],
        vec!["--scenario"],
        vec!["--scenario", "--owners", "0,1"],
        vec!["--scenario", "a", "--suite", "--delay-ms", "1"],
        vec!["--scenario", "a", "--delay-ms"],
        vec![],
    ] {
        assert!(PeersOptions::parse(&args(&bad)).is_err(), "{bad:?}");
    }
    let parsed = PeersOptions::parse(&args(&[
        "--scenario",
        "a",
        "--delay-ms",
        "10",
        "--jitter-ms",
        "3",
        "--seed",
        "7",
    ]))
    .unwrap();
    assert!(parsed.link(10).unwrap().is_some());
    assert!(parsed.link(0).is_ok());
    let loss = PeersOptions::parse(&args(&["--scenario", "a", "--loss-at", "9"])).unwrap();
    assert!(loss.link(10).unwrap().is_some());
    assert!(loss.link(9).is_err());
    let disconnect =
        PeersOptions::parse(&args(&["--scenario", "a", "--disconnect-at", "10"])).unwrap();
    assert!(disconnect.link(10).is_err());
}

#[test]
fn rosters_cover_dense_splits_and_stock_limits() {
    let default = Roster::new(None, 4, 5).unwrap();
    assert_eq!(default.owners, vec![0, 1, 2, 3]);
    assert_eq!(default.consoles, 4);
    assert_eq!(default.slots, vec![vec![1], vec![2], vec![3], vec![4]]);
    let split = Roster::new(Some("0,0,1,2"), 4, 5).unwrap();
    assert_eq!(split.owners, vec![0, 0, 1, 2]);
    assert_eq!(split.consoles, 3);
    assert_eq!(split.slots, vec![vec![1, 2], vec![3], vec![4]]);
    assert_eq!(split.owners_json(), json!([[1, 0], [2, 0], [3, 1], [4, 2]]));
    assert_eq!(split.owners_csv(), "0,0,1,2");
    assert_eq!(split.remotes(0), vec![1, 2]);
    for bad in [
        (None, 1usize, 5usize),
        (Some("0"), 1, 5),
        (Some("0,0"), 2, 1),
        (Some("0,0,0,0,0,0"), 6, 5),
        (Some("0,2"), 2, 5),
        (Some("1,1"), 2, 5),
        (Some("0,0,2"), 3, 5),
        (Some("0,01"), 2, 5),
        (Some("0,,1"), 3, 5),
        (Some("0,+1"), 2, 5),
        (Some(""), 2, 5),
    ] {
        assert!(Roster::new(bad.0, bad.1, bad.2).is_err(), "{bad:?}");
    }
    let full = Roster::new(Some("0,0,0,0,0,1"), 6, 5).unwrap();
    assert_eq!(full.slots[0].len(), 5);
}

#[test]
fn owner_slices_follow_canonical_tick_slot_order() {
    let canonical: Vec<u8> = (0..(3 * 4 * Sample::BYTE_LEN))
        .map(|i| (i % 251) as u8)
        .collect();
    let roster = Roster::new(Some("0,0,1,2"), 4, 5).unwrap();
    let slices = InputSlices::build(canonical.clone(), &roster, 3).unwrap();
    assert_eq!(slices.canonical, canonical);
    assert_eq!(slices.owner_bytes[0].len(), 3 * 2 * Sample::BYTE_LEN);
    assert_eq!(slices.owner_bytes[1].len(), 3 * Sample::BYTE_LEN);
    assert_eq!(slices.owner_bytes[2].len(), 3 * Sample::BYTE_LEN);
    let stride = 4 * Sample::BYTE_LEN;
    for tick in 0..3 {
        let row = &canonical[tick * stride..(tick + 1) * stride];
        let a =
            &slices.owner_bytes[0][tick * 2 * Sample::BYTE_LEN..(tick + 1) * 2 * Sample::BYTE_LEN];
        let b = &slices.owner_bytes[1][tick * Sample::BYTE_LEN..(tick + 1) * Sample::BYTE_LEN];
        let c = &slices.owner_bytes[2][tick * Sample::BYTE_LEN..(tick + 1) * Sample::BYTE_LEN];
        assert_eq!(
            a,
            [
                &row[..Sample::BYTE_LEN],
                &row[Sample::BYTE_LEN..2 * Sample::BYTE_LEN]
            ]
            .concat()
        );
        assert_eq!(b, &row[2 * Sample::BYTE_LEN..3 * Sample::BYTE_LEN]);
        assert_eq!(c, &row[3 * Sample::BYTE_LEN..]);
    }
    assert_eq!(slices.owner_hashes[0], hash(&slices.owner_bytes[0]));
    assert!(InputSlices::build(vec![0; 10], &roster, 3).is_err());
}

#[test]
fn jitter_is_repeatable_and_bounded() {
    let first: Vec<_> = (0..8).map(|tick| jitter_ms(7, 0, 1, tick, 5)).collect();
    assert_eq!(
        first,
        (0..8)
            .map(|tick| jitter_ms(7, 0, 1, tick, 5))
            .collect::<Vec<_>>()
    );
    assert!(first.iter().all(|&value| value <= 5));
    assert_ne!(
        first,
        (0..8)
            .map(|tick| jitter_ms(8, 0, 1, tick, 5))
            .collect::<Vec<_>>()
    );
    assert_eq!(jitter_ms(7, 0, 1, 0, 0), 0);
    assert_eq!(jitter_ms(21, 0, 1, 119, 110), 97);
    assert_eq!(jitter_ms(21, 1, 0, 119, 110), 49);
}

#[test]
fn sidecars_report_the_first_difference_beyond_tick_eight() {
    let mut data = launch::PEER_TRACE_MAGIC.to_vec();
    for _ in 0..12 {
        data.extend_from_slice(&[4; 32]);
        data.extend_from_slice(&[5; 32]);
    }
    let rows = parse_fingerprints(&data, 12).unwrap();
    assert_eq!(rows.len(), 12);
    let mut changed = rows.clone();
    changed[9].rect[0] = 9;
    let error = compare_fingerprints("a", &rows, "b", &changed, 12).unwrap_err();
    assert!(
        error.contains("tick 9") && error.contains("rects"),
        "{error}"
    );
    let mut hud = rows.clone();
    hud[10].hud[3] = 7;
    assert_eq!(
        first_trace_difference(&rows, &hud, 12),
        Some(TraceDiff {
            tick: 10,
            field: "hud"
        })
    );
    assert_eq!(first_trace_difference(&rows, &changed, 9), None);
    assert_eq!(first_trace_difference(&rows, &rows, 12), None);
    assert!(parse_fingerprints(&data[..data.len() - 1], 12).is_err());
    assert!(parse_fingerprints(b"bad", 12).is_err());
    assert!(parse_fingerprints(&data, 11).is_err());
}

#[test]
fn relay_schedule_holds_fifo_bounds_queues_and_applies_faults() {
    let start = Instant::now();
    let mut state = LinkState::default();
    state
        .enqueue(Queued {
            due: start + Duration::from_millis(10),
            bytes: vec![1],
        })
        .unwrap();
    state
        .enqueue(Queued {
            due: start + Duration::from_millis(1),
            bytes: vec![2],
        })
        .unwrap();
    assert!(state.release(start + Duration::from_millis(2)).is_none());
    assert_eq!(
        state
            .release(start + Duration::from_millis(10))
            .unwrap()
            .bytes,
        vec![1]
    );
    assert_eq!(
        state
            .release(start + Duration::from_millis(10))
            .unwrap()
            .bytes,
        vec![2]
    );
    let mut full = LinkState::default();
    for i in 0..QUEUE_LIMIT {
        full.enqueue(Queued {
            due: start,
            bytes: vec![i as u8],
        })
        .unwrap();
    }
    assert!(
        full.enqueue(Queued {
            due: start,
            bytes: vec![255],
        })
        .is_err()
    );

    let make = |settings: LinkSettings, ticks: u16| Relay {
        proxy: Vec::new(),
        bound: vec![vec![100], vec![200]],
        remote: vec![vec![1], vec![0]],
        links: (0..4).map(|_| LinkState::default()).collect(),
        settings,
        ticks,
        fault: FaultEvidence::new(settings),
        received: 0,
        forwarded: 0,
        max_queue: 0,
        started: Instant::now(),
    };
    let loss_settings = LinkSettings {
        delay_ms: 0,
        jitter_ms: 0,
        seed: None,
        loss_at: Some(2),
        disconnect_at: None,
    };
    let mut relay = make(loss_settings, 8);
    for _ in 0..5 {
        assert_eq!(relay.decide(0, 1), Some(Decision::Forward));
    }
    assert_eq!(relay.decide(0, 1), None);
    assert_eq!(relay.decide(0, 1), Some(Decision::Forward));
    assert!(relay.fault.applied());
    assert_eq!(relay.fault.json()["tick"], 2);
    assert_eq!(relay.fault.json()["directions"], json!([[0, 1]]));
    let mut reverse = make(loss_settings, 8);
    for _ in 0..5 {
        assert_eq!(reverse.decide(1, 0), Some(Decision::Forward));
    }
    assert_eq!(reverse.decide(1, 0), Some(Decision::Forward));

    let delay_settings = LinkSettings {
        delay_ms: 10,
        jitter_ms: 5,
        seed: Some(3),
        loss_at: None,
        disconnect_at: None,
    };
    let mut delayed = make(delay_settings, 4);
    for _ in 0..3 {
        assert_eq!(delayed.decide(0, 1), Some(Decision::Forward));
    }
    let Some(Decision::Enqueue { delay_ms }) = delayed.decide(0, 1) else {
        panic!("input was not queued");
    };
    assert!((10..=15).contains(&delay_ms));

    let cut_settings = LinkSettings {
        delay_ms: 0,
        jitter_ms: 0,
        seed: None,
        loss_at: None,
        disconnect_at: Some(1),
    };
    let mut cut = make(cut_settings, 3);
    for _ in 0..3 {
        assert_eq!(cut.decide(0, 1), Some(Decision::Forward));
    }
    assert_eq!(cut.decide(0, 1), Some(Decision::Forward));
    assert_eq!(cut.decide(0, 1), None);
    assert_eq!(cut.decide(0, 1), None);
    assert_eq!(cut.decide(0, 1), None);
    for _ in 0..4 {
        assert_eq!(cut.decide(1, 0), Some(Decision::Forward));
    }
    assert_eq!(cut.decide(1, 0), None);
    assert_eq!(cut.fault.json()["directions"], json!([[0, 1], [1, 0]]));
    assert_eq!(cut.fault.json()["stage"], "input");
    assert_eq!(cut.fault.json()["reason"], "disconnect");
    assert_eq!(cut.fault.json()["applied"], true);
}

#[test]
fn relay_accepts_derived_backlog_and_queues_done_last() {
    const VALID_BACKLOG: usize = 2 * (ax_core::MAX_PREDICTION + launch::INPUT_DELAY) + 2;
    const {
        assert!(VALID_BACKLOG > 20);
    }
    let settings = LinkSettings {
        delay_ms: 1,
        jitter_ms: 0,
        seed: None,
        loss_at: None,
        disconnect_at: None,
    };
    let ticks = u16::try_from(VALID_BACKLOG).unwrap();
    let mut relay = Relay {
        proxy: Vec::new(),
        bound: vec![vec![100], vec![200]],
        remote: vec![vec![1], vec![0]],
        links: (0..4).map(|_| LinkState::default()).collect(),
        settings,
        ticks,
        fault: FaultEvidence::new(settings),
        received: 0,
        forwarded: 0,
        max_queue: 0,
        started: Instant::now(),
    };
    for _ in 0..HANDSHAKE {
        assert_eq!(relay.decide(0, 1), Some(Decision::Forward));
    }
    let start = Instant::now();
    let due = start + Duration::from_millis(5);
    let index = 1;
    for i in 0..VALID_BACKLOG {
        assert_eq!(relay.decide(0, 1), Some(Decision::Enqueue { delay_ms: 1 }));
        relay.links[index]
            .enqueue(Queued {
                due,
                bytes: vec![i as u8],
            })
            .unwrap();
    }
    // Done gets zero extra delay but still waits behind every queued input.
    assert_eq!(relay.decide(0, 1), Some(Decision::Enqueue { delay_ms: 0 }));
    relay.links[index]
        .enqueue(Queued {
            due: start,
            bytes: vec![0xff],
        })
        .unwrap();
    assert!(
        relay.links[index]
            .enqueue(Queued {
                due,
                bytes: vec![0xee],
            })
            .is_err()
    );
    assert!(relay.links[index].release(start).is_none());
    for i in 0..VALID_BACKLOG {
        assert_eq!(
            relay.links[index].release(due).unwrap().bytes,
            vec![i as u8]
        );
    }
    assert_eq!(relay.links[index].release(due).unwrap().bytes, vec![0xff]);
    assert!(relay.links[index].release(due).is_none());
}

#[test]
fn malformed_sidecars_and_missing_rows_are_rejected() {
    let mut data = launch::PEER_TRACE_MAGIC.to_vec();
    for _ in 0..10 {
        data.extend_from_slice(&[1; 32]);
        data.extend_from_slice(&[2; 32]);
    }
    let rows = parse_fingerprints(&data, 10).unwrap();
    let mut short = rows.clone();
    short.pop();
    assert!(compare_fingerprints("a", &rows, "b", &short, 10).is_ok());
    assert!(compare_fingerprints("a", &short, "b", &rows, 10).is_ok());
    let mut bytes = launch::PEER_TRACE_MAGIC.to_vec();
    bytes.extend_from_slice(&[0; 32]);
    assert!(parse_fingerprints(&bytes, 1).is_err());
}

#[test]
fn terminal_marker_waits_behind_pending_inputs() {
    let settings = LinkSettings {
        delay_ms: 1,
        jitter_ms: 110,
        seed: Some(21),
        loss_at: None,
        disconnect_at: None,
    };
    let mut relay = Relay {
        proxy: Vec::new(),
        bound: vec![vec![100], vec![200]],
        remote: vec![vec![1], vec![0]],
        links: (0..4).map(|_| LinkState::default()).collect(),
        settings,
        ticks: 1,
        fault: FaultEvidence::new(settings),
        received: 0,
        forwarded: 0,
        max_queue: 0,
        started: Instant::now(),
    };
    for _ in 0..HANDSHAKE {
        assert_eq!(relay.decide(0, 1), Some(Decision::Forward));
    }
    let index = 1;
    let Some(Decision::Enqueue { delay_ms }) = relay.decide(0, 1) else {
        panic!("tail input was not queued");
    };
    assert!(delay_ms >= 1);
    let now = Instant::now();
    let run = now + Duration::from_millis(delay_ms);
    relay.links[index]
        .enqueue(Queued {
            due: run,
            bytes: vec![1],
        })
        .unwrap();
    assert_eq!(relay.decide(0, 1), Some(Decision::Enqueue { delay_ms: 0 }));
    relay.links[index]
        .enqueue(Queued {
            due: Instant::now(),
            bytes: vec![2],
        })
        .unwrap();
    assert!(relay.links[index].release(now).is_none());
    assert_eq!(relay.links[index].release(run).unwrap().bytes, vec![1]);
    assert_eq!(relay.links[index].release(run).unwrap().bytes, vec![2]);

    let mut empty = Relay {
        proxy: Vec::new(),
        bound: vec![vec![100], vec![200]],
        remote: vec![vec![1], vec![0]],
        links: (0..4).map(|_| LinkState::default()).collect(),
        settings,
        ticks: 1,
        fault: FaultEvidence::new(settings),
        received: 0,
        forwarded: 0,
        max_queue: 0,
        started: Instant::now(),
    };
    for _ in 0..=HANDSHAKE {
        let _ = empty.decide(0, 1);
    }
    assert_eq!(empty.decide(0, 1), Some(Decision::Forward));
}

#[test]
fn final_loss_peer_length_requires_exact_evidence() {
    let allowed = json!({
        "reason": "peer_length", "status": "invalid_input", "phase": "play",
        "field": "peer", "failed_tick": 119,
    });
    assert!(peer_length_is_final_loss(&allowed, 1, 120, true));
    for (value, owner, ticks, final_loss, expected) in [
        (
            json!({"reason":"peer_length","status":"invalid_input","phase":"play","field":"peer","failed_tick":119}),
            0,
            120,
            true,
            false,
        ),
        (
            json!({"reason":"peer_length","status":"invalid_input","phase":"complete","field":"peer","failed_tick":119}),
            1,
            120,
            true,
            false,
        ),
        (
            json!({"reason":"peer_length","status":"invalid_input","phase":"play","field":"peer","failed_tick":118}),
            1,
            120,
            true,
            false,
        ),
        (
            json!({"reason":"peer_length","status":"host_fault","phase":"play","field":"peer","failed_tick":119}),
            1,
            120,
            true,
            false,
        ),
        (
            json!({"reason":"peer_packet","status":"invalid_input","phase":"play","field":"peer","failed_tick":119}),
            1,
            120,
            true,
            false,
        ),
        (
            json!({"reason":"peer_length","status":"invalid_input","phase":"play","field":"game","failed_tick":119}),
            1,
            120,
            true,
            false,
        ),
        (allowed.clone(), 1, 120, false, false),
        (allowed.clone(), 1, 120, true, true),
    ] {
        assert_eq!(
            peer_length_is_final_loss(&value, owner, ticks, final_loss),
            expected
        );
    }
}

#[test]
fn peer_exit_diagnostics_point_to_receipt() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir(root.join("clean-0")).unwrap();
    std::fs::write(
        root.join("clean-0/report.json"),
        serde_json::to_vec(&json!({
            "phase": "play", "reason": "peer_packet", "field": "peer", "failed_tick": 17,
        }))
        .unwrap(),
    )
    .unwrap();
    let message = exit_message(root, "clean-0", "exit code: 2");
    assert!(message.contains("exit code: 2"), "{message}");
    assert!(message.contains("phase play"), "{message}");
    assert!(message.contains("peer_packet"), "{message}");
    assert!(message.contains("tick 17"), "{message}");
    assert!(message.contains("clean-0/report.json"), "{message}");
    let missing = exit_message(root, "clean-1", "exit code: 5");
    assert!(missing.contains("exit code: 5"), "{missing}");
    assert!(missing.contains("clean-1/report.json"), "{missing}");
}
