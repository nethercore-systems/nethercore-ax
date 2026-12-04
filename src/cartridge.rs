//! Admission checks for the complete packaged cartridge.

/// ADR 0004's shared limit for the reader and exporter, including overhead.
pub const MAX_PACKAGED_BYTES: usize = 16 * 1024 * 1024;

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

#[cfg(test)]
mod tests {
    use super::*;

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
