--@module texture 1
--@import grid grid

return function(job)
    local p = job.params
    grid(job.layers.base, job.width, job.height, p.columns, p.rows, p.light, p.dark)
end
