use super::super::tests::{checksums, files, pack, with_archive};
use super::*;
use crate::builds::WIN_PLAYER;
use std::{cell::Cell, collections::BTreeMap};

#[test]
fn standalone_requires_its_own_signed_asset_and_preserves_existing_files() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Players");
    let contents = BTreeMap::from([
        ("LICENSE-APACHE".into(), vec![1]),
        ("LICENSE-MIT".into(), vec![2]),
        ("docs/symphonia-SOURCES.txt".into(), vec![3]),
        (EXE.into(), b"ax-console".to_vec()),
    ]);
    let bytes = pack(&checksums(contents.clone()));
    let tag = with_archive(&bytes, WIN_PLAYER).checked.build;
    let dir = root.join(&tag);
    let stage = |original: &[u8], received: &[u8], stop: bool| {
        let cancelled = Cell::new(false);
        player_at(
            &root,
            &tag,
            &|| {
                if cancelled.get() {
                    Err(Error::Cancelled)
                } else {
                    Ok(())
                }
            },
            |_, _| Ok(with_archive(original, WIN_PLAYER)),
            |archive| {
                assert!(archive.url.ends_with(WIN_PLAYER));
                cancelled.set(stop);
                Ok(received)
            },
        )
        .err()
    };
    assert_eq!(stage(&bytes, &bytes, true), Some(Error::Cancelled));
    assert_eq!(stage(&bytes, &bytes[1..], false), Some(Error::WrongAsset));
    let lock = lock(&root).unwrap();
    assert_eq!(stage(&bytes, &bytes, false), Some(Error::Busy));
    drop(lock);
    let kit = pack(&files(true));
    assert_eq!(stage(&kit, &kit, false), Some(Error::InvalidArchive));
    let mut mixed = contents;
    mixed.insert(EXE.into(), b"other".to_vec());
    let mixed = pack(&checksums(mixed));
    assert_eq!(stage(&mixed, &mixed, false), Some(Error::InvalidArchive));
    assert!(!dir.exists());
    assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
    // The inert publication can exercise extraction, never authorize launch.
    assert_eq!(stage(&bytes, &bytes, false), Some(Error::Changed));
    let exe = dir.join("player").join(EXE);
    assert_eq!(fs::read(&exe).unwrap(), b"ax-console");
    fs::write(&exe, b"keep").unwrap();
    assert_eq!(stage(&bytes, &bytes, false), Some(Error::Changed));
    assert_eq!(fs::read(&exe).unwrap(), b"keep");
}

impl Player {
    pub const HISTORICAL_TAG: &'static str =
        "dev-f5f084ba9f1696fc973f65ab4faa7cedab7e2a83-52678954559-1";

    // Used only by Console's ignored, offline historical handoff control.
    pub fn historical(root: &Path, retained: bool) -> Result<Self> {
        let source = PathBuf::from(env::var_os("AX_PLAYER_CONTROL").unwrap());
        player_at(
            root,
            Self::HISTORICAL_TAG,
            &|| Ok(()),
            |tag, host| {
                assert!(!retained, "unexpected lookup for saved player");
                github::publication(
                    tag,
                    Some(503421870),
                    host,
                    fs::read(source.join("release.json"))?,
                    |asset| Ok(fs::read(source.join(&asset.name))?),
                )
            },
            |archive| {
                assert!(!retained && archive.url.ends_with(WIN_PLAYER));
                Ok(File::open(source.join(WIN_PLAYER))?)
            },
        )
    }
}
