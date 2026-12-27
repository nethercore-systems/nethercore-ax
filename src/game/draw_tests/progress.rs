use super::*;
use crate::save_slot::{SESSION_BYTES, SLOT_BYTES, VERSION};
use ggrs::{GameStateCell, GgrsRequest::*};

fn batch(
    game: &mut Game,
    step: Step<Checkpoint>,
    out: &mut Vec<ConfirmedSave>,
) -> Result<u16, Fault> {
    let mut step = Some(step);
    game.dispatch_effects(
        Duration::MAX,
        1,
        |_| Ok(step.take().unwrap()),
        |_| {},
        |_| {},
        |save| out.push(save),
    )
}

fn advance(pair: [u8; 2]) -> GgrsRequest<crate::Ax<Checkpoint>> {
    AdvanceFrame {
        inputs: buttons(pair).map(|s| (s, InputStatus::Confirmed)).into(),
    }
}

#[test]
fn only_corrected_requests_survive_even_without_a_forward_step() {
    let source = r#"
        local function noop() end
        return {init=noop, draw=noop, update=function()
            if ax.held(1,1) then ax.save(1,"wrong") end
            if ax.held(2,1) then
                ax.save(2,"old")
                ax.clear_save(2)
                ax.save(2,"\000\255")
                ax.save(1,"")
                ax.clear_save(1)
            end
        end}"#;
    for delivery in [Delivery::Live, Delivery::OfflineReplay] {
        let mut game = start(source, delivery);
        let mut saved = Vec::new();
        for tick in 0..100 {
            batch(&mut game, (vec![advance(*b"II")], tick), &mut saved).unwrap();
        }
        assert!(game.state.saves.iter().all(|r| r.requests.capacity() == 0));
        for (tick, corrected) in [(100, *b"II"), (101, *b"IP")] {
            let cell = GameStateCell::default();
            batch(
                &mut game,
                (
                    vec![
                        SaveGameState {
                            cell: cell.clone(),
                            frame: tick,
                        },
                        advance(*b"PI"),
                    ],
                    tick - 1,
                ),
                &mut saved,
            )
            .unwrap();
            assert!(saved.is_empty());
            let corrected = vec![LoadGameState { cell, frame: tick }, advance(corrected)];
            assert_eq!(batch(&mut game, (corrected, tick), &mut saved).unwrap(), 0);
            assert_eq!(batch(&mut game, (vec![], tick), &mut saved).unwrap(), 0);
        }
        assert_eq!(game.work().resimulated, 2);
        if delivery == Delivery::Live {
            assert_eq!(
                saved,
                [
                    ConfirmedSave {
                        tick: 101,
                        slot: 1,
                        bytes: None
                    },
                    ConfirmedSave {
                        tick: 101,
                        slot: 2,
                        bytes: Some(vec![0, 255])
                    },
                ]
            );
        } else {
            assert!(saved.is_empty());
        }
    }
}

#[test]
fn late_frontier_cannot_publish_a_newer_request_in_the_same_cell() {
    let mut game = start(
        "local function noop() end; return {init=noop, draw=noop, update=function()
            if ax.held(1,1) then ax.clear_save(1) end
        end}",
        Delivery::Live,
    );
    let mut saved = Vec::new();
    for _ in 0..audio::WINDOW {
        batch(&mut game, (vec![advance(*b"II")], -1), &mut saved).unwrap();
    }
    batch(&mut game, (vec![advance(*b"PI")], 0), &mut saved).unwrap();
    assert!(saved.is_empty());
    let tick = audio::WINDOW as Frame;
    batch(&mut game, (vec![], tick), &mut saved).unwrap();
    assert_eq!(
        saved,
        [ConfirmedSave {
            tick,
            slot: 1,
            bytes: None
        }]
    );
}

#[test]
fn save_requests_require_update() {
    ax_compile_worker();
    let context = Context::for_layout(
        "party",
        Layout {
            players: 1,
            team_sizes: &[],
        },
        2,
    );
    for request in ["ax.save(1,'x')", "ax.clear_save(1)"] {
        for phase in ["load", "init"] {
            let mut source = "local function noop() end; return {init=function() INIT end,update=noop,draw=noop}".replace("INIT", if phase == "init" { request } else { "" });
            if phase == "load" {
                source = format!("{request}; {source}");
            }
            assert!(matches!(
                Game::launch(&context, &source, Delivery::Live, None, None, None, &[]),
                Err(Fault::Guest(actual, None)) if actual == phase
            ));
        }
    }
}

#[test]
fn bad_requests_and_failed_updates_publish_nothing() {
    let mut saved = vec![];
    for invalid in [
        "ax.save(0,'')",
        "ax.save(3,'')",
        "ax.save(1.5,'')",
        "ax.save(1,nil)",
        "ax.save(1,2)",
        "ax.save(1,'',nil)",
        "ax.clear_save(1,nil)",
        "ax.clear_save()",
        "ax.clear_save(3)",
        "ax.session().starting_saves[1]='x'",
        "local s='x'; for i=1,16 do s=s..s end; ax.save(2,s..'x')",
        "error('after request')",
    ] {
        let source = format!(
            "local function noop() end; return {{init=noop,draw=noop,update=function() ax.save(1,'ok'); {invalid} end}}"
        );
        let mut game = start(&source, Delivery::Live);
        assert!(
            matches!(
                batch(&mut game, (vec![advance(*b"II")], 0), &mut saved),
                Err(Fault::Guest("update", None))
            ),
            "{invalid}"
        );
    }
    assert!(saved.is_empty());
}

#[test]
fn full_roster_round_trips_opaque_bytes() {
    use crate::cartridge::{
        budget::{Budgets, CartridgeSlot},
        export,
    };
    ax_compile_worker();
    let project = tempfile::tempdir().unwrap();
    std::fs::write(
        project.path().join("ax.toml"),
        r#"contract = 1
entry = "main.luau"
actions = [["move","button"]]
[modes]
party = [[16]]
"#,
    )
    .unwrap();
    std::fs::write(
        project.path().join("main.luau"),
        r#"
        local initial = ax.session().starting_saves
        local function check()
            if initial[1] == "" then
                assert(initial[2] == nil)
            else
                for i=1,16 do
                    assert(string.len(initial[i]) == 65536 and string.byte(initial[i],1) == i)
                end
            end
        end
        local function init()
            check()
            if initial[1] == "" then return end
            -- Read 13 rows of 64 inventory codes for each of four players.
            for i=1,4 do
                local ids, sum = initial[i], 0
                for item=1,832 do sum += ids:byte(item) end
                assert(sum == 832 * i)
            end
        end
        return {init=init, draw=check, update=function()
            check()
            for i=1,16 do if initial[i] then ax.save(i,initial[i]) end end
        end}
    "#,
    )
    .unwrap();
    let build = export::build(project.path()).unwrap();
    let budgets = Budgets::new(32 << 20);
    let mut cartridge = CartridgeSlot::new(&budgets);
    let context = Context::for_layout(
        "party",
        Layout {
            players: 16,
            team_sizes: &[],
        },
        2,
    );
    cartridge.read_rom(build.bytes(), Some(&context)).unwrap();
    let rom = cartridge.installed().unwrap();
    let data: [_; MAX_SLOTS] = std::array::from_fn(|i| vec![(i + 1) as u8; SLOT_BYTES]);
    let mut starts = data
        .each_ref()
        .map(|bytes| Some((VERSION, bytes.as_slice())));
    let launch = |values: &[Option<(u32, &[u8])>], delivery| {
        Game::from_rom_with_saves(rom, &context, delivery, values, None)
    };
    assert!(matches!(
        launch(&starts[..15], Delivery::Live),
        Err(Fault::Invalid(_))
    ));
    let mut saved = vec![];
    for delivery in [Delivery::OfflineReplay, Delivery::Live] {
        let mut game = launch(&starts, delivery).unwrap();
        let step = || AdvanceFrame {
            inputs: vec![(Sample::default(), InputStatus::Confirmed); MAX_SLOTS],
        };
        batch(&mut game, (vec![step()], -1), &mut saved).unwrap();
        assert!(saved.is_empty());
        batch(&mut game, (vec![step()], 1), &mut saved).unwrap();
        if delivery == Delivery::OfflineReplay {
            assert!(saved.is_empty());
        }
    }
    assert_eq!(saved.len(), 2 * MAX_SLOTS);
    assert_eq!(
        saved
            .iter()
            .map(|s| s.bytes.as_ref().unwrap().len())
            .sum::<usize>(),
        2 * SESSION_BYTES
    );
    for (index, request) in saved.iter().enumerate() {
        assert_eq!(request.tick, (index / MAX_SLOTS) as i32);
        assert_eq!(request.slot as usize, index % MAX_SLOTS + 1);
        assert_eq!(request.bytes.as_ref().unwrap(), &data[index % MAX_SLOTS]);
    }
    let too_long = vec![0; SLOT_BYTES + 1];
    starts[0] = Some((VERSION, &too_long));
    assert!(matches!(
        launch(&starts, Delivery::Live),
        Err(Fault::Invalid(_))
    ));
    starts[0] = Some((VERSION + 1, &[]));
    assert!(matches!(
        launch(&starts, Delivery::Live),
        Err(Fault::Invalid(_))
    ));
    starts[0] = Some((VERSION, &[]));
    starts[1] = None;
    let mut game = launch(&starts, Delivery::Live).unwrap();
    saved.clear();
    let step = AdvanceFrame {
        inputs: vec![(Sample::default(), InputStatus::Confirmed); MAX_SLOTS],
    };
    batch(&mut game, (vec![step], 0), &mut saved).unwrap();
    assert_eq!(saved.len(), MAX_SLOTS - 1);
    assert_eq!(saved[0].bytes, Some(vec![]));
    assert_eq!(saved[1].slot, 3);
}
