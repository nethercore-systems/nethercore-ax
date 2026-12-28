--@module texture 1
--@import noise noise
--@import white white
--@import blend blend
--@import solid solid
--@import paint paint
--@import relief relief

local function tint(rgb: {number})
    assert(rgb[4] == nil, "expected three linear channels")
    return solid(rgb[1], rgb[2], rgb[3], 1)
end

-- Sample the broad grain four times per finest cell and interpolate between
-- adjacent rows. The pores and grit still use every texel.
local function grainRows(seed, scale, width)
    local field = noise.fbm(noise.value(seed, scale, scale), 3, 0.5)
    local count = if width < 16*scale then width else 16*scale
    local above, below = {}, {}
    local function fill(row, j)
        for i = 0, count - 1 do
            row[i+1] = field(i*scale/count, j*scale/count)
        end
        row[count+1] = row[1]
    end

    fill(below, 0)
    local last = -1
    return function(v)
        local y = v*count
        local j = math.floor(y)
        if j ~= last then
            above, below = below, above
            fill(below, j+1)
            last = j
        end
        return function(u)
            local x = u*count
            local i = math.floor(x)
            local a = math.lerp(above[i+1], above[i+2], x-i)
            local b = math.lerp(below[i+1], below[i+2], x-i)
            return math.lerp(a, b, y-j)
        end
    end
end

return function(job)
    local n, p = job.width, job.params
    local scale = p.scale
    assert(n == job.height, "expected a square texture")
    local finest, pores = 4*scale, 8*scale
    assert(p.contrast == 0 or n >= 2*finest, "increase resolution to resolve the third octave")
    assert(p.pits == 0 or n >= 2*pores, "increase resolution to resolve the pits")

    local grain = p.contrast > 0 and grainRows(job.seed, scale, n)
    local salt = (job.seed + 1) % 4294967296
    local cavity = noise.value(salt, pores, pores)
    local cutoff = 1.2*math.sqrt(p.pits)
    local color = blend.ramp(0, tint(p.shadow), 1, tint(p.cement))
    local base = assert(job.layers.base, "declare the base layer")
    local orm, normal = job.layers.orm, job.layers.normal
    -- Finish each normal row as soon as the next heights arrive. Keep the
    -- first two rows for the vertical wrap, then rotate three working rows.
    local rows: {{number}} = {{}, {}, {}, {}, {}}
    local function heights(y)
        return rows[if y < 2 then y+1 else 3 + y%3]
    end
    local function height(u, v)
        return heights(math.floor(v*n))[math.floor(u*n)+1]
    end
    local slope = relief(n, n, height, 0.8/n, "wrap")
    local function normals(y)
        for x = 0, n - 1 do
            buffer.writeu32(normal, (y*n+x)*4, paint.normal(slope(x, y)))
        end
    end

    for y = 0, n - 1 do
        local v = (y + 0.5)/n
        local row = grain and grain(v)
        local line = heights(y)
        for x = 0, n - 1 do
            local u = (x + 0.5)/n
            -- Fine aggregate breaks up the edges of the pores.
            local grit = white(x, y, job.seed)
            local tone = 0.5
            if row then
                local value = blend.smooth(0.18, 0.82, row(u))
                tone += p.contrast * (2*math.lerp(value, grit, 0.35) - 1)
            end
            local depth = 0
            if cutoff > 0 then
                local hole = math.lerp(cavity(u*pores, v*pores), grit, 0.32)
                depth = 1 - blend.smooth(0, cutoff, hole)
            end

            local i = y*n + x
            buffer.writeu32(base, i*4, paint.color(color(tone * (1 - 0.9*depth))))
            if orm then
                buffer.writeu32(orm, i*4, paint.orm(1 - 0.32*depth, 0.86 + 0.14*depth, 0))
            end
            if normal then line[x+1] = (tone + 1 - depth)*0.5 end
        end
        if normal and y >= 2 then normals(y-1) end
    end

    if normal then
        normals(n-1)
        if n > 1 then normals(0) end
    end
end
