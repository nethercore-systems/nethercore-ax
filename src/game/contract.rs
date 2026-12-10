use std::collections::BTreeMap;

use crate::cartridge::{Manifest, validate_manifest};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Context {
    pub version: u16,
    pub mode: String,
    /// Entry zero describes slot one. A free-for-all has only `None` entries.
    pub teams: Vec<Option<u8>>,
    pub seed: u16,
    pub params: BTreeMap<String, i32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutcomeKind {
    Draw,
    Winners,
    Scores,
    Ranks,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub kind: OutcomeKind,
    pub teams: bool,
    pub values: BTreeMap<u8, i32>,
}

pub(super) fn validate(manifest: &Manifest<'_>, context: &Context) -> Result<(), String> {
    validate_manifest(manifest).map_err(|e| format!("invalid manifest: {e:?}"))?;
    if context.version != manifest.contract_version {
        return Err("session contract version does not match manifest".into());
    }
    let mode = manifest
        .modes
        .iter()
        .find(|m| m.id == context.mode)
        .ok_or("unknown session mode")?;
    let players = context.teams.len();
    if !(1..=16).contains(&players) {
        return Err("expected 1 to 16 slots".into());
    }
    let mut counts = BTreeMap::<u8, u8>::new();
    for &team in context.teams.iter().flatten() {
        if team == 0 {
            return Err("team IDs start at one".into());
        }
        *counts.entry(team).or_default() += 1;
    }
    if !counts.is_empty() && context.teams.contains(&None) {
        return Err("team assignment missing for a slot".into());
    }
    let mut sizes: Vec<_> = counts.into_values().collect();
    sizes.sort_unstable();
    if !mode.layouts.iter().any(|layout| {
        if usize::from(layout.players) != players || layout.team_sizes.len() != sizes.len() {
            return false;
        }
        let mut expected = layout.team_sizes.to_vec();
        expected.sort_unstable();
        expected == sizes
    }) {
        return Err("session slots and teams do not match a declared layout".into());
    }
    // Development bounds for agreed parameters; keys use the manifest's ID syntax.
    if context.params.len() > 32
        || context.params.keys().any(|key| {
            let bytes = key.as_bytes();
            bytes.len() > 32
                || !bytes.first().is_some_and(u8::is_ascii_lowercase)
                || !bytes.iter().all(|b| {
                    b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_')
                })
        })
    {
        return Err("invalid session parameters".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cartridge::{Layout, MATCH_CONTRACT_VERSION, Mode};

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
