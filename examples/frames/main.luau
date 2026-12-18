local match = ax.session()
local duel = {}

local function reset()
    local distance = match.params.spawn_distance
    duel.x = {duel.pickup - distance, duel.pickup + distance}
end

return {
    sample = duel,
    init = function()
        assert(duel.score == nil and match.player_count == 2)
        duel.pickup = if ax.random_u16() < 32768 then 0 else 1
        duel.score = {0, 0}
        reset()
    end,
    update = function()
        local pickup, x, score = duel.pickup, duel.x, duel.score
        if x[1] == pickup or x[2] == pickup then
            reset()
            return
        end
        if ax.input(1).buttons.held[1] == 1 then x[1] += 1 end
        if ax.input(2).buttons.held[1] == 1 then x[2] -= 1 end
        -- Resolve both moves before breaking ties in slot order.
        for slot = 1, 2 do
            if x[slot] == pickup then
                score[slot] += 1
                ax.finish_match({scores = score})
                break
            end
        end
    end,
-- Alternate draw for main.luau with the direct-light sphere mesh.
    draw = function()
        ax.light("directional", {toward = {3, 0, 4}, intensity = 3.5})
        local view = ax.view()
        local s = view.sample
        ax.mesh(-0.5, 0, 0, {base = 13395507, roughness = 0.5, metallic = 0, specular = 1})
        local y = if s.x[2] == s.pickup then -0.5 elseif s.x[2] == s.pickup + 1 then 0.5 else 0
        local tint = if s.score[2] > 0 then 255 elseif s.score[1] > 0 then 16711680
            elseif view.slot == 2 then 65280 else 65535
        ax.mesh(0.5, y, 0, tint)
    end,
}
