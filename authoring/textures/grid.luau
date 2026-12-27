--@module texture 1
--@import pack rgba8

-- Build the two scanlines once. This private layout never leaves the recipe.
return function(target, width, height, columns, rows, even, odd)
    local function axis(count, extent)
        assert(count >= 1 and count <= 256 and count % 1 == 0, "expected cell count 1..256")
        return function(i) return math.floor((i + 0.5) * count / extent) % 2 end
    end
    local column, line = axis(columns, width), axis(rows, height)
    local a, b = pack(even), pack(odd)
    local stride = width * 4
    local stripes = buffer.create(2 * stride)
    for x = 0, width - 1 do
        local first = column(x) == 0
        buffer.writeu32(stripes, 4 * x, if first then a else b)
        buffer.writeu32(stripes, stride + 4 * x, if first then b else a)
    end
    for y = 0, height - 1 do
        local row = line(y)
        buffer.copy(target, y * stride, stripes, row * stride, stride)
    end
end
