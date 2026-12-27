-- Per-game preferences. Display only the effective controls for a local player.
return function(s, guide, players, switch, line, rows, event, x, y)
    local function half(id, text, top, right)
        widgets.row(rows, id, text, if right then 240 else 12, top, if right then 228 else 224, 20, 468, rows.bottom or 270)
        rows[rows.n][6] = 0x182e45ff
    end
    local seat = guide.seat
    local player = 'P'..players[seat]
    local action = s.action and guide.actions[s.action]
    local first = s.first or 1
    if action and action.button and first > #action.choices then first = 1 end
    local page = (rows.visible or 6) - (if action and action.help then 2 else 0)
    local extra = 0
    if not (guide.conflict or s.reset or guide.listening) and (not action or action.button) then
        local count = if action then #action.choices else #guide.actions
        extra = widgets.expand(rows)
        if count <= page then first = 1 end
        if event ~= 'paint' then
            local start = widgets.scroll(s, event, first, count, page)
            if start then s.first = start return nil end
            s.first = first
        end
    end
    local function more(n, top)
        if n > page then
            local last = if first+page-1 < n then first+page-1 else n
            local range = if last == first then first else first..'-'..last
            half('more', (if last < n then 'Next' else 'First')..'    '..range..' of '..n, top, false)
        end
    end
    if guide.conflict then
        line(nil, 'Control in use', 12)
        line(nil, 'P'..players[guide.other]..'    '..guide.conflict, 50)
        line(nil, player..'    '..action.name, 76)
        line('swap', if guide.replace then 'Swap these bindings' else 'Move control to this action', 146)
        line('cancel', 'Cancel', 171)
    elseif s.reset then
        line(nil, 'Restore default controls for '..player..'?', 40)
        if guide.reclaims then
            line(nil, 'This reclaims buttons from another player.', 72)
        end
        line('reset', 'Restore this player', 118)
        line('cancel', 'Cancel', 142)
    elseif action then
        line(nil, player..'    '..action.name..'    '..guide.devices[seat], 4)
        if guide.listening then
            line(nil, 'Press a key, mouse button or controller button', 53)
            line(nil, 'Release held buttons first. Esc cancels.', 79)
            if s.focus ~= 'add' then line(nil, 'Backspace removes this binding.', 104) end
        else
            if action.help then
                for i=1,#action.help do line(nil, action.help[i], 29+(i-1)*22) end
            end
            if action.button then
                local top = if action.help then 73 else 29
                for i=first,first+page-1 do
                    if not action.choices[i] then break end
                    line(i, 'Change    '..action.choices[i], top+(i-first)*22)
                    rows[rows.n].group = 'list'
                end
                more(#action.choices, 161+extra)
                line('add', 'Add another control...', 183+extra)
            else
                line(nil, action.summary, 82)
                if rows.width then line(nil, 'This input has a fixed layout.', 104) end
            end
            if action.next then
                half('help', if action.next == 0 then 'First help page' else 'Read more...', 161+extra, true)
            end
            line('return', 'Back to actions', 205+extra)
        end
    else
        local title = (if s.guide == 'peer' then 'Online' else 'Local')..' controls'
        if rows.width then
            widgets.row(rows, nil, title, 12, 3, 260, 20, 468, 270)
            widgets.row(rows, nil, player..'   '..guide.devices[seat], 272, 3, 196, 20, 468, 270)
        else
            line(nil, title..'    '..player..'    '..guide.devices[seat], 3)
        end
        if #players > 1 then half('seat', 'Next player    P'..players[seat%#players+1], 25, false) end
        if switch then half('switch', if s.guide == 'peer' then 'Show local controls' else 'Show online controls', 25, true) end
        if not switch and #players == 1 then line(nil, 'Choose a button to change it.', 25) end
        if #guide.actions == 0 then line(nil, 'This game has no input actions.', 68) end
        for i=first,first+page-1 do
            local row = guide.actions[i]
            if not row then break end
            local name = row.name..'    '
            local value = row.summary
            if row.preview then value ..= '  '..row.preview end
            if rows.width then
                while #name < 13 and #name+#value < 55 do name ..= ' ' end
            end
            line(if rows.width or row.button or row.help then i else nil, name..value, 47+(i-first)*22)
            local r = rows[rows.n]
            r.group, r.split = 'list', #name
        end
        more(#guide.actions, 180+extra)
        if not s.playing and #players > 1 then half('assign', 'Assign controllers...', 180+extra, true) end
        if guide.changed or guide.reclaims then half('defaults', 'Reset '..player..' controls...', 203+extra, false) end
        half('return', 'Back', 203+extra, true)
    end
    -- The binding being edited may disappear or give way to a conflict.
    -- Both painting and navigation must resolve its new parent.
    local parent = if guide.conflict or s.reset then 'cancel'
        elseif s.focus and action and action.button then 'add' else nil
    if event == 'paint' then
        local focus = widgets.resolve(rows, s, nil, nil, parent)
        if rows.width then rows.focus = focus
        elseif focus then rows[focus][6] = 0x154283ff end
        return nil
    end
    if guide.listening then return if event == 'Escape' then {binding='cancel'} else nil end
    local id = if event == 'Escape' then 'return' else widgets.update(rows, s, event, x, y, parent)
    if not id then return nil end
    s.capture = nil
    if guide.conflict then
        s.focus = nil
        return {binding=if id == 'swap' then 'swap' else 'cancel'}
    elseif s.reset then
        s.reset, s.focus = nil, nil
        return {binding=if id == 'reset' then 'reset' else 'cancel'}
    elseif id == 'defaults' then
        s.reset, s.focus = true, 'cancel'
    elseif id == 'more' then
        local list = if action then action.choices else guide.actions
        s.first, s.focus = if first + page > #list then 1 else first + page, nil
    elseif action then
        if id == 'return' then
            local row = s.action
            local start = s.before
            local capacity = rows.visible or 6
            if row >= start+capacity then start = row-capacity+1 end
            s.first, s.focus, s.action, s.group = start, row, nil, 'list'
            if action.next then return {binding='help', row=row-1, offset=0} end
        elseif id == 'help' then
            return {binding='help', row=s.action-1, offset=action.next}
        else
            return {binding='listen', action=action.button, index=if id == 'add' then #action.choices else id-1}
        end
    elseif guide.actions[id] then
        s.action, s.before, s.first, s.focus, s.group = id, first, nil, nil, nil
    elseif id == 'seat' then
        s.first, s.focus = nil, 'seat'
        return {binding='show', seats=#players, seat=seat%#players+1}
    else
        return id
    end
    return nil
end
