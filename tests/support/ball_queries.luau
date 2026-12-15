-- Analytic controls in both dimensions, each batch in a fresh update.
local tick = 0
local function update()
    local dim = if tick < 16 then 2 else 3
    local batch = if dim == 2 then tick else tick-16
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
    local function close(x,y) assert(x-y < 0.000001 and y-x < 0.000001) end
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
    elseif batch == 5 then
        local many = {}
        for i=1,16 do many[i] = ball(i,2,0) end
        q[6] = many; q[9] = 0; q[7] = 0
        assert(check("contact") == nil)
        reject("budget")
        q[6] = {a}; q[9] = 1; q[7] = 1
        assert(check("contact")[2] == 9)
    elseif batch == 6 then
        -- At 9/14 travel the perpendicular offset (-4,3) has length 5.
        q[4],q[5],a[4],a[5] = 2,v(42,56),v(23,39),3
        local h = check("sweep")
        close(h[1],9/14); close(h[3][axis],-0.8); close(h[3][2],0.6)
        for i=4,5 do close(h[i][axis],25.4); close(h[i][2],37.2) end
        a[4] = v(23-1/524288,39); assert(check("sweep") == nil)
        a[4] = v(23+1/524288,39); h = check("sweep")
        close(h[1],0.6428013556386744); close(h[3][axis],-0.7995310058951383)
        -- Half chord = sqrt(4-y*y); enter before the closest approach.
        q[4],q[5],a[4],a[5] = 1,v(8,0),v(4,2-1/8388608),1
        h = check("sweep")
        close(h[1],0.49991368325553587); close(h[3][axis],0.0003452669778565287)
        for i=3,5 do close(h[i][2],1-1/16777216) end
        for i=4,5 do close(h[i][axis],3.9996547330221435) end
        a[4] = v(4,2+1/4194304); assert(check("sweep") == nil)
    elseif batch == 7 then
        -- In units of 2^-24 the gaps are 6 and 7, the step is 16.
        q[3],q[5],a[4] = v(1-3/8388608,0),v(1/1048576,0),v(3,0)
        local b = ball(3,3,0); b[5] = 1-1/16777216
        q[1],q[6],q[9] = "sweep",{a,b},2
        local hits = ax.query(q)
        assert(hits[1][2] == 9 and hits[1][1] == 3/8 and hits[2][2] == 3 and hits[2][1] == 7/16)
        q[6],q[9] = {b,a},1
        hits = ax.query(q)
        assert(hits[1][2] == 9 and hits[1][1] == 3/8 and hits[2] == nil)
        q[8] = {9}; assert(check("sweep")[1] == 7/16)
        q[8] = {3}; assert(check("sweep")[1] == 3/8)
        q[3],q[5],q[6] = v(1-1/16777216,0),v(1,0),{a}
        assert(check("sweep")[1] == 1/16777216)
        -- A true positive time below binary32 normal range cannot become a start hit.
        local tiny = 1
        for i=1,120 do tiny /= 2 end
        q[3],q[4],q[5],q[6] = zero,tiny,v(1048576,0),{a}
        a[4],a[5] = v(3*tiny,0),tiny
        reject("invalid")
    elseif batch == 8 then
        -- 4 + y² rounds to 4 even in binary64. Only y=0 touches.
        a[4] = v(2,1/134217728)
        assert(not check("overlap") and not check("contact") and not check("sweep"))
        q[5] = v(0,1/33554432)
        local b = ball(3,2,1/67108864)
        q[6],q[9] = {a,b},2
        local hits = ax.query(q)
        assert(hits[1][2] == 9 and hits[1][1] == 1/4 and hits[2][2] == 3 and hits[2][1] == 1/2)
        q[6],q[9] = {b,a},1
        assert(check("sweep")[2] == 9)
        q[8] = {9}; assert(check("sweep")[1] == 1/2)
    elseif batch == 9 then
        q[5],a[4] = v(1,0),v(1,2)
        q[3] = v(-1/67108864,0); assert(not check("sweep"))
        q[3] = zero; assert(check("sweep")[1] == 1)
        -- At speed 2^20 a gap of 2^-106 gives the least normal time.
        local gap = 1
        for i=1,106 do gap /= 2 end
        q[3],q[5],a[4] = v(-gap,0),v(1048576,0),v(2,0)
        assert(check("sweep")[1] == gap/1048576)
        q[3] = v(-gap/2,0); reject("invalid")
        q[3],q[5] = v(gap,0),zero
        assert(check("contact")[1] == gap)
    elseif batch == 10 then
        -- Residual (1,2,2)*8191/k is perpendicular and exactly three units long in this basis.
        local k = if dim == 2 then 1 else 16384
        q[2],q[3],q[4],a[5] = 3,{0,0,0},8191/k,16382/k
        a[4] = {-8197/k,24573/k,16385/k}
        q[5] = {-16388/k,8191/k,3/k}; assert(check("sweep")[1] == 1)
        q[5] = {-32776/k,16382/k,6/k}; assert(check("sweep")[1] == 0.5)
        a[4][3] = (16385-1/512)/k; assert(check("sweep")[1] < 0.5)
        a[4][3] = (16385+1/512)/k; assert(not check("sweep"))
    elseif batch == 11 then
        -- At entry B-A is 16u; subtracting rounded travel can reverse it.
        local u = 1/72057594037927936
        q[4],a[5] = 8*u,8*u
        for sign=-1,1,2 do
            q[3],q[5],a[4] = v(-sign,0),v(23*sign,0),v(5*u*sign,0)
            local h = check("sweep")
            assert(h[3][axis] == sign and h[4][axis] == -3*u*sign and h[5][axis] == -3*u*sign)
        end
        -- Along (3,4), entry offset (6,8)u; B's radius is 6u.
        q[3],q[4],q[5],a[4],a[5] = v(-3,-4),4*u,v(69,92),v(3*u,4*u),6*u
        local h = check("sweep")
        close(h[3][axis],0.6); close(h[3][2],0.8)
        for i=4,5 do close(h[i][axis]/u,-0.6); close(h[i][2]/u,-0.8) end
    elseif batch == 12 then
        local r = 1/67108864
        q[4],q[5],a[4],a[5] = r,v(786431,0),v(500001,2*r),r
        local h = check("sweep")
        assert(h[3][axis] == 0 and h[3][2] == 1 and h[4][2] == r and h[5][2] == r)
        a[4] = v(500001,2*r*(1-1/16777216))
        h = check("sweep")
        close(h[3][axis],0.0003452669778563649)
        for i=4,5 do assert(h[i][axis] == 500001); close(h[i][2]/r,1-1/16777216) end
        a[4] = v(500001,2*r*(1+1/8388608)); assert(not check("sweep"))
        -- Squaring the unscaled diameter would underflow in Parry.
        local k = 1
        for i=1,126 do k /= 2 end
        q[4],q[5],a[4],a[5] = k,v(0,4*k),v(0,4*k),k
        h = check("sweep")
        assert(h[1] == 0.5 and h[3][2] == 1 and h[4][2] == 3*k and h[5][2] == 3*k)
    elseif batch == 13 then
        -- The large surface passes through zero. Both local offsets
        -- cancel their centres at touch, also after swapping roles.
        local u = 1/1048576
        q[3],q[4],a[4],a[5] = v(-480000,-640000),800000,v(3*u,4*u),5*u
        local function touch(op)
            local h = check(op)
            assert(h[1] == 0)
            for i=4,5 do assert(h[i][axis] == 0 and h[i][2] == 0) end
        end
        touch("contact"); touch("sweep")
        q[5] = v(-3,-4); touch("sweep")
        q[5],q[3],q[4],a[4],a[5] = zero,a[4],a[5],q[3],q[4]
        touch("contact")
        q[3] = zero
        local h = check("contact")
        assert(h[4][axis] == -3*u and h[4][2] == -4*u and h[5][axis] == 0 and h[5][2] == 0)
        close((h[4][axis]*h[3][axis]+h[4][2]*h[3][2])/u,5)
    elseif batch == 14 then
        -- With c=sqrt((5+u)^2-16), A enters at x=3-c. Rationalize
        -- (3-c)/u=-(10+u)/(3+c); the B surface gives the same point.
        local u = 1/1152921504606846976
        for sign=-1,1,2 do
            q[3],q[4],q[5],a[4],a[5] = v(-sign,0),u,v(2*sign,0),v(3*sign,4),5
            local h = check("sweep")
            close(h[4][axis]/u*sign+5/3,3/5); close(h[4][2]/u,4/5)
            close(h[5][axis]/u*sign,-16/15); close(h[5][2]/u,4/5)
            assert(h[4][axis] == h[5][axis] and h[4][2] == h[5][2])
        end
    else
        -- Translation along Y must not erase X. At entry the source
        -- centre is -4u or -12u along the mirrored axis; its surface
        -- adds 4u. The target surface independently gives 0 or -8u.
        local u = 1/1152921504606846976
        for sign=-1,1,2 do
            q[3],q[4],q[5] = v(-4*sign,-2),5*u,v(8*sign,6)
            for k=0,1 do
                a[4],a[5] = v(4*sign,4),5
                if k == 1 then a[4],a[5] = v(0,1),10*u end
                local h = check("sweep")
                for j=4,5 do
                    assert(h[j][axis] == -8*k*u*sign and h[j][2] == 1)
                end
            end
            -- Off-axis entry: the X component of the normal itself
            -- cancels to sign*u/5 to first order, not zero.
            q[3],q[4],q[5],a[4],a[5] = v(-sign,0),u,v(2*sign,2),v(0,6),5
            local h = check("sweep")
            close(h[3][axis]*sign/u,1/5)
            for j=4,5 do close(h[j][axis]*sign/u,-1); assert(h[j][2] == 1) end
        end
    end
    tick += 1
    if tick == 32 then ax.finish_match({draw=true}) end
end
return {init=function() end,update=update,draw=function() end}
