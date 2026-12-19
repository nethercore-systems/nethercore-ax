# Game queries · rays and moving bodies (partial #17)

Use `ax.query` in `update()` to find the first obstacle or all obstacles up to a limit. [Pulse](../examples/pulse/beam.luau) reflects an aimed shot off a rail. The [editable example](../examples/queries/main.luau) moves a gate on a button press. Luau owns its position, collision response and scoring. No registration, implicit scene collider, rendering, cache, native world or rollback callback.

```luau
local gate = {"box", 9, 1, {1.5,0}, {2.5,1}}
local hits, why = ax.query({"ray", 2, {0,0}, {4,0}, 6, {gate}, 1, {}, 1})
-- hits[1] = {1.5,9}; why = nil
```

Pass one dense array containing the operation, dimension, origin, direction, maximum distance, targets, category mask, excluded IDs and hit limit. The simplest box target is `{"box", id, category, worldMin, worldMax}`. The bounds supply both translation and extents with identity rotation.

Append `"normal"` to request an outward normal as the third value of each hit. Check it exists before reflecting. Here a 3–4–5 shot travels five metres to the left face of the box.

```luau
local wall = {"box", 2, 1, {4,1}, {5,4}}
local hits, why = ax.query({"ray", 2, {0,0}, {4,3}, 5, {wall}, 1, {}, 1, "normal"})
-- hits[1] = {5,2,{-1,0}}
```

## Move a body

For `overlap`, `contact` and `sweep`, slots 3–5 are world centre, shape and displacement. Use a positive radius for a ball or `{"box", halfExtents, rotation}` for a box. Half extents are the positive distances from the centre to each face, along the box's own axes. Hold orientation fixed over the displacement. A new call can use a new pose. There is no angular cast. Use zero displacement except for sweeps.

The same moving body can test a mix of stationary targets.

- `{"ball", id, category, worldCentre, radius}`
- `{"box", id, category, worldMin, worldMax}`
- `{"box", id, category, worldCentre, halfExtents, rotation}`

In 2D give the angle in radians. In 3D use a nonzero quaternion in [x, y, z, w order](adr/0017-spatial-conventions.md). AX normalizes it. Negating all four components gives the same pose. Both box target forms also work with rays. In 3D, rays, overlaps and sweeps can also select [convex hulls](#place-a-tapered-crossing).

```luau
local target = {"ball", 7, 1, {6,2}, 1}
local hits, why = ax.query({"sweep", 2, {0,2}, 1, {8,0}, {target}, 1, {}, 1})
-- hits[1] = {0.5,7,{1,0},{5,2},{5,2}}
```

A centre ray can go below a vehicle on a higher deck. Sweep the whole body to check clearance. Here the two vehicles are 2.14 m wide, 1.65 m high and 2.84 m long. The second deck is 0.75 m higher. Both approaches hit after about 0.86 m of a 1 m move. Raising the higher deck to 1.66 m clears the other vehicle.

```luau
local half, facing = {1.07,0.825,1.42}, {0,0,0,1}
local body = {"box", half, facing}
local truck = {"box", 3, 1, {0,1.575,0}, half, facing}
local hits, why = ax.query({"sweep", 3, {-3,0.825,0}, body, {1,0,0}, {truck}, 1, {}, 1})
assert(hits, why)
local hit = hits[1]
local x = -3 + (if hit then hit[1] else 1)
```

Try `body[3] = {0,0.38268343,0,0.92387953}` for 45° of yaw. Against `{"box",4,1,{-0.1,0,-0.6},{0.1,2,0.6}}` a 1.65 m move now hits the wall end at about 0.69 of the step. Straight ahead it clears. Check `hit` and `hit[3]` before using a normal. A volume moving right into the wall gets roughly +X. A body coming down onto a horizontal deck gets −Y. Move the source opposite this normal to separate. Ray normals point out of the target.

## Share a target list

When several vehicles move together, compute their proposed moves against one snapshot of the level. Pass a list of ordinary nearest requests to `ax.query`. Use the **same table** in slot 6 of every row. Here each vehicle ignores only itself. Both drivers see the original centres.

```luau
local half, q = {1.07,0.825,1.42}, {0,0,0,1}
local body = {"box",half,q}
local west = {"box",22,1,{-3,0.875,0},half,q}
local east = {"box",23,1,{3,0.875,0},half,q}
local targets = {west,east,{"box",7,1,{-0.5,0,-1},{0.5,2,1}}}
local hits, why = ax.query({
    {"sweep",3,west[4],body,{2,0,0},targets,1,{22},1},
    {"sweep",3,east[4],body,{-2,0,0},targets,1,{23},1},
})
assert(hits, why)
local left, right = hits[1][1], hits[2][1]
-- Both hit wall 7 at about 0.715 of their step.
```

Apply the results in Game, then use the updated table for the next call. This does not solve one moving vehicle against another's planned motion. For bank shots, submit all active rays together, then submit the reflected segments together. See the [two sensors](../examples/queries/main.luau).

Use 1–16 rows in one dimension. Either send rays (each may ask for a normal) or linear box sweeps (the targets may include balls). Every hit limit must be 1. Each row has its own origin, motion, category mask and exclusions. Each reply is the same hit list as a single request, in request order. Check `hits[i][1]` for a hit. A miss leaves `hits[i]` empty. AX reads each target record once, validates even the excluded ones and keeps no cache. One refusal rejects the whole call.

## Use a named slope

In a copy of Queries, append this region to `ax.toml`. It locates the centre of a 0.25 m thick, 4 m wide slab. Its top rises from (−5, 0.003) to (−1.25, 1.5) in XY. The game supplies the query ID, half length and world tilt explicitly. A mesh is optional.

```toml
[scene.fields]
query_id = "number"
half_run = "number"
tilt_z = "number"
tilt_w = "number"

[scene.records.west]
kind = "region"
translation = [-3.07865624, 0.63540842, -12.5]
properties = { query_id = 6, half_run = 2.0188802, tilt_z = 0.18876881, tilt_w = 0.98202156 }
```

```luau
local function slope(name)
    local r = ax.record(name)
    local w, p = r.world, r.properties
    return {"box", p.query_id, 1, {w[10],w[11],w[12]},
        {p.half_run,0.125,2}, {0,0,p.tilt_z,p.tilt_w}}
end
local ramp = slope("west")
-- In update()
local hits, why = ax.query({"ray",3,{-10,1.17,-12.5},{1,0,0},20,{ramp},1,{},1,"normal"})
```

Expect ID 6 after about 7.923 m, with normal (−0.371, 0.929, 0). Starting at x = −3 gives 0.923 m. At y = 1.521 the shot clears. Use that same `ramp` in a sweep. A vehicle with `body[3] = ramp[6]` can move from `{-4,1.5,-12.5}` by `{2,2*1.497/3.75,0}` without hitting it. This describes a rectangular slab. Use a hull for a surface that tapers at the sides. Game reads the region's world position here. Its visual scale and basis have no implicit collision effect.

## Place a tapered crossing

Use the same convex solid for shots and moving bodies. A hull target takes `{"hull", id, category, centre, points}`. For a rotated placement append its XYZW quaternion. Supply dense local XYZ positions in metres. AX takes their convex hull, so an indentation will be filled. Use separate targets for separate solids. The points must span a volume after conversion to binary32. Repeated and interior points count toward the budget. Input order does not break ties.

For example, put this region in a copy of Queries. The wide foot and narrow crown are independent of the visible mesh.

```toml
[scene.fields]
query_id = "number"
height = "number"

[scene.records.rise]
kind = "region"
translation = [0, 0, -12.5]
properties = {query_id=6, height=1.5}
```

```luau
local r = ax.record("rise")
local w, p = r.world, r.properties
local function ring(x, y, z)
    return {-x,y,-z}, {x,y,-z}, {x,y,z}, {-x,y,z}
end
local a,b,c,d = ring(5, 0.003, 2.2)
local e,f,g,h = ring(1.25, p.height, 1.364)
local dock = {"hull", p.query_id, 1, {w[10],w[11],w[12]}, {a,b,c,d,e,f,g,h}}

-- In update()
local targets = {dock}
local shots, why = ax.query({"ray",3,{-10,1.17,w[12]},{1,0,0},20,targets,1,{},1,"normal"})
assert(shots, why)
local body = {"box",{1.07,0.825,1.42},{0,0,0,1}}
local drops, err = ax.query({"sweep",3,{0,3,w[12]},body,{0,-3,0},targets,1,{},1})
assert(drops, err)
```

In this placement the shot reaches ID 6 after about 7.923 m. Starting at −3 gives 0.923 m. At Y = 1.521 or 1.9 m to the side in Z it clears. The box lands on the crown after 0.225 of the move. To move the dock, change its centre or orientation before the next query. Each call reads the current values again.

## Results and validation

Use two components in 2D, three in 3D. Use dense sequences without extra keys, scale fields or numeric strings. IDs are unique positive u32s; exclusions are positive u32s (duplicates harmless). Category and mask are u32 bitsets. Use mask 4294967295 and empty exclusions for every nonzero category. All targets must validate, including excluded ones. Keep only nonexcluded IDs with a nonzero category/mask intersection.

| Dimension | Operation | Target | Result |
|---|---|---|---|
| 2 / 3 | ray, any direction | solid rectangle / box at any orientation | `{distance,id}` or `{distance,id,normal}` |
| 3 | ray, any direction | solid convex hull | `{distance,id}` or `{distance,id,normal}` |
| 3 | ball or box overlap / linear sweep | solid convex hull | `{0,id}` / `{fraction,id,normal,A,B}` |
| 2 / 3 | ball or box overlap | ball or box | `{0,id}` by ID |
| 2 / 3 | ball or box contact | ball or box | `{depth,id,normal,A,B}` deepest first |
| 2 / 3 | linear ball or box sweep | stationary ball or box | `{fraction,id,normal,A,B}` earliest first |

Success returns a fresh list and nil. No hit is an empty list. Results are ordered by the returned metric (ascending distance for rays), then ascending ID. Limit 1 keeps the best hit during the scan, using the same order as the full list. All targets still need to be valid, even after a hit at distance zero. One hit per unique ID, no child or feature ties. Limit 0 still validates and charges. A refusal returns nil and one reason, with no partial hits.

- `invalid` for the wrong phase or malformed values
- `unsupported` for other operations, shapes, dimensions or output tags
- `target_limit`, `exclusion_limit` or `hit_limit` for an oversized list or requested prefix
- `batch_limit` for more than 16 requests or `target_set` for distinct target lists
- `unsupported` for mixed dimensions or operations, other group shapes or a group hit limit other than 1
- `budget` for insufficient query scratch this update

Hull sources, hull contact depth, ray/ball, distance, closest points, other shapes and cooked assets remain unavailable. Unsupported pairs refuse even if filtered out. Fatal Game work, memory and watchdog stops discard the tick.

Use [world metres](adr/0017-spatial-conventions.md). AX converts Luau geometry once to scalar binary32, rounds to nearest with ties to even and makes signed zero positive. It rejects nonfinite values and magnitudes above 1,048,576 after conversion. Except for quaternion components, subnormal inputs and nonzero values that round to zero are invalid. Bounds must increase on every axis. Volume queries convert bounds to centre and half extents in binary32. Half extents must remain normal.

Ray distances must be nonnegative. For a nonzero direction, AX computes the Euclidean length and divides the converted components in binary64, then rounds each unit component to binary32. A nonzero direction component lost to underflow or rounded to a subnormal is invalid. Axis directions normalize to exactly ±1.

For a box or hull quaternion, AX makes subnormal components positive zero after conversion and again after normalization. The rotation must still have a nonzero component after conversion. AX divides by the signed largest-magnitude component (first on ties), then normalizes in binary32. A small residual rotation can decay to zero without invalidating a ground sweep.

Parry tests solid, closed slabs. Grazing counts and starting inside or on a boundary hits at +0 even at zero range. The binary32 entry distance must fit the inclusive cap without epsilon. The entry face supplies the outward normal. A simultaneous edge or corner entry can return the opposite normalized ray direction. Interior starts and departures without an entry face omit the normal. An axis-aligned face has exact components on the min/max path. The diagonal corner control checks against the analytic unit vector within 0.000001 per component. Peers and replay must still agree exactly.

For a hull, Parry uses the extreme point along each search direction. AX sorts local vertices by X, Y and Z before the search, so tied projections always choose the same point. A hull ray starting at distance zero omits its normal. An initially intersecting hull sweep returns zero without witnesses.

Parry tests inclusive intersection first. A zero-motion sweep tests only the start. Initial intersection returns fraction +0 even moving away. Contact depth is nonnegative, zero at touch. Box pairs use the deepest point of Parry's fresh contact manifold. If face clipping gives no points, AX asks Parry for a single box contact. An initial intersection always counts. When neither method returns a point, report zero depth or fraction and omit the vectors. For ball contacts against a ball or box, AX requests predicted contact only after intersection because zero prediction can omit a touching pair. For separated sweeps, two balls use Parry's ball cast. A box or hull in the pair selects its linear support-map cast. Fractions lie in `[0,1]`.

For volumes the normal points from source A toward target B. Move A opposite it to separate. A and B are approximate world points on their respective shapes. Omit all three vectors for undefined direction (coincident centres at start, zero squared separation for balls, zero cast normal or a zero-time support-map cast without witnesses). Overlap sets and nine-field rays have no vectors. AX returns binary32 results as Luau numbers with positive zero. In returned normals and contact points, AX rounds subnormal components to positive zero. If the entire normal vanishes, it omits the vectors. Nonfinite results and subnormal distances, fractions and depths are invalid. Depth and points can exceed the input bound.

**Precision ([ADR 0007](adr/0007-deterministic-collision.md), 15 December 2026).** Pinned scalar f32 Parry defines the geometry. For unit balls, sweeping from the origin by `(8192,0)` toward `(4096,2.125)` reports a hit at 0.5 with normal `(0,1.0625)` despite 0.125 m clearance. At `(2,1/4096)` a stationary pair counts as touching. Near-ties can collapse to identical fractions: use the lower ID, not an epsilon or a higher-precision reconstruction. With identical 3D boxes of half extent 1/8192 m offset by that distance along X, clipping yields no points and the single contact reports zero depth. Overlap and the initial sweep still hit. The [characterization cases](../tests/fixtures/ball_queries.luau) record these effects in both dimensions, including translated points. Reproducibility does not imply ideal accuracy or unit-length normals.

## Development admission

Each update has 12 KiB for query results and temporary storage and 10,000 shared work units. Every call charges 128 work units before even checking arity. Dense sequences require distinct positive integer keys with highest equal to count. The bounded Game heap also bounds internal table storage.

| Request | Max targets / exclusions / hits | Scratch bytes | Extra work |
|---|---|---|---|
| Nine-field ray with both lists ≤16 | 16 / 16 / 64 | 1024 + 128 × n | 96 × n |
| Other ray with limit 1 | 64 / 64 / 1 | 64 × max(16, n, exclusions) + output × min(n, 1) | 64 × n + 32 × min(n, 1) |
| Other ray | 64 / 64 / 64 | 64 × slots + output × min(n, limit) | 96 × n |
| Ball source | 16 / 16 / 16 | 1280 + 448 × n | 192 × n |
| Box source with limit 1 | 64 / 64 / 1 | 64 × max(16, n, exclusions) + 448 × min(n, 1) + contacts | 128 × n + 32 × min(n, 1) |
| Other box source | 64 / 64 / 64 | 64 × slots + 448 × min(n, limit) + contacts | 160 × n |

Use the first matching row. Here n counts all candidates, including masked and excluded ones. The full hit buffer reserves 16 slots when both lists fit, otherwise 64. Output costs 128 bytes for each pair or 256 with a requested normal. The older short ray and ball calls keep their worst-case reservations even for zero hits. Contacts cost 864 bytes for a 3D box source with `contact` or `sweep` and zero otherwise. This covers a single reusable buffer for up to 24 manifold points. The input maxima do not guarantee admission.

Two nearest sweeps of a 3D box against 25 targets each use a total of 5,824 bytes and 6,720 work units including both base charges. A third full sweep exceeds the work budget. Allow for other queries and script work on the same tick.

For two simultaneous bank shots, ask for one hit with a normal on each segment. With 25 boxes and one excluded ID, each call reserves 1,856 bytes and 1,760 work units including the base charge. Four calls use 7,424 bytes and 7,040 units. Input, script execution and any other queries share the remaining work. With 64 boxes, one normal costs 4,352 bytes and asking for all 64 normals exceeds scratch.

For single requests, reserve scratch and charge work before reading candidate records. Fixed arrays hold IDs, exclusions and hits. Work covers validation, filtering, casting, sorting and copying. Returned tables also occupy the metered VM heap. If the initial reservation fails, only the request headers have been charged. A later refusal keeps charges already made. The next update, including a replayed one, starts fresh. These development reservations do not measure stack frames or establish permanent limits.

### Shared targets

Pay the 128-unit call charge once, plus 20 for each request header before reading the rows. After scratch admission add 16 per sweep and 2 per excluded ID, including duplicates. For each target pay 10 units to read a five-field record or 16 for a six-field record. For each target add 1 for every two requests, rounding up, for filtering and simple ray tests against min/max bounds. Other selected pairs pay the following extra charges before casting.

| Selected pair | Work units |
|---|---|
| Ray against an unposed hull / any six-field target | 2 / 4 |
| Validate and rank a ray hit | 1 |
| Box sweep against any admitted target | 16 |
| Validate and rank a sweep hit | 8 |
| Additional contact geometry for a sweep starting in intersection | 72 |

Grouped calls share the largest scan workspace required in the update. Count 256 bytes for target IDs, 4 per excluded ID and 192 per request slot (4, 8 or 16 slots, whichever fits first). Add 864 bytes for a 3D sweep group and 12 per point in its largest hull. The workspace is free for the next group when the call returns. Each miss costs 128 bytes for its empty list. A hit costs 128 bytes per plain ray, 256 per normal ray or 448 per sweep. AX checks space for all empty lists before scanning, then checks again when a hull needs more room or a row gets its first hit. A refusal during the scan quotes the full requested reply plus any workspace growth. The reserved rows hold the nearest hits until AX can reserve the entire reply together. If the results do not fit, the group spends no result bytes. Work and workspace already used still count. Add single-request reservations in full.

For example, two sweeps followed by two pairs of normal rays against 25 min/max boxes, each request excluding one ID, share a 1,896-byte workspace and reserve up to 1,920 bytes of results. Total scratch is at most 3,816 bytes. Hitting the other 24 targets with no initial intersections uses 2,621 work units across all three calls. If all those casts miss, peak scratch drops to 2,664 bytes and the cost is 2,141 units. Using separate calls for all six exceeds both budgets.

Check `limits.peak_update_work` and `limits.query_scratch.peak` against `limits.work_per_call` and `limits.query_scratch.budget` in the Console report. These are separate maxima across attempted updates, including prediction and replay. A refusal leaves its requested bytes unspent. If Game raises an error after a scratch refusal, the report identifies the last query's request and target counts, additional bytes requested and bytes already reserved. A successful retry clears that context.

A `work_budget` report names the request and target counts when known. “Needs at least” includes the first charge that failed. If a later instruction exhausted the update it instead reports the last query's debit and remaining work. DevKit can also locate that fault in the project. These measurements stay in the host.

### Convex target costs

Each hull costs 8 work units per point at decode, including points on excluded targets. Single requests reserve 12 bytes for every point. A group uses one point buffer sized to its largest hull. Each selected ray or overlap adds 2 work units per point. A selected sweep adds 4 to cover both the initial intersection and the possible cast. A group reads each target once. No persistent shape or triangulation is built. These development estimates depend on point count and selected pairs. Time and iteration count do not determine admission.

## Reproduce

Run `ax-devkit copy pulse duel` and `ax-devkit test duel --scenario crossfire`. The pilots fire together on tick 0. Both beams reflect off rail 1 and tag the other pilot. The replay delays seat one's shot by 12 ticks and checks that each pilot fires once and scores once through correction.

From the repository root run `cargo test --locked --release -p ax-core --test console queries:: -- --nocapture --test-threads=1`. The [regression](../tests/support/queries.rs) exports, moves the ROM, removes the temporary source, and starts fresh Console processes for `run` and `draw`. It uses that same ROM with two in-memory GGRS sessions. Withhold slot 1's press at tick 1 through tick 12, then deliver before tick 13. Predicted gate 9 at 1.5 m must give way to ID 3 (not 7) at 3 m. Require one restore, 12 repeated updates and a confirmed 48/11 result at tick 13.

The observer reads the whole Luau history without drawing during replay. Per tick the two integer rows encode `[2*d1,id1,2*d2,id2,dimension]` and `[2*d3,id3,maskWinner,exclusionWinner,123]`; the digits identify invalid, unsupported and scratch refusal respectively. Doubling is exact for these analytic distances; nonintegral values fail the observer. On each update a second, oblique ray hits the same ID after 5/4 of the axial distance and checks the exact outward normal. The cart checks reversed and capped prefixes, miss, positive zero and post-refusal recovery in the update itself. The first difference check rejects both a deliberately wrong tie and the discarded prediction.

The same test exports [balls.luau](../examples/queries/balls.luau) as `main.luau` with the queries manifest through DevKit, then runs the moved ROM in fresh Console processes. Gate 9 moves from 4 to 10 m, losing its 1 m penetration and changing the winning fraction from 1/4 to 1/2. Expect 48/10. Rows encode fractions × 8 instead of doubled distances, depth + 1 instead of mask and `1000 + 100*normal + 10*A + B` along the winning axis instead of error digits. Luau checks every sweep vector. The separate 3–4–5 impact control allows 0.000001 absolute error per analytic component, never for ranking or peer comparison.

Repeat the same lane with session parameter `crates = 1` for `box-sweep-v1`. Unit boxes take the place of the balls and use the same score and ordering checks. Add `group = 1` for `box-group-v1` to compare both nearest results and every witness component against the exhaustive list, including when gate 9 is excluded. The [Game controls](../tests/fixtures/ball_queries.luau) exercise mixed targets, touch, receding motion, sign-equivalent rotations, error recovery and the f32 sphere/box edge case.

For native build evidence run the [Check workflow's Game step](../.github/workflows/check.yml) with a fresh release target directory. It checks exact locked Parry 0.31.1, target-specific normal/build features (including enhanced determinism and scalar math), and actual release compiler arguments. `--check-cfg` lists possible names, not enabled features. Inspect `query-profile.json` in each copy-floor artifact for rustc, native target defaults and path-redacted arguments, and `axis-box.trace` in each tick-trace artifact for all four profiles' ROM/input identities and observations. Both host oracles and byte comparison must pass on the same candidate. Never upload raw verbose logs.

Only the baseline x86-64 Windows MSVC and Linux GNU builds are candidates. Requalify changed flags, versions or numerics; [ADR 0007](adr/0007-deterministic-collision.md) governs. This does not qualify #17's wider matrix, #55's packaged range, a hardware floor or an owner compatibility freeze.
