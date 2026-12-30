-- One wall face and one moving attachment, viewed in the plane and in space.
local tick = 0
local function update()
    local dim = 2 + tick%2
    local function v(x,y,z) return if dim == 2 then {x,y} else {x,y,z} end
    local o, right = v(0,0,0), v(8,0,0)
    local vertices = {v(5,-3,-3),v(5,3,-3),if dim == 2 then {8,0} else {5,0,3}}
    local face = {41,1,2,3}
    local wall = {"mesh",3,1,vertices,{face}}
    local rotation = if dim == 2 then 0 else {0,0,0,1}
    local box = {"box",v(1,1,1),rotation}
    local capsule = {"capsule",v(0,0.5,0),1}
    local function reject(q,want)
        local hits,why = ax.query(q)
        assert(hits == nil and why == want)
    end

    if tick < 2 then
        for _,body in ipairs({1,box,capsule}) do
            local function hit(op,at,motion)
                local h = assert(ax.query({op,dim,at,body,motion,{wall},1,{},1}))[1]
                assert(h[2] == 3 and h.part == 41)
                return h
            end
            local near = hit("closest",o,o)
            assert(near[1] > 3.9 and near[1] < 4.1 and near[3][1] > 0.9)
            assert(near[4][1] < near[5][1] and hit("distance",o,o)[1] == near[1])
            local moving = hit("sweep",o,right)
            assert(moving[1] > 0.49 and moving[1] < 0.51 and moving[3][1] > 0.9)
            local inside = v(4.5,0,0)
            for _,op in ipairs({"overlap","closest","sweep"}) do
                local h = hit(op, inside, o)
                assert(h[1] == 0 and h[3] == nil)
            end
            reject({"contact",dim,o,body,o,{wall},1,{},1},"unsupported")
        end
        if dim == 3 then
            local back = assert(ax.query({"ray",3,right,{-1,0,0},4,{wall},1,{},1,"normal"}))[1]
            assert(back[1] == 3 and back[3][1] > 0.9)
        else
            local inside = assert(ax.query({"ray",2,{6,0},{1,0},4,{wall},1,{},1,"normal"}))[1]
            assert(inside[1] == 0 and inside[3] == nil)
        end
    elseif tick < 4 then
        -- A quarter turn places the child at x=4. Hide the nearer ball by mask.
        local p = v(0,-2,0)
        local child = {"ball",12,2,v(0,0,0),1}
        local turn = if dim == 2 then math.pi/2 else {0,0,1,1}
        local unit = v(1,1,1)
        local hull = if dim==2 then {{1,0},{0,1},{-1,0},{0,-1}}
            else {{1,0,0},{-1,0,0},{0,-1,0},{0,1,0},{0,0,-1},{0,0,1}}
        for _,piece in ipairs({{"ball",2,1,p,1},{"box",2,1,p,unit,rotation},
            {"capsule",2,1,p,v(1,0,0),1},{"hull",2,1,p,hull}}) do
            local gate = {"compound",7,3,v(2,0,0),{piece,child},turn}
            local q = {"ray",dim,o,right,8,{gate},1,{},2}
            local h = assert(ax.query(q))[1]
            assert(h[2]==7 and h.part==2 and h[1]>2.9 and h[1]<3.1)
            q[7]=3
            local all = assert(ax.query(q))
            assert(#all==1 and all[1].part==12)
            gate[3]=1
            assert(ax.query(q)[1].part==2)
        end
        local batch = {"compound",6,1,o,{{"ball",9,1,v(1.75,0,0),1},{"ball",12,1,v(1,0,0),1}}}
        local contact = assert(ax.query({"contact",dim,o,1,o,{batch},1,{},1}))[1]
        assert(contact.part == 12 and contact[1] == 1 and contact[3][1] == 1)
        local tangent = assert(ax.query({"closest",dim,v(3.75,0,0),1,o,{batch},1,{},1}))[1]
        assert(tangent.part == 9 and tangent[1] == 0 and tangent[3] == nil)
    else
        -- An earlier hit, exclusion, or mask cannot hide malformed data.
        local orb = {"ball",17,1,v(2,0,0),1}
        local gate = {"compound",9,1,o,{orb}}
        local q = {"ray",dim,o,right,8,{orb,wall,gate},1,{3},1}
        for _,bad in ipairs({{0,1,2,3},{9,1,2,4},{9,1,1,3},{41,3,2,1}}) do
            wall[5][2] = bad
            reject(q,"invalid")
        end
        wall[5][2] = nil
        local original = vertices[3]
        vertices[3] = v(5,0,-3)
        reject(q,"invalid")
        vertices[3] = original
        gate[3] = 2
        gate[5][2] = orb
        reject(q,"invalid")
        gate[5][2] = gate
        reject(q,"unsupported")
        gate[5] = {}
        reject(q,"invalid")
        gate[5] = {orb}
        local h = assert(ax.query(q))[1]
        assert(h[2]==17 and h.part == nil)
    end
    tick += 1
    if tick == 6 then ax.finish_match({draw=true}) end
end
return {init=function() end,update=update,draw=function() end}
