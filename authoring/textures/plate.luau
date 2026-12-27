--@module texture 1
--@import paint paint
--@import blend blend
--@import solid solid
--@import relief relief

-- A ribbed signal plate. The green indicator glows through a red finish.
local stripes = blend.ramp(0, solid(0.02, 0, 0, 1), 1, solid(1, 0, 0, 1))

local function ridge(u)
    local a = (u * 4) % 1
    return blend.smooth(0.25, 0.4, a) - blend.smooth(0.6, 0.75, a)
end

return function(job)
    local w, h = job.width, job.height
    local slope = relief(w, h, ridge, job.params.strength, "wrap")
    local layers = job.layers
    local surface = paint.orm(1, 0.5, 0.25)
    local lamp = paint.color(0, 1, 0, 1)
    local off = paint.color(0, 0, 0, 1)
    -- The surface varies only across the plate. Shade each column once.
    local stride = 4 * w
    local signs = buffer.create(2 * stride)
    for x = 0, w - 1 do
        local i = 4 * x
        local u = (x + 0.5) / w
        buffer.writeu32(layers.base, i, paint.color(stripes(ridge(u))))
        buffer.writeu32(layers.orm, i, surface)
        buffer.writeu32(layers.normal, i, paint.normal(slope(x, 0)))
        buffer.writeu32(signs, i, off)
        buffer.writeu32(signs, i + stride, if u >= 0.375 and u < 0.625 then lamp else off)
    end
    for y = 0, h - 1 do
        local v = (y + 0.5) / h
        local pos = y * stride
        if y > 0 then
            buffer.copy(layers.base, pos, layers.base, 0, stride)
            buffer.copy(layers.orm, pos, layers.orm, 0, stride)
            buffer.copy(layers.normal, pos, layers.normal, 0, stride)
        end
        local row = if v >= 0.375 and v < 0.625 then stride else 0
        buffer.copy(layers.emissive, pos, signs, row, stride)
    end
end
