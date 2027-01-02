//! Admission checks for the complete packaged cartridge.

pub mod budget;
mod codec;
pub mod export;
pub(crate) mod font;
pub mod generation;
mod mesh;
pub(crate) mod model;
pub mod opus;
mod qoa;
mod samples;
pub use samples::Sample;
mod reader;
pub(crate) use reader::{Animations, AssetBytes, ModelData, Remap, Tracks, check_text};
pub(crate) mod scene;
pub mod shader;
pub(crate) mod skin;
mod sky;
mod tracker;
pub use mesh::{
    ImageScope, ImageView, Images, ImportedMaterial, Specular, StaticMesh, TextureTransform,
    TextureTransforms, Transmission,
};
pub use model::{MeshAsset, Placement};
pub use reader::{
    Artwork, Preview, Rom, RomError, SoundBank, Structure, Track, check_structure, inspect_mesh,
    library_digest, session_local_limit,
};
pub use skin::Skin;
#[cfg(test)]
mod reader_tests;

/// ADR 0004's shared limit for the reader and exporter, including overhead.
pub const MAX_PACKAGED_BYTES: usize = 16 * 1024 * 1024;

/// Cartridge and load-time generation ceilings for this AX revision.
/// Host scratch for reading a package is independent of Texture generation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CartridgeLimits {
    pub packaged_bytes: usize,
    pub resident_bytes: usize,
    pub planned_graphics_bytes: usize,
    pub generation_temporary_bytes: usize,
    /// Included in generation_temporary_bytes.
    pub generation_vm_bytes: usize,
    /// Generation spends from the same startup balance as Game setup, modules and init.
    pub generation_work: u32,
}

pub const LIMITS: CartridgeLimits = CartridgeLimits {
    packaged_bytes: MAX_PACKAGED_BYTES,
    resident_bytes: budget::RESIDENT_BYTES,
    planned_graphics_bytes: budget::PLANNED_GRAPHICS_BYTES,
    generation_temporary_bytes: generation::LAUNCH_TEMPORARY,
    generation_vm_bytes: generation::LAUNCH.heap,
    generation_work: generation::LAUNCH.work,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OversizeCartridge {
    pub actual_bytes: usize,
}

impl std::fmt::Display for OversizeCartridge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "packaged cartridge has {} bytes; limit is {MAX_PACKAGED_BYTES}",
            self.actual_bytes
        )
    }
}

impl std::error::Error for OversizeCartridge {}

/// Check the actual file bytes before parsing or decoding anything.
/// Passing the size check does not establish that the contents are valid.
pub fn check_packaged_size(file: &[u8]) -> Result<(), OversizeCartridge> {
    if file.len() > MAX_PACKAGED_BYTES {
        return Err(OversizeCartridge {
            actual_bytes: file.len(),
        });
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub struct Mode<'a> {
    pub id: &'a str,
    pub layouts: &'a [Layout<'a>],
}

#[derive(Clone, Copy)]
pub struct Layout<'a> {
    pub players: u8,
    /// Empty for free-for-all. Sizes are unordered; assignment is session data.
    pub team_sizes: &'a [u8],
}

/// The supported decoded multiplayer contract, not an envelope version.
pub const MATCH_CONTRACT_VERSION: u16 = 1;
const MAX_MODES: usize = 256;
const MAX_LAYOUTS: usize = 64;
pub(crate) const MAX_ID_BYTES: usize = 32;
pub const MAX_PARAMS: usize = 32;

/// Multiplayer declarations after decoding, independent of the launcher.
pub struct Manifest<'a> {
    pub contract_version: u16,
    pub modes: &'a [Mode<'a>],
    /// Advisory only. This does not set a timer or end condition.
    pub expected_match_duration: Option<std::time::Duration>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ManifestError {
    UnsupportedVersion(u16),
    ModeCount,
    ModeId,
    DuplicateMode,
    LayoutCount,
    Layout,
    DuplicateLayout,
}

/// Reject unknown decoded contracts before interpreting their declarations.
pub fn validate_manifest(manifest: &Manifest<'_>) -> Result<(), ManifestError> {
    if manifest.contract_version != MATCH_CONTRACT_VERSION {
        return Err(ManifestError::UnsupportedVersion(manifest.contract_version));
    }
    validate_modes(manifest.modes)
}

pub fn valid_id(id: &str) -> bool {
    check_id(id).is_ok()
}

// One additional byte per mode when an author limits local play.
const MODE_LIMITS: u16 = 1 << 4;

// The low bits describe sections after modes, in wire order: actions, controls, parameters, title.
fn manifest_schema(
    actions: Option<&crate::input::ActionSchema>,
    titled: bool,
    defaults: bool,
    limits: bool,
) -> u16 {
    1 + u16::from(actions.is_some())
        + 2 * u16::from(titled)
        + 4 * u16::from(defaults)
        + 8 * u16::from(actions.is_some_and(crate::input::ActionSchema::has_controls))
        + MODE_LIMITS * u16::from(limits)
}

fn valid_title(text: &str) -> bool {
    !text.trim().is_empty()
        && !text.chars().any(char::is_control)
        && !text.contains(['\u{2028}', '\u{2029}'])
}

/// Exclude Win32 devices on every export host, including names with extensions.
pub fn device_name(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap()
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|n| matches!(n.as_bytes(), [b'0'..=b'9']) || matches!(n, "¹" | "²" | "³"))
}

enum IdError {
    Empty,
    TooLong,
    Character(usize, char),
}

fn check_id(id: &str) -> Result<(), IdError> {
    if id.is_empty() {
        return Err(IdError::Empty);
    }
    if id.len() > MAX_ID_BYTES {
        return Err(IdError::TooLong);
    }
    for (i, c) in id.char_indices() {
        if !(c.is_ascii_lowercase() || i > 0 && (c.is_ascii_digit() || matches!(c, '-' | '_'))) {
            return Err(IdError::Character(i + 1, c));
        }
    }
    Ok(())
}

fn valid_counts(players: u8, teams: usize) -> bool {
    (1..=crate::input::MAX_SLOTS).contains(&usize::from(players)) && teams <= usize::from(players)
}

// Called only after valid_counts bounds the sum to at most 16 bytes' values.
fn valid_sizes(players: u8, sizes: &[u8]) -> bool {
    sizes.is_empty()
        || (!sizes.contains(&0)
            && sizes.iter().copied().map(u16::from).sum::<u16>() == u16::from(players))
}

/// Validate decoded multiplayer declarations independently of the ROM encoding.
/// Development bounds are 256 modes, 64 layouts per mode and 32 bytes per ID.
/// The reader must enforce its byte and count limits before decoding.
pub fn validate_modes(modes: &[Mode<'_>]) -> Result<(), ManifestError> {
    use std::collections::BTreeSet;

    if !(1..=MAX_MODES).contains(&modes.len()) {
        return Err(ManifestError::ModeCount);
    }
    let mut ids = BTreeSet::new();
    for mode in modes {
        if !valid_id(mode.id) {
            return Err(ManifestError::ModeId);
        }
        if !ids.insert(mode.id) {
            return Err(ManifestError::DuplicateMode);
        }
        if !(1..=MAX_LAYOUTS).contains(&mode.layouts.len()) {
            return Err(ManifestError::LayoutCount);
        }
        let mut layouts = BTreeSet::new();
        for &Layout {
            players,
            team_sizes,
        } in mode.layouts
        {
            if !valid_counts(players, team_sizes.len()) || !valid_sizes(players, team_sizes) {
                return Err(ManifestError::Layout);
            }
            let mut teams = [0; crate::input::MAX_SLOTS];
            teams[..team_sizes.len()].copy_from_slice(team_sizes);
            teams[..team_sizes.len()].sort_unstable();
            if !layouts.insert((players, teams)) {
                return Err(ManifestError::DuplicateLayout);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_version_is_required_and_duration_is_advisory() {
        let modes = [Mode {
            id: "duel",
            layouts: &[Layout {
                players: 2,
                team_sizes: &[],
            }],
        }];
        let mut manifest = Manifest {
            contract_version: MATCH_CONTRACT_VERSION,
            modes: &modes,
            expected_match_duration: None,
        };
        assert_eq!(validate_manifest(&manifest), Ok(()));
        manifest.expected_match_duration = Some(std::time::Duration::from_secs(90));
        assert_eq!(validate_manifest(&manifest), Ok(()));
        manifest.modes = &[];
        assert_eq!(validate_manifest(&manifest), Err(ManifestError::ModeCount));
        for contract_version in [0, MATCH_CONTRACT_VERSION + 1] {
            manifest.contract_version = contract_version;
            assert_eq!(
                validate_manifest(&manifest),
                Err(ManifestError::UnsupportedVersion(contract_version))
            );
        }
    }

    #[test]
    fn mode_validation_distinguishes_ffa_and_team_layouts() {
        let ffa = Layout {
            players: 3,
            team_sizes: &[],
        };
        let teams = Layout {
            players: 3,
            team_sizes: &[1, 2],
        };
        let mode = Mode {
            id: "arena-3",
            layouts: &[ffa, teams],
        };
        assert_eq!(validate_modes(&[mode]), Ok(()));
        assert_eq!(
            validate_modes(&[mode, mode]),
            Err(ManifestError::DuplicateMode)
        );
        for (layouts, error) in [
            (
                &[
                    teams,
                    Layout {
                        team_sizes: &[2, 1],
                        ..teams
                    },
                ][..],
                ManifestError::DuplicateLayout,
            ),
            (
                &[Layout {
                    players: 4,
                    ..teams
                }][..],
                ManifestError::Layout,
            ),
            (&[Layout { players: 17, ..ffa }][..], ManifestError::Layout),
        ] {
            assert_eq!(validate_modes(&[Mode { layouts, ..mode }]), Err(error));
        }
        assert_eq!(
            validate_modes(&[Mode {
                id: "Arena",
                ..mode
            }]),
            Err(ManifestError::ModeId)
        );
        assert_eq!(validate_modes(&[mode; 257]), Err(ManifestError::ModeCount));
    }

    #[test]
    fn packaged_size_has_an_inclusive_ceiling() {
        let bytes = vec![0; 16_777_217];
        assert_eq!(check_packaged_size(&bytes[..16_777_215]), Ok(()));
        assert_eq!(check_packaged_size(&bytes[..16_777_216]), Ok(()));
        let err = check_packaged_size(&bytes).unwrap_err();
        assert_eq!(err.actual_bytes, 16_777_217);
        assert_eq!(
            err.to_string(),
            "packaged cartridge has 16777217 bytes; limit is 16777216"
        );
    }
}
