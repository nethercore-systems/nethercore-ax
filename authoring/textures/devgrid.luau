--@module texture 1
--@import pattern pattern
--@import pack rgba8
--@import paint paint

-- Three bits per row. Count cells from zero at the left edge.
local digits = {
    [0] = {7,5,5,5,7}, {2,6,2,2,7}, {7,1,7,4,7}, {7,1,7,1,7}, {5,5,7,1,1},
    {7,4,7,1,7}, {7,4,7,5,7}, {7,1,2,2,2}, {7,5,7,5,7}, {7,5,7,1,7},
}

local function places(n: number): number
    return if n < 10 then 1 elseif n < 100 then 2 else 3
end

return function(job)
    local n, p = job.width, job.params
    local cells, major, unit = p.cells, p.major, p.unit
    assert(n == job.height and n >= 42, "use a square of at least 42 texels for the axes and ruler")
    assert(cells >= 2 and unit >= 1 and unit % 1 == 0 and unit < cells and cells % unit == 0,
        "the ruler step must divide the grid into at least two intervals")
    local last = cells - unit
    -- Two texels of line and two of space, or the width of a labelled
    -- tick if larger. Only enlarge the marks when every number fits.
    local labels = (4*places(last)+2)*(cells/unit)
    local needed = if labels > 4*cells then labels else 4*cells
    assert(n >= needed, "increase resolution or ruler step to separate the lines and numbers")
    local s = if n < 128 then 1 else math.floor(n / (if needed > 128 then needed else 128))
    -- Centre distances in cells are multiples of 1/(2*n). Put the open
    -- edge halfway between the last included centre and the first excluded one.
    local sample = pattern.grid(cells, (s*cells - 0.25)/n, major)
    local ink = {[0] = pack(p.slate), pack(p.line), pack(p.bright)}
    local right, down = pack(p.right), pack(p.down)
    local base = assert(job.layers.base, "declare the base layer")
    local orm, matte = job.layers.orm, paint.orm(1, 1, 0)

    -- The same three line weights repeat across both axes.
    local weights, rows = {}, {}
    for x = 0, n-1 do
        weights[x] = sample((x+0.5)/n, 0.5/cells)
        if orm then buffer.writeu32(orm, 4*x, matte) end
    end
    for y = 0, n-1 do
        local offset, row = 4*n*y, weights[y]
        if orm and y > 0 then buffer.copy(orm, offset, orm, 0, 4*n) end
        if rows[row] then
            buffer.copy(base, offset, base, rows[row], 4*n)
        else
            for x = 0, n-1 do
                local col = weights[x]
                buffer.writeu32(base, offset+4*x, ink[if col > row then col else row])
            end
            rows[row] = offset
        end
    end

    local function box(x, y, w, h, color)
        for j = y, y+h-1 do
            for i = x, x+w-1 do
                buffer.writeu32(base, 4*(j*n+i), color)
            end
        end
    end

    -- Open square at the origin, filled arrow right, notched arrow down.
    box(0, 0, 8*s, 8*s, ink[2])
    box(s, s, 6*s, 6*s, ink[0])
    box(3*s, 3*s, 2*s, 2*s, ink[2])
    box(8*s, 3*s, 18*s, 2*s, right)
    box(3*s, 8*s, 2*s, 19*s, down)
    for a = 0, 3 do
        box((26+a)*s, a*s, s, (8-2*a)*s, right)
        box(a*s, (24+a)*s, s, 3*s, down)
        box((7-a)*s, (24+a)*s, s, 3*s, down)
    end

    local ruler = n-11*s
    for cell = 0, last, unit do
        local x = math.floor(cell*n/cells + 0.5)
        -- Clear just this label so dense grids still show between ticks.
        box(x, ruler, (4*places(cell)+2)*s, 10*s, ink[0])
        local tall = cell % major == 0
        box(x, ruler, s, (if tall then 10 else 6)*s, ink[2])
        local d = cell
        local pos = x + (4*places(d)-2)*s
        repeat
            local glyph = digits[d % 10]
            for row = 1, 5 do
                local bits = glyph[row]
                for bit = 0, 2 do
                    if bits % 2 == 1 then
                        box(pos+(2-bit)*s, ruler+(row+2)*s, s, s, ink[2])
                    end
                    bits = math.floor(bits / 2)
                end
            end
            pos -= 4*s
            d = math.floor(d/10)
        until d == 0
    end
end
