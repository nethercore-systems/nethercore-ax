//! Public AX archives emitted by tools/kit_support.py. Never unpack arbitrary paths.
use super::{Checked, Error, File, Product, Result, store};
use crate::launch;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Read, Seek},
    path::Path,
};

// Current kits are about 22 MiB compressed with fewer than 60 files. Bound
// both the transfer and the work of decoding even for a valid signed release.
pub(super) const MAX_DOWNLOAD: u64 = 256 << 20;
const MAX_EXPANDED: u64 = 512 << 20;
const MAX_FILES: usize = 1024;
const SUMS: &str = "SHA256SUMS";
pub(super) const DIRS: [&str; 6] = [
    "apps",
    "docs",
    "authoring",
    "authoring/textures",
    "examples",
    "examples/frames",
];

const PLAYER: &str = "ax-console.exe";

impl Product {
    fn dirs(self) -> &'static [&'static str] {
        match self {
            Self::Kit => &DIRS,
            #[cfg(windows)]
            Self::Player => &["docs"],
        }
    }
}

struct Members<'a> {
    product: Product,
    build: &'a Checked,
    output: Option<&'a Path>,
    files: BTreeMap<String, File>,
    names: BTreeSet<String>,
    remaining: u64,
}

impl<'a> Members<'a> {
    fn new(product: Product, build: &'a Checked, output: Option<&'a Path>) -> Self {
        Self {
            product,
            build,
            output,
            files: BTreeMap::new(),
            names: BTreeSet::new(),
            remaining: MAX_EXPANDED,
        }
    }

    fn add(&mut self, raw: &[u8], size: u64, mode: u32, input: impl Read) -> Result<()> {
        let name = std::str::from_utf8(raw).map_err(|_| Error::InvalidArchive)?;
        let (dir, leaf) = name.rsplit_once('/').unwrap_or(("", name));
        // Only the expected applications can carry execute permission. No archive
        // entry chooses a directory, a drive, a device or a second spelling.
        let permitted = match dir {
            "" if matches!(name, "LICENSE-MIT" | "LICENSE-APACHE" | SUMS) => true,
            "docs" if leaf.ends_with("-LICENSE.txt") || leaf == "symphonia-SOURCES.txt" => true,
            _ if self.product != Product::Kit => name == PLAYER,
            "" => name == "START.md",
            "apps" => self.build.applications.contains_key(leaf),
            "docs" => {
                leaf.ends_with(".md") || matches!(leaf, "ax-game.d.luau" | "luau-filter.json")
            }
            "authoring/textures" => leaf.ends_with(".luau") || leaf.ends_with(".toml"),
            "examples/frames" => matches!(leaf, "ax.toml" | "main.luau") || leaf.ends_with(".json"),
            _ => false,
        };
        if !permitted
            || launch::leaf(leaf).is_err()
            || leaf.contains(' ')
            || mode != permissions(name)
            || size == 0
            || size > self.remaining
            || self.files.len() >= MAX_FILES
            || !self.names.insert(name.to_ascii_lowercase())
        {
            return Err(Error::InvalidArchive);
        }
        self.remaining -= size;
        let mut source = ax_core::peer::Hashed(input.take(size + 1), Sha256::new());
        let bytes = if let Some(root) = self.output {
            let mut file = fs::File::create_new(root.join(name))?;
            let written = io::copy(&mut source, &mut file)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                file.set_permissions(fs::Permissions::from_mode(mode))?;
            }
            file.sync_all()?;
            written
        } else {
            io::copy(&mut source, &mut io::sink())?
        };
        if bytes != size {
            return Err(Error::InvalidArchive);
        }
        self.files.insert(
            name.to_owned(),
            File {
                size,
                sha256: format!("{:x}", source.1.finalize()),
            },
        );
        Ok(())
    }

    fn finish(&self) -> Result<()> {
        // Cover all the kit's own entries, including historical notices. The
        // current checkout is not an inventory of an earlier signed build.
        let required: &[&str] = if self.product == Product::Kit {
            for (name, identity) in &self.build.applications {
                if self.files.get(&format!("apps/{name}")) != Some(identity) {
                    return Err(Error::InvalidArchive);
                }
            }
            &[
                "START.md",
                "docs/console.md",
                "docs/ax-game.d.luau",
                "docs/texture-generation.md",
                "examples/frames/ax.toml",
                "examples/frames/main.luau",
                "authoring/textures/rgba.luau",
            ]
        } else {
            if self.files.get(PLAYER) != self.build.applications.get(PLAYER) {
                return Err(Error::InvalidArchive);
            }
            &[PLAYER, "docs/symphonia-SOURCES.txt"]
        };
        for required in ["LICENSE-MIT", "LICENSE-APACHE"]
            .into_iter()
            .chain(required.iter().copied())
        {
            if !self.files.contains_key(required) {
                return Err(Error::InvalidArchive);
            }
        }
        let mut sums = format!("# AX {}\n", self.build.revision);
        for (name, file) in &self.files {
            if name != SUMS {
                sums.push_str(&format!("{}  {name}\n", file.sha256));
            }
        }
        let expected = File {
            size: sums.len() as u64,
            sha256: format!("{:x}", Sha256::digest(sums.as_bytes())),
        };
        if self.files.get(SUMS) != Some(&expected) {
            return Err(Error::InvalidArchive);
        }
        Ok(())
    }

    fn compare(mut self, root: &Path) -> Result<Vec<String>> {
        let mut verified = Vec::with_capacity(self.files.len());
        let dirs = self.product.dirs();
        for dir in std::iter::once("").chain(dirs.iter().copied()) {
            let path = if dir.is_empty() {
                root.to_owned()
            } else {
                root.join(dir)
            };
            if !store::directory(&path)? {
                return Err(Error::Changed);
            }
            for entry in fs::read_dir(path)? {
                let entry = entry?;
                let leaf = entry
                    .file_name()
                    .into_string()
                    .map_err(|_| Error::Changed)?;
                let name = if dir.is_empty() {
                    leaf
                } else {
                    format!("{dir}/{leaf}")
                };
                if dirs.contains(&name.as_str()) {
                    continue;
                }
                let expected = self.files.remove(&name).ok_or(Error::Changed)?;
                let file = store::open(&entry.path(), expected.size)?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    if file.metadata()?.permissions().mode() & 0o7777 != permissions(&name) {
                        return Err(Error::Changed);
                    }
                }
                if !matches_file(&file, expected.size, &expected.sha256)? {
                    return Err(Error::Changed);
                }
                verified.push(name);
            }
        }
        if !self.files.is_empty() {
            return Err(Error::Changed);
        }
        Ok(verified)
    }
}

fn permissions(name: &str) -> u32 {
    if name.starts_with("apps/") || name == PLAYER {
        0o755
    } else {
        0o644
    }
}

fn matches_file(file: &fs::File, size: u64, hash: &str) -> Result<bool> {
    Ok(file.metadata()?.len() == size
        && format!("{:x}", launch::file_hash(file.take(size + 1))?) == hash)
}

pub(super) fn inspect(
    mut archive: fs::File,
    product: Product,
    build: &Checked,
    output: &Path,
    install: bool,
) -> Result<Vec<String>> {
    archive.rewind()?;
    let expected = product.archive(build)?;
    if expected.size > MAX_DOWNLOAD || !matches_file(&archive, expected.size, &expected.sha256)? {
        return Err(Error::WrongAsset);
    }
    archive.rewind()?;
    if install {
        launch::create(output)?;
        for dir in product.dirs() {
            launch::create(&output.join(dir))?;
        }
    }
    let mut members = Members::new(product, build, install.then_some(output));
    decode(archive, &mut members)?;
    members.finish()?;
    if install {
        Ok(Vec::new())
    } else {
        members.compare(output)
    }
}

#[test]
fn restrict_members_before_reading_their_content() {
    let data = super::tests::sample();
    let release = serde_json::from_value(super::tests::directory(&data, b"x", b"y")).unwrap();
    let checked = serde_json::from_value::<super::Manifest>(data)
        .unwrap()
        .bind(&release, super::WINDOWS)
        .unwrap();
    let mut members = Members::new(Product::Kit, &checked, None);
    members
        .add(b"docs/console.md", 1, 0o644, &b"x"[..])
        .unwrap();
    for name in [
        "docs/console.md",
        "docs/Console.md",
        "/START.md",
        "../START.md",
        "docs/../x.md",
        "docs/CON.md",
        r"docs/a\b.md",
        "docs/x:y.md",
        "apps/tool.exe",
        "docs//a.md",
    ] {
        let mut input = &b"x"[..];
        assert_eq!(
            members.add(name.as_bytes(), 1, 0o644, &mut input),
            Err(Error::InvalidArchive),
            "{name}"
        );
        assert_eq!(input, b"x");
    }
    for (name, size, mode) in [
        ("apps/ax-console.exe", 1, 0o644),
        ("START.md", 1, 0o755),
        ("START.md", MAX_EXPANDED + 1, 0o644),
    ] {
        assert_eq!(
            members.add(name.as_bytes(), size, mode, &b"x"[..]),
            Err(Error::InvalidArchive)
        );
    }
}

#[cfg(windows)]
fn decode(file: fs::File, members: &mut Members<'_>) -> Result<()> {
    use zip::{CompressionMethod, ZipArchive};
    let mut zip = ZipArchive::new(io::BufReader::new(file)).map_err(|_| Error::InvalidArchive)?;
    if zip.len() > MAX_FILES || zip.offset() != 0 || !zip.comment().is_empty() {
        return Err(Error::InvalidArchive);
    }
    // Also rejects duplicate names, overlaps and unlisted local headers.
    zip.validate_header_consistency()
        .map_err(|_| Error::InvalidArchive)?;
    for i in 0..zip.len() {
        let mut item = zip.by_index(i).map_err(|_| Error::InvalidArchive)?;
        let mode = item.unix_mode().ok_or(Error::InvalidArchive)?;
        if mode & !0o777 != 0o100000
            || item.encrypted()
            || !item.is_file()
            || item.compression() != CompressionMethod::Deflated
            || item.extra_data().is_some_and(|x| !x.is_empty())
        {
            return Err(Error::InvalidArchive);
        }
        let name = item.name_raw().to_vec();
        members.add(&name, item.size(), mode & 0o777, &mut item)?;
    }
    Ok(())
}

#[cfg(unix)]
fn decode(file: fs::File, members: &mut Members<'_>) -> Result<()> {
    use io::BufRead;
    let mut tar = tar::Archive::new(flate2::bufread::GzDecoder::new(io::BufReader::new(file)));
    // Raw entries keep links and extension headers visible for refusal.
    for item in tar.entries().map_err(|_| Error::InvalidArchive)?.raw(true) {
        let item = item.map_err(|_| Error::InvalidArchive)?;
        let header = item.header();
        if header.entry_type().as_byte() != b'0' || header.link_name_bytes().is_some() {
            return Err(Error::InvalidArchive);
        }
        let name = header.path_bytes().into_owned();
        let mode = header.mode().map_err(|_| Error::InvalidArchive)?;
        members.add(&name, item.size(), mode, item)?;
    }
    // tar stops at the first zero block. Finish the producer's 10 KiB record
    // and gzip trailer, refusing a second stream or non-padding bytes.
    let mut gzip = tar.into_inner();
    let mut tail = Vec::new();
    gzip.by_ref()
        .take(10241)
        .read_to_end(&mut tail)
        .map_err(|_| Error::InvalidArchive)?;
    if !(512..=10240).contains(&tail.len())
        || !tail.len().is_multiple_of(512)
        || tail.iter().any(|&b| b != 0)
        || !gzip.into_inner().fill_buf()?.is_empty()
    {
        return Err(Error::InvalidArchive);
    }
    Ok(())
}
