# Game queries · box-ray-v2 and ball-v1 (partial #17)

Use `ax.query` in `update()` to find the first obstacle or all obstacles up to a limit. [Pulse](../examples/pulse/beam.luau) reflects an aimed shot off a rail. The [editable example](../examples/queries/main.luau) moves a gate on a button press. Luau owns its position, collision response and scoring. No registration, implicit scene collider, rendering, cache, native world or rollback callback.

```luau
local gate = {"box", 9, 1, {1.5,0}, {2.5,1}}
local hits, why = ax.query({"ray", 2, {0,0}, {4,0}, 6, {gate}, 1, {}, 1})
-- hits[1] = {1.5,9}; why = nil
```

Pass one dense array containing the operation, dimension, origin, direction, maximum distance, targets, category mask, excluded IDs and hit limit. Each ray target is `{"box", id, category, worldMin, worldMax}`. The bounds supply both translation and extents with identity rotation.

Append `"normal"` to request an outward normal as the third value of each hit. Check it exists before reflecting. Here a 3–4–5 shot travels five metres to the left face of the box.

```luau
local wall = {"box", 2, 1, {4,1}, {5,4}}
local hits, why = ax.query({"ray", 2, {0,0}, {4,3}, 5, {wall}, 1, {}, 1, "normal"})
-- hits[1] = {5,2,{-1,0}}
```

For `overlap`, `contact` and `sweep`, replace slots 3–5 with world centre, positive radius and displacement. Require zero displacement except for sweeps. A target is `{"ball", id, category, worldCentre, positiveRadius}`. Orientation has no effect.

```luau
local target = {"ball", 7, 1, {6,2}, 1}
local hits, why = ax.query({"sweep", 2, {0,2}, 1, {8,0}, {target}, 1, {}, 1})
-- hits[1] = {0.5,7,{1,0},{5,2},{5,2}}; why = nil
```

Use two components in 2D, three in 3D. No extra keys, holes, coercions, scale or rotation fields. IDs are unique positive u32s; exclusions are positive u32s (duplicates harmless). Category and mask are u32 bitsets. Use mask 4294967295 and empty exclusions for every nonzero category. All targets must validate, including excluded ones. Keep only nonexcluded IDs with a nonzero category/mask intersection.

| Dimension | Operation | Target | Result |
|---|---|---|---|
| 2 / 3 | ray, any direction | solid axis-aligned rectangle / box | `{distance,id}` or `{distance,id,normal}` |
| 2 / 3 | circle / sphere overlap | matching circle / sphere | `{0,id}` by ID |
| 2 / 3 | circle / sphere contact | matching circle / sphere | `{depth,id,normal,A,B}` deepest first |
| 2 / 3 | linear circle / sphere sweep | matching stationary circle / sphere | `{fraction,id,normal,A,B}` earliest first |

Success returns a fresh list and nil. No hit is an empty list. Results are ordered by the returned metric (ascending distance for rays), then ascending ID. Limit 1 keeps the best hit during the scan, using the same order as the full list. All targets still need to be valid, even after a hit at distance zero. One hit per unique ID, no child or feature ties. Limit 0 still validates and charges. A refusal returns nil and one reason, with no partial hits.

- `invalid` for the wrong phase or malformed values
- `unsupported` for other operations, shapes, dimensions or output tags
- `target_limit`, `exclusion_limit` or `hit_limit` for an oversized list or requested prefix
- `budget` for insufficient query scratch this update

Mixed pairs, ray/ball, distance, closest points, rotated boxes, other shapes and cooked assets remain unavailable. Fatal Game work, memory and watchdog stops discard the tick.

[World metres](adr/0017-spatial-conventions.md); convert Luau geometry once to scalar binary32, round nearest/ties even, canonicalize signed zero to +0. Reject nonfinite, subnormal, underflow-to-zero and magnitudes above 1,048,576 after conversion. Require strictly increasing bounds in each component and nonnegative maximum distance. For a nonzero direction, compute the Euclidean length and divide the converted components in binary64, then round each unit component to binary32. Reject any nonzero component lost to underflow or rounded to a subnormal. Axis directions normalize to exactly ±1.

Parry tests solid, closed slabs. Grazing counts and starting inside or on a boundary hits at +0 even at zero range. The binary32 entry distance must fit the inclusive cap without epsilon. The entry face supplies the outward normal. A simultaneous edge or corner entry can return the opposite normalized ray direction. Interior starts and departures without an entry face omit the normal. A single-axis face has exact components. The diagonal corner control checks against the analytic unit vector within 0.000001 per component. Peers and replay must still agree exactly.

Ball pairs use that same input conversion. Parry tests inclusive intersection first. A zero-motion sweep tests only the start. Initial intersection returns fraction +0 even moving away. For contact and initial sweep geometry, ask for predicted contact only after intersection: zero prediction omits exact touch, and a penetrating cast of unit balls 1.5 m apart gives a normal of length 0.75. Contact depth is nonnegative, zero at touch. Otherwise a moving sweep uses Parry's fraction in `[0,1]` and local witnesses translated to world space at impact.

For balls the normal points from source A toward target B. Move A opposite it to separate. A and B are approximate world points on their respective shapes. Omit all three vectors for undefined direction (zero squared centre distance at start or zero cast normal). Overlap sets and nine-field rays have no vectors. Widen binary32 results to Luau numbers with positive zero; reject nonfinite or subnormal outputs. Depth and points can exceed the input bound.

**Precision ([ADR 0007](adr/0007-deterministic-collision.md), 15 December 2026).** Pinned scalar f32 Parry defines the geometry. For unit balls, sweeping from the origin by `(8192,0)` toward `(4096,2.125)` reports a hit at 0.5 with normal `(0,1.0625)` despite 0.125 m clearance. At `(2,1/4096)` a stationary pair counts as touching. Near-ties can collapse to identical fractions: use the lower ID, not an epsilon or a higher-precision reconstruction. The [characterization cases](../tests/fixtures/ball_queries.luau) record these effects in both dimensions, including translated points. Reproducibility does not imply ideal accuracy or unit-length normals.

## Development admission

Each update has 12 KiB cumulative query scratch and 10,000 shared work units. Every call charges 128 work units before even checking arity. Dense sequences require distinct positive integer keys with highest equal to count. The bounded Game heap also bounds internal table storage.

| Request | Max targets / exclusions / hits | Scratch bytes | Extra work |
|---|---|---|---|
| Nine-field ray with both lists ≤16 | 16 / 16 / 64 | 1024 + 128 × n | 96 × n |
| Other ray with limit 1 | 64 / 64 / 1 | 64 × max(16, n, exclusions) + output × min(n, 1) | 64 × n + 32 × min(n, 1) |
| Other ray | 64 / 64 / 64 | 64 × slots + output × min(n, limit) | 96 × n |
| Ball | 16 / 16 / 16 | 1280 + 448 × n | 192 × n |

Use the first matching row. Here n counts all candidates, including masked and excluded ones. The full hit buffer reserves 16 slots when both lists fit, otherwise 64. Output costs 128 bytes for each pair or 256 with a requested normal. The older short ray and ball calls keep their worst-case reservations even for zero hits.

For two simultaneous bank shots, ask for one hit with a normal on each segment. With 25 boxes and one excluded ID, each call reserves 1,856 bytes and 1,760 work units including the base charge. Four calls use 7,424 bytes and 7,040 units. Input, script execution and any other queries share the remaining work. With 64 boxes, one normal costs 4,352 bytes and asking for all 64 normals exceeds scratch.

Reserve scratch and charge work before reading candidate records. The fixed arrays hold IDs, exclusions and hits. Work covers validation, filtering, casting, sorting and copying. Returned tables also occupy the metered VM heap. Scratch refusal spends base work only. The next update, including a replayed one, starts fresh. These development reservations do not measure stack frames or establish permanent limits.

## Reproduce

Run `ax-devkit copy pulse duel` and `ax-devkit test duel --scenario crossfire`. The pilots fire together on tick 0. Both beams reflect off rail 1 and tag the other pilot. The replay delays seat one's shot by 12 ticks and checks that each pilot fires once and scores once through correction.

From the repository root run `cargo test --locked --release -p ax-core --test console queries:: -- --nocapture --test-threads=1`. The [regression](../tests/support/queries.rs) exports, moves the ROM, removes the temporary source, and starts fresh Console processes for `run` and `draw`. It uses that same ROM with two in-memory GGRS sessions. Withhold slot 1's press at tick 1 through tick 12, then deliver before tick 13. Predicted gate 9 at 1.5 m must give way to ID 3 (not 7) at 3 m. Require one restore, 12 repeated updates and a confirmed 48/11 result at tick 13.

The observer reads the whole Luau history without drawing during replay. Per tick the two integer rows encode `[2*d1,id1,2*d2,id2,dimension]` and `[2*d3,id3,maskWinner,exclusionWinner,123]`; the digits identify invalid, unsupported and scratch refusal respectively. Doubling is exact for these analytic distances; nonintegral values fail the observer. On each update a second, oblique ray hits the same ID after 5/4 of the axial distance and checks the exact outward normal. The cart checks reversed and capped prefixes, miss, positive zero and post-refusal recovery in the update itself. The first difference check rejects both a deliberately wrong tie and the discarded prediction.

The same test exports [balls.luau](../examples/queries/balls.luau) as `main.luau` with the queries manifest through DevKit, then runs the moved ROM in fresh Console processes. Gate 9 moves from 4 to 10 m, losing its 1 m penetration and changing the winning fraction from 1/4 to 1/2. Expect 48/10. Rows encode fractions × 8 instead of doubled distances, depth + 1 instead of mask and `1000 + 100*normal + 10*A + B` along the winning axis instead of error digits. Luau checks every sweep vector. The separate 3–4–5 impact control allows 0.000001 absolute error per analytic component, never for ranking or peer comparison.

For native build evidence run the [Check workflow's Game step](../.github/workflows/check.yml) with a fresh release target directory. It checks exact locked Parry 0.31.1, target-specific normal/build features (including enhanced determinism and scalar math), and actual release compiler arguments. `--check-cfg` lists possible names, not enabled features. Inspect `query-profile.json` in each copy-floor artifact for rustc, native target defaults and path-redacted arguments, and `axis-box.trace` in each tick-trace artifact for both profiles' ROM/input identities and observations. Both host oracles and byte comparison must pass on the same candidate. Never upload raw verbose logs.

Only the baseline x86-64 Windows MSVC and Linux GNU builds are candidates. Requalify changed flags, versions or numerics; [ADR 0007](adr/0007-deterministic-collision.md) governs. This does not qualify #17's wider matrix, #55's packaged range, a hardware floor or an owner compatibility freeze.
