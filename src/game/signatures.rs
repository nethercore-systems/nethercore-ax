//! The test-only contract behind the Game profile and the editor file.
//! One form per overload. Keep argument names and put nested records in the
//! Luau type prelude so the longest form describes the installed closure.
use super::{Value, json};
use std::fmt::Write;

pub(super) struct Call {
    pub path: &'static str,
    pub phase: &'static str,
    forms: &'static [&'static str],
    help: &'static str,
}

const READ: &str = "read-only Game API and context";
const UPDATE: &str = "update only";
const DRAW: &str = "draw only";
const VIEW: &str = "nil outside draw";
const RANDOM: &str =
    "host-seeded integer RNG in any Game phase. Advances during draw are discarded";

pub(super) const GAME: &[Call] = &[
    Call {
        path: "ax.session",
        phase: READ,
        forms: &["() -> AXSession"],
        help: "Read frozen match settings and initial bytes by player slot. Missing saves are nil. `local raw = ax.session().starting_saves[1]`",
    },
    Call {
        path: "ax.save",
        phase: UPDATE,
        forms: &["(slot: number, bytes: string) -> ()"],
        help: "Request up to 65536 binary bytes for a player. An empty string is present. The last save or clear per slot this tick stands after confirmation. `ax.save(1, \"v1:3\")`",
    },
    Call {
        path: "ax.clear_save",
        phase: UPDATE,
        forms: &["(slot: number) -> ()"],
        help: "Request removal of a player's save after confirmation. Starting values stay frozen. `ax.clear_save(1)`",
    },
    Call {
        path: "ax.random_u16",
        phase: RANDOM,
        forms: &["() -> number"],
        help: "Draw 0 through 65535 from the seeded stream. Draw callbacks discard advances. `local coin = ax.random_u16() % 2`",
    },
    Call {
        path: "ax.record",
        phase: READ,
        forms: &["(id: string) -> AXRecord?"],
        help: "Look up a placed record. Missing IDs return nil. `local door = ax.record(\"west\")`",
    },
    Call {
        path: "ax.nodes",
        phase: READ,
        forms: &["(id: string) -> AXNodes"],
        help: "Read a frozen model or skin hierarchy by index. Missing names give nil, ambiguous ones false. `local n = ax.nodes(\"crane\").count`",
    },
    Call {
        path: "ax.input",
        phase: UPDATE,
        forms: &["(slot: number) -> AXInput"],
        help: "Read the frozen sample for slot 1 through player_count. `local word = ax.input(1).buttons.held[1]`",
    },
    Call {
        path: "ax.held",
        phase: UPDATE,
        forms: &["(slot: number, index: number) -> boolean"],
        help: "Check button 1 through 64. `local jump = ax.held(1, 2)`",
    },
    Call {
        path: "ax.pressed",
        phase: UPDATE,
        forms: &["(slot: number, index: number) -> boolean"],
        help: "Check a rising edge on button 1 through 64. `local fire = ax.pressed(1, 1)`",
    },
    Call {
        path: "ax.released",
        phase: UPDATE,
        forms: &["(slot: number, index: number) -> boolean"],
        help: "Check a falling edge on button 1 through 64. `local drop = ax.released(1, 2)`",
    },
    Call {
        path: "ax.finish_match",
        phase: UPDATE,
        forms: &["(payload: AXOutcome) -> ()"],
        help: "Submit one outcome form with valid player or team IDs. The first result stands. `ax.finish_match({scores={2,1}})`",
    },
    Call {
        path: "ax.query",
        phase: UPDATE,
        forms: &["(request: {any}) -> ({{any}}?, AXQueryError?)"],
        help: "Pass a compact request or batch. Check for nil and a reason. `local hits, why = ax.query({\"ray\",2,{0,0},{1,0},5,boxes,1,{},1})`",
    },
    Call {
        path: "ax.query_group",
        phase: UPDATE,
        forms: &[
            "(group: AXRays) -> ({AXRayHit | false}?, AXQueryError?, string?)",
            "(group: AXSweeps) -> ({AXSweepHit | false}?, AXQueryError?, string?)",
            "(group: AXRows) -> ({AXHit | false}?, AXQueryError?, string?)",
        ],
        help: "Use one list of nearest casts. A miss is false. Check for absent normals and contact points. Refusal returns nil, reason and detail. `local hits, why, detail = ax.query_group({dimension=3, targets=walls, rows=casts})`",
    },
    Call {
        path: "ax.sound",
        phase: UPDATE,
        forms: &["(id: number, sample: string, options: AXVoice?) -> ()"],
        help: "Emit a declared sample once. Use distinct sound IDs this tick. `ax.sound(3, \"bell\", {gain=0.5})`",
    },
    Call {
        path: "ax.loop",
        phase: UPDATE,
        forms: &["(id: number, sample: string, options: AXVoice?) -> ()"],
        help: "Renew a looping sample by ID each tick. Omit it to stop. `ax.loop(8, \"motor\", {pitch=1.2})`",
    },
    Call {
        path: "ax.listener",
        phase: UPDATE,
        forms: &["(position: {number}, right: {number}, slot: number?) -> ()"],
        help: "Place a common or per-slot listener with a nonzero right vector. `ax.listener({0,0,0}, {1,0,0}, 1)`",
    },
    Call {
        path: "ax.music",
        phase: UPDATE,
        forms: &["(id: number, name: string, options: AXMusic?) -> ()"],
        help: "Start or change a declared stream or tracker. Seek in frames or module orders. `ax.music(1, \"theme\", {loop=true})`",
    },
    Call {
        path: "ax.stop_music",
        phase: UPDATE,
        forms: &["(id: number, fade: number?) -> ()"],
        help: "Stop music by ID, optionally fading over a nonnegative number of frames. `ax.stop_music(1, 4800)`",
    },
    Call {
        path: "ax.view",
        phase: VIEW,
        forms: &[
            "() -> AXView?",
            "(layout: \"shared\" | \"split\" | \"grid\") -> AXView",
        ],
        help: "Read the current camera. Choose one layout before drawing. `local screen = ax.view(\"shared\")`",
    },
    Call {
        path: "ax.is_local",
        phase: DRAW,
        forms: &["(slot: number) -> boolean"],
        help: "Check whether a valid match slot is on this Console. `local here = ax.is_local(2)`",
    },
    Call {
        path: "ax.binding",
        phase: DRAW,
        forms: &["(slot: number, action: string, index: number?) -> string?"],
        help: "Read a local control label in binding order, starting at 1. Missing or remote bindings return nil. `local key = ax.binding(1, \"jump\")`",
    },
    Call {
        path: "ax.mouse_mode",
        phase: DRAW,
        forms: &["(mode: \"free\" | \"confined\" | \"captured\") -> ()"],
        help: "Request a visible free or confined pointer, or hidden relative aiming. The first local view with a request decides. `ax.mouse_mode(\"captured\")`",
    },
    Call {
        path: "ax.canvas",
        phase: DRAW,
        forms: &["(width: number, height: number, sizing: \"uniform\"?) -> AXCanvas"],
        help: "Fit later sprites and text once per view. Earlier draws keep view pixels. Match sizes across local cameras with `ax.canvas(320, 180, \"uniform\")`.",
    },
    Call {
        path: "ax.rect",
        phase: DRAW,
        forms: &["(x: number, y: number, width: number, height: number, rgb: number) -> ()"],
        help: "Record a positive-size opaque RGB24 rectangle in the receipt. This draws no pixels. Use ax.sprite for a visible bar. `ax.rect(4, 8, 24, 3, 0xff6600)`",
    },
    Call {
        path: "ax.shader",
        phase: DRAW,
        forms: &["(id: string) -> AXShader"],
        help: "Resolve a draw-local material and its typed parameters. Pass a Canvas material to ax.sprite or ax.text, or a Surface shader to a mesh or model finish. Choose a Screen effect once per stage and view with m.screen(\"hdr\") or m.screen(\"display\"). `local m = ax.shader(\"grade\"); m.screen(\"hdr\")`",
    },
    Call {
        path: "ax.sprite",
        phase: DRAW,
        forms: &[
            "(id: number, sx: number, sy: number, sw: number, sh: number, x: number, y: number, width: number, height: number, rgba: number, clip: {number}?, material: AXShaderInstance?) -> ()",
        ],
        help: "Draw an atlas region with linear RGBA tint. Clip edges are left, top, right, bottom. Put an optional Canvas material after the clip. `ax.sprite(1, 1, 1, 1, 1, 4, 4, 16, 16, 0xffffffff)`",
    },
    Call {
        path: "ax.text_size",
        phase: DRAW,
        forms: &["(font: number, text: string) -> (number, number)"],
        help: "Return the longest line advance and total line height. `local w, h = ax.text_size(2, \"Ready\")`",
    },
    Call {
        path: "ax.text",
        phase: DRAW,
        forms: &[
            "(font: number, text: string, x: number, y: number, rgba: number, clip: {number}?, align: (\"left\" | \"center\" | \"right\")?, material: AXShaderInstance?) -> ()",
        ],
        help: "Use font 1 for digits or font 2 for printable ASCII. Draw bitmap text with linear RGBA tint. Align each line at x. Put an optional Canvas material after alignment. `ax.text(2, \"Ready\", 6, 4, 0xffffffff)`",
    },
    Call {
        path: "ax.camera",
        phase: DRAW,
        forms: &[
            "(mode: \"perspective\" | \"orthographic\", eye: {number}, target: {number}, vertical: number, near: number, far: number, fog: AXFog?) -> ()",
        ],
        help: "Set one nonvertical camera. Give a vertical angle in radians or vertical span, then 0 < near < far. Optional fog fades to linear RGB24 over 0 <= start < finish metres. `ax.camera(\"perspective\", {0,2,4}, {0,0,0}, 1, 0.1, 400, {color=0x246878, start=15, finish=288})`",
    },
    Call {
        path: "ax.project",
        phase: DRAW,
        forms: &["(point: {number}) -> (number?, number?)"],
        help: "Project world XYZ to this view’s top-left pixels. Both coordinates are nil outside the camera. `local px, py = ax.project({0,1,0})`",
    },
    Call {
        path: "ax.light",
        phase: DRAW,
        forms: &[
            "(kind: \"ambient\", options: AXAmbient) -> ()",
            "(kind: \"directional\", options: AXDirectional) -> ()",
            "(kind: \"point\", options: AXPoint) -> ()",
            "(kind: \"spot\", options: AXSpot) -> ()",
            "(kind: \"sky\", options: AXSky) -> ()",
        ],
        help: "Use a matching options table such as AXPoint. Only directional and spot lights cast shadows. `ax.light(\"point\", lamp)`",
    },
    Call {
        path: "ax.mesh",
        phase: DRAW,
        forms: &[
            "(id: string, world: AXAffine, material: AXMaterial?, options: AXMeshOptions?) -> ()",
            "(id: string, world: AXAffine, material: AXMaterial?, clip: string, seconds: number, options: AXMeshOptions?) -> ()",
            "(x: number, y: number, z: number, material: AXMaterial?, options: AXMeshOptions?) -> ()",
            "(x: number, y: number, z: number, material: AXMaterial?, clip: string, seconds: number, options: AXMeshOptions?) -> ()",
        ],
        help: "Use a declared ID and affine transform. XYZ shorthand needs at most one mesh. Adjust imported finishes without a pose. `ax.mesh(\"rack\", world, nil, {materials={Panel={shader=ax.shader(\"coat\")}}} :: AXMeshOptions)`",
    },
    Call {
        path: "ax.model",
        phase: DRAW,
        forms: &["(id: string, world: AXAffine, options: AXModel?) -> AXWorlds"],
        help: "Place a model and read world transforms by index or unique name. Use nodes for rigid models, pose for skins. `local joints = ax.model(\"pilot\", world, {pose=pose})`",
    },
    Call {
        path: "ax.sample_pose",
        phase: DRAW,
        forms: &[
            "(id: string) -> {AXJoint}",
            "(id: string, clip: string, seconds: number) -> {AXJoint}",
        ],
        help: "Return an editable local skin pose. Omit both clip and time for rest. `local pose = ax.sample_pose(\"pilot\", \"Run\", t)`",
    },
];

pub(super) fn find(path: &str) -> Option<&'static Call> {
    let name = if path == "random_u16" {
        "ax.random_u16"
    } else {
        path
    };
    GAME.iter().find(|call| call.path == name)
}

impl Call {
    pub(super) fn signature(&self) -> Value {
        // Query forwards all arguments. Save operations check exact arity.
        if matches!(self.path, "ax.query" | "ax.save" | "ax.clear_save") {
            return json!({"parameters":0,"variadic":true});
        }
        let parameters = self
            .forms
            .iter()
            .map(|s| {
                let (args, _) = s.split_once(") -> ").unwrap();
                args.matches(": ").count()
            })
            .max()
            .unwrap();
        json!({"parameters":parameters,"variadic":false})
    }
}

pub(super) fn declarations() -> String {
    let mut text = String::from(
        "-- Generated for external Game tooling by baseline::reference::regenerate.\n-- Do not import or execute this file.\n",
    );
    text.push_str(include_str!("game-types.luau"));
    text.push_str("\ndeclare ax: {\n");
    for call in GAME {
        let name = call.path.strip_prefix("ax.").unwrap();
        let phase = match call.phase {
            DRAW => "Draw only.",
            UPDATE => "Update only.",
            VIEW => "No-argument view returns nil outside draw.",
            _ => "Any phase.",
        };
        writeln!(text, "    --- {phase} {}", call.help).unwrap();
        let ty = match call.forms {
            [form] => (*form).to_owned(),
            forms => format!("({})", forms.join(")\n        & (")),
        };
        writeln!(text, "    {name}: {ty},").unwrap();
    }
    let random = find("random_u16").unwrap();
    writeln!(
        text,
        "}}\n\n--- Alias of ax.random_u16. `local roll = random_u16()`\ndeclare random_u16: {}",
        random.forms[0]
    )
    .unwrap();
    text
}

pub(super) fn check(file: &str) -> Result<(), Value> {
    let generated = declarations();
    if generated == file {
        return Ok(());
    }
    let line = generated
        .lines()
        .zip(file.lines())
        .take_while(|(a, b)| a == b)
        .count();
    let declaration = generated.lines().nth(line);
    // Each help line belongs to the declaration immediately below it.
    let binding = if declaration.is_some_and(|s| s.trim_start().starts_with("--- ")) {
        line + 1
    } else {
        line
    };
    let path = generated
        .lines()
        .take(binding + 1)
        .filter_map(|s| {
            if let Some(alias) = s.strip_prefix("export type ") {
                return alias.split_whitespace().next().map(str::to_owned);
            }
            if s == "declare ax: {" {
                return Some("ax".to_owned());
            }
            if s.starts_with("declare random_u16:") {
                return Some("random_u16".to_owned());
            }
            s.strip_prefix("    ")
                .and_then(|s| s.split_once(": "))
                .filter(|(k, _)| GAME.iter().any(|f| f.path.strip_prefix("ax.") == Some(k)))
                .map(|(k, _)| format!("ax.{k}"))
        })
        .last()
        .unwrap_or_default();
    Err(super::diff(
        "Game",
        &path,
        json!({"line":line+1, "declaration":declaration,"fix":"run baseline::reference::regenerate"}),
        json!(file.lines().nth(line)),
    ))
}

#[test]
fn stale_editor_signatures_name_the_game_binding() {
    let file = declarations();
    check(&file).unwrap();
    let stale_help = file.replace(find("ax.rect").unwrap().help, "Old rectangle help.");
    assert_eq!(check(&stale_help).unwrap_err()["path"], "ax.rect");
    for bad in [
        "input: (slot: string) -> AXInput",
        "input: (slot: number) -> number",
        "removed: () -> ()",
    ] {
        let changed = file.replace("input: (slot: number) -> AXInput", bad);
        let difference = check(&changed).unwrap_err();
        assert_eq!(difference["profile"], "Game");
        assert_eq!(difference["path"], "ax.input");
    }
}
