//! A run owns one fresh directory. Retire older results only after a verified
//! replacement. A stamp is a fingerprint, never a list of paths to delete.
use super::*;

fn layout(marker: &Path, folders: &mut [PathBuf], files: &mut [FileRecord]) -> [u8; 32] {
    folders.sort_unstable();
    files.sort_unstable();
    let mut h = Sha256::new();
    h.update(marker.as_os_str().as_encoded_bytes());
    // A failed Console publication can leave a known, empty case directory.
    for folder in folders {
        h.update([0]);
        h.update(folder.as_os_str().as_encoded_bytes());
    }
    for (name, len, _) in files {
        for part in name.iter() {
            h.update([0]);
            h.update(part.as_encoded_bytes());
        }
        h.update([0]);
        h.update(len.to_le_bytes());
    }
    h.finalize().into()
}

fn contents(files: &[FileRecord]) -> [u8; 32] {
    let mut h = Sha256::new();
    for (_, _, digest) in files {
        h.update(digest.as_bytes());
    }
    h.finalize().into()
}

fn stamp(project: &Path, complete: bool) -> String {
    let suffix = if complete { "" } else { ".partial" };
    format!(
        ".ax-{}{suffix}",
        hash(project.as_os_str().as_encoded_bytes())
    )
}

impl Run {
    pub(super) fn retain(&mut self, project: &Path, complete: bool) -> io::Result<()> {
        let Some(parent) = self.dir.parent() else {
            return Ok(());
        };
        let path = self.dir.join(stamp(project, complete));
        if self.dir.canonicalize()? != self.dir {
            return Err(io::Error::other("test directory changed"));
        }
        let mut lease = fs::File::create_new(&path)?;
        lease.try_lock()?;
        self.receipts.retain(|p| p.is_dir());
        lease.write_all(&layout(&path, &mut self.receipts, &mut self.files))?;
        lease.write_all(&contents(&self.files))?;
        self.lease = Some(lease);
        if complete {
            self.supersede(parent, project, true)?;
        }
        Ok(())
    }

    pub(super) fn supersede(&self, base: &Path, project: &Path, complete: bool) -> io::Result<()> {
        let marker = stamp(project, complete);
        let parent = base.join(".").canonicalize()?;
        let mut status = Ok(());
        for entry in fs::read_dir(parent)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(id) = name.to_str().and_then(|n| n.strip_prefix("ax-test-")) else {
                continue;
            };
            if id.len() != 16
                || !id.bytes().all(|b| b.is_ascii_hexdigit())
                || entry.path() == self.dir
            {
                continue;
            }
            if let Err(e) = retire(&entry.path(), &marker, &self.cancel)
                && e.kind() != io::ErrorKind::NotFound
            {
                status = Err(e);
            }
        }
        status
    }
}

fn retire(dir: &Path, marker: &str, cancel: &AtomicBool) -> io::Result<()> {
    let path = dir.join(marker);
    if !dir.symlink_metadata()?.is_dir() || dir.canonicalize()? != dir {
        return Ok(());
    }
    let meta = path.symlink_metadata()?;
    if !launch::regular(&meta) || meta.len() != 64 {
        return Ok(());
    }
    let mut lease = fs::File::open(&path)?;
    // A concurrent launch or a pending replay owns this exact result.
    match lease.try_lock() {
        Ok(()) => {}
        Err(fs::TryLockError::WouldBlock) => return Ok(()),
        Err(fs::TryLockError::Error(e)) => return Err(e),
    }
    let mut expected = [0; 64];
    lease.read_exact(&mut expected)?;
    let mut folders = vec![dir.to_owned()];
    let mut files = Vec::new();
    let mut i = 0;
    while i < folders.len() {
        for entry in fs::read_dir(&folders[i])? {
            let entry = entry?;
            let p = entry.path();
            if p == path {
                continue;
            }
            let meta = entry.metadata()?;
            if i == 0 && meta.is_dir() && p.canonicalize()? == p {
                folders.push(p);
            } else if launch::regular(&meta) {
                files.push((
                    p.strip_prefix(dir).unwrap().to_owned(),
                    meta.len() as usize,
                    String::new(),
                ));
            } else {
                return Ok(());
            }
        }
        i += 1;
    }
    // Check the file set and sizes before reading potentially large captures.
    if layout(&path, &mut folders[1..], &mut files) != expected[..32] {
        return Ok(());
    }
    for (name, _, digest) in &mut files {
        if cancel.load(Ordering::Relaxed) {
            return Ok(());
        }
        let bytes = launch::file_hash(fs::File::open(dir.join(name))?)?;
        *digest = format!("{bytes:x}");
    }
    if contents(&files) != expected[32..] || cancel.load(Ordering::Relaxed) {
        return Ok(());
    }
    for folder in &folders {
        if folder.canonicalize()? != *folder {
            return Ok(());
        }
    }
    for (name, _, _) in files {
        fs::remove_file(dir.join(name))?;
    }
    fs::remove_file(path)?;
    drop(lease);
    for folder in folders.iter().rev() {
        fs::remove_dir(folder)?;
    }
    Ok(())
}
