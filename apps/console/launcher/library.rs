//! Only the desktop System can remember a local file or a received cartridge.
//! Look up one full digest. No invitation, match state or Game-supplied path.
use super::{
    Budgets, Cartridge, Launcher, Problem, Result, file, launch, local_path, regular_file,
};
use crate::files;
use ax_core::cartridge::generation::TextureCache;
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
};

// The existing library record safeguard fits a full Windows path and
// every bindable control in a cartridge's local preferences.
const RECORD_BYTES: usize = 128 << 10;
pub(super) const NOT_SAVED: &str = "Library unavailable. Game was not saved.";

#[derive(Clone)]
pub(super) struct Library(PathBuf);

impl Library {
    pub(super) fn folder(base: &Path, folder: &str) -> Option<PathBuf> {
        if !base.is_absolute() {
            return None;
        }
        let mut dir = base.to_owned();
        for name in ["Nethercore", "AX", folder] {
            dir.push(name);
            local_path(&dir).ok()?;
            if !dir.is_dir() && fs::create_dir(&dir).is_err() && !dir.is_dir() {
                return None;
            }
        }
        local_path(&dir.join("index")).ok()?;
        Some(dir)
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

    pub(super) fn audio(&self) -> Option<crate::audio::Levels> {
        self.read(&self.0.join("console.audio"))
            .filter(crate::audio::Levels::valid)
    }

    pub(super) fn save_audio(&self, levels: &crate::audio::Levels) -> io::Result<()> {
        self.write_preferences(&self.0.join("console.audio"), levels)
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

    fn entries(&self) -> io::Result<(Vec<Cartridge>, bool)> {
        let mut incomplete = false;
        let mut games: Vec<_> = fs::read_dir(&self.0)?
            .filter_map(|entry| {
                let entry = entry.inspect_err(|_| incomplete = true).ok()?;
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
                let Some(game) = self.find(id) else {
                    incomplete = true;
                    return None;
                };
                let time = entry
                    .metadata()
                    .and_then(|m| m.modified())
                    .unwrap_or(std::time::UNIX_EPOCH);
                Some((time, game))
            })
            .collect();
        games.sort_unstable_by_key(|(time, game)| std::cmp::Reverse((*time, game.digest)));
        Ok((
            games.into_iter().map(|(_, game)| game).collect(),
            incomplete,
        ))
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
            problem: None,
            digest,
            downloaded: source.is_empty(),
        })
    }

    // An unreadable shortcut must not be treated as a missing one on write.
    fn existing(&self, digest: [u8; 32]) -> io::Result<Option<Cartridge>> {
        let item = self.find(digest);
        if item.is_none() && self.path(&digest, "game").try_exists()? {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(item)
    }

    // Another Console may have repaired the shortcut at a different path
    // or replaced it with a download since the player opened this list.
    fn forget(&self, game: &Cartridge) -> io::Result<()> {
        if self.existing(game.digest)?.is_some_and(|saved| {
            saved.downloaded != game.downloaded
                || saved.path != game.path
                || saved.label != game.label
        }) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        remove(&self.path(&game.digest, "game"))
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
        entries: &[Cartridge],
    ) -> io::Result<Option<Cartridge>> {
        use ax_core::cartridge::MAX_PACKAGED_BYTES;
        use sha2::{Digest, Sha256};

        if played.downloaded {
            return Ok(None);
        }
        let Some(saved) = self.existing(played.digest)? else {
            // Losing access to a record or its whole folder must not turn a
            // download into an external shortcut, even in the current menu.
            if entries
                .iter()
                .any(|g| g.downloaded && g.digest == played.digest)
            {
                return Err(io::ErrorKind::InvalidData.into());
            }
            return Ok(None);
        };
        if !saved.downloaded {
            return Ok(None);
        }
        if !saved.matches_file() {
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
            })?;
        }
        Ok(Some(saved))
    }

    pub(super) fn remember(
        &self,
        game: &Cartridge,
        source: &Path,
        entries: &[Cartridge],
        preview: Option<&Cartridge>,
    ) -> Result<()> {
        const CHECK_OLDER: &str = "Game saved. Check older shortcuts.";
        self.record(game).map_err(|_| NOT_SAVED)?;
        // A preview may be showing in place of a shortcut. Recheck that
        // shortcut and any earlier match against the current on-disk path:
        // another Console may have saved the old build elsewhere.
        for old in entries.iter().filter(|p| p.path == source).chain(preview) {
            if old.digest != game.digest
                && self
                    .existing(old.digest)
                    .map_err(|_| CHECK_OLDER)?
                    .is_some_and(|current| !current.downloaded && current.path == source)
            {
                remove(&self.path(&old.digest, "game")).map_err(|_| CHECK_OLDER)?;
            }
        }
        Ok(())
    }

    pub(super) fn save(&self, digest: [u8; 32], label: String, bytes: &[u8]) -> Option<Cartridge> {
        let game = Cartridge {
            path: self.path(&digest, "axrom"),
            label,
            digest,
            downloaded: true,
            problem: None,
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

pub(super) fn target(path: &Path) -> io::Result<()> {
    local_path(path).map_err(|_| io::ErrorKind::InvalidInput)?;
    match fs::symlink_metadata(path) {
        Ok(m) if launch::regular(&m) => Ok(()),
        Ok(_) => Err(io::ErrorKind::InvalidInput.into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

// Called only for a local selection with an admitted generator directory.
// Clearing Textures must not replace the profile's private signing key.
pub(super) fn textures(base: &Path) -> Option<TextureCache> {
    let key = Library::folder(base, "Library")?.join("textures.key");
    TextureCache::open(
        Library::folder(base, "Textures")?,
        &key,
        launch::current_hash().ok()?.into(),
        target,
    )
    .ok()
}

// Keep the last complete record if a write fails. Concurrent Consoles use
// separate staging files. Only replace files in private AX storage.
pub(super) fn publish(
    path: &Path,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<()> {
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

enum Finding {
    Keep(Option<Problem>),
    Forgotten,
    Failed,
}

pub(super) struct Checks {
    pub(super) cleaning: bool,
    results: mpsc::Receiver<HashMap<[u8; 32], Finding>>,
}

impl Cartridge {
    pub(super) fn matches_file(&self) -> bool {
        file(&self.path, "axrom").is_ok_and(|f| {
            launch::file_hash(f.take(ax_core::cartridge::MAX_PACKAGED_BYTES as u64 + 1))
                .is_ok_and(|hash| hash[..] == self.digest)
        })
    }

    pub(super) fn check(&self, result: Result<[u8; 32], Problem>) -> Option<Problem> {
        match result {
            Err(reason) => Some(reason),
            Ok(id) if id != self.digest => Some(Problem::Changed),
            Ok(_) => None,
        }
    }

    pub(super) fn failure(&self) -> Option<&'static str> {
        Some(match self.problem? {
            Problem::Checking => return None,
            Problem::Missing => "Missing",
            Problem::Unreadable(_) => "Unreadable",
            Problem::Unsupported => "Unsupported",
            Problem::Invalid => "Invalid ROM",
            Problem::Changed => "Changed",
        })
    }
}

impl Launcher<'_> {
    pub(crate) fn open_profile(&mut self, base: Option<PathBuf>, standalone: bool) {
        if let Some(root) = &base {
            self.open_library(root);
        }
        if standalone && self.owner == 0 {
            self.progress = Some(super::progress::Progress::open(base.as_deref()));
            self.texture_profile = base;
        }
    }

    // Desktop opens one profile at startup, before the first player action.
    pub(crate) fn open_library(&mut self, base: &Path) {
        self.library_warning = Some("Library unavailable. Check folder access.");
        let Some(lib) = Library::folder(base, "Library").map(Library) else {
            return;
        };
        self.video.settings = lib.read(&lib.0.join("console.display")).unwrap_or_default();
        let Ok((games, incomplete)) = lib.entries() else {
            return;
        };
        self.library_warning = incomplete.then_some("Some library entries could not be read.");
        self.recent = games;
        self.library = Some(lib);
    }

    // Remembered games are immediately selectable. One background pass returns
    // only problems, never a launchable installation or authority to execute.
    pub(crate) fn check_library(&mut self, wake: impl Fn() + Send + Sync + 'static) {
        self.library_wake = Arc::new(wake);
        let mut games = Vec::new();
        for game in &mut self.recent {
            if game.problem.is_none() && self.selected.as_ref().is_none_or(|s| s.path != game.path)
            {
                game.problem = Some(Problem::Checking);
                games.push(game.clone());
            }
        }
        self.check_games(games, None);
    }

    pub(super) fn stale_shortcuts(&self) -> impl Iterator<Item = &Cartridge> {
        self.recent.iter().filter(|game| {
            !self.is_preview(game)
                && match game.problem {
                    Some(Problem::Missing) => true,
                    Some(Problem::Changed | Problem::Invalid) => !game.downloaded,
                    _ => false,
                }
        })
    }

    pub(super) fn clean_shortcuts(&mut self) {
        if let Some(lib) = self.library.clone() {
            let games = self.stale_shortcuts().cloned().collect();
            self.check_games(games, Some(lib));
        }
    }

    fn check_games(&mut self, games: Vec<Cartridge>, cleanup: Option<Library>) {
        if games.is_empty() {
            return;
        }
        let cleaning = cleanup.is_some();
        let wake = self.library_wake.clone();
        let (send, receive) = mpsc::channel();
        let worker = std::thread::Builder::new().spawn(move || {
            let budgets = Budgets::new(32 << 20);
            let mut findings = HashMap::new();
            for game in games {
                let result = regular_file(&game.path, "axrom").and_then(|file| {
                    ax_core::cartridge::library_digest(&budgets, file)
                        .map_err(Problem::cartridge)?
                        .ok_or(Problem::Unsupported)
                });
                let now = game.check(result);
                if let Some(lib) = &cleanup
                    && now == game.problem
                {
                    // Confirmation only covers the same stale shortcut. Never
                    // call remove_game here: it can delete a downloaded file.
                    let outcome = if lib.forget(&game).is_ok() {
                        Finding::Forgotten
                    } else {
                        Finding::Failed
                    };
                    findings.insert(game.digest, outcome);
                } else if cleaning || now.is_some() {
                    findings.insert(game.digest, Finding::Keep(now));
                }
            }
            if send.send(findings).is_ok() {
                wake();
            }
        });
        self.first_hidden = None;
        self.checks = Some(Checks {
            cleaning,
            results: receive,
        });
        if worker.is_err() {
            self.poll_library();
        }
    }

    pub(crate) fn poll_library(&mut self) -> bool {
        if self.selected.is_some() {
            return false;
        }
        let Some(checks) = &self.checks else {
            return false;
        };
        let cleaning = checks.cleaning;
        let findings = match checks.results.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.library_warning = Some("Check interrupted. Reopen Console to refresh.");
                if cleaning {
                    self.checks = None;
                    return true;
                }
                Default::default()
            }
            Ok(findings) => findings,
        };
        self.checks = None;
        if cleaning {
            let before = self.recent.len();
            let mut failed = false;
            self.recent.retain_mut(|game| {
                match findings.get(&game.digest) {
                    Some(Finding::Forgotten) => return false,
                    Some(Finding::Failed) => failed = true,
                    Some(Finding::Keep(problem)) => {
                        failed |= matches!(problem, Some(Problem::Unreadable(_)));
                        game.problem = *problem;
                    }
                    None => {}
                }
                true
            });
            self.clamp_page();
            self.message = if failed {
                "Some shortcuts kept. Check access or reopen Console."
            } else if before - self.recent.len() < findings.len() {
                "Files changed. Kept their shortcuts."
            } else {
                "Cleaned up stale shortcuts."
            };
            return true;
        }
        // The scan can only remove rows from the playable list. Report
        // the first ordinal that will no longer name the same game.
        let first_hidden = self
            .listing()
            .position(|(_, game)| {
                !self.managing
                    && game.problem == Some(Problem::Checking)
                    && findings.contains_key(&game.digest)
            })
            .map(|index| index + 1);
        self.first_hidden = first_hidden;
        for game in &mut self.recent {
            // Opening or repairing a file wins over any earlier library scan.
            if game.problem == Some(Problem::Checking) {
                game.problem = match findings.get(&game.digest) {
                    Some(Finding::Keep(problem)) => *problem,
                    _ => None,
                };
            }
        }
        self.clamp_page();
        true
    }

    pub(super) fn clamp_page(&mut self) {
        let count = self.listing().count();
        if self.first >= count || count <= self.visible() {
            self.first = count.saturating_sub(1) / self.visible() * self.visible();
        }
    }

    pub(super) fn remove_game(&mut self, index: usize) -> Result<()> {
        let item = self.recent.get(index).ok_or("Select a game.")?;
        if let Some(lib) = &self.library
            && !self.is_preview(item)
        {
            // A locked record must never leave a shortcut to a deleted ROM.
            lib.forget(item)
                .map_err(|_| "Cannot remove this library entry.")?;
            if item.downloaded && remove(&lib.path(&item.digest, "axrom")).is_err() {
                lib.record(item)
                    .map_err(|_| "Saved file remains. Retry removal before closing.")?;
                return Err("Cannot remove the saved game. Check access.");
            }
        }
        self.recent.remove(index);
        self.clamp_page();
        Ok(())
    }
}
