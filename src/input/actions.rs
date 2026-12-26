use super::{DigitalSample, controls::ButtonDefaults};
use serde::{Deserialize, Serialize};
use std::{fmt, sync::Arc};

pub const MAX_SLOTS: usize = 16;
const BUTTONS: usize = 64;
pub(super) const SCALARS: usize = 2;
pub(super) const VECTORS: usize = 2;
pub(super) const DELTAS: usize = 2;
pub(super) const UNIT: i64 = i16::MAX as i64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ActionKind {
    Button = 0,
    Scalar = 1,
    Vector = 2,
    Delta = 3,
}

impl ActionKind {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "button" => Some(Self::Button),
            "scalar" => Some(Self::Scalar),
            "vector" => Some(Self::Vector),
            "delta" => Some(Self::Delta),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Action<'a> {
    pub name: &'a str,
    pub kind: ActionKind,
}

/// Declaration order within each kind is its sample index. Schema identity is
/// the exact ordered list of names and kinds, never host bindings or device IDs.
#[derive(Clone, Debug)]
pub struct ActionSchema {
    declarations: Vec<(Box<str>, ActionKind)>,
    counts: [usize; 4],
    controls: Arc<[(ButtonDefaults, Box<str>)]>,
}

impl PartialEq for ActionSchema {
    fn eq(&self, other: &Self) -> bool {
        self.declarations == other.declarations
    }
}

impl Eq for ActionSchema {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionError {
    Schema,
    SchemaMismatch,
    Slots,
    Undeclared,
    ButtonEdges,
    VectorRange,
}

impl fmt::Display for ActionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Schema => "invalid action schema",
            Self::SchemaMismatch => "input action schema mismatch",
            Self::Slots => "expected one sample per slot (1–16 slots)",
            Self::Undeclared => "nonzero input for an undeclared action",
            Self::ButtonEdges => "inconsistent button edges",
            Self::VectorRange => "input vector exceeds unit length",
        })
    }
}

impl std::error::Error for ActionError {}

/// A canonical development tick value. Inactive fields are zero. The schema
/// travels separately (once per session or recording), not in every ring entry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionSample {
    pub buttons: DigitalSample,
    pub vectors: [[i16; 2]; VECTORS],
    pub scalars: [u16; SCALARS],
    pub deltas: [[i16; 2]; DELTAS],
}

impl ActionSample {
    pub const BYTE_LEN: usize = 44;

    /// From #162: three 64-bit masks (held, pressed, released), two X/Y
    /// vectors, two scalars, then two X/Y deltas. Little endian; no padding.
    /// This is not a wire protocol or frozen cartridge ABI.
    pub fn to_le_bytes(self) -> [u8; Self::BYTE_LEN] {
        let mut out = [0; Self::BYTE_LEN];
        let masks = [
            self.buttons.held,
            self.buttons.pressed,
            self.buttons.released,
        ];
        for (dest, mask) in out[..24].chunks_exact_mut(8).zip(masks) {
            dest.copy_from_slice(&mask.to_le_bytes());
        }
        let axes = self
            .vectors
            .into_iter()
            .flatten()
            .map(i16::to_le_bytes)
            .chain(self.scalars.map(u16::to_le_bytes))
            .chain(self.deltas.into_iter().flatten().map(i16::to_le_bytes));
        for (dest, axis) in out[24..].chunks_exact_mut(2).zip(axes) {
            dest.copy_from_slice(&axis);
        }
        out
    }

    pub(crate) fn read(bytes: &[u8; Self::BYTE_LEN]) -> Self {
        let mask = |i| u64::from_le_bytes(bytes[i..i + 8].try_into().unwrap());
        let pair = |i: usize| [bytes[i], bytes[i + 1]];
        let xy = |i| [i16::from_le_bytes(pair(i)), i16::from_le_bytes(pair(i + 2))];
        Self {
            buttons: DigitalSample {
                held: mask(0),
                pressed: mask(8),
                released: mask(16),
            },
            vectors: [xy(24), xy(28)],
            scalars: [u16::from_le_bytes(pair(32)), u16::from_le_bytes(pair(34))],
            deltas: [xy(36), xy(40)],
        }
    }
}

impl ActionSchema {
    pub const MAX_ACTIONS: usize = BUTTONS + SCALARS + VECTORS + DELTAS;
    pub const MAX_NAME: usize = 64;

    pub fn declarations(&self) -> &[(Box<str>, ActionKind)] {
        &self.declarations
    }

    pub(crate) fn set_controls(&mut self, rows: &[(ButtonDefaults, &str)]) {
        debug_assert_eq!(rows.len(), self.declarations.len());
        self.controls = rows
            .iter()
            .map(|&(defaults, text)| (defaults, text.into()))
            .collect();
    }

    pub(crate) fn has_controls(&self) -> bool {
        !self.controls.is_empty()
    }

    /// Defaults in button order, just like buttons in an action sample.
    pub fn button_defaults(&self) -> impl Iterator<Item = ButtonDefaults> + '_ {
        self.declarations
            .iter()
            .enumerate()
            .filter(|(_, (_, k))| *k == ActionKind::Button)
            .map(|(i, _)| self.controls.get(i).map(|r| r.0).unwrap_or_default())
    }

    pub fn description(&self, row: usize) -> Option<&str> {
        self.controls
            .get(row)
            .map(|(_, t)| t.as_ref())
            .filter(|s| !s.is_empty())
    }

    /// The ordered v1 companion to recorded tick bytes, for both live and authored runs.
    pub fn recording_json(&self) -> Vec<u8> {
        use serde_json::json;
        let actions: Vec<_> = self
            .declarations
            .iter()
            .map(|(name, kind)| json!({"kind":kind,"name":name}))
            .collect();
        serde_json::to_vec(&json!({"version":1,"actions":actions})).unwrap()
    }

    /// Development limits: 64 buttons, 2 scalars, 2 vectors, 2 deltas;
    /// unique nonblank names of at most 64 UTF-8 bytes, matched exactly.
    pub fn new(declarations: &[Action<'_>]) -> Result<Self, ActionError> {
        let counts = Self::validate(declarations)?;
        Ok(Self {
            declarations: declarations
                .iter()
                .map(|a| (a.name.into(), a.kind))
                .collect(),
            counts,
            controls: Arc::default(),
        })
    }

    // Also used on borrowed records during ROM preflight, before allocation.
    pub(crate) fn validate(declarations: &[Action<'_>]) -> Result<[usize; 4], ActionError> {
        let mut counts = [0; 4];
        for (i, &Action { name, kind }) in declarations.iter().enumerate() {
            let count = &mut counts[kind as usize];
            if *count == [BUTTONS, SCALARS, VECTORS, DELTAS][kind as usize]
                || name.len() > Self::MAX_NAME
                || name.trim().is_empty()
                || declarations[..i].iter().any(|a| a.name == name)
            {
                return Err(ActionError::Schema);
            }
            *count += 1;
        }
        Ok(counts)
    }

    /// The declared kind and its zero-based position in a tick sample.
    pub fn lookup(&self, name: &str) -> Option<(ActionKind, usize)> {
        let mut next = [0; 4];
        for (key, kind) in &self.declarations {
            let index = &mut next[*kind as usize];
            if key.as_ref() == name {
                return Some((*kind, *index));
            }
            *index += 1;
        }
        None
    }

    pub fn bind(&self, sample: ActionSample) -> Result<ActionSample, ActionError> {
        let [buttons, scalars, vectors, deltas] = self.counts;
        let DigitalSample {
            held,
            pressed,
            released,
        } = sample.buttons;
        let allowed = u64::MAX
            .checked_shr((BUTTONS - buttons) as u32)
            .unwrap_or(0);
        if (held | pressed | released) & !allowed != 0
            || sample.scalars[scalars..].iter().any(|&n| n != 0)
            || sample.vectors[vectors..].iter().any(|&v| v != [0; 2])
            || sample.deltas[deltas..].iter().any(|&v| v != [0; 2])
        {
            return Err(ActionError::Undeclared);
        }
        if (pressed & !held & !released) | (released & held & !pressed) != 0 {
            return Err(ActionError::ButtonEdges);
        }
        if sample.vectors[..vectors]
            .iter()
            .any(|&v| magnitude_squared(v) > UNIT * UNIT)
        {
            return Err(ActionError::VectorRange);
        }
        Ok(sample)
    }

    pub(crate) fn validate_tick(
        &self,
        source: &Self,
        slots: usize,
        samples: &[ActionSample],
    ) -> Result<(), ActionError> {
        self.check_tick(source, slots, samples.len())?;
        for &sample in samples {
            self.bind(sample)?;
        }
        Ok(())
    }

    /// Decode one recorded tick in slot order, using the recording's schema.
    /// No mapper, device or binding information is involved.
    pub fn decode_tick(
        &self,
        recorded: &Self,
        slots: usize,
        bytes: &[[u8; ActionSample::BYTE_LEN]],
    ) -> Result<Vec<ActionSample>, ActionError> {
        self.check_tick(recorded, slots, bytes.len())?;
        bytes
            .iter()
            .map(|bytes| self.bind(ActionSample::read(bytes)))
            .collect()
    }

    fn check_tick(&self, source: &Self, slots: usize, count: usize) -> Result<(), ActionError> {
        if self != source {
            return Err(ActionError::SchemaMismatch);
        }
        if !(1..=MAX_SLOTS).contains(&slots) || count != slots {
            return Err(ActionError::Slots);
        }
        Ok(())
    }
}

pub(super) fn magnitude_squared(vector: [i16; 2]) -> i64 {
    vector.into_iter().map(|n| i64::from(n).pow(2)).sum()
}
