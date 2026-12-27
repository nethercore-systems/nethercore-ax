--@module texture 1
--@import rgba rgba
-- Linear, straight channels. Do not drop the paint when alpha is zero.
return function(...)
    local r, g, b, a = rgba(...)
    return function()
        return r, g, b, a
    end
end
