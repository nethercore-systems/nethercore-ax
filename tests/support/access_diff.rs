use serde_json::{Value, json};

pub fn diff(profile: &str, path: &str, expected: Value, actual: Value) -> Value {
    let release = if cfg!(debug_assertions) {
        ""
    } else {
        " --release"
    };
    let test = super::ACCESS_TEST;
    json!({"profile":profile,"path":path,"expected":expected,"actual":actual,
        "reproduce":format!("cargo test --locked{release} -p ax-bench {test} -- --nocapture")})
}
