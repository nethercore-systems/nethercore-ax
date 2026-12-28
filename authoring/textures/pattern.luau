--@module texture 1
-- Set up each sampler once. Coordinates run right and down from the upper left.
local function finite(x: number): number
    assert(type(x) == "number" and math.isfinite(x), "expected a finite number")
    return x
end

local function point(...: number): (number, number)
    assert(select("#", ...) == 2, "expected a pair of coordinates")
    local u, v = ...
    return finite(u), finite(v)
end

type Field = (u: number, v: number) -> number
type Transform = (u: number, v: number) -> (number, number)

local function transform(sx: number, sy: number, q: number, du: number, dv: number, ...): Transform
    assert(select("#", ...) == 0 and dv ~= nil, "expected two scales, quarter turns and two offsets")
    assert(sx > 0 and sx <= 256 and sy > 0 and sy <= 256, "expected scales in (0, 256]")
    assert(q >= 0 and q <= 3 and q % 1 == 0, "expected 0..3 clockwise quarter turns")
    assert(du >= -256 and du <= 256 and dv >= -256 and dv <= 256, "invalid UV offset")
    if sx == 1 and sy == 1 and q == 0 and du == 0 and dv == 0 then return point end
    return function(...: number)
        local u, v = point(...)
        local x, y = (u - 0.5)*sx, (v - 0.5)*sy
        if q == 1 then x, y = -y, x
        elseif q == 2 then x, y = -x, -y
        elseif q == 3 then x, y = y, -x end
        return finite(x + 0.5 + du), finite(y + 0.5 + dv)
    end
end

-- Keep the same signed remainder on both sides of a seam. Subtract whole
-- turns before scaling, while a large coordinate still has its fraction.
local function nearest(x: number): number
    local i = math.floor(x)
    return if x > i + 0.5 then i + 1 else i
end

local function turn(x: number): number
    return x - nearest(x)
end

-- Measure in cells. Test the distance to the line directly, even just below zero.
local function grid(n: number, w: number, k: number, ...): Field
    assert(select("#", ...) == 0 and k ~= nil, "expected cells, half-width and major interval")
    assert(n >= 1 and n <= 256 and n % 1 == 0, "expected 1..256 cells")
    assert(w >= 0 and w < 0.5, "expected a half-width in [0, 0.5)")
    assert(k >= 1 and k % 1 == 0 and n % k == 0, "major interval must divide cell count")
    local function line(u: number)
        finite(n*u)
        local x = n*turn(u)
        local j = nearest(x)
        local delta = x - j
        if delta <= -w or delta >= w then return 0 end
        return if j % k == 0 then 2 else 1
    end
    return function(...: number)
        local u, v = point(...)
        local a, b = line(u), line(v)
        return if a > b then a else b
    end
end

local function stripes(a: number, b: number, duty: number, phase: number, ...): Field
    assert(select("#", ...) == 0 and phase ~= nil, "expected two frequencies, duty and phase")
    assert(a >= -256 and a <= 256 and a % 1 == 0
        and b >= -256 and b <= 256 and b % 1 == 0 and (a ~= 0 or b ~= 0),
        "expected a nonzero pair of integer frequencies in -256..256")
    assert(duty >= 0 and duty <= 1 and phase >= 0 and phase <= 1, "invalid stripe duty or phase")
    phase %= 1
    return function(...: number)
        local u, v = point(...)
        finite(a*u + b*v)
        local t = turn(a*turn(u)) + turn(b*turn(v)) + phase
        return if duty == 1 or t - math.floor(t) < duty then 1 else 0
    end
end

local function linear(ax: number, ay: number, bx: number, by: number, ...): Field
    assert(select("#", ...) == 0 and by ~= nil, "expected two gradient endpoints")
    point(ax, ay)
    point(bx, by)
    local dx, dy = finite(bx - ax), finite(by - ay)
    -- Use a scaled direction so distinct, very close endpoints stay distinct.
    local x, y = if dx < 0 then -dx else dx, if dy < 0 then -dy else dy
    local scale = if x > y then x else y
    assert(scale > 0, "expected distinct endpoints")
    dx, dy = dx/scale, dy/scale
    local squared = dx*dx + dy*dy
    return function(...: number)
        local u, v = point(...)
        local t = finite(((u - ax)*dx + (v - ay)*dy) / squared / scale)
        return if t < 0 then 0 elseif t > 1 then 1 else t
    end
end

local function radial(cx: number, cy: number, r: number, ...): Field
    assert(select("#", ...) == 0 and r ~= nil, "expected a centre and a radius")
    point(cx, cy)
    assert(finite(r) > 0, "expected positive radius")
    return function(...: number)
        local u, v = point(...)
        local x, y = finite(u - cx), finite(v - cy)
        if x <= -r or x >= r or y <= -r or y >= r then return 1 end
        x, y = x/r, y/r
        local t = math.sqrt(x*x + y*y)
        return if t > 1 then 1 else t
    end
end

return { transform = transform, grid = grid, stripes = stripes, linear = linear, radial = radial }
