//! Official AX builds. The two native apps expose different operations on the
//! same signed releases. Staging alone never starts an application.
mod archive;
mod github;
mod store;
#[cfg(test)]
pub mod tests;

use serde::{Deserialize, Serialize};
use sigstore_verify::{
    IdentityMatcher, VerificationPolicy,
    trust_root::{SIGSTORE_PRODUCTION_TRUSTED_ROOT, TrustedRoot},
    types::Bundle,
};
use std::{collections::BTreeMap, fmt};
pub use store::{Action, Choice, Entry, Installed, Listing, Update, install, list, manage, run};
#[cfg(windows)]
pub use store::{Player, hold_player, player};

const REPO: &str = "nethercore-systems/nethercore-ax";
const WEB: &str = "https://github.com/nethercore-systems/nethercore-ax";
const API: &str = "https://api.github.com/repos/nethercore-systems/nethercore-ax";
const WORKFLOW: &str =
    "https://github.com/nethercore-systems/nethercore-ax/.github/workflows/dev.yml@refs/heads/main";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Error {
    Usage,
    InvalidTag,
    UnsupportedHost,
    Network,
    Timeout,
    Access,
    Unavailable,
    Incomplete,
    Ambiguous,
    WrongRelease,
    WrongAsset,
    InvalidManifest,
    Unverified,
    InvalidArchive,
    Changed,
    Storage,
    StorageFull,
    Busy,
    Cancelled,
    InvalidSelection,
    NoDefault,
    NoPrevious,
    NoPin,
    Project,
    NotStaged,
    Protected,
    InUse,
    Start,
    Cleanup,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Usage => "Use ax-devkit builds --help. Separate a run from its DevKit arguments with --.",
            Self::InvalidTag => "Copy the full dev-<commit>-<publisher run>-<attempt> tag from AX Releases.",
            Self::UnsupportedHost => "AX Dev kits require x86-64 Windows or Linux.",
            Self::Network => "Could not read public AX Releases. Check your connection and try again.",
            Self::Timeout => "Reading AX Releases timed out. Try again later.",
            Self::Access => "GitHub refused public access or reached a request limit. Try again later.",
            Self::Unavailable => "The requested Dev build is unavailable. Check its full tag in AX Releases.",
            Self::Incomplete => "Cannot confirm the newest Dev build from the release list. Try again or use --exact.",
            Self::Ambiguous => "The release list is ambiguous. Use --exact with a retained Dev tag.",
            Self::WrongRelease => "The release does not match the selected AX Dev build.",
            Self::WrongAsset => "A required AX release asset is missing or has a different identity.",
            Self::InvalidManifest => "The Dev manifest does not match the expected publisher, revision or targets.",
            Self::Unverified => "Cannot verify the AX publisher attestation. Check the release with a trusted current DevKit.",
            Self::InvalidArchive => "The creator archive is incomplete or does not match its signed build and file list.",
            Self::Changed => "The stored kit is incomplete, changed or occupied. Check its path with ax-devkit builds list. Nothing was replaced.",
            Self::Storage => "Cannot access the local AX build store. Check its location, permissions and available space.",
            Self::StorageFull => "Not enough space to stage this kit. Free space and retry.",
            Self::Busy => "The AX build store is busy. Wait for the other operation to finish and retry.",
            Self::Cancelled => "The request was cancelled.",
            Self::InvalidSelection => "The local selection.json is invalid or too large. Preserve it and restore a valid copy before changing builds.",
            Self::NoDefault => "No default build. Select a staged tag or use builds run --exact DEV_TAG --.",
            Self::NoPrevious => "There is no previous default to restore.",
            Self::NoPin => "No build is pinned to that project. Use builds pin PROJECT_DIR DEV_TAG.",
            Self::Project => "Choose an existing local project directory.",
            Self::NotStaged => "This build is not staged. Use builds install --exact DEV_TAG.",
            Self::Protected => "This build is the default, previous default or pinned to a project. Check builds list.",
            Self::InUse => "This kit is in use. Close its programs and retry from a different DevKit.",
            Self::Start => "Could not start or wait for the selected DevKit.",
            Self::Cleanup => "The unused kit was detached but could not be fully removed. Check its .removing- folder in the AX build store.",
        })
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        match error.kind() {
            std::io::ErrorKind::StorageFull => Self::StorageFull,
            std::io::ErrorKind::InvalidData | std::io::ErrorKind::UnexpectedEof => {
                Self::InvalidArchive
            }
            _ => Self::Storage,
        }
    }
}

type Result<T> = std::result::Result<T, Error>;

fn hex(text: &str, length: usize) -> bool {
    text.len() == length && text.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
}

pub(crate) fn valid_tag(tag: &str) -> bool {
    let mut parts = tag.split('-');
    let number = |s: &str| !s.starts_with(['0', '+']) && s.parse::<u64>().is_ok();
    parts.next() == Some("dev")
        && parts.next().is_some_and(|s| hex(s, 40))
        && parts.next().is_some_and(number)
        && parts.next().is_some_and(number)
        && parts.next().is_none()
}

#[derive(Deserialize)]
struct Release {
    id: u64,
    tag_name: String,
    html_url: String,
    target_commitish: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    id: u64,
    name: String,
    url: String,
    browser_download_url: String,
    state: String,
    size: u64,
    digest: String,
}

impl Release {
    fn validate(&self, tag: &str, id: Option<u64>) -> Result<()> {
        if self.draft
            || !self.prerelease
            || self.id == 0
            || id.is_some_and(|i| i != self.id)
            || self.tag_name != tag
            || !valid_tag(tag)
            || self.html_url != format!("{WEB}/releases/tag/{tag}")
            || self.target_commitish != tag[4..44]
        {
            return Err(Error::WrongRelease);
        }
        if self.assets.len() != 5 {
            return Err(Error::WrongAsset);
        }
        Ok(())
    }

    fn asset(&self, name: &str) -> Result<&Asset> {
        let a = self
            .assets
            .iter()
            .find(|a| a.name == name)
            .ok_or(Error::WrongAsset)?;
        if a.id == 0
            || self.assets.iter().filter(|other| other.id == a.id).count() != 1
            || a.size == 0
            || a.state != "uploaded"
            || a.url != format!("{API}/releases/assets/{}", a.id)
            || a.browser_download_url != format!("{WEB}/releases/download/{}/{name}", self.tag_name)
            || !a.digest.strip_prefix("sha256:").is_some_and(|s| hex(s, 64))
        {
            return Err(Error::WrongAsset);
        }
        Ok(a)
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Link {
    pub id: u64,
    pub url: String,
}

#[derive(Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct File {
    pub size: u64,
    pub sha256: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Archive {
    id: u64,
    api: String,
    pub url: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Host {
    revision: String,
    target: String,
    applications: BTreeMap<String, File>,
    archives: BTreeMap<String, Archive>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Run {
    workflow: String,
    run: u64,
    attempt: u64,
    url: String,
}

impl Run {
    fn matches(&self, name: &str) -> bool {
        self.run > 0
            && self.attempt > 0
            && self.workflow == format!("{REPO}/.github/workflows/{name}.yml")
            && self.url == format!("{WEB}/actions/runs/{}/attempts/{}", self.run, self.attempt)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    build: String,
    revision: String,
    check: Run,
    publisher: Run,
    release: Link,
    hosts: BTreeMap<String, Host>,
}

/// Only metadata has been checked. The archive and applications have not been fetched.
#[derive(Serialize)]
pub struct Checked {
    pub build: String,
    pub revision: String,
    pub release: Link,
    pub target: String,
    pub kit: Archive,
    #[cfg(windows)]
    #[serde(skip)]
    player: Option<Archive>,
    pub applications: BTreeMap<String, File>,
}

const WINDOWS: &str = "windows-2022";
const LINUX: &str = "ubuntu-24.04";
const WIN_KIT: &str = "ax-dev-windows-x86_64.zip";
const WIN_PLAYER: &str = "ax-console-windows-x86_64.zip";
const LINUX_KIT: &str = "ax-dev-linux-x86_64.tar.gz";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Product {
    Kit,
    #[cfg(windows)]
    Player,
}

impl Product {
    fn archive(self, build: &Checked) -> Result<&Archive> {
        match self {
            Self::Kit => Ok(&build.kit),
            #[cfg(windows)]
            Self::Player => build.player.as_ref().ok_or(Error::UnsupportedHost),
        }
    }

    fn folder(self) -> &'static str {
        match self {
            Self::Kit => "kit",
            #[cfg(windows)]
            Self::Player => "player",
        }
    }
}

impl Manifest {
    fn bind(mut self, release: &Release, platform: &str) -> Result<Checked> {
        let revision = &self.revision;
        let publisher = &self.publisher;
        if self.build != release.tag_name
            || *revision != release.target_commitish
            || self.build != format!("dev-{revision}-{}-{}", publisher.run, publisher.attempt)
            || !self.check.matches("check")
            || !publisher.matches("dev")
            || self.release.id != release.id
            || self.release.url != release.html_url
            || self.hosts.len() != 2
        {
            return Err(Error::InvalidManifest);
        }

        let mut selected = None;
        // Bind the complete published set, including the separate Windows player.
        for (key, target, suffix, names) in [
            (
                WINDOWS,
                "windows-x86_64",
                ".exe",
                &[WIN_KIT, WIN_PLAYER][..],
            ),
            (LINUX, "linux-x86_64", "", &[LINUX_KIT][..]),
        ] {
            let host = self.hosts.remove(key).ok_or(Error::InvalidManifest)?;
            if host.target != target
                || host.revision != *revision
                || host.applications.len() != 2
                || host.archives.len() != names.len()
            {
                return Err(Error::InvalidManifest);
            }
            for app in ["ax-console", "ax-devkit"] {
                let file = host
                    .applications
                    .get(&format!("{app}{suffix}"))
                    .ok_or(Error::InvalidManifest)?;
                if file.size == 0 || !hex(&file.sha256, 64) {
                    return Err(Error::InvalidManifest);
                }
            }
            for &name in names {
                let file = host.archives.get(name).ok_or(Error::InvalidManifest)?;
                let asset = release.asset(name)?;
                if file.id != asset.id
                    || file.api != asset.url
                    || file.url != asset.browser_download_url
                    || file.size != asset.size
                    || format!("sha256:{}", file.sha256) != asset.digest
                {
                    return Err(Error::WrongAsset);
                }
            }
            if key == platform {
                selected = Some((host, names[0]));
            }
        }
        let (mut host, kit) = selected.ok_or(Error::UnsupportedHost)?;
        Ok(Checked {
            build: self.build,
            revision: self.revision,
            release: self.release,
            target: host.target,
            kit: host.archives.remove(kit).ok_or(Error::InvalidManifest)?,
            #[cfg(windows)]
            player: host.archives.remove(WIN_PLAYER),
            applications: host.applications,
        })
    }
}

fn verified(data: &[u8], bundle: &[u8]) -> Result<Manifest> {
    let root =
        TrustedRoot::from_json(SIGSTORE_PRODUCTION_TRUSTED_ROOT).map_err(|_| Error::Unverified)?;
    let bundle = Bundle::from_json(std::str::from_utf8(bundle).map_err(|_| Error::Unverified)?)
        .map_err(|_| Error::Unverified)?;
    let policy = VerificationPolicy::new(
        IdentityMatcher::Uri(WORKFLOW.into()),
        "https://token.actions.githubusercontent.com",
    );
    let proof =
        sigstore_verify::verify(data, &bundle, &policy, &root).map_err(|_| Error::Unverified)?;
    let manifest: Manifest = serde_json::from_slice(data).map_err(|_| Error::InvalidManifest)?;
    let claims = &proof.certificate().ok_or(Error::Unverified)?.ci_claims;
    let revision = Some(manifest.revision.as_str());
    if claims.build_config_uri.as_deref() != Some(WORKFLOW)
        || claims.build_signer_uri.as_deref() != Some(WORKFLOW)
        || claims.build_config_digest.as_deref() != revision
        || claims.build_signer_digest.as_deref() != revision
        || claims.source_repository_digest.as_deref() != revision
        || claims.source_repository_ref.as_deref() != Some("refs/heads/main")
        || claims.source_repository_uri.as_deref() != Some(WEB)
        || claims.source_repository_identifier.as_deref() != Some("1481374669")
        || claims.source_repository_owner_identifier.as_deref() != Some("246801732")
        || claims.source_repository_visibility_at_signing.as_deref() != Some("public")
        || claims.runner_environment.as_deref() != Some("github-hosted")
        || claims.build_trigger.as_deref() != Some("workflow_run")
        || claims.run_invocation_uri.as_deref() != Some(manifest.publisher.url.as_str())
    {
        return Err(Error::Unverified);
    }
    Ok(manifest)
}

fn platform() -> Result<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Ok(WINDOWS),
        ("linux", "x86_64") => Ok(LINUX),
        _ => Err(Error::UnsupportedHost),
    }
}

pub fn check(exact: Option<&str>) -> Result<Checked> {
    Ok(github::read(exact, platform()?)?.checked)
}
