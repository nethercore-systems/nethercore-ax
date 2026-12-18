--@module game 1
-- A pulse travels across the court on the firing tick.
return function(x, y, dx, dy, targetX, targetY)
    local target = {"ball", 1, 1, {targetX, targetY}, 4}
    local hits, reason = ax.query({"sweep", 2, {x, y}, 1, {200*dx, 200*dy}, {target}, 1, {}, 1})
    assert(hits, reason)
    return hits[1] ~= nil
end
