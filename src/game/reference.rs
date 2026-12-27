//! Author-facing projections of the verified inventory, never ROM inputs.
use super::{
    Value,
    classification::{PROFILES, RESERVED},
    generate, json, signatures,
};
use std::{fmt::Write, fs};

const REFERENCE: &str = "docs/luau-profiles.md";
const FILTER: &str = "docs/luau-filter.json";
const GAME: &str = "docs/ax-game.d.luau";

fn render(matrix: &Value) -> (String, String) {
    let build = &matrix["build"];
    let policy = &matrix["policy"];
    let variants = &matrix["observations"]["variants"];
    let mut filter = json!({"schema":1, "packages":build["packages"], "membership_sha256":build["membership_sha256"]});
    let mut text = String::from(
        "# Luau availability by profile\n\nGenerated from the [checked inventory](core-vm.md#check-installed-luau-access-340). See [Game source admission](luau-reference.md#game-source) and [AX APIs and fixtures](luau-reference.md). These are observations and scoped decisions, not compatibility promises.\n\n",
    );
    for (name, package) in build["packages"].as_object().unwrap() {
        writeln!(text, "- {name} `{}`", package["version"].as_str().unwrap()).unwrap();
    }
    writeln!(text, "\nVector width {}, Game O{}, Editor/document O{}. [Package checksums and filters](luau-filter.json). The local inventory records target, flags and test configuration.\n", build["vector_width"], build["compiler"]["Game_and_probe"]["optimization"], build["compiler"]["Editor_and_document"]["optimization"]).unwrap();
    writeln!(text, "Editor columns: clock off, allowed but unrequested, requested and granted. A refused request stops startup. Document columns: Read, Edit, EditAndSave; dropping the lease revokes captured operations. System: {}. Texture runs once per recipe in AX Core. Player does not yet load recipes. Trusted duel helpers are not Game grants.\n", matrix["System"].as_str().unwrap()).unwrap();
    text.push_str("**Yes** = supported; **Mod** = modified; **No** = intentionally denied; **Bound** = callable but operation denied; **Pending** = unqualified and absent; **Observed** = present but unqualified; **Syntax** = reserved in Game. `$` is the environment, `@meta` a lookup route and `@runtime` an upstream example, not a guest name or syntax verdict. CLI/embedding rows are negative controls, not linked standard globals.\n\n");
    text.push_str("Use `allow[profile]` for exact qualified-name suggestions only, not authorization. Check each member separately. For AX signatures in Game, use the [editor definitions](ax-game.d.luau) and [setup](luau-reference.md#game-editor-setup). Tools may still show builtins such as `print` and `math`.\n\n");
    writeln!(
        text,
        "Numbers refer to the [decision notes](#decision-notes). Game reserves `class` even when the runtime feature is off.\n\nPath | Origin | {}\n---|---{}",
        PROFILES.join(" | "),
        "|---".repeat(PROFILES.len())
    )
    .unwrap();
    let mut notes = Vec::new();
    for profile in PROFILES {
        filter["allow"][profile] = json!([]);
    }
    for (path, first) in policy["Game"].as_object().unwrap() {
        write!(text, "`{path}` | {}", first["origin"].as_str().unwrap()).unwrap();
        for profile in PROFILES {
            let row = &policy[profile][path];
            let present = variants[profile].get(path).is_some();
            let status = match (row["decision"].as_str().unwrap(), present) {
                ("supported", true) => "Yes",
                ("modified", true) => "Mod",
                ("intentionally denied", true) => "Bound",
                ("intentionally denied", false)
                    if profile == "Game" && RESERVED.contains(&path.as_str()) =>
                {
                    "Syntax"
                }
                ("intentionally denied", false) => "No",
                ("pending qualification", true) => "Observed",
                ("pending qualification", false) => "Pending",
                _ => panic!("unchecked {profile}: {path}"),
            };
            if matches!(status, "Yes" | "Mod") && path != "$" && !path.starts_with('@') {
                filter["allow"][profile]
                    .as_array_mut()
                    .unwrap()
                    .push(json!(path));
            }
            let note = format!(
                "{status}: {} ({})",
                row["rationale"].as_str().unwrap(),
                row["evidence"].as_str().unwrap()
            );
            let id = notes.iter().position(|n| n == &note).unwrap_or_else(|| {
                notes.push(note);
                notes.len() - 1
            }) + 1;
            write!(text, " | {status} {id}").unwrap();
        }
        text.push('\n');
    }
    text.push_str("\n## Decision notes\n\n");
    for (i, note) in notes.iter().enumerate() {
        writeln!(text, "{}. {note}", i + 1).unwrap();
    }
    text.push_str("\n## Disabled in this build\n\n");
    for (name, gate) in matrix["feature_off"].as_object().unwrap() {
        writeln!(text, "- `{name}`: `{}`", gate.as_str().unwrap()).unwrap();
    }
    (text, serde_json::to_string_pretty(&filter).unwrap() + "\n")
}

#[test]
#[ignore = "explicit regeneration of tracked author inputs"]
fn regenerate() {
    let (reference, filter) = render(&serde_json::from_slice(&generate()).unwrap());
    fs::write(REFERENCE, reference).unwrap();
    fs::write(FILTER, filter).unwrap();
    fs::write(GAME, signatures::declarations()).unwrap();
}

pub(super) fn check(first: &[u8], second: &[u8]) {
    let mut matrix: Value = serde_json::from_slice(first).unwrap();
    let output = render(&matrix);
    assert_eq!(output, render(&serde_json::from_slice(second).unwrap()));
    for (path, generated) in [(REFERENCE, &output.0), (FILTER, &output.1)] {
        assert!(
            fs::read_to_string(path).unwrap() == *generated,
            "stale {path}: run baseline::reference::regenerate"
        );
    }
    signatures::check(
        &fs::read_to_string(GAME)
            .expect("missing Game definitions, run baseline::reference::regenerate"),
    )
    .unwrap_or_else(|error| panic!("{error}"));
    let paths: Vec<_> = output
        .0
        .lines()
        .filter_map(|line| line.strip_prefix('`')?.split_once("` | ").map(|p| p.0))
        .collect();
    for profile in PROFILES {
        assert_eq!(
            paths,
            matrix["policy"][profile]
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>()
        );
    }
    let allows = |data: &str, profile: &str, path: &str| {
        let inputs: Value = serde_json::from_str(data).unwrap();
        inputs["allow"][profile]
            .as_array()
            .is_some_and(|names| names.contains(&json!(path)))
    };
    for (profile, yes, no) in [
        ("Game", "select", "print"),
        ("Editor.on", "editor_clock", "select"),
        ("Editor.off", "assert", "editor_clock"),
        ("Editor.unrequested", "error", "editor_clock"),
        ("Document.read", "project.read", "project.edit"),
        ("Document.edit", "project.edit", "project.save"),
        ("Document.save", "project.save", "string.format"),
        ("System", "assert", "project.read"),
        ("Texture", "buffer.fill", "math.random"),
    ] {
        assert!(allows(&output.1, profile, yes));
        assert!(!allows(&output.1, profile, no));
    }
    assert!(!allows(&output.1, "Unknown", "assert"));
    matrix["policy"]["Game"]["select"]["decision"] = json!("pending qualification");
    let changed = render(&matrix);
    assert_ne!(output.0, changed.0);
    assert!(!allows(&changed.1, "Game", "select"));
    println!(
        "{} documented paths per profile; policy control removed Game select",
        paths.len()
    );
}
