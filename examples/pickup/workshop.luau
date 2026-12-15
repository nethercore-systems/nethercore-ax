-- Project rules, not editor defaults. Place west and east under arena.
local arena, west, east = ax.record('arena'), ax.record('west'), ax.record('east')
local function score(r)
    local kind = r.properties['pickup type']
    if kind and kind ~= 'healthpack' then return 0 end
    return r.properties.amount or 0
end
local done = false
return {
    init = function() assert(ax.record('training').properties.target == 5) end,
    update = function()
        if done or not arena or not west or not east then return end
        if west.mesh == 'pickup' and east.mesh == west.mesh and west.world[10] < east.world[10]
            and score(west) + score(east) >= (arena.properties.target or 1) then
            ax.finish_match({scores={score(west),score(east)}})
            done = true
        end
    end,
    draw = function() end,
}