//! Ship ordinary source files with DevKit, never prebuilt carts or project tools.
use super::launch;
use std::{fs::File, io::Write, path::Path};

pub struct Example {
    pub name: &'static str,
    pub capability: &'static str,
    pub description: &'static str,
    pub window: bool,
    files: &'static [(&'static str, &'static [u8])],
}

const DUEL_SESSION: (&str, &[u8]) = (
    "session.json",
    include_bytes!("../../examples/pickup/session.json"),
);

pub const EXAMPLES: &[Example] = &[
    Example {
        name: "workshop",
        capability: "Scenes",
        description: "Place west and east under arena. Check reports their amounts as scores once they meet the target.",
        window: false,
        files: &[
            (
                "ax.toml",
                include_bytes!("../../examples/pickup/workshop.toml"),
            ),
            (
                "main.luau",
                include_bytes!("../../examples/pickup/workshop.luau"),
            ),
            (
                "mesh.json",
                include_bytes!("../../examples/pickup/mesh.json"),
            ),
            DUEL_SESSION,
        ],
    },
    Example {
        name: "materials",
        capability: "Materials",
        description: "Shared mesh: select west, change material from blue to red, then save.",
        window: false,
        files: &[
            (
                "ax.toml",
                include_bytes!("../../examples/pickup/materials.toml"),
            ),
            (
                "main.luau",
                include_bytes!("../../examples/pickup/materials.luau"),
            ),
            (
                "mesh.json",
                include_bytes!("../../examples/pickup/mesh.json"),
            ),
            DUEL_SESSION,
        ],
    },
    Example {
        name: "pickup",
        capability: "Local play",
        description: "Playable (Windows GPU): focus with pointer inside, release both controls, press F8. Hold Space (1) or right mouse (2) to race. A pickup scores one point. Release both, press together, release to restart.",
        window: true,
        files: &[
            ("ax.toml", include_bytes!("../../examples/pickup/ax.toml")),
            (
                "main.luau",
                include_bytes!("../../examples/pickup/round.luau"),
            ),
            (
                "tests.json",
                include_bytes!("../../examples/pickup/round-tests.json"),
            ),
            (
                "frames.json",
                include_bytes!("../../examples/pickup/frames.json"),
            ),
            (
                "mesh.json",
                include_bytes!("../../examples/pickup/mesh.json"),
            ),
            DUEL_SESSION,
        ],
    },
    Example {
        name: "queries",
        capability: "2D/3D queries",
        description: "Nonvisual: 2D/3D lane queries, 14 neutral ticks, no controls. Expected scores: 126 and 3.",
        window: false,
        files: &[
            ("ax.toml", include_bytes!("../../examples/queries/ax.toml")),
            (
                "main.luau",
                include_bytes!("../../examples/queries/main.luau"),
            ),
            (
                "tests.json",
                include_bytes!("../../examples/queries/tests.json"),
            ),
            DUEL_SESSION,
        ],
    },
    Example {
        name: "room",
        capability: "3D room",
        description: "Press F8 with both controls released. Hold Space or right mouse to orbit each view. First to reach the target wins.",
        window: true,
        files: &[
            ("ax.toml", include_bytes!("../../examples/pickup/room.toml")),
            (
                "main.luau",
                include_bytes!("../../examples/pickup/room.luau"),
            ),
            ("ROOM.txt", include_bytes!("../../examples/pickup/ROOM.txt")),
            (
                "frames.json",
                include_bytes!("../../examples/pickup/room-frames.json"),
            ),
            (
                "block/mesh.json",
                include_bytes!("../../examples/pickup/block/mesh.json"),
            ),
            (
                "globe/mesh.json",
                include_bytes!("../../examples/pickup/globe/mesh.json"),
            ),
            (
                "tests.json",
                include_bytes!("../../examples/pickup/room-tests.json"),
            ),
            DUEL_SESSION,
        ],
    },
    Example {
        name: "riders",
        capability: "2D race",
        description: "Release both controls and press F8. Hold Space or right mouse to race to the gate. Restart for another race.",
        window: true,
        files: &[
            (
                "ax.toml",
                include_bytes!("../../examples/pickup/riders.toml"),
            ),
            (
                "main.luau",
                include_bytes!("../../examples/pickup/riders.luau"),
            ),
            (
                "tests.json",
                include_bytes!("../../examples/pickup/tests.json"),
            ),
            (
                "frames.json",
                include_bytes!("../../examples/pickup/riders-frames.json"),
            ),
            (
                "riders.png",
                include_bytes!("../../examples/pickup/riders.png"),
            ),
            DUEL_SESSION,
        ],
    },
    Example {
        name: "flight",
        capability: "3D race",
        description: "Release both controls and press F8. Hold Space or right mouse to move the kites and race. Restart to reset.",
        window: true,
        files: &[
            (
                "ax.toml",
                include_bytes!("../../examples/pickup/flight.toml"),
            ),
            (
                "main.luau",
                include_bytes!("../../examples/pickup/riders.luau"),
            ),
            (
                "tests.json",
                include_bytes!("../../examples/pickup/tests.json"),
            ),
            (
                "frames.json",
                include_bytes!("../../examples/pickup/flight-frames.json"),
            ),
            (
                "riders.png",
                include_bytes!("../../examples/pickup/riders.png"),
            ),
            (
                "kite/mesh.gltf",
                include_bytes!("../../examples/pickup/kite/mesh.gltf"),
            ),
            (
                "kite/mesh.bin",
                include_bytes!("../../examples/pickup/kite/mesh.bin"),
            ),
            (
                "wing/mesh.gltf",
                include_bytes!("../../examples/pickup/wing/mesh.gltf"),
            ),
            (
                "wing/mesh.bin",
                include_bytes!("../../examples/pickup/wing/mesh.bin"),
            ),
            DUEL_SESSION,
        ],
    },
    Example {
        name: "pulse",
        capability: "Inputs",
        description: "Pulse: F8 to join. P1 WASD to steer, arrows to aim, Space to fire, E to guard. P2 pad sticks, South and East. Test dodge or bank. Hear the engine move and the shot ring off the rail.",
        window: cfg!(windows),
        files: &[
            ("ax.toml", include_bytes!("../../examples/pulse/ax.toml")),
            (
                "bank.toml",
                include_bytes!("../../examples/pulse/bank.toml"),
            ),
            (
                "drive.wav",
                include_bytes!("../../examples/pulse/drive.wav"),
            ),
            ("fire.wav", include_bytes!("../../examples/pulse/fire.wav")),
            ("hit.wav", include_bytes!("../../examples/pulse/hit.wav")),
            ("bank.wav", include_bytes!("../../examples/pulse/bank.wav")),
            (
                "main.luau",
                include_bytes!("../../examples/pulse/main.luau"),
            ),
            (
                "beam.luau",
                include_bytes!("../../examples/pulse/beam.luau"),
            ),
            (
                "session.json",
                include_bytes!("../../examples/pulse/session.json"),
            ),
            (
                "tests.json",
                include_bytes!("../../examples/pulse/tests.json"),
            ),
            (
                "frames.json",
                include_bytes!("../../examples/pulse/frames.json"),
            ),
        ],
    },
    Example {
        name: "winch",
        capability: "Articulated models",
        description: "Release both controls and press F8. Press Space or right mouse as your marker crosses white. Closest drop wins.",
        window: true,
        files: &[
            ("ax.toml", include_bytes!("../../examples/winch/ax.toml")),
            (
                "main.luau",
                include_bytes!("../../examples/winch/main.luau"),
            ),
            (
                "tests.json",
                include_bytes!("../../examples/winch/tests.json"),
            ),
            (
                "frames.json",
                include_bytes!("../../examples/winch/frames.json"),
            ),
            (
                "crane/mesh.glb",
                include_bytes!("../../examples/winch/crane/mesh.glb"),
            ),
            (
                "lamp/mesh.json",
                include_bytes!("../../examples/pickup/globe/mesh.json"),
            ),
            DUEL_SESSION,
        ],
    },
    Example {
        name: "cue",
        capability: "Soundtrack",
        description: "Cue Desk. Release the controls and press F8. Tap Space as the square crosses white. A second player on this computer uses right mouse. Tap after the last beat to play again. Test encore for a late note across the music loop.",
        window: cfg!(windows),
        files: &[
            ("ax.toml", include_bytes!("../../examples/cue/ax.toml")),
            ("main.luau", include_bytes!("../../examples/cue/main.luau")),
            (
                "session.json",
                include_bytes!("../../examples/cue/session.json"),
            ),
            (
                "tests.json",
                include_bytes!("../../examples/cue/tests.json"),
            ),
            (
                "encore.toml",
                include_bytes!("../../examples/cue/encore.toml"),
            ),
            (
                "title.wav",
                include_bytes!("../../tests/fixtures/media-kit/title-loop.wav"),
            ),
            (
                "coin.wav",
                include_bytes!("../../tests/fixtures/media-kit/pickup.wav"),
            ),
        ],
    },
];

pub fn leaf(name: &str) -> Result<&Path, String> {
    launch::leaf(name).map_err(|rule| format!("Invalid folder name: {rule}"))?;
    Ok(Path::new(name))
}

pub fn write(dir: &Path, name: &str, bytes: &[u8]) -> Result<(), String> {
    File::create_new(dir.join(name))
        .and_then(|mut file| file.write_all(bytes))
        .map_err(|e| format!("cannot write {name}: {e}"))
}

impl Example {
    pub fn copy(&self, dir: &Path) -> Result<(), String> {
        launch::create(dir).map_err(|e| match e.kind() {
            std::io::ErrorKind::AlreadyExists => "Folder already exists. Choose a new name.".into(),
            _ => format!("Cannot create folder: {e}. Choose a new name."),
        })?;

        let mut folders = std::collections::BTreeSet::new();
        for (file, bytes) in self.sources() {
            if let Some((folder, _)) = file.split_once('/')
                && folders.insert(folder)
            {
                launch::create(&dir.join(folder))
                    .map_err(|e| format!("Cannot create {folder}: {e}"))?;
            }
            write(dir, file, bytes)?;
        }
        Ok(())
    }

    pub fn sources(&self) -> impl Iterator<Item = (&'static str, &'static [u8])> {
        self.files.iter().copied()
    }
}
