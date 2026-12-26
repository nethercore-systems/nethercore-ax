-- Offline setup only. Names and control sets never identify a save.
return function(s, room, slots, line, rows, event, x, y)
    local order = room.profiles
    local seat = s.seat
    local profile = order[seat]
    if s.confirm then
        local copy = s.confirm == 'copy'
        if s.confirm == 'defaults' then
            line(nil, 'Use default profiles for this build?', 12)
            line(nil, 'P1 gets profile 1, P2 gets profile 2, and so on.', 48)
            line(nil, 'Saved progress stays with each profile.', 76)
        else
            line(nil, (if copy then 'Copy to' else 'Clear')..' profile '..profile..' for P'..seat..'?', 12)
            line(nil, 'This build    '..room.progressBuild, 40)
            if copy then
                line(nil, 'From    '..room.sources[s.row], 68)
                line(nil, 'The other build keeps its copy. Check compatibility.', 96)
            end
            line(nil, 'This replaces current progress for this profile.', 124)
        end
        line('cancel', 'Cancel', 161)
        line('confirm', if copy then 'Copy progress' elseif s.confirm == 'reset' then 'Clear progress' else 'Use defaults', 187)
    elseif s.list then
        line(nil, 'Copy from another build    Profile '..profile, 4)
        if #room.sources == 0 then line(nil, 'No other saves found for this profile.', 45) end
        for i, label in room.sources do line(i, label, 8+i*23) end
        if room.moreSources then line('more', 'More builds...', 170) end
        line('back', 'Back', 196)
    elseif s.bind then
        line(nil, 'Choose a profile for P'..seat..'    P = current player', 4)
        for i=1,#order do
            local owner
            for j=1,#order do if order[j] == i then owner = j end end
            local action = if owner == seat then 'Current' elseif owner <= slots then 'Swap P'..owner else ''
            widgets.row(rows, i, 'Profile '..i..'    '..action, 12+(i-1)//8*228, 27+(i-1)%8*21, 224, 20, 468, 270)
        end
        line('back', 'Back', 199)
    elseif seat then
        line(nil, 'P'..seat..'    Profile '..profile..'    Build '..room.progressBuild, 6)
        line(nil, room.progress[seat], 34)
        line('bind', 'Change profile or swap players...', 66)
        line('list', 'Copy progress from another build...', 95)
        line('reset', 'Clear progress for this build...', 124)
        line('back', 'Back', 187)
    else
        line(nil, 'Local progress    '..(room.progressBuild or ''), 4)
        for i,status in room.progress do
            line(i, 'P'..i..'    Profile '..order[i]..'    '..status, 10+i*24)
        end
        if #room.progress > 0 then line('defaults', 'Restore default assignments...', 164) end
        line('done', 'Done', 192)
    end
    if event == 'paint' then
        local focus = widgets.resolve(rows, s)
        if focus then rows[focus][6] = 0x154283ff end
        return
    end
    local id = if event == 'Escape' then 'back' else widgets.update(rows, s, event, x, y)
    if not id then return end
    s.capture, s.focus = nil, nil
    if s.confirm then
        local action = s.confirm
        s.confirm = nil
        if id == 'confirm' then
            s.list, s.seat = nil, nil
            return {progress=action, seat=seat or 1, row=s.row}
        end
    elseif s.list then
        if id == 'back' then s.list = nil
        elseif id == 'more' then return {progress='more', seat=seat}
        else s.confirm, s.row = 'copy', id end
    elseif s.bind then
        s.bind = nil
        if id ~= 'back' and id ~= profile then
            s.seat = nil
            return {progress='bind', seat=seat, id=id}
        end
    elseif id == 'back' and seat then
        s.seat, s.focus = nil, seat
    elseif id == 'done' or id == 'back' then return 'done'
    elseif id == 'reset' or id == 'defaults' then s.confirm = id
    elseif id == 'bind' then s.bind, s.focus = true, profile
    elseif id == 'list' then
        s.list = true
        return {progress='list', seat=seat}
    else s.seat = id end
end
