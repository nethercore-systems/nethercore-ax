-- Names follow this computer's seats, in seat order. They are optional.
return function(s, room, line, rows, event, x, y)
    if s.edit then
        local value = s.text[#s.text]
        local current = room.names[s.edit]
        line(nil, 'Name for P'..s.seats[s.edit]..(if current ~= '' then '    Now: '..current else ''), 8)
        line(nil, value..'_', 40)
        line(nil, 'Type up to '..room.nameBytes..' characters. Other players see this.', 72)
        line(nil, 'Leave blank to play with just a player number.', 94)
        line('save', 'Apply', 152)
        line('back', 'Cancel', 178)
        if event == 'Backspace' then
            if #s.text > 1 then s.text[#s.text] = nil end
        elseif #event == 1 and #value < room.nameBytes then
            s.text[#s.text+1] = value..event
        end
    else
        line(nil, 'Your players    Choose a name for each seat', 4)
        for i=1,#s.seats do
            local name = room.names[i]
            local text = 'P'..s.seats[i]..'    '..(if name == '' then 'Add name...' else name)
            widgets.row(rows, i, text, 12+(i-1)//8*228, 26+(i-1)%8*22, 224, 20, 468, 270)
        end
        if #s.seats > 1 then
            widgets.row(rows, 'assign', 'Assign controls...', 12, 204, 224, 20, 468, 270)
        end
        widgets.row(rows, 'done', 'Done', 240, 204, 228, 20, 468, 270)
    end
    if event == 'paint' then
        local focus = widgets.resolve(rows, s)
        if focus then rows[focus][6] = 0x154283ff end
        return nil
    end
    local action = if event == 'Escape' then 'back' else widgets.update(rows, s, event, x, y)
    if not action then return nil end
    s.capture = nil
    if s.edit then
        local edit, value = s.edit, s.text[#s.text]
        s.edit, s.text, s.focus = nil, nil, edit
        if action ~= 'save' and #s.seats == 1 then return 'done' end
        return if action == 'save' then {player=edit, name=value} else nil
    end
    if action == 'done' or action == 'back' then return 'done' end
    if action == 'assign' then return 'assign' end
    s.edit, s.text, s.focus = action, {''}, 'save'
    return nil
end
