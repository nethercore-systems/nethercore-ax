//! Check and install share exactly one public release and attestation reader.
use super::{API, Archive, Asset, Checked, Error, Release, Result, valid_tag, verified};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    time::{Duration, Instant},
};
use ureq::{Agent, Body, http::Response};

// A 100-release page includes prose and every asset. The signed manifest and
// bundle are much smaller (3 KiB and 11 KiB on the initial Dev releases).
pub(super) const PAGE_BYTES: u64 = 8 << 20;
const METADATA_BYTES: u64 = 256 << 10;
const TIME: Duration = Duration::from_secs(30);
const CDN: &str =
    "https://release-assets.githubusercontent.com/github-production-release-asset/1481374669/";

#[derive(Deserialize)]
struct Candidate {
    id: u64,
    tag_name: String,
    draft: bool,
    prerelease: bool,
    published_at: Option<String>,
}

fn newest(mut page: impl FnMut(u32) -> Result<(Vec<Candidate>, bool)>) -> Result<Candidate> {
    let mut newest: Option<Candidate> = None;
    let mut tied = false;
    let mut tags = BTreeSet::new();
    let mut ids = BTreeSet::new();
    // Bound anonymous requests even if the service keeps advertising more pages.
    for number in 1..=50 {
        let (items, more) = page(number)?;
        if items.len() > 100 || (items.is_empty() && (number > 1 || more)) {
            return Err(Error::Incomplete);
        }
        for entry in items {
            if entry.draft || !entry.prerelease || !entry.tag_name.starts_with("dev-") {
                continue;
            }
            if !valid_tag(&entry.tag_name)
                || entry.id == 0
                || !valid_time(entry.published_at.as_deref())
            {
                return Err(Error::Incomplete);
            }
            // A page boundary moved. The directory may now be missing an entry.
            if !tags.insert(entry.tag_name.clone()) || !ids.insert(entry.id) {
                return Err(Error::Ambiguous);
            }
            match &newest {
                Some(best) if entry.published_at < best.published_at => {}
                Some(best) if entry.published_at == best.published_at => tied = true,
                _ => {
                    newest = Some(entry);
                    tied = false;
                }
            }
        }
        if !more {
            return if tied {
                Err(Error::Ambiguous)
            } else {
                newest.ok_or(Error::Unavailable)
            };
        }
    }
    Err(Error::Incomplete)
}

fn valid_time(value: Option<&str>) -> bool {
    // GitHub's fixed UTC timestamps compare in publication order.
    let Some(time) = value else { return false };
    let shape = b"0000-00-00T00:00:00Z";
    time.len() == shape.len()
        && time.bytes().zip(shape).all(|(byte, &part)| {
            if part == b'0' {
                byte.is_ascii_digit()
            } else {
                byte == part
            }
        })
}

fn failure(error: ureq::Error) -> Error {
    match error {
        ureq::Error::StatusCode(403 | 429) => Error::Access,
        ureq::Error::StatusCode(404) => Error::Unavailable,
        ureq::Error::Timeout(_) => Error::Timeout,
        ureq::Error::BodyExceedsLimit(_) => Error::WrongAsset,
        _ => Error::Network,
    }
}

fn page(mut response: Response<Body>) -> Result<(Vec<Candidate>, bool)> {
    if response.status() != 200 {
        return Err(Error::Incomplete);
    }
    // Never follow a supplied Link URL. Construct the next API URL ourselves.
    let mut more = false;
    let mut has_last = false;
    for header in response.headers().get_all("link") {
        for link in header.to_str().map_err(|_| Error::Incomplete)?.split(',') {
            match link.rsplit_once(';').map(|(_, rel)| rel.trim()) {
                Some("rel=\"next\"") if !more => more = true,
                Some("rel=\"last\"") => has_last = true,
                Some("rel=\"prev\"" | "rel=\"first\"") => {}
                _ => return Err(Error::Incomplete),
            }
        }
    }
    if has_last && !more {
        return Err(Error::Incomplete);
    }
    let data = body(&mut response, PAGE_BYTES)?;
    let entries = serde_json::from_slice(&data).map_err(|_| Error::Incomplete)?;
    Ok((entries, more))
}

fn asset(
    url: &str,
    get: &mut impl FnMut(&str) -> Result<Response<Body>>,
) -> Result<Response<Body>> {
    // The release URL has already been checked against the official tag and literal filename.
    let mut response = get(url)?;
    if matches!(response.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
        let location = response
            .headers()
            .get("location")
            .and_then(|v| v.to_str().ok())
            .filter(|url| url.starts_with(CDN))
            .ok_or(Error::WrongAsset)?;
        response = get(location)?;
    }
    if response.status() != 200 {
        return Err(Error::WrongAsset);
    }
    Ok(response)
}

fn body(response: &mut Response<Body>, limit: u64) -> Result<Vec<u8>> {
    response
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()
        .map_err(failure)
}

fn requests(
    time: Duration,
    active: &dyn Fn() -> Result<()>,
) -> impl FnMut(&str) -> Result<Response<Body>> {
    let agent: Agent = Agent::config_builder()
        .https_only(true)
        .proxy(None)
        .max_redirects(0)
        .user_agent("Nethercore-AX")
        .build()
        .into();
    let deadline = Instant::now() + time;
    move |url| {
        active()?;
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .ok_or(Error::Timeout)?;
        agent
            .get(url)
            .config()
            .timeout_global(Some(remaining))
            .build()
            .call()
            .map_err(failure)
    }
}

pub(super) fn read(exact: Option<&str>, platform: &str) -> Result<Publication> {
    read_while(exact, platform, &|| Ok(()))
}

pub(super) fn read_while(
    exact: Option<&str>,
    platform: &str,
    active: &dyn Fn() -> Result<()>,
) -> Result<Publication> {
    lookup(exact, platform, requests(TIME, active))
}

pub(super) fn download(kit: &Archive) -> Result<impl std::io::Read + use<>> {
    download_while(kit, &|| Ok(()))
}

pub(super) fn download_while(
    kit: &Archive,
    active: &dyn Fn() -> Result<()>,
) -> Result<impl std::io::Read + use<>> {
    let response = asset(&kit.url, &mut requests(Duration::from_secs(300), active))?;
    Ok(response
        .into_body()
        .into_with_config()
        .limit(kit.size + 1)
        .reader())
}

pub(super) fn lookup(
    exact: Option<&str>,
    platform: &str,
    mut get: impl FnMut(&str) -> Result<Response<Body>>,
) -> Result<Publication> {
    let candidate;
    let (tag, id) = match exact {
        Some(tag) if valid_tag(tag) => (tag, None),
        Some(_) => return Err(Error::InvalidTag),
        None => {
            candidate = newest(|n| page(get(&format!("{API}/releases?per_page=100&page={n}"))?))?;
            (candidate.tag_name.as_str(), Some(candidate.id))
        }
    };
    let mut response = get(&format!("{API}/releases/tags/{tag}"))?;
    if response.status() != 200 {
        return Err(Error::WrongRelease);
    }
    publication(
        tag,
        id,
        platform,
        body(&mut response, PAGE_BYTES)?,
        |file| body(&mut asset(&file.browser_download_url, &mut get)?, file.size),
    )
}

pub(super) struct Publication {
    pub checked: Checked,
    pub directory: Vec<u8>,
    pub manifest: Vec<u8>,
    pub bundle: Vec<u8>,
}

// The directory snapshot can check agreement offline. It never replaces the
// signed manifest, and cannot establish which release is newest today.
pub(super) fn publication(
    tag: &str,
    id: Option<u64>,
    platform: &str,
    directory: Vec<u8>,
    mut read: impl FnMut(&Asset) -> Result<Vec<u8>>,
) -> Result<Publication> {
    let release: Release = serde_json::from_slice(&directory).map_err(|_| Error::WrongRelease)?;
    release.validate(tag, id)?;
    let mut metadata = |name: &str| {
        let file = release.asset(name)?;
        if file.size > METADATA_BYTES {
            return Err(Error::WrongAsset);
        }
        let data = read(file)?;
        if data.len() as u64 != file.size
            || format!("sha256:{:x}", Sha256::digest(&data)) != file.digest
        {
            return Err(Error::WrongAsset);
        }
        Ok(data)
    };
    let manifest = metadata("dev.json")?;
    let bundle = metadata("dev.jsonl")?;
    let checked = verified(&manifest, &bundle)?.bind(&release, platform)?;
    Ok(Publication {
        checked,
        directory,
        manifest,
        bundle,
    })
}
