-- Like Game bit32, Luau 748 converts a word through a signed 64-bit cast.
-- Keep ordinary truncation and wrapping, without a host callback per texel.
local buffer = ...
local function writer(op)
    return function(target, offset, value, ...)
        if offset >= 0 and offset < 0x80000000 and offset == math.floor(offset)
            and value >= -0x8000000000000000 and value < 0x8000000000000000 then
            return op(target, offset, value, ...)
        end
        error("expected a valid buffer offset and a number in the signed 64-bit range", 2)
    end
end

local function call(generate, job)
    assert(select("#", generate(job)) == 0, "texture function must not return values")
end

return call, writer(buffer.writeu8), writer(buffer.writeu32), writer(buffer.fill)
