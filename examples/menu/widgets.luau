--@module game 1
-- Immediate rows. Keep only stable identities between input deliveries.
local function row(rows, id, label, x, y, w, h, right, bottom, selected, group)
    if x + w > right then w = right - x end
    if y + h > bottom then h = bottom - y end
    if w <= 0 or h <= 0 then return end
    rows.n += 1
    rows[rows.n] = {x, y, w, h, label, 0x0b1524ff, id=id, selected=selected, group=group}
end

local function update(rows, state, event, x, y)
    local index, hit, captured, first, fallback, neighbor
    for i = 1, rows.n do
        local r = rows[i]
        if not r.id then continue end
        first = first or i
        if r.group == state.group then neighbor = i end
        if r.id == state.focus then index = i end
        if r.id == state.fallback then fallback = i end
        if r.id == state.capture then captured = true end
        if x >= r[1] and x < r[1]+r[3] and y >= r[2] and y < r[2]+r[4] then hit = i end
    end
    if not captured or event == 'blur' then state.capture = nil end
    -- Clipping removes a list suffix. Prefer a visible parent, then the last surviving sibling.
    index = index or fallback or (if state.focus then neighbor else first)
    if event == 'down' then
        state.capture = hit and rows[hit].id
        index = hit or index
    elseif not index then
        if event ~= 'Tab' and event ~= 'Back' then return end
        index = first
    elseif event == 'Down' or event == 'Tab' then
        repeat index = if index == rows.n then 1 else index+1 until rows[index].id
    elseif event == 'Up' or event == 'Back' then
        repeat index = if index == 1 then rows.n else index-1 until rows[index].id
    end
    if not index then return end
    state.focus, state.group = rows[index].id, rows[index].group
    if event == 'up' then
        local target = state.capture
        state.capture = nil
        if hit and rows[hit].id == target then return target end
    elseif event == 'Enter' then return state.focus end
end

return {row=row, update=update}