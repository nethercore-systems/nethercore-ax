local duel = {}
local match = fixture_session

local function reset_positions()
    local distance = match.params.spawn_distance
    duel.x = {duel.pickup - distance, duel.pickup + distance}
end

return {
    init = function()
        assert(match.player_count == 2 and match.mode == 'pickup-duel')
        duel.pickup = if random_u16() < 32768 then 0 else 1
        reset_positions()
        local saves = match.starting_saves
        duel.score = {
            if saves and saves[1] == 'loadout' then 2 else 0,
            if saves and saves[2] == 'loadout' then 2 else 0,
        }
        fixture.duel = duel -- The headless fixture reads the game's own state.
    end,
    update = function()
        if duel.x[1] == duel.pickup or duel.x[2] == duel.pickup then
            reset_positions()
            return
        end
        for slot = 1, 2 do
            duel.x[slot] += fixture.input[slot]
        end
        -- Both moves land before the pickup is awarded; the lower slot wins a tie.
        for slot = 1, 2 do
            if duel.x[slot] == duel.pickup then
                duel.score[slot] += 1
                break
            end
        end
    end,
    draw = function()
        local sample = fixture.view
        fixture.marker = sample.x[sample.slot]
    end,
}
