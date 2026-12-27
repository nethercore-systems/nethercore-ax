--@module texture 1
-- Sample heights at texel centres. The mesh tangent frame handles handedness.
return function(width, height, field, strength, edge)
    assert(width > 0 and width % 1 == 0 and height > 0 and height % 1 == 0, "invalid extent")
    assert(strength >= 0 and strength <= 8, "expected strength in [0, 8]")
    assert(edge == "wrap" or edge == "clamp", "expected wrap or clamp")

    local function uv(i, n)
        if edge == "wrap" then
            i = i % n
        elseif i < 0 then
            i = 0
        elseif i >= n then
            i = n - 1
        end
        return (i + 0.5) / n
    end

    local function heightAt(...)
        assert(select("#", ...) == 1, "expected one height")
        local h = ...
        assert(h >= 0 and h <= 1, "expected height in [0, 1]")
        return h
    end

    local function at(x, y)
        return heightAt(field(uv(x, width), uv(y, height)))
    end

    return function(x, y)
        assert(x >= 0 and x < width and x % 1 == 0 and y >= 0 and y < height and y % 1 == 0,
            "texel outside the height field")
        local dx = (at(x+1, y) - at(x-1, y)) * width * 0.5
        local dy = (at(x, y+1) - at(x, y-1)) * height * 0.5
        return -strength * dx, -strength * dy, 1
    end
end
