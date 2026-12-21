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
