-- External Luau type definitions only. Do not import into a Game.
export type AXSession = {
    version: number, mode: string, seed: number, player_count: number,
    slots: {number}, teams: {number?}, params: {[string]: number},
}
export type AXUpdateOnlyInput = {
    buttons: {held: {number}, pressed: {number}, released: {number}},
    vectors: {{number}}, scalars: {number}, deltas: {{number}},
    held: number, pressed: number, released: number, axis: number, motion: {number},
}
export type AXOutcome = {draw: true} | {winners: {number}, teams: true?}
    | {scores: {number}, teams: true?} | {ranks: {number}, teams: true?}
export type AXRecord = {
    id: string, kind: string, mesh: string?, world: {number},
    properties: {[string]: number | string},
}
export type AXMaterial = {
    base: number?, roughness: number?, metallic: number?, specular: number?,
    opacity: number?, ao: number?, emission: number?, vertex_color: boolean?,
    base_map: number?, orme: number?, normal: number?,
}

declare ax: {
    session: () -> AXSession,
    random_u16: () -> number,
    record: (id: string) -> AXRecord?,
    --- Update only. Slot 1 through session().player_count; returns a read-only tick sample.
    input: (slot: number) -> AXUpdateOnlyInput,
    finish_match: (payload: AXOutcome) -> (),
    query: (ray: {any}) -> ({{number}}?, ("invalid" | "unsupported" | "budget")?),
    view: () -> {slot: number?, sample: any}?,
    rect: (x: number, y: number, w: number, h: number, rgb: number) -> (),
    mesh: (x: number, y: number, z: number, color: number | AXMaterial, clip: string?, seconds: number?) -> (),
    canvas: (w: number, h: number) -> (),
    sprite: (id: number, sx: number, sy: number, sw: number, sh: number, x: number, y: number, w: number, h: number, rgba: number, clip: {number}?) -> (),
    text: (font: number, text: string, x: number, y: number, rgba: number, clip: {number}?) -> (),
}

declare random_u16: () -> number
