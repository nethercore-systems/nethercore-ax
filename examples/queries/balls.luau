-- Alternate queries entry. A unit ball moves eight metres along the lane.
local tick, gate, score, rows = 0, 4, 0, {}
local function update()
    if tick == 14 then return end
    if ax.input(1).buttons.pressed[1] == 1 then gate = 10 end
    local dim = if tick == 0 or rows[tick].dim == 3 then 2 else 3
    local function point(d) return if dim == 2 then {d,2} else {1,2,-d} end
    local function ball(id, category, d) return {"ball",id,category,point(d),1} end
    local a,b,c = ball(9,1,gate),ball(7,2,6),ball(3,2,6)
    local function sweep(set,mask,exclude,cap)
        return ax.query({"sweep",dim,point(0),1,if dim == 2 then {8,0} else {0,0,-8},set,mask,exclude,cap})
    end
    local hits,err = sweep({a,b,c},3,{},3)
    assert(err == nil and hits[4] == nil)
    local prefix = sweep({c,b,a},3,{},2)
    assert(prefix[3] == nil)
    local normal = if dim == 2 then {1,0} else {0,0,-1}
    for i=1,3 do
        local h = hits[i]
        local at = point(8*h[1]+1)
        for j=1,dim do
            assert(h[3][j] == normal[j] and h[4][j] == at[j] and h[5][j] == at[j])
        end
        if i < 3 then assert(prefix[i][1] == h[1] and prefix[i][2] == h[2]) end
    end
    local excluded = sweep({a,c,b},3,{9},1)
    assert(excluded[1][1] == 0.5 and excluded[2] == nil)
    local zero = if dim == 2 then {0,0} else {0,0,0}
    local overlap = ax.query({"overlap",dim,point(3),1,zero,{a},1,{},1})
    local contact = ax.query({"contact",dim,point(3),1,zero,{a},1,{},1})
    if contact[1] then
        assert(overlap[1][1] == 0 and overlap[1][2] == 9 and contact[1][2] == 9)
        for j=1,dim do
            assert(contact[1][3][j] == normal[j] and contact[1][4][j] == point(4)[j] and contact[1][5][j] == point(3)[j])
        end
    else
        assert(overlap[1] == nil)
    end
    local partial,why = sweep({a,b,c},3,{},3)
    assert(partial == nil and why == "budget")
    score += hits[1][2]
    tick += 1
    rows[tick] = {dim=dim,hits=hits,depth=if contact[1] then contact[1][1] else 0,exclude=excluded[1][2]}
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
