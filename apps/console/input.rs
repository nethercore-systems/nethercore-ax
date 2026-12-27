use super::{Failure, Result, files};
use ax_core::{
    Sample,
    game::Context,
    input::{Action, ActionKind, ActionSchema},
    save_slot::Saves,
};
use serde::{Deserialize, de};

pub use super::launch::{GAMEPADS, JSON_LIMIT, Session};

/// The simulation roster is independent of the devices on one Console.
pub const MAX_LOCAL: usize = GAMEPADS + 1;

pub fn local_limit(schema: &ActionSchema) -> usize {
    // Only gamepad triggers supply scalar actions on the desktop.
    if schema
        .declarations()
        .iter()
        .any(|(_, kind)| *kind == ActionKind::Scalar)
    {
        GAMEPADS
    } else {
        MAX_LOCAL
    }
}

pub fn local_capacity() -> Failure {
    Failure::input("local_capacity", "seats")
        .detail("Spread players over more Consoles. Each supports four pads and one keyboard/mouse seat if the game allows it.".into())
}

pub fn parse<T: de::DeserializeOwned>(bytes: &[u8], field: &'static str) -> Result<T> {
    if bytes.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{') {
        return Err(Failure::input("invalid_json", field));
    }
    serde_json::from_slice(bytes).map_err(|_| Failure::input("invalid_json", field))
}

pub fn session(file: &str) -> Result<Context> {
    session_bytes(&files::bytes(file, "session", JSON_LIMIT)?)
}

pub fn session_bytes(bytes: &[u8]) -> Result<Context> {
    checked_session(parse(bytes, "session")?)
}

pub(super) fn checked_session(s: Session) -> Result<Context> {
    // Plain room settings and invitations cannot supply another player's data.
    if s.starting_saves.iter().any(Option::is_some) {
        return Err(
            Failure::input("invalid_roster", "session.starting_saves").detail(
                "Use null saves in room settings. Test saves belong in a scripted run.".into(),
            ),
        );
    }
    checked_start(s, 0).map(|(context, _)| context)
}

pub fn game_start(bytes: &[u8]) -> Result<(Context, Saves)> {
    checked_start(parse(bytes, "session")?, bytes.len())
}

fn checked_start(s: Session, bytes: usize) -> Result<(Context, Saves)> {
    s.into_start(bytes).map_err(|error| Failure {
        detail: error.detail,
        ..Failure::input("invalid_roster", error.field)
    })
}

// The original session bytes remain part of the replay. Compare the resolved
// settings only after the cartridge has supplied any omitted parameters.
pub fn context_hash(resolved: &Context, saves: &[Option<Vec<u8>>]) -> String {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let mut session = Session::from(resolved);
    for (slot, value) in session.starting_saves.iter_mut().zip(saves) {
        *slot = value.as_ref().map(|bytes| STANDARD.encode(bytes));
    }
    files::hash(&serde_json::to_vec(&session).unwrap())
}

#[test]
fn player_saves_have_independent_allowances() {
    use ax_core::save_slot::SLOT_BYTES;
    use base64::{Engine, engine::general_purpose::STANDARD};
    let mut setup: serde_json::Value =
        serde_json::from_str(include_str!("../../examples/pickup/session.json")).unwrap();
    let encoded = |n| STANDARD.encode(vec![255; n]);
    for bad in [
        encoded(SLOT_BYTES + 1),
        encoded(SLOT_BYTES + 2),
        "MTR=".into(),
    ] {
        setup["starting_saves"] = serde_json::json!([bad, null]);
        let error = game_start(&serde_json::to_vec(&setup).unwrap())
            .err()
            .unwrap();
        assert_eq!(error.field, "session.starting_saves");
    }
    setup["starting_saves"] = serde_json::json!(["", null]);
    let data = serde_json::to_vec(&setup).unwrap();
    assert_eq!(game_start(&data).unwrap().1, [Some(vec![]), None]);
    assert!(session_bytes(&data).is_err());

    setup["starting_saves"] = serde_json::json!([encoded(SLOT_BYTES), null]);
    let mut data = serde_json::to_vec(&setup).unwrap();
    data.resize(JSON_LIMIT + encoded(SLOT_BYTES).len(), b' ');
    assert_eq!(
        game_start(&data).unwrap().1[0].as_ref().unwrap().len(),
        SLOT_BYTES
    );
    data.push(b' ');
    assert!(game_start(&data).is_err());
}

// Require named JSON fields. A derived struct also accepts a positional array.
#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Declaration {
    Named { name: String, kind: String },
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Schema {
    version: u16,
    actions: Vec<Declaration>,
}

pub fn script_schema(file: &str, cart: &ActionSchema) -> Result<ActionSchema> {
    schema_bytes(&files::bytes(file, "input_schema", JSON_LIMIT)?, cart)
}

pub fn schema_bytes(bytes: &[u8], cart: &ActionSchema) -> Result<ActionSchema> {
    let input: Schema = parse(bytes, "input_schema")?;
    if input.version != 1 || input.actions.len() > ActionSchema::MAX_ACTIONS {
        return Err(Failure::input("invalid_schema", "input_schema"));
    }
    let actions: Vec<_> = input
        .actions
        .iter()
        .map(|Declaration::Named { name, kind }| {
            Ok(Action {
                name,
                kind: ActionKind::parse(kind)
                    .ok_or_else(|| Failure::input("invalid_schema", "actions"))?,
            })
        })
        .collect::<Result<_>>()?;
    let schema =
        ActionSchema::new(&actions).map_err(|_| Failure::input("invalid_schema", "actions"))?;
    if &schema != cart {
        let mut failure = Failure::input("schema_mismatch", "actions");
        for (i, (a, b)) in schema
            .declarations()
            .iter()
            .zip(cart.declarations())
            .enumerate()
        {
            if a != b {
                let key = if a.0 != b.0 { "name" } else { "kind" };
                failure.field = format!("actions[{i}].{key}");
                break;
            }
        }
        return Err(failure);
    }
    Ok(schema)
}

/// Compact device and input rows always follow ascending Game slot order.
pub fn local_slots(list: &str, slots: usize) -> Result<Vec<u8>> {
    let mut seats = Vec::new();
    for word in list.split(',') {
        let id = word
            .parse::<u8>()
            .ok()
            .filter(|&id| {
                (1..=slots).contains(&usize::from(id))
                    && !word.starts_with(['+', '0'])
                    && !seats.contains(&id)
            })
            .ok_or_else(|| Failure::input("local_slots", "views"))?;
        seats.push(id);
    }
    seats.sort_unstable();
    Ok(seats)
}

pub fn samples(
    file: Option<&str>,
    cart: &ActionSchema,
    source: &ActionSchema,
    slots: usize,
    ticks: u16,
) -> Result<(Vec<Sample>, String)> {
    // Both factors have already been admitted (16 slots and a u16 tick count).
    let stride = slots * Sample::BYTE_LEN;
    let length = stride * usize::from(ticks);
    let bytes = if let Some(name) = file {
        let data = files::bytes(name, "inputs", length)?;
        if data.len() != length {
            return Err(Failure::input("truncated", "inputs").at((data.len() / stride) as i32));
        }
        data
    } else {
        vec![0; length]
    };
    decode(&bytes, cart, source, slots, ticks)
}

pub fn decode(
    bytes: &[u8],
    cart: &ActionSchema,
    source: &ActionSchema,
    slots: usize,
    ticks: u16,
) -> Result<(Vec<Sample>, String)> {
    if bytes.len() != slots * Sample::BYTE_LEN * usize::from(ticks) {
        return Err(Failure::input("recording_length", "inputs"));
    }
    let mut samples = Vec::with_capacity(bytes.len() / Sample::BYTE_LEN);
    for (tick, row) in bytes
        .as_chunks::<{ Sample::BYTE_LEN }>()
        .0
        .chunks_exact(slots)
        .enumerate()
    {
        samples.extend(cart.decode_tick(source, slots, row).map_err(|e| {
            Failure::input("invalid_sample", "inputs")
                .at(tick as i32)
                .detail(e.to_string())
        })?);
    }
    Ok((samples, files::hash(bytes)))
}
