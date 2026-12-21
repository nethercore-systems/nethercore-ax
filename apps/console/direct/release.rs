//! A release may admit exactly one tested counterpart. The peer never
//! supplies a key or a certificate, and replays still use the local hash.
use crate::{Failure, Result, launch};
use aws_lc_rs::signature::{ED25519, UnparsedPublicKey};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use std::{env, fs, io::Read};

type Hash = [u8; 32];
const DOMAIN: &[u8; 16] = b"AX.console.pair\x01";
const SIZE: usize = 16 + 32 + 32 + 64;

pub(super) struct Build {
    pub local: Hash,
    pub companion: Option<Hash>,
}

impl Build {
    pub fn current() -> Result<Self> {
        let local = launch::current_hash()
            .map_err(|_| Failure::host("hash_failed", "console"))?
            .into();
        let companion = option_env!("AX_PAIR_PUBLIC_KEY").and_then(|key| {
            if !cfg!(all(
                target_arch = "x86_64",
                any(windows, target_os = "linux")
            )) {
                return None;
            }
            let path = env::current_exe().ok()?.with_file_name("ax-console.pair");
            let meta = fs::symlink_metadata(&path).ok()?;
            if !meta.is_file() || meta.len() != SIZE as u64 {
                return None;
            }
            let mut bytes = [0; SIZE];
            fs::File::open(path).ok()?.read_exact(&mut bytes).ok()?;
            let key: Hash = URL_SAFE_NO_PAD.decode(key).ok()?.try_into().ok()?;
            verified(&bytes, &key, local, cfg!(windows))
        });
        Ok(Self { local, companion })
    }

    pub fn accepts(&self, hash: Hash) -> bool {
        hash == self.local || self.companion == Some(hash)
    }
}

fn verified(bytes: &[u8; SIZE], key: &Hash, local: Hash, windows: bool) -> Option<Hash> {
    let (list, signature) = bytes.split_at(80);
    UnparsedPublicKey::new(&ED25519, key)
        .verify(list, signature)
        .ok()?;
    let win = list[16..48].try_into().ok()?;
    let linux = list[48..].try_into().ok()?;
    let (here, other) = if windows { (win, linux) } else { (linux, win) };
    (list.starts_with(DOMAIN) && here == local && other != local).then_some(other)
}

#[test]
fn a_signed_pair_is_local_to_its_release_platform_and_exact_binaries() {
    use aws_lc_rs::signature::{Ed25519KeyPair, KeyPair};

    let signer = Ed25519KeyPair::generate().unwrap();
    let key = signer.public_key().as_ref().try_into().unwrap();
    let win = [1; 32];
    let linux = [2; 32];
    let mut bytes = [0; SIZE];
    bytes[..16].copy_from_slice(DOMAIN);
    bytes[16..48].copy_from_slice(&win);
    bytes[48..80].copy_from_slice(&linux);
    let sign = |bytes: &mut [u8; SIZE]| {
        let (list, signature) = bytes.split_at_mut(80);
        signature.copy_from_slice(signer.sign(list).as_ref());
    };
    sign(&mut bytes);
    assert_eq!(verified(&bytes, &key, win, true), Some(linux));
    assert_eq!(verified(&bytes, &key, linux, false), Some(win));
    assert_eq!(verified(&bytes, &key, linux, true), None);
    assert_eq!(verified(&bytes, &key, [3; 32], false), None);
    assert_eq!(verified(&bytes, &[4; 32], win, true), None);
    for pos in [48, 80, SIZE - 1] {
        let mut changed = bytes;
        changed[pos] ^= 1;
        assert_eq!(verified(&changed, &key, win, true), None);
    }
    bytes[15] ^= 1;
    sign(&mut bytes);
    assert_eq!(verified(&bytes, &key, win, true), None);
}
