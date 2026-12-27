//! Development examples, before any production grants or load limits.
//! Link real modules and use the same Luau build and meter as the applications.
use super::{RESIDENT_BYTES, codec, modules};
use crate::{
    game::{Game, compiler},
    host::{Bindings, FIXTURE_WATCHDOG, HostVm, Meter, Stop},
};
use mlua::{Error, Function, Lua, MultiValue, Result, StdLib, Table, chunk::ChunkMode};
use sha2::{Digest, Sha256};
use std::{path::Path, rc::Rc};

// Probe allowances only. The application meter must charge native bytes as well.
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

// Direct upstream calls for the experiment only. Interrupts count dispatches,
// not the size of a buffer operation. Do not grant this profile to a ROM.
fn environment(lua: &Lua) -> Result<Table> {
    lua.load_std_libs(StdLib::BUFFER)?;
    // Only assert, error and select. This does not install Game or its API.
    let env = Bindings::Game.environment(lua)?;
    for (lib, names) in [
        ("math", &["floor", "isfinite"][..]),
        (
            "buffer",
            &["create", "writeu8", "writeu32", "fill", "copy"][..],
        ),
    ] {
        let upstream: Table = lua.globals().raw_get(lib)?;
        let selected = lua.create_table_with_capacity(0, names.len())?;
        for &name in names {
            selected.raw_set(name, upstream.raw_get::<Function>(name)?)?;
        }
        selected.set_readonly(true);
        env.raw_set(lib, selected)?;
    }
    env.set_readonly(true);
    Ok(env)
}

const LIGHT: [u8; 4] = [255, 0, 188, 0];
const DARK: [u8; 4] = [10, 11, 128, 255];

fn draw(source: &str, size: [u32; 2], work: u32) -> Result<Vec<u8>> {
    generate(source, size, None, work)
}

fn generate(
    source: &str,
    [width, height]: [u32; 2],
    seed: Option<u32>,
    work: u32,
) -> Result<Vec<u8>> {
    let bytes = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .filter(|&n| n > 0 && n <= RESIDENT_BYTES)
        .ok_or_else(|| Error::runtime("invalid base size"))?;
    let code = compiler().compile(source)?;
    let vm = HostVm::new(HEAP, work, FIXTURE_WATCHDOG)?;
    vm.run(|lua| {
        let run: Function = lua
            .load(&code)
            .set_mode(ChunkMode::Binary)
            .set_environment(environment(lua)?)
            .eval()?;
        let params = lua.create_table()?;
        if seed.is_none() {
            params.raw_set("columns", 2)?;
            params.raw_set("rows", 2)?;
            for (key, color) in [("light", LIGHT), ("dark", DARK)] {
                let rgba = lua.create_sequence_from(color)?;
                rgba.set_readonly(true);
                params.raw_set(key, rgba)?;
            }
        }
        params.set_readonly(true);
        let out = lua.create_buffer_with_capacity(bytes)?;
        let layers = lua.create_table_from([("base", &out)])?;
        layers.set_readonly(true);
        let job = lua.create_table_from([("width", width), ("height", height)])?;
        job.raw_set("params", params)?;
        job.raw_set("seed", seed)?;
        job.raw_set("layers", layers)?;
        job.set_readonly(true);
        if !run.call::<MultiValue>(job)?.is_empty() {
            return Err(Error::runtime("expected no return values"));
        }
        let left = lua.app_data_ref::<Rc<Meter>>().unwrap().remaining();
        eprintln!(
            "{width}x{height}: {} interrupt units, {} live bytes",
            work - left,
            lua.used_memory()
        );
        Ok(out.to_vec())
    })
}

#[test]
fn linked_and_direct_textures() -> Result<()> {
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
fn bounds_and_recovery() -> Result<()> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("authoring/textures");
    for role in ["--@module texture 2", "--@module game 1"] {
        let err = modules::link_entry(&path, "tiles", role, Game::COMPILER_INPUT, None)
            .err()
            .unwrap();
        assert!(err.contains(role), "{err}");
    }
    let rows = link("rows");
    let err = draw(&rows, [512, 512], 100).unwrap_err();
    assert_eq!(err.downcast_ref::<Stop>(), Some(&Stop::Work));
    let memory = draw(&rows, [2048, 2048], 100).unwrap_err();
    assert_eq!(memory.downcast_ref::<Stop>(), Some(&Stop::Memory));
    for bad in [[0, 1], [1, 0], [u32::MAX, u32::MAX]] {
        assert!(draw(&rows, bad, 100).is_err());
    }
    for body in [
        "job.width = 1",
        "job.layers.base = nil",
        "job.params.dark[1] = 0",
        "buffer.writeu8(job.layers.base, 24, 17)",
        "buffer.create(-1)",
        "return 'pixels'",
        "ax.input(1)",
        "math.random()",
        "os.clock()",
        "require('other')",
    ] {
        let source = format!("return function(job) {body} end");
        assert!(draw(&source, [3, 2], 100).is_err(), "{body}");
    }
    let white = "return function(j) buffer.fill(j.layers.base, 0, 255) end";
    assert_eq!(draw(white, [3, 2], 100)?, vec![255; 24]);
    Ok(())
}

#[test]
fn pure_samples() -> Result<()> {
    let sample = link("sample");
    let solid = link("solid");
    HostVm::new(HEAP, 10_000, FIXTURE_WATCHDOG)?.run(|lua| {
        let env = environment(lua)?;
        let load = |s: &str| lua.load(s).set_environment(env.clone()).eval::<Function>();
        let checker = load(&sample)?;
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
