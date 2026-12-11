//! Host reservation fixtures, not ROM parsing or measurements of physical memory.
use ax_bench::cartridge::{
    budget::{Budgets, CartridgeSlot, Pool, Pool::*, Usage},
    check_packaged_size,
};
use std::{hint::black_box, rc::Rc, time::Instant};

const MIB: usize = 1_048_576;
const POOLS: [Pool; 3] = [Resident, Temporary, PlannedGraphics];

fn usage(b: &Budgets) -> [Usage; 3] {
    POOLS.map(|pool| b.usage(pool))
}

#[test]
fn one_large_or_many_small_with_overlapping_staging() {
    for count in [1, 1024] {
        let b = Budgets::new(3 * MIB);
        let mut slot = CartridgeSlot::new(&b);
        let start = Instant::now();
        for _ in 0..100 {
            slot.replace(|b| {
                let mut assets = Vec::with_capacity(count);
                for _ in 0..count {
                    let _transcode = b.reserve(Temporary, 2 * MIB)?;
                    let _mips = b.reserve(Temporary, MIB)?;
                    let bytes = black_box(134_217_728 / count);
                    assets.push((
                        b.reserve(Resident, bytes)?,
                        b.reserve(PlannedGraphics, bytes)?,
                    ));
                }
                Ok::<_, Pool>(assets)
            })
            .unwrap();
            assert_eq!(usage(&b).map(|u| u.live), [128 * MIB, 0, 128 * MIB]);
            black_box(slot.installed().unwrap());
            slot.unload();
        }
        println!(
            "100 load/unload cycles × {count} assets: {:?}; {:?}",
            start.elapsed(),
            usage(&b)
        );
        assert_eq!(usage(&b).map(|u| u.live), [0; 3]);
        assert_eq!(usage(&b).map(|u| u.peak), [128 * MIB, 3 * MIB, 128 * MIB]);
    }
}

#[test]
fn fitting_package_cannot_borrow_for_expansion_or_replace_on_failure() {
    let file = vec![0; MIB];
    for (pool, limit) in [
        (Resident, 128 * MIB),
        (Temporary, 4 * MIB),
        (PlannedGraphics, 128 * MIB),
    ] {
        let b = Budgets::new(4 * MIB);
        let mut slot = CartridgeSlot::new(&b);
        let load = |name, expansion| {
            check_packaged_size(&file).unwrap();
            let decoded = b.reserve(Resident, 1)?;
            let upload = b.reserve(PlannedGraphics, 1)?;
            let _scratch = b.reserve(Temporary, 1)?;
            let extra = b.reserve(pool, expansion)?;
            let retained = (pool != Temporary).then_some(extra);
            Ok::<_, Pool>((name, decoded, upload, retained))
        };
        assert_eq!(slot.replace(|_| load("first", limit)), Err(pool));
        assert!(slot.installed().is_none());
        assert_eq!(usage(&b).map(|u| u.live), [0; 3]);

        slot.replace(|_| load("old", 0)).unwrap();
        let before = usage(&b);
        // During replacement both carts' persistent bytes count. Scratch is sequential.
        let fits = limit - if pool == Temporary { 1 } else { 2 };
        assert_eq!(slot.replace(|_| load("bad", fits + 1)), Err(pool));
        assert_eq!(slot.installed().unwrap().0, "old");
        assert_eq!(usage(&b).map(|u| u.live), before.map(|u| u.live));
        assert_eq!(b.usage(pool).peak, limit - fits);
        slot.replace(|_| load("new", fits)).unwrap();
        assert_eq!(slot.installed().unwrap().0, "new");
        assert_eq!(b.usage(pool).peak, limit);
        assert_eq!(b.usage(Temporary).live, 0);
        for persistent in [Resident, PlannedGraphics] {
            let expected = if persistent == pool { 1 + fits } else { 1 };
            assert_eq!(b.usage(persistent).live, expected);
        }
        println!("{pool:?} exact fit after refusal: {:?}", usage(&b));
        slot.unload();
        assert!(slot.installed().is_none());
        assert_eq!(usage(&b).map(|u| u.live), [0; 3]);
        slot.replace(|_| load("reloaded", limit - 1)).unwrap();
        assert_eq!(slot.installed().unwrap().0, "reloaded");
    }
}

#[test]
fn shared_collision_and_audio_charge_storage_once_and_work_while_live() {
    let b = Budgets::new(64);
    let shape = Rc::new(b.reserve(Resident, 32).unwrap());
    let bvh = Rc::new(b.reserve(Resident, 16).unwrap());
    let pcm = Rc::new(b.reserve(Resident, 128).unwrap());
    let samples = Rc::new(b.reserve(Resident, 256).unwrap());
    let aliases = (shape.clone(), bvh.clone(), pcm.clone(), samples.clone());
    assert_eq!(b.usage(Resident).live, 432);
    drop((shape, bvh, pcm, samples));
    assert_eq!(b.usage(Resident).live, 432);
    {
        let _validation = b.reserve(Temporary, 8).unwrap();
        let _build = b.reserve(Temporary, 48).unwrap();
        assert_eq!(b.usage(Temporary).live, 56);
    }
    let voice = b.reserve(Temporary, 4).unwrap();
    let module_context = b.reserve(Temporary, 12).unwrap();
    let opus_context = b.reserve(Temporary, 8).unwrap();
    let read_ahead = b.reserve(Temporary, 32).unwrap();
    let decode = b.reserve(Temporary, 8).unwrap();
    assert!(matches!(b.reserve(Temporary, 1), Err(Temporary)));
    drop((module_context, decode));
    assert_eq!(b.usage(Temporary).live, 44);
    let rebuild = b.reserve(Temporary, 8).unwrap();
    let candidates = b.reserve(Temporary, 8).unwrap();
    assert!(matches!(b.reserve(Temporary, 5), Err(Temporary)));
    let results = b.reserve(Temporary, 4).unwrap();
    assert_eq!(b.usage(Temporary).live, 64);
    drop((
        rebuild,
        candidates,
        results,
        voice,
        opus_context,
        read_ahead,
        aliases,
    ));
    println!("shared assets, crossfade and query work: {:?}", usage(&b));
    assert_eq!(usage(&b).map(|u| u.live), [0; 3]);
    assert_eq!(usage(&b).map(|u| u.peak), [432, 64, 0]);
}

#[test]
fn overflow_cannot_change_live_or_peak() {
    let b = Budgets::new(usize::MAX);
    let _work = b.reserve(Temporary, 1).unwrap();
    let before = usage(&b);
    assert!(matches!(b.reserve(Temporary, usize::MAX), Err(Temporary)));
    assert_eq!(usage(&b), before);
}
