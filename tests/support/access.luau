local pick, session, finish = select, ax.session, ax.finish_match
local function count(...) return pick('#', ...) end
local ticks = 0
return {
    init = function()
        assert(random_u16 == ax.random_u16 and session() == ax.session())
        assert(session().player_count == 2 and ax.view() == nil)
        assert(select(2, 10, 20) == 20 and count(1, nil, 3) == 3)
    end,
    update = function()
        ticks += 1
        local input = ax.input(1)
        assert(input.buttons.held[1] == input.held)
        local n = random_u16()
        assert(n >= 0 and n <= 65535)
        if ticks == 2 then finish({scores = {session().seed, count(true, nil, false)}}) end
    end,
    draw = function()
        assert(ax.view() ~= nil)
        ax.rect(1, 2, 3, 4, 5)
    end,
}
