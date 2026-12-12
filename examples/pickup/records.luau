-- Each runner advances one metre per tick toward their own pickup.
local lane = ax.record("lane")
local west = ax.record(lane.properties.start)
local east = ax.record("east")
local x, score = {0, 7}, {0, 0}

local function collect(slot, marker, step)
    if score[slot] == 0 then
        x[slot] += step
        if x[slot] == marker.world[10] and marker.properties["pickup type"] == "healthpack" then
            score[slot] = marker.properties.amount
        end
    end
end

return {
    init = function()
        assert(lane.kind == "region" and lane.id == "lane" and lane.mesh == nil)
        assert(west == ax.record("west") and west.kind == "marker" and east.kind == "marker")
        assert(west.id == "west" and east.id == "east" and ax.record("missing") == nil)
        assert(west.mesh == "pickup" and east.mesh == west.mesh)
    end,
    update = function()
        collect(1, west, 1)
        collect(2, east, -1)
        if score[1] > 0 and score[2] > 0 then ax.finish_match({scores = score}) end
    end,
    draw = function() end,
}
