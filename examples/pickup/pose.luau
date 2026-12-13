-- Replace the pickup's draw callback. The two slots inspect different times
-- of the same clip at the same simulation tick. No host playback clock.
    draw = function()
        local view = ax.view()
        local scored = view.sample.score[1] > 0
        if view.slot == 1 and not scored then
            ax.mesh(0, 0, 0, 65535)
        else
            local seconds = if not scored then 0.25 elseif view.slot == 1 then 0.75 else 2.25
            ax.mesh(0, 0, 0, 65535, "lift", seconds)
        end
    end,
}
