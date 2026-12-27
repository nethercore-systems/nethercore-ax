--@module texture 1
--@import grid grid
--@import paint paint

-- A repeatable matte UV reference. The palette is already in RGBA8.
return function(job)
    local n, p = job.width, job.params
    assert(n == job.height, "expected a square texture")
    local cells = p.cells
    assert(cells >= 2 and cells <= 64 and cells % 2 == 0, "expected 2..64 even cells")
    grid(job.layers.base, n, n, cells, cells, p.dark, p.light)

    -- Setting the metallic factor to zero in the mesh also works without a map.
    local orm = job.layers.orm
    if orm then
        local matte = paint.orm(1, 1, 0)
        for x = 0, n - 1 do
            buffer.writeu32(orm, 4 * x, matte)
        end
        for y = 1, n - 1 do
            buffer.copy(orm, y * n * 4, orm, 0, n * 4)
        end
    end
end
