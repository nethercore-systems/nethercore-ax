--@module texture 1
--@import noise noise
--@import white white
--@import blend blend
--@import solid solid
--@import paint paint

local function tint(rgb: {number})
    assert(rgb[4] == nil, "expected three linear channels")
    return solid(rgb[1], rgb[2], rgb[3], 1)
end

-- A square tile uses the same texel centres on both axes. Interpolate
-- across a lattice row once, then reuse it for the scanlines it touches.
local function fieldRows(n, count, sample, cubic)
    local cell, weight = {}, {}
    for i = 1, n do
        local x = (i-0.5)/n*count
        local j = math.floor(x)
        cell[i] = j
        weight[i] = if cubic then blend.smooth(0, 1, x-j) else x-j
    end

    local corners = {}
    local function fill(row, j)
        for i = 0, count - 1 do corners[i+1] = sample(i, j) end
        corners[count+1] = corners[1]
        for i = 1, n do
            local k = cell[i]+1
            row[i] = math.lerp(corners[k], corners[k+1], weight[i])
        end
    end

    -- count <= n, so consecutive scanlines cross at most one lattice row.
    local above, below, line, last = {}, {}, {}, -1
    fill(below, 0)
    return function(y)
        local j, t = cell[y+1], weight[y+1]
        if j ~= last then
            above, below = below, above
            fill(below, j+1)
            last = j
        end
        for i = 1, n do line[i] = math.lerp(above[i], below[i], t) end
        return line
    end
end

-- Sample the broad grain four times per finest cell.
local function grainRows(seed, scale, width)
    local field = noise.fbm(noise.value(seed, scale, scale), 3, 0.5)
    local count = if width < 16*scale then width else 16*scale
    return fieldRows(width, count, function(i, j)
        return field(i*scale/count, j*scale/count)
    end, false)
end

return function(job)
    local n, p = job.width, job.params
    local scale = p.scale
    assert(n == job.height, "expected a square texture")
    assert(n > 0 and n % 1 == 0, "invalid extent")
    local finest, pores = 4*scale, 8*scale
    assert(p.contrast == 0 or n >= 2*finest, "increase resolution to resolve the third octave")
    assert(p.pits == 0 or n >= 2*pores, "increase resolution to resolve the pits")

    local grain = p.contrast > 0 and grainRows(job.seed, scale, n)
    local salt = (job.seed + 1) % 4294967296
    local cavity = noise.value(salt, pores, pores)
    local cutoff = 1.2*math.sqrt(p.pits)
    local pits = cutoff > 0 and fieldRows(n, pores, cavity, true)
    local grainCurve = blend.smoothRange(0.18, 0.82)
    local poreCurve = cutoff > 0 and blend.smoothRange(0, cutoff)
    local color = blend.ramp(0, tint(p.shadow), 1, tint(p.cement))
    local base = assert(job.layers.base, "declare the base layer")
    local orm, normal = job.layers.orm, job.layers.normal
    local dry = orm and paint.orm(1, 0.86, 0)

    -- Finish each normal row as soon as the next heights arrive. Keep the
    -- first two rows for the vertical wrap, then rotate three working rows.
    local rows: {{number}} = {{}, {}, {}, {}, {}}
    local function heights(y)
        return rows[if y < 2 then y+1 else 3 + y%3]
    end
    local strength = -0.8/n
    local function normals(y)
        local above, line, below = heights((y-1)%n), heights(y), heights((y+1)%n)
        for i = 1, n do
            local left = if i == 1 then n else i-1
            local right = if i == n then 1 else i+1
            local dx = (line[right] - line[left]) * n * 0.5
            local dy = (below[i] - above[i]) * n * 0.5
            buffer.writeu32(normal, (y*n+i-1)*4, paint.normal(strength*dx, strength*dy, 1))
        end
    end

    for y = 0, n - 1 do
        local row = grain and grain(y)
        local holes = pits and pits(y)
        local line = heights(y)
        for x = 0, n - 1 do
            -- Fine aggregate breaks up the edges of the pores.
            local grit = white(x, y, job.seed)
            local tone = 0.5
            if row then
                local value = grainCurve(row[x+1])
                tone += p.contrast * (2*math.lerp(value, grit, 0.35) - 1)
            end
            local depth = 0
            if holes then
                local hole = math.lerp(holes[x+1], grit, 0.32)
                depth = 1 - poreCurve(hole)
            end

            local i = y*n + x
            buffer.writeu32(base, i*4, paint.color(color(tone * (1 - 0.9*depth))))
            if orm then
                local surface = if depth == 0 then dry else paint.orm(1 - 0.32*depth, 0.86 + 0.14*depth, 0)
                buffer.writeu32(orm, i*4, surface)
            end
            if normal then
                local h = (tone + 1 - depth)*0.5
                assert(h >= 0 and h <= 1, "expected height in [0, 1]")
                line[x+1] = h
            end
        end
        if normal and y >= 2 then normals(y-1) end
    end

    if normal then
        normals(n-1)
        if n > 1 then normals(0) end
    end
end
