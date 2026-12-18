local state = { path = {0, 400}, travel = {0, 0} }
local distance = ax.session().params.spawn_distance * 3
local objects = {"floor", "north", "south", "east", "west", "plinth", "pickup", "cube"}
local function update()
    for seat = 1, 2 do
        if ax.held(seat, 1) then
            state.path[seat] += 1
            if state.path[seat] == 800 then state.path[seat] = 0 end
            state.travel[seat] += 1
            if not state.winner and state.travel[seat] == distance then
                state.winner = seat
                ax.finish_match({scores = if seat == 1 then {1, 0} else {0, 1}})
            end
        end
    end
end
-- The two camera axes follow the same square path a quarter lap apart.
local function side(p)
    if p < 0 then p += 800 end
    return math.clamp(math.abs(p - 400) - 200, -100, 100)
end

local names = {"P1 NOVA", "P2 ECHO"}
local lights = {0x29dbeb, 0xff8942}
local function box(x, y, w, h, color)
    ax.sprite(1, 1, 1, 1, 1, x, y, w, h, color)
end

-- Facing both ends of the room, the two rows fill as players race.
-- Rebuild from the sample so correcting a move also rolls back its light.
local function race(view)
    local s = view.sample
    ax.canvas(160, 128)
    for seat = 1, 2 do
        local progress = math.min(1, s.travel[seat] / distance)
        local color = lights[seat]
        for j = 1, 7 do
            local lit = if j <= progress * 7 then color else 0x162131
            for z = -5.8, 5.8, 11.6 do
                ax.mesh("block", {0.65,0,0, 0,0.18,0, 0,0,0.1, (j-4)*0.8,3.72-seat*0.37,z}, lit)
            end
        end
        local x = if seat == 1 then 4 else 84
        box(x, 3, 72, 17, 0x030813e8)
        if seat == view.slot then box(x, 3, 2, 17, 0xffffffff) end
        ax.text(2, names[seat], x+8, 6, color*256+255)
        box(x+8, 15, 56, 2, 0x172332ff)
        local width = math.floor(progress*56)
        if width > 0 then box(x+8, 15, width, 2, color*256+255) end
    end
    local label = if s.winner then names[s.winner].." WINS" else "HOLD TO RACE"
    box(28, 110, 104, 14, 0x030813e8)
    ax.text(2, label, 32, 113, 0xffffffff)
end

local function draw()
    local view = ax.view()
    if view.slot then
        local p = view.sample.path[view.slot]
        local x, z = side(p - 200), side(p)
        ax.camera("perspective", {x * 0.048, 2.3, z * 0.048}, {0, 1, 0}, 1.12, 0.1, 30)
    else
        ax.camera("orthographic", {0, 3, 5}, {0, 1, 0}, 5, 0.1, 30)
    end
    local i = 1
    while objects[i] do
        local r = ax.record(objects[i])
        if r.mesh then ax.mesh(r.mesh, r.world, {base = r.properties.base, emission = 0.28}) end
        i += 1
    end
    race(view)
end
return {sample = state, init = function() end, update = update, draw = draw}
