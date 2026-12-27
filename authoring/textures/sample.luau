--@module texture 1
-- Validate the grid once. Negative UVs repeat instead of truncating to zero.
return function(columns, rows, seamless)
    local function check(n)
        assert(n >= 1 and n <= 256 and n % 1 == 0, "expected cell count 1..256")
        assert(not seamless or n % 2 == 0, "seamless checks need even counts")
    end
    check(columns)
    check(rows)
    return function(u, v)
        local x, y = math.floor(u * columns), math.floor(v * rows)
        assert(math.isfinite(x + y), "invalid UV")
        -- Keep the low bit even if x + y would round to an even number.
        return if x % 2 == y % 2 then 0 else 1
    end
end
