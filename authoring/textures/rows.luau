--@module texture 1
-- Build the two scanlines once. This private layout never leaves the recipe.
return function(job)
    local width, height = job.width, job.height
    local stride = width * 4
    local rows = buffer.create(2 * stride)
    local p = job.params
    for x = 0, width - 1 do
        local col = math.floor((x + 0.5) / width * p.columns)
        for row = 0, 1 do
            local color = if (col + row) % 2 == 0 then p.light else p.dark
            local offset = row * stride + 4 * x
            for i = 1, 4 do
                buffer.writeu8(rows, offset + i - 1, color[i])
            end
        end
    end
    for y = 0, height - 1 do
        local row = math.floor((y + 0.5) / height * p.rows) % 2
        buffer.copy(job.layers.base, y * stride, rows, row * stride, stride)
    end
end
