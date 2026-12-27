//! The same start data travels through preview, script, invitation and replay.
use ax_core::{
    game::Context,
    input::MAX_SLOTS,
    save_slot::{SLOT_BYTES, Saves},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{
    Deserialize, Serialize,
    de::{self, MapAccess, Visitor},
};
use std::{collections::BTreeMap, fmt};

// The read ceiling includes the maximum Base64 expansion. Only actual
// payload characters are exempt from the usual setup budget below.
const ENCODED_SLOT: usize = base64::encoded_len(SLOT_BYTES, true).unwrap();
pub const SESSION_LIMIT: usize = super::JSON_LIMIT + MAX_SLOTS * ENCODED_SLOT;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Session {
    pub version: u16,
    pub mode: String,
    pub player_count: u8,
    pub slots: Vec<u8>,
    pub teams: Vec<Option<u8>>,
    pub seed: u16,
    #[serde(deserialize_with = "params")]
    pub params: BTreeMap<String, i32>,
    #[serde(deserialize_with = "saves")]
    pub starting_saves: Vec<Option<String>>,
}

pub struct RosterError {
    pub field: &'static str,
    pub detail: Option<String>,
}

impl Session {
    pub fn into_start(self, document_bytes: usize) -> Result<(Context, Saves), RosterError> {
        let n = usize::from(self.player_count);
        let invalid = |field, detail| RosterError { field, detail };
        if !(1..=MAX_SLOTS).contains(&n) {
            return Err(invalid("session.player_count", None));
        }
        if self.teams.len() != n {
            return Err(invalid(
                "session.teams",
                Some(format!(
                    "Supply one team entry per seat. Expected {n}, got {}. For unteamed play use null for each seat, such as [null] for one player.",
                    self.teams.len()
                )),
            ));
        }
        if self.starting_saves.len() != n {
            return Err(invalid(
                "session.starting_saves",
                Some(format!(
                    "Supply one save per seat (null if absent). Expected {n}, got {}.",
                    self.starting_saves.len()
                )),
            ));
        }
        if self.slots.iter().copied().ne(1..=self.player_count) {
            return Err(invalid("session.slots", None));
        }
        let payload: usize = self.starting_saves.iter().flatten().map(String::len).sum();
        if document_bytes > super::JSON_LIMIT + payload {
            return Err(invalid(
                "session",
                Some("Setup exceeds 16 KiB excluding save data.".into()),
            ));
        }
        let mut values = Vec::with_capacity(n);
        for (i, value) in self.starting_saves.into_iter().enumerate() {
            let bytes = value.as_deref().map(decode).transpose().map_err(|_| {
                invalid(
                    "session.starting_saves",
                    Some(format!(
                        "Seat {} needs null or standard padded Base64 for up to 64 KiB.",
                        i + 1
                    )),
                )
            })?;
            values.push(bytes);
        }
        Ok((
            Context {
                version: self.version,
                mode: self.mode,
                teams: self.teams,
                seed: self.seed,
                params: self.params,
            },
            values,
        ))
    }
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
            starting_saves: vec![None; context.teams.len()],
        }
    }
}

fn decode(text: &str) -> Result<Vec<u8>, ()> {
    // Three decoded sizes can share an encoded length. Check the size
    // without padding before allocating, then require canonical Base64.
    if text.len() > ENCODED_SLOT || text.trim_end_matches('=').len() * 3 / 4 > SLOT_BYTES {
        return Err(());
    }
    STANDARD.decode(text).map_err(|_| ())
}

// A large document can hold many tiny nulls. Stop at the roster boundary
// instead of building a Vec of String-sized slots for all of them.
fn saves<'de, D: de::Deserializer<'de>>(d: D) -> Result<Vec<Option<String>>, D::Error> {
    struct Slots;
    impl<'de> Visitor<'de> for Slots {
        type Value = Vec<Option<String>>;
        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("one save per player")
        }
        fn visit_seq<S: de::SeqAccess<'de>>(self, mut seq: S) -> Result<Self::Value, S::Error> {
            let mut values = Vec::new();
            while let Some(value) = seq.next_element()? {
                if values.len() == MAX_SLOTS {
                    return Err(de::Error::custom("too many player saves"));
                }
                values.push(value);
            }
            Ok(values)
        }
    }
    d.deserialize_seq(Slots)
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
                if values.len() == ax_core::cartridge::MAX_PARAMS
                    || values.insert(key, value).is_some()
                {
                    return Err(de::Error::custom("invalid parameters"));
                }
            }
            Ok(values)
        }
    }
    d.deserialize_map(Params)
}
