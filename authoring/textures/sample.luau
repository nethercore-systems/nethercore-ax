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
        local x, y = u * columns, v * rows
        assert(math.isfinite(x) and math.isfinite(y), "invalid UV")
        return (math.floor(x) + math.floor(y)) % 2
    end
end
