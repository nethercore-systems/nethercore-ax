//! Run the public examples through the generation entry, including the
//! isolated compiler, host-selected grants and cumulative work.
use super::{codec, modules};
use crate::{
    cartridge::{
        budget::{Budgets, Pool},
        generation::{self, Failure, Limits, Load, Param, Problem, Recipe, Record, Slot},
    },
    game::Game,
    host::{FIXTURE_WATCHDOG, HostVm},
};
use mlua::{Function, Result};
use sha2::{Digest, Sha256};
use std::path::Path;

mod calibration;

// Local probe allowances for the single-recipe tests.
const HEAP: usize = 8 << 20;
const WORK: u32 = 8_000_000;

fn link(root: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("authoring/textures");
    modules::link_entry(
        &path,
        root,
        "--@module texture 1",
        Game::COMPILER_INPUT,
        None,
    )
    .unwrap()
    .0
}

const LIGHT: [u8; 4] = [255, 0, 188, 0];
const DARK: [u8; 4] = [10, 11, 128, 255];

fn generator(pools: &Budgets, work: u32) -> Load<'_> {
    Load::new(
        pools,
        Limits {
            records: 1,
            work,
            heap: HEAP,
            watchdog: FIXTURE_WATCHDOG,
        },
        Default::default(),
    )
}

fn draw(source: &str, size: [u32; 2], work: u32) -> std::result::Result<Vec<u8>, Failure> {
    generate(source, size, None, work)
}

fn generate(
    source: &str,
    size: [u32; 2],
    seed: Option<u32>,
    work: u32,
) -> std::result::Result<Vec<u8>, Failure> {
    crate::ax_compile_worker();
    let pools = Budgets::new(32 << 20);
    let mut load = generator(&pools, work);
    let params = [
        ("columns", Param::Number(2.0)),
        ("dark", Param::Vector(&DARK.map(f64::from))),
        ("light", Param::Vector(&LIGHT.map(f64::from))),
        ("rows", Param::Number(2.0)),
    ];
    let recipe = Recipe {
        source,
        size,
        seed,
        params: if seed.is_some() { &[] } else { &params },
        layers: &[Slot::Base],
    };
    let start = std::time::Instant::now();
    let result = load.generate(&[Record {
        identity: [0; 32],
        recipe,
    }]);
    assert_eq!(pools.usage(Pool::Temporary).live, 0);
    let elapsed = start.elapsed();
    let batch = result?;
    let output = batch.layer(0, Slot::Base).unwrap().to_vec();
    drop(batch);
    assert_eq!(pools.usage(Pool::Resident).live, 0);
    assert_eq!(pools.usage(Pool::PlannedGraphics).live, 0);
    eprintln!(
        "{size:?}: {elapsed:?}, {} work, {} peak host scratch, {} including compiler ceiling",
        load.work(),
        pools.usage(Pool::Temporary).peak,
        load.scratch_envelope()
    );
    Ok(output)
}

#[test]
fn linked_and_direct_textures() -> std::result::Result<(), Failure> {
    let (tiles, rows) = (link("tiles"), link("rows"));
    for s in [&tiles, &rows] {
        let actual = draw(s, [2, 2], 1000)?;
        assert_eq!(actual, [LIGHT, DARK, DARK, LIGHT].as_flattened());
        // At u=0.5 the pixel already belongs to the next cell.
        assert_eq!(
            draw(s, [3, 2], 1000)?,
            [LIGHT, DARK, DARK, DARK, LIGHT, LIGHT].as_flattened()
        );
        let reversed = s
            .replace("= 0, height - 1 do", "= height - 1, 0, -1 do")
            .replace("= 0, width - 1 do", "= width - 1, 0, -1 do");
        assert_ne!(s, &reversed);
        assert_eq!(draw(&reversed, [2, 2], 1000)?, actual);
    }
    let fast = draw(&rows, [512, 512], WORK)?;
    let simple = draw(&tiles, [512, 512], WORK)?;
    assert_eq!(fast, simple);
    // Replacing a transitive module invalidates qualification even if it
    // still links. A deliberate phase shift must fail the original vector.
    let changed = tiles.replace("x % 2 == y % 2", "x % 2 ~= y % 2");
    assert_ne!(Sha256::digest(&tiles), Sha256::digest(&changed));
    let actual = draw(&changed, [2, 2], 1000)?;
    assert_eq!(actual, [DARK, LIGHT, LIGHT, DARK].as_flattened());
    assert_ne!(actual, [LIGHT, DARK, DARK, LIGHT].as_flattened());

    let deck = link("deck");
    let pixels = generate(&deck, [512, 512], Some(7), WORK)?;
    assert_eq!(
        format!("{:x}", Sha256::digest(&pixels)),
        "93f83be140226af93a0c6a65e375bc115aad5cb97c05044467cd4c37b90157fb"
    );
    assert_ne!(
        generate(&deck, [8, 8], Some(8), 10000)?,
        generate(&deck, [8, 8], Some(7), 10000)?
    );
    for bytes in [
        tiles.as_bytes(),
        rows.as_bytes(),
        &fast,
        deck.as_bytes(),
        &pixels,
    ] {
        let mut section = Vec::new();
        codec::section(&mut section, bytes).unwrap();
        eprintln!("{} bytes in {} framed bytes", bytes.len(), section.len());
    }
    Ok(())
}

#[test]
fn cell_samples() -> Result<()> {
    HostVm::new(HEAP, WORK, FIXTURE_WATCHDOG)?.run(|lua| {
        let white = lua
            .load(link("white"))
            .set_environment(generation::texture_environment(lua)?)
            .eval::<Function>()?;
        // Independent integer reference, reducing each step with & 0xffff_ffff.
        let vectors: &[(i32, i32, u32, u32)] = &[
            (0, 0, 0, 3813531189),
            (0, 0, 1, 2458123913),
            (-1, 2, 7, 897433715),
            (-1, 2, 8, 1634541826),
            (-2147483648, 2147483647, 4294967295, 3452118492),
            (2147483647, -2147483648, 0, 1895540611),
            (-2147483648, -2147483648, 1, 1282768522),
            (2147483647, 2147483647, 4294967295, 1885696259),
        ];
        for &(x, y, seed, word) in vectors {
            assert_eq!(
                white.call::<f64>((x, y, seed))?,
                f64::from(word) / 4294967296.
            );
        }
        for args in [
            (0.5, 0., 0.),
            (0., -2147483649., 0.),
            (2147483648., 0., 0.),
            (0., 0., -1.),
            (0., 0., 4294967296.),
            (f64::NAN, 0., 0.),
            (0., f64::INFINITY, 0.),
        ] {
            assert!(white.call::<f64>(args).is_err());
        }
        assert!(white.call::<f64>(("0", 0, 0)).is_err());
        let byte = |x, y, s| -> Result<u8> {
            let v = white.call::<f64>((x, y, s))?;
            assert!((0.0..1.0).contains(&v));
            Ok((v * 256.) as u8)
        };
        let mut levels = [0; 256];
        let mut changes = [false; 256];
        let mut tile = [[0; 64]; 64];
        for (j, row) in tile.iter_mut().enumerate() {
            for (i, pixel) in row.iter_mut().enumerate() {
                let (x, y) = (i as i32 - 32, j as i32 - 32);
                *pixel = byte(x, y, 7)?;
                levels[*pixel as usize] += 1;
                changes[pixel.wrapping_sub(byte(x, y, 8)?) as usize] = true;
            }
            assert!(row.iter().any(|p| *p != row[0]));
        }
        assert!((0..64).all(|i| tile.iter().any(|row| row[i] != tile[0][i])));
        assert!(levels.iter().all(|n| *n > 0));
        assert!(changes.iter().all(|&hit| hit));
        Ok(())
    })
}

#[test]
fn enamel() -> std::result::Result<(), Failure> {
    crate::ax_compile_worker();
    let source = link("speckle");
    let paint = |source: &str, seed| {
        let pools = Budgets::new(32 << 20);
        let mut load = generator(&pools, WORK);
        let recipe = Recipe {
            source,
            seed: Some(seed),
            size: [128, 128],
            params: &[
                ("cell", Param::Number(2.)),
                ("coverage", Param::Number(0.125)),
            ],
            layers: &[Slot::Base, Slot::Orm],
        };
        let batch = load.generate(&[Record {
            identity: [0; 32],
            recipe,
        }])?;
        Ok::<_, Failure>(
            [Slot::Base, Slot::Orm]
                .map(|slot| format!("{:x}", Sha256::digest(batch.layer(0, slot).unwrap()))),
        )
    };
    let a = paint(&source, 7)?;
    assert_eq!(
        a,
        [
            "b7f4b053d790191a567def159b5317729441468e8d5c1ced84e21e0e4c21be97",
            "30fb042f215c9ba6b1fc7ced2196ad4e0bb6600f7bb98bc1203c8daaba69ab3a"
        ]
    );
    assert_eq!(
        paint(&source, 8)?,
        [
            "372e87e7390c106e7115e831e7ff5c57c77b33765cc746de5ef62cb59c507070",
            "17a9e56675aa33f9c508dc16cc43423e89434fc68d072f245706355dc6bf9f32"
        ]
    );
    let back = source
        .replace("= 0, height - 1 do", "= height - 1, 0, -1 do")
        .replace("= 0, width - 1 do", "= width - 1, 0, -1 do");
    assert_ne!(back, source);
    assert_eq!(paint(&back, 7)?, a);
    assert_ne!(paint(&source.replace("738563", "738569"), 7)?, a);
    Ok(())
}

#[test]
fn bounds_and_recovery() -> std::result::Result<(), Failure> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("authoring/textures");
    for role in ["--@module texture 2", "--@module game 1"] {
        let err = modules::link_entry(&path, "tiles", role, Game::COMPILER_INPUT, None)
            .err()
            .unwrap();
        assert!(err.contains(role), "{err}");
    }
    let rows = link("rows");
    let err = draw(&rows, [512, 512], 100).unwrap_err();
    assert!(
        matches!(
            err.problem,
            Problem::Limit {
                counter: "work",
                ..
            }
        ),
        "{err:?}"
    );
    let memory = draw(&rows, [2048, 2048], WORK).unwrap_err();
    assert_eq!(
        memory.problem,
        Problem::Limit {
            counter: "VM heap",
            used: 0,
            requested: 16 << 20,
            limit: HEAP
        }
    );
    assert_eq!(memory.contributor, "layers");
    let dynamic = draw(
        "return function() buffer.create(16777216) end",
        [2, 2],
        WORK,
    )
    .unwrap_err();
    assert_eq!(dynamic.contributor, "buffer.create");
    assert!(
        matches!(dynamic.problem, Problem::Limit{counter:"VM heap",used,requested:16_777_216,limit:HEAP} if used>0 && used<HEAP),
        "{dynamic:?}"
    );
    for bad in [[0, 1], [1, 0], [u32::MAX, u32::MAX]] {
        assert!(draw(&rows, bad, 100).is_err());
    }
    for body in [
        "job.width = 1",
        "job.layers.base = nil",
        "job.params.dark[1] = 0",
        "buffer.writeu8(job.layers.base, 24, 17)",
        "buffer.create(-1)",
        "buffer.writeu8(job.layers.base, 0.5, 17)",
        "buffer.writeu32(job.layers.base, 0.5, 17)",
        "buffer.writeu8(job.layers.base, 0, 0/0)",
        "buffer.writeu32(job.layers.base, 0, 1/0)",
        "buffer.fill(job.layers.base, 0, 1e30)",
        "return 'pixels'",
        "ax.input(1)",
        "project.list()",
        "project.read('ax.toml')",
        "math.random()",
        "os.clock()",
        "require('other')",
    ] {
        let source = format!("return function(job) {body} end");
        assert!(
            matches!(
                draw(&source, [3, 2], 10_000),
                Err(Failure {
                    problem: Problem::Script(_),
                    ..
                })
            ),
            "{body}"
        );
    }
    let white = "return function(j) buffer.fill(j.layers.base, 0, -1) end";
    assert_eq!(draw(white, [3, 2], 100)?, vec![255; 24]);
    Ok(())
}

#[test]
fn pure_samples() -> Result<()> {
    let sample = link("sample");
    let solid = link("solid");
    HostVm::new(HEAP, 10_000, FIXTURE_WATCHDOG)?.run(|lua| {
        let env = generation::texture_environment(lua)?;
        let load = |s: &str| lua.load(s).set_environment(env.clone()).eval::<Function>();
        let checker = load(&sample)?;
        // In texel units this falls exactly on the edge of cell 15.
        let scaled = checker.call::<Function>((22, 22, true, 33, 33))?;
        for x in [-33., 0., 33.] {
            for y in [-33., 0., 33.] {
                assert_eq!(scaled.call::<u8>((22.5 + x, 0.5 + y))?, 1);
                assert_eq!(scaled.call::<u8>((22.5 + x, 22.5 + y))?, 0);
            }
        }
        assert!(checker.call::<Function>((2, 2, true, 0, 1)).is_err());
        let at = checker.call::<Function>((2, 2, true))?;
        for (u, v, expected) in [
            (0.25, 0.25, 0),
            (0.75, 0.25, 1),
            (0.25, 0.75, 1),
            (0.75, 0.75, 0),
            (0.5, 0.0, 1),
            (-0.01, 0.0, 1),
            // Combining cell indices first would lose the low bit of the smaller one.
            (2_f64.powi(52), 0.5, 1),
        ] {
            assert_eq!(at.call::<u8>((u, v))?, expected);
        }
        // An independent caller uses the same sampler without the renderer.
        let row = load("return function(at) return 10*at(0.25, 0.75)+at(0.75, 0.75) end")?;
        assert_eq!(row.call::<u8>(at.clone())?, 10);
        for n in [0., 2.5, 257., f64::NAN, f64::INFINITY] {
            assert!(checker.call::<Function>((n, 1)).is_err());
        }
        assert!(checker.call::<Function>((3, 2, true)).is_err());
        checker.call::<Function>((3, 2, false))?;
        for u in [f64::NAN, f64::INFINITY, f64::MAX] {
            assert!(at.call::<u8>((u, 0)).is_err());
        }

        assert!(at.call::<f64>((f64::MAX / 2., f64::MAX / 2.)).is_err());

        let color = load(&solid)?;
        assert!(color.call::<Function>((1., 0., 1.01, 0.)).is_err());
        assert!(color.call::<Function>((1., 0., f64::NAN, 0.)).is_err());
        assert!(color.call::<Function>((0., 0., 0.)).is_err());
        assert!(color.call::<Function>((0., 0., 0., 0., 0.)).is_err());
        let sparse = lua.create_sequence_from([1., 0., 0.5, 0.])?;
        sparse.raw_set(6, 0.)?;
        assert!(color.call::<Function>(sparse).is_err());
        let fill = color.call::<Function>((1., 0., 0.5, 0.))?;
        for i in (0..6).chain((0..6).rev()) {
            let uv = ((f64::from(i % 3) + 0.5) / 3., (f64::from(i / 3) + 0.5) / 2.);
            assert_eq!(fill.call::<(f64, f64, f64, f64)>(uv)?, (1., 0., 0.5, 0.));
        }
        Ok(())
    })
}

fn module_samples(name: &str, checks: &str, invalid: &[&str]) -> Result<()> {
    HostVm::new(HEAP, 50_000, FIXTURE_WATCHDOG)?.run(|lua| {
        let env = generation::texture_environment(lua)?;
        let module = lua
            .load(link(name))
            .set_environment(env.clone())
            .eval::<mlua::Table>()?;
        lua.load(checks)
            .set_environment(env.clone())
            .call::<()>(module.clone())?;
        for case in invalid {
            let f = lua
                .load(format!("local p = ...; return p.{case}"))
                .set_environment(env.clone())
                .into_function()?;
            assert!(f.call::<()>(module.clone()).is_err(), "{name}.{case}");
        }
        Ok(())
    })
}

#[test]
fn pattern_samples() -> Result<()> {
    module_samples(
        "pattern",
        r#"
local p = ...
local function pair(x, y, u, v)
    assert(x == u and y == v)
end
local identity = p.transform(1, 1, 0, 0, 0)
pair(1e-30, -2, identity(1e-30, -2))
local turn = p.transform(1, 1, 1, 0, 0)
pair(0.125, 0.75, turn(turn(turn(turn(0.125, 0.75)))))
pair(0.5, 1.5, p.transform(2, 1, 1, 0, 0)(1, 0.5))
pair(1.5, -0.5, p.transform(2, 1, 1, 1, -2)(1, 0.5))
pair(-0.5, 0.5, p.transform(2, 1, 2, 0, 0)(1, 0.5))
pair(0.5, -0.5, p.transform(2, 1, 3, 0, 0)(1, 0.5))

local grid = p.grid(4, 0.125, 2)
for i = -1, 1 do
    assert(grid(i, 0.25) == 2 and grid(0.25, i) == 2)
    assert(grid(i - 1/64, 0.125) == 2 and grid(i + 1/64, 0.125) == 2)
    assert(grid(i + 0.25, 0.125) == 1 and grid(i + 0.28125, 0.125) == 0)
end
assert(p.grid(4, 0, 1)(0, 0) == 0)
assert(p.grid(1, 1e-20, 1)(-1e-20, 0.25) == 0)
assert(p.grid(1, 0.25, 1)(4503599627370497, 0.5) == 2)

local bars = p.stripes(2, 1, 0.5, 0)
assert(bars(0.25, 0) == 0 and bars(0, 0) == 1)
assert(bars(-0.125, 0) == 0 and bars(2.125, -1) == 1)
assert(p.stripes(-1, 1, 0.5, 1)(0.25, 0.5) == 1)
assert(p.stripes(1, -1, 0, 0)(0, 0) == 0)
assert(p.stripes(1, -1, 1, 0)(-1e-20, 0) == 1)
assert(p.stripes(1, 1, 0.5, 0.25)(4503599627370496, 0.25) == 0)

-- The same texel at a duty boundary on both sides of the origin.
local edge = p.stripes(1, 0, 0.225, 0.1)
for i = -2, 1 do assert(edge(i + 0.125, 0) == 0) end
-- The quarter remains representable here, but not after multiplying by 3.
local lines, bands = p.grid(3, 0.125, 3), p.stripes(0, 3, 0.5, 0)
for i = -1, 1 do
    local x = i*1125899906842624 + 0.25
    assert(lines(x, 0.5) == 0 and lines(0.5, -x) == 0)
    assert(bands(0, x) == 0 and bands(0, -x) == 1)
end

local ramp = p.linear(0, 0, 1, 0)
assert(ramp(0.5, 1) == 0.5 and ramp(-1, 0) == 0 and ramp(2, 0) == 1)
assert(p.linear(1, 0, 0, 0)(0.25, -1) == 0.75)
assert(p.linear(0, 0, 1e-200, 0)(5e-201, 0) == 0.5)
local radial = p.radial(0, 0, 1)
assert(radial(0, 0) == 0 and radial(0, -1) == 1 and radial(0.8, 0.8) == 1)
local distance = radial(0.3, 0.4)
assert(distance >= 0.5 - 1e-12 and distance <= 0.5 + 1e-12)
"#,
        &[
            "transform(1,1,0,0)",
            "transform(0,1,0,0,0)",
            "transform(1,257,0,0,0)",
            "transform(1,1,0.5,0,0)",
            "transform(1,1,4,0,0)",
            "transform(1,1,0,-257,0)",
            "transform(256,1,1,0,0)(1e308,0)",
            "grid(4,0.1,3)",
            "grid(4,0.1,0)",
            "grid(4,0.1,2,0)",
            "grid(4,0.5,2)",
            "grid(2.5,0,1)",
            "grid(4,0,1)(1e308,0)",
            "grid(4,0,1)(1,2,3)",
            "stripes(0,0,1,0)",
            "stripes(0,-257,0.5,0)",
            "stripes(-256,1.5,1,0)",
            "stripes(1,0,1.1,0)",
            "stripes(1,1,1,-0.1)",
            "stripes(1,1,1,0)(1e308,1e308)",
            "linear(1,1,1,1)",
            "linear(-1e308,0,1e308,0)",
            "linear(0,0,1,0)(0/0,1)",
            "radial(1,1,0)",
            "radial(0,1,1/0)",
            "radial(0,0,1)({})",
            "radial(0,0,1)(1/0,0)",
        ],
    )
}

#[test]
fn noise_samples() -> Result<()> {
    module_samples(
        "noise",
        r#"
local n = ...
local function near(x, y)
    assert(x - y < 2e-14 and y - x < 2e-14)
end

-- Independent integer samples, each divided by 2^32.
local value = n.value(7)
assert(value(-1,0) == 2670375079/4294967296)
near(value(-0.5,0), (2670375079 + 1773460698)/8589934592)
near(value(0.5,0.5), (1773460698 + 866027650 + 87922323 + 4224358809)/17179869184)
local periodic = n.value(7,4,3)
near(periodic(-0.25,1), (5*3335592011 + 27*87922323)/(32*4294967296))
assert(periodic(-0.25,1) == periodic(3.75,4))
assert(n.value(7,1,1)(-3.125,4.625) == 1773460698/4294967296)
assert(n.gradient(7)(-1,2) == 0)
assert(n.gradient(7)(0.5,0) == -0.25 and n.gradient(8)(0.5,0) == 0.25)

-- Diff the two sides of each seam separately. A repeated edge can still kink.
local function seam(f, x, y)
    local h = 1/262144
    local function at(t)
        return f(if x == 0 then 0.375 else t, if y == 0 then 0.375 else t)
    end
    local length = x + y
    near(at(-0.125), at(length-0.125))
    near(at(0), at(length))
    local jump = (at(h)-at(0))/h - (at(length)-at(length-h))/h
    assert(jump > -1e-5 and jump < 1e-5)
end
local function edges(x, y)
    local function check(f)
        seam(f, x, 0)
        seam(f, 0, y)
    end
    check(n.value(7,x,y))
    check(n.gradient(7,x,y))
    check(n.cell(7,1,x,y))
end
edges(4,3)
edges(1,1)

local function hit(f, x, y, want, a, b)
    local distance, i, j = f(x,y)
    near(distance, want)
    assert(i == a and j == b)
end
local centres = n.cell(7,0)
hit(centres, 1, 0.5, 0.5, 0, 0)
hit(centres, 0, 0, math.sqrt(0.5), -1, -1)
hit(centres, -0.5, 0.5, 0, -1, 0)
-- Exhaustive independent 9 by 9 search with full jitter.
hit(n.cell(7,1), -0.001, -0.005, 0.10320897061719272, -1, -1)
hit(n.cell(7,1,4,3), -1.125, -0.875, 0.7018617914821005, -2, -2)

local calls = 0
local function ramp(x)
    calls += 1
    return x
end
near(n.fbm(ramp,2,0.5)(0.25,0), 1/3)
assert(n.fbm(ramp,6,0)(0.25,0) == 0.25 and n.fbm(ramp,1,1)(0.25,0) == 0.25)
assert(calls == 2+6+1)
assert(n.fbm(function() return 0.75 end,6,0.5)(0,0) == 0.75)
local x, y = n.warp(0,1,-1,0.5,0.25)
assert(x == -0.25 and y == 1.125)
local function displaced(x, y, a)
    return n.warp(x, y, 2*periodic(4*x,3*y)-1, 0.5, a)
end
local u, v = displaced(0.25,-0.5,0)
assert(u == 0.25 and v == -0.5)
u,v = displaced(0.25,-0.5,1)
x,y = displaced(1.25,0.5,1)
near(u+1,x)
near(v+1,y)
"#,
        &[
            "value(-1)",
            "value(1.5)",
            "value(4294967296)",
            "value(7,2)",
            "value(7,0,3)",
            "value(7,1,2.5)",
            "value(7,2,257)",
            "value(7)(0/0,1)",
            "value(7)(1,2,3)",
            "value(7)(1,2147483647)",
            "gradient(7)(-2147483649,0)",
            "cell(7,1.1)",
            "cell(7,1)(0,-2147483647)",
            "cell(7,1)(2147483646,0)",
            "fbm(p.value(7),7,0.5)",
            "fbm(p.value(7),1.5,0)",
            "fbm(p.value(7),2,-0.1)",
            "fbm(p.value(7),2,0.5)(1073741823.5,0)",
            "fbm(function() return 1 end,2,1)(0,1e308)",
            "fbm(function() return 1,2 end,2,0)(0,1)",
            "warp(0,1,1,1,2)",
            "warp(0,1,1,-2,1)",
            "warp(1/0,1,1,1,1)",
        ],
    )
}

#[test]
fn noise_channels() -> std::result::Result<(), Failure> {
    let panel = r#"
return function(job)
    local seed = job.seed
    local value = noise.value(seed, 4, 3)
    local gx = noise.gradient(seed, 4, 3)
    local gy = noise.gradient((seed + 1) % 4294967296, 4, 3)
    local cells = noise.cell(seed, 1, 4, 3)
    local rough = noise.fbm(value, 3, 0.5)
    local function byte(x)
        return if x > 1 then 255 elseif x < 0 then 0 else math.floor(x*255+0.5)
    end
    local pixels = job.layers.base
    local w, h = job.width, job.height
    for i = 0, w*h-1 do
        local u, v = (i%w+.5)/w, (math.floor(i/w)+.5)/h
        local x, y = 4*u, 3*v
        local dx, dy = gx(x,y), gy(x,y)
        local a, b = noise.warp(u,v,dx,dy,.25)
        local f = cells(x,y)
        buffer.writeu8(pixels,4*i,byte(value(x,y)))
        buffer.writeu8(pixels,4*i+1,byte(.5+.5*dx))
        buffer.writeu8(pixels,4*i+2,byte(f))
        buffer.writeu8(pixels,4*i+3,byte(rough(4*a,3*b)))
    end
end
"#;
    let source = format!(
        "local noise = (function()\n{}\nend)()\n{panel}",
        link("noise")
    );
    // Red is periodic value, green gradient, blue nearest feature and alpha
    // the warped mean. Expected bytes use integer lattice words, weighted
    // corner sums, a 9x9 search and a separately normalized octave sum.
    let image = generate(&source, [16, 8], Some(7), WORK)?;
    assert_eq!(&image[..8], &[95, 149, 154, 118, 88, 126, 162, 122]);
    assert_eq!(
        format!("{:x}", Sha256::digest(&image)),
        "65238e3979950f70f863660df47260aec95fb6f1f61cd7df36684e51ad82a137"
    );
    for (octaves, digest) in [
        (
            1,
            "ed0dc32a54a4b9aa6654d6fd940ff04ba8b34b5ffd95f5e178cb60f042fc1ffa",
        ),
        (
            6,
            "a17d64c312868d26d1637406a07050f518ecdd5738159e27d482f7ed0246710d",
        ),
    ] {
        let changed = source.replace("fbm(value, 3,", &format!("fbm(value, {octaves},"));
        let other = generate(&changed, [16, 8], Some(7), WORK)?;
        assert_eq!(format!("{:x}", Sha256::digest(&other)), digest);
    }
    let reverse = source.replace("i = 0, w*h-1 do", "i = w*h-1, 0, -1 do");
    assert_ne!(source, reverse);
    assert_eq!(generate(&reverse, [16, 8], Some(7), WORK)?, image);
    Ok(())
}

#[test]
fn pattern_channels() -> std::result::Result<(), Failure> {
    let sample = r#"
local uv = pattern.transform(0.75, 1.25, 1, -0.375, 0.25)
local lines = pattern.grid(4, 3/16, 2)
local bars = pattern.stripes(-2, 1, 3/8, 1/8)
local slope = pattern.linear(-0.5, 0.25, 0.75, 1)
local distance = pattern.radial(0.25, 0.75, 0.75)

return function(job)
    local w, h, output = job.width, job.height, job.layers.base
    for y = 0, h - 1 do
        for x = 0, w - 1 do
            local u, v = uv((x + 0.5) / w, (y + 0.5) / h)
            local i = 4 * (y*w + x)
            buffer.writeu8(output, i, 127 * lines(u, v))
            buffer.writeu8(output, i + 1, 255 * bars(u, v))
            buffer.writeu8(output, i + 2, math.floor(slope(u, v)*255 + 0.5))
            buffer.writeu8(output, i + 3, math.floor(distance(u, v)*255 + 0.5))
        end
    end
end
"#;
    let code = format!(
        "local pattern = (function()\n{}\nend)()\n{sample}",
        link("pattern")
    );
    // 8×4, evaluated independently with rational texel centres and squared
    // distance comparisons against half-byte thresholds. No rounding ties.
    let bytes = draw(&code, [8, 4], WORK)?;
    assert_eq!(
        format!("{:x}", Sha256::digest(&bytes)),
        "c82516f05f3be4384b1bf130558c86d63570eaccac22a1e66962334b3120db6a"
    );
    let reverse = code
        .replace("= 0, w - 1 do", "= w - 1, 0, -1 do")
        .replace("= 0, h - 1 do", "= h - 1, 0, -1 do");
    assert_ne!(code, reverse);
    assert_eq!(draw(&reverse, [8, 4], WORK)?, bytes);
    Ok(())
}

#[test]
fn paint_samples() -> Result<()> {
    HostVm::new(HEAP, 50_000, FIXTURE_WATCHDOG)?.run(|lua| {
        let env = generation::texture_environment(lua)?;
        let module = |name| lua.load(link(name)).set_environment(env.clone()).eval::<mlua::Value>();
        let args = (module("solid")?, module("blend")?, module("paint")?, module("relief")?);
        let run = |s: &str| lua.load(format!("local solid, blend, paint, relief = ...\n{s}"))
            .set_environment(env.clone()).call::<()>(args.clone());
        run(r#"
            local mix, step, smooth = blend.mix, blend.step, blend.smooth
            assert(mix(2,6,0.25)==3 and mix(2,6,-0.5)==2 and mix(2,6,2)==6)
            assert(step(0,0)==1 and step(0,-1)==0 and step(0,1)==1)
            assert(smooth(0,1,0.25)==0.15625 and smooth(0,1,0.5)==0.5)
            assert(smooth(0,1,-1)==0 and smooth(0,1,2)==1)
            local curve = blend.smoothRange(-1,3)
            for x=-2,4 do assert(curve(x)==smooth(-1,3,x)) end
            local red, green, blue = solid(1,0,0,0), solid(0,1,0,0.5), solid(0,0,1,1)
            local a,b,c,d = mix(red,green,0.25)
            assert(a==0.75 and b==0.25 and c==0 and d==0.125)
            local ramp = blend.ramp(2,red,4,green,8,blue)
            local xs = {1,2,2.5,3,4,7,8,10}
            local colors = {0xff,0xff,0x200089e1,0x4000bcbc,0x8000ff00,0xdfe18900,0xffff0000,0xffff0000}
            for i=1,8 do assert(paint.color(ramp(xs[i]))==colors[i]) end
            a,b,c,d = blend.ramp(2,solid(0,0,0,1),6,solid(1,1,1,1))(3)
            assert(a==0.25 and b==a and c==a and d==1)
            assert(paint.color(1,0,0,0.5)==0x800000ff and paint.color(0.5,0.5,0.5,1)==0xffbcbcbc)
            assert(paint.orm(0.25,0.5,0.75)==0xffbf8040)
            assert(paint.normal(0,0,1)==0xffff8080)
            assert(paint.normal(1.7e-162,0,0)==0xff8080ff)
            assert(paint.normal(0,-1e-300,0)==0xff800080)
            assert(paint.normal(3e-240,0,-2e-240)==paint.normal(3,0,-2))
            local function u(x,y) return x end
            local function v(x,y) return y end
            local function mirror(x,y) return 1-x end
            local function skew(x,y) return (x+2*y)/3 end
            local function normal(w,h,f,x,y,edge)
                return paint.normal(relief(w,h,f,1,edge)(x,y))
            end
            assert(normal(4,3,u,0,0,"clamp")==0xfff28046 and normal(4,3,u,0,0,"wrap")==0xffda80da)
            assert(normal(4,3,u,1,0,"clamp")==0xffda8025)
            assert(normal(4,3,mirror,0,0,"clamp")==0xfff280b9 and normal(4,3,mirror,0,0,"wrap")==0xffda8025)
            assert(normal(3,4,v,0,0,"clamp")==0xfff24680 and normal(3,4,v,0,0,"wrap")==0xffdada80)
            assert(normal(1,4,v,0,1,"wrap")==0xffda2580 and normal(1,1,v,0,0,"wrap")==0xffff8080)
            assert(normal(3,5,skew,1,2,"clamp")==0xffe63b5d)
            local flat = relief(3,2,function() return 0.25 end,8,"clamp")
            assert(paint.normal(flat(0,0))==0xffff8080)
            local nx,ny,nz = paint.direction(relief(4,3,u,1,"wrap")(1,1))
            assert(nx==-nz and ny==0 and nz>0.70710678118654 and nz<0.70710678118655)
        "#)?;
        for case in [
            "blend.mix(1,solid(0,0,0,1),0.5)", "blend.mix(1,2,0/0)", "blend.mix(-1e308,1e308,0.5)",
            "blend.mix(solid(1,1,1,1),function() return 1,1,1,1,0 end,0.5)",
            "blend.mix(function() return 2,0,0,0 end,solid(0,0,0,0),0.5)",
            "blend.smooth(1,1,0)", "blend.smooth(1,-1,0)", "blend.smooth(-1e308,1e308,0)",
            "blend.smooth(0,'1',0)", "blend.smooth(-1/0,1,0)", "blend.smooth(0,1,0/0)",
            "blend.smoothRange(1,1)", "blend.smoothRange(-1e308,1e308)", "blend.smoothRange(0,1)(0/0)",
            "blend.step(0,1/0)", "blend.ramp(0,solid(0,0,0,1),0,solid(1,1,1,1))",
            "blend.ramp(0,solid(1,1,1,1),1,function() return 1 end)",
            "paint.color(0,0,0)", "paint.orm(0,1,2)", "paint.normal(0,0,0)",
            "paint.normal(1e308,1,0)", "paint.normal(0/0,1,0)",
            "relief(4,2,function() return 2 end,1,'wrap')(1,1)",
            "relief(4,2,function() return 0 end,1,'clamp')(4,1)",
            "relief(3,2,solid(0,0,0,1),1,'clamp')(0,0)",
            "relief(2,2,solid(0,0,0,1),9,'wrap')",
            "relief(2,2,solid(0,0,0,1),1,'other')",
        ] {
            assert!(matches!(run(case), Err(mlua::Error::RuntimeError(_))),"{case}");
        }
        Ok(())
    })
}

#[test]
fn plate() -> std::result::Result<(), Failure> {
    crate::ax_compile_worker();
    let source = link("plate");
    let reverse = source
        .replace("= 0, w - 1 do", "= w - 1, 0, -1 do")
        .replace("= 0, h - 1 do", "= h - 1, 0, -1 do");
    assert_ne!(source, reverse);
    for src in [&source, &reverse] {
        let pools = Budgets::new(32 << 20);
        let mut load = generator(&pools, WORK);
        let recipe = Recipe {
            source: src,
            seed: None,
            size: [16, 16],
            params: &[("strength", Param::Number(0.06))],
            layers: &[Slot::Base, Slot::Orm, Slot::Normal, Slot::Emissive],
        };
        let output = load.generate(&[Record {
            identity: [0; 32],
            recipe,
        }])?;
        // Four texels per rib, heights 0, 25/27, 25/27, 0. At the edge
        // the normal's red changes sign relative to neutral (128).
        for i in 0..256 {
            let (x, y) = (i % 16, i / 16);
            let rgb = if matches!(x % 4, 1 | 2) { 247 } else { 39 };
            let glow = if (6..10).contains(&x) && (6..10).contains(&y) {
                255
            } else {
                0
            };
            for (slot, rgba) in [
                (Slot::Base, [rgb, 0, 0, 255]),
                (Slot::Orm, [255, 128, 64, 255]),
                (
                    Slot::Normal,
                    [if x % 4 < 2 { 76 } else { 179 }, 128, 244, 255],
                ),
                (Slot::Emissive, [0, glow, 0, 255]),
            ] {
                assert_eq!(
                    output.layer(0, slot).unwrap()[i * 4..i * 4 + 4],
                    rgba,
                    "{x},{y} {slot:?}"
                );
            }
        }
    }
    Ok(())
}

// Supply the Winch mesh binding check from the same CPU entry as the preset.
pub(super) fn winch_flags(root: &Path, pools: &Budgets) -> generation::Batch {
    use std::fs;
    // An ordinary developer module imports the preset. No ORM requested.
    for name in ["checker", "grid", "paint", "rgba8"] {
        let path = format!("{name}.luau");
        fs::copy(Path::new("authoring/textures").join(&path), root.join(path)).unwrap();
    }
    fs::write(
        root.join("flags.luau"),
        r#"--@module texture 1
--@import pattern checker
return function(job)
    assert(job.layers.orm == nil)
    local ink = if job.seed == 1 then {255,0,0,0} else {0,255,0,128}
    pattern({width=job.width, height=job.height, layers=job.layers,
        params={cells=2, dark=ink, light={0,0,255,255}}})
end"#,
    )
    .unwrap();
    let code = modules::link_entry(
        root,
        "flags",
        "--@module texture 1",
        Game::COMPILER_INPUT,
        None,
    )
    .unwrap()
    .0;
    let mut host = Load::new(
        pools,
        Limits {
            records: 4,
            work: 1_000_000,
            heap: 2 << 20,
            watchdog: crate::host::FIXTURE_WATCHDOG,
        },
        Default::default(),
    );
    let jobs = [1u8, 2].map(|id| Record {
        identity: [id; 32],
        recipe: Recipe {
            source: &code,
            size: [2, 2],
            seed: Some(id.into()),
            params: &[],
            layers: &[Slot::Base],
        },
    });
    let batch = host.generate(&jobs).unwrap();
    assert_eq!(
        batch.layers(0).unwrap()[0].bytes.as_ptr(),
        batch.layer(0, Slot::Base).unwrap().as_ptr()
    );
    assert!(batch.layers(2).is_none());
    let resident = pools.usage(Pool::Resident).live;
    // A failed replacement after a good first job leaves that complete
    // batch available. The last byte of the second row is offset 15.
    let mut broken = jobs;
    broken[1].recipe.source = "return function(j) buffer.writeu32(j.layers.base, 13, 1) end";
    let fault = host.generate(&broken).err().unwrap();
    assert_eq!(fault.record, 1);
    assert!(matches!(fault.problem, Problem::Script(_)), "{fault:?}");
    assert_eq!(pools.usage(Pool::Resident).live, resident);
    assert_eq!(pools.usage(Pool::PlannedGraphics).live, 32);
    assert_eq!(pools.usage(Pool::Temporary).live, 0);
    batch
}

#[test]
fn diagnostic_checker() -> std::result::Result<(), Failure> {
    crate::ax_compile_worker();
    let source = link("checker");
    let reverse = source
        .replace("= 0, width - 1 do", "= width - 1, 0, -1 do")
        .replace("= 0, height - 1 do", "= height - 1, 0, -1 do");
    assert_ne!(source, reverse);
    const IVORY: [u8; 4] = [255, 255, 240, 255];
    const INK: [u8; 4] = [18, 24, 40, 255];
    let sample = |src: &str, size, cells: f64, light: &[f64], layers: &[Slot]| {
        let pools = Budgets::new(32 << 20);
        let mut host = generator(&pools, WORK);
        let params = [
            ("cells", Param::Number(cells)),
            ("dark", Param::Vector(&INK.map(f64::from))),
            ("light", Param::Vector(light)),
        ];
        let job = Recipe {
            source: src,
            size,
            params: &params,
            seed: None,
            layers,
        };
        let result = host.generate(&[Record {
            identity: [0; 32],
            recipe: job,
        }]);
        assert_eq!(pools.usage(Pool::Temporary).live, 0);
        result
    };
    let both = &[Slot::Base, Slot::Orm];
    let ivory = &IVORY.map(f64::from);
    for (n, cells) in [(2u32, 2u32), (33, 22), (128, 8), (128, 16), (128, 64)] {
        for src in [&source, &reverse] {
            let out = sample(src, [n, n], cells.into(), ivory, both)?;
            let base = out.layer(0, Slot::Base).unwrap();
            let orm = out.layer(0, Slot::Orm).unwrap();
            eprintln!(
                "checker {n}x{n}, {cells} cells: base {:x}, orm {:x}",
                Sha256::digest(base),
                Sha256::digest(orm)
            );
            let cell = |i: u32| (2 * i + 1) * cells / (2 * n);
            for i in 0..n * n {
                let start = 4 * i as usize;
                let dark = (cell(i % n) + cell(i / n)).is_multiple_of(2);
                assert_eq!(base[start..start + 4], if dark { INK } else { IVORY });
                assert_eq!(orm[start..start + 4], [255, 255, 0, 255]);
            }
        }
    }
    let tiny = sample(&source, [2, 2], 2., ivory, &[Slot::Base])?;
    assert_eq!(
        tiny.layer(0, Slot::Base).unwrap(),
        [INK, IVORY, IVORY, INK].as_flattened()
    );
    assert!(tiny.layer(0, Slot::Orm).is_none());
    for (size, cells, color) in [
        ([2, 2], 0., ivory.as_slice()),
        ([2, 2], 3., ivory),
        ([2, 2], 66., ivory),
        ([2, 1], 2., ivory),
        ([2, 2], 2., &ivory[..3]),
        ([2, 2], 2., &[1., 2., 3., 256.]),
    ] {
        assert!(sample(&source, size, cells, color, both).is_err());
    }
    Ok(())
}

// Use the same settings and dependencies that an author copies into a project.
fn preset(name: &str, imports: &[&str]) -> (tempfile::TempDir, String) {
    crate::ax_compile_worker();
    let root = Path::new("authoring/textures");
    let temp = tempfile::tempdir().unwrap();
    for module in std::iter::once(name).chain(imports.iter().copied()) {
        let file = format!("{module}.luau");
        std::fs::copy(root.join(&file), temp.path().join(file)).unwrap();
    }
    let settings = std::fs::read_to_string(root.join(format!("{name}.toml"))).unwrap();
    (temp, settings)
}

fn bake_preset(
    dir: &Path,
    id: &str,
    settings: &str,
) -> std::result::Result<generation::Batch, Failure> {
    std::fs::write(dir.join("ax.toml"), settings).unwrap();
    let selected = super::bake::prepare(dir, id, usize::MAX.into()).unwrap();
    let pools = Budgets::new(32 << 20);
    let mut host = generator(&pools, WORK);
    let result = selected.generate(&mut host);
    assert_eq!(pools.usage(Pool::Temporary).live, 0);
    result
}

fn texel(image: &generation::Batch, slot: Slot, size: usize, x: usize, y: usize) -> [u8; 4] {
    let i = 4 * (size * y + x);
    image.layer(0, slot).unwrap()[i..i + 4].try_into().unwrap()
}

#[test]
fn running_bond() -> std::result::Result<(), Failure> {
    let (dir, settings) = preset(
        "brick",
        &["white", "solid", "rgba", "blend", "relief", "paint"],
    );
    let bake = |doc: &str| bake_preset(dir.path(), "brick", doc);
    let wall = bake(&settings)?;
    let color = |x, y| texel(&wall, Slot::Base, 128, x, y);
    let mortar = [206, 189, 166, 255];
    assert_eq!(color(0, 8), mortar);
    assert_eq!(color(16, 8), [176, 94, 64, 255]);
    assert_eq!(color(16, 24), mortar);
    assert_eq!(color(0, 24), [201, 116, 77, 255]);
    assert_eq!(color(127, 24), color(0, 24));
    assert_eq!(texel(&wall, Slot::Orm, 128, 0, 8), [209, 247, 0, 255]);
    assert_eq!(texel(&wall, Slot::Orm, 128, 8, 8), [255, 184, 0, 255]);
    // Both sides slope into the same recessed joint across the seam.
    assert_eq!(texel(&wall, Slot::Normal, 128, 0, 8), [65, 128, 239, 255]);
    assert_eq!(
        texel(&wall, Slot::Normal, 128, 127, 8),
        [190, 128, 239, 255]
    );
    assert_eq!(texel(&wall, Slot::Normal, 128, 8, 16), [128, 65, 239, 255]);

    let other = bake(&settings.replace("seed = 7", "seed = 8"))?;
    assert_eq!(texel(&other, Slot::Base, 128, 0, 24), [143, 64, 47, 255]);
    for slot in [Slot::Orm, Slot::Normal] {
        assert_eq!(wall.layer(0, slot), other.layer(0, slot));
    }

    // At 100² the joint width is exactly one texel. Include both
    // equidistant centres on every repeat, even away from the origin.
    let ties = bake(&settings.replace("128", "100"))?;
    for x in [0, 24, 25, 49, 50, 74, 75, 99] {
        assert_eq!(texel(&ties, Slot::Base, 100, x, 4), mortar);
    }
    // A 3/8-course joint on a 22-course tile hits centres on both axes.
    // An intermediate conversion to texels used to round just below them.
    let narrow =
        settings.replace("128", "80") + "\nparams = { rows = 22, columns = 11, mortar = 0.375 }";
    let exact = bake(&narrow)?;
    for (x, y) in [(5, 17), (22, 1)] {
        assert_eq!(texel(&exact, Slot::Base, 80, x, y), mortar);
    }

    for invalid in [
        settings.replace("height = 128", "height = 64"),
        settings.replace("128", "64"),
        format!("{settings}\nparams = {{ rows = 7 }}"),
        format!("{settings}\nparams = {{ columns = 60 }}"),
    ] {
        assert!(matches!(
            bake(&invalid),
            Err(Failure {
                problem: Problem::Script(_),
                ..
            })
        ));
    }
    Ok(())
}

fn concrete() -> (tempfile::TempDir, String) {
    preset(
        "concrete",
        &["noise", "white", "solid", "rgba", "blend", "paint"],
    )
}

#[test]
fn two_concrete_finishes_share_one_launch() -> std::result::Result<(), String> {
    let (dir, settings) = concrete();
    let project = include_str!("../../../examples/winch/ax.toml");
    let (generator, _) = settings.split_once("[materials.concrete]").unwrap();
    let mut config = format!("{project}\n{generator}");
    for (side, seed) in [("left", 7), ("right", 8)] {
        let header = format!("[scene.records.{side}]");
        config = config.replace(
            &header,
            &format!("{header}\nmaterials = {{ 2 = \"{side}\" }}"),
        );
        config.push_str(&format!(
            r#"
[materials.{side}]
generator = "concrete"
version = 1
seed = {seed}
width = 256
height = 256
layers = {{ base = "rgba8", orm = "rgba8", normal = "rgba8" }}
"#
        ));
    }
    std::fs::write(dir.path().join("ax.toml"), config).unwrap();
    // Qualify runs the entire selection twice, checking both work and every output byte.
    let report = super::qualify(dir.path(), usize::MAX)?;
    assert_eq!(report.jobs, 2);
    Ok(())
}

#[test]
fn cast_concrete() -> std::result::Result<(), Failure> {
    let (dir, settings) = concrete();
    let bake = |doc: &str| bake_preset(dir.path(), "concrete", doc);
    let wall = bake(&settings)?;
    let pit = |image: &generation::Batch, x, y| texel(image, Slot::Orm, 128, x, y);
    assert_eq!(texel(&wall, Slot::Base, 128, 0, 0), [165, 159, 152, 255]);
    assert_eq!(pit(&wall, 0, 0), [255, 219, 0, 255]);
    // The first row samples the last row across a pit.
    assert_eq!(
        texel(&wall, Slot::Normal, 128, 123, 0),
        [127, 103, 253, 255]
    );
    // A darker, rougher hollow. Both neighbouring normals lean inward.
    assert_eq!(pit(&wall, 96, 120), [175, 254, 0, 255]);
    assert_eq!(texel(&wall, Slot::Base, 128, 96, 120), [106, 98, 91, 255]);
    assert_eq!(
        texel(&wall, Slot::Normal, 128, 95, 120),
        [153, 150, 250, 255]
    );
    assert_eq!(
        texel(&wall, Slot::Normal, 128, 97, 120),
        [103, 117, 252, 255]
    );
    let other = bake(&settings.replace("seed = 7", "seed = 8"))?;
    assert!(pit(&other, 96, 120)[1] < 254);
    assert_eq!(pit(&other, 40, 92), [175, 254, 0, 255]);
    assert!(pit(&wall, 40, 92)[1] < 254);

    let flat = bake(&format!(
        "{settings}\nparams = {{ contrast = 0, pits = 0 }}"
    ))?;
    for (slot, expected) in [
        (Slot::Base, [171, 165, 158, 255]),
        (Slot::Orm, [255, 219, 0, 255]),
        (Slot::Normal, [128, 128, 255, 255]),
    ] {
        assert!(
            flat.layer(0, slot)
                .unwrap()
                .chunks_exact(4)
                .all(|p| p == expected)
        );
    }
    for invalid in [
        settings.replace("height = 128", "height = 64"),
        settings.replace("128", "63"),
        format!("{settings}\nparams = {{ scale = 17, pits = 0 }}"),
    ] {
        assert!(matches!(
            bake(&invalid),
            Err(Failure {
                problem: Problem::Script(_),
                ..
            })
        ));
    }
    Ok(())
}

#[test]
fn developer_grid() -> std::result::Result<(), Failure> {
    let (dir, settings) = preset("devgrid", &["pattern", "paint", "rgba8"]);
    let bake = |doc: &str| bake_preset(dir.path(), "devgrid", doc);
    let tile = bake(&settings)?;
    let sample = |x, y| texel(&tile, Slot::Base, 128, x, y);
    let slate = [30, 43, 60, 255];
    let line = [78, 103, 129, 255];
    let bright = [206, 229, 244, 255];
    assert_eq!(sample(3, 3), bright);
    assert_eq!(sample(18, 3), [255, 67, 57, 255]);
    assert_eq!(sample(3, 18), [8, 220, 248, 255]);
    assert!(
        tile.layer(0, Slot::Orm)
            .unwrap()
            .chunks_exact(4)
            .all(|word| word == [255, 255, 0, 255])
    );

    let coarse = bake(&format!("{settings}\nparams = {{ cells = 4, major = 2 }}"))?;
    for (image, spacing) in [(&tile, 16), (&coarse, 32)] {
        let row = |x| texel(image, Slot::Base, 128, x, 118);
        let ticks = (0..128)
            .filter(|&x| row(x) == bright && row((x + 1) % 128) == slate)
            .collect::<Vec<_>>();
        assert_eq!(ticks, (0..128).step_by(spacing).collect::<Vec<_>>());
    }
    for x in 0..128 {
        let distance = (x + 1) % 64;
        let color = if distance < 2 {
            bright
        } else if distance % 16 < 2 {
            line
        } else {
            slate
        };
        assert_eq!(sample(x, 40), color);
        if x < 117 {
            assert_eq!(sample(40, x), color);
        }
    }

    // Label every other cell. The top row of "10" starts at x=82.
    let dense = bake(&format!("{settings}\nparams = {{ cells = 16, unit = 2 }}"))?;
    let dot = |x, y| texel(&dense, Slot::Base, 128, x, y);
    assert_eq!(dot(72, 118), line);
    assert_eq!(dot(80, 118), bright);
    assert_eq!(
        [82, 83, 84, 85, 86, 87, 88].map(|x| dot(x, 120)),
        [slate, bright, slate, slate, bright, bright, bright]
    );

    // At odd sizes a centre can fall exactly on the open edge of a line.
    let odd = bake(&settings.replace("128", "127"))?;
    for (x, color) in [(62, slate), (63, bright), (64, slate)] {
        assert_eq!(texel(&odd, Slot::Base, 127, x, 40), color);
    }
    for params in ["major = 3", "unit = 3", "cells = 16"] {
        assert!(matches!(
            bake(&format!("{settings}\nparams = {{ {params} }}")),
            Err(Failure {
                problem: Problem::Script(_),
                ..
            })
        ));
    }
    Ok(())
}
