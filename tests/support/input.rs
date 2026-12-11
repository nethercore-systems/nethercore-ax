use ax_bench::input::{Action, ActionKind::*, ActionSchema};

pub fn schema() -> ActionSchema {
    ActionSchema::new(&[
        Action {
            name: "first",
            kind: Button,
        },
        Action {
            name: "second",
            kind: Button,
        },
        Action {
            name: "travel",
            kind: Scalar,
        },
        Action {
            name: "aim",
            kind: Vector,
        },
        Action {
            name: "motion",
            kind: Delta,
        },
        Action {
            name: "wheel",
            kind: Delta,
        },
    ])
    .unwrap()
}
