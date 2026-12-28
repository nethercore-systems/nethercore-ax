-- Public Game calls only. Each batch shares one update's native allowance.
local o, d = {0,-0}, {1,0}
local a = {"box",1,1,{2,0},{3,1}}
local function request()
    return {"ray",2,o,d,2,{a},1,{},1}
end
local function reject(status, ...)
    local hits, why = ax.query(...)
    assert(hits == nil and why == status)
end
local function bad(index, value)
    local q = request()
    q[index] = value
    reject("invalid", q)
end
local batches = {
    function()
        reject("invalid")
        reject("invalid",nil)
        reject("invalid",7)
        reject("invalid","ray")
        reject("invalid",request(),request())
        bad(0,1); bad("scale",1); bad(4,nil); bad(2,"2"); bad(1,false)
        bad(3,{0,0,0}); bad(4,{0,0}); bad(4,{1,0,x=1}); bad(4,{1,[3]=2})
        bad(4,{1/0,0}); bad(5,0/0); bad(5,-1); bad(5,1048577); bad(5,"2")
        bad(7,4294967296); bad(7,-1); bad(9,0.5)
        local q = request(); q[9] = 65; reject("hit_limit",q)
        q = request(); q[10] = "bogus"; reject("unsupported",q)
        bad(4,{1e-40,-1e-130})
        q = request(); q[4] = {1048576,2e-38}
        assert(ax.query(q)[1][1]==2)
        q[2] = 4; reject("unsupported",q)
        q = request(); q[4] = {0,0}; q[6] = {}; reject("invalid",q)
        q = request()
        reject("invalid",{})
        reject("invalid",{q,false})
        reject("invalid",{q,[3]=q})
        reject("target_set",{q,request()})
        reject("unsupported",{q,{"ray",3,{0,0,0},{1,0,0},1,q[6],1,{},1}})
        local reach = {"sweep",2,o,{"box",{1,1},0},d,q[6],1,{},1}
        local mixed = assert(ax.query({q,reach}))
        assert(mixed[1][1][1]==2 and mixed[2][1][1]==1)
        local balls = {{"ball",2,1,{2,0},1}}
        local masked = {"ray",2,o,d,2,balls,0,{},1}
        reach[6] = balls
        local rows = assert(ax.query({reach,masked}))
        assert(rows[1][1][2]==2 and not rows[2][1])
        masked[7],masked[8] = 1,{2}
        rows = assert(ax.query({masked,reach}))
        assert(not rows[1][1] and rows[2][1][2]==2)
        balls[1][5] = -1
        reject("invalid",masked)
        balls[1][5],masked[8] = 1,{}
        rows = assert(ax.query({reach,masked}))
        assert(rows[1][1][1]==0 and rows[2][1][1]==1)
        rows = assert(ax.query({masked,reach}))
        assert(rows[1][1][1]==1 and rows[2][1][1]==0)
        reject("unsupported",{{"sweep",2,o,1,d,q[6],1,{},1}})
        local group = {}
        for i=1,17 do group[i] = q end
        reject("batch_limit",group)
        q[9] = 2; reject("unsupported",{q})

        local r = {origin=o,direction={1,-9.871031767461413e-178},distance=2,mask=1,exclude={},limit=1,normal=true}
        local other = {origin=o,direction=d,distance=2,mask=1,exclude={1},limit=1}
        local pair = {dimension=2,targets={a},rays={r,other}}
        local hits,why,detail = ax.query_group(pair)
        assert(not hits and why=="invalid" and detail=="row 2.normal must be true or false")
        local x,y = {},{}
        r[x],r[y] = 1,2
        hits,why,detail = ax.query_group(pair)
        assert(not hits and why=="invalid" and detail=="unknown fields in row 1")
        r[x],r[y] = nil,nil
        other.normal,other.exclude = false,{0}
        hits,why,detail = ax.query_group(pair)
        assert(not hits and why=="invalid" and detail=="row 2.exclude (invalid)")
        other.exclude = {1}
        hits = assert(ax.query_group(pair))
        assert(hits[1].distance==2 and hits[1].id==1 and hits[1].normal[1]==-1 and hits[2]==false)
        other.exclude = {}
        hits = assert(ax.query_group(pair))
        assert(hits[2].id==1 and hits[2].normal==nil)
        pair.rows = {{origin=o,body=reach[4],motion={1,1e-40},mask=1,exclude={},limit=1},r}
        hits,why = ax.query_group(pair)
        assert(not hits and why=="invalid")
        pair.rays = nil
        hits = assert(ax.query_group(pair))
        assert(hits[1].fraction==1 and hits[2].distance==2)
        pair.targets,r.exclude = {a,balls[1]},{2}
        hits = assert(ax.query_group(pair))
        assert(hits[1].id==2 and hits[2].id==1)
        r.motion = d
        hits,why = ax.query_group(pair)
        assert(not hits and why=="invalid")
    end,
    function()
        for i=1,2 do
            local key = if i==1 then 6 else 8
            local v = if i==1 then a else 1
            bad(key,{[0]=v}); bad(key,{v,[3]=v}); bad(key,{v,name=v})
            bad(key,{[0.5]=v}); bad(key,{[999999]=v}); bad(key,false)
        end
    end,
    function()
        bad(8,{0}); bad(8,{1.5}); bad(8,{"1"}); bad(8,{1/0})
        bad(6,{a,a}); bad(6,{{"box",0,1,a[4],a[5]}})
        bad(6,{{"box",1.5,1,a[4],a[5]}}); bad(6,{{"box","1",1,a[4],a[5]}})
    end,
    function()
        local q,r = request(),request()
        q[3],q[5] = {2,0},0
        r[6],r[7] = q[6],0
        q[6][2] = {"box",2,0,{3,0},{1,1},0/0}
        reject("invalid",{q,r})
        q[6][2] = a
        reject("invalid",{q,r})
        q[6][2] = nil
        local hits,why = ax.query({q,r})
        assert(why == nil and hits[1][1][1] == 0 and hits[2][1] == nil)
    end,
    function()
        local q = request()
        q[9] = 0; q[6] = {a,a}; q[8] = {1}; reject("invalid",q)
        q[8] = {2}
        local b = {"box",2,2,{3,0},{3,1}}
        q[6] = {a,b}
        reject("invalid", q)
        b[4] = {0/0,1}; reject("invalid",q)
        b[4] = {-1/0,0}; reject("invalid",q)
        b[4] = {1,0}; b.rotation = 1; reject("invalid",q)
        b.rotation = nil; b[1] = "sphere"; reject("unsupported",q)
        q[9] = 1; q[8] = {}; b[1] = "box"; b[5] = {0,0}
        reject("invalid",q)
    end,
    function()
        local q = request()
        local many = {}
        for i=1,16 do many[i] = {"box",17-i,1,a[4],a[5]} end
        q[6] = many; q[9] = 16
        local hits = ax.query(q)
        for i=1,16 do assert(hits[i][1] == 2 and hits[i][2] == i) end
        q[9] = 0; q[8] = {16}
        many[1][5] = a[4]; reject("invalid",q)
        many[1][5] = a[5]; q[9] = 1
        hits = ax.query(q)
        assert(hits[1][1] == 2 and hits[1][2] == 1 and hits[2] == nil)
        q[6] = {}; q[8] = {}
        for i=1,65 do q[8][i] = i end
        reject("exclusion_limit",q)
    end,
    function()
        local q = request()
        q[5] = 2-1/8388608; assert(ax.query(q)[1] == nil)
        q[5] = 2-1/16777216; assert(ax.query(q)[1][1] == 2)
        q[3] = {0,-1}; assert(ax.query(q)[1] == nil)
        q[3] = {2,0}; q[4] = {-1,0}; q[5] = -0
        local hit = ax.query(q)[1]; assert(hit[1] == 0 and 1/hit[1] > 0)
        q[3] = {0,0}; q[4] = {0,1}; q[5] = 3
        q[6] = {{"box",4294967295,2147483648,{0,3},{1,4}}}
        q[7] = 2147483648; assert(ax.query(q)[1][2] == 4294967295)
        q[7] = 1; assert(ax.query(q)[1] == nil)
        local small = 1
        for i=1,130 do small /= 2 end
        bad(5,small)
        q = request(); q[3] = {small,0}; q[4] = {1,small*small}
        assert(ax.query(q)[1][1]==2)
        q[6] = {{"box",1,1,{3,-small},{1,1},small}}
        assert(ax.query(q)[1][1]==2)
        q[6] = {{"box",1,1,{0,0},{small,1}}}
        reject("invalid",q)
    end,
    function()
        for dim=2,3 do
            local function point(x,y) return if dim==2 then {x,y} else {x,y,0} end
            local lo,hi = if dim==2 then {-1,-1} else {-1,-1,-1}, if dim==2 then {1,1} else {1,1,1}
            local q = {"ray",dim,point(3,1),point(-2,0),2,{{"box",1,1,lo,hi}},1,{},1}
            assert(ax.query(q)[1][1] == 2)
            q[5] = 1; assert(ax.query(q)[1] == nil)
            q[5] = 2; q[3] = point(3,2); assert(ax.query(q)[1] == nil)
            q[5] = 0; q[3] = point(0,0)
            local distance = ax.query(q)[1][1]
            assert(distance == 0 and 1/distance > 0)
        end
    end,
    function()
        -- Move the nearest box behind the tie, then restore it in both orders.
        local function box(id,x) return {"box",id,1,{x,-1,-1},{x+1,1,1}} end
        local b,c = box(7,2),box(3,2)
        for i=1,2 do
            local gate = box(9,1)
            local q = {"ray",3,{0,0,0},{1,0,0},4,if i==1 then {b,c,gate} else {gate,c,b},1,{9},1}
            local h = ax.query(q)
            assert(h[1][1] == 2 and h[1][2] == 3 and h[2] == nil)
            q[8] = {}; gate[4][1],gate[5][1] = 3,4
            h = ax.query(q)
            assert(h[1][1] == 2 and h[1][2] == 3 and h[2] == nil)
            gate[4][1],gate[5][1] = 1,2; q[9] = 3
            h = ax.query(q)
            assert(h[1][1] == 1 and h[1][2] == 9 and h[2][1] == 2 and h[2][2] == 3)
            assert(h[3][1] == 2 and h[3][2] == 7 and h[4] == nil)
        end
    end,
    function()
        -- The deformation probe uses a fixed proxy, not the rendered mesh.
        local box = {"box",5,1,{-0.75,-0.75,1},{0.25,0.75,1.25}}
        local q = {"ray",3,{-0.25,0.5625,4},{0,0,-1},8,{box},1,{},1}
        local function miss()
            local h,why = ax.query(q)
            assert(why == nil and h[1] == nil)
        end
        box[5][2] = 0.375; miss()
        box[5][2] = 0.75; q[3][2] = 0.875; miss()
        q[3][2] = 0.5625; q[4] = {1,12,0}; miss()
        q[4] = {0,0,-1}
        local h = ax.query(q)
        assert(h[1][1] == 2.75 and h[1][2] == 5)
    end,
    function()
        -- Enter either face of each unit slab exactly at the inclusive cap.
        for dim=2,3 do
            for axis=1,dim do
                for sign=-1,1,2 do
                    local origin, direction, lo, hi = {}, {}, {}, {}
                    for i=1,dim do
                        origin[i], direction[i], lo[i], hi[i] = 0, 0, -1, 1
                    end
                    origin[axis], direction[axis] = -3*sign, 4*sign
                    local hits, err = ax.query({"ray",dim,origin,direction,2,{{"box",5,1,lo,hi}},1,{},1})
                    assert(err == nil and hits[1][1] == 2 and hits[1][2] == 5)
                end
            end
        end
    end,
    function()
        -- The same 5-12-13 shot at different input scales. The distance
        -- is inclusive, and shortening it by one f32 step misses.
        local q = {"ray",3,{0,0,0},{5,12,0},13,{{"box",1,1,{5,0,-1},{6,13,1}}},1,{},1,"normal"}
        for i=1,2 do
            local h = ax.query(q)[1]
            assert(h[1] == 13 and h[3][1] == -1 and h[3][2] == 0 and h[3][3] == 0)
            q[5] = 13-1/1048576
            assert(ax.query(q)[1] == nil)
            q[4], q[5] = {455,1092,0}, 13
        end
        q[4],q[5] = {1,12,0},20
        q[6] = {{"box",1,1,{1,0,-1},{2,12,1}}}
        assert(ax.query(q)[1][1] == 12.041594505310059) -- binary32 sqrt(145)
    end,
    function()
        local q = {"ray",2,{0,0},{1,1},4,{{"box",5,1,{2,2},{3,3}}},1,{},1,"normal"}
        local h = ax.query(q)[1]
        assert(h[3][1] == h[3][2] and math.abs(h[3][1]+math.sqrt(0.5)) < 0.000001)
        q[3],q[5] = {2.5,2.5},0
        h = ax.query(q)[1]
        assert(h[1] == 0 and h[3] == nil)
        q[3],q[4] = {2,2.5},{-1,0}
        assert(ax.query(q)[1][3] == nil)
        q[4] = {1,0}
        h = ax.query(q)[1]
        assert(h[1] == 0 and h[3][1] == -1 and 1/h[3][2] > 0)
        q[10] = nil
        assert(ax.query(q)[1][3] == nil)
    end,
    function()
        local q = request()
        for i=1,65 do q[6][i] = {"box",66-i,1,a[4],a[5]} end
        q[9] = 0; reject("target_limit",q)
        q[9] = 1; reject("target_limit",{q,q})
        q[6][65] = nil
        q[9],q[10] = 64,"normal"
        local all = assert(ax.query(q))
        assert(all[1][2] == 2 and all[64][2] == 65 and all[64][3][1] == -1)
        q[9],q[8] = 1,{2}
        local hits = ax.query(q)
        assert(hits[1][2] == 3 and hits[1][3][1] == -1 and hits[2] == nil)
        local group = {}
        for i=1,16 do group[i] = q end
        for i=1,64 do q[8][i] = 2 end
        q[6] = {a}
        local volley = assert(ax.query(group))
        assert(volley[16][1][2] == 1 and hits[1][2] == 3 and all[1][2] == 2)
    end,
    function()
        local q = request()
        for i=1,64 do q[6][i] = {"box",65-i,1,a[4],a[5]} end
        q[9] = 64
        local hits = ax.query(q)
        for i=1,64 do
            assert(hits[i][1] == 2 and hits[i][2] == i)
        end
        assert(hits[65] == nil)
    end,
}
local function outside_update()
    reject("invalid",request())
    local hit,why = ax.query_group({dimension=2,targets={a},rays={
        {origin=o,direction=d,distance=2,mask=1,exclude={},limit=1,normal=true}
    }})
    assert(not hit and why=="invalid")
end
local tick = 0
return {
    init=outside_update,
    draw=outside_update,
    update=function()
        tick += 1
        batches[tick]()
        if tick == 15 then
            ax.finish_match({draw=true})
        else
            local hits, err = ax.query(request())
            assert(err == nil and hits[1][1] == 2 and hits[1][2] == 1 and hits[2] == nil)
        end
    end,
}
