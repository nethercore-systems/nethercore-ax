--@module texture 1
-- Validate one straight linear sample without allocating per texel.
return function(...)
    assert(select("#", ...) == 4, "expected four channels")
    for i = 1, 4 do
        local c = select(i, ...)
        assert(c >= 0 and c <= 1, "expected a channel in [0, 1]")
    end
    return ...
end
