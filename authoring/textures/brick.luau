--@module texture 1
--@import white white
--@import blend blend
--@import solid solid
--@import paint paint
--@import relief relief

-- Running bond. Mortar is a fraction of the course height on both axes.
local function rgb(channels: {number}): (number, number, number, number)
    assert(channels[4] == nil, "expected three linear channels")
    return channels[1], channels[2], channels[3], 1
end

return function(job)
    local n, p = job.width, job.params
    local rows, columns, mortar = p.rows, p.columns, p.mortar
    assert(n == job.height, "expected a square texture")
    assert(rows >= 2 and rows % 2 == 0, "expected even rows")
    assert(columns >= 1 and columns % 1 == 0, "expected whole columns")
    assert(mortar > 0 and mortar < 1 and mortar*columns < rows, "mortar must leave a brick face")
    -- Measure distances in texels scaled by the repeat count. Convert to
    -- course heights only at the comparison, so exact ties stay mortar.
    local function inCourses(distance, count)
        return distance*rows/(n*count)
    end
    local function fits(count)
        return mortar < inCourses(n - 2*count, count)
    end
    assert(mortar >= rows/n and fits(rows) and fits(columns),
        "increase resolution to separate the joints and brick faces")

    local shade = blend.ramp(0, solid(rgb(p.fired)), 1, solid(rgb(p.clay)))
    local colors = {[-1] = paint.color(rgb(p.grout))}
    local rough, matte = paint.orm(0.82, 0.97, 0), paint.orm(1, 0.72, 0)

    local function cell(i, count, shift)
        local x = (i + 0.5)*count - shift
        local t = x % n
        local edge = if t < n-t then t else n-t
        if inCourses(2*edge, count) <= mortar then return -1 end
        return math.floor(x/n) % count
    end

    local function course(y)
        return cell(y, rows, 0)
    end

    local function column(x, row)
        if row < 0 then return -1 end
        return cell(x, columns, (row % 2)*n/2)
    end

    local function height(u, v)
        return if column(math.floor(u*n), course(math.floor(v*n))) < 0 then 0 else 1
    end

    local slope = relief(n, n, height, 0.07/rows, "wrap")
    local base = assert(job.layers.base, "declare the base layer")
    local orm, normal = job.layers.orm, job.layers.normal

    -- A normal sees the courses just above and below this scanline.
    local lastAbove, lastRow, lastBelow, previous
    local stride = n*4
    for y = 0, n - 1 do
        local above, row, below = course(y-1), course(y), course(y+1)
        local pos = y*stride
        if above == lastAbove and row == lastRow and below == lastBelow then
            buffer.copy(base, pos, base, previous, stride)
            if orm then buffer.copy(orm, pos, orm, previous, stride) end
            if normal then buffer.copy(normal, pos, normal, previous, stride) end
        else
            if row >= 0 and row ~= lastRow then
                for col = 0, columns - 1 do
                    colors[col] = paint.color(shade(white(col, row, job.seed)))
                end
            end
            lastAbove, lastRow, lastBelow, previous = above, row, below, pos
            for x = 0, n - 1 do
                local col = column(x, row)
                local i = pos + x*4
                buffer.writeu32(base, i, colors[col])
                if orm then buffer.writeu32(orm, i, if col < 0 then rough else matte) end
                if normal then buffer.writeu32(normal, i, paint.normal(slope(x, y))) end
            end
        end
    end
end
