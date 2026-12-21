use super::{Failure, Result, files};
use ax_core::{
    Sample,
    game::Context,
    input::{Action, ActionKind, ActionSchema, MAX_SLOTS},
};
use serde::{
    Deserialize, Serialize,
    de::{self, MapAccess, Visitor},
};
use std::{collections::BTreeMap, fmt};

pub use super::launch::JSON_LIMIT;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Session {
    version: u16,
    mode: String,
    player_count: u8,
    slots: Vec<u8>,
    teams: Vec<Option<u8>>,
    seed: u16,
    #[serde(deserialize_with = "params")]
    params: BTreeMap<String, i32>,
    starting_saves: Vec<()>,
}

impl From<&Context> for Session {
    fn from(context: &Context) -> Self {
        let player_count = context.teams.len() as u8;
        Self {
            version: context.version,
            mode: context.mode.clone(),
            player_count,
            slots: (1..=player_count).collect(),
            teams: context.teams.clone(),
            seed: context.seed,
            params: context.params.clone(),
            starting_saves: vec![(); context.teams.len()],
        }
    }
}

// Serde's default map accepts duplicate keys with last-write-wins semantics.
fn params<'de, D: de::Deserializer<'de>>(
    d: D,
) -> std::result::Result<BTreeMap<String, i32>, D::Error> {
    struct Params;
    impl<'de> Visitor<'de> for Params {
        type Value = BTreeMap<String, i32>;
        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("unique integer parameters")
        }
        fn visit_map<M: MapAccess<'de>>(
            self,
            mut map: M,
        ) -> std::result::Result<Self::Value, M::Error> {
            let mut values = BTreeMap::new();
            while let Some((key, value)) = map.next_entry()? {
                if values.len() == 32 || values.insert(key, value).is_some() {
                    return Err(de::Error::custom("invalid parameters"));
                }
            }
            Ok(values)
        }
    }
    d.deserialize_map(Params)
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
    let n = usize::from(s.player_count);
    if !(1..=MAX_SLOTS).contains(&n) {
        return Err(Failure::input("invalid_roster", "session.player_count"));
    }
    if s.teams.len() != n {
        return Err(Failure::input("invalid_roster", "session.teams").detail(format!(
            "Supply one team entry per seat. Expected {n}, got {}. For unteamed play use null for each seat, such as [null] for one player.",
            s.teams.len()
        )));
    }
    if s.starting_saves.len() != n {
        return Err(
            Failure::input("invalid_roster", "session.starting_saves").detail(format!(
                "Supply one null save per seat. Expected {n}, got {}.",
                s.starting_saves.len()
            )),
        );
    }
    if s.slots.iter().copied().ne(1..=s.player_count) {
        return Err(Failure::input("invalid_roster", "session.slots"));
    }
    Ok(Context {
        version: s.version,
        mode: s.mode,
        teams: s.teams,
        seed: s.seed,
        params: s.params,
    })
}

// The original session bytes remain part of the replay. Compare the resolved
// settings only after the cartridge has supplied any omitted parameters.
pub fn context_hash(resolved: &Context) -> String {
    files::hash(&serde_json::to_vec(&Session::from(resolved)).unwrap())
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
