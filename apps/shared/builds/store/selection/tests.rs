use super::super::{
    Entry, list_at,
    tests::{files, pack, publication, stage},
};
use super::*;
use Action::*;
use Choice::*;

const A: &str = "dev-1111111111111111111111111111111111111111-1-1";
const B: &str = "dev-1111111111111111111111111111111111111111-2-1";

// Exercise the choice and publication boundary independently of signing.
// The actual management entry must still reject the inert fixture.
fn publish(root: &Path, action: Action<'_>) -> Selection {
    let _guard = lock(root).unwrap();
    let old = Selection::load(root).unwrap();
    let mut next = old.clone();
    next.change(action).unwrap();
    if next != old {
        next.save(root, &old).unwrap();
    }
    Selection::load(root).unwrap()
}

#[test]
fn two_runs_survive_repin_and_revert_until_both_release_the_kit() {
    let temp = tempfile::tempdir().unwrap();
    let root = &temp.path().join("Builds");
    let first = &temp.path().join("First Project");
    let second = &temp.path().join("Second");
    fs::create_dir(first).unwrap();
    fs::create_dir(second).unwrap();
    let bytes = pack(&files(true));
    let (info, _) = stage(root, &bytes, &bytes).unwrap();
    let c = info.build.as_str();
    let dir = root.join(c);
    publish(root, Select(A));
    publish(root, Select(B));
    let state = publish(root, Select(B));
    assert_eq!(state.default.as_deref(), Some(B));
    assert_eq!(state.previous.as_deref(), Some(A));
    assert_eq!(state.choose(Project(first)), Err(Error::NoPin));
    publish(root, Pin(first, c));
    let state = publish(root, Pin(second, B));
    assert_eq!(state.choose(Project(second)).unwrap(), B);
    for tag in [A, B, c] {
        assert_eq!(manage_at(root, Remove(tag)).err(), Some(Error::Protected));
    }
    let (one, lease1) = reserve(root, Project(&first.join("."))).unwrap();
    let (two, lease2) = reserve(root, Exact(c)).unwrap();
    assert_eq!((one.as_str(), two.as_str()), (c, c));
    assert_eq!(read(&dir.join("dev.jsonl"), 100).unwrap(), b"unsigned");
    publish(root, Pin(first, B));
    let state = publish(root, Revert);
    assert_eq!(state.choose(Default).unwrap(), A);
    assert_eq!(state.previous.as_deref(), Some(B));
    assert_eq!(state.choose(Project(first)).unwrap(), B);
    assert_eq!(manage_at(root, Remove(c)).err(), Some(Error::InUse));
    drop(lease1);
    assert_eq!(manage_at(root, Remove(c)).err(), Some(Error::InUse));
    drop(lease2);
    assert_eq!(manage_at(root, Remove(c)).err(), Some(Error::Unverified));
    let audit = || {
        archive::inspect(
            File::open(dir.join("archive")).unwrap(),
            crate::builds::Product::Kit,
            &publication(&bytes).checked,
            &info.path,
            false,
        )
    };
    let note = info.path.join("docs/notes.txt");
    fs::write(&note, b"keep").unwrap();
    assert_eq!(audit(), Err(Error::Changed));
    assert_eq!(fs::read(&note).unwrap(), b"keep");
    fs::rename(note, temp.path().join("notes")).unwrap();
    remove(root, &dir, audit().unwrap()).unwrap();
    assert!(!dir.exists());
    assert_eq!(Selection::load(root).unwrap().pins, state.pins);
    for project in [first, second] {
        assert_eq!(fs::read_dir(project).unwrap().count(), 0);
    }
}

#[test]
fn failed_changes_keep_the_previous_choice_and_an_abandoned_pin_is_removable() {
    let temp = tempfile::tempdir().unwrap();
    let root = &temp.path().join("Builds");
    prepare(root, true).unwrap();
    let path = root.join(STATE);
    let project = temp.path().join("Moved");
    fs::create_dir(&project).unwrap();
    let key = project_dir(&project).unwrap();
    let first = publish(root, Select(A));
    let second = publish(root, Select(B));
    let state = publish(root, Pin(&project, A));
    for action in [Revert, Select(A), Pin(&project, B)] {
        assert_eq!(manage_at(root, action).err(), Some(Error::NotStaged));
    }
    assert_eq!(first.save(root, &second), Err(Error::InvalidSelection));
    assert_eq!(fs::read(&path).unwrap(), state.bytes().unwrap());
    let listing = list_at(root.clone(), platform().unwrap()).unwrap();
    assert_eq!(listing.builds.len(), 2);
    assert!(listing.builds.iter().all(|entry| matches!(
        entry,
        Entry::Invalid {
            reason: Error::NotStaged,
            ..
        }
    )));
    fs::rename(project, temp.path().join("New")).unwrap();
    assert!(manage_at(root, Unpin(&key)).unwrap().changed);
    assert_eq!(fs::read(&path).unwrap(), second.bytes().unwrap());
    let key_json = serde_json::to_string(&key).unwrap();
    let duplicate = format!(
        r#"{{"default":null,"previous":null,"pins":{{{key_json}:"{A}",{key_json}:"{B}"}}}}"#
    );
    fs::write(&path, &duplicate).unwrap();
    assert_eq!(
        manage_at(root, Remove(A)).err(),
        Some(Error::InvalidSelection)
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), duplicate);
    fs::write(&path, first.bytes().unwrap()).unwrap();
    assert_eq!(Selection::load(root).unwrap().choose(Default).unwrap(), A);
}
