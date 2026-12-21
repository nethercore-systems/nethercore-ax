//! Only the desktop System can remember a local file or a received cartridge.
//! Look up one full digest. No invitation, match state or Game-supplied path.
use super::{Cartridge, Launcher, Result, file, launch, local_path};
use crate::files;
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

// The existing library record safeguard fits a full Windows path and
// every bindable control in a cartridge's local preferences.
const RECORD_BYTES: usize = 128 << 10;

#[derive(Clone)]
pub(super) struct Library(PathBuf);

impl Library {
    fn open(base: &Path) -> Option<Self> {
        if !base.is_absolute() {
            return None;
        }
        let mut dir = base.to_owned();
        for name in ["Nethercore", "AX", "Library"] {
            dir.push(name);
            local_path(&dir).ok()?;
            if !dir.exists() {
                fs::create_dir(&dir).ok()?;
            }
        }
        local_path(&dir.join("index")).ok()?;
        Some(Self(dir))
    }

    fn path(&self, id: &[u8; 32], ext: &str) -> PathBuf {
        self.0.join(files::hex(id)).with_extension(ext)
    }

    pub(super) fn controls(
        &self,
        id: &[u8; 32],
        schema: &crate::ActionSchema,
    ) -> Option<crate::local::Profile> {
        let profile: crate::local::Profile = self.read(&self.path(id, "controls"))?;
        profile.valid(schema).then_some(profile)
    }

    pub(super) fn save_controls(
        &self,
        id: &[u8; 32],
        profile: &crate::local::Profile,
    ) -> io::Result<()> {
        let path = self.path(id, "controls");
        self.write_preferences(&path, profile)
    }

    pub(super) fn save_display(&self, settings: &crate::video::Settings) -> io::Result<()> {
        self.write_preferences(&self.0.join("console.display"), settings)
    }

    fn read<T: serde::de::DeserializeOwned>(&self, path: &Path) -> Option<T> {
        let f = file(path, path.extension()?.to_str()?).ok()?;
        let bytes = files::bounded(f, "preferences", RECORD_BYTES).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    fn write_preferences<T: serde::Serialize + Default + PartialEq>(
        &self,
        path: &Path,
        value: &T,
    ) -> io::Result<()> {
        if *value == T::default() {
            return remove(path);
        }
        let bytes = serde_json::to_vec(value)?;
        if bytes.len() > RECORD_BYTES {
            return Err(io::ErrorKind::InvalidData.into());
        }
        publish(path, |f| f.write_all(&bytes))
    }

    fn entries(&self) -> Vec<Cartridge> {
        let Ok(dir) = fs::read_dir(&self.0) else {
            return vec![];
        };
        let mut games: Vec<_> = dir
            .filter_map(|entry| {
                let entry = entry.ok()?;
                let path = entry.path();
                if path.extension()? != "game" {
                    return None;
                }
                let key = path.file_stem()?.to_str()?;
                if key.len() != 64 || !key.is_ascii() {
                    return None;
                }
                let mut id = [0; 32];
                for (i, b) in id.iter_mut().enumerate() {
                    *b = u8::from_str_radix(&key[2 * i..2 * i + 2], 16).ok()?;
                }
                if path != self.path(&id, "game") {
                    return None;
                }
                let game = self.find(id)?;
                Some((entry.metadata().ok()?.modified().ok()?, game))
            })
            .collect();
        games.sort_unstable_by_key(|(time, game)| std::cmp::Reverse((*time, game.digest)));
        games.into_iter().map(|(_, game)| game).collect()
    }

    // A record is a label and an optional absolute local path, one per line.
    // Empty path means AX owns the copy named with the same digest.
    pub(super) fn find(&self, digest: [u8; 32]) -> Option<Cartridge> {
        let mut text = String::new();
        let f = file(&self.path(&digest, "game"), "game").ok()?;
        // A full Windows path (up to 32,767 UTF-16 units) and the display name.
        if f.take(RECORD_BYTES as u64).read_to_string(&mut text).ok()? == RECORD_BYTES {
            return None;
        }
        let (title, source) = text.split_once('\n')?;
        if title.chars().count() > 49 || title.chars().any(char::is_control) {
            return None;
        }
        let path = if source.is_empty() {
            self.path(&digest, "axrom")
        } else {
            let path = PathBuf::from(source);
            if !path.is_absolute() || !super::extension(&path, "axrom") {
                return None;
            }
            path
        };
        Some(Cartridge {
            path,
            label: title.to_owned(),
            digest,
            downloaded: source.is_empty(),
        })
    }

    fn record(&self, game: &Cartridge) -> io::Result<()> {
        let path = if game.downloaded {
            ""
        } else {
            game.path.to_str().ok_or(io::ErrorKind::InvalidData)?
        };
        let text = format!("{}\n{path}", game.label);
        publish(&self.path(&game.digest, "game"), |f| {
            f.write_all(text.as_bytes())
        })
    }

    // A player may open an external copy of a game they already saved.
    // Keep the managed copy only if it still matches, repairing it from
    // the played file when possible. Never replace it with a new revision.
    pub(super) fn saved_copy(
        &self,
        played: &Cartridge,
        offered: Option<&[u8]>,
    ) -> Option<Cartridge> {
        use ax_core::cartridge::MAX_PACKAGED_BYTES;
        use sha2::{Digest, Sha256};

        if played.downloaded {
            return None;
        }
        let saved = self.find(played.digest).filter(|c| c.downloaded)?;
        let unchanged = file(&saved.path, "axrom").is_ok_and(|f| {
            launch::file_hash(f.take(MAX_PACKAGED_BYTES as u64 + 1))
                .is_ok_and(|hash| hash[..] == played.digest)
        });
        if !unchanged {
            publish(&saved.path, |staged| {
                // A host already holds the admitted bytes. Offline, stream
                // from disk and check the digest before publishing the file.
                if let Some(bytes) = offered {
                    return staged.write_all(bytes);
                }
                let f = file(&played.path, "axrom").map_err(io::Error::other)?;
                let mut source =
                    files::Hashed(f.take(MAX_PACKAGED_BYTES as u64 + 1), Sha256::new());
                if io::copy(&mut source, staged)? > MAX_PACKAGED_BYTES as u64
                    || source.1.finalize()[..] != played.digest
                {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                Ok(())
            })
            .ok()?;
        }
        Some(saved)
    }

    pub(super) fn remember(
        &self,
        game: &Cartridge,
        source: &Path,
        entries: &[Cartridge],
    ) -> io::Result<()> {
        self.record(game)?;
        // Re-exporting over a local file supersedes that reference only.
        for old in entries
            .iter()
            .filter(|p| p.path == source && p.digest != game.digest)
        {
            remove(&self.path(&old.digest, "game"))?;
        }
        Ok(())
    }

    pub(super) fn save(&self, digest: [u8; 32], label: String, bytes: &[u8]) -> Option<Cartridge> {
        let game = Cartridge {
            path: self.path(&digest, "axrom"),
            label,
            digest,
            downloaded: true,
        };
        let new = !game.path.exists();
        publish(&game.path, |f| f.write_all(bytes)).ok()?;
        if self.record(&game).is_err() {
            if new {
                let _ = remove(&game.path);
            }
            return None;
        }
        Some(game)
    }
}

fn target(path: &Path) -> io::Result<()> {
    local_path(path).map_err(|_| io::ErrorKind::InvalidInput)?;
    match fs::symlink_metadata(path) {
        Ok(m) if launch::regular(&m) => Ok(()),
        Ok(_) => Err(io::ErrorKind::InvalidInput.into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

// Keep the last complete record if a write fails. Concurrent Consoles use
// separate staging files. Only replace files in the private library.
fn publish(path: &Path, write: impl FnOnce(&mut File) -> io::Result<()>) -> io::Result<()> {
    target(path)?;
    let mut random = [0; 8];
    getrandom::getrandom(&mut random).map_err(|_| io::ErrorKind::Other)?;
    let tmp = path.with_extension(format!("{}.partial", files::hex(&random)));
    let mut staged = File::create_new(&tmp)?;
    let result = (|| {
        write(&mut staged)?;
        drop(staged);
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

fn remove(path: &Path) -> io::Result<()> {
    target(path)?;
    match fs::remove_file(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        r => r,
    }
}

impl Launcher<'_> {
    pub(crate) fn open_library(&mut self, base: &Path) {
        if let Some(lib) = Library::open(base) {
            self.video.settings = lib.read(&lib.0.join("console.display")).unwrap_or_default();
            self.recent = lib.entries();
            self.library = Some(lib);
        }
    }

    pub(super) fn remove_game(&mut self, index: usize) -> Result<()> {
        let item = self.recent.get(index).ok_or("Select a game.")?;
        if let Some(lib) = &self.library {
            if item.downloaded {
                remove(&lib.path(&item.digest, "axrom"))
                    .map_err(|_| "Cannot remove the saved game.")?;
            }
            remove(&lib.path(&item.digest, "game"))
                .map_err(|_| "Cannot remove this library entry.")?;
        }
        self.recent.remove(index);
        if self.first >= self.recent.len() {
            self.first = self.first.saturating_sub(6);
        }
        Ok(())
    }
}
