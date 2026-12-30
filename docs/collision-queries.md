# Game queries · rays and moving bodies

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

For `overlap`, `contact`, `distance`, `closest` and `sweep`, slots 3–5 are world centre, shape and displacement. Use a positive radius for a ball, `{"box", halfExtents, rotation}` for a box, or `{"capsule", halfAxis, radius}` for a capsule. Half extents are the positive distances from the centre to each face, along the box's own axes. Hold orientation fixed over the displacement. A new call can use a new pose. There is no angular cast. Use zero displacement except for sweeps.

The same moving body can test a mix of stationary targets.

- `{"ball", id, category, worldCentre, radius}`
- `{"capsule", id, category, worldCentre, halfAxis, radius}`
- `{"box", id, category, worldMin, worldMax}`
- `{"box", id, category, worldCentre, halfExtents, rotation}`

For boxes in 2D give the angle in radians. In 3D use a nonzero quaternion in [x, y, z, w order](adr/0017-spatial-conventions.md). AX normalizes it. Negating all four components gives the same pose. Both box target forms also work with rays. In both dimensions, rays, overlaps, sweeps and gap queries also accept [convex hulls](#place-a-tapered-crossing) as targets.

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

## Check reach

Use `distance` for the gap between two bodies. With `closest`, a positive gap also gives the direction toward the target and a point on each surface. For example, a pilot can use the gap to choose a crate and the two points to draw a tether.

```luau
-- In update(). The pilot is at (0,0). The crate starts at x = 3.
local crate = {"box", 8, 1, {3,-1}, {5,1}}
local pilot = {"capsule", {0,0.5}, 0.5}
local hits, why = ax.query({"closest", 2, {0,0}, pilot, {0,0}, {crate}, 1, {}, 1})
assert(hits, why)
local hit = hits[1]
if hit and hit[1] <= 3 then
    local id, normal, from, to = hit[2], hit[3], hit[4], hit[5]
    -- In reach. Use from and to for the tether only when present.
end
```

Here the gap is about 2.5 m. Replacing `"closest"` with `"distance"` keeps the same gap and ID and skips the vectors. Both take zero motion. Each selected target contributes a result, including separated targets. Touching or overlapping bodies give `{0,id}`. Use `contact` for penetration where supported. Choose a reach threshold in Game. The hit limit counts targets.

## Move a character

A capsule surrounds a line segment with a fixed radius. Supply the vector from the centre to one end of the segment in world axes. The two cap centres are `centre - halfAxis` and `centre + halfAxis`. An upright character with half-axis `{0,0.6,0}` and radius 0.4 stands 2 m tall. For 2D use `{0,0.6}`. To crouch, shorten the segment and lower the centre by the same amount.

```luau
local lintel = {"box",7,1,{3,1.5,-1},{3.4,3,1}}
local runner = {"capsule",8,2,{6,1,0},{0,0.6,0},0.4}
local function step(height, y)
    return {origin={0,y,0}, body={"capsule",{0,height,0},0.4},
        motion={8,0,0}, mask=3, exclude={}, limit=1}
end
local hits = assert(ax.query_group({
    dimension=3, targets={runner,lintel},
    rows={step(0.6,1.01), step(0.2,0.61)}
}))
-- Standing hits the lintel after about 2.6 m. Crouching reaches the runner at 5.2 m.
assert(hits[1].id == 7 and hits[2].id == 8)
```

Keep a small clearance above the floor or exclude its ID when testing the horizontal step. A sweep that starts touching a solid can return fraction zero even when moving away. For a capsule already inside a box, use `overlap` to detect it. AX cannot report penetration depth for this pair.

## Share a target list

For several shots or moving bodies, use `ax.query_group` during `update`. Supply the dimension and targets once. Supply 1–16 requests in `rows`. You can also use `rays` or `sweeps` when every row has the same operation. Each request specifies a mask, an array of excluded IDs and `limit=1` for the nearest hit. The target records are the same ones you use with `ax.query`.

```luau
local cover = {{"box",2,1,{-2.5,0,-8.5},{2.5,1.36,-7.5}}}
local shots, reason, detail = ax.query_group({
    dimension=3, targets=cover,
    rays={
        {origin={-12,1.17,0}, direction={12,0,-7.5}, distance=20,
            mask=1, exclude={}, limit=1, normal=true},
        {origin={12,1.17,0}, direction={-12,0,-7.5}, distance=20,
            mask=1, exclude={}, limit=1, normal=false},
    }
})
assert(shots, detail or reason)
local hit = shots[1]
if hit and hit.normal then
    -- Use hit.distance, hit.id and hit.normal to aim the next segment.
end
```

Each ray must choose `normal=true` or `normal=false`. A hit from inside a solid may lack a normal even when requested. A miss is `false` at that row, so later shots keep their indices. Shoot the reflected segments as a second group. Run `ax-devkit copy queries sensor` and open `sensor/main.luau` for annotated Luau request and result types.

For a sweep, supply a box or capsule and its proposed displacement. Both drivers below see the current positions. Each ignores only its own box.

```luau
local half, q = {1.07,0.825,1.42}, {0,0,0,1}
local body = {"box",half,q}
local west = {"box",22,1,{-3,0.875,0},half,q}
local east = {"box",23,1,{3,0.875,0},half,q}
local hits, reason, detail = ax.query_group({
    dimension=3, targets={west,east,{"box",7,1,{-0.5,0,-1},{0.5,2,1}}},
    sweeps={
        {origin=west[4], body=body, motion={2,0,0}, mask=1, exclude={22}, limit=1},
        {origin=east[4], body=body, motion={-2,0,0}, mask=1, exclude={23}, limit=1},
    }
})
assert(hits, detail or reason)
-- Each driver's hit.id is 7 and hit.fraction is about 0.715.
local step = if hits[1] then 2 * hits[1].fraction else 2
```

Sweep hits have `id`, `fraction` and, when available, `normal`, `source_point` and `target_point`. Apply motion in Game. AX keeps no bodies and makes no prediction about the other driver's next position.

Use `rows` to check sight and reach together. Write each ray with `direction`, `distance` and `normal`, each sweep with `body` and `motion`. Results follow request order, with `false` for each miss.

```luau
local switch = {{"box",7,1,{0.4,-1},{0.6,1}}}
local hits, reason, detail = ax.query_group({
    dimension=2, targets=switch, rows={
        {origin={0,0}, direction={1,0}, distance=1, normal=false, mask=1, exclude={}, limit=1},
        {origin={0,0}, body={"box",{0.1,0.1},0}, motion={0.5,0}, mask=1, exclude={}, limit=1},
    }
})
assert(hits, detail or reason)
-- hits[1].distance is about 0.4 metres. hits[2].fraction is about 0.6.
```

A sight ray and a box sweep can both hit a round target in the same list. Each row applies its own mask and exclusions.

The whole group succeeds or fails together. A refusal gives `nil`, a stable [reason](#results-and-validation) and a diagnostic string. Show the diagnostic when debugging and use the reason in Game logic. For example, a zero direction in the second ray gives `invalid` and `row 2.direction (invalid)`. A successful retry is independent.

**Compact rows.** `ax.query({first, second})` also scans once for any mix of nearest rays and sweeps of boxes or capsules in one dimension. In this form slot 6 of every row must be the **same table**. Equal copies return `target_set`. Each result is a list as for a single request. Look at `hits[i][1]` for the nearest hit. An empty list means a miss. Both forms validate every target, including excluded ones.

## Identify a part

A gate can have several colliders and still count as one target. Give it a position and a list of local shapes. Each child uses an ordinary ball, box, capsule or hull record. Here the ray hits the post at three metres.

```luau
local post = {"box",11,1,{-1,-2,-1},{1,2,1}}
local rail = {"capsule",17,1,{0,2,0},{0,0,3},0.2}
local gate = {"compound",9,1,{4,0,0},{post,rail}}
local hits = assert(ax.query({"ray",3,{0,0,0},{1,0,0},10,{gate},1,{},1}))
-- hits[1][2] == 9 and hits[1].part == 11
```

Optionally append the gate’s rotation as field 6, just like a hull. The parent rotates the child centres, axes and orientations before translating them. Min/max boxes use their local centres and half extents. The same category bit must be set on the parent, the child and the request mask. Excluding the gate removes all its children. Compounds cannot contain other compounds or meshes.

For a static surface, pass a vertex list in world metres and a face list. Each face gives a positive ID and three one-based vertex indices. No draw mesh is needed. This shot lands on the shared diagonal, so the lower face ID wins.

```luau
local vertices = {{7,-3,-3},{7,3,-3},{7,3,3},{7,-3,3}}
local wall = {"mesh",2,1,vertices,{{9,1,2,3},{5,1,3,4}}}
local hits = assert(ax.query({"ray",3,{0,0,0},{1,0,0},10,{wall},1,{},1}))
-- hits[1][1] == 7 and hits[1].part == 5
```

In 3D each triangle is a two-sided sheet. A ray can enter from either side and its normal faces the ray origin. A coplanar ray misses. There is no enclosed volume. In 2D use XY points for filled triangles. A ray starting inside a triangle returns zero without a normal. For either dimension an initially intersecting sweep returns zero without points. Use the direction and points of the winning face for a later impact. Parry tests the submitted faces individually, including their edges.

Both lists of parts must be dense and nonempty. Child or face IDs must be unique positive u32s within their parent. Reject out-of-range indices and collinear or repeated corners. A hit has an optional `part` field in both compact and named results. It leaves the numeric slots and length unchanged. If several parts hit, the best metric wins, then the lowest part ID. A single part contributes at most one Parry result. For contact queries every selected child must support depth.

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

Use the same convex solid for shots and moving bodies. A hull target takes `{"hull", id, category, centre, points}`. Supply dense local points in metres. In 2D use XY pairs and optionally append the rotation angle in radians to the target. In 3D use XYZ triples and optionally append an XYZW quaternion. AX takes their convex hull, so an indentation will be filled. Use separate targets for separate solids. After conversion to binary32, a polygon needs at least three noncollinear points and a polyhedron at least four noncoplanar points. Repeated and interior points count toward the budget. Input order does not break ties.

## Bake a static target

Run `ax-devkit copy queries bridge`. Append this to `bridge/ax.toml` to give a named region a wide foot and a narrow crown. The ramp works without a render mesh.

```toml
[scene.fields]
height = "number"

[scene.records.bridge]
kind = "marker"
translation = [0,0,-12.5]

[scene.records.rise]
kind = "region"
parent = "bridge"
properties = { height = 1.5 }

[scene.records.rise.shape]
kind = "hull"
id = 6
category = 1
points = [
  [-5,0.003,-2.2],[5,0.003,-2.2],[5,0.003,2.2],[-5,0.003,2.2],
  [-1.25,1.5,-1.364],[1.25,1.5,-1.364],[1.25,1.5,1.364],[-1.25,1.5,1.364],
]
```

Replace `bridge/main.luau` with this test. Reuse the same target for the gun and the vehicle.

```luau
local rise = ax.record("rise")
local targets = {rise.shape}
local tick = 0

local function range(x,y)
    local hits,why = ax.query({"ray",3,{x,y,-12.5},{1,0,0},20,targets,1,{},1,"normal"})
    assert(hits,why)
    local hit = hits[1]
    if not hit then return -1 end
    assert(hit[2] == 6 and hit[3][1] < -0.36 and hit[3][2] > 0.92)
    return math.floor(hit[1]*1000+0.5)
end

local function update()
    assert(rise.shape.id == 6 and rise.shape.min[1] == -5 and rise.shape.max[2] == rise.properties.height)
    local far, near = range(-10,1.17), range(-3,1.17)
    assert(far == 7923 and near == 923 and range(-10,1.521) == -1)
    local body = {"box",{1.07,0.825,1.42},{0,0,0,1}}
    local drops,why = ax.query({"sweep",3,{0,3,-12.5},body,{0,-3,0},targets,1,{},1})
    assert(drops,why)
    assert(drops[1][2] == 6 and math.abs(drops[1][1]-0.225) < 0.001)
    tick+=1
    if tick==12 then ax.finish_match({scores={far,near}}) end
end
return {init=function() end,update=update,draw=function() end}
```

Run `ax-devkit check bridge result` with a fresh output name. The shots hit ID 6 at about 7.923 m and 0.923 m. The higher shot clears. The box lands on the crown after 0.225 of its move.

Use the original `record.shape` in a 3D `targets` list, including in `ax.query_group`. You can mix shapes and ordinary target rows. In a strict editor, use `local targets: {AXTarget} = {}` to start a mixed list. Each target ID must be unique in the list. Use ordinary rows for moving shapes and 2D queries. To open a gate, leave its shape out of the next list. Game controls which targets are active.

A marker or region accepts one optional `shape` table. Set `id` to a positive 32-bit unsigned integer unique among scene shapes, and `category` to a 32-bit unsigned mask. Set `kind` and the matching fields below.

| Kind | Fields in the shape's local frame |
| --- | --- |
| `ball` | Positive `radius` |
| `box` | Positive half extents `half = [x,y,z]` |
| `capsule` | Half-axis `axis = [x,y,z]` from centre to one cap centre, plus positive `radius` |
| `hull` | `points` as above, at least four noncoplanar XYZ triples |
| `compound` | `children` array of balls, boxes, capsules or hulls, each with its own positive `id` unique within the compound. A child's optional `category` is intersected with the parent mask. |
| `mesh` | XYZ `vertices` and `faces` of the form `[id,a,b,c]`. Give each triangle a distinct positive ID and three one-based vertex indices. |

Specify sizes and offsets in metres. The shape starts at the record's world position and inherits the rotations of the record and its parents. Each shape or child can add a local `translation` and XYZW `rotation`. Parent scale affects the record's position. Visual scale never stretches a shape or its local offsets. A mesh alone has no shape. You can attach a ball to a crate or give a bridge a much simpler collision surface than its artwork.

`ax.record("rise").shape` and `ax-devkit inspect rom` expose the same `id`, `kind`, `category`, part count `parts` and world bounds `min` and `max`. The descriptor and its bounds are frozen. An ordinary copy of its fields cannot stand in for the original. Use the [part result](#identify-a-part) to read a child or triangle ID.

## When a hit starts at zero

**A walker sticks to a ramp.** Check whether the box already touches the ramp before changing the direction or length of the step. Keep the same shape, pose, target, mask and exclusions. For [ramp 413](https://github.com/nethercore-systems/nethercore-ax/issues/17#issuecomment-8114066769), run this inside `update` with the linked `ramp` definition.

```luau
local centre = {13.5, 0.9295308828353882, 16.87649917602539}
local walker = {"box", {0.36,0.9,0.36}, {0,0,0,1}}
local hits, why = ax.query({"overlap",3,centre,walker,{0,0,0},{ramp},1,{},1})
assert(hits, why)
local touching = hits[1] ~= nil
```

Here `touching` is true even with about 1 mm of clearance at the uphill corner. The upward and backward sweeps both start at fraction zero. That fraction gives no penetration depth.

For this slope, start at Y = 0.9385308828353882 to leave 10 mm. A 13 mm horizontal step climbs about 4.4 mm. Sweep horizontally, move if clear, then sweep 20 mm down for support. For walkable ground at a positive fraction `f`, add `0.010 - 0.020 * f` to Y to restore the gap. Check headroom before rising. Adjust the gap and reach for your stride and slope.

**A bank shot has no reflection normal.** In [two consecutive rays](https://github.com/nethercore-systems/nethercore-ax/issues/17#issuecomment-7914433033) a shot clips past a wall, then the next origin rounds onto its side. That ray starts at distance zero with no entering face. Ask for a normal and reflect only when one exists. If the shot started clear and you know it is leaving the wall, repeat the same segment with that ID excluded to find the next wall. A shot spawned inside the wall can also lack a normal.

## Results and validation

Use two components in 2D, three in 3D. Use dense sequences for vectors, targets and compact rows without extra keys, scale fields or numeric strings. IDs are unique positive u32s; exclusions are positive u32s (duplicates harmless). Category and mask are u32 bitsets. Use mask 4294967295 and empty exclusions for every nonzero category. All targets must validate, including excluded ones. Keep only nonexcluded IDs with a nonzero category/mask intersection.

| Dimension | Operation | Target | Result |
|---|---|---|---|
| 2 / 3 | ray, any direction | circle / sphere, rectangle / box, capsule | `{distance,id}` or `{distance,id,normal}` |
| 2 / 3 | ray, any direction | solid convex hull or mesh | `{distance,id}` or `{distance,id,normal}` |
| 2 / 3 | ball, box or capsule overlap / linear sweep | solid convex hull or mesh | `{0,id}` / `{fraction,id,normal,A,B}` |
| 2 / 3 | ball, box or capsule overlap | ball, box or capsule | `{0,id}` by ID |
| 2 / 3 | ball, box or capsule distance / closest | ball, box, capsule, solid convex hull or mesh | `{gap,id}` / `{gap,id,normal,A,B}` nearest first |
| 2 / 3 | any operation supported by all selected children | compound | best child hit with `part` |
| 2 / 3 | ball or box contact | ball or box | `{depth,id,normal,A,B}` deepest first |
| 2 / 3 | capsule contact | ball or capsule, either order | `{depth,id,normal,A,B}` deepest first |
| 2 / 3 | linear ball, box or capsule sweep | stationary ball, box or capsule | `{fraction,id,normal,A,B}` earliest first |

For `ax.query`, success returns a fresh list and nil. No hit is an empty list. Results are ordered by the returned metric (ascending distance for rays), then ascending ID. Limit 1 keeps the best hit during the scan, using the same order as the full list. All targets still need to be valid, even after a hit at distance zero. Each target ID contributes at most one hit, including [compound and mesh targets](#identify-a-part). Limit 0 still validates and charges. A refusal returns nil and one reason, with no partial hits.

- `invalid` for the wrong phase or malformed values
- `unsupported` for other operations, shapes, dimensions or output tags
- `target_limit`, `exclusion_limit` or `hit_limit` for an oversized list or requested prefix
- `batch_limit` for more than 16 requests or `target_set` for distinct target lists
- `unsupported` for mixed dimensions, unsupported group operations or shapes or a group hit limit other than 1
- `budget` for insufficient query scratch this update

Only balls, boxes and capsules can be sources. Contact depth is unavailable for hulls, meshes and capsule–box pairs. AX validates every target record and ID, then requires pair support only for selected targets. For example, give a wall category 1 and a ground hull category 2. With mask 1 a box can query contact depth against the wall using the same list it uses to sweep against both. Fatal Game work, memory and watchdog stops discard the tick.

Use [world metres](adr/0017-spatial-conventions.md). AX converts Luau geometry once to scalar binary32, rounds to nearest with ties to even and makes signed zero positive. It rejects nonfinite values and magnitudes above 1,048,576 after conversion. Coordinates, angles, rotations, ray directions and sweep displacements can settle to zero. AX rounds components below the normal binary32 range to positive zero and validates the resulting shape. Ray distance caps and the required zero motion for contacts, overlaps and gap queries still reject underflow and subnormals. Bounds must increase on every axis. Volume queries convert bounds to centre and half extents in binary32. Half extents must remain normal. A capsule needs a positive normal radius and at least one nonzero component in its half-axis after conversion. Use a ball for a segment of zero length.

Ray distances must be nonnegative. A ray needs a nonzero direction after conversion. AX computes the Euclidean length and divides the converted components in binary64, rounds each unit component to binary32 and again makes subnormal components positive zero. For example, both `{1e-40,0,1}` and `{2e-38,0,4}` point exactly along +Z. A zero displacement is valid for a sweep and checks for overlap at the start.

A box, hull or compound quaternion must also retain a nonzero component after conversion. AX makes subnormal components positive zero again after normalization. AX divides by the signed largest-magnitude component (first on ties), then normalizes in binary32. A small residual rotation can decay to zero without invalidating a ground sweep.

For a circle or sphere use `{"ball", id, category, centre, radius}`. For example, `ax.query({"ray",2,{0,0},{2,0},4,{{"ball",7,1,{5,0},1}},1,{},1,"normal"})` reaches ID 7 at exactly four metres with normal `{-1,0}`. The first entry counts, including a tangent and a hit at the distance cap. Starting on or inside the ball returns positive zero with no entry normal, even at zero range. For a positive hit the normal points away from the centre. If binary32 rounding leaves no direction, the normal is absent.

For boxes Parry tests solid, closed slabs. Grazing counts and starting inside or on a boundary hits at +0 even at zero range. The binary32 entry distance must fit the inclusive cap without epsilon. The entry face supplies the outward normal. A simultaneous edge or corner entry can return the opposite normalized ray direction. Interior starts and departures without an entry face omit the normal. An axis-aligned face has exact components on the min/max path. The diagonal corner control checks against the analytic unit vector within 0.000001 per component. Peers and replay must still agree exactly.

For a hull, Parry uses the extreme point along each search direction. AX sorts local vertices by X, Y and Z before the search, so tied projections always choose the same point. A hull ray starting at distance zero omits its normal. An initially intersecting hull sweep returns zero without witnesses.

For a ray against a hull, AX checks the finite ray against the hull’s world bounds first. For a ball, box or capsule overlap, it compares the bounds of the two shapes. Disjoint bounds mean a miss. A ray ending on a face or a body just touching the bounds still reaches the detailed test. Ball sweeps keep the direct test.

For box and capsule sweeps against boxes, capsules, convex hulls or mesh faces, Parry compares axis-aligned bounds for the entire path and the stationary target. For a hull this includes the pose of every point. Disjoint bounds mean a miss. Touching or overlapping bounds still need the detailed test. This keeps a [downward sweep beside a wall](https://github.com/nethercore-systems/nethercore-ax/issues/17#issuecomment-7864136039) from hitting a wall outside its path.

Parry starts the detailed test with inclusive intersection. A zero-motion sweep tests only the start. Initial intersection returns fraction +0 even moving away. Contact depth is nonnegative, zero at touch. Two boxes or two capsules use the deepest point of Parry's fresh contact manifold. For boxes, if face clipping gives no points, AX asks Parry for a single box contact. An initial intersection always counts. When neither method returns a point, report zero depth or fraction and omit the vectors. For ball contacts against a ball, box or capsule, AX requests predicted contact only after intersection because zero prediction can omit a touching pair. A capsule and a box that start intersecting return zero sweep fraction without vectors. For separated sweeps, two balls use Parry's ball cast. All other pairs use its linear support-map cast. Fractions lie in `[0,1]`.

For volumes the normal points from source A toward target B. Move A opposite it to separate. A and B are approximate world points on their respective shapes. Omit all three vectors for undefined direction (coincident centres at start, zero squared separation for balls, coincident capsule spines or a ball centred on a spine, zero cast normal or a zero-time support-map cast without witnesses). Overlap sets, distance queries and nine-field rays have no vectors. AX returns binary32 results as Luau numbers with positive zero. In returned normals and contact points, AX rounds subnormal components to positive zero. If the entire normal vanishes, it omits the vectors. Nonfinite results and subnormal distances, fractions and depths are invalid. Depth and points can exceed the input bound.

**Precision ([ADR 0007](adr/0007-deterministic-collision.md), 15 December 2026).** Pinned scalar f32 Parry defines the geometry. For unit balls, sweeping from the origin by `(8192,0)` toward `(4096,2.125)` reports a hit at 0.5 with normal `(0,1.0625)` despite 0.125 m clearance. At `(2,1/4096)` a stationary pair counts as touching. Near-ties can collapse to identical fractions: use the lower ID, not an epsilon or a higher-precision reconstruction. With identical 3D boxes of half extent 1/8192 m offset by that distance along X, clipping yields no points and the single contact reports zero depth. Overlap and the initial sweep still hit. The [characterization cases](../tests/fixtures/ball_queries.luau) record these effects in both dimensions, including translated points. Reproducibility does not imply ideal accuracy or unit-length normals.

In the [deck example](https://github.com/nethercore-systems/nethercore-ax/issues/17#issuecomment-7918294826), a downward ray from 4 m up and 16 cm beyond the north edge now misses in both query APIs. A ray 16 cm inside hits at 4 m. The bounds check cannot remove every false contact. The diagonal edge in that example lies inside the axis-aligned bounds. At 16 cm outside the slope and 25 cm above the top, Parry still reports support 352 mm down. There is no fixed clearance guarantee.

## Development admission

Each update has 25,000 work units shared with Luau and 1 MiB for temporary native query data. The native call pays 128 units before reading compact arguments. Every scan releases its reservation on return, including on failure. The VM can reuse empty buffers for points, excluded IDs, part IDs and contacts. Checkpoints contain no query buffers. Returned tables use the 8 MiB Game heap. Retaining hits can fill that heap. Copy just the fields the game needs across updates.

A single ray, box or capsule request can have up to 64 targets, 64 exclusions and a hit limit up to 64. A ball source allows 16 of each. Groups accept 1–16 nearest rays and sweeps of boxes or capsules with up to 64 shared targets. Every request validates every target, including excluded and masked records.

A single request with hit limit 0 or 1 reserves 704 native bytes. Other single requests reserve 1,040 bytes when both lists fit in 16 slots, otherwise 3,728 bytes. A group reserves 256 bytes for target IDs, 4 per excluded ID and 192 per request slot (4, 8 or 16 slots, whichever fits first). Add 864 bytes for a 3D contact or sweep with a box or capsule source and room for the largest target. A hull needs 12 bytes per point. An immediate compound needs 4 per child plus space for its largest hull. An immediate mesh needs 12 per vertex and 4 per face. Baked targets read part IDs and mesh vertices directly from the scene. Only their hulls need temporary point storage. A scan reserves memory before use. Native reservation failure returns `nil, "budget"` without partial hits. Work or heap exhaustion stops the update.

### Shared targets

Single and grouped calls use the same scan. A group pays the 128-unit entry once and adds 20 per request header. The named helper `ax.query_group` also spends ordinary Luau work checking fields. The scan reads those rows directly. Only the result array, hits and their vectors need new tables. A miss is `false`. For either API add 16 per volume request and 2 per excluded ID, including duplicates.

An immediate target costs 10 units to decode a five-field record or 16 for six fields. Add one unit for every two requests, rounding up, for filters, bounds checks and simple min/max ray tests. Only pairs that pass the filters and applicable bounds checks pay for the detailed operation. These charges are development estimates.

| Work | Units |
|---|---|
| Ray against a ball, mesh face or unposed hull / a six-field target or compound child | 2 / 4 |
| Ray hit | 1 |
| Volume test or sweep in 2D / 3D | 6 / 12 |
| Volume hit in 2D / 3D | 6 / 12 |
| Extra contact geometry at initial intersection for two boxes, two capsules or a ball against either | 72 |
| Retain a hit for sorting when the hit limit exceeds one | 32 |

Immediate compounds and meshes each pay the ordinary target charge. A child pays its usual target charge again, and a face costs as much as a five-field record. Each mesh vertex costs 8. For a list of n children or faces, add 8 per entry and n × ceil(log₂ n) for checking unique IDs. These costs apply even to excluded parents. A multi-hit scan charges for ranking every hit, including parts that lose. Hulls also pay the [per-point charges](#convex-target-costs).

**Example with two drivers.** Two 3D sweeps followed by two pairs of normal rays against 25 min/max boxes, each request excluding one ID, use a peak workspace of 1,896 bytes. If the other 24 boxes all hit with no initial intersections, the three groups cost 2,621 units. If the rays miss and every swept box is clear by bounds, the groups cost 1,373 units. Six separate calls cost 3,710 or 2,462 respectively. A miss that needs the detailed sweep still costs 12 units per 3D pair.

**Example with four listeners.** A door test per sound and listener can fill one batch with four sounds × four ears. Use row `(sound - 1) * 4 + listener` for the corresponding gain. Only group requests that see the same target poses. If a slide depends on a movement result, issue it afterwards. In the [four-clerk example](https://github.com/nethercore-systems/nethercore-ax/issues/17#issuecomment-7877704128), eight sounds in eight groups of four rays use 7,261 work units. Two groups of 16 use 5,617. Peak native query storage for the update rises from 1,792 to 3,328 bytes. These figures include the movement in the example. The complete game also pays for its audio and gameplay.

Check `limits.peak_update_work` and `limits.query_scratch.peak` against `limits.work_per_update` and `limits.query_scratch.budget` in the Console report. Peak scratch counts the largest native workspace across individual and grouped calls. The two maxima include prediction and replay and can occur on different ticks. If a Game error follows a scratch refusal, the report identifies the last request and target counts, workspace needed and limit. A successful retry clears that context.

A `work_budget` report names the request and target counts when known. “Needs at least” includes the first charge that failed. If a later instruction exhausted the update it instead reports the last query's debit and remaining work. DevKit can also locate that fault in the project. These measurements stay in the host.

A [baked target](#bake-a-static-target) costs 6 units plus one per four encoded bytes, rounded up, and `2 + ceil(requests / 2)` per part. A single primitive or hull counts as one part. This pays for visiting the whole shape even if the filters reject it. For rays, a standalone baked ball or mesh face costs 2 units per selected test. A baked box, capsule, hull or compound child costs 4. The same volume, hull test and hit charges apply to immediate and baked targets.

### Convex target costs

An immediate hull costs 8 work units per point at decode, including points on excluded targets. For a baked hull, the encoded byte charge already covers decoding the sorted, unique points. Each scan reuses one point buffer and stops checking the list when another point would exceed the remaining decode work. The first ray, overlap, box sweep or capsule sweep that selects a hull pays 1 unit per point to compute its world bounds. All such requests in the scan share that result. Disjoint pairs skip the detailed operation and its per-point charge.

Each ray or overlap reaching the detailed test adds 2 work units per point. A sweep or gap query adds 4 for the initial intersection and possible cast or closest points. Gap queries skip the bounds check and always reach the detailed test. For immediate hulls count all submitted points, including duplicates. AX validates the hull dimension before filtering and sorts the vertices for the first detailed test on an immediate hull. It removes exact duplicates in that temporary copy. For larger hulls it can skip a block of sorted points when the block’s best possible projection cannot win. Ties still select the first sorted point. No persistent shape or triangulation is built. Time and iteration count do not determine admission.

**Example with 16 rays.** Against 32 unrotated eight-point hulls, building all the bounds costs 256 units. If every ray misses the bounds, AX skips 512 detailed tests worth 18 units each. If every ray intersects the bounds, all 512 tests run and the same 256 units still apply.

## Reproduce

Run `ax-devkit copy pulse duel` and `ax-devkit test duel --scenario crossfire`. The pilots fire together on tick 0. Both beams reflect off rail 1 and tag the other pilot. The replay delays seat one's shot by 12 ticks and checks that each pilot fires once and scores once through correction.

From the repository root run `cargo test --locked --release -p ax-core --test console queries:: -- --nocapture --test-threads=1`. The [regression](../tests/support/queries.rs) exports, moves the ROM, removes the temporary source, and starts fresh Console processes for `run` and `draw`. It uses that same ROM with two in-memory GGRS sessions. Withhold slot 1's press at tick 1 through tick 12, then deliver before tick 13. Predicted gate 9 at 1.5 m must give way to ID 3 (not 7) at 3 m. Require one restore, 12 repeated updates and a confirmed 48/11 result at tick 13.

The observer reads the whole Luau history without drawing during replay. Per tick the two integer rows encode `[2*d1,id1,2*d2,id2,dimension]` and `[2*d3,id3,maskWinner,exclusionWinner,seventhHitId]`. The last ID is 14. The cart also checks the order, distances and normals of all seven hits. Doubling is exact for these analytic distances; nonintegral values fail the observer. On each update a second, oblique ray hits the same ID after 5/4 of the axial distance and checks the exact outward normal. The cart checks reversed and capped prefixes, miss, positive zero, invalid and unsupported arguments and recovery in the update itself. The first difference check rejects both a deliberately wrong tie and the discarded prediction.

The [round target lane](../tests/fixtures/round_rays.luau) repeats the moving gate with circles and spheres in `ball-ray-v1`. The tied wall and round target both start three metres away. ID 3 wins in either order. The same correction moves gate 9 behind them and produces 48/11.

The same test exports [balls.luau](../examples/queries/balls.luau) as `main.luau` with the queries manifest through DevKit, then runs the moved ROM in fresh Console processes. Gate 9 moves from 4 to 10 m, losing its 1 m penetration and changing the winning fraction from 1/4 to 1/2. Expect 48/10. Rows encode fractions × 8 instead of doubled distances, depth + 1 instead of mask and `1000 + 100*normal + 10*A + B` along the winning axis in place of the seventh hit ID. Luau checks every sweep vector. The separate 3–4–5 impact control allows 0.000001 absolute error per analytic component, never for ranking or peer comparison.

Repeat the same lane with session parameter `crates = 1` for `box-sweep-v1`. Unit boxes take the place of the balls and use the same score and ordering checks. Add `group = 1` for `box-group-v1` to compare both nearest results and every witness component against the exhaustive list, including when gate 9 is excluded. The [Game controls](../tests/fixtures/ball_queries.luau) exercise mixed targets, touch, receding motion, sign-equivalent rotations, error recovery and the f32 sphere/box edge case.

Set `capsules = 1` in place of `crates` for `capsule-sweep-v1` and `capsule-group-v1`. The segment runs along the lane so both round ends keep the original gates’ positions. The ray fixture with `capsules = 1` uses upright capsules in `capsule-ray-v1` and checks a tangent at the top of the cap.

[reach.luau](../examples/queries/reach.luau) uses the same gate and score for `hull-reach-v1`. A unit ball approaches a diamond in 2D and an octahedron in 3D. The two rows show gaps in metres, a width of 2 within reach or 1 beyond reach, and the source and target points before any movement.

[gate.luau](../examples/queries/gate.luau) uses a two-piece door and two indexed panels for `gate-v1`. It alternates 2D and 3D, reverses the part lists, compares single and grouped capsule sweeps and records the winning part in the last field of the second row.

For native build evidence run the [Check workflow's Game step](../.github/workflows/check.yml) with a fresh release target directory. It checks exact locked Parry 0.31.1, target-specific normal/build features (including enhanced determinism and scalar math), and actual release compiler arguments. `--check-cfg` lists possible names, not enabled features. Inspect `query-profile.json` in each copy-floor artifact for rustc, native target defaults and path-redacted arguments, and `axis-box.trace` in each tick-trace artifact for all profiles' ROM/input identities and observations. Both host oracles and byte comparison must pass on the same candidate. Never upload raw verbose logs.

Only the baseline x86-64 Windows MSVC and Linux GNU builds are candidates. Requalify changed flags, versions or numerics; [ADR 0007](adr/0007-deterministic-collision.md) governs. The [packaged range](https://github.com/nethercore-systems/nethercore-ax/issues/55), physical hardware and an owner compatibility freeze have separate checks.
