--@module texture 1
-- Linear, straight channels. Do not drop the paint when alpha is zero.
return function(rgba)
    assert(rgba[5] == nil, "expected four channels")
    for i = 1, 4 do
        local c = rgba[i]
        assert(c >= 0 and c <= 1, "expected a channel in [0, 1]")
    end
    return function()
        return rgba[1], rgba[2], rgba[3], rgba[4]
    end
end
