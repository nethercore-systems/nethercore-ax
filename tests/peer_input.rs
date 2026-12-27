#[path = "support/link.rs"]
mod link;
use ax_core::{
    cartridge::{
        budget::{Budgets, Pool},
        export,
    },
    game::Context,
    input::{
        ActionSample as Sample, ActionSampler, ActionSchema, DigitalEvent, DigitalSample, PadAxes,
        Source, TimedDigitalEvent,
    },
    peer::{Endpoint, MAX_PACKET, Peers, Setup},
};
use sha2::{Digest, Sha256};
use std::{
    fs,
    sync::OnceLock,
    time::{Duration, Instant},
};

const A: Endpoint = Endpoint {
    session: 0x0102030405060708,
    peer: 0,
};
const B: Endpoint = Endpoint { peer: 1, ..A };
const C: Endpoint = Endpoint { peer: 2, ..A };
const OTHER: Endpoint = Endpoint { session: 7, ..B };
const SEATS: &[(u8, u8)] = &[(1, 0), (2, 1)];
const BUILD: [u8; 32] = [7; 32];
const RULES: &str = "return {
    init=function() assert(ax.session().params.goal==5) end,
    update=function()
        if ax.input(2).buttons.pressed[1]==1 then ax.finish_match({winners={2}}) end
    end,
    draw=function() end
}";

fn rom() -> &'static [u8] {
    static ROM: OnceLock<Vec<u8>> = OnceLock::new();
    ROM.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("ax-peer-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        fs::write(
            dir.join("ax.toml"),
            "contract=1\nentry='main.luau'\n\
            actions=[['fire','button'],['move','vector'],['brake','scalar'],['look','delta']]\n\
            [modes]\narena=[[2],[2,1,1],[3],[16]]\nrace=[[2],[2,1,1]]",
        )
        .unwrap();
        fs::write(dir.join("main.luau"), RULES).unwrap();
        let built = export::build(&dir).unwrap();
        fs::remove_dir_all(dir).unwrap();
        built.bytes().to_vec()
    })
}

fn context() -> Context {
    Context {
        version: 1,
        mode: "arena".into(),
        teams: vec![Some(8), Some(9)],
        seed: 123,
        params: [("time".into(), 30), ("goal".into(), 5)].into(),
    }
}

fn pair<'a>(b: &'a Budgets, ctx: &'a Context, seats: &'a [(u8, u8)]) -> (Peers<'a>, Peers<'a>) {
    let a = Setup::new(b, rom(), ctx, seats, A, BUILD).unwrap();
    let b = Setup::new(b, rom(), ctx, seats, B, BUILD).unwrap();
    let offer = a.offer().to_vec();
    (
        a.agree(&[(B, b.offer())]).unwrap(),
        b.agree(&[(A, &offer)]).unwrap(),
    )
}

#[test]
fn ax_compile_worker() {
    ax_core::game::init_test_compiler(|_, _| {});
}

#[test]
fn agreement_precedes_launch_and_unwinds_refused_setups() {
    ax_compile_worker();
    let b = Budgets::new(32 << 20);
    let ctx = context();
    let local = || Setup::new(&b, rom(), &ctx, SEATS, A, BUILD).unwrap();
    let mut reordered = ctx.clone();
    reordered.params = [("goal".into(), 5), ("time".into(), 30)].into();
    let remote = Setup::new(&b, rom(), &reordered, SEATS, B, BUILD).unwrap();
    let good = remote.offer();
    assert_eq!(good, local().offer());
    let stage = || ax_core::peer::Installation::read(&b, rom(), &ctx).unwrap();
    let staged = stage().bind(SEATS, A, BUILD).unwrap();
    assert_eq!(good, staged.offer());
    drop(staged.agree(&[(B, good)]).unwrap());
    assert_eq!(good[43..75], Sha256::digest(rom())[..]);
    assert_eq!(good[75..107], Sha256::digest(RULES)[..]);
    let actions = r#"[["fire","button"],["move","vector"],["brake","scalar"],["look","delta"]]"#;
    assert_eq!(good[107..139], Sha256::digest(actions)[..]);
    let agreed = r#"[1,"arena",2,[[1,0],[2,1]],[8,9],123,{"goal":5,"time":30},[null,null]]"#;
    assert_eq!(good[139..], Sha256::digest(agreed)[..]);
    let saved = |endpoint, values| {
        let mut game = stage();
        game.set_starting_saves(values).unwrap();
        game.bind(SEATS, endpoint, BUILD).unwrap()
    };
    let values = vec![Some(vec![]), Some(vec![0, 255])];
    let player = saved(B, values.clone());
    let reply = [(B, player.offer())];
    assert!(local().agree(&reply).is_err());
    assert!(
        saved(A, vec![None, values[1].clone()])
            .agree(&reply)
            .is_err()
    );
    assert!(
        saved(A, vec![values[1].clone(), values[0].clone()])
            .agree(&reply)
            .is_err()
    );
    assert!(saved(A, values).agree(&reply).is_ok());
    assert!(stage().set_starting_saves(vec![None]).is_err());
    drop(player);
    let live = b.usage(Pool::Resident).live;
    let refuse = |from, bytes: &[u8]| {
        assert!(local().agree(&[(from, bytes)]).is_err());
        assert_eq!(b.usage(Pool::Temporary).live, 0);
        assert_eq!(b.usage(Pool::Resident).live, live);
    };
    for from in [A, C, OTHER] {
        refuse(from, good);
    }
    refuse(B, &good[..good.len() - 1]);
    refuse(B, &[good, &[0]].concat());
    // Independent changes to version, contract, session, build, cart, rules, actions and context.
    for offset in [0, 1, 3, 11, 43, 75, 107, 139] {
        let mut bad = good.to_vec();
        bad[offset] ^= 1;
        refuse(B, &bad);
    }
    let other = [92; 32];
    let mut sibling = good.to_vec();
    sibling[11..43].copy_from_slice(&other);
    refuse(B, &sibling);
    let paired = |from, bytes: &[u8]| local().agree_with_companion(&[(from, bytes)], Some(other));
    drop(paired(B, good).unwrap());
    drop(paired(B, &sibling).unwrap());
    assert!(paired(A, &sibling).is_err());
    for offset in [0, 1, 3, 11, 43, 75, 107, 139] {
        let mut bad = sibling.clone();
        bad[offset] ^= 1;
        assert!(paired(B, &bad).is_err());
    }
    assert_eq!(b.usage(Pool::Resident).live, live);
    for field in [
        "parameter",
        "seed",
        "mode",
        "teams",
        "count",
        "owners",
        "build",
        "schema",
    ] {
        let mut other = ctx.clone();
        let mut seats = SEATS.to_vec();
        let mut build = BUILD;
        let mut bytes = rom().to_vec();
        match field {
            "parameter" => *other.params.get_mut("goal").unwrap() += 1,
            "seed" => other.seed += 1,
            "mode" => other.mode = "race".into(),
            "teams" => other.teams.reverse(),
            "count" => {
                other.teams = vec![None; 3];
                seats.push((3, 1));
            }
            "owners" => seats = vec![(1, 1), (2, 0)],
            "build" => build[0] ^= 1,
            "schema" => {
                let at = bytes.windows(4).position(|w| w == b"fire").unwrap();
                bytes[at] = b'h';
            }
            _ => unreachable!(),
        }
        let changed = Setup::new(&b, &bytes, &other, &seats, B, build)
            .unwrap()
            .offer()
            .to_vec();
        if field == "schema" {
            assert_ne!(changed[107..139], good[107..139]);
        }
        assert_ne!(changed, good, "{field}");
        refuse(B, &changed);
    }
    for seats in [&[(2, 0), (1, 1)], &[(1, 0), (1, 1)], &[(1, 1), (2, 1)]] {
        assert!(Setup::new(&b, rom(), &ctx, seats, A, BUILD).is_err());
        assert!(stage().bind(seats, A, BUILD).is_err());
    }
    for bad in [
        Context {
            version: 2,
            ..context()
        },
        Context {
            teams: vec![None, Some(1)],
            ..context()
        },
        Context {
            params: (0..33).map(|i| (format!("p{i}"), i)).collect(),
            ..context()
        },
    ] {
        assert!(Setup::new(&b, rom(), &bad, SEATS, A, BUILD).is_err());
    }
    let busy = b.reserve(Pool::Temporary, 32 << 20).unwrap();
    assert!(Setup::new(&b, rom(), &ctx, SEATS, A, BUILD).is_err());
    drop(busy);
    assert_eq!(b.usage(Pool::Resident).live, live);
    let agreed = local().agree(&[(B, good)]).unwrap();
    let (game, history) = agreed.start(link::Port(0, Default::default()), 1).unwrap();
    assert_eq!(
        (game.frame(), game.last_confirmed(), history.tick()),
        (0, None, 0)
    );
}

#[test]
fn golden_batch_and_mixed_sources() {
    let (b, ctx) = (Budgets::new(32 << 20), context());
    let (mut a, mut b) = pair(&b, &ctx, SEATS);
    let schema = a.schema().clone();
    let sample = |pad, binding, event| {
        let mut mapper = ActionSampler::new(120, schema.clone(), pad, &[binding]).unwrap();
        let mut events = Vec::new();
        if let Some(id) = pad {
            events.push(TimedDigitalEvent {
                ns: 0,
                event: DigitalEvent::Pad(id, PadAxes::default()),
            });
        }
        events.push(TimedDigitalEvent { ns: 1, event });
        mapper.sample(&mut &events[..]).unwrap()
    };
    let mouse = sample(
        None,
        ("look", Source::Motion(50)),
        DigitalEvent::Relative {
            device: 50,
            motion: [-257, 261],
            wheel: [0; 2],
        },
    );
    let pad = sample(
        Some(77),
        ("move", Source::Stick(0)),
        DigitalEvent::Pad(
            77,
            PadAxes {
                sticks: [[0x1234, -2], [0; 2]],
                triggers: [0; 2],
            },
        ),
    );
    assert_eq!(mouse.deltas[0], [-257, 261]);
    assert_eq!(pad.vectors[0], [0x1234, -2]);
    let input = a.encode(1, 0, &schema, &[mouse]).unwrap();
    assert_eq!(b.receive(A, 0, &input).unwrap().samples(), &[mouse]);
    let warm = b.encode(2, 0, &schema, &[pad; 2]).unwrap();
    assert_eq!(a.receive(B, 0, &warm).unwrap().samples(), &[pad; 2]);
    let samples = [
        Sample {
            buttons: DigitalSample {
                held: 1,
                pressed: 1,
                released: 0,
            },
            scalars: [0xabcd, 0],
            ..pad
        },
        Sample {
            buttons: DigitalSample {
                held: 0,
                pressed: 0,
                released: 1,
            },
            ..mouse
        },
    ];
    // Hand-specified LE header (seat 2, sequence 1, ticks 2..4), then two full samples.
    let hex = "01 0807060504030201 02 01000000 02000000 02 \
        0100000000000000 0100000000000000 0000000000000000 3412feff00000000 cdab0000 0000000000000000 \
        0000000000000000 0000000000000000 0100000000000000 0000000000000000 00000000 fffe050100000000".replace(' ', "");
    let golden: Vec<_> = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect();
    assert_eq!(b.encode(2, 2, &schema, &samples).unwrap(), golden);
    let decoded = a.receive(B, 0, &golden).unwrap();
    assert_eq!(
        (decoded.slot, decoded.first, decoded.samples()),
        (2, 2, &samples[..])
    );
}

#[test]
fn atomic_refusal_and_inclusive_windows() {
    ax_compile_worker();
    let (budgets, ctx) = (Budgets::new(32 << 20), context());
    let (mut a, mut b) = pair(&budgets, &ctx, SEATS);
    let (game, history) = a.start(link::Port(0, Default::default()), 1).unwrap();
    let schema = a.schema().clone();
    let quiet = Sample::default();
    let mut invalid = quiet;
    invalid.buttons.pressed = 1;
    assert!(
        b.encode(2, 0, &ActionSchema::new(&[]).unwrap(), &[quiet])
            .is_err()
    );
    assert!(b.encode(2, 0, &schema, &[quiet, invalid]).is_err());
    assert!(b.encode(1, 0, &schema, &[quiet]).is_err());
    assert!(b.encode(2, 1, &schema, &[quiet]).is_err());
    assert!(b.encode(2, 0, &schema, &[]).is_err());
    assert!(b.encode(2, 0, &schema, &[quiet; 19]).is_err());
    let full = b.encode(2, 0, &schema, &[quiet; 18]).unwrap();
    assert_eq!(full.len(), MAX_PACKET);
    for n in 0..full.len() {
        assert!(a.receive(B, 0, &full[..n]).is_err());
    }
    for from in [A, C, OTHER] {
        assert!(a.receive(from, 0, &full).is_err());
    }
    for (at, value) in [
        (0, 2),
        (1, 0),
        (9, 1),
        (9, 0),
        (9, 17),
        (10, 1),
        (14, 1),
        (17, 128),
        (18, 255),
        (19, 2),
        (27, 1),
        (44, 128),
        (MAX_PACKET - 1, 1),
    ] {
        let mut bad = full.clone();
        bad[at] = value;
        assert!(a.receive(B, 0, &bad).is_err(), "{at}={value}");
    }
    for count in [0, 19] {
        let mut bad = full.clone();
        bad[18] = count;
        bad.resize(19 + usize::from(count) * 44, 0);
        assert!(a.receive(B, 0, &bad).is_err());
    }
    let mut overflow = full.clone();
    overflow[14..18].copy_from_slice(&i32::MAX.to_le_bytes());
    assert!(a.receive(B, i32::MAX, &overflow).is_err());
    assert!(a.receive(B, 0, &[&full[..], &[0]].concat()).is_err());
    assert!(a.receive(B, 19, &full).is_err());
    assert!(a.receive(B, -1, &full).is_err());
    assert_eq!(a.receive(B, 18, &full).unwrap().samples(), &[quiet; 18]);
    assert!(a.receive(B, 18, &full).is_err());
    let next = b.encode(2, 18, &schema, &[quiet; 2]).unwrap();
    let mut conflict = next.clone();
    conflict[14] = 17;
    conflict[19] = 1;
    assert!(a.receive(B, 18, &conflict).is_err());
    assert!(
        a.receive(B, 0, &next).is_err(),
        "last tick is beyond the window"
    );
    assert_eq!(a.receive(B, 1, &next).unwrap().first, 18);
    let single = b.encode(2, 20, &schema, &[quiet]).unwrap();
    assert!(a.receive(B, 1, &single).is_err());
    assert_eq!(a.receive(B, 2, &single).unwrap().samples(), &[quiet]);
    assert_eq!(
        (game.frame(), game.last_confirmed(), history.tick()),
        (0, None, 0)
    );
}

#[test]
fn refused_input_cannot_replace_a_late_correction() {
    use ggrs::SessionState::Running;
    ax_compile_worker();
    let (budgets, ctx) = (Budgets::new(32 << 20), context());
    let (mut a, mut b) = pair(&budgets, &ctx, SEATS);
    let wire = std::rc::Rc::<std::cell::RefCell<link::Link>>::default();
    let (mut game, mut history) = a.start(link::Port(0, wire.clone()), 1).unwrap();
    let (mut other, mut origin) = b.start(link::Port(1, wire), 0).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while (history.poll().unwrap(), origin.poll().unwrap()) != (Running, Running) {
        assert!(Instant::now() < deadline);
    }
    let quiet = Sample::default();
    let mut fire = quiet;
    fire.buttons.pressed = 1;
    fire.buttons.held = 1;
    let mut results = Vec::new();
    for (tick, sample) in [quiet, fire, quiet, quiet].into_iter().enumerate() {
        let bytes = b.encode(2, tick as i32, a.schema(), &[sample]).unwrap();
        let mut bad = bytes.clone();
        bad[19] = 2;
        assert!(a.receive(B, history.tick(), &bad).is_err());
        let valid = a.receive(B, history.tick(), &bytes).unwrap();
        // The fixture submits admitted samples at their owning GGRS endpoint.
        // Delay tick one until after A predicts it; no wire-to-GGRS adapter.
        let mut deliver = || {
            other
                .dispatch(
                    Duration::from_secs(1),
                    1,
                    |f| origin.step(f, b.schema(), valid.samples()),
                    |_| {},
                )
                .unwrap();
        };
        if tick != 1 {
            deliver();
        }
        game.dispatch(
            Duration::from_secs(1),
            1,
            |f| history.step(f, a.schema(), &[quiet]),
            |r| results.push(r.clone()),
        )
        .unwrap();
        if tick == 1 {
            assert!(results.is_empty());
            deliver();
        }
    }
    assert_eq!(game.work().restores, 1);
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].tick, 1);
    assert_eq!(results[0].outcome.values, [(2, 1)].into());
    assert_eq!(game.confirmed_result(), other.confirmed_result());
}

#[test]
fn all_owners_must_agree_and_only_their_slots_are_admitted() {
    let b = Budgets::new(32 << 20);
    let ctx = Context {
        teams: vec![None; 3],
        ..context()
    };
    let setup =
        |local| Setup::new(&b, rom(), &ctx, &[(1, 0), (2, 1), (3, 2)], local, BUILD).unwrap();
    let offer = setup(A).offer().to_vec();
    assert!(setup(A).agree(&[(B, &offer)]).is_err());
    assert!(setup(A).agree(&[(B, &offer), (B, &offer)]).is_err());
    let mut a = setup(A).agree(&[(C, &offer), (B, &offer)]).unwrap();
    let mut b = setup(B).agree(&[(A, &offer), (C, &offer)]).unwrap();
    let bytes = b.encode(2, 0, a.schema(), &[Sample::default()]).unwrap();
    assert!(a.receive(C, 0, &bytes).is_err());
    assert_eq!(a.receive(B, 0, &bytes).unwrap().slot, 2);
}

#[test]
fn arena16_encoded_cost() {
    let b = Budgets::new(32 << 20);
    let ctx = Context {
        teams: vec![None; 16],
        ..context()
    };
    let seats: Vec<_> = (1..=16).map(|slot| (slot, (slot - 1) % 4)).collect();
    let endpoints = [A, B, C, Endpoint { peer: 3, ..A }];
    let setups = endpoints.map(|local| Setup::new(&b, rom(), &ctx, &seats, local, BUILD).unwrap());
    let offers = setups.each_ref().map(|s| s.offer().to_vec());
    let mut peers: Vec<_> = setups
        .into_iter()
        .zip(endpoints)
        .map(|(setup, local)| {
            let replies: Vec<_> = endpoints
                .iter()
                .zip(&offers)
                .filter(|(remote, _)| remote.peer != local.peer)
                .map(|(&remote, offer)| (remote, offer.as_slice()))
                .collect();
            setup.agree(&replies).unwrap()
        })
        .collect();
    let schema = peers[0].schema().clone();
    let sample = Sample {
        buttons: DigitalSample {
            held: 1,
            pressed: 1,
            released: 1,
        },
        vectors: [[32767, 0], [0; 2]],
        scalars: [65535, 0],
        deltas: [[-32768, 32767], [0; 2]],
    };
    let start = Instant::now();
    let mut bytes = 0;
    for tick in 0..1024 {
        for &(slot, owner) in &seats {
            // Count each original packet once, without fan-out.
            let tx = usize::from(owner);
            let rx = (tx + 1) % peers.len();
            let packet = peers[tx].encode(slot, tick, &schema, &[sample]).unwrap();
            assert_eq!(packet.len(), 63);
            bytes += packet.len();
            assert_eq!(
                peers[rx]
                    .receive(endpoints[tx], tick, &packet)
                    .unwrap()
                    .samples(),
                &[sample]
            );
        }
    }
    let elapsed = start.elapsed();
    assert_eq!(bytes, 1024 * 1008);
    println!(
        "arena16: {} bytes/player/tick, {} bytes/tick; {bytes} bytes, 1024 ticks encode + admit in {elapsed:?}",
        bytes / 1024 / 16,
        bytes / 1024
    );
}
