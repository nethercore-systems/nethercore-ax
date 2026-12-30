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
