//! Private, disposable storage. A busy profile is a miss. The key lives
//! outside the disposable directory and doubles as a short process lock.
use super::Hash;
use hmac::{Hmac, Mac};
use sha2::{Sha256, digest::Output};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, ErrorKind, Read, Write},
    path::{Path, PathBuf},
};

const RETAIN: u64 = 64 << 20;
const MAX_FILES: usize = 64;
type Guard = fn(&Path) -> io::Result<()>;

pub(super) struct Files {
    directory: PathBuf,
    guard: Guard,
    key: File,
    signer: Hmac<Sha256>,
}

pub(super) struct Lock<'a>(&'a File);
impl Drop for Lock<'_> {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

// Check the opened file too. No truncation, in-place updates or use of
// multiply linked files, even under a recognized name.
fn open(path: &Path, guard: Guard, new: bool) -> io::Result<File> {
    guard(path)?;
    let mut options = OpenOptions::new();
    options.read(true).write(new).create_new(new);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::*;
        options
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .share_mode(FILE_SHARE_READ);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let file = options.open(path)?;
    let metadata = file.metadata()?;
    #[cfg(windows)]
    let single = {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::*;
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: the open file owns this handle and info is writable.
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
            return Err(io::Error::last_os_error());
        }
        info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT == 0 && info.nNumberOfLinks == 1
    };
    #[cfg(unix)]
    let single = std::os::unix::fs::MetadataExt::nlink(&metadata) == 1;
    if !single || !metadata.is_file() {
        return Err(ErrorKind::InvalidInput.into());
    }
    Ok(file)
}

impl Files {
    pub(super) fn open(directory: PathBuf, path: &Path, guard: Guard) -> io::Result<Self> {
        let mut bytes = [0; 36];
        let mut key = match open(path, guard, false) {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::NotFound => {
                // Never leave a partial key or overwrite another Console's.
                bytes[..4].copy_from_slice(b"AXT1");
                getrandom::getrandom(&mut bytes[4..]).map_err(io::Error::other)?;
                let mut tmp =
                    tempfile::NamedTempFile::new_in(path.parent().ok_or(ErrorKind::InvalidInput)?)?;
                tmp.write_all(&bytes)?;
                tmp.persist_noclobber(path).map_err(|e| e.error)?;
                open(path, guard, false)?
            }
            Err(e) => return Err(e),
        };
        key.try_lock()?;
        key.read_exact(&mut bytes)?;
        if key.metadata()?.len() != 36 || &bytes[..4] != b"AXT1" {
            return Err(ErrorKind::InvalidData.into());
        }
        key.unlock()?;
        let signer = Hmac::new_from_slice(&bytes[4..]).unwrap();
        Ok(Self {
            directory,
            guard,
            key,
            signer,
        })
    }

    pub(super) fn lock(&self) -> io::Result<Lock<'_>> {
        self.key.try_lock()?;
        Ok(Lock(&self.key))
    }

    pub(super) fn mac(&self, id: &Hash, bytes: &[u8]) -> Hmac<Sha256> {
        let mut mac = self.signer.clone();
        mac.update(b"entry");
        mac.update(id);
        mac.update(bytes);
        mac
    }

    // Authenticate the namespace separately. A damaged payload can still
    // be reclaimed. Unknown files, including a former profile's, stay put.
    fn name(&self, stem: &str) -> String {
        let mut mac = self.signer.clone();
        mac.update(b"name");
        mac.update(stem.as_bytes());
        let tag = format!("{:x}", mac.finalize().into_bytes());
        format!("{stem}.{}.axc", &tag[..32])
    }

    fn path(&self, id: &Hash) -> PathBuf {
        self.directory
            .join(self.name(&format!("{:x}", Output::<Sha256>::from(*id))))
    }

    pub(super) fn entry(&self, id: &Hash) -> io::Result<(File, usize)> {
        let file = open(&self.path(id), self.guard, false)?;
        let size = file
            .metadata()?
            .len()
            .try_into()
            .map_err(|_| ErrorKind::InvalidData)?;
        Ok((file, size))
    }

    fn exists(&self, path: &Path) -> io::Result<bool> {
        match open(path, self.guard, false) {
            Ok(_) => Ok(true),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e),
        }
    }

    fn make_room(&self, incoming: u64) -> io::Result<()> {
        let mut fixed = incoming;
        let mut owned = Vec::new();
        for (i, item) in fs::read_dir(&self.directory)?.enumerate() {
            if i >= MAX_FILES * 2 {
                return Err(ErrorKind::QuotaExceeded.into());
            }
            let item = item?;
            let meta = item.metadata()?;
            let name = item.file_name();
            if let Some(text) = name.to_str()
                && let Some(stem) = text.get(..64)
                && stem.bytes().all(|c| c.is_ascii_hexdigit())
                && self.name(stem) == text
            {
                owned.push((meta.modified()?, item.path(), meta.len()));
            } else {
                fixed = fixed.saturating_add(meta.len());
            }
        }
        if fixed > RETAIN {
            return Err(ErrorKind::QuotaExceeded.into());
        }
        let mut total = owned
            .iter()
            .fold(fixed, |n, (_, _, size)| n.saturating_add(*size));
        owned.sort_unstable();
        for (i, (_, path, size)) in owned.iter().enumerate() {
            if total <= RETAIN && owned.len() - i < MAX_FILES {
                break;
            }
            drop(open(path, self.guard, false)?);
            fs::remove_file(path)?;
            total -= size;
        }
        Ok(())
    }

    pub(super) fn publish(&self, id: &Hash, bytes: &[u8]) -> io::Result<()> {
        let _lock = self.lock()?;
        let pending = self.directory.join(self.name("pending"));
        let target = self.path(id);
        self.exists(&target)?;
        // Only one writer. Reclaim an interrupted staging file before
        // counting space for the replacement, including its temporary copy.
        if self.exists(&pending)? {
            fs::remove_file(&pending)?;
        }
        self.make_room(bytes.len() as u64)?;
        let mut tmp = open(&pending, self.guard, true)?;
        let result = tmp.write_all(bytes);
        drop(tmp);
        let result = result.and_then(|_| fs::rename(&pending, &target));
        if result.is_err() {
            let _ = fs::remove_file(pending);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retire_only_own_files_and_never_follow_links() -> io::Result<()> {
        let home = tempfile::tempdir()?;
        let dir = home.path().join("outputs");
        fs::create_dir(&dir)?;
        let key = home.path().join("key");
        let start = || Files::open(dir.clone(), &key, |_| Ok(()));
        let files = start()?;
        let other = start()?;
        let lock = other.lock()?;
        assert!(files.publish(&[0; 32], b"busy").is_err());
        drop(lock);
        let foreign = dir.join(format!("{}.{}.axc", "0".repeat(64), "0".repeat(32)));
        fs::write(&foreign, b"keep")?;
        let first = files.path(&[0; 32]);
        fs::hard_link(&foreign, &first)?;
        assert!(files.entry(&[0; 32]).is_err());
        assert!(files.publish(&[0; 32], b"replace").is_err());
        assert!(first.exists());
        fs::remove_file(&first)?;
        fs::hard_link(&key, &first)?;
        assert!(start().is_err());
        fs::remove_file(&first)?;
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&foreign, &first)?;
            assert!(files.entry(&[0; 32]).is_err());
            fs::remove_file(&first)?;
        }
        let partial = dir.join(files.name("pending"));
        fs::write(&partial, b"interrupted")?;
        for i in 0..MAX_FILES {
            fs::write(files.path(&[i as u8; 32]), b"old")?;
        }
        File::options()
            .write(true)
            .open(&first)?
            .set_modified(std::time::UNIX_EPOCH)?;
        assert!(files.make_room(RETAIN).is_err());
        assert!(first.exists());
        files.publish(&[99; 32], b"new")?;
        assert!(!partial.exists() && !first.exists());
        assert_eq!(fs::read_dir(&dir)?.count(), MAX_FILES + 1);
        files.make_room(RETAIN - 4)?;
        assert_eq!(fs::read_dir(&dir)?.count(), 1);
        assert_eq!(fs::read(foreign)?, b"keep");
        Ok(())
    }
}
