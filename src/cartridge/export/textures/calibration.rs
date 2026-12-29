//! Run the ignored test in release mode. Wall time never decides eligibility.
use super::*;
use std::time::Instant;

const BASE: &[Slot] = &[Slot::Base];
const WALL: &[Slot] = &[Slot::Base, Slot::Orm, Slot::Normal];
const TRIAL: Limits = Limits {
    work: 16_000_000,
    heap: HEAP,
    records: 16,
    watchdog: FIXTURE_WATCHDOG,
};

// A custom generator. Splitting it at row boundaries keeps every byte of
// the concatenated result, while each band has a different starting row.
const BANDS: &str = r#"return function(job)
    local pitch = job.width * 4
    for y = 0, job.height - 1 do
        buffer.fill(job.layers.base, y * pitch, job.seed + y, pitch)
    end
    if job.layers.emissive then buffer.fill(job.layers.emissive, 0, job.seed) end
end"#;

fn row(id: u8, recipe: Recipe<'_>) -> Record<'_> {
    // Stand in for the encoder. Equal labels within a load are exact aliases.
    Record {
        identity: [id; 32],
        recipe,
    }
}

fn measure_with(
    limits: Limits,
    name: &str,
    records: &[Record<'_>],
    prior: Option<&Record<'_>>,
) -> String {
    let mut previous = None;
    for phase in ["cold", "warm"] {
        let pools = Budgets::new(32 << 20);
        let load = || Load::new(&pools, limits, Default::default());
        // Model a nearly full set of imported assets. Keep a real, independent
        // generated job installed too. Neither shares the new load's allowance.
        let held = prior.map(|old| {
            (
                pools
                    .reserve(Pool::Resident, pools.remaining(Pool::Resident) - (1 << 20))
                    .unwrap(),
                pools
                    .reserve(
                        Pool::PlannedGraphics,
                        pools.remaining(Pool::PlannedGraphics) - (1 << 20),
                    )
                    .unwrap(),
                load().generate(std::slice::from_ref(old)).unwrap(),
            )
        });
        let before = pools.usage(Pool::PlannedGraphics).live;
        let start = Instant::now();
        let mut candidate = load();
        let batch = candidate.generate(records).unwrap();
        let ns = start.elapsed().as_nanos();
        assert_eq!(candidate.records(), records.len());
        assert_eq!(pools.usage(Pool::Temporary).live, 0);

        let mut digest = Sha256::new();
        let mut payload = Vec::new();
        for (i, r) in records.iter().enumerate() {
            let [w, h] = r.recipe.size;
            for &slot in r.recipe.layers {
                let data = batch.layer(i, slot).unwrap();
                assert_eq!(data.len(), w as usize * h as usize * 4);
                if let Some(j) = records[..i].iter().position(|p| p.identity == r.identity) {
                    assert!(std::ptr::eq(data, batch.layer(j, slot).unwrap()));
                } else {
                    payload.push(data);
                }
                digest.update(data);
            }
        }
        let bytes: usize = payload.iter().map(|v| v.len()).sum();
        let work = candidate.work();
        let peak = pools.usage(Pool::Temporary).peak;
        let envelope = candidate.scratch_envelope();
        let installed = pools.usage(Pool::Resident).live;
        let graphics = pools.usage(Pool::PlannedGraphics).live;
        assert_eq!(graphics, before + bytes);
        let hash = format!("{:x}", digest.finalize());
        eprintln!(
            "{phase} {name} {ns} {bytes} {work} {peak} {envelope} {installed} {graphics} {hash}"
        );
        let sample = (hash, work, peak, envelope, installed, graphics);
        if let Some(old) = previous {
            assert_eq!(old, sample);
        }
        previous = Some(sample);

        // Compare the exact same layers as one ordinary baked pixel section.
        // Compression and verification are outside both measured intervals.
        let mut baked = Vec::new();
        codec::encode(&mut baked, &payload).unwrap();
        let start = Instant::now();
        let mut decoded = vec![0; bytes];
        codec::decode(&baked, &mut decoded).unwrap();
        let elapsed = start.elapsed().as_nanos();
        assert!(decoded.iter().eq(payload.into_iter().flatten()));
        eprintln!("baked {phase} {name} {elapsed} {}", baked.len());
        drop((candidate, batch, held));
        for pool in [Pool::Temporary, Pool::Resident, Pool::PlannedGraphics] {
            assert_eq!(pools.usage(pool).live, 0);
        }
    }
    previous.unwrap().0
}

fn measure(name: &str, records: &[Record<'_>], prior: Option<&Record<'_>>) -> String {
    measure_with(TRIAL, name, records, prior)
}

#[test]
#[ignore = "release timing and generated material residency"]
fn load_cost() {
    crate::ax_compile_worker();
    let (rows, tiles, deck, wall) = (link("rows"), link("tiles"), link("deck"), link("concrete"));
    let checker = Recipe {
        source: &rows,
        size: [256; 2],
        layers: BASE,
        seed: None,
        params: &[
            ("columns", Param::Number(2.)),
            ("dark", Param::Vector(&DARK.map(f64::from))),
            ("light", Param::Vector(&LIGHT.map(f64::from))),
            ("rows", Param::Number(2.)),
        ],
    };
    let custom = Recipe {
        source: &deck,
        seed: Some(7),
        params: &[],
        ..checker
    };
    let concrete = Recipe {
        source: &wall,
        size: [128; 2],
        layers: WALL,
        seed: Some(7),
        params: &[
            ("cement", Param::Vector(&[0.70, 0.665, 0.605])),
            ("contrast", Param::Number(0.15)),
            ("pits", Param::Number(0.08)),
            ("scale", Param::Number(4.)),
            ("shadow", Param::Vector(&[0.11, 0.09, 0.075])),
        ],
    };
    let band = Recipe {
        source: BANDS,
        seed: Some(0),
        ..custom
    };
    let split = std::array::from_fn::<_, 16, _>(|i| {
        row(
            i as u8,
            Recipe {
                size: [256, 16],
                seed: Some(i as u32 * 16),
                ..band
            },
        )
    });
    let mut pair = std::array::from_fn::<_, 16, _>(|i| {
        row(
            i as u8,
            Recipe {
                layers: &[Slot::Base, Slot::Emissive],
                seed: Some(i as u32),
                ..band
            },
        )
    });
    let shared = std::array::from_fn::<_, 16, _>(|_| row(0, band));
    let run = |name, recipe| measure(name, &[row(0, recipe)], None);
    let one = Recipe {
        size: [1; 2],
        ..band
    };
    let simple = Recipe {
        source: &tiles,
        ..checker
    };
    let small = Recipe {
        size: [64; 2],
        ..concrete
    };
    run("one", one);
    assert_eq!(run("rows", checker), run("tiles", simple));
    run("deck", custom);
    run("wall64", small);
    run("wall", concrete);
    assert_eq!(run("band", band), measure("split", &split, None));
    measure("aliases", &shared, None);
    let pixels = measure("eight", &pair, None);
    // Try the proposed record size without changing the work in the function.
    let padded = format!("{BANDS:<4096}");
    assert_eq!(padded.len(), 4096);
    for job in &mut pair {
        job.recipe.source = &padded;
    }
    assert_eq!(pixels, measure("padded", &pair, None));
    let mix = |n| {
        let stone = Recipe {
            size: [n; 2],
            ..concrete
        };
        [
            row(0, checker),
            row(1, custom),
            row(2, stone),
            row(2, stone),
        ]
    };
    let mixed = mix(128);
    assert_eq!(
        measure("mixed", &mixed, None),
        measure("overlap", &mixed, Some(&row(0, band)))
    );

    // Check headroom at the chosen allowance. Reserve the proposed fixed
    // startup weights up front for these known source and invocation counts.
    // Production metering belongs to Player admission.
    let launch = |sources: u32, vms: u32| Limits {
        work: 25_000_000 - 250_000 * sources - 8_192 * vms,
        heap: 16 << 20,
        ..TRIAL
    };
    for (name, n) in [("mix144", 144), ("mix176", 176), ("mix192", 192)] {
        measure_with(launch(3, 3), name, &mix(n), None);
    }
    let other = Recipe {
        seed: Some(8),
        ..concrete
    };
    measure_with(
        launch(1, 2),
        "pair128",
        &[row(0, concrete), row(1, other)],
        None,
    );
    let large = Recipe {
        size: [256; 2],
        ..concrete
    };
    measure_with(launch(1, 1), "wall256", &[row(0, large)], None);
    let fill = Recipe {
        source: "return function(j) buffer.fill(j.layers.base,0,127) buffer.fill(j.layers.orm,0,211) buffer.fill(j.layers.normal,0,176) end",
        size: [1024; 2],
        layers: WALL,
        ..band
    };
    measure_with(launch(1, 1), "broad", &[row(0, fill)], None);
}
