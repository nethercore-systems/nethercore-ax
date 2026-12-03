-- Authoring only. Return an ordinary indexed mesh; no GPU or project access.
return function(radius, slices, stacks)
    assert(radius > 0 and radius < math.huge)
    assert(slices >= 3 and slices % 1 == 0 and stacks >= 2 and stacks % 1 == 0)
    local vertices, indices = {}, {}
    for row = 0, stacks do
        local v = row / stacks
        local y = math.cos(v * math.pi)
        local ring = if row == 0 or row == stacks then 0 else math.sin(v * math.pi)
        for col = 0, slices do
            local u = col / slices
            local angle = (col % slices) / slices * 2 * math.pi
            local x, z = ring * math.cos(angle), ring * math.sin(angle)
            table.insert(vertices, {radius*x, radius*y, radius*z, x, y, z, u, v})
            if col < slices and row < stacks then
                local a = row * (slices+1) + col -- zero-based indices
                local b = a + slices + 1
                if row ~= 0 then table.insert(indices, a); table.insert(indices, a+1); table.insert(indices, b) end
                if row ~= stacks-1 then table.insert(indices, a+1); table.insert(indices, b+1); table.insert(indices, b) end
            end
        end
    end
    return {vertices=vertices, indices=indices, bounds={-radius,-radius,-radius,radius,radius,radius}, materialSlot=0}
end
