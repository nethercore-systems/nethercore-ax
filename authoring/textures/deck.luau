--@module texture 1
return function(job)
    -- Scuffed loading deck. Repeat the metal panels, vary wear across the sheet.
    local w, h, target, seed = job.width, job.height, job.layers.base, job.seed
    local s0, s1 = seed % 65536, math.floor(seed / 65536) % 65536
    local speckle = (s0 * 83492791 + s1 * 2971215073) % 65521
    local function grain(a, b)
        local n = (a * 73856093 + b * 19349663 + speckle) % 65521
        n = (n * 25173 + 13849) % 65536
        return n % 256
    end
    for y = 0, h - 1 do
        local py = y % 32
        for x = 0, w - 1 do
            local px = x % 32
            local wear = grain(x, y)
            local d = wear % 25 - 12
            local r, g, b = 34 + d, 104 + d, 108 + d
            if wear < 7 then r, g, b = 16, 52, 56 elseif wear > 248 then r, g, b = 86, 150, 152 end
            if px == 0 or py == 0 then r, g, b = 14 + d, 32 + d, 36 + d
            elseif px == 31 or py == 31 then r, g, b = 20 + d, 64 + d, 68 + d
            elseif px == 1 or py == 1 then r, g, b = 92 + d, 158 + d, 160 + d end
            local bolt = (px == 4 or px == 5 or px == 26 or px == 27)
                and (py == 4 or py == 5 or py == 26 or py == 27)
            if bolt then
                if (px == 4 or px == 26) and (py == 4 or py == 26) then r, g, b = 152 + d, 184 + d, 184 + d
                elseif (px == 5 or px == 27) and (py == 5 or py == 27) then r, g, b = 52 + d, 76 + d, 80 + d
                else r, g, b = 96 + d, 128 + d, 130 + d end
            end
            if px >= 7 and px <= 24 and py >= 13 and py <= 18 then
                if wear > 242 then r, g, b = 24 + d, 74 + d, 78 + d
                elseif (px + py) % 8 < 4 then r, g, b = 232 + d, 190 + d, 36 + d
                else r, g, b = 18 + d, 24 + d, 26 + d end
            end
            buffer.writeu32(target, (y * w + x) * 4, r + g * 256 + b * 65536 + 255 * 16777216)
        end
    end
end
