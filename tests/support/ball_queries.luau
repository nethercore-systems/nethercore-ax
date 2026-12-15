-- Analytic controls in both dimensions, each batch in a fresh update.
local tick = 0
local function update()
    local dim = if tick < 6 then 2 else 3
    local batch = if dim == 2 then tick else tick-6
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
            -- 4 + 2^-24 rounds to 4 in binary32. This is NOT touching.
            a[4] = v(2,1/4096)
            assert(check(op) == nil)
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
    elseif batch == 2 then
        -- A at (1,2), B at (8,6), radii 2 and 3. At half travel
        -- B-A = (3,4); both witnesses are (6.2,3.6).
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
    else
        local many = {}
        for i=1,16 do many[i] = ball(i,2,0) end
        q[6] = many; q[9] = 0; q[7] = 0
        assert(check("contact") == nil)
        reject("budget")
        q[6] = {a}; q[9] = 1; q[7] = 1
        assert(check("contact")[2] == 9)
    end
    tick += 1
    if tick == 12 then ax.finish_match({draw=true}) end
end
return {init=function() end,update=update,draw=function() end}
