-- A lane sensor. Moving the gate behind the tied pair changes the winner.
-- Ray limits per call are 64 boxes, 64 excluded IDs and 64 hits. Append
-- "normal" for the outward vector at hit[3]. Inside a solid it can be absent.
-- Check the second return for target_limit, exclusion_limit or hit_limit.
-- Ask for one hit when only the nearest obstacle matters. Returned
-- lists live in Game memory. Each cast also spends update work.
-- These are ordinary Luau annotations for completion in a typed editor.
type Ray = {
    origin: {number}, direction: {number}, distance: number,
    mask: number, exclude: {number}, limit: number, normal: boolean,
}
type RayHit = {id: number, distance: number, normal: {number}?}
local tick, gate, score, rows = 0, 1.5, 0, {}
local function update()
    if tick == 14 then return end
    if ax.input(1).buttons.pressed[1] == 1 then gate = 5.5 end
    local dim = if tick == 0 or rows[tick].dim == 3 then 2 else 3
    local function point(d, y)
        return if dim == 2 then {d,y} else {0,y,-d}
    end
    local function box(id, category, d)
        if dim == 2 then return {"box",id,category,{d,0},{d+1,6}} end
        return {"box",id,category,{-1,0,-d-1},{1,6,-d}}
    end
    local a, b, c = box(9,1,gate), box(7,2,3), box(3,2,3)
    local targets = {a,b,c}
    local function ray(set, mask, exclude, limit, distance)
        return ax.query({"ray",dim,point(0,0),point(4,0),distance,set,mask,exclude,limit})
    end
    local hits, err = ray(targets,3,{},3,6)
    assert(err == nil and hits[4] == nil)
    -- The pilot's hull is half a metre closer than its centre.
    local gap = ax.query({"distance",dim,point(0,3),0.5,point(0,0),targets,3,{},1})[1]
    assert(gap[2] == hits[1][2] and gap[1] == hits[1][1]-0.5)
    -- A 3-4-5 sightline reaches the same face after travelling 5/4 as far.
    local slope = ax.query({"ray",dim,point(0,0),point(4,3),8,{c,b,a},3,{},1,"normal"})
    local first = slope[1]
    assert(slope[2] == nil and first[1] == hits[1][1]*1.25 and first[2] == hits[1][2])
    local normal = point(-1,0)
    for i=1,dim do assert(first[3][i] == normal[i]) end
    -- Both sensors use the same targets and choose their own filters.
    local rays: {Ray} = {
        {origin=point(0,0), direction=point(4,0), distance=3, mask=2, exclude={}, limit=1, normal=true},
        {origin=point(0,0), direction=point(4,0), distance=3, mask=3, exclude={9}, limit=1, normal=true},
    }
    local sensors: {RayHit | false}?, why, detail = ax.query_group({dimension=dim, targets=targets, rays=rays})
    assert(sensors, detail or why)
    local filtered, excluded = sensors[1], sensors[2]
    assert(filtered and excluded and filtered.distance == 3 and excluded.distance == 3)
    assert(filtered.normal and excluded.normal)
    for i=1,dim do
        assert(filtered.normal[i] == normal[i] and excluded.normal[i] == normal[i])
    end
    local miss, ok = ray(targets,3,{},1,1)
    assert(ok == nil and miss[1] == nil)
    local bad, invalid = ax.query(false)
    local absent, unsupported = ax.query({"unknown",dim,point(0,0),point(1,0),1,{},3,{},1})
    assert(bad == nil and invalid == "invalid" and absent == nil and unsupported == "unsupported")
    local pair = ray({c,b,a},3,{},2,6)
    for i=1,2 do assert(pair[i][1] == hits[i][1] and pair[i][2] == hits[i][2]) end
    local none = ray(targets,3,{},0,6)
    assert(none[1] == nil and pair[3] == nil)
    local inside = ax.query({"ray",dim,point(gate+0.5,0.5),point(1,0),0,{a},1,{},1})
    assert(inside[1][2] == 9 and inside[1][1] == 0 and 1/inside[1][1] > 0)
    local lane = {a,b,c,box(11,1,7),box(12,1,8),box(13,1,9),box(14,1,10)}
    local all, reason = ax.query({"ray",dim,point(0,0),point(4,0),10,lane,3,{},7,"normal"})
    assert(all, reason)
    for i=1,7 do
        local h = all[i]
        if i<=3 then
            assert(h[1] == hits[i][1] and h[2] == hits[i][2])
        else
            assert(h[1] == i+3 and h[2] == i+7)
        end
        for j=1,dim do assert(h[3][j] == normal[j]) end
    end
    assert(all[8] == nil and ray({a},3,{},1,6)[1][2] == 9)
    score += hits[1][2]
    tick += 1
    rows[tick] = {dim=dim,hits=hits,mask=filtered.id,exclude=excluded.id,last=all[7][2]}
    if tick == 14 then ax.finish_match({scores={score,gate*2}}) end
end

-- A read-only observer of the whole short history, including replayed updates.
local function draw()
    for i=1,tick do
        local row = rows[i]
        local a,b,c = row.hits[1],row.hits[2],row.hits[3]
        ax.rect(a[1]*2,a[2],b[1]*2,b[2],row.dim)
        ax.rect(c[1]*2,c[2],row.mask,row.exclude,row.last)
    end
end
return {init=function() end,update=update,draw=draw}
