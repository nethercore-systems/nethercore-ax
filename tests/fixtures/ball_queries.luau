-- Each batch gets a fresh update. Exercise Z in 3D, not just a padded XY plane.
local tick = 0
local function update()
    local dim = if tick < 17 then 2 else 3
    local batch = tick % 17
    local function v(x,y) return if dim == 2 then {x,y} else {0,y,x} end
    local function ball(id,x,y) return {"ball",id,1,v(x,y),1} end
    local zero = v(-0,0)
    local a = ball(9,2,0)
    local q = {"contact",dim,zero,1,zero,{a},1,{},1}
    local function check(op)
        q[1] = op
        local hits,why = ax.query(q)
        assert(why == nil)
        return hits[1]
    end
    local function reject(why)
        local hits,err = ax.query(q)
        assert(hits == nil and err == why)
    end
    local axis = if dim == 2 then 1 else 3
    if batch == 0 then
        for i=1,3 do
            local op = if i == 1 then "overlap" elseif i == 2 then "contact" else "sweep"
            a[4] = v(2,0)
            local h = check(op)
            assert(h[1] == 0 and 1/h[1] > 0 and h[2] == 9)
            if i == 1 then assert(h[3] == nil) else
                assert(h[3][axis] == 1 and h[4][axis] == 1 and h[5][axis] == 1 and 1/h[3][2] > 0)
            end
            -- Parry rounds the squared distance to four in all three calls.
            a[4] = v(2,1/4096)
            assert(check(op)[1] == 0)
        end
    elseif batch == 1 then
        a[4] = v(1.5,0)
        local h = check("contact")
        assert(h[1] == 0.5 and h[3][axis] == 1 and h[4][axis] == 1 and h[5][axis] == 0.5)
        q[5] = v(-8,0)
        h = check("sweep")
        assert(h[1] == 0 and h[3][axis] == 1 and h[5][axis] == 0.5)
        a[4] = zero
        h = check("sweep")
        assert(h[1] == 0 and h[3] == nil and h[4] == nil and h[5] == nil)
        q[5] = zero
        h = check("contact")
        assert(h[1] == 2 and h[3] == nil and h[4] == nil and h[5] == nil)
        a[4] = v(2.125,0)
        assert(not check("overlap") and not check("contact") and not check("sweep"))
    elseif batch == 2 then
        -- B-A = (3,4) at half travel; both witnesses are (6.2,3.6).
        q[3],q[4],q[5],a[4],a[5] = v(1,2),2,v(8,0),v(8,6),3
        local h = check("sweep")
        local function close(x,y) assert(x-y < 0.000001 and y-x < 0.000001) end
        assert(h[1] == 0.5)
        close(h[3][axis],0.6); close(h[3][2],0.8)
        for i=4,5 do close(h[i][axis],6.2); close(h[i][2],3.6) end
        q[5] = v(4-1/4194304,0); assert(check("sweep") == nil)
        q[5] = v(4,0); assert(check("sweep")[1] == 1)
        q[5] = v(8,0); a[4] = v(5,7)
        h = check("sweep"); assert(h[1] == 0.5 and h[3][2] == 1)
        a[4] = v(5,7+1/4096); assert(check("sweep") == nil)
        -- One contact keeps the deepest penetration, even at a higher ID.
        q[5],q[6] = zero,{ball(1,3,2),ball(9,2,2)}
        h = check("contact"); assert(h[1] == 2 and h[2] == 9)
    elseif batch == 3 then
        q[4] = 0; reject("invalid")
        q[4] = 1/0; reject("invalid")
        q[4] = "1"; reject("invalid")
        q[4] = 1; q[5] = v(1,0); reject("invalid")
        q[5] = zero; q[6] = {[0]=a}; reject("invalid")
        q[6] = {a}; q[8] = {[2]=9}; reject("invalid")
        q[8] = {9}; q[9] = 0
        a[5] = -1; reject("invalid")
        a[5] = 1; a[4] = v(0/0,1); reject("invalid")
        a[4] = zero; a[1] = "box"; reject("unsupported")
        a[1] = "ball"; q[6] = {a,a}; reject("invalid")
        q[6] = {a}; q[8] = {}; q[9] = 1; assert(check("contact")[2] == 9)
    elseif batch == 4 then
        local b,c = ball(7,1,0),ball(3,1,0)
        a[3] = 2; a[4] = v(0.5,0)
        q[6] = {b,a,c}; q[7] = 3; q[9] = 2
        local h = ax.query(q)
        assert(h[1][2] == 9 and h[2][2] == 3 and h[3] == nil)
        q[6] = {c,a,b}; q[7] = 1; q[9] = 1
        assert(check("contact")[2] == 3)
        q[7] = 3; assert(check("overlap")[2] == 3)
        q[8] = {3}; assert(check("overlap")[2] == 7)
    elseif batch == 5 then
        local many = {}
        for i=1,16 do many[i] = ball(17-i,2,0) end
        q[6],q[9] = many,16
        local hits = ax.query(q)
        for i=1,16 do assert(hits[i][2] == i and hits[i][3][axis] == 1) end
        q[7],q[9] = 0,0
        assert(ax.query(q)[1] == nil)
        q[6],q[7],q[9] = {a},1,1
        assert(check("contact")[2] == 9 and hits[16][2] == 16)
    elseif batch == 6 then
        -- Pinned f32 characterization, NOT real-arithmetic expectations (#459).
        q[5] = v(8192,0)
        for i=0,1 do
            a[4] = v(4096,2+i/8)
            local h = check("sweep")
            assert(h[1] == 0.5 and h[3][2] == 1+i/16)
        end
        q[3],q[5],a[4] = v(1-3/8388608,0),v(1/1048576,0),v(3,0)
        local b = ball(3,3,0); b[5] = 1-1/16777216
        q[6],q[9] = {a,b},2
        local hits = ax.query(q)
        assert(hits[1][1] == 0.5 and hits[2][1] == 0.5 and hits[1][2] == 3 and hits[2][2] == 9)
        q[6],q[9] = {b,a},1
        assert(check("sweep")[2] == 3)
        q[8] = {3}; assert(check("sweep")[2] == 9)
    elseif batch == 7 then
        local u = 1/1152921504606846976
        q[3],q[4],q[5],a[4],a[5] = v(-4,-2),5*u,v(8,6),v(4,4),5
        local h = check("sweep")
        assert(h[1] == 0.5 and h[4][axis] == 4*u and h[5][axis] == 0)
        a[4],a[5] = v(0,1),10*u
        h = check("sweep"); assert(h[1] == 0.5 and h[3] == nil)
        local step = 1/1048576
        q[3],q[4],q[5],a[4],a[5] = v(-480000,-640000),800000,zero,v(3*step,4*step),5*step
        h = check("contact"); assert(h[1] == 0 and h[4][axis] == -0.03125)
        q[3],q[4],q[5],a[4],a[5] = zero,2,v(42,56),v(23-1/524288,39),3
        h = check("sweep"); assert(h[1] == 10785353/16777216)
    elseif batch == 8 then
        -- Exercise the old headless sphere/box cases through the actual Game API.
        local half = if dim == 2 then {1,1} else {1,1,1}
        q[6] = {{"box",9,1,if dim == 2 then {-1,-1} else {-1,-1,-1},half}}
        assert(check("overlap")[2] == 9)
        q[3] = v(2,1); assert(check("contact")[1] == 0)
        q[3] = v(2,1+1/4096); assert(check("overlap")) -- rounds to touch in f32
        q[3] = v(2,2); assert(not check("overlap"))
        q[3],q[4] = zero,"1"; reject("invalid")
        q[3],q[4] = v("0",0),1; reject("invalid")
        q[3] = v(0/0,0); reject("invalid")
        q[3] = zero; assert(check("contact")[3] == nil)
    elseif batch == 16 then
        -- Compare both gap operations on the same selected targets.
        local half = if dim == 2 then {1,1} else {1,1,1}
        local rotation = if dim == 2 then 0 else {0,0,0,1}
        local points = {v(-1,0),v(0,1),v(0,-1),v(1,0)}
        if dim == 3 then points[5],points[6] = {1,0,0},{-1,0,0} end
        local place = v(5,0)
        local hill = {"hull",4,1,place,points}
        q[6] = {hill,{"box",3,1,place,half,rotation},
            {"capsule",2,1,place,v(0.5,0),0.5},ball(1,5,0)}
        q[9] = 4
        for _, body in ipairs({1,{"box",half,rotation},{"capsule",v(0.5,0),0.5}}) do
            q[4],q[1] = body,"closest"
            local hits = assert(ax.query(q))
            q[1] = "distance"
            local gaps = assert(ax.query(q))
            assert(#hits == 4 and #gaps == 4)
            for i,h in ipairs(hits) do
                assert(h[1] > 2 and h[1] < 4 and h[3][axis] > 0)
                assert(h[4][axis] < h[5][axis])
                assert(h[1] == gaps[i][1] and h[2] == gaps[i][2] and gaps[i][3] == nil)
            end
        end
        q[3] = place
        local inside = check("closest")
        assert(inside[1] == 0 and inside[2] == 1 and inside[3] == nil)
        q[5] = v(0,1); reject("invalid")
        q[3],q[4],q[5],q[6] = zero,1,zero,{hill}
        hill[3],hill[5] = 0,{v(0,0),v(1,0),v(2,0),v(0,0)}
        reject("invalid")
        hill[3],hill[5] = 1,points
        assert(check("distance")[2] == 4)
        if dim == 2 then
            hill[5],hill[6] = {{-1,0},{1,0},{0,2}},math.pi/2
            local ray = {origin=zero,direction={1,0},distance=8,normal=true,mask=1,exclude={},limit=1}
            local move = {origin=zero,body={"box",half,0},motion={6,0},mask=1,exclude={},limit=1}
            local both = assert(ax.query_group({dimension=2,targets={hill},rows={ray,move}}))
            assert(both[1].id==4 and both[2].id==4)
            assert(both[1].distance<4 and both[2].fraction<0.5)
            q[3]=place; assert(check("overlap")[2]==4)
        end
    elseif batch == 14 then
        -- Radius and half-axis are independent. Reject even a masked bad target.
        local body = {"capsule",v(0,0.5),0.5}
        local runner = {"capsule",5,2,v(1.25,0),body[2],0.5}
        q[6] = {runner}
        runner[5] = v(0,1e-60); reject("invalid")
        runner[5] = body[2]
        runner[6] = nil; reject("invalid")
        runner[6] = 0; reject("invalid")
        runner[6] = 0.5
        q[4] = {"capsule",zero,1}; reject("invalid")
        q[4] = {"capsule",v(0,1),1/0}; reject("invalid")
        q[4] = {"capsule",{1},1}; reject("invalid")
        q[4], q[7] = 1, 2
        for i=1,2 do
            local h = check("contact")
            assert(h[1] == 0.25 and h[3][axis] == 1)
            assert(h[4][axis] == (if i==1 then 1 else 0.5) and h[5][axis] == h[4][axis]-0.25)
            q[6][1][4] = v(4,0)
            q[5] = v(5,0)
            local cast = check("sweep")
            assert(math.abs(cast[1]-0.5) < 0.0001 and cast[3][axis] > 0.999)
            q[4], q[5], q[6], q[7] = body, zero, {ball(3,1.25,0)}, 1
        end
        q[6] = {ball(7,0,0.25)}
        assert(check("contact")[3] == nil)
        -- The ball is still on the spine even when the tiny cap radius
        -- falls out of the contact depth. There is no unique direction.
        local r = 1/16777216
        q[4], q[6][1][5] = {"capsule",v(0,1),r}, r
        assert(check("contact")[3] == nil)
        q[4] = body
        runner[4], q[6], q[7] = v(0,0.25), {runner}, 2
        assert(check("contact")[3] == nil)
    elseif batch == 15 then
        local body = {"capsule",v(0,0.6),0.4}
        local identity = if dim == 2 then 0 else {0,0,0,1}
        local half = if dim == 2 then {0.2,1} else {1,1,0.2}
        local wall = {"box",2,2,v(3.2,0),half,identity}
        local runner = {"capsule",7,1,v(0.25,0),body[2],body[3]}
        q[4],q[6],q[7] = body,{runner,wall},3
        reject("unsupported") -- no partial depth result for the runner
        q[8] = {2}
        local h = check("contact")
        assert(h[2] == 7 and math.abs(h[1]-0.55)<0.00001 and h[3][axis] == 1)
        q[7], q[8], q[5] = 2, {}, v(5,0)
        local cast = check("sweep")
        assert(cast[2] == 2 and math.abs(cast[1]-0.52)<0.0001 and cast[3][axis]>0.999)
        q[3], q[5] = v(3,0), zero
        assert(check("overlap")[2] == 2)
        q[5] = v(-5,0)
        local initial = check("sweep")
        assert(initial[1] == 0 and initial[3] == nil)
        q[4], q[6], q[7] = {"box",half,identity}, {runner}, 1
        assert(check("sweep")[3][axis] < -0.999)
        q[1],q[5] = "contact",zero
        reject("unsupported") -- even separated box/capsule contact
    else
        local half = if dim == 2 then {1,1} else {1,1,1}
        local identity = if dim == 2 then 0 else {0,0,0,1}
        local crate = {"box",half,identity}
        local block = {"box",7,1,v(2,0),half,identity}
        q[4],q[6] = crate,{block}
        if batch == 9 then
            assert(check("contact")[1] == 0)
            q[5] = v(-1,0); assert(check("sweep")[1] == 0)
            block[4] = v(4,0)
            q[5] = zero; assert(not check("sweep"))
            q[5] = v(1.99,0); assert(not check("sweep"))
            q[5] = v(2,0); assert(check("sweep")[1] == 1)
            -- Check the compact lists before the named adapter takes the nearest hit.
            local targets = {{"box",5,1,v(6,0),half,identity},block,{"box",3,1,v(6,0),half,identity}}
            local pair = ax.query({
                {"sweep",dim,zero,crate,v(8,0),targets,1,{},1},
                {"sweep",dim,zero,crate,v(8,0),targets,1,{7},1},
            })
            assert(pair[1][2] == nil and pair[2][2] == nil)
            assert(pair[1][1][2] == 7 and pair[1][1][1] == 0.25)
            assert(pair[2][1][2] == 3 and pair[2][1][1] == 0.5)
        elseif batch == 10 then
            -- Both orders of the mixed pair. Check the world axis, motion and witnesses.
            for i=1,2 do
                if i == 1 then q[6] = {a} else q[4],q[6] = 1,{block} end
                q[3],q[5] = v(0.25,0),zero
                local c = check("contact")
                assert(c[1] == 0.25 and c[3][axis] == 1 and c[4][axis] == 1.25 and c[5][axis] == 1)
                q[3],q[5] = v(-2,0),v(4,0)
                local h = check("sweep")
                assert(math.abs(h[1]-0.5) < 0.001 and h[3][axis] > 0.999)
                for j=4,5 do assert(math.abs(h[j][axis]-1) < 0.001) end
            end
            if dim == 3 then
                -- Parry separates these swept boxes before the f32 cast can report a hit at zero.
                block[4],a[3],a[4] = {0,2+1/4194304,0},2,{4,0,0}
                local targets = {block,a}
                local pair = ax.query({
                    {"sweep",3,zero,crate,{1,0,0},targets,3,{},1},
                    {"sweep",3,zero,crate,{4,0,0},targets,2,{},1},
                })
                assert(pair[1][1] == nil)
                assert(pair[2][1][2] == 9 and math.abs(pair[2][1][1]-0.5) < 0.001)
            end
        elseif batch == 11 then
            local bad = if dim == 2 then 1/0 else {0,0,0,0}
            crate[3] = bad; reject("invalid")
            crate[3] = identity; crate[2] = zero; reject("invalid")
            crate[2] = half; crate[4] = 1; reject("invalid")
            crate[4] = nil; crate[1] = "mesh"; reject("unsupported")
            crate[1] = "box"; q[6] = {a,block}
            block[3],block[6] = 0,bad; reject("invalid")
            block[3],block[6] = 1,identity
            assert(check("overlap")[2] == 7)
            q[8] = {7}; assert(check("overlap")[2] == 9)
        elseif batch == 12 then
            -- 3D face clipping can yield no points despite an intersection.
            local r = 1/8192
            for j=1,dim do half[j] = r end
            block[4] = v(r,0)
            assert(check("overlap")[2] == 7)
            local contact = check("contact")
            assert(contact[2] == 7 and contact[1] == (if dim == 3 then 0 else r))
            local hit = check("sweep")
            assert(hit[1] == 0 and hit[2] == 7 and hit[3][axis] == 1)
            q[5] = v(-1,0); assert(check("sweep")[1] == 0)
            q[5],block[4] = zero,v(3*r,0)
            if dim == 3 then
                -- The rotated pair yields neither clipped nor single points.
                q[6][2] = {"box",8,1,zero,half,{0,0.04997917,0,0.99875027}}
                local h = check("contact")
                assert(h[1] == 0 and h[2] == 8 and h[3] == nil)
            else
                assert(not check("sweep"))
            end
        else
            local angle = if dim == 2 then 0.7853981634 else {0,0,0.38268343,0.92387953}
            block[4],block[6] = zero,angle
            q = {"ray",dim,if dim == 2 then {-3,0} else {-3,0,0},
                if dim == 2 then {1,0} else {1,0,0},4,{block},1,{},1,"normal"}
            local hit = check("ray")
            assert(math.abs(hit[1]-(3-math.sqrt(2))) < 0.00001 and hit[3][1] < -0.7)
            if dim == 3 then
                block[6] = {0,0,-0.38268343,-0.92387953}
                local other = check("ray")
                assert(hit[1] == other[1])
                for j=1,3 do assert(hit[3][j] == other[3][j]) end

                -- A settling chassis must still find the floor on the last turn.
                local body = {"box",{1.07,0.825,1.42},{0,-1.92593e-34,0,1}}
                local floor = {"box",55,1,{-24,-0.5,-16},{24,0,16}}
                q = {"sweep",3,{8.768186,4.825,10.012356},body,{0,-5,0},{floor},1,{},1}
                local ground = check("sweep")
                assert(ground[1] == 0.7999999523162842 and ground[2] == 55)
                assert(ground[3][2] < -0.99 and 1/ground[3][3] == math.huge)
                body[3] = {1e-130,-1e-40,0,-1}
                local flat = check("sweep")
                body[3] = {0,0,0,1}
                assert(flat[1] == check("sweep")[1])
                body[3] = {0,0,0,1e-40}
                reject("invalid")
            end
        end
    end
    tick += 1
    if tick == 34 then ax.finish_match({draw=true}) end
end
return {init=function() end,update=update,draw=function() end}
