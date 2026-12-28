--@module texture 1
--@import white white
--@import blend blend

-- Coordinates count cells. Wrap the integer samples, never the offsets
-- from the point to those samples.
type Field = (number, number) -> number

local function finite(x: number): number
    assert(type(x) == "number" and math.isfinite(x), "expected a finite number")
    return x
end

local function point(...: number): (number, number)
    assert(select("#", ...) == 2, "expected two coordinates")
    local x, y = ...
    return finite(x), finite(y)
end

local function checkSeed(seed: number)
    assert(seed >= 0 and seed < 4294967296 and seed % 1 == 0, "expected an unsigned 32-bit seed")
end

local function lattice(seed: number, ...: number): Field
    checkSeed(seed)
    if select("#", ...) == 0 then
        return function(i, j) return white(i, j, seed) end
    end
    local px, py = point(...)
    assert(px >= 1 and px <= 256 and px % 1 == 0 and py >= 1 and py <= 256 and py % 1 == 0,
        "expected two periods in 1..256")
    -- Adjacent samples and octaves share the same lattice corners.
    local values: {number} = {}
    return function(i, j)
        local x, y = i % px, j % py
        local index = 1 + y*px + x
        local w = values[index]
        if w == nil then
            w = white(x, y, seed)
            values[index] = w
        end
        return w
    end
end

local function origin(x: number, y: number, lo: number, hi: number): (number,number)
    local i, j = math.floor(x), math.floor(y)
    assert(i+lo >= -2147483648 and i+hi < 2147483648 and j+lo >= -2147483648 and j+hi < 2147483648,
        "lattice neighbourhood outside signed 32-bit range")
    return i, j
end

local function fade(t: number, gradient: boolean): number
    if not gradient then return blend.smooth(0, 1, t) end
    return t*t*t * (t*(6*t - 15) + 10)
end

local function dot(w: number, x: number, y: number): number
    local axis = math.floor(4*w)
    return if axis == 0 then x elseif axis == 1 then y elseif axis == 2 then -x else -y
end

local function field(rand: Field, gradient: boolean): Field
    return function(...: number)
        local x, y = point(...)
        local i, j = origin(x, y, 0, 1)
        local u, v = x-i, y-j
        local a, b, c, d = rand(i,j), rand(i+1,j), rand(i,j+1), rand(i+1,j+1)
        if gradient then
            a, b = dot(a,u,v), dot(b,u-1,v)
            c, d = dot(c,u,v-1), dot(d,u-1,v-1)
        end
        local tx = fade(u, gradient)
        return math.lerp(math.lerp(a, b, tx), math.lerp(c, d, tx), fade(v, gradient))
    end
end

local function value(seed: number, ...: number): Field
    return field(lattice(seed, ...), false)
end

local function gradient(seed: number, ...: number): Field
    return field(lattice(seed, ...), true)
end

local function cell(seed: number, jitter: number, ...: number)
    assert(jitter >= 0 and jitter <= 1, "expected jitter in [0, 1]")
    checkSeed(seed)
    local sx = lattice((seed + 0x9e3779b9) % 4294967296, ...)
    local sy = lattice((seed + 0x85ebca6b) % 4294967296, ...)
    return function(...: number)
        local x, y = point(...)
        local i, j = origin(x, y, -2, 2)
        local u, v = x-i-0.5, y-j-0.5
        -- The home cell is at most sqrt(2) away. All cells beyond this
        -- neighbourhood are at least two away. First wins ties in x,y order.
        local best, cx, cy = 3, i, j
        for a = i-2, i+2 do
            for b = j-2, j+2 do
                local dx = u - (a-i) - jitter*(sx(a,b)-0.5)
                local dy = v - (b-j) - jitter*(sy(a,b)-0.5)
                local d = dx*dx + dy*dy
                if d < best then best, cx, cy = d, a, b end
            end
        end
        return math.sqrt(best), cx, cy
    end
end

local function scalar(...: number): number
    assert(select("#", ...) == 1, "expected one scalar sample")
    return finite(...)
end

local function fbm(sample: Field, count: number, gain: number, ...): Field
    assert(select("#", ...) == 0 and type(sample) == "function", "expected a field, count and gain")
    assert(count >= 1 and count <= 6 and count % 1 == 0, "expected 1..6 octaves")
    assert(gain >= 0 and gain <= 1, "expected gain in [0, 1]")
    local weights, total, weight, scale = {}, 1, 1, 1
    for i = 2, count do
        scale *= 2
        weight *= gain
        total += weight
        weights[i] = weight/total
    end
    return function(...: number)
        local x, y = point(...)
        finite(x*scale)
        finite(y*scale)
        local mean = scalar(sample(x,y))
        for i = 2, count do
            x, y = x*2, y*2
            mean = finite(math.lerp(mean, scalar(sample(x,y)), weights[i]))
        end
        return mean
    end
end

local function warp(x: number, y: number, dx: number, dy: number, a: number, ...): (number, number)
    assert(select("#", ...) == 0 and a >= 0 and a <= 1, "expected a point, displacement and amplitude in [0, 1]")
    assert(dx >= -1 and dx <= 1 and dy >= -1 and dy <= 1, "expected displacement in [-1, 1]")
    return finite(x) + dx*a, finite(y) + dy*a
end

return { value = value, gradient = gradient, cell = cell, fbm = fbm, warp = warp }
