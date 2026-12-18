--@import hit beam
-- Each pilot steers with drive, aims independently and taps fire to tag
-- the other pilot. Holding guard blocks both incoming and outgoing shots.
local rails = {
    {"box",1,1,{3,11},{157,14}}, {"box",2,1,{3,122},{157,125}},
    {"box",3,1,{3,14},{6,122}}, {"box",4,1,{154,14},{157,122}}
}
local s = {x={40,120}, y={64,64}, dx={1,-1}, dy={0,0},
           score={0,0}, shots={0,0}, guard={}, flash={0,0}, path={}, rail={0,0}}

-- One listener per pilot. Each Console uses its first local pilot,
-- even on a shared screen. Keep the ears in place as the last shot decays.
local function listen()
    for i = 1, 2 do
        ax.listener({s.x[i], s.y[i], -20}, {1, 0, 0}, i)
    end
end

local function update()
    if s.finished then listen() return end
    -- Resolve both movements before either shot. Positive stick Y points up.
    for i = 1, 2 do
        local input = ax.input(i)
        local drive, aim = input.vectors[1], input.vectors[2]
        s.x[i] = math.clamp(s.x[i] + drive[1]*2/32767, 8, 152)
        s.y[i] = math.clamp(s.y[i] - drive[2]*2/32767, 16, 120)
        local length = math.sqrt(aim[1]*aim[1] + aim[2]*aim[2])
        if length > 0 then
            s.dx[i], s.dy[i] = aim[1]/length, -aim[2]/length
        end
        if drive[1] ~= 0 or drive[2] ~= 0 then
            local speed = math.max(math.abs(drive[1]), math.abs(drive[2])) / 32767
            ax.loop(i, "drive", {position={s.x[i],s.y[i],0}, distance=55, gain=0.17, pitch=0.8+0.4*speed})
        end
        s.guard[i] = ax.held(i, 2)
        s.flash[i] = math.max(0, s.flash[i] - 1)
    end
    listen()
    for i = 1, 2 do
        local other = 3 - i
        if ax.pressed(i, 1) and not s.guard[i] then
            s.shots[i] += 1
            s.flash[i] = 8
            local tagged, path, rail = hit(rails,s.x[i],s.y[i],s.dx[i],s.dy[i],s.x[other],s.y[other])
            s.path[i], s.rail[i] = path, rail
            ax.sound(100+i, "fire", {position={s.x[i],s.y[i],0}, distance=64, gain=0.22})
            if rail ~= 0 then
                ax.sound(200+i, "bank", {position={path[2][1],path[2][2],0}, distance=70, gain=0.25})
            end
            if tagged and not s.guard[other] then
                ax.sound(300+i, "hit", {position={s.x[other],s.y[other],0}, distance=64, gain=0.3})
                s.score[i] = 1
                s.finished = true
            end
        end
    end
    if s.finished then ax.finish_match({scores=s.score}) end
end

local function box(x, y, w, h, color)
    ax.sprite(1, 1, 1, 1, 1, math.round(x), math.round(y), w, h, color)
end

local function draw()
    local state = ax.view("shared").sample
    ax.canvas(160,128)
    box(0,0,160,128,0x071021ff)
    box(3,11,154,114,0x162844ff)
    box(79,11,2,114,0x283e5cff)
    for i = 1, 4 do
        local lo, hi = rails[i][4], rails[i][5]
        local lit = (state.flash[1] > 0 and state.rail[1] == i) or (state.flash[2] > 0 and state.rail[2] == i)
        box(lo[1], lo[2], hi[1]-lo[1], hi[2]-lo[2], if lit then 0xffffffff else 0x42749aff)
    end
    for i = 1, 2 do
        local x, y = state.x[i], state.y[i]
        local color = if i == 1 then 0x43f6dfff else 0xffad45ff
        ax.text(1, if state.score[i] == 1 then "1" else "0", if i == 1 then 60 else 94, 0, color)
        if state.guard[i] then box(x-6,y-6,12,12,0xffffffff) end
        box(x-4,y-4,8,8,color)
        box(x-2,y-2,4,4,0x071021ff)
        if state.flash[i] > 0 then
            local path = state.path[i]
            local last = if state.rail[i] == 0 then 2 else 3
            for leg = 2, last do
                local a, b = path[leg-1], path[leg]
                local dx, dy = b[1]-a[1], b[2]-a[2]
                local steps = math.max(1, math.ceil(math.sqrt(dx*dx+dy*dy)/5))
                for j = 1, steps do
                    box(a[1]+dx*j/steps-1, a[2]+dy*j/steps-1, 2,2,0xffffffff)
                end
            end
        else
            for j = 1, 6 do
                box(x+j*2*state.dx[i]-1, y+j*2*state.dy[i]-1, 2,2,color)
            end
        end
    end
end
return {init=function() end, update=update, draw=draw, sample=s}
