-- Replace the pickup's draw callback. Both seats see the same geometry;
-- only the dielectric specular intensity differs between the two views.
    draw = function()
        ax.light("directional", {toward = {3, 0, 4}, intensity = 3.5})
        local view = ax.view()
        local m = {base = 13395507, specular = view.slot - 1}
        for row = 0, 1 do
            local y = 0.5 - row
            m.metallic = row
            m.roughness = 0
            if row == 1 or view.sample.score[1] == 0 then
                ax.mesh(-0.875, y, 0, m)
            end
            m.roughness = 0.5
            ax.mesh(-0.3125, y, 0, m)
            m.roughness = 1
            ax.mesh(0.3125, y, 0, m)
        end
        ax.mesh(0.875, 0.5, 0, {base = 3368652, roughness = 0.25, metallic = 0.5, specular = 0.5})
        ax.mesh(0.875, -0.5, 0, 65535)
    end,
}
