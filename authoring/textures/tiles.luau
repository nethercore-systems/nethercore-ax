--@module texture 1
--@import checker sample
--@import pack rgba8

return function(job)
    local light = pack(job.params.light)
    local dark = pack(job.params.dark)
    local target = job.layers.base
    local width = job.width
    local height = job.height
    local parity = checker(job.params.columns, job.params.rows, false, width, height)
    for y = 0, height - 1 do
        local v = y + 0.5
        for x = 0, width - 1 do
            local u = x + 0.5
            local color = if parity(u, v) == 0 then light else dark
            buffer.writeu32(target, (y * width + x) * 4, color)
        end
    end
end
