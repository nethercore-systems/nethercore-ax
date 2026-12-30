-- Which solid can the pilot reach? A press moves the nearest gate behind the others.
local tick, gate, score, log = 0, 4, 0, {}
local function update()
    if tick == 14 then return end
    if ax.input(1).buttons.pressed[1] == 1 then gate = 10 end
    local dim = 2 + tick % 2
    local function point(x) return if dim == 2 then {x,2} else {1,2,-x} end
    local zero = if dim == 2 then {0,0} else {0,0,0}
    local points = if dim == 2 then {{-1,0},{0,-1},{1,0},{0,1}}
        else {{0,0,1},{-1,0,0},{0,-1,0},{0,0,-1},{1,0,0},{0,1,0}}
    local a = {"hull",9,1,point(gate),points}
    local b = {"hull",7,2,point(6),points}
    local c = {"hull",3,2,point(6),points}
    local hits, why = ax.query({"closest",dim,point(0),1,zero,{b,a,c},3,{},3})
    assert(hits, why)
    local nearest = hits[1]
    local gaps = assert(ax.query({"distance",dim,point(0),1,zero,{c,a,b},3,{},2}))
    local nextUp = assert(ax.query({"closest",dim,point(0),1,zero,{a,b,c},3,{9},1}))
    assert(nextUp[1][2] == 3 and nextUp[2] == nil)
    local direction = if dim == 2 then {1,0} else {0,0,-1}
    for i=1,3 do
        local h = hits[i]
        if i < 3 then
            assert(gaps[i][1] == h[1] and gaps[i][2] == h[2] and gaps[i][3] == nil)
        end
        for j=1,dim do
            assert(h[3][j] == direction[j])
            assert(h[4][j] == point(1)[j] and h[5][j] == point(1+h[1])[j])
        end
    end
    local canReach = nearest[1] <= 2
    tick += 1
    score += nearest[2]
    log[tick] = {dim=dim,hits=hits,canReach=canReach,next=nextUp[1][2]}
    if tick == 14 then ax.finish_match({scores={score,gate}}) end
end
local function draw()
    for i=1,tick do
        local r = log[i]
        local a,b,c = r.hits[1],r.hits[2],r.hits[3]
        local k = if r.dim == 2 then 1 else 3
        ax.rect(a[1],a[2],b[1],b[2],r.dim)
        ax.rect(c[1],c[2],if r.canReach then 2 else 1,r.next,1000+100*a[3][k]+10*a[4][k]+a[5][k])
    end
end
return {init=function() end,update=update,draw=draw}
