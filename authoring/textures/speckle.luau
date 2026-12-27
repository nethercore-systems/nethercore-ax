--@module texture 1
--@import white white

-- Exposed metal chips in painted enamel. Store occlusion, roughness
-- and metallic in the red, green and blue bytes of the second layer.
local function opaque(r, g, b)
    return r + g * 256 + b * 65536 + 255 * 16777216
end

local enamel, metal = opaque(23, 113, 126), opaque(196, 194, 189)
local paintOrm, chipOrm = opaque(255, 168, 0), opaque(255, 80, 255)

return function(job)
    local width, height = job.width, job.height
    local cell, coverage = job.params.cell, job.params.coverage
    local base, orm = job.layers.base, job.layers.orm
    for y = 0, height - 1 do
        local row = math.floor((y + 0.5) / cell)
        for x = 0, width - 1 do
            local col = math.floor((x + 0.5) / cell)
            local worn = white(col, row, job.seed) < coverage
            local offset = (y * width + x) * 4
            buffer.writeu32(base, offset, if worn then metal else enamel)
            buffer.writeu32(orm, offset, if worn then chipOrm else paintOrm)
        end
    end
end
