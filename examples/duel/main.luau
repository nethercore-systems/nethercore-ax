local x = {}

return {
    init = function()
        x = {-2, 2}
    end,
    update = function()
        for slot = 1, 2 do
            x[slot] += ax.input(slot).axis
        end
        for slot = 1, 2 do
            if x[slot] == 0 then
                ax.finish_match({winners = {slot}})
                break
            end
        end
    end,
    draw = function() end,
}
