use super::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use ureq::{Body, http::Response};

const REV: &str = "1111111111111111111111111111111111111111";

fn tag(id: u64) -> String {
    format!("dev-{REV}-{id}-1")
}

#[test]
fn malformed_or_missing_choice_never_sends_a_request() {
    for bad in [
        "".into(),
        "latest".into(),
        tag(0),
        tag(1) + "/other",
        tag(2).to_uppercase(),
        format!("dev-{REV}-01-2"),
    ] {
        let result = github::lookup(Some(&bad), WINDOWS, |_| panic!("unexpected request"));
        assert!(matches!(result, Err(Error::InvalidTag)));
    }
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
fn latest_requires_every_page_and_a_unique_publication_time() {
    let select = |rows: &[(u64, u8, u8)], more: bool, expected: Option<u64>| {
        let mut pages = rows.iter().enumerate();
        github::lookup(None, WINDOWS, |url| {
            if let Some((n, &(id, created, published))) = pages.next() {
                assert_eq!(url, format!("{API}/releases?per_page=100&page={}", n + 1));
                let mut reply = Response::builder();
                if n + 1 < rows.len() || more {
                    reply = reply.header("link", r#"<unused>; rel="next""#);
                }
                let item = json!([{"id":id,"tag_name":tag(id),"draft":false,"prerelease":true,
                    "created_at":format!("2026-01-01T00:00:{created:02}Z"),
                    "published_at":format!("2026-01-01T00:00:{published:02}Z")}]);
                return Ok(reply.body(Body::builder().data(item.to_string())).unwrap());
            }
            if more {
                assert!(url.ends_with("&page=2"));
                return Err(Error::Timeout);
            }
            assert_eq!(
                url,
                format!("{API}/releases/tags/{}", tag(expected.unwrap()))
            );
            Err(Error::Unavailable)
        })
        .err()
        .unwrap()
    };
    let a = (100, 2, 11);
    let b = (20, 7, 31);
    let c = (30, 19, 23);
    assert_eq!(select(&[a, b, c], false, Some(20)), Error::Unavailable);
    assert_eq!(select(&[c, b, a], false, Some(20)), Error::Unavailable);
    assert_eq!(select(&[a, b, a], false, None), Error::Ambiguous);
    assert_eq!(select(&[a, b, (31, 20, 31)], false, None), Error::Ambiguous);
    assert_eq!(select(&[a], true, None), Error::Timeout);
    // A truncated pagination header must never turn an intermediate page into a winner.
    let incomplete = github::lookup(None, WINDOWS, |_| {
        Ok(Response::builder()
            .header("link", r#"<unused>; rel="last""#)
            .body(Body::builder().data("[]"))
            .unwrap())
    });
    assert!(matches!(incomplete, Err(Error::Incomplete)));
    assert!(matches!(
        github::lookup(Some(&tag(100)), WINDOWS, |url| {
            assert_eq!(url, format!("{API}/releases/tags/{}", tag(100)));
            Err(Error::Unavailable)
        }),
        Err(Error::Unavailable)
    ));
}

pub(super) fn sample() -> Value {
    let run = |name: &str, id: u64| {
        json!({"workflow": format!("{REPO}/.github/workflows/{name}.yml"),
        "run":id,"attempt":1,"url":format!("{WEB}/actions/runs/{id}/attempts/1")})
    };
    let file = json!({"size":10,"sha256":"a".repeat(64)});
    let archive = |name: &str, id: u64| {
        json!({"id":id,"api":format!("{API}/releases/assets/{id}"),
        "url":format!("{WEB}/releases/download/{}/{name}",tag(100)), "size":20, "sha256":"b".repeat(64)})
    };
    json!({"build":tag(100),"revision":REV,"check":run("check",90),"publisher":run("dev",100),
        "release":{"id":100,"url":format!("{WEB}/releases/tag/{}",tag(100))},
        "hosts":{
            (WINDOWS):{"revision":REV,"target":"windows-x86_64","applications":{"ax-console.exe":file,"ax-devkit.exe":file},
            "archives":{(WIN_KIT):archive(WIN_KIT,10),(WIN_PLAYER):archive(WIN_PLAYER,11)}},
            (LINUX):{"revision":REV,"target":"linux-x86_64","applications":{"ax-console":file,"ax-devkit":file},
            "archives":{(LINUX_KIT):archive(LINUX_KIT,12)}}}})
}

// Model the public tag endpoint separately from the signed bytes.
pub(super) fn directory(m: &Value, data: &[u8], bundle: &[u8]) -> Value {
    let mut assets = Vec::new();
    let build = m["build"].as_str().unwrap();
    let mut add = |name: &str, id: u64, size: u64, digest: &str| {
        assets.push(json!({
        "id":id,"name":name,"size":size,"digest":format!("sha256:{digest}"),"state":"uploaded",
        "url":format!("{API}/releases/assets/{id}"),"browser_download_url":format!("{WEB}/releases/download/{build}/{name}")}))
    };
    for (host, name) in [
        (WINDOWS, WIN_KIT),
        (WINDOWS, WIN_PLAYER),
        (LINUX, LINUX_KIT),
    ] {
        let a = &m["hosts"][host]["archives"][name];
        add(
            name,
            a["id"].as_u64().unwrap(),
            a["size"].as_u64().unwrap(),
            a["sha256"].as_str().unwrap(),
        );
    }
    for (id, name, bytes) in [(1, "dev.json", data), (2, "dev.jsonl", bundle)] {
        add(
            name,
            id,
            bytes.len() as u64,
            &format!("{:x}", Sha256::digest(bytes)),
        );
    }
    json!({"id":m["release"]["id"],"tag_name":build,"target_commitish":m["revision"],"html_url":m["release"]["url"],
        "draft":false,"prerelease":true,"assets":assets})
}

#[test]
fn signed_fields_bind_both_kits_and_the_separate_player() {
    let m = sample();
    let release: Release = serde_json::from_value(directory(&m, b"a", b"b")).unwrap();
    assert_eq!(
        release.validate(&tag(100), Some(101)),
        Err(Error::WrongRelease)
    );
    release.validate(&tag(100), Some(100)).unwrap();
    let bind = |v: Value, host: &str| {
        serde_json::from_value::<Manifest>(v)
            .unwrap()
            .bind(&release, host)
    };
    for (pointer, value) in [
        ("/release/id", json!(12)),
        ("/publisher/attempt", json!(2)),
        ("/check/workflow", json!("other")),
        ("/hosts/ubuntu-24.04/target", json!("windows-x86_64")),
        ("/hosts/windows-2022/revision", json!("0".repeat(40))),
        (
            "/hosts/windows-2022/applications/ax-console.exe/size",
            json!(0),
        ),
    ] {
        let mut changed = m.clone();
        *changed.pointer_mut(pointer).unwrap() = value;
        assert!(matches!(
            bind(changed, WINDOWS),
            Err(Error::InvalidManifest)
        ));
    }
    for (host, name) in [
        (WINDOWS, WIN_KIT),
        (WINDOWS, WIN_PLAYER),
        (LINUX, LINUX_KIT),
    ] {
        let mut changed = m.clone();
        let file = &mut changed["hosts"][host]["archives"][name];
        file["id"] = json!(98);
        file["api"] = json!(format!("{API}/releases/assets/98"));
        assert!(matches!(bind(changed, WINDOWS), Err(Error::WrongAsset)));
    }
    let mut out = Vec::new();
    assert!(crate::report_builds(Err(Error::WrongAsset), true, &mut out).is_err());
    let error: Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(error["reason"], "wrong_asset");
    assert!(error.get("kit").is_none());
    for (host, kit) in [(WINDOWS, WIN_KIT), (LINUX, LINUX_KIT)] {
        out.clear();
        crate::report_builds(
            bind(m.clone(), host).map(crate::BuildReport::MetadataVerified),
            true,
            &mut out,
        )
        .unwrap();
        let success: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(success["status"], "metadata_verified");
        assert_eq!(success["kit"], m["hosts"][host]["archives"][kit]);
        assert_eq!(success["applications"], m["hosts"][host]["applications"]);
    }
}

fn exact(release: &Value, data: &[u8], bundle: &[u8], redirect: &str) -> Result<Checked> {
    let build = release["tag_name"].as_str().unwrap();
    let base = format!("{WEB}/releases/download/{build}");
    github::lookup(Some(build), WINDOWS, |url| {
        let body = if url == format!("{API}/releases/tags/{build}") {
            release.to_string().into_bytes()
        } else if url == format!("{base}/dev.json") {
            return Ok(Response::builder()
                .status(302)
                .header("location", redirect)
                .body(Body::builder().data(vec![]))
                .unwrap());
        } else if url == CDN_FILE {
            data.to_vec()
        } else if url == format!("{base}/dev.jsonl") {
            bundle.to_vec()
        } else {
            panic!("unexpected request {url}")
        };
        Ok(Response::new(Body::builder().data(body)))
    })
    .map(|release| release.checked)
}

const CDN_FILE: &str = "https://release-assets.githubusercontent.com/github-production-release-asset/1481374669/example";

#[test]
fn refuses_redirects_to_another_repo_and_incomplete_or_unsigned_bytes() {
    let release = directory(&sample(), b"ab", b"cd");
    for (data, location) in [
        (&b"a"[..], CDN_FILE),
        (b"ac", CDN_FILE),
        (
            b"ab",
            "https://release-assets.githubusercontent.com/github-production-release-asset/12/file",
        ),
    ] {
        assert!(matches!(
            exact(&release, data, b"cd", location),
            Err(Error::WrongAsset)
        ));
    }
    assert!(matches!(
        exact(&release, b"ab", b"cd", CDN_FILE),
        Err(Error::Unverified)
    ));
}

#[test]
#[ignore = "set AX_PUBLIC_CONTROL to the directory holding both 73703706 Dev metadata files"]
fn signed_public_control() {
    let dir = std::path::PathBuf::from(std::env::var_os("AX_PUBLIC_CONTROL").unwrap());
    let mut data = std::fs::read(dir.join("dev.json")).unwrap();
    let bundle = std::fs::read(dir.join("dev.jsonl")).unwrap();
    let m: Value = serde_json::from_slice(&data).unwrap();
    let release = directory(&m, &data, &bundle);
    let mut changed = release.clone();
    changed["assets"][1]["id"] = json!(99);
    changed["assets"][1]["url"] = json!(format!("{API}/releases/assets/99"));
    assert!(matches!(
        exact(&changed, &data, &bundle, CDN_FILE),
        Err(Error::WrongAsset)
    ));
    let checked = exact(&release, &data, &bundle, CDN_FILE).unwrap();
    assert_eq!(checked.release.id, 501901371);
    assert_eq!(
        checked.build,
        "dev-737037064609a1f19b0227920b5237d1f3d12b84-52454817114-1"
    );
    assert_eq!(checked.kit.id, 962973878);
    println!(
        "verified {} {} {}",
        checked.build, checked.release.id, checked.kit.sha256
    );
    data.push(b' ');
    assert!(matches!(
        exact(&directory(&m, &data, &bundle), &data, &bundle, CDN_FILE),
        Err(Error::Unverified)
    ));
}
