//! The same start data travels through preview, script, invitation and replay.
use ax_core::game::Context;
use serde::{
    Deserialize, Serialize,
    de::{self, MapAccess, Visitor},
};
use std::{collections::BTreeMap, fmt};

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
    pub starting_saves: Vec<()>,
}

pub struct RosterError {
    pub field: &'static str,
    pub detail: Option<String>,
}

impl Session {
    pub fn into_context(self) -> Result<Context, RosterError> {
        let n = usize::from(self.player_count);
        let invalid = |field, detail| RosterError { field, detail };
        if !(1..=ax_core::input::MAX_SLOTS).contains(&n) {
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
                    "Supply one null save per seat. Expected {n}, got {}.",
                    self.starting_saves.len()
                )),
            ));
        }
        if self.slots.iter().copied().ne(1..=self.player_count) {
            return Err(invalid("session.slots", None));
        }
        Ok(Context {
            version: self.version,
            mode: self.mode,
            teams: self.teams,
            seed: self.seed,
            params: self.params,
        })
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
