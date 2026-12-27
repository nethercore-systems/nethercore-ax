--@module texture 1
-- Validate the grid once. Negative UVs repeat instead of truncating to zero.
return function(columns, rows, seamless, width, height)
    local function check(n)
        assert(n >= 1 and n <= 256 and n % 1 == 0, "expected cell count 1..256")
        assert(not seamless or n % 2 == 0, "seamless checks need even counts")
    end
    check(columns)
    check(rows)
    -- UVs by default. With extents, pass centres in texels. Multiply first
    -- so an exact edge like 22.5 * 22 / 33 cannot slip into cell 14.
    if width == nil and height == nil then
        width, height = 1, 1
    end
    assert(width > 0 and height > 0 and math.isfinite(width + height), "invalid grid extent")
    return function(u, v)
        local x, y = math.floor(u * columns / width), math.floor(v * rows / height)
        assert(math.isfinite(x + y), "invalid UV")
        -- Keep the low bit even if x + y would round to an even number.
        return if x % 2 == y % 2 then 0 else 1
    end
end
