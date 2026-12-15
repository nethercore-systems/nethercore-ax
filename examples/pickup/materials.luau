local west, east = ax.record('west'), ax.record('east')
local function base(r)
    return ax.record(r.properties.material).properties.base
end
local function draw(r)
    -- Fit the lane into each seat's orthographic view.
    if r.mesh then ax.mesh(r.world[10]/4, r.world[11]-1, r.world[12], {base=base(r)}) end
end
local done = false
return {
    init = function() end,
    update = function()
        if not done then
            ax.finish_match({scores={base(west),base(east)}})
            done = true
        end
    end,
    draw = function() draw(west) draw(east) end,
}