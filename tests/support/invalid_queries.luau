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
        bad(7,4294967296); bad(7,-1); bad(9,17); bad(9,0.5)
        local q = request(); q[4] = {1,1}; reject("unsupported",q)
        q[2] = 4; reject("unsupported",q)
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
        local q = request()
        q[8] = {2}; q[9] = 0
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
        q[9] = 0; many[17] = {"box",17,1,a[4],a[5]}; reject("invalid",q)
        q[6] = {}; q[8] = {}
        for i=1,17 do q[8][i] = i end
        reject("invalid",q)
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
        bad(3,{small,0}); bad(4,{1,small*small})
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
}
local tick = 0
return {
    init=function() reject("invalid",request()) end,
    draw=function() reject("invalid",request()) end,
    update=function()
        tick += 1
        batches[tick]()
        if tick == 7 then
            ax.finish_match({draw=true})
        else
            local hits, err = ax.query(request())
            assert(err == nil and hits[1][1] == 2 and hits[1][2] == 1 and hits[2] == nil)
        end
    end,
}
