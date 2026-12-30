-- Same lane and public observations as the box-ray correction test. The
-- leading ball moves behind a tied ball and wall on a late press.
local capsules = ax.session().params.capsules == 1
local tick, gate, score, history = 0, 1.5, 0, {}
local function update()
    if tick == 14 then return end
    if ax.input(1).buttons.pressed[1] == 1 then gate = 5.5 end
    local dim = 2 + tick % 2
    local function v(x, y) return if dim == 2 then {x,y} else {x,y,0} end
    local function target(id, category, x)
        if capsules then return {"capsule",id,category,v(x,0),v(0,1),1} end
        return {"ball",id,category,v(x,0),1}
    end
    local a, b = target(9,1,gate+1), target(3,2,4)
    local c = {"box",7,2,if dim == 2 then {3,-1} else {3,-1,-1},
        if dim == 2 then {4,1} else {4,1,1}}
    local set = {a,c,b,target(11,1,8),target(12,1,9),target(13,1,10),target(14,1,11)}
    local o,d = v(0,0),v(4,0)
    if tick < 2 then
        local function shot(x,y,limit)
            return assert(ax.query({"ray",dim,v(x,y),d,limit,{b},2,{},1,"normal"}))[1]
        end
        local top = if capsules then 2 else 1
        local tangent = shot(0,top,4)
        assert(tangent[1] == 4 and tangent[3][2] == 1)
        assert(not shot(0,top+0.01,5) and not shot(0,0,2.99))
        for x=3,5 do
            local start = shot(x,0,0)
            assert(start[1] == 0 and 1/start[1] == math.huge and start[3] == nil)
        end
        if dim == 3 then
            local object = {"ball",5,2,{6,-4,2},3}
            local hit = assert(ax.query({"ray",dim,{1,-2,3},d,3,{object},2,{},1,"normal"}))[1]
            local z = 0.3333333432674408
            assert(hit[1] == 3 and hit[3][1] == -2*z and hit[3][2] == 2*z and hit[3][3] == z)
        end
    end
    local hits = assert(ax.query({"ray",dim,o,d,10,set,3,{},7,"normal"}))
    local nearest = assert(ax.query({"ray",dim,o,d,10,{b,c,a},3,{},1}))
    assert(#hits == 7 and nearest[1][1] == hits[1][1] and nearest[1][2] == hits[1][2])
    for i,h in ipairs(hits) do
        if i >= 4 then assert(h[1] == i+3 and h[2] == i+7) end
        assert(h[3][1] == -1 and h[3][2] == 0 and #h[3] == dim)
    end
    local pair = assert(ax.query_group({dimension=dim,targets={b,c,a},rays={
        {origin=o,direction=d,distance=3,mask=2,exclude={},limit=1,normal=true},
        {origin=o,direction=d,distance=3,mask=3,exclude={9},limit=1,normal=false},
    }}))
    assert(pair[1].distance == 3 and pair[1].normal[1] == -1)
    assert(pair[2].distance == 3 and pair[2].normal == nil)
    score += hits[1][2]
    tick += 1
    history[tick] = {hits,dim,pair[1].id,pair[2].id}
    if tick == 14 then ax.finish_match({scores={score,gate*2}}) end
end
local function draw()
    for _,row in ipairs(history) do
        local hits = row[1]
        ax.rect(hits[1][1]*2,hits[1][2],hits[2][1]*2,hits[2][2],row[2])
        ax.rect(hits[3][1]*2,hits[3][2],row[3],row[4],hits[7][2])
    end
end
return {init=function() end,update=update,draw=draw}
