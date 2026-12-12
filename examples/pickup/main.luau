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
    draw = function()
        local view = ax.view()
        local s = view.sample
        -- Draw the nearer token first. Contact removes it until reset.
        if s.x[1] ~= s.pickup and s.x[2] ~= s.pickup then
            local tint = if view.slot == 2 then 65280 else 65535
            ax.mesh(-0.25, 0, 1, tint)
        end
        ax.mesh(0.25, 0, 0, 16711680)
        ax.rect(80 + 12 * s.pickup, 40, 4, 4, 16777215)
        ax.rect(80 + 12 * s.x[1], 32, 6, 6, 65535)
        ax.rect(80 + 12 * s.x[2], 48, 6, 6, 16776960)
        -- Emphasize this seat's score. A spectator sees two thin bars.
        for slot = 1, 2 do
            local height = if slot == view.slot then 4 else 2
            local color = if slot == 1 then 65535 else 16776960
            ax.rect(8, slot * 8, 1 + 8 * s.score[slot], height, color)
        end
    end,
}
