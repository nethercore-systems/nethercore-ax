//! One test-only bridge for the pinned Luau conformance fixture.
//! No VM, parser or policy clone: raw execution uses `game::vm::baseline`, and
//! the exported Game uses the ordinary DevKit/Console path.
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs, path::PathBuf};

pub const MANIFEST: &str = "tests/luau_conformance.json";

pub fn workspace() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub fn manifest() -> Value {
    let path = workspace().join(MANIFEST);
    let bytes = fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let value: Value =
        serde_json::from_slice(&bytes).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    assert_eq!(
        value["schema"], 1,
        "unsupported conformance manifest schema"
    );
    value
}

pub struct Fragment {
    pub id: String,
    pub fixture_path: String,
    pub fixture: String,
    pub fixture_sha256: String,
    pub slices: Vec<Value>,
    pub expected: BTreeMap<String, Value>,
}

pub fn load_fragment() -> Fragment {
    let manifest = manifest();
    let fragments = manifest["shared_fragments"]
        .as_array()
        .expect("shared_fragments array");
    let entry = fragments
        .iter()
        .find(|f| f["id"] == "arithmetic_closure")
        .expect("arithmetic_closure shared fragment");
    let fixture_path = entry["fixture"].as_str().unwrap().to_owned();
    let path = workspace().join(&fixture_path);
    let fixture = fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let fixture_sha256 = hex(fixture.as_bytes());
    assert_eq!(
        fixture_sha256,
        entry["fixture_sha256"].as_str().unwrap(),
        "immutable shared fragment changed: {fixture_path}"
    );
    let expected = entry["expected"]
        .as_object()
        .expect("typed expected transcript")
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    Fragment {
        id: entry["id"].as_str().unwrap().to_owned(),
        fixture_path,
        fixture,
        fixture_sha256,
        slices: entry["upstream_slices"]
            .as_array()
            .expect("upstream_slices")
            .clone(),
        expected,
    }
}

pub fn raw_source(fixture: &str) -> String {
    format!("return {{ guard = (function()\n{fixture}\nend)() }}\n")
}

pub fn filter_transcript(rows: BTreeMap<String, Value>) -> BTreeMap<String, Value> {
    rows.into_iter()
        .filter(|(k, _)| k == "guard" || k.starts_with("guard."))
        .collect()
}

fn show(value: Option<&Value>) -> String {
    value.map_or_else(|| "<missing>".into(), Value::to_string)
}

/// Compare the complete typed outcome. Missing/extra fields and a zero-row
/// observation are failures, never silent skips.
pub fn check_transcript(
    expected: &BTreeMap<String, Value>,
    actual: &BTreeMap<String, Value>,
) -> Result<(), String> {
    if expected.is_empty() || actual.is_empty() {
        return Err("typed transcript is empty (zero executed)".into());
    }
    for path in expected
        .keys()
        .chain(actual.keys())
        .collect::<std::collections::BTreeSet<_>>()
    {
        if expected.get(path) != actual.get(path) {
            return Err(format!(
                "typed transcript mismatch at {path}: expected {}, actual {}",
                show(expected.get(path)),
                show(actual.get(path))
            ));
        }
    }
    Ok(())
}

fn lua_quote(text: &str) -> String {
    let mut out = String::from("\"");
    for byte in text.as_bytes() {
        out.push_str(&format!("\\{byte:03}"));
    }
    out.push('"');
    out
}

fn access(path: &str) -> String {
    let mut expr = String::from("__result");
    if path == "guard" {
        return expr;
    }
    let rest = path.strip_prefix("guard.").expect("guard path");
    for key in rest.split('.') {
        assert!(
            !key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'),
            "unsupported key {key}"
        );
        expr.push_str(&format!("[\"{key}\"]"));
    }
    expr
}

fn assertion(path: &str, row: &Value) -> String {
    let expr = access(path);
    let message = lua_quote(path);
    let kind = row["kind"].as_str().expect("row kind");
    match kind {
        "table" => {
            let readonly = row["readonly"].as_bool().expect("table readonly flag");
            format!(
                "assert(type({expr}) == \"table\" and table.isfrozen({expr}) == {readonly}, {message})"
            )
        }
        "boolean" => {
            let value = row["value"].as_bool().expect("boolean value");
            format!("assert(type({expr}) == \"boolean\" and {expr} == {value}, {message})")
        }
        "number" => {
            let value = row["value"].as_str().expect("number text");
            let check = match value {
                "-0" => format!("1 / ({expr}) == -math.huge"),
                "inf" => format!("({expr}) == math.huge"),
                "-inf" => format!("({expr}) == -math.huge"),
                "nan" => format!("({expr}) ~= ({expr})"),
                literal => format!("({expr}) == {literal}"),
            };
            format!("assert(type({expr}) == \"number\" and {check}, {message})")
        }
        "string" => {
            let bytes = row["bytes"].as_array().expect("string bytes");
            let mut encoded = String::from("\"");
            for byte in bytes {
                encoded.push_str(&format!("\\{:03}", byte.as_u64().unwrap()));
            }
            encoded.push('"');
            format!("assert(type({expr}) == \"string\" and {expr} == {encoded}, {message})")
        }
        other => panic!("unsupported typed row kind {other} at {path}"),
    }
}

/// Wrap the immutable fragment in an ordinary Game entry whose init checks
/// every recorded typed outcome, including table readonly state. No source line
/// of the fragment is rewritten. Extra result keys are not enumerated here; the
/// raw VM test compares the exact key set.
pub fn game_source(fixture: &str, expected: &BTreeMap<String, Value>) -> String {
    let mut source = String::from("local function __check()\n  local __result = (function()\n");
    source.push_str(fixture);
    if !fixture.ends_with('\n') {
        source.push('\n');
    }
    source.push_str("  end)()\n");
    for (path, row) in expected {
        source.push_str("  ");
        source.push_str(&assertion(path, row));
        source.push('\n');
    }
    source.push_str("end\nreturn {\n  init = function() __check() end,\n  update = function() ax.finish_match({ draw = true }) end,\n  draw = function() end,\n}\n");
    source
}

pub fn mismatched(expected: &BTreeMap<String, Value>, path: &str) -> BTreeMap<String, Value> {
    let mut changed = expected.clone();
    let row = changed
        .get_mut(path)
        .unwrap_or_else(|| panic!("missing {path}"));
    if row["kind"] == "table" {
        let readonly = row["readonly"].as_bool().expect("table readonly flag");
        row["readonly"] = Value::Bool(!readonly);
    } else if let Some(value) = row.get_mut("value") {
        let next = match &*value {
            Value::String(text) if text == "-0" => Value::String("1".into()),
            Value::String(text) if text.parse::<f64>().is_ok() => {
                Value::String((text.parse::<f64>().unwrap() + 1.0).to_string())
            }
            Value::String(text) => Value::String(format!("{text}x")),
            Value::Bool(v) => Value::Bool(!*v),
            other => other.clone(),
        };
        *value = next;
    } else if let Some(bytes) = row.get_mut("bytes") {
        let values = bytes.as_array_mut().unwrap();
        let first = values[0].as_u64().unwrap();
        values[0] = Value::from((first + 1) % 256);
    } else {
        panic!("no mutable leaf at {path}");
    }
    changed
}
