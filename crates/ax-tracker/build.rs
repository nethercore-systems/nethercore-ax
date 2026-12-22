//! Unmodified MIT release, with IT enabled. No host library or network access.
//! https://downloads.sourceforge.net/project/xmp/libxmp/4.7.4/libxmp-lite-4.7.4.tar.gz
//! https://github.com/libxmp/libxmp/releases/tag/libxmp-4.7.4
use sha2::{Digest, Sha256};
use std::{env, fs, path::PathBuf, process::Command};

fn main() {
    let release = "libxmp-lite-4.7.4";
    let tar = format!("{release}.tar.gz");
    for input in [&tar[..], "player.c", "quota.h"] {
        println!("cargo:rerun-if-changed={input}");
    }
    let digest = Sha256::digest(fs::read(&tar).unwrap());
    assert_eq!(
        format!("{digest:x}"),
        "d4b6108b6e8c7ecc106403bc4bab28fb46686867a7b5247567371ad557634c12"
    );
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    assert!(
        Command::new("cmake")
            .args(["-E", "tar", "xzf"])
            .arg(env::current_dir().unwrap().join(tar))
            .current_dir(&out)
            .status()
            .unwrap()
            .success()
    );
    let root = out.join(release);

    // Use the lite release's own source list and static build flags. Only
    // libxmp gets the allocation hooks. Never interpose on host allocations.
    let mut c = cc::Build::new();
    c.include(".")
        .include(root.join("include/libxmp-lite"))
        .include(root.join("src"))
        .define("LIBXMP_STATIC", None)
        .define("LIBXMP_CORE_PLAYER", None)
        .warnings(false);
    if c.get_compiler().is_like_msvc() {
        c.define("_USE_MATH_DEFINES", None).flag("/FIquota.h");
    } else {
        c.define("_REENTRANT", None)
            .flag("-include")
            .flag("quota.h");
    }
    let list = fs::read_to_string(root.join("cmake/libxmp-sources.cmake")).unwrap();
    c.files(
        list.split_whitespace()
            .filter(|s| s.ends_with(".c"))
            .map(|s| root.join(s)),
    )
    .file("player.c")
    .compile("xmp-lite");
}
