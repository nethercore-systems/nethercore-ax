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
end
return {sample = state, init = function() end, update = update, draw = draw}
