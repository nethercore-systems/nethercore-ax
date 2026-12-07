//! Initial trusted-source profile, not packaged cartridge admission.
use mlua::{
    Error, Function, Lua, Result, Table,
    chunk::{ChunkMode, Compiler},
};

// Runtime globals alone cannot disable implicit table iteration or interpolation.
// ponytail: lexical subset for bundled fixtures; use Luau's AST before widening syntax.
fn check_source(source: &str) -> Result<()> {
    let unsupported = |form: &str| Error::runtime(format!("unsupported fixture syntax: {form}"));
    for mut line in source.lines() {
        if line.contains(['\r', '\0']) {
            return Err(unsupported("bare CR or NUL"));
        }
        while let Some(&c) = line.as_bytes().first() {
            if line.starts_with("--[") || line.starts_with("--!") {
                return Err(unsupported("block comment or directive"));
            }
            if line.starts_with("--") {
                break;
            }
            if matches!(c, b'\'' | b'"') {
                let Some(end) = line[1..].find(['\\', char::from(c)]) else {
                    return Err(unsupported("unterminated string"));
                };
                if line.as_bytes()[end + 1] != c {
                    return Err(unsupported("string escape"));
                }
                line = &line[end + 2..];
            } else if c.is_ascii_alphanumeric() || c == b'_' {
                let end = line
                    .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                    .unwrap_or(line.len());
                let word = &line[..end];
                if matches!(word, "in" | "class")
                    || (c.is_ascii_digit() && !word.bytes().all(|b| b.is_ascii_digit()))
                {
                    return Err(unsupported(word));
                }
                line = &line[end..];
            } else if line.starts_with("[[")
                || line.starts_with("[=")
                || !b" \t\r+-*/=<>~.,;(){}[]".contains(&c)
            {
                return Err(unsupported(
                    &line[..line.chars().next().unwrap().len_utf8()],
                ));
            } else {
                line = &line[1..];
            }
        }
    }
    Ok(())
}

pub type StartingSaves<'a> = [Option<(u32, &'a [u8])>; 2];

pub fn load(
    lua: &Lua,
    source: &str,
    seed: u16,
    saves: &StartingSaves<'_>,
    install: impl FnOnce(&Table) -> Result<()>,
) -> Result<(Table, Table)> {
    check_source(source)?;
    let globals = lua.globals();
    let env = lua.create_table()?;
    for name in ["assert", "error", "select"] {
        env.set(name, globals.get::<Function>(name)?)?;
    }
    let math: Table = globals.get("math")?;
    math.get::<Function>("randomseed")?.call::<()>(seed)?;
    let random: Function = lua
        .load("local next = math.random; return function() return next(0, 65535) end")
        .eval()?;
    env.set("random_u16", random)?;
    env.set(
        "fixture_ray_box",
        ax_bench::collision::headless_ray_box(lua)?,
    )?;
    env.set(
        "fixture_ray_boxes",
        ax_bench::collision::headless_ray_boxes(lua)?,
    )?;
    install(&env)?;

    let slots = lua.create_sequence_from([1, 2])?;
    slots.set_readonly(true);
    let teams = lua.create_sequence_from([1, 2])?;
    teams.set_readonly(true);
    let params = lua.create_table_from([("spawn_distance", 2)])?;
    params.set_readonly(true);
    let session = lua.create_table()?;
    session.set("player_count", slots.raw_len())?;
    session.set("mode", "pickup-duel")?;
    session.set("slots", slots)?;
    session.set("teams", teams)?;
    session.set("seed", seed)?;
    session.set("params", params)?;
    let starting_saves = lua.create_table()?;
    for (slot, &save) in saves.iter().enumerate() {
        if let Some((_, bytes)) = save {
            starting_saves.raw_set(slot + 1, lua.create_string(bytes)?)?;
        }
    }
    starting_saves.set_readonly(true);
    session.set("starting_saves", starting_saves)?;
    session.set_readonly(true);
    env.set("fixture_session", session)?;
    let fixture = lua.create_table()?;
    env.set("fixture", fixture.clone())?;
    env.set_readonly(true);
    let cart = lua
        .load(source)
        .set_mode(ChunkMode::Text)
        .set_name("trusted-fixture")
        .set_compiler(Compiler::new().set_optimization_level(0))
        .set_environment(env)
        .call(())?;
    Ok((cart, fixture))
}
