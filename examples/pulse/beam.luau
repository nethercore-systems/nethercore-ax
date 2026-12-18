--@module game 1
-- One bounce. AX reports the rail and surface normal, the game reflects the aim.
return function(rails, x, y, dx, dy, targetX, targetY)
    local target = {"ball", 1, 1, {targetX, targetY}, 4}
    local path, remaining, exclude = {{x,y}}, 200, {}
    for leg = 1, 2 do
        local walls, why = ax.query({"ray",2,{x,y},{dx,dy},remaining,rails,1,exclude,1,"normal"})
        assert(walls, why)
        local wall = walls[1]
        local length = if wall then wall[1] else remaining
        local hits, reason = ax.query({"sweep",2,{x,y},1,{dx*length,dy*length},{target},1,{},1})
        assert(hits, reason)
        local distance = if hits[1] then length * hits[1][1] else length
        x += dx * distance
        y += dy * distance
        path[leg+1] = {x,y}
        if hits[1] or leg == 2 or not wall or not wall[3] then
            return hits[1] ~= nil, path, exclude[1] or 0
        end
        local n = wall[3]
        local dot = dx*n[1] + dy*n[2]
        dx, dy = dx - 2*dot*n[1], dy - 2*dot*n[2]
        remaining -= distance
        exclude[1] = wall[2] -- The next ray starts on this rail.
    end
end
