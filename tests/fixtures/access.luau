--!strict
local pick, session, finish = select, ax.session, ax.finish_match
local function count(...) return pick('#', ...) end
local ticks = 0
return {
    init = function()
        assert(random_u16 == ax.random_u16 and session() == ax.session())
        local players: number = session().player_count
        assert(players == 2 and ax.view() == nil)
        assert(ax.record("absent") == nil)
        assert(select(2, 10, 20) == 20 and count(1, nil, 3) == 3)
    end,
    update = function()
        ticks += 1
        local input = ax.input(1)
        local held: number = input.buttons.held[1]
        assert(held == input.held and ax.held(1, 1) == bit32.btest(held, 1))
        assert(type(input.vectors[1][1]) == "number" and type(input.deltas[2][2]) == "number")
        -- A sweep can hit at the start without a normal or contact points.
        local hull = {"hull", 7, 1, {0,0,0}, {{1,1,1},{1,-1,-1},{-1,1,-1},{-1,-1,1}}}
        local check: AXSweeps = {
            dimension=3, targets={hull},
            sweeps={{origin={0,0,0}, body={"box",{0.1,0.1,0.1},{0,0,0,1}},
                motion={1,0,0}, mask=1, exclude={}, limit=1}},
        }
        local hits, why = ax.query_group(check)
        assert(hits, why)
        local hit = hits[1]
        assert(hit and hit.id == 7 and hit.fraction == 0)
        assert(not hit.normal and not hit.source_point and not hit.target_point)
        local n = random_u16()
        assert(n >= 0 and n <= 65535)
        if ticks == 2 then finish({scores = {session().seed, count(true, nil, false)}}) end
    end,
    draw = function()
        local current = ax.view()
        assert(current and current.width > 0)
        local view = ax.view("split")
        assert(view.height == current.height and view.aspect > 0)
        ax.rect(1, 2, 3, 4, 5)
    end,
}
