use super::*;
use crate::cartridge::{
    budget::Budgets,
    generation::{Definition, LAUNCH, Problem},
};
use std::fs;

fn profile(root: &Path, image: u8) -> io::Result<TextureCache> {
    TextureCache::open(
        root.to_owned(),
        &root.with_extension("key"),
        [image; 32],
        |_| Ok(()),
    )
}

#[test]
fn mixed_hits_pay_the_same_work_and_refuse_at_the_same_copy() {
    crate::ax_compile_worker();
    let home = tempfile::tempdir().unwrap();
    let root = home.path().join("outputs");
    fs::create_dir(&root).unwrap();
    let source = "return function(job)
        local v = job.seed
        if v == 7 then for i=1,110000 do v = 7 + v % 7 end end
        buffer.fill(job.layers.base, 0, v)
    end";
    let (driver, guest) = crate::game::compile_generator(source, &Default::default()).unwrap();
    let row = |seed: u8| Entry {
        identity: [seed; 32],
        recipe: Definition {
            source: Source::Compiled {
                program: 0,
                length: source.len(),
                wrapper: &driver,
                guest: &guest,
            },
            size: [17, 1],
            params: &[],
            seed: Some(seed.into()),
            layers: &[Slot::Base],
        },
    };
    let jobs = [row(3), row(7)];
    let expected: [[Hash; 1]; 2] = [3u8, 7].map(|v| [Sha256::digest([v; 68]).into()]);
    let pools = Budgets::console();
    let live =
        || [Pool::Resident, Pool::PlannedGraphics, Pool::Temporary].map(|p| pools.usage(p).live);
    let start = || Load::startup(&pools, Default::default());
    let plan = |from: usize| {
        profile(&root, 1)
            .unwrap()
            .plan(&jobs[from..], expected[from..].iter().map(|a| a.as_slice()))
    };

    // Populate just the second material, as the only use of its program.
    let mut first = plan(1);
    let mut load = start();
    let (prior, _) = load.launch(&jobs[1..], Some(&mut first)).unwrap();
    assert_eq!(prior.layer(0, Slot::Base).unwrap(), [7; 68]);
    first.store(&load, &prior);
    let before = live();
    let (cold, work) = start().launch(&jobs, None).unwrap();
    let mut warm = plan(0);
    let run = |remaining, cache: Option<&mut Plan<'_>>| {
        let mut load = start();
        load.charge("earlier work", (LAUNCH.work - remaining) as usize)
            .unwrap();
        load.launch(&jobs, cache)
    };
    let (pair, exact) = run(work, Some(&mut warm)).unwrap();
    assert_eq!(exact, LAUNCH.work);
    assert!(!warm.verified(0) && warm.verified(1));
    for i in 0..2 {
        assert_eq!(pair.layer(i, Slot::Base), cold.layer(i, Slot::Base));
    }
    warm.store(&start(), &pair);
    assert_eq!(fs::read_dir(&root).unwrap().count(), 1, "skip cheap jobs");
    drop((pair, cold));
    let mut short = plan(0);
    let failure = run(work - 1, Some(&mut short)).err().unwrap();
    assert!(!short.verified(1));
    assert_eq!(failure, run(work - 1, None).err().unwrap());
    assert_eq!((failure.record, failure.contributor), (1, "copy out"));
    assert!(
        matches!(failure.problem, Problem::Limit { requested: 2, used, .. } if used == LAUNCH.work as usize - 1),
        "{failure:?}"
    );
    assert_eq!(live(), before);

    // Ordinary VM fits exactly, but no room for a decoder. No hit may
    // substitute for the VM reservation or require extra scratch to play.
    let room = (32 << 20) - super::super::directory_bytes(2);
    let hold = pools.hold_temporary(room).unwrap();
    let mut tight = plan(0);
    assert_eq!(start().launch(&jobs, Some(&mut tight)).unwrap().1, work);
    assert!(!tight.verified(1));
    let over = pools.hold_temporary(1).unwrap();
    assert_eq!(
        start()
            .launch(&jobs, Some(&mut tight))
            .err()
            .unwrap()
            .contributor,
        "VM"
    );
    drop((over, hold));
    assert_eq!(live(), before);
    assert_eq!(prior.layer(0, Slot::Base).unwrap(), [7; 68]);
    drop(prior);
    assert_eq!(live(), [0; 3]);
}

#[test]
fn damaged_frames_are_misses_before_spending_work_or_installing_a_plane() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().join("outputs");
    fs::create_dir(&root).unwrap();
    let slots = [Slot::Base, Slot::Orm];
    let jobs = [Entry {
        identity: [1; 32],
        recipe: Definition {
            source: Source::Compiled {
                program: 0,
                length: 1,
                wrapper: b"driver",
                guest: b"code",
            },
            size: [1, 1],
            params: &[],
            seed: None,
            layers: &slots,
        },
    }];
    let expected: [Hash; 2] = [1u8, 2].map(|v| Sha256::digest([v; 4]).into());
    let plan = |image| {
        profile(&root, image)
            .unwrap()
            .plan(&jobs, [expected.as_slice()].into_iter())
    };
    let mut cache = plan(1);
    let id = cache.jobs[0].as_ref().unwrap().id;
    let pools = Budgets::console();
    let load = Load::startup(&pools, Default::default());
    let plane = |slot, v| Layer {
        size: [1, 1],
        slot,
        bytes: vec![v; 4],
    };
    let mut images = vec![plane(Slot::Base, 0)];
    let frame = |last| {
        let mut data = [0; 128];
        let len = HEADER
            + compress(
                &mut data[HEADER..],
                &[plane(Slot::Base, 1), plane(Slot::Orm, last)],
            )
            .unwrap();
        let (tag, signed) = data[..len].split_at_mut(32);
        signed[..4].copy_from_slice(&MIN_WORK.to_le_bytes());
        tag.copy_from_slice(&cache.files.mac(&id, signed).finalize().into_bytes());
        data[..len].to_vec()
    };
    let good = frame(2);
    let mut forged = good.clone();
    forged[32] ^= 1;
    let mut damaged = good.clone();
    *damaged.last_mut().unwrap() ^= 1;
    for invalid in [forged, damaged, good[..HEADER - 1].to_vec(), frame(3)] {
        cache.files.publish(&id, &invalid).unwrap();
        assert!(matches!(
            cache.lookup(&load, [1, 1], &slots, 4, &mut images),
            Lookup::Miss(_)
        ));
        assert!(!cache.verified(0));
        assert_eq!(images.len(), 1);
        assert_eq!(pools.usage(Pool::Temporary).live, 0);
    }
    cache.files.publish(&id, &good).unwrap();
    let mut changed = expected;
    changed[1][0] ^= 1;
    let stale = profile(&root, 1)
        .unwrap()
        .plan(&jobs, [changed.as_slice()].into_iter());
    assert_ne!(stale.jobs[0].as_ref().unwrap().id, id);
    let mut other = plan(2);
    assert!(matches!(
        other.lookup(&load, [1, 1], &slots, 4, &mut images),
        Lookup::Miss(_)
    ));
    assert!(matches!(
        cache.lookup(&load, [1, 1], &slots, 4, &mut images),
        Lookup::Hit(MIN_WORK)
    ));
    assert_eq!(images.len(), 3);
    assert_eq!(images[2].bytes, [2; 4]);
    assert_eq!(load.work(), 0);
}
