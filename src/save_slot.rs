//! Host-side admission of starting save bytes, before copying into a session.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdmissionError {
    SlotCount,
    Version,
    SlotBudget,
    SessionBudget,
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

#[cfg(test)]
mod tests {
    use super::*;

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
