--@module texture 1
-- Pack straight, linear samples for buffer.writeu32. The low byte is red.
local function unit(x)
    assert(x >= 0 and x <= 1, "expected a channel in [0, 1]")
    return x
end

local function byte(x)
    return math.floor(unit(x) * 255 + 0.5)
end

local function srgb(x)
    if unit(x) <= 0.0031308 then return byte(12.92 * x) end
    return byte(1.055 * math.pow(x, 1 / 2.4) - 0.055)
end

local function pack(r, g, b, a)
    return r + 256*g + 65536*b + 16777216*a
end

local function color(...)
    assert(select("#", ...) == 4, "expected straight RGBA")
    local r, g, b, a = ...
    return pack(srgb(r), srgb(g), srgb(b), byte(a))
end

local function orm(...)
    assert(select("#", ...) == 3, "expected occlusion, roughness and metallic")
    local o, r, m = ...
    return pack(byte(o), byte(r), byte(m), 255)
end

local function direction(...)
    assert(select("#", ...) == 3, "expected a tangent normal")
    local x, y, z = ...
    assert(type(x) == "number" and type(y) == "number" and type(z) == "number", "expected three numbers")
    local squared = x*x + y*y + z*z
    if squared < 1e-300 then
        -- Recover direction when squaring underflows. The smallest binary64
        -- component then squares normally, and the largest here stays finite.
        x, y, z = x*1e200, y*1e200, z*1e200
        squared = x*x + y*y + z*z
    end
    local len = math.sqrt(squared)
    assert(len > 0 and math.isfinite(len), "expected a finite nonzero normal")
    return x / len, y / len, z / len
end

local function normal(...)
    local x, y, z = direction(...)
    return pack(byte(0.5 + 0.5*x), byte(0.5 + 0.5*y), byte(0.5 + 0.5*z), 255)
end

return {color = color, orm = orm, normal = normal, direction = direction}
