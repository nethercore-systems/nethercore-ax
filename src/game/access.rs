//! Independent expectations for the linked inventory. Never read Bindings here.
use super::{
    Surface, Value,
    classification::{MEMBERSHIP, PROFILES, RESERVED},
    json,
};
use crate::{
    cartridge::{
        budget::{Budgets, CartridgeSlot},
        export::build,
    },
    game::{Context, Delivery, Game},
};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fmt::Write, fs};

const ACCESS_TEST: &str = "--lib game::vm::baseline";
#[path = "../../tests/support/access_diff.rs"]
mod access_diff;
pub(super) use access_diff::diff;

pub(super) fn completed(profile: &str, actual: Option<i32>) -> Result<i32, Value> {
    let expected = match profile {
        "Game" => 220,
        "Texture" => 113,
        p if p.starts_with("Editor.") || p == "System" => 48,
        _ => 88,
    };
    match actual {
        Some(n) if n == expected => Ok(n),
        _ => Err(diff(profile, "guest.reads", json!(expected), json!(actual))),
    }
}

pub(super) fn probe<T, E: std::fmt::Debug>(
    profile: &str,
    path: &str,
    expected: &str,
    result: Result<T, E>,
) -> T {
    result.unwrap_or_else(|error| {
        let fault: String = format!("{error:?}").chars().take(160).collect();
        panic!(
            "{}",
            diff(profile, path, json!(expected), json!({"fault":fault}))
        )
    })
}

fn expected(profile: &str, rules: &Value) -> Result<Surface, Value> {
    let doc = profile.starts_with("Document.");
    let mut rows = Surface::new();
    for (path, rule) in rules.as_object().unwrap() {
        let op = doc && path.starts_with("project.");
        let present = match rule["decision"].as_str() {
            Some("supported" | "modified") => true,
            Some("intentionally denied") => op,
            // Historical document operations, not a new qualification decision.
            Some("pending qualification") => {
                doc && (matches!(path.as_str(), "next" | "string" | "@meta.string")
                    || path.starts_with("string.")
                    || path.starts_with("@meta.string."))
            }
            _ => return Err(diff(profile, path, json!("classified"), rule.clone())),
        };
        if !present {
            continue;
        }
        let row = match rule["kind"].as_str() {
            Some("table") => {
                json!({"kind":"table","readonly":!(doc && matches!(path.as_str(), "$" | "@meta.string"))})
            }
            Some("function") => {
                let signature = super::signatures::find(path)
                    .map_or_else(|| json!("unknown"), |call| call.signature());
                json!({"kind":"function","signature":signature})
            }
            Some("string") if path == "utf8.charpattern" => {
                json!({"kind":"string","bytes":b"[\0-\x7f\xc2-\xf4][\x80-\xbf]*"})
            }
            Some("number") => {
                let value = match path.as_str() {
                    "math.pi" => std::f64::consts::PI,
                    "math.tau" => std::f64::consts::TAU,
                    "math.sqrt2" => std::f64::consts::SQRT_2,
                    "math.e" => std::f64::consts::E,
                    "math.phi" => 1.618_033_988_749_895,
                    "math.huge" => f64::INFINITY,
                    "math.nan" => f64::NAN,
                    _ => return Err(diff(profile, path, json!("known constant"), rule.clone())),
                };
                json!({"kind":"number","value":super::number(value)})
            }
            _ => return Err(diff(profile, path, json!("known grant kind"), rule.clone())),
        };
        rows.insert(path.clone(), row);
    }
    Ok(rows)
}

fn compare(profile: &str, want: &Surface, got: &Surface) -> Result<(), Value> {
    for path in want.keys().chain(got.keys()) {
        if want.get(path) != got.get(path) {
            return Err(diff(
                profile,
                path,
                json!(want.get(path)),
                json!(got.get(path)),
            ));
        }
    }
    Ok(())
}

pub(super) fn installed(profile: &str, policy: &Value, rows: &Surface) {
    expected(profile, &policy[profile])
        .and_then(|want| compare(profile, &want, rows))
        .unwrap_or_else(|error| panic!("{error}"));
}

pub(super) fn verify(policy: &Value, runs: &BTreeMap<&str, Surface>) -> Result<(), Value> {
    if let Some(extra) = runs.keys().find(|p| !PROFILES.contains(p)) {
        return Err(diff(extra, "$", json!("inactive"), json!("observed")));
    }
    for profile in PROFILES {
        let Some(rows) = runs.get(profile) else {
            return Err(diff(profile, "$", json!("completed"), Value::Null));
        };
        let rules = &policy[profile];
        // A missing pending decision would otherwise look exactly like nil.
        let paths: BTreeMap<_, _> = rules
            .as_object()
            .into_iter()
            .flatten()
            .map(|(path, rule)| (path, &rule["kind"]))
            .collect();
        let pin = format!("{:x}", Sha256::digest(serde_json::to_vec(&paths).unwrap()));
        if pin != MEMBERSHIP {
            return Err(diff(profile, "policy", json!(MEMBERSHIP), json!(pin)));
        }
        if profile.starts_with("Document.") {
            for (path, row) in rows.iter().filter(|(p, _)| p.starts_with("project.")) {
                let status = if rules[path]["decision"] == "intentionally denied" {
                    "denied"
                } else {
                    "scope"
                };
                if row["invalid_scope"] != status {
                    return Err(diff(
                        profile,
                        path,
                        json!(status),
                        row["invalid_scope"].clone(),
                    ));
                }
            }
        }
    }
    Ok(())
}

pub(super) const OUTPUT: &str = if cfg!(debug_assertions) {
    "luau-baseline.json"
} else {
    "luau-baseline-release.json"
};

pub(super) fn fresh(want: &[u8], got: &[u8]) -> Result<(), Value> {
    if want != got {
        let hash = |data: &[u8]| json!(format!("{:x}", Sha256::digest(data)));
        return Err(diff("all", OUTPUT, hash(want), hash(got)));
    }
    Ok(())
}

// Read every root and every directly addressable member. A nil parent ends
// lookup: do not count its children as independent successful nil reads.
pub(super) fn reads(profile: &str, policy: &Value) -> String {
    let rules = &policy[profile];
    let want = expected(profile, rules).unwrap_or_else(|error| panic!("{error}"));
    let mut source = String::from("local checked = 0\n");
    for path in rules.as_object().unwrap().keys() {
        if path == "$"
            || path.starts_with('@')
            // The linked-source policy permits ipairs only in a direct
            // array loop. Texture has no such grant, even in a loop.
            || (profile == "Texture" && path == "ipairs")
            || (matches!(profile, "Game" | "Texture") && RESERVED.contains(&path.as_str()))
            || path
                .split_once('.')
                .is_some_and(|(root, _)| !want.contains_key(root))
        {
            continue;
        }
        if profile == "Game" && path == "ipairs" {
            // The native generator is available only to a direct array loop.
            source.push_str(
                "for i, v in ipairs({true}) do assert(i == 1 and v, 'ipairs'); checked += 1 end\n",
            );
            continue;
        }
        let op = if want.contains_key(path) { "~=" } else { "==" };
        let eq = if path == "math.nan" && want.contains_key(path) {
            "~="
        } else {
            "=="
        };
        writeln!(
            source,
            "do local f = {path}; local t = {{ref = f}}; assert(f {op} nil and t.ref {eq} {path}, '{path}'); checked += 1 end"
        )
        .unwrap();
        if let Some(method) = path.strip_prefix("string.") {
            writeln!(
                source,
                "assert(('abc').{method} == {path}, '{path}'); checked += 1"
            )
            .unwrap();
        }
    }
    source
}

pub(super) fn game(policy: &Value) -> Game {
    crate::ax_compile_worker();
    let dir = std::env::temp_dir().join(format!("ax-access-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    for name in ["ax.toml", "mesh.json"] {
        fs::copy(format!("examples/pickup/{name}"), dir.join(name)).unwrap();
    }
    let entry = dir.join("main.luau");
    for name in RESERVED {
        let source = format!("local f = {name}");
        fs::write(&entry, &source).unwrap();
        let rejection = build(&dir).err();
        let refused = crate::game::check_source(&source).is_err();
        if !refused
            || !rejection
                .as_deref()
                .is_some_and(|s| s.contains("main.luau:1: Game reserves") && s.contains(name))
        {
            panic!(
                "{}",
                diff(
                    "Game",
                    name,
                    json!("source and export refusal"),
                    json!({"refused":refused,"export":rejection})
                )
            );
        }
    }
    // Inspect the installed environment before calling any Game API. A removed
    // binding must name the missing path, even when the real access test uses
    // it at startup. The Console runs that project unchanged in profile_access.
    let source = format!(
        r#"local ticks, receipts = 0, {{}}
        return {{
            init = function() end,
            update = function()
                {}
                ticks += 1
                receipts[ticks] = checked
                if ticks == 2 then ax.finish_match({{scores = receipts}}) end
            end,
            draw = function() end,
        }}"#,
        reads("Game", policy)
    );
    fs::write(entry, source).unwrap();
    let rom = probe("Game", "export", "accepted probe source", build(&dir));
    fs::remove_dir_all(dir).unwrap();
    let ctx = Context {
        version: 1,
        mode: "pickup-duel".into(),
        teams: vec![Some(1), Some(2)],
        seed: 2,
        params: [("spawn_distance".into(), 2)].into(),
    };
    let budgets = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&budgets);
    probe(
        "Game",
        "install",
        "valid ROM",
        slot.read_rom(rom.bytes(), Some(&ctx)),
    );
    probe(
        "Game",
        "init",
        "initialized guest environment",
        Game::from_rom(slot.installed().unwrap(), &ctx, Delivery::OfflineReplay),
    )
}

#[test]
fn drift() {
    let game = expected(
        "Game",
        &json!({"ax.input":{"decision":"supported","kind":"function"}}),
    )
    .unwrap();
    for (name, change) in [
        ("ax.input", None),
        ("ax.unregistered", Some(game["ax.input"].clone())),
        (
            "ax.input",
            Some(json!({"kind":"function","signature":{"parameters":2,"variadic":false}})),
        ),
    ] {
        let mut actual = game.clone();
        actual.remove(name);
        if let Some(row) = change {
            actual.insert(name.into(), row);
        }
        let error = compare("Game", &game, &actual).unwrap_err();
        assert_eq!(error["path"], name);
        assert_eq!(error["profile"], "Game");
        println!("{error}");
    }

    let profile = "Document.read";
    let method = "@meta.string.__index.sub";
    let function = json!({"decision":"pending qualification","kind":"function"});
    let mut rules = json!({"string.sub":function,method:function});
    let want = expected(profile, &rules).unwrap();
    for (path, change) in [
        ("string.sub", None),
        ("ax.extra", Some(json!({"kind":"function"}))),
        ("string.sub", Some(json!({"kind":"number","value":"7"}))),
        (method, Some(json!({"kind":"boolean","value":false}))),
    ] {
        let mut actual = want.clone();
        actual.remove(path);
        if let Some(row) = change {
            actual.insert(path.into(), row);
        }
        let error = compare(profile, &want, &actual).unwrap_err();
        assert_eq!(error["path"], path);
        assert_ne!(error["expected"], error["actual"]);
        println!("{error}");
    }
    rules[method]["decision"] = json!("unknown");
    for (error, path) in [
        (expected(profile, &rules).unwrap_err(), method),
        (
            verify(&json!({}), &BTreeMap::from([("Unknown", Surface::new())])).unwrap_err(),
            "$",
        ),
        (verify(&json!({}), &BTreeMap::new()).unwrap_err(), "$"),
        (
            verify(
                &json!({"Game":{}}),
                &BTreeMap::from([("Game", Surface::new())]),
            )
            .unwrap_err(),
            "policy",
        ),
        (fresh(b"current", b"stale").unwrap_err(), OUTPUT),
    ] {
        assert_eq!(error["path"], path);
        println!("{error}");
    }
}
