# Game queries · axis-box-v1 (#219) and ball-v1 (#17)

Use `ax.query` in `update()` to find the first obstacle in a lane, or all obstacles up to a limit. The [editable example](../examples/queries/main.luau) moves a gate on a button press. Luau owns its position, collision response and scoring. No registration, implicit scene collider, rendering, cache, native world or rollback callback.

```luau
local gate = {"box", 9, 1, {1.5,0}, {2.5,1}}
local hits, why = ax.query({"ray", 2, {0,0}, {4,0}, 6, {gate}, 1, {}, 1})
-- hits[1] = {1.5,9}; why = nil
```

Pass exactly one dense array. For rays: operation, dimension, origin, direction, maximum distance, targets, category mask, excluded IDs, hit limit. Each ray target is `{"box", id, category, worldMin, worldMax}`. The bounds supply both translation and extents with identity rotation.

For `overlap`, `contact` and `sweep`, slots 3–5 are the source ball's world centre, positive radius and displacement (zero vector required except for sweeps). A target is `{"ball", id, category, worldCentre, positiveRadius}`. Orientation has no effect. For example:

```luau
local target = {"ball", 7, 1, {6,2}, 1}
local hits, why = ax.query({"sweep", 2, {0,2}, 1, {8,0}, {target}, 1, {}, 1})
-- hits[1] = {0.5,7,{1,0},{5,2},{5,2}}; why = nil
```

Use two components in 2D, three in 3D. No extra keys, holes, coercions, scale or rotation fields. IDs are unique positive u32s; exclusions are positive u32s (duplicates harmless). Category and mask are u32 bitsets. Use mask 4294967295 and empty exclusions for every nonzero category. All targets must validate, including excluded ones. Keep only nonexcluded IDs with a nonzero category/mask intersection.

| Dimension | Operation | Target | Result |
|---|---|---|---|
| 2 | axis ray (±X or ±Y) | solid axis-aligned rectangle | ordered distance/ID pairs |
| 3 | axis ray (±X, ±Y or ±Z) | solid axis-aligned box | ordered distance/ID pairs |
| 2 / 3 | circle / sphere overlap | circle / sphere of same dimension | `{0,id}` by ID |
| 2 / 3 | circle / sphere contact | circle / sphere of same dimension | `{depth,id,normal,A,B}` deepest first (least signed separation) |
| 2 / 3 | linear circle / sphere sweep | stationary circle / sphere of same dimension | `{fraction,id,normal,A,B}` earliest first |

Success returns a fresh list and nil. No hit is an empty list. Sort the exhaustive scan by exact metric (ascending distance for rays), then ascending ID before taking a prefix; 1 means nearest, 0 still validates and charges. One hit per unique ID, so no child, feature or witness tie remains. A refusal returns nil and `invalid` (including wrong phase, malformed or out-of-range data), `unsupported` (other operation/shape tags, dimensions or oblique rays) or `budget` (insufficient query scratch). No partial results. Mixed pairs, ray/ball, distance, closest points, capsules, hulls, compounds and meshes (either sidedness) are not enabled. The normal fatal Game work, memory and watchdog stops still discard the tick.

[World metres](adr/0017-spatial-conventions.md); convert Luau geometry once to scalar binary32, round nearest/ties even, canonicalize signed zero to +0. Reject nonfinite, subnormal, underflow-to-zero and magnitudes above 1,048,576 after conversion. Require strictly increasing bounds in each component and nonnegative maximum distance. A nonzero single-axis direction normalizes to exactly ±1 on that axis. Parry uses solid, closed slabs: boundary grazing counts, starts inside or on the boundary return +0 even at zero range. Compare the binary32 entry distance to the inclusive cap without epsilon. Reject invalid returned distances. Oblique normalization and corner rounding are outside this profile.

Ball pairs use the same input conversion. Accumulate products of the original binary32 components exactly, before rounding centre differences or radius sums. For centre offset `d = B − A` and radius sum `r`, the start intersects iff `g = |d|² − r² ≤ 0`. Unit balls at `(2,0)` touch; even `(2,2^-27)` misses. Evaluate penetration as `−g / (r + |d|)` to preserve tiny depths, +0 at touch. Zero displacement tests only the start. Initial intersection gives fraction +0 even when moving away.

For separated starts use displacement `v`, `p = d·v`, `s = |v|²`. A nonpositive `p` misses. When `p ≥ s`, positive `g − 2p + s` misses and zero enters at 1. Otherwise require `D = p² − sg ≥ 0` (including tangency). All signs are exact, including the segment test before narrowing. Evaluate `g / (p + √D)` in binary64 for the first root; Parry supplies contact geometry at that pose. Round the fraction to binary32 only for ordering and return.

For a moving hit derive the A-to-B entry offset independently of rounded travel: `[v × (d × v) + v√D] / s` (zero Z in 2D). Compute `d × v` exactly from the inputs before converting to binary64. Each term after division is bounded by the radius sum. For sums below 2^-60, uniformly scale the moving pair and offset by 2^80 for Parry so the squared separation stays normal.

World witnesses use the widened direction `n` checked against Parry, not translated binary32 local points. At initial tangency use `(A rB + B rA) / r` with exact products. Otherwise construct the smaller ball's surface point (`A(t) + rA n` or `B − rB n`) and use `pointA − pointB = depth n` before narrowing. Depth here is the initial penetration even for a start-hit sweep, and zero at moving first touch. When A is smaller, recover its entry centre from its unchanged perpendicular projection and `A(t)·v = q − √D`, `q = B·v`. For positive `q` use `(q² − D)/(q + √D)` with an exact numerator.

The two orthogonal projections are each bounded by the entry centre's magnitude, not travel. Thus before final binary32 rounding, absolute roundoff scales with binary64 precision times the smaller centre magnitude plus the smaller radius, and additionally the penetration for the other point. This avoids amplifying normal error by the larger radius at shallow contact. World-coordinate rounding can still hide separations below one binary32 spacing; the depth is computed independently.

Normal points from source A toward target B; separate A in the opposite direction. Coincident centres omit all three vectors, not an arbitrary axis. Rays and overlap sets have no vectors. Results are binary32 widened to Luau numbers with positive zero; depth and world points may exceed the input bound. Reject nonfinite or subnormal outputs and positive depths or times that round to zero. Parry's strict contact test gets a prediction margin only to extract geometry after acceptance. Return `invalid`, not a miss, for an entry fraction outside `(0,1]` from a separated start or ill-conditioned geometry: squared normal length and each component against the widened centre offset divided by expected distance must agree within 0.00001. These guards are not peer comparison tolerances.

## Development admission

- Each call first charges 128 units to the current Game dispatch, even before arity or type checks. This covers fixed fields and bounded key inspection. At most 16 targets, 16 exclusions and a limit of 0–16; key checks use distinct positive indices and maximum equal to count, not a table length hint. The bounded Game heap also bounds Luau's internal table storage.
- Before reading candidate records or casting, reserve 1,024 + 128 × target count bytes cumulatively against 12 KiB per update, then 96 work units per target in the shared 10,000-unit meter. The fixed allowance covers the 16 box, exclusion and hit slots; per-target allowance includes worst-case output even for zero limit. Actual returned tables also occupy the metered VM heap. Work includes bounded duplicate and exclusion scans, one cast, ordering and copying. No native heap or persistent geometry. A scratch refusal consumes base work but not the refused bytes. Replayed ticks start fresh, not with the discarded tick's balance.
- Ball calls share those same ledgers. Reserve 1,280 + 448 × target count bytes and 320 units per target even when filtered or capped. The fixed allowance covers 16 hits, IDs and exclusions plus reusable predicate storage (three six-digit i64 coefficients and twelve i128 accumulator bins). Per-target costs include three vector tables and 192 units for geometry and scan work plus 128 for the bounded predicate: at most 25 component products, 36 paired digit products and fixed carry passes, no adaptive retry. Moving geometry reuses the discriminant bins for at most one six-digit square (36 digit products), one dot and two sets of three minors (at most 27 component products). These are reversible development reservations, not measured stack frames or permanent machine limits. Four full ray batches fit scratch; a heavier simulation can exhaust shared work sooner.

## Reproduce

From the repository root run `cargo test --locked --release -p ax-bench --test cpu_player queries:: -- --nocapture --test-threads=1`. The [regression](../tests/support/queries.rs) exports, moves the ROM, removes the temporary source, and runs cold CPU and draw Players. It uses that same ROM with two in-memory GGRS sessions. Withhold slot 1's press at tick 1 through tick 12, then deliver before tick 13. Predicted gate 9 at 1.5 m must give way to ID 3 (not 7) at 3 m. Require one restore, 12 repeated updates and a confirmed 48/11 result at tick 13.

The observer reads the whole Luau history without drawing during replay. Per tick the two integer rows encode `[2*d1,id1,2*d2,id2,dimension]` and `[2*d3,id3,maskWinner,exclusionWinner,123]`; the digits identify invalid, unsupported and scratch refusal respectively. Doubling is exact for these analytic distances; nonintegral values fail the observer. The cart checks reversed and capped prefixes, miss, positive zero and post-refusal recovery in the update itself. The first difference check rejects both a deliberately wrong tie and the discarded prediction.

The same test exports [balls.luau](../examples/queries/balls.luau) as `main.luau` with the queries manifest. Gate 9 moves from 4 to 10 m, losing its overlap and 1 m penetration and changing the first sweep fraction from 1/4 to 1/2. Expect 48/10. The rows use fractions × 8 instead of doubled distances, depth + 1 instead of mask and `1000 + 100*normal + 10*A + B` along the winning axis instead of error digits. Luau checks every sweep vector exactly. [Additional controls](../tests/support/ball_queries.luau) check the 3–4–5 impact against analytic components within 0.000001, a one-step-short miss, boundaries, ordering and recovery in both dimensions.

For native build evidence run the [Check workflow's Game step](../.github/workflows/check.yml) with a fresh release target directory. It checks exact locked Parry 0.31.1, target-specific normal/build features (including enhanced determinism and scalar math), and actual release compiler arguments. `--check-cfg` lists possible names, not enabled features. Inspect `query-profile.json` in each copy-floor artifact for rustc, native target defaults and path-redacted arguments, and `axis-box.trace` in each tick-trace artifact for both profiles' ROM/input identities and observations. Both host oracles and byte comparison must pass on the same candidate. Never upload raw verbose logs.

Only the baseline x86-64 Windows MSVC and Linux GNU builds are candidates. Requalify changed flags, versions or numerics; [ADR 0007](adr/0007-deterministic-collision.md) governs. This does not qualify #17's wider matrix, #55's packaged range, a hardware floor or an owner compatibility freeze.
