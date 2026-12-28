--@module texture 1
--@import solid solid
--@import rgba rgba

-- Interpolate in linear light. A zero alpha channel never erases RGB.
local function finite(x: number): number
    assert(type(x) == "number" and math.isfinite(x), "non-finite ramp input")
    return x
end

local function interpolate(t, ar, ag, ab, aa, br, bg, bb, ba)
    return math.lerp(ar, br, t), math.lerp(ag, bg, t),
        math.lerp(ab, bb, t), math.lerp(aa, ba, t)
end

local function mix(a, b, t)
    finite(t)
    t = if t < 0 then 0 elseif t > 1 then 1 else t
    assert(type(a) == type(b), "cannot mix a scalar and a color")
    if type(a) == "function" then
        local ar, ag, ab, aa = rgba(a())
        return interpolate(t, ar, ag, ab, aa, rgba(b()))
    end
    local left, right = finite(a), finite(b)
    if t == 0 then return left end
    return finite(math.lerp(left, right, t))
end

local function step(edge, x)
    return if finite(x) >= finite(edge) then 1 else 0
end

local function smooth(lo, hi, x)
    assert(finite(lo) < finite(hi), "expected increasing edges")
    local span = finite(hi - lo)
    if finite(x) <= lo then return 0 end
    if x >= hi then return 1 end
    local t = (x - lo) / span
    return t*t * (3 - 2*t)
end

-- Each pair is a scalar position followed by a constant color from solid.
-- Capture the values once so sampling needs no scratch tables.
local function ramp(...)
    local count = select("#", ...) / 2
    assert(count >= 2 and count <= 8 and count % 1 == 0, "expected 2 to 8 position/color pairs")
    local positions, colors = {}, {}
    for i = 1, count do
        local x, color = select(2*i-1, ...)
        positions[i] = finite(x)
        if i > 1 then
            assert(finite(x - positions[i-1]) > 0, "expected increasing stops")
        end
        colors[i] = solid(color())
    end

    return function(x)
        finite(x)
        local i = 2
        while i < count and x > positions[i] do i += 1 end
        local lo, hi = positions[i-1], positions[i]
        local t = if x <= lo then 0 elseif x >= hi then 1 else (x-lo)/(hi-lo)
        local ar, ag, ab, aa = colors[i-1]()
        return interpolate(t, ar, ag, ab, aa, colors[i]())
    end
end

return {mix = mix, step = step, smooth = smooth, ramp = ramp}
