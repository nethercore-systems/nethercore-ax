-- Move a ball, crate or capsule eight metres along the same lane.
local params = ax.session().params
local crates = params.crates == 1
local capsules = params.capsules == 1
local tick, gate, score, rows = 0, 4, 0, {}
local function update()
    if tick == 14 then return end
    if ax.input(1).buttons.pressed[1] == 1 then gate = 10 end
    local dim = if tick == 0 or rows[tick].dim == 3 then 2 else 3
    local function point(d) return if dim == 2 then {d,2} else {1,2,-d} end
    local half = if dim == 2 then {1,1} else {1,1,1}
    local rotation = if dim == 2 then 0 else {0,1,0,0}
    -- Two cap centres half a metre apart, plus two radii, span two metres.
    local axis = if dim == 2 then {0.25,0} else {0,0,-0.25}
    local body = if capsules then {"capsule",axis,0.75} elseif crates then {"box",half,rotation} else 1
    local function target(id, category, d)
        if capsules then return {"capsule",id,category,point(d),axis,0.75} end
        if crates then return {"box",id,category,point(d),half,rotation} end
        return {"ball",id,category,point(d),1}
    end
    local a,b,c = target(9,1,gate),target(7,2,6),target(3,2,6)
    local motion = if dim == 2 then {8,0} else {0,0,-8}
    local function sweep(set,exclude,cap)
        return {"sweep",dim,point(0),body,motion,set,3,exclude,cap}
    end
    local hits,err = ax.query(sweep({a,b,c},{},3))
    assert(err == nil and hits[4] == nil)
    local excluded
    if (crates or capsules) and params.group == 1 then
        local pair,why,detail = ax.query_group({
            dimension=dim, targets={c,b,a}, sweeps={
                {origin=point(0),body=body,motion=motion,mask=3,exclude={},limit=1},
                {origin=point(0),body=body,motion=motion,mask=3,exclude={9},limit=1},
            }
        })
        assert(pair,detail or why)
        excluded = pair[2].id
        assert(pair[2].fraction == 0.5)
        for i=1,2 do
            local h = pair[i]
            local expected = hits[if i==2 and hits[1][2]==9 then 2 else 1]
            assert(h.fraction == expected[1] and h.id == expected[2])
            for j=1,dim do
                assert(h.normal[j] == expected[3][j])
                assert(h.source_point[j] == expected[4][j] and h.target_point[j] == expected[5][j])
            end
        end
    else
        local prefix = ax.query(sweep({c,b,a},{},2))
        assert(prefix[3] == nil)
        for i=1,2 do assert(prefix[i][1] == hits[i][1] and prefix[i][2] == hits[i][2]) end
        local other = ax.query(sweep({a,c,b},{9},1))
        assert(other[1][1] == 0.5 and other[2] == nil)
        excluded = other[1][2]
    end
    local normal = if dim == 2 then {1,0} else {0,0,-1}
    for i=1,3 do
        local h = hits[i]
        local at = point(8*h[1]+1)
        for j=1,dim do
            assert(h[3][j] == normal[j] and h[4][j] == at[j] and h[5][j] == at[j])
        end
    end
    local zero = if dim == 2 then {0,0} else {0,0,0}
    local overlap = ax.query({"overlap",dim,point(3),body,zero,{a},1,{},1})
    local contact = ax.query({"contact",dim,point(3),body,zero,{a},1,{},1})
    if contact[1] then
        assert(overlap[1][1] == 0 and overlap[1][2] == 9 and contact[1][2] == 9)
        for j=1,dim do
            local h = contact[1]
            assert(h[3][j] == normal[j])
            if crates and normal[j] == 0 then
                assert(h[4][j] == h[5][j] and math.abs(h[4][j]-point(3)[j]) == 1)
            else
                assert(h[4][j] == point(4)[j] and h[5][j] == point(3)[j])
            end
        end
    else
        assert(overlap[1] == nil)
    end
    local again = ax.query(sweep({a,b,c},{},3))
    assert(again[3][2] == hits[3][2])
    score += hits[1][2]
    tick += 1
    rows[tick] = {dim=dim,hits=hits,depth=if contact[1] then contact[1][1] else 0,exclude=excluded}
    if tick == 14 then ax.finish_match({scores={score,gate}}) end
end
local function draw()
    for i=1,tick do
        local r = rows[i]
        local a,b,c = r.hits[1],r.hits[2],r.hits[3]
        local axis = if r.dim == 2 then 1 else 3
        ax.rect(a[1]*8,a[2],b[1]*8,b[2],r.dim)
        ax.rect(c[1]*8,c[2],1+r.depth,r.exclude,1000+100*a[3][axis]+10*a[4][axis]+a[5][axis])
    end
end
return {init=function() end,update=update,draw=draw}
