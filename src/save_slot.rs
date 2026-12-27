//! Host-side admission of starting save bytes, before copying into a session.

/// AX envelope version. The game owns the format of its opaque payload.
pub const VERSION: u32 = 1;
pub const SLOT_BYTES: usize = 64 << 10;
pub const SESSION_BYTES: usize = crate::input::MAX_SLOTS * SLOT_BYTES;

/// One value per seat, in match order. No profile or storage identity crosses the boundary.
pub type Saves = Vec<Option<Vec<u8>>>;

pub fn starting_values(saves: &[Option<Vec<u8>>]) -> Vec<Option<(u32, &[u8])>> {
    saves
        .iter()
        .map(|value| value.as_deref().map(|bytes| (VERSION, bytes)))
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdmissionError {
    SlotCount,
    Version,
    SlotBudget,
    SessionBudget,
    Disagreement,
}

/// Validate one entry per agreed slot, in slot order. `None` means no save;
/// a present entry has a cart schema version and opaque payload. The trusted
/// host supplies the expected version and both byte limits. This checks
/// borrowed bytes only; it neither authenticates them nor grants disk access.
pub fn check_starting_saves(
    player_count: usize,
    slots: &[Option<(u32, &[u8])>],
    version: u32,
    per_slot: usize,
    session: usize,
) -> Result<usize, AdmissionError> {
    if !(1..=16).contains(&player_count) || slots.len() != player_count {
        return Err(AdmissionError::SlotCount);
    }
    let mut remaining = session;
    for &(saved_version, bytes) in slots.iter().flatten() {
        if saved_version != version {
            return Err(AdmissionError::Version);
        }
        if bytes.len() > per_slot {
            return Err(AdmissionError::SlotBudget);
        }
        remaining = remaining
            .checked_sub(bytes.len())
            .ok_or(AdmissionError::SessionBudget)?;
    }
    Ok(session - remaining)
}

/// Check one peer's starting saves against the host's ordered proposal
/// before `init()`. Both lists must fit the same admission limits.
pub fn check_starting_save_agreement(
    player_count: usize,
    proposed: &[Option<(u32, &[u8])>],
    peer: &[Option<(u32, &[u8])>],
    version: u32,
    per_slot: usize,
    session: usize,
) -> Result<usize, AdmissionError> {
    let bytes = check_starting_saves(player_count, proposed, version, per_slot, session)?;
    check_starting_saves(player_count, peer, version, per_slot, session)?;
    if proposed != peer {
        return Err(AdmissionError::Disagreement);
    }
    Ok(bytes)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindingError {
    SlotCount,
    UnknownStore,
    DuplicateStore,
}

/// Host-only binding in agreed slot order. Store indices refer to the trusted
/// launcher's stable, cart-scoped registry, with one entry per local store.
/// Do not record or replicate this mapping. Replay supplies no local stores.
pub struct LocalSaveBindings<'a> {
    slots: &'a [Option<usize>],
}

impl<'a> LocalSaveBindings<'a> {
    pub fn new(
        player_count: usize,
        slots: &'a [Option<usize>],
        store_count: usize,
    ) -> Result<Self, BindingError> {
        if !(1..=16).contains(&player_count) || slots.len() != player_count {
            return Err(BindingError::SlotCount);
        }
        for (i, &entry) in slots.iter().enumerate() {
            let Some(store) = entry else {
                continue;
            };
            if store >= store_count {
                return Err(BindingError::UnknownStore);
            }
            // At most 16 slots, so a scan avoids a separate store index.
            if slots[..i].contains(&entry) {
                return Err(BindingError::DuplicateStore);
            }
        }
        Ok(Self { slots })
    }

    /// Zero-based session slot; remote or unknown slots have no local store.
    pub fn local_store(&self, slot: usize) -> Option<usize> {
        self.slots.get(slot).copied().flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_store_binding_follows_profiles_when_seats_swap() {
        for slots in [[Some(0), None, Some(1)], [Some(1), None, Some(0)]] {
            let map = LocalSaveBindings::new(3, &slots, 2).unwrap();
            assert_eq!([0, 1, 2].map(|slot| map.local_store(slot)), slots);
            assert_eq!(map.local_store(3), None);
        }
        assert!(matches!(
            LocalSaveBindings::new(2, &[Some(0), Some(0)], 2),
            Err(BindingError::DuplicateStore)
        ));
        assert!(matches!(
            LocalSaveBindings::new(1, &[Some(1)], 1),
            Err(BindingError::UnknownStore)
        ));
        assert!(matches!(
            LocalSaveBindings::new(2, &[None], 0),
            Err(BindingError::SlotCount)
        ));
        assert_eq!(
            LocalSaveBindings::new(1, &[None], 0)
                .unwrap()
                .local_store(0),
            None
        );
    }

    #[test]
    fn starting_saves_must_agree_in_slot_order() {
        let save = Some((1, b"cart".as_slice()));
        let check = |peer: &[_]| check_starting_save_agreement(2, &[save, None], peer, 1, 4, 4);
        assert_eq!(check(&[save, None]), Ok(4));
        assert_eq!(check(&[None, save]), Err(AdmissionError::Disagreement));
        assert_eq!(
            check(&[save, Some((1, b"".as_slice()))]),
            Err(AdmissionError::Disagreement)
        );
        assert_eq!(check(&[save, save]), Err(AdmissionError::SessionBudget));
    }

    #[test]
    fn starting_bytes_are_bounded_per_slot_and_in_total() {
        let save = Some((1, b"1234".as_slice()));
        let check = |slots: &[_]| check_starting_saves(3, slots, 1, 4, 8);
        assert_eq!(check(&[save, None, save]), Ok(8));
        assert_eq!(check(&[save; 3]), Err(AdmissionError::SessionBudget));
        assert_eq!(check(&[None; 2]), Err(AdmissionError::SlotCount));
        assert_eq!(
            check(&[None, None, Some((1, b"12345"))]),
            Err(AdmissionError::SlotBudget)
        );
        assert_eq!(
            check(&[Some((2, b"1234")), None, None]),
            Err(AdmissionError::Version)
        );
    }
}
