//! Ship ordinary source files with DevKit, never prebuilt carts or project tools.
use super::launch;
use std::{fs::File, io::Write, path::Path};

pub struct Example {
    pub name: &'static str,
    pub description: &'static str,
    pub window: bool,
    files: &'static [(&'static str, &'static [u8])],
}

pub const EXAMPLES: &[Example] = &[
    Example {
        name: "workshop",
        description: "Editable scene: place west and east under arena. Check scores with ax-devkit check.",
        window: false,
        files: &[
            (
                "ax.toml",
                include_bytes!("../examples/pickup/workshop.toml"),
            ),
            (
                "main.luau",
                include_bytes!("../examples/pickup/workshop.luau"),
            ),
            ("mesh.json", include_bytes!("../examples/pickup/mesh.json")),
        ],
    },
    Example {
        name: "materials",
        description: "Shared mesh: select west, change material from blue to red, then save.",
        window: false,
        files: &[
            (
                "ax.toml",
                include_bytes!("../examples/pickup/materials.toml"),
            ),
            (
                "main.luau",
                include_bytes!("../examples/pickup/materials.luau"),
            ),
            ("mesh.json", include_bytes!("../examples/pickup/mesh.json")),
        ],
    },
    Example {
        name: "pickup",
        description: "Playable (Windows GPU): two seats, split views, sprites and score. Focus with pointer inside, release both, press F8. Hold Space (1) or right mouse (2) to race. Release both, press together, release to restart.",
        window: true,
        files: &[
            ("ax.toml", include_bytes!("../examples/pickup/ax.toml")),
            ("main.luau", include_bytes!("../examples/pickup/round.luau")),
            ("mesh.json", include_bytes!("../examples/pickup/mesh.json")),
        ],
    },
    Example {
        name: "queries",
        description: "Nonvisual: 2D/3D lane queries, 14 neutral ticks, no controls. See receipt/report.json.",
        window: false,
        files: &[
            ("ax.toml", include_bytes!("../examples/queries/ax.toml")),
            ("main.luau", include_bytes!("../examples/queries/main.luau")),
        ],
    },
];

pub fn fresh(name: &str) -> Result<&Path, String> {
    if !launch::leaf(name) {
        return Err("choose a simple folder name in the current directory".into());
    }
    launch::create(name).map_err(|e| format!("cannot create {name}: {e}; choose a new folder"))
}

pub fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    File::create_new(path)
        .and_then(|mut file| file.write_all(bytes))
        .map_err(|e| format!("cannot write {}: {e}", path.display()))
}

impl Example {
    pub fn copy(&self, name: &str) -> Result<(), String> {
        let dir = fresh(name)?;
        for (file, bytes) in self.files {
            write(&dir.join(file), bytes)?;
        }
        write(
            &dir.join("session.json"),
            include_bytes!("../examples/pickup/session.json"),
        )
    }
}
