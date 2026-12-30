use super::*;
use crate::{cartridge::budget::Usage, host::HostVm};
use mlua::Function;

const LIMITS: Limits = Limits {
    records: 64,
    work: 1_000_000,
    heap: 2 << 20,
    watchdog: Duration::from_secs(5),
};
const SOLID: &str = r#"return function(job) buffer.fill(job.layers.base, 0, 42) end"#;

fn row(id: u8, source: &str) -> Record<'_> {
    Record {
        identity: [id; 32],
        recipe: Recipe {
            source,
            size: [17, 1],
            layers: &[Slot::Base],
            seed: None,
            params: &[],
        },
    }
}

fn live(p: &Budgets) -> [usize; 3] {
    [Pool::Temporary, Pool::Resident, Pool::PlannedGraphics].map(|kind| p.usage(kind).live)
}

#[test]
fn console_scratch_grows_only_for_the_launch_charge() {
    crate::ax_compile_worker();
    let pools = Budgets::console();
    let ordinary = 32 << 20;
    let _host = pools.hold_temporary(1).unwrap();
    let mut load = Load::startup(&pools, Default::default());
    let charge = |bytes| load.reserve("VM", Pool::Temporary, bytes);
    let full = charge(LAUNCH_TEMPORARY - 1).unwrap();
    assert_eq!(pools.remaining(Pool::Temporary), 0);
    assert!(pools.hold_temporary(1).is_err());
    assert!(charge(1).is_err());
    drop(full);
    assert_eq!(pools.remaining(Pool::Temporary), ordinary - 1);
    assert!(pools.hold_temporary(ordinary).is_err());
    assert_eq!(pools.usage(Pool::Temporary).peak, LAUNCH_TEMPORARY);

    // A recording can leave room for the directory but not a multi-map copy.
    let mut job = row(1, SOLID);
    job.recipe.layers = &[Slot::Base, Slot::Normal];
    let (batch, _) = load.launch(&[job], None).unwrap();
    let _recording = pools
        .hold_temporary(ordinary - 1 - size_of::<Stack>())
        .unwrap();
    let (ready, _) = batch.into_stacks(&pools).unwrap();
    assert_eq!(ready.stacks[0].bytes.len(), 2 * 68);
    assert_eq!(pools.remaining(Pool::Temporary), size_of::<Stack>());
}

#[test]
fn launch_charges_the_whole_set_including_two_distinct_programs() {
    crate::ax_compile_worker();
    let pools = Budgets::new(LAUNCH_TEMPORARY + (32 << 20));
    let _host = pools.hold_temporary(32 << 20).unwrap();
    let same = SOLID.to_owned();
    let other = format!("{SOLID}\n");
    let mut jobs = [row(1, SOLID), row(2, &same), row(3, &other)];
    jobs[1].recipe.seed = Some(7);
    let mut offline = Load::new(&pools, LAUNCH, Default::default());
    drop(offline.generate(&jobs).unwrap());
    let (batch, work) = launch(&pools, &jobs, Default::default()).unwrap();
    assert_eq!(work, offline.work() + 2 * 250_000 + 3 * 8_192);
    assert_eq!(batch.layer(2, Slot::Base).unwrap(), [42; 68]);
    assert_eq!(
        live(&pools),
        [32 << 20, resident_bytes(204, 3, 3).unwrap() + 68, 204]
    );
    drop(batch);
    assert!(resident_bytes(usize::MAX, 1, 1).is_none());
    assert!(resident_bytes(0, usize::MAX, 1).is_none());
    assert!(resident_bytes(0, 1, usize::MAX).is_none());

    // Individually cheap, but the aggregate must fail before compiling.
    let sources: Vec<_> = (0..100).map(|i| format!("{SOLID} -- {i}")).collect();
    let many: Vec<_> = sources
        .iter()
        .enumerate()
        .map(|(i, s)| row(i as u8, s))
        .collect();
    let err = launch(&pools, &many, Default::default()).err().unwrap();
    assert_eq!(err.contributor, "compiler startup");
    assert!(matches!(
        err.problem,
        Problem::Limit {
            counter: "work",
            limit,
            ..
        } if limit == Game::STARTUP_WORK as usize
    ));
    assert_eq!(live(&pools), [32 << 20, 0, 0]);
}

#[test]
fn only_declared_launch_pixels_can_exceed_the_scratch_heap() {
    crate::ax_compile_worker();
    let pools = Budgets::console();
    let start = |job: &Record<'_>| {
        let mut load = Load::startup(&pools, Default::default());
        // A small heap makes the boundary cheap to exercise.
        load.limits.heap = LIMITS.heap;
        load.launch(std::slice::from_ref(job), None)
    };
    let mut job = row(1, SOLID);
    job.recipe.size = [512, 512];
    job.recipe.layers = &[Slot::Base, Slot::Orm, Slot::Normal];
    let mut offline = Load::new(&pools, LIMITS, Default::default());
    let failure = offline.generate(std::slice::from_ref(&job)).err().unwrap();
    assert_eq!(failure.contributor, "layers");

    let (batch, _) = start(&job).unwrap();
    let pixels = 3 << 20;
    let peak = resident_bytes(pixels, 3, 1).unwrap() + pixels;
    assert_eq!(live(&pools), [0, peak, pixels]);
    let (ready, upload) = batch.into_stacks(&pools).unwrap();
    assert_eq!(ready.stacks[0].bytes.len(), pixels);
    assert_eq!(pools.usage(Pool::Resident).peak, peak);
    assert_eq!(live(&pools), [0, pixels + size_of::<Stack>(), pixels]);
    drop((ready, upload));

    // Dropping the guest's reference cannot free the host's output allowance.
    job.recipe.source = "return function(j) j=nil buffer.create(2097153) end";
    let err = start(&job).err().unwrap();
    assert_eq!(err.contributor, "buffer.create");
    assert!(matches!(
        err.problem,
        Problem::Limit { counter: "VM heap", used, requested, limit }
        if used > 0 && used < limit && requested == limit + 1 && limit == LIMITS.heap
    ));
    assert_eq!(live(&pools), [0; 3]);
}

#[test]
fn layered_replacement() {
    crate::ax_compile_worker();
    let pools = Budgets::new(32 << 20);
    let cancel = Arc::<AtomicBool>::default();
    let load = || Load::new(&pools, LIMITS, cancel.clone());
    let old = load().generate(&[row(1, SOLID)]).unwrap();
    let before = live(&pools);
    let source = r#"return function(j)
        assert(j.seed==4294967295 and j.params.enabled)
        assert(j.layers.base == nil and j.params.opacity==0.5 and 1 / j.params.color[3] > 0)
        buffer.writeu8(j.layers.emissive, 1, j.params.color[2])
    end"#;
    let mut overlay = row(2, source);
    overlay.recipe.layers = &[Slot::Emissive, Slot::Normal];
    overlay.recipe.params = &[
        ("color", Param::Vector(&[0., 255., -0.])),
        ("enabled", Param::Flag(true)),
        ("opacity", Param::Number(0.5)),
    ];
    overlay.recipe.seed = Some(u32::MAX);
    let mut jobs = [row(1, SOLID), overlay, row(1, SOLID)];
    let next = load().generate(&jobs).unwrap();
    assert_eq!(
        next.layer(0, Slot::Base).unwrap().as_ptr(),
        next.layer(2, Slot::Base).unwrap().as_ptr()
    );
    assert_eq!(next.layer(0, Slot::Emissive), None);
    assert_eq!(next.layer(1, Slot::Base), None);
    assert_eq!(next.layer(1, Slot::Normal), Some([0; 68].as_slice()));
    assert_eq!(
        &next.layer(1, Slot::Emissive).unwrap()[..4],
        &[0, 255, 0, 0]
    );
    assert_eq!(live(&pools)[2], before[2] + 3 * 68);
    drop(next);
    assert_eq!(live(&pools), before);

    // Retain diagnostics over successive failed edits and a successful retry.
    // Neither a compiler reply buffer nor a long Luau error should escape.
    let callback = r#"
        local function paint(n)
            if n > 1 then paint(n - 1) else buffer.create(-1) end
        end
        return function() paint(25) end
    "#;
    let errors = [
        ("generate", "return function(j) j.layers.emissive=nil end"),
        (
            "generate",
            "return function(j) buffer.writeu8(j.layers.normal,68,1) end",
        ),
        ("generate", "return function() return nil end"),
        ("generate", "return function() ax.save(1,'x') end"),
        ("compiler", "return function(j) end!!!!"),
        ("generate", callback),
        (
            "module",
            "local a='é' for i=1,16 do a=a..a end error('light '..a)",
        ),
        (
            "generate",
            "return function(j) local a='a' for i=1,16 do a=a..a end error('light '..a) end",
        ),
    ]
    .map(|(stage, bad)| {
        jobs[1].recipe.source = bad;
        let err = load().generate(&jobs).err().unwrap();
        assert_eq!((err.record, err.contributor), (1, stage), "{err:?}");
        let Problem::Script(message) = err.problem else {
            panic!("{err:?}")
        };
        let count = message.chars().count();
        assert!(
            (1..=crate::game::DIAGNOSTIC_CHARS).contains(&count),
            "{count} chars"
        );
        if bad == callback {
            assert!(message.contains("expected a nonnegative buffer index"));
        }
        if bad.contains("light") {
            assert!(message.contains("light"));
        }
        assert_eq!(live(&pools), before);
        assert_eq!(old.layer(0, Slot::Base).unwrap(), [42; 68]);
        message
    });
    jobs[1].recipe.source = source;
    cancel.store(true, Ordering::Relaxed);
    assert_eq!(
        load().generate(&jobs).err().unwrap().problem,
        Problem::Host(Stop::Cancelled)
    );
    assert_eq!(live(&pools), before);
    cancel.store(false, Ordering::Relaxed);
    // A local deadline also retires the entire candidate. It cannot change
    // the classification of these same recipes on a fresh load.
    let mut expired = Load::new(
        &pools,
        Limits {
            watchdog: Duration::ZERO,
            ..LIMITS
        },
        cancel.clone(),
    );
    assert_eq!(
        expired.generate(&jobs).err().unwrap().problem,
        Problem::Host(Stop::HostTimeout)
    );
    assert_eq!(live(&pools), before);
    assert_eq!(old.layer(0, Slot::Base).unwrap(), [42; 68]);
    let new = load().generate(&jobs).unwrap();
    assert_eq!(new.layer(1, Slot::Emissive).unwrap()[1], 255);
    let capacities = errors.each_ref().map(String::capacity);
    eprintln!("retained diagnostic capacities {capacities:?}");
    assert!(
        capacities
            .iter()
            .all(|&n| n <= 4 * crate::game::DIAGNOSTIC_CHARS)
    );
    drop((old, new));
    assert_eq!(live(&pools), [0; 3]);
}

#[test]
fn charge_overlaps_before_copy() {
    crate::ax_compile_worker();
    let source = r#"return function(job)
    local d, other, s = job.layers.base, job.layers.normal, buffer.create(7)
    assert(type(d) == "buffer" and d == job.layers.base and d ~= other and d ~= s)
    buffer.fill(s, 0, 3, 7)
    buffer.copy(d, 1, s, 0, 7)
    buffer.fill(d, 0, 1, 5)
    buffer.fill(d, 8, 2)
    buffer.copy(d, 3, d, 0, 65)
    buffer.copy(d, 1, d, 5)
    buffer.copy(d, 68, d, 68, 0)
    buffer.copy(other, 0, d)
    buffer.copy(s, 0, other, 0, 7)
    buffer.fill(other, 0, 0, 7)
    buffer.copy(other, 0, s)
end"#;
    let pools = Budgets::console();
    let mut load = Load::new(&pools, LIMITS, Default::default());
    let mut rows = [row(1, source)];
    rows[0].recipe.layers = &[Slot::Base, Slot::Normal];
    let batch = load.generate(&rows).unwrap();
    let output = batch.layer(0, Slot::Base).unwrap();
    assert_eq!(&output[..4], &[1; 4]);
    assert_eq!(&output[4..7], &[3; 3]);
    assert_eq!(&output[7..], &[2; 61]);
    let (launched, work) = launch(&pools, &rows, Default::default()).unwrap();
    assert_eq!(work, load.work() + (COMPILE_START + VM_START) as u32);
    for slot in [Slot::Base, Slot::Normal] {
        assert_eq!(batch.layer(0, slot).unwrap(), output);
        assert_eq!(launched.layer(0, slot).unwrap(), output);
    }
    drop(launched);
    drop(batch);
    let exact = load.work();
    eprintln!("row work {exact}");
    let mut redo = Load::new(
        &pools,
        Limits {
            work: exact,
            ..LIMITS
        },
        Default::default(),
    );
    drop(redo.generate(&rows).unwrap());
    let denied = redo.generate(&rows).err().unwrap();
    assert_eq!(
        denied.problem,
        Problem::Limit {
            counter: "work",
            used: exact as usize,
            requested: 1,
            limit: exact as usize
        }
    );
    let mut short = Load::new(
        &pools,
        Limits {
            work: exact - 1,
            ..LIMITS
        },
        Default::default(),
    );
    let err = short.generate(&rows).err().unwrap();
    assert_eq!(err.contributor, "copy out");
    assert_eq!(
        err.problem,
        Problem::Limit {
            counter: "work",
            used: exact as usize - 2,
            requested: 2,
            limit: exact as usize - 1
        }
    );
    assert_eq!(live(&pools), [0; 3]);
}

#[test]
fn all_declarations_count() {
    crate::ax_compile_worker();
    let pools = Budgets::new(32 << 20);
    let mut load = Load::new(&pools, LIMITS, Default::default());
    let mut jobs = std::array::from_fn::<_, 64, _>(|_| row(1, SOLID));
    let batch = load.generate(&jobs).unwrap();
    assert_eq!(live(&pools)[2], 68);
    let err = load.generate(&jobs[..1]).err().unwrap();
    assert_eq!(
        err.problem,
        Problem::Limit {
            counter: "records",
            used: 64,
            requested: 1,
            limit: 64
        }
    );
    drop(batch);
    let check = || Load::new(&pools, LIMITS, Default::default());
    jobs[63].recipe.params = &[("gain", Param::Number(1.0))];
    let conflict = check().generate(&jobs).err().unwrap();
    assert_eq!(conflict.record, 63);
    assert!(matches!(
        conflict.problem,
        Problem::Invalid("different recipes have the same identity")
    ));
    jobs[63].recipe.layers = &[Slot::Base, Slot::Base];
    assert_eq!(
        check().generate(&jobs).err().unwrap().problem,
        Problem::Invalid("duplicate layer")
    );
    jobs[63] = row(1, SOLID);
    jobs[63].recipe.size = [u32::MAX, u32::MAX];
    let err = check().generate(&jobs).err().unwrap();
    assert_eq!(err.record, 63);
    assert_eq!(err.problem, Problem::Invalid("RGBA8 byte count overflow"));
    assert_eq!(live(&pools), [0; 3]);
}

#[test]
fn cumulative_native_work() {
    crate::ax_compile_worker();
    let pools = Budgets::new(32 << 20);
    let load = |work| Load::new(&pools, Limits { work, ..LIMITS }, Default::default());
    let source = r#"return function(j)
        local n = j.params.n
        local scratch = buffer.create(n)
        buffer.fill(scratch, 0, 83)
        buffer.copy(j.layers.base, 0, scratch)
    end"#;
    let render = |load: &mut Load, n: f64| {
        let params = [("n", Param::Number(n))];
        let mut r = row(1, source);
        r.recipe.params = &params;
        load.generate(&[r])
    };
    let cost = |n| {
        let mut runner = load(LIMITS.work);
        let image = render(&mut runner, n).unwrap();
        let bytes = image.layer(0, Slot::Base).unwrap();
        assert!(bytes[..n as usize].iter().all(|&b| b == 83));
        assert!(bytes[n as usize..].iter().all(|&b| b == 0));
        runner.work()
    };
    // Crossing one block costs one extra unit in each of create, fill and copy.
    let a = cost(64.);
    let b = cost(65.);
    assert_eq!(b, a + 3);
    let mut exact = load(2 * (a + b));
    for n in [64., 65., 65., 64.] {
        drop(render(&mut exact, n).unwrap());
    }
    assert_eq!(exact.work(), 2 * (a + b));
    let mut short = load(2 * (a + b) - 1);
    for n in [64., 65., 65.] {
        drop(render(&mut short, n).unwrap());
    }
    assert_eq!(
        render(&mut short, 64.).err().unwrap().contributor,
        "copy out"
    );
    // A native call that fits the heap can still exceed the remaining work.
    let err = render(&mut load(500), 1_048_576.).err().unwrap();
    assert_eq!(err.contributor, "buffer.create");
    assert!(matches!(
        err.problem,
        Problem::Limit {
            counter: "work",
            requested: 16_384,
            limit: 500,
            ..
        }
    ));
    assert_eq!(live(&pools), [0; 3]);
}

#[test]
fn scratch_and_installed_overlap() {
    crate::ax_compile_worker();
    let limits = LIMITS;
    let recipe = [row(1, SOLID)];
    let run = |p| Load::new(p, limits, Default::default()).generate(&recipe);
    let baseline = Budgets::new(32 << 20);
    let old = run(&baseline).unwrap();
    let need = live(&baseline);
    let mem = baseline.usage(Pool::Temporary).peak;
    for (i, pool) in [Pool::Resident, Pool::PlannedGraphics]
        .into_iter()
        .enumerate()
    {
        let mut used = baseline
            .reserve(pool, baseline.remaining(pool) - need[i + 1] + 1)
            .unwrap();
        let prior = live(&baseline);
        let err = run(&baseline).err().unwrap();
        assert!(
            matches!(err.problem,Problem::Limit{used,requested,limit,..} if used+requested==limit+1),
            "{err:?}"
        );
        assert_eq!(prior, live(&baseline));
        used.shrink_to(prior[i + 1] - need[i + 1] - 1);
        drop(run(&baseline).unwrap());
    }
    assert_eq!(old.layer(0, Slot::Base).unwrap(), [42; 68]);
    let tight = Budgets::new(mem - 1);
    let err = run(&tight).err().unwrap();
    assert!(
        matches!(err.problem,Problem::Limit{counter:"temporary",used,requested,limit} if used+requested==limit+1),
        "{err:?}"
    );
    assert_eq!(live(&tight), [0; 3]);
    let exact = Budgets::new(mem);
    drop(run(&exact).unwrap());
    assert_eq!(exact.usage(Pool::Temporary), Usage { peak: mem, live: 0 });
}

#[test]
fn terminal_stops_win_over_an_inner_catch() {
    let cancel = Arc::<AtomicBool>::default();
    for stop in [Stop::Work, Stop::Cancelled] {
        let meter = Rc::new(Meter::budget(100));
        let vm =
            HostVm::guarded(LIMITS.heap, meter, LIMITS.watchdog, Some(cancel.clone())).unwrap();
        let err = vm
            .run(|lua| {
                let env = texture_environment(lua)?;
                let f: Function = lua
                    .load("return function() buffer.create(65536) end")
                    .set_environment(env)
                    .eval()?;
                cancel.store(stop == Stop::Cancelled, Ordering::Relaxed);
                assert!(f.call::<()>(()).is_err());
                Ok(())
            })
            .unwrap_err();
        assert_eq!(err.downcast_ref(), Some(&stop));
        assert!(vm.run(|_| Ok(())).is_err());
    }
}
