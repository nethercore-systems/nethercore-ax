--@module texture 1
-- A palette entry already encoded as four RGBA8 bytes.
return function(channels: {number}): number
    assert(channels[5] == nil, "expected four RGBA8 bytes")
    local word = 0
    for i = 4, 1, -1 do
        local c = channels[i]
        assert(c and c >= 0 and c <= 255 and c % 1 == 0, "expected four RGBA8 bytes")
        word = 256 * word + c
    end
    return word
end
