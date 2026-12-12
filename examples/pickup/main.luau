local match = ax.session()
local pickup, x, score

local function reset()
    local distance = match.params.spawn_distance
    x = {pickup - distance, pickup + distance}
end

return {
    init = function()
        assert(score == nil and match.player_count == 2)
        pickup = if ax.random_u16() < 32768 then 0 else 1
        score = {0, 0}
        reset()
    end,
    update = function()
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
    draw = function() end,
}
