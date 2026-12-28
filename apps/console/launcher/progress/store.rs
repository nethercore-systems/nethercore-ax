//! One independently replaceable record per (exact cartridge, local profile).
//! Profile zero holds the seat permutation. Never put either in the library index.
use super::{Result, library};
use ax_core::save_slot::{SLOT_BYTES, VERSION};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Write},
    path::PathBuf,
};

pub(super) const UNAVAILABLE: &str = "Local progress unavailable. Check folder access.";
pub(super) const DAMAGED: &str = "Invalid progress. Restore a backup.";
pub(super) const STALE: &str = "Progress changed elsewhere. Reopen the game.";
const FAILED: &str = "Progress not saved. Check disk space or access.";
const HEADER: usize = 4 + 16 + 1; // version, fresh revision nonce, present
const CHECKSUM: usize = 32;

pub(super) type Revision = Option<[u8; CHECKSUM]>;

#[derive(Default)]
pub(super) struct Record {
    pub revision: Revision,
    pub bytes: Option<Vec<u8>>,
}

#[derive(Clone)]
pub(super) struct Store {
    pub root: PathBuf,
    pub build: String,
}

impl Store {
    fn path(&self, profile: u8) -> PathBuf {
        self.root.join(format!("{}.{profile}", self.build))
    }

    fn checksum(&self, profile: u8, body: &[u8]) -> [u8; CHECKSUM] {
        Sha256::new()
            .chain_update(self.build.as_bytes())
            .chain_update([profile])
            .chain_update(body)
            .finalize()
            .into()
    }

    fn raw(&self, profile: u8) -> Result<Option<Vec<u8>>> {
        let path = self.path(profile);
        library::target(&path).map_err(|_| UNAVAILABLE)?;
        let file = match File::open(path) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(UNAVAILABLE),
        };
        crate::files::bounded(file, "progress", HEADER + SLOT_BYTES + CHECKSUM)
            .map(Some)
            .map_err(|e| {
                if e.reason == "too_large" {
                    DAMAGED
                } else {
                    UNAVAILABLE
                }
            })
    }

    pub fn read(&self, profile: u8) -> Result<Record> {
        let Some(mut data) = self.raw(profile)? else {
            return Ok(Record::default());
        };
        if data.len() < HEADER + CHECKSUM || data[..4] != VERSION.to_le_bytes() {
            return Err(DAMAGED);
        }
        let n = data.len() - CHECKSUM;
        let checksum = self.checksum(profile, &data[..n]);
        if data[n..] != checksum {
            return Err(DAMAGED);
        }
        data.truncate(n);
        let bytes = match data[HEADER - 1] {
            0 if n == HEADER => None,
            1 => Some(data.split_off(HEADER)),
            _ => return Err(DAMAGED),
        };
        Ok(Record {
            revision: Some(checksum),
            bytes,
        })
    }

    // The lock file is stable across replacements. The checked revision changes
    // on every publication, even a clear of an already empty or missing save.
    pub fn write(&self, profile: u8, revision: Revision, bytes: Option<&[u8]>) -> Result<Revision> {
        if bytes.is_some_and(|b| b.len() > SLOT_BYTES) {
            return Err("Progress too large. Previous save kept.");
        }
        let path = self.path(profile);
        let lease = self.root.join(format!("{}.{profile}.lock", self.build));
        library::target(&lease).map_err(|_| UNAVAILABLE)?;
        let lease = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(lease)
            .map_err(|_| UNAVAILABLE)?;
        lock(&lease).map_err(|_| "Progress busy. Close the other game and retry.")?;
        if self.read(profile)?.revision != revision {
            return Err(STALE);
        }
        let mut data = vec![0; HEADER];
        data[..4].copy_from_slice(&VERSION.to_le_bytes());
        getrandom::getrandom(&mut data[4..HEADER - 1]).map_err(|_| FAILED)?;
        if let Some(payload) = bytes {
            data[HEADER - 1] = 1;
            data.extend_from_slice(payload);
        }
        let checksum = self.checksum(profile, &data);
        library::publish(&path, |file| {
            file.write_all(&data)?;
            file.write_all(&checksum)?;
            file.sync_all()
        })
        .map_err(|_| FAILED)?;
        Ok(Some(checksum))
    }

    pub fn builds(&self, profile: u8) -> Result<Vec<String>> {
        super::super::local_path(&self.root.join("index")).map_err(|_| UNAVAILABLE)?;
        let suffix = format!(".{profile}");
        let mut builds = vec![];
        for entry in fs::read_dir(&self.root).map_err(|_| UNAVAILABLE)? {
            let name = entry.map_err(|_| UNAVAILABLE)?.file_name();
            if let Some(id) = name.to_str().and_then(|n| n.strip_suffix(&suffix))
                && id != self.build
                && id.len() == 64
                && id
                    .bytes()
                    .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
            {
                builds.push(id.to_owned());
            }
        }
        builds.sort_unstable();
        Ok(builds)
    }
}

// The only test simulates a Windows share-mode lock, which Linux has no equivalent for.
// Take the lease without waiting for another Console's write.
#[cfg(windows)]
fn lock(lease: &File) -> std::result::Result<(), fs::TryLockError> {
    lease.try_lock()
}

// A child process started by any thread briefly shares our open files until
// it execs, and with them an flock we just released. Retry for that window
// only; another Console holding the lease is still refused within ~50 ms.
#[cfg(not(windows))]
fn lock(lease: &File) -> std::result::Result<(), fs::TryLockError> {
    let mut attempts = 0;
    loop {
        match lease.try_lock() {
            Err(fs::TryLockError::WouldBlock) if attempts < 10 => {
                attempts += 1;
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            result => return result,
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;

    #[test]
    fn progress_replacement_requires_the_same_record_and_an_exclusive_lease() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store {
            root: dir.path().to_owned(),
            build: "a".repeat(64),
        };
        let path = store.path(1);
        assert!(store.read(1).unwrap().bytes.is_none());
        let payload = vec![42; SLOT_BYTES];
        let revision = store.write(1, None, Some(&payload)).unwrap();
        assert_eq!(store.read(1).unwrap().bytes.unwrap(), payload);
        assert!(
            store
                .write(1, revision, Some(&vec![0; SLOT_BYTES + 1]))
                .is_err()
        );
        assert_eq!(store.write(1, None, None), Err(STALE));
        let lease = File::options()
            .read(true)
            .open(store.root.join(format!("{}.1.lock", store.build)))
            .unwrap();
        lease.try_lock().unwrap();
        assert!(store.write(1, revision, None).is_err());
        drop(lease);
        // Admit reads but block replacement of the old record after staging.
        let held = File::options()
            .read(true)
            .share_mode(1)
            .open(&path)
            .unwrap();
        assert_eq!(store.write(1, revision, None), Err(FAILED));
        drop(held);
        assert_eq!(store.read(1).unwrap().bytes.unwrap(), payload);
        let clear = store.write(1, revision, None).unwrap();
        assert_eq!(store.write(1, revision, Some(b"late")), Err(STALE));
        assert_eq!(store.write(1, None, Some(b"late")), Err(STALE));
        assert!(store.read(1).unwrap().bytes.is_none());
        store.write(1, clear, Some(b"")).unwrap();
        assert_eq!(store.read(1).unwrap().bytes, Some(vec![]));
        fs::copy(&path, store.path(2)).unwrap();
        assert_eq!(store.read(2).err(), Some(DAMAGED));
        fs::write(&path, vec![0; SLOT_BYTES + HEADER + CHECKSUM + 1]).unwrap();
        assert_eq!(store.read(1).err(), Some(DAMAGED));
        fs::write(&path, b"damaged").unwrap();
        assert_eq!(store.write(1, None, None), Err(DAMAGED));
        assert_eq!(fs::read(&path).unwrap(), b"damaged");
    }
}
