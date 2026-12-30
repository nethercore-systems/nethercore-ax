-- Shoot through a moving gate at two panels. A press moves the gate behind them.
local tick, gate, score, log = 0, 4, 0, {}
local function update()
    if tick == 14 then return end
    if ax.input(1).buttons.pressed[1] == 1 then gate = 10 end
    local dim = 2 + tick % 2
    local function v(x,y,z)
        return if dim == 2 then {x,y} else {x,y,z}
    end
    local post = {"box",11,1,v(-1,-2,-2),v(1,2,2)}
    local rim = {"ball",13,1,v(0,0,0),1}
    local door = {"compound",9,1,v(gate,0,0),{rim,post}}
    local vertices = if dim == 2 then {{5,-3},{5,0},{5,3},{7,0}}
        else {{5,-3,-3},{5,3,-3},{5,3,3},{5,-3,3}}
    local faces = {{8,1,2,4},{5,2,3,4}}
    local wall = {"mesh",7,2,vertices,faces}
    local panel = {"mesh",3,2,vertices,faces}
    local origin, motion = v(0,0,0), v(10,0,0)
    local shots = {"ray",dim,origin,motion,10,{wall,door,panel},3,{},3,"normal"}
    local hits = assert(ax.query(shots))
    local first = hits[1]
    assert(#hits == 3 and first[3][1] < -0.9)
    for _,h in ipairs(hits) do
        assert(h.part == (if h[2] == 9 then 11 else 5))
    end

    -- Rebuild and reverse both lists. The nearest request and the full list agree.
    door[5], faces[1], faces[2] = {post,rim}, faces[2], faces[1]
    local group = assert(ax.query_group({dimension=dim, targets={panel,door,wall}, rows={
        {origin=origin, direction=motion, distance=10, normal=true, mask=3, exclude={}, limit=1},
        {origin=origin, direction=motion, distance=10, normal=false, mask=3, exclude={9}, limit=1},
        {origin=origin, body={"capsule",v(0,0.5,0),1}, motion=motion, mask=3, exclude={}, limit=1},
    }}))
    local ray, nextUp, movement = group[1], group[2], group[3]
    assert(ray.id == first[2] and ray.part == first.part and ray.distance == first[1])
    assert(nextUp.id == 3 and nextUp.part == 5)
    assert(movement.id == first[2] and movement.normal[1] > 0.9)
    local sweep = assert(ax.query({"sweep",dim,origin,{"capsule",v(0,0.5,0),1},motion,
        {door,panel,wall},3,{},3}))[1]
    assert(sweep[2] == movement.id and sweep.part == movement.part and sweep[1] == movement.fraction)
    for j=1,dim do
        assert(sweep[3][j] == movement.normal[j])
        assert(sweep[4][j] == movement.source_point[j] and sweep[5][j] == movement.target_point[j])
    end
    tick += 1
    score += ray.id
    log[tick] = {dim=dim,hits=hits,travel=math.floor(movement.fraction*10+0.5),next=nextUp.id}
    if tick == 14 then ax.finish_match({scores={score,gate}}) end
end
local function draw()
    for i=1,tick do
        local r = log[i]
        local a,b,c = r.hits[1],r.hits[2],r.hits[3]
        ax.rect(a[1],a[2],b[1],b[2],r.dim)
        ax.rect(c[1],c[2],r.travel,r.next,a.part)
    end
end
return {init=function() end,update=update,draw=draw}
