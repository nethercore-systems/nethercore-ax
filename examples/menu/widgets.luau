--@module game 1
-- Immediate rows. Keep only stable identities between input deliveries.
local function row(rows, id, label, x, y, w, h, right, bottom, selected, group)
    if x + w > right then w = right - x end
    if y + h > bottom then h = bottom - y end
    if w <= 0 or h <= 0 then return end
    if rows.width then
        w = (x+w)*rows.width//480 - x*rows.width//480
        x = x*rows.width//480
        y += rows.offset
    end
    rows.n += 1
    rows[rows.n] = {x, y, w, h, label, 0x0b1524ff, id=id, selected=selected, group=group}
end

-- Paint and input resolve the same layout. Only update changes interaction state.
local function resolve(rows, state, x, y, ancestor)
    local index, hit, captured, first, fallback, neighbor
    for i = 1, rows.n do
        local r = rows[i]
        if not r.id then continue end
        first = first or i
        if r.group == state.group then neighbor = i end
        if r.id == state.focus then index = i end
        if r.id == ancestor then fallback = i end
        if r.id == state.capture then captured = true end
        if x and x >= r[1] and x < r[1]+r[3] and y >= r[2] and y < r[2]+r[4] then hit = i end
    end
    -- Clipping removes a list suffix. Prefer a visible parent, then the last surviving sibling.
    return index or fallback or (if state.focus then neighbor else first), hit, captured, first
end

local function update(rows, state, event, x, y, ancestor)
    local index, hit, captured, first = resolve(rows, state, x, y, ancestor)
    local activate = event == 'Enter'
    if not captured or event == 'blur' then state.capture = nil end
    if event == 'down' then
        state.capture = hit and rows[hit].id
        index = hit or index
    elseif event == 'up' then
        activate = hit and rows[hit].id == state.capture
        state.capture = nil
        if activate then index = hit end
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
    if activate then return state.focus end
end

-- Expand the list area, leaving fixed-height screens centered.
local function expand(rows)
    local extra = ((rows.visible or 6)-6)*22
    rows.bottom = 270+extra
    rows.offset = (rows.offset or 0)-extra//2
    return extra
end

-- A list uses one-based item IDs, independent of the visible window.
-- Scrolling changes the viewport and focus, never the selected value.
local function scroll(state, event, first, count, page)
    local focus = if state.group == "list" then state.focus else nil
    local last = first+page-1
    local next = first
    if event == 'WheelDown' or event == 'WheelUp' then
        state.capture = nil
        if event == 'WheelDown' and last < count then next += 1 end
        if event == 'WheelUp' and first > 1 then next -= 1 end
    elseif event == 'Down' and focus == last and last < count then
        next += 1
        focus += 1
    elseif event == 'Up' and focus == first and first > 1 then
        next -= 1
        focus -= 1
    elseif event == 'blur' then
        state.capture = nil
        if count <= page then next = 1
        elseif focus and focus <= count then
            if focus < first then next = focus end
            if focus > last then next = focus-page+1 end
        end
    end
    if next ~= first then
        state.capture = nil
        if focus then
            state.focus = if focus < next then next elseif focus >= next+page then next+page-1 else focus
        end
        return next
    end
end

-- Nine-slice a tiny color grid. The four corners stay fixed and only
-- the edge strips and center stretch. Zero leaves a cell transparent.
local function frame(r, skin, draw)
    local x, y, w, h = r[1], r[2], r[3], r[4]
    if w < 3 or h < 3 then draw(x, y, w, h, skin[5]) return end
    for j = 0,2 do
        local top = if j == 0 then y elseif j == 1 then y+1 else y+h-1
        for i = 0,2 do
            local color = skin[j*3+i+1]
            if color == 0 then continue end
            local left = if i == 0 then x elseif i == 1 then x+1 else x+w-1
            draw(left, top, if i == 1 then w-2 else 1, if j == 1 then h-2 else 1, color)
        end
    end
end

return {row=row, resolve=resolve, update=update, scroll=scroll, frame=frame, expand=expand}