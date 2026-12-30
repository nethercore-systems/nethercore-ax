//! DevKit command and JSON contracts. The release reader also serves Console.
use crate::{
    BuildReport,
    builds::{Choice, Error, tests::*},
    report_builds,
};
use serde_json::Value;
use std::path::Path;

#[test]
fn missing_or_ambiguous_choice_is_usage() {
    for args in [
        vec![],
        vec!["check", "--exact"],
        vec!["check", "--json", "--json"],
        vec!["check", "--exact", "x", "--exact", "y"],
        vec!["install", "--exact", "--json", "misplaced"],
    ] {
        assert_eq!(
            crate::build_request(&args.into_iter().map(Into::into).collect::<Vec<_>>()),
            Err(Error::Usage)
        );
    }
}

#[test]
fn managed_run_forwards_only_public_commands_after_the_separator() {
    use crate::{BuildRequest::Run, build_request};
    use std::{ffi::OsString, path::Path};
    let parse = |args: &[&str]| args.iter().map(OsString::from).collect::<Vec<_>>();
    let build = tag(3);
    let empty = parse(&["run", "--"]);
    assert_eq!(build_request(&empty), Ok(Run(Choice::Default, &[])));
    let exact = parse(&["run", "--exact", &build, "--", "--version"]);
    assert_eq!(
        build_request(&exact),
        Ok(Run(Choice::Exact(&build), &exact[4..]))
    );
    let project = parse(&["run", "--project", "A B", "--", "validate", "A B", "--json"]);
    assert_eq!(
        build_request(&project),
        Ok(Run(Choice::Project(Path::new("A B")), &project[4..]))
    );
    let ordinary = parse(&["run", "--", "test", ".", "--suite", "night crew.json"]);
    assert_eq!(
        build_request(&ordinary),
        Ok(Run(Choice::Default, &ordinary[2..]))
    );
    for args in [
        &["run"][..],
        &["run", "--version"],
        &["run", "--project", ".", "--exact", &build, "--"],
        &["run", "--", "builds", "list"],
        &["run", "--", "--ax-compile-worker"],
        &["run", "--", "export", ".", "a.axrom", "--workshop"],
        &["run", "--", "test", ".", "--devkit-out=x"],
        &["run", "--", "unknown"],
    ] {
        assert_eq!(build_request(&parse(args)), Err(Error::Usage), "{args:?}");
    }
}

#[test]
fn build_report_preserves_the_selected_kit() {
    let mut out = Vec::new();
    assert!(report_builds(Err(Error::WrongAsset), true, &mut out).is_err());
    let error: Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(error["reason"], "wrong_asset");
    assert!(error.get("kit").is_none());
    for (checked, kit, applications) in metadata_cases() {
        out.clear();
        report_builds(Ok(BuildReport::MetadataVerified(checked)), true, &mut out).unwrap();
        let success: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(success["status"], "metadata_verified");
        assert_eq!(success["kit"], kit);
        assert_eq!(success["applications"], applications);
    }
}

#[test]
fn staged_report_has_a_real_devkit() {
    for current in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let (info, reused) = staged_kit(&temp.path().join("Builds"), current);
        let mut out = Vec::new();
        report_builds(
            Ok(BuildReport::Staged { kit: info, reused }),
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
