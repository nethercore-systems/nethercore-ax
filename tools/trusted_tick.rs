use mlua::{Error, ErrorContext, Function, Lua, Result, Table, Value, chunk::ChunkMode};

// Trusted fixture only: these host values are not a public cartridge API.
fn start(lua: &Lua, source: &str) -> Result<Function> {
    let globals = lua.globals();
    let session = lua.create_table()?;
    session.set("player_count", 2)?;
    session.set_readonly(true);
    globals.set("fixture_session", session)?;
    let cart: Table = lua
        .load(source)
        .set_mode(ChunkMode::Text)
        .set_name("trusted-fixture")
        .call(())?;
    let callback = |name: &str| {
        cart.raw_get::<Function>(name)
            .with_context(|_| format!("callback {name}"))
    };
    let init = callback("init")?;
    let update = callback("update")?;
    let _draw = callback("draw")?; // Required even when headless. Never called here.
    init.call::<()>(())?;
    Ok(update)
}

fn tick(source: &str, input: i32) -> Result<i32> {
    let lua = Lua::new();
    let update = start(&lua, source)?;
    let globals = lua.globals();
    globals.set("fixture_input", input)?;
    update.call::<()>(())?;
    globals
        .raw_get::<Value>("fixture_score")?
        .as_i32()
        .ok_or_else(|| Error::runtime("expected an i32 fixture_score"))
}

const CART: &str = r#"return {
    init = function(...)
        assert(select('#', ...) == 0 and fixture_score == nil and fixture_input == nil)
        fixture_score = fixture_session.player_count
    end,
    update = function(...)
        assert(select('#', ...) == 0)
        fixture_score += fixture_input
    end,
    draw = function() error('headless draw ran') end,
}"#;

fn main() -> Result<()> {
    println!("{}", tick(CART, 5)?);
    Ok(())
}

#[cfg(test)]
#[path = "../fixtures/duel/replay.rs"]
mod duel;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trusted_tick_and_error_recovery() {
        assert_eq!(tick(CART, 5).unwrap(), 7);
        assert_eq!(tick(CART, -3).unwrap(), -1);
        assert_eq!(tick(CART, 5).unwrap(), 7);
        for (source, diagnostic) in [
            ("return {".to_string(), "trusted-fixture"),
            (CART.replace("draw =", "other ="), "callback draw"),
            (
                CART.replace("update =", "update = false, other ="),
                "callback update",
            ),
            (CART.replace("init =", "other ="), "callback init"),
            (
                CART.replace(
                    "fixture_score = fixture_session.player_count",
                    "error('init failed')",
                ),
                "init failed",
            ),
            (
                CART.replace("fixture_score += fixture_input", "fixture_score = 7.5"),
                "fixture_score",
            ),
            (
                CART.replace("fixture_score += fixture_input", "error('fixture failed')"),
                "fixture failed",
            ),
        ] {
            let error = tick(&source, 5).unwrap_err().to_string();
            assert!(error.contains(diagnostic), "{error}");
            assert_eq!(tick(CART, 5).unwrap(), 7);
        }
    }
}
