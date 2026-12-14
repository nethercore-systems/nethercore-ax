use std::{env, path::Path, process::Command};

fn main() {
    // luau0-src doesn't export its Ast headers. Resolve the same source as
    // mlua-sys, including vendored Cargo sources, without building Luau again.
    println!("cargo:rerun-if-changed=Cargo.lock");
    println!("cargo:rerun-if-changed=src/game/source.cpp");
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
