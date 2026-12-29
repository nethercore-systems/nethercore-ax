use super::*;
use crate::builds::{
    self, Manifest,
    tests::{directory as records, sample},
};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

type Files = BTreeMap<String, Vec<u8>>;

pub(super) fn files(current: bool) -> Files {
    let mut files = Files::new();
    for name in [
        "LICENSE-APACHE",
        "LICENSE-MIT",
        "START.md",
        "docs/console.md",
        "docs/ax-game.d.luau",
        "docs/texture-generation.md",
        "authoring/textures/rgba.luau",
        "examples/frames/ax.toml",
        "examples/frames/main.luau",
    ] {
        files.insert(name.into(), name.as_bytes().to_vec());
    }
    for app in ["ax-console", "ax-devkit"] {
        files.insert(
            format!("apps/{app}{}", env::consts::EXE_SUFFIX),
            app.as_bytes().to_vec(),
        );
    }
    while files.len() < 56 {
        files.insert(format!("docs/example-{}-LICENSE.txt", files.len()), vec![1]);
    }
    if current {
        files.insert("docs/dev-builds-LICENSE.txt".into(), vec![2]);
    }
    let mut sums = format!("# AX {}\n", sample()["revision"].as_str().unwrap());
    for (name, bytes) in &files {
        sums.push_str(&format!("{:x}  {name}\n", Sha256::digest(bytes)));
    }
    files.insert("SHA256SUMS".into(), sums.into_bytes());
    files
}

#[cfg(windows)]
pub(super) fn pack(files: &Files) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
    for (name, bytes) in files {
        let mode = if name.starts_with("apps/") {
            0o755
        } else {
            0o644
        };
        let options = zip::write::SimpleFileOptions::default()
            .system(zip::System::Unix) // kit_support.py sets create_system = 3 on both hosts.
            .compression_method(zip::CompressionMethod::Deflated)
            .unix_permissions(mode);
        zip.start_file(name, options).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

#[cfg(unix)]
pub(super) fn pack(files: &Files) -> Vec<u8> {
    let gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let mut tar = tar::Builder::new(gzip);
    for (name, bytes) in files {
        let mut header = tar::Header::new_ustar();
        header.set_entry_type(tar::EntryType::Regular);
        header.set_mode(if name.starts_with("apps/") {
            0o755
        } else {
            0o644
        });
        header.set_size(bytes.len() as u64);
        tar.append_data(&mut header, name, bytes.as_slice())
            .unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap()
}

// Enter at the typed publication boundary with inert bytes. No signing keys or
// test verifier. The real offline reader must refuse this synthetic bundle.
pub(super) fn publication(bytes: &[u8]) -> Publication {
    let mut m = sample();
    let host = platform().unwrap();
    let name = if cfg!(windows) {
        builds::WIN_KIT
    } else {
        builds::LINUX_KIT
    };
    let kit = &mut m["hosts"][host]["archives"][name];
    kit["size"] = json!(bytes.len());
    kit["sha256"] = json!(format!("{:x}", Sha256::digest(bytes)));
    for app in ["ax-console", "ax-devkit"] {
        m["hosts"][host]["applications"][format!("{app}{}", env::consts::EXE_SUFFIX)] =
            json!({"size":app.len(),"sha256":format!("{:x}",Sha256::digest(app.as_bytes()))});
    }
    let manifest = serde_json::to_vec(&m).unwrap();
    let bundle = b"unsigned".to_vec();
    let directory = serde_json::to_vec(&records(&m, &manifest, &bundle)).unwrap();
    let release = serde_json::from_slice(&directory).unwrap();
    let checked = serde_json::from_value::<Manifest>(m)
        .unwrap()
        .bind(&release, host)
        .unwrap();
    Publication {
        checked,
        directory,
        manifest,
        bundle,
    }
}

pub(super) fn stage(root: &Path, original: &[u8], received: &[u8]) -> Result<(Installed, bool)> {
    let release = publication(original);
    let tag = release.checked.build.clone();
    install_at(root, Some(&tag), |_, _| Ok(release), |_| Ok(received))
}

#[test]
fn stages_both_notice_sets_and_compares_every_retained_file() {
    for current in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("Builds");
        let bytes = pack(&files(current));
        let (info, reused) = stage(&root, &bytes, &bytes).unwrap();
        assert!(!reused);
        assert_eq!(fs::read(&info.devkit).unwrap(), b"ax-devkit");
        assert_eq!(fs::read(&info.console).unwrap(), b"ax-console");
        assert_eq!(
            info.path.join("docs/dev-builds-LICENSE.txt").exists(),
            current
        );
        let audit = || {
            archive::inspect(
                File::open(root.join(&info.build).join("archive")).unwrap(),
                &publication(&bytes).checked,
                &info.path,
                false,
            )
        };
        audit().unwrap();
        let guide = info.path.join("START.md");
        fs::write(&guide, b"mismatch").unwrap();
        assert_eq!(audit(), Err(Error::Changed));
        fs::write(&guide, b"START.md").unwrap();
        audit().unwrap();
        // Reject an occupied unverified tag offline, even if its archive is intact.
        let retry = install_at(
            &root,
            Some(&info.build),
            |_, _| panic!("lookup"),
            |_| -> Result<io::Empty> { panic!("download") },
        );
        assert!(matches!(retry, Err(Error::Unverified)));
        let list = list_at(root, platform().unwrap()).unwrap();
        assert!(matches!(
            list.builds.as_slice(),
            [Entry::Invalid {
                reason: Error::Unverified,
                ..
            }]
        ));
        let mut out = Vec::new();
        crate::report_builds(
            Ok(crate::BuildReport::Staged { kit: info, reused }),
            true,
            &mut out,
        )
        .unwrap();
        let report: serde_json::Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(report["status"], "staged");
        assert_eq!(report["reused"], false);
        assert!(Path::new(report["devkit"].as_str().unwrap()).is_file());
    }
}

#[test]
fn incomplete_mixed_busy_and_occupied_never_publish_or_replace() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Builds");
    let mut contents = files(false);
    let bytes = pack(&contents);
    let destination = root.join(&publication(&bytes).checked.build);
    let list = || list_at(root.clone(), platform().unwrap()).unwrap().builds;
    assert!(list().is_empty() && !root.exists());
    assert!(matches!(
        stage(&root, &bytes, &bytes[..bytes.len() - 1]),
        Err(Error::WrongAsset)
    ));
    let mut changed = bytes.clone();
    changed[0] ^= 1;
    assert!(matches!(
        stage(&root, &bytes, &changed),
        Err(Error::WrongAsset)
    ));
    let lease = lock(&root).unwrap();
    assert!(matches!(stage(&root, &bytes, &bytes), Err(Error::Busy)));
    drop(lease);
    let mixed = pack(&files(true));
    let mut receipt = publication(&mixed);
    receipt
        .checked
        .applications
        .values_mut()
        .next()
        .unwrap()
        .sha256 = "b".repeat(64);
    assert!(matches!(
        install_at(&root, None, |_, _| Ok(receipt), |_| Ok(mixed.as_slice())),
        Err(Error::InvalidArchive)
    ));
    contents.get_mut("SHA256SUMS").unwrap()[5] = b'0';
    let wrong = pack(&contents);
    assert!(matches!(
        stage(&root, &wrong, &wrong),
        Err(Error::InvalidArchive)
    ));
    assert!(list().is_empty() && !destination.exists());
    assert_eq!(fs::read_dir(&root).unwrap().count(), 1); // Only the transition lock.
    fs::create_dir(&destination).unwrap();
    let keep = destination.join("keep");
    fs::write(&keep, b"occupied").unwrap();
    assert!(matches!(stage(&root, &bytes, &bytes), Err(Error::Changed)));
    assert_eq!(fs::read(&keep).unwrap(), b"occupied");
    fs::rename(&destination, root.join("saved")).unwrap();
    assert!(stage(&root, &bytes, &bytes).is_ok());
    assert_eq!(fs::read(root.join("saved/keep")).unwrap(), b"occupied");
}
