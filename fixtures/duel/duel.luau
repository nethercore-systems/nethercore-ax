local duel = {}

local function reset_positions()
    duel.x = {-2, 2}
end

return {
    init = function()
        assert(fixture_session.player_count == 2)
        reset_positions()
        duel.score = {0, 0}
        fixture_duel = duel -- The headless fixture reads the game's own state.
    end,
    update = function()
        if duel.x[1] == 0 or duel.x[2] == 0 then
            reset_positions()
            return
        end
        for slot = 1, 2 do
            duel.x[slot] += fixture_input[slot]
        end
        -- Both moves land before the pickup is awarded; the lower slot wins a tie.
        for slot = 1, 2 do
            if duel.x[slot] == 0 then
                duel.score[slot] += 1
                break
            end
        end
    end,
    draw = function() end,
}
