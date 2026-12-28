use std::{env, path::Path, process::Command};

fn main() {
    // `desktop` marks hosts with the interactive Console (launcher, live play,
    // windowed recordings): Windows and Linux. Win32-only calls stay on cfg(windows).
    println!("cargo::rustc-check-cfg=cfg(desktop)");
    if matches!(
        env::var("CARGO_CFG_TARGET_OS").as_deref(),
        Ok("windows" | "linux")
    ) {
        println!("cargo::rustc-cfg=desktop");
    }
    // Both applications share one Cargo build-script output per build/profile.
    // Refresh the pairing tag even for changes confined to just one binary.
    for input in [
        "Cargo.toml",
        "Cargo.lock",
        "src",
        "crates/ax-graphics",
        "crates/ax-tracker",
        "examples",
        "apps",
    ] {
        println!("cargo:rerun-if-changed={input}");
    }
    let mut tag = [0; 16];
    getrandom::getrandom(&mut tag).unwrap();
    println!(
        "cargo:rustc-env=AX_BUILD_PAIR={:032x}",
        u128::from_le_bytes(tag)
    );

    // luau0-src doesn't export its Ast headers. Resolve the same source as
    // mlua-sys, including vendored Cargo sources, without building Luau again.
    let metadata = Command::new(env::var_os("CARGO").unwrap())
        .args([
            "metadata",
            "--locked",
            "--offline",
            "--format-version=1",
            "--filter-platform",
        ])
        .arg(env::var_os("TARGET").unwrap())
        .output()
        .unwrap();
    assert!(
        metadata.status.success(),
        "{}",
        String::from_utf8_lossy(&metadata.stderr)
    );
    let meta: serde_json::Value = serde_json::from_slice(&metadata.stdout).unwrap();
    let mut packages = meta["packages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["name"] == "luau0-src");
    let package = packages.next().unwrap();
    assert!(packages.next().is_none());
    assert_eq!(
        package["version"], "0.24.1+luau748",
        "review parser productions and Game syntax corpus"
    );
    let root = Path::new(package["manifest_path"].as_str().unwrap())
        .parent()
        .unwrap()
        .join("luau");
    cc::Build::new()
        .cpp(true)
        .std("c++17")
        .include(root.join("Common/include"))
        .include(root.join("Ast/include"))
        .file("src/game/source.cpp")
        .compile("ax_source");
}
