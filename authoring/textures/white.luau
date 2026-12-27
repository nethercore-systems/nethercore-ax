--@module texture 1
-- One repeatable sample per integer cell, independent of traversal order.
local scale = 4294967296
local function mix(value)
    local n = value % scale
    local low = n % 65536
    return (1664525 * n + 1013904223 + 25173 * low * low + math.floor(n / 65536)) % scale
end

return function(x, y, seed)
    assert(x >= -2147483648 and x < 2147483648 and x % 1 == 0, "expected a signed 32-bit x")
    assert(y >= -2147483648 and y < 2147483648 and y % 1 == 0, "expected a signed 32-bit y")
    assert(seed >= 0 and seed < scale and seed % 1 == 0, "expected an unsigned 32-bit seed")
    return mix(mix(x * 738563 + seed) + y * 193939) / scale
end
