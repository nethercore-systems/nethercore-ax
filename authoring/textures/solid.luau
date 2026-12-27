--@module texture 1
-- Linear, straight channels. Do not drop the paint when alpha is zero.
return function(...)
    assert(select("#", ...) == 4, "expected four channels")
    for i = 1, 4 do
        local c = select(i, ...)
        assert(c >= 0 and c <= 1, "expected a channel in [0, 1]")
    end
    local r, g, b, a = ...
    return function()
        return r, g, b, a
    end
end
