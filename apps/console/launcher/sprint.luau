-- One-shot button sprint. No reset or exit callback.
assert(io == nil and os == nil and document == nil)
assert(ax.launch == nil and ax.open == nil and ax.system == nil)
-- World projection is a draw function. The project file service stays private.
assert(type(ax.project) == "function" and project == nil)
local race = {}
local players = ax.session().player_count
return {
    sample = race,
    init = function()
        race.steps = {}
        for i = 1, players do race.steps[i] = 0 end
    end,
    update = function()
        if race.winner then return end
        for i = 1, players do
            if ax.pressed(i, 1) then
                race.steps[i] += 1
                if race.steps[i] == 3 then
                    race.winner = i
                    ax.finish_match({scores = race.steps})
                    return
                end
            end
        end
    end,
    draw = function()
        local s = ax.view("shared").sample
        ax.canvas(160, 128)
        ax.sprite(1, 1, 1, 1, 1, 0, 0, 160, 128, 0x270f35ff)
        ax.text(1, '3', 130, 20, 0xffffffff)
        ax.sprite(1, 1, 1, 1, 1, 134, 34, 2, 70, 0xffffffff)
        for i = 1, players do
            local y = 16 + 32*i
            ax.text(1, if i == 1 then '1' else '2', 8, y, 0xffffffff)
            ax.sprite(1, 1, 1, 1, 1, 24, y, 4 + 36*s.steps[i], 12, if i == 1 then 0xff5090ff else 0x40ffc0ff)
            if s.winner == i then ax.sprite(1, 1, 1, 1, 1, 24, y+15, 112, 3, 0xffffffff) end
        end
    end,
}
