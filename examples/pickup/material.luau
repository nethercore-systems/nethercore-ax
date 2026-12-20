-- Replace pickup's draw callback. Image IDs refer to surface.images.layers
-- in mesh.json; tools/material_check.py writes the editable project.
    draw = function()
        ax.light("directional", {toward = {3, 0, 4}, intensity = 3.5})
        local view = ax.view()
        local spec = view.slot - 1
        local mapped = true
        ax.mesh(-0.9375, 0.75, 0, {})
        ax.mesh(-0.5625, 0.75, 0, {metallic=1})
        ax.mesh(-0.1875, 0.75, 0, {specular=spec})
        ax.mesh( 0.1875, 0.75, 0, {emission=2})
        ax.mesh( 0.5625, 0.75, 0, {opacity=0.5})
        ax.mesh( 0.9375, 0.75, 0, {vertex_color=true})
        if not mapped then return end

        ax.mesh(-0.9375, 0.375, 0, {base_map=1, orm=1, normal=2})
        ax.mesh(-0.5625, 0.375, 0, {base_map=3, vertex_color=false})
        ax.mesh(-0.1875, 0.375, 0, {base_map=3, vertex_color=true})
        ax.mesh( 0.1875, 0.375, 0, {base_map=3, vertex_color=true, opacity=0.5, base=13395507})
        ax.mesh( 0.5625, 0.375, 0, {normal=2})
        ax.mesh( 0.9375, 0.375, 0, {normal=4})

        ax.mesh(-0.9375, 0, 0, {orm=5, emission=2})
        ax.mesh(-0.5625, 0, 0, {orm=5, ao=0, emission=2})
        ax.mesh(-0.1875, 0, 0, {orm=6, roughness=0.75})
        ax.mesh( 0.1875, 0, 0, {orm=7, metallic=0})
        ax.mesh( 0.5625, 0, 0, {orm=7, metallic=1})
        ax.mesh( 0.9375, 0, 0, {emissive_map=8, emission=2})

        ax.mesh(-0.9375, -0.375, 0, {orm=9, emissive_map=8, metallic=0.6, emission=2, specular=spec})
        ax.mesh(-0.5625, -0.375, 0, {orm=9, emissive_map=8, base_map=3, metallic=0.6, emission=2, specular=spec})
        ax.mesh(-0.1875, -0.375, 0, {orm=9, emissive_map=8, base_map=3, metallic=0.6, emission=2, specular=spec,
            normal=4, vertex_color=true, opacity=0.75, base=13395507})
        ax.mesh( 0.1875, -0.375, 0, {opacity=0})
        ax.mesh( 0.5625, -0.375, 0, {orm=1, metallic=1})
        ax.mesh( 0.9375, -0.375, 0, 65535)

        -- Each seat selects one texel. Reusing the table cannot change an earlier draw.
        local cell = {0, view.slot-1, 1, 1}
        ax.mesh(-0.75, -0.75, 0, {base_map=3}, {source=cell})
        cell[2] = 1-cell[2]

        -- Three submissions of the same table. Change only the factor, then
        -- only the image. Contact restores the first two to their neighbor.
        local m = {base_map=3, emission=1}
        if view.sample.score[1] == 0 then m.emission = 3 end
        ax.mesh(-0.375, -0.75, 0, m)
        m.emission = 1
        if view.sample.score[1] == 0 then m.base_map = 1 end
        ax.mesh(0, -0.75, 0, m)
        m.base_map = 3
        ax.mesh(0.375, -0.75, 0, m)

        -- A spark between two wisps over green. Submit the far one last.
        ax.mesh(0.75, -0.75, 0, {base=0, emission={1,0.5,0.25}, opacity=0.5, blend="additive"})
        ax.mesh(0.75, -0.75, -0.5, 0x00ff00)
        ax.mesh(0.75, -0.75, 0.25, {base=0, emission={1,0,0}, opacity=0.5})
        ax.mesh(0.75, -0.75, -0.25, {base=0, emission={0,0,1}, opacity=0.5})
    end,
}
