use std::collections::BTreeMap;

use crate::{
    cartridge::{Layout, MATCH_CONTRACT_VERSION, Manifest, Mode, valid_id, validate_manifest},
    input::MAX_SLOTS,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Context {
    pub version: u16,
    pub mode: String,
    /// Entry zero describes slot one. A free-for-all has only `None` entries.
    pub teams: Vec<Option<u8>>,
    pub seed: u16,
    pub params: BTreeMap<String, i32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum OutcomeKind {
    Draw,
    Winners,
    Scores,
    Ranks,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Outcome {
    pub kind: OutcomeKind,
    pub teams: bool,
    pub values: BTreeMap<u8, i32>,
}

pub(super) fn validate(manifest: &Manifest<'_>, context: &Context) -> Result<(), String> {
    validate_manifest(manifest).map_err(|e| format!("invalid manifest: {e:?}"))?;
    let mode = manifest.modes.iter().find(|m| m.id == context.mode);
    context
        .check_mode(manifest.contract_version, mode)
        .map_err(Into::into)
}

impl Context {
    /// Start with contiguous seats in one declared layout. The ROM still
    /// validates the chosen teams and supplies missing parameters before init.
    pub fn for_layout(mode: &str, layout: Layout<'_>, seed: u16) -> Self {
        let teams = if layout.team_sizes.is_empty() {
            vec![None; usize::from(layout.players)]
        } else {
            layout
                .team_sizes
                .iter()
                .enumerate()
                .flat_map(|(i, &size)| std::iter::repeat_n(Some(i as u8 + 1), usize::from(size)))
                .collect()
        };
        Self {
            version: MATCH_CONTRACT_VERSION,
            mode: mode.to_owned(),
            teams,
            seed,
            params: BTreeMap::new(),
        }
    }

    // The ROM reader and Game both supply the selected, validated declaration.
    pub(crate) fn check_mode(
        &self,
        version: u16,
        mode: Option<&Mode<'_>>,
    ) -> Result<(), &'static str> {
        if self.version != version {
            return Err("session contract version does not match manifest");
        }
        let mode = mode.ok_or("unknown session mode")?;
        let players = self.teams.len();
        if !(1..=MAX_SLOTS).contains(&players) {
            return Err("expected 1 to 16 slots");
        }
        let mut ids = [0; MAX_SLOTS];
        let mut sizes = [0; MAX_SLOTS];
        let mut count = 0;
        for &id in self.teams.iter().flatten() {
            if id == 0 {
                return Err("team IDs start at one");
            }
            let index = ids[..count].iter().position(|&x| x == id).unwrap_or(count);
            ids[index] = id;
            sizes[index] += 1;
            count = count.max(index + 1);
        }
        if count != 0 && self.teams.contains(&None) {
            return Err("team assignment missing for a slot");
        }
        sizes[..count].sort_unstable();
        if !mode.layouts.iter().any(|layout| {
            if usize::from(layout.players) != players || layout.team_sizes.len() != count {
                return false;
            }
            let mut expected = [0; MAX_SLOTS];
            expected[..count].copy_from_slice(layout.team_sizes);
            expected[..count].sort_unstable();
            expected == sizes
        }) {
            return Err("session slots and teams do not match a declared layout");
        }
        if self.params.len() > crate::cartridge::MAX_PARAMS
            || self.params.keys().any(|key| !valid_id(key))
        {
            return Err("invalid session parameters");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cartridge::Mode;

    const MODES: &[Mode<'_>] = &[Mode {
        id: "arena",
        layouts: &[
            Layout {
                players: 3,
                team_sizes: &[2, 1],
            },
            Layout {
                players: 2,
                team_sizes: &[],
            },
        ],
    }];

    fn manifest() -> Manifest<'static> {
        Manifest {
            contract_version: MATCH_CONTRACT_VERSION,
            modes: MODES,
            expected_match_duration: None,
        }
    }

    fn context() -> Context {
        Context {
            version: MATCH_CONTRACT_VERSION,
            mode: "arena".into(),
            teams: vec![Some(7), Some(42), Some(42)],
            seed: u16::MAX,
            params: BTreeMap::new(),
        }
    }

    #[test]
    fn session_must_match_one_complete_layout() {
        let mut ctx = context();
        assert_eq!(validate(&manifest(), &ctx), Ok(()));
        ctx.teams = vec![None; 2];
        assert_eq!(validate(&manifest(), &ctx), Ok(()));
        for teams in [
            vec![],
            vec![None; 17],
            vec![None; 3],
            vec![Some(7); 3],
            vec![Some(7), None],
            vec![Some(0), Some(1), Some(1)],
        ] {
            ctx.teams = teams;
            assert!(validate(&manifest(), &ctx).is_err());
        }
    }

    #[test]
    fn reject_disagreement_or_invalid_manifest() {
        let mut ctx = context();
        ctx.version += 1;
        assert!(validate(&manifest(), &ctx).is_err());
        assert!(
            validate(
                &Manifest {
                    contract_version: ctx.version,
                    ..manifest()
                },
                &ctx
            )
            .is_err()
        );
        ctx = context();
        ctx.mode = "absent".into();
        assert!(validate(&manifest(), &ctx).is_err());
    }

    #[test]
    fn parameter_keys_and_count_are_bounded() {
        let mut ctx = context();
        ctx.params = (0..31).map(|i| (format!("p_{i}"), i32::MIN)).collect();
        ctx.params.insert("x".repeat(32), i32::MAX);
        assert_eq!(validate(&manifest(), &ctx), Ok(()));
        ctx.params.insert("extra".into(), 0);
        assert!(validate(&manifest(), &ctx).is_err());
        for key in ["".into(), "Bad".into(), "a\0b".into(), "x".repeat(33)] {
            ctx.params = [(key, 0)].into();
            assert!(validate(&manifest(), &ctx).is_err());
        }
    }
}
