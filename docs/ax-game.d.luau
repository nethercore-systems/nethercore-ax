-- Generated for external Game tooling by baseline::reference::regenerate.
-- Do not import or execute this file.
export type AXShaderValue = number | boolean | {number}
export type AXShaderParameter = {name: string, kind: string, default: AXShaderValue}
export type AXShaderInstance = {
    set: (AXShaderParameter, AXShaderValue?) -> (),
    get: (AXShaderParameter) -> AXShaderValue,
    screen: ("hdr" | "display") -> (),
}
export type AXShader = AXShaderInstance & {
    parameter: (string) -> AXShaderParameter,
    instance: () -> AXShaderInstance,
}
export type AXSession = {
    version: number, mode: string, seed: number, player_count: number,
    slots: {number}, teams: {number?}, params: {[string]: number},
    starting_saves: {string?},
}
export type AXInput = {
    buttons: {held: {number}, pressed: {number}, released: {number}},
    vectors: {{number}}, scalars: {number}, deltas: {{number}},
    held: number, pressed: number, released: number, axis: number, motion: {number},
}
-- Separate team and individual forms. An optional flag on each union member
-- rejects legal {scores={1,2}} literals in luau-lsp 1.71.0.
export type AXOutcome = {draw: true}
    | {winners: {number}} | {winners: {number}, teams: true}
    | {scores: {number}} | {scores: {number}, teams: true}
    | {ranks: {number}} | {ranks: {number}, teams: true}
export type AXView = {
    slot: number?, sample: any, local_slots: {number}, local_count: number,
    shared: boolean, width: number, height: number, aspect: number, fit: boolean,
}
export type AXCanvas = {x: number, y: number, width: number, height: number, scale: number}
export type AXVoice = {
    gain: number?, pitch: number?, pan: number?, listener_gain: {[number]: number}?,
    position: {number}?, distance: number?,
}
export type AXMusic = {gain: number?, loop: boolean?, seek: number?, fade: number?}

-- Affine matrices use three column vectors followed by XYZ translation.
export type AXAffine = {number}
export type AXMaterialBinding = {[number]: string}
export type AXShape = {
    id: number, kind: string, category: number, parts: number,
    min: {number}, max: {number},
}
export type AXRecord = {
    id: string, kind: string, mesh: string?, material: AXMaterialBinding?, world: AXAffine,
    properties: {[string]: number | string}, shape: AXShape?,
}
export type AXJoint = {translation: {number}, rotation: {number}, scale: {number}}
export type AXNode = AXJoint & {name: string, parent: number?, primitives: number}
export type AXNodes = {count: number, index: {[string]: number | false | nil}, [number]: AXNode}
export type AXWorlds = {[number | string]: AXAffine}
export type AXLocal = {
    translation: {number}?, rotation: {number}?, scale: {number}?,
    visible: boolean?, cast_shadow: boolean?,
}
export type AXFinish = {tint: number?, emission_scale: number?, shader: AXShaderInstance?}
export type AXFinishes = {[string | number]: AXFinish}
export type AXModel = {
    clips: {[string]: number}?, nodes: {[string]: AXLocal}?, pose: {AXJoint}?,
    material: AXMaterialBinding?, materials: AXFinishes?, glow: number?, visible: boolean?, cast_shadow: boolean?,
}
export type AXMaterial = number | {glow: number} | AXPaint | AXMaterialBinding
export type AXPaint = {
    base: number?, roughness: number?, metallic: number?, specular: number?,
    opacity: number?, ao: number?, vertex_color: boolean?, blend: ("alpha" | "additive")?,
    emission: (number | {number})?, emissive_map: number?, base_map: number?, orm: number?, normal: number?,
}
export type AXMeshOptions = {source: {number}?, cast_shadow: boolean?, materials: AXFinishes?}
export type AXFog = {color: number, start: number, finish: number}
export type AXAmbient = {color: number?, intensity: number?}
export type AXDirectional = AXAmbient & {toward: {number}, shadows: boolean?}
export type AXPoint = AXAmbient & {position: {number}, range: number}
export type AXSpot = AXPoint & {direction: {number}, inner: number?, outer: number?, shadows: boolean?}
export type AXSky = AXAmbient & {id: string, yaw: number?}

-- Compact positional queries have heterogeneous rows. Use named groups for typed access.
export type AXQueryError = "invalid" | "unsupported" | "target_limit" | "exclusion_limit"
    | "hit_limit" | "batch_limit" | "target_set" | "budget"
export type AXCast = {origin: {number}, mask: number, exclude: {number}, limit: number}
export type AXRay = AXCast & {direction: {number}, distance: number, normal: boolean}
export type AXSweep = AXCast & {body: {any}, motion: {number}}
export type AXTarget = AXShape | {read [number]: unknown}
export type AXTargets = {dimension: number, read targets: {read [number]: AXTarget}}
export type AXRays = AXTargets & {rays: {AXRay}}
export type AXSweeps = AXTargets & {sweeps: {AXSweep}}
export type AXRows = AXTargets & {rows: {AXRay | AXSweep}}
export type AXRayHit = {id: number, part: number?, distance: number, normal: {number}?}
export type AXSweepHit = {
    id: number, part: number?, fraction: number, normal: {number}?, source_point: {number}?, target_point: {number}?,
}
export type AXHit = AXRayHit | AXSweepHit

declare ax: {
    --- Any phase. Read frozen match settings and initial bytes by player slot. Missing saves are nil. `local raw = ax.session().starting_saves[1]`
    session: () -> AXSession,
    --- Update only. Request up to 65536 binary bytes for a player. An empty string is present. The last save or clear per slot this tick stands after confirmation. `ax.save(1, "v1:3")`
    save: (slot: number, bytes: string) -> (),
    --- Update only. Request removal of a player's save after confirmation. Starting values stay frozen. `ax.clear_save(1)`
    clear_save: (slot: number) -> (),
    --- Any phase. Draw 0 through 65535 from the seeded stream. Draw callbacks discard advances. `local coin = ax.random_u16() % 2`
    random_u16: () -> number,
    --- Any phase. Look up a placed record. Missing IDs return nil. `local door = ax.record("west")`
    record: (id: string) -> AXRecord?,
    --- Any phase. Read a frozen model or skin hierarchy by index. Missing names give nil, ambiguous ones false. `local n = ax.nodes("crane").count`
    nodes: (id: string) -> AXNodes,
    --- Update only. Read the frozen sample for slot 1 through player_count. `local word = ax.input(1).buttons.held[1]`
    input: (slot: number) -> AXInput,
    --- Update only. Check button 1 through 64. `local jump = ax.held(1, 2)`
    held: (slot: number, index: number) -> boolean,
    --- Update only. Check a rising edge on button 1 through 64. `local fire = ax.pressed(1, 1)`
    pressed: (slot: number, index: number) -> boolean,
    --- Update only. Check a falling edge on button 1 through 64. `local drop = ax.released(1, 2)`
    released: (slot: number, index: number) -> boolean,
    --- Update only. Submit one outcome form with valid player or team IDs. The first result stands. `ax.finish_match({scores={2,1}})`
    finish_match: (payload: AXOutcome) -> (),
    --- Update only. Pass a compact request or batch. Check for nil and a reason. `local hits, why = ax.query({"ray",2,{0,0},{1,0},5,boxes,1,{},1})`
    query: (request: {any}) -> ({{any}}?, AXQueryError?),
    --- Update only. Use one list of nearest casts. A miss is false. Check for absent normals and contact points. Refusal returns nil, reason and detail. `local hits, why, detail = ax.query_group({dimension=3, targets=walls, rows=casts})`
    query_group: ((group: AXRays) -> ({AXRayHit | false}?, AXQueryError?, string?))
        & ((group: AXSweeps) -> ({AXSweepHit | false}?, AXQueryError?, string?))
        & ((group: AXRows) -> ({AXHit | false}?, AXQueryError?, string?)),
    --- Update only. Emit a declared sample once. Use distinct sound IDs this tick. `ax.sound(3, "bell", {gain=0.5})`
    sound: (id: number, sample: string, options: AXVoice?) -> (),
    --- Update only. Renew a looping sample by ID each tick. Omit it to stop. `ax.loop(8, "motor", {pitch=1.2})`
    loop: (id: number, sample: string, options: AXVoice?) -> (),
    --- Update only. Place a common or per-slot listener with a nonzero right vector. `ax.listener({0,0,0}, {1,0,0}, 1)`
    listener: (position: {number}, right: {number}, slot: number?) -> (),
    --- Update only. Start or change a declared stream or tracker. Seek in frames or module orders. `ax.music(1, "theme", {loop=true})`
    music: (id: number, name: string, options: AXMusic?) -> (),
    --- Update only. Stop music by ID, optionally fading over a nonnegative number of frames. `ax.stop_music(1, 4800)`
    stop_music: (id: number, fade: number?) -> (),
    --- No-argument view returns nil outside draw. Read the current camera. Choose one layout before drawing. `local screen = ax.view("shared")`
    view: (() -> AXView?)
        & ((layout: "shared" | "split" | "grid") -> AXView),
    --- Draw only. Check whether a valid match slot is on this Console. `local here = ax.is_local(2)`
    is_local: (slot: number) -> boolean,
    --- Draw only. Read a local control label in binding order, starting at 1. Missing or remote bindings return nil. `local key = ax.binding(1, "jump")`
    binding: (slot: number, action: string, index: number?) -> string?,
    --- Draw only. Request a visible free or confined pointer, or hidden relative aiming. The first local view with a request decides. `ax.mouse_mode("captured")`
    mouse_mode: (mode: "free" | "confined" | "captured") -> (),
    --- Draw only. Fit later sprites and text once per view. Earlier draws keep view pixels. Match sizes across local cameras with `ax.canvas(320, 180, "uniform")`.
    canvas: (width: number, height: number, sizing: "uniform"?) -> AXCanvas,
    --- Draw only. Record a positive-size opaque RGB24 rectangle in the receipt. This draws no pixels. Use ax.sprite for a visible bar. `ax.rect(4, 8, 24, 3, 0xff6600)`
    rect: (x: number, y: number, width: number, height: number, rgb: number) -> (),
    --- Draw only. Resolve a draw-local material and its typed parameters. Pass a Canvas material to ax.sprite or ax.text, or a Surface shader to a mesh or model finish. Choose a Screen effect once per stage and view with m.screen("hdr") or m.screen("display"). `local m = ax.shader("grade"); m.screen("hdr")`
    shader: (id: string) -> AXShader,
    --- Draw only. Draw an atlas region with linear RGBA tint. Clip edges are left, top, right, bottom. Put an optional Canvas material after the clip. `ax.sprite(1, 1, 1, 1, 1, 4, 4, 16, 16, 0xffffffff)`
    sprite: (id: number, sx: number, sy: number, sw: number, sh: number, x: number, y: number, width: number, height: number, rgba: number, clip: {number}?, material: AXShaderInstance?) -> (),
    --- Draw only. Return the longest line advance and total line height. `local w, h = ax.text_size(2, "Ready")`
    text_size: (font: number, text: string) -> (number, number),
    --- Draw only. Use font 1 for digits or font 2 for printable ASCII. Draw bitmap text with linear RGBA tint. Align each line at x. Put an optional Canvas material after alignment. `ax.text(2, "Ready", 6, 4, 0xffffffff)`
    text: (font: number, text: string, x: number, y: number, rgba: number, clip: {number}?, align: ("left" | "center" | "right")?, material: AXShaderInstance?) -> (),
    --- Draw only. Set one nonvertical camera. Give a vertical angle in radians or vertical span, then 0 < near < far. Optional fog fades to linear RGB24 over 0 <= start < finish metres. `ax.camera("perspective", {0,2,4}, {0,0,0}, 1, 0.1, 400, {color=0x246878, start=15, finish=288})`
    camera: (mode: "perspective" | "orthographic", eye: {number}, target: {number}, vertical: number, near: number, far: number, fog: AXFog?) -> (),
    --- Draw only. Project world XYZ to this view’s top-left pixels. Both coordinates are nil outside the camera. `local px, py = ax.project({0,1,0})`
    project: (point: {number}) -> (number?, number?),
    --- Draw only. Use a matching options table such as AXPoint. Only directional and spot lights cast shadows. `ax.light("point", lamp)`
    light: ((kind: "ambient", options: AXAmbient) -> ())
        & ((kind: "directional", options: AXDirectional) -> ())
        & ((kind: "point", options: AXPoint) -> ())
        & ((kind: "spot", options: AXSpot) -> ())
        & ((kind: "sky", options: AXSky) -> ()),
    --- Draw only. Use a declared ID and affine transform. XYZ shorthand needs at most one mesh. Adjust imported finishes without a pose. `ax.mesh("rack", world, nil, {materials={Panel={shader=ax.shader("coat")}}} :: AXMeshOptions)`
    mesh: ((id: string, world: AXAffine, material: AXMaterial?, options: AXMeshOptions?) -> ())
        & ((id: string, world: AXAffine, material: AXMaterial?, clip: string, seconds: number, options: AXMeshOptions?) -> ())
        & ((x: number, y: number, z: number, material: AXMaterial?, options: AXMeshOptions?) -> ())
        & ((x: number, y: number, z: number, material: AXMaterial?, clip: string, seconds: number, options: AXMeshOptions?) -> ()),
    --- Draw only. Place a model and read world transforms by index or unique name. Use nodes for rigid models, pose for skins. `local joints = ax.model("pilot", world, {pose=pose})`
    model: (id: string, world: AXAffine, options: AXModel?) -> AXWorlds,
    --- Draw only. Return an editable local skin pose. Omit both clip and time for rest. `local pose = ax.sample_pose("pilot", "Run", t)`
    sample_pose: ((id: string) -> {AXJoint})
        & ((id: string, clip: string, seconds: number) -> {AXJoint}),
}

--- Alias of ax.random_u16. `local roll = random_u16()`
declare random_u16: () -> number
