-- Bundled System application. Only the host resolves file and transport requests.
local state = {}
return function(event, x, y, names, selected, setup, slots, message, windows, owner, waiting, owners, input, late, report)
    local rows = {n=0}
    local function line(id, text, top)
        widgets.row(rows, id, text, 12, top, 456, 20, 468, 270)
    end
    if event == 'reset' then state = {} end
    local invited = owner ~= 0
    local consoles, localCount, localSeats = 0, 0, ''
    for i = 1, slots do
        if owners[i] >= consoles then consoles = owners[i] + 1 end
        if owners[i] == owner then
            localSeats ..= (if localCount == 0 then '' else ',')..i
            localCount += 1
        end
    end
    local different = setup and setup.peer and localCount == 1
    local actions = setup and (if state.guide == 'peer' and different then setup.peer else setup.actions)
    local count = if state.guide then 6 else 4
    local function bindings(top)
        local first = state.first or 1
        for i = first, first + count - 1 do
            if not actions[i] then break end
            line(nil, actions[i], top + (i-first)*22)
        end
        if #actions > count then
            line('more', 'More controls    '..first..' of '..#actions, 182)
        end
    end
    if not windows then
        line(nil, 'Offline play requires Windows.', 16)
    elseif #report > 0 then
        local first = if #report > 10 then state.page or 1 else 1
        for i = first, first + (if #report > 10 then 8 else 9) do
            if not report[i] then break end
            line(nil, report[i], (i-first)*21+3)
        end
        if #report > 10 then line('page', if first==1 then 'More results' else 'First page', 194) end
        line('back', 'Return to cartridges', 218)
    elseif waiting then
        if invited then
            line(nil, if consoles > 2 then 'Waiting for everyone to join. Seats '..localSeats else 'Waiting for host. This window closes on timeout.', 80)
            line('close', 'Cancel and close this Console', 110)
        else
            line(nil, if consoles > 2 then 'Select Join in each of the other '..(consoles-1)..' Consoles.' else 'Select Join in the second Console.', 80)
            line('cancel', 'Cancel', 110)
        end
    elseif state.party then
        if invited then
            line(nil, 'This is Console '..(owner+1)..' of '..consoles..'. Match the host layout.', 4)
        else
            line('count', 'Consoles: '..state.count..'    Select to change and reset seats', 4)
        end
        local used = {}
        for i = 1, slots do
            local id = state.party[i]
            used[id] = true
            local side = 'Console '..(id+1)..(if id == owner then ' (here)' else '')
            widgets.row(rows, i, 'Seat '..i..'   '..side, 12+(i-1)//8*228, 26+(i-1)%8*22, 224, 20, 468, 270)
        end
        local valid = true
        for i = 0, state.count-1 do if not used[i] then valid = false end end
        if valid then
            line('apply', 'Apply seats    Esc cancels', 204)
        else
            line(nil, 'Each Console needs at least one seat.', 204)
        end
    elseif state.guide then
        local peer = state.guide == 'peer'
        if different then
            line(nil, if peer then 'Loopback - one local seat' else 'Play - P1 keyboard, P2 mouse', 4)
            line('switch', if peer then 'Show Play controls' else 'Show loopback controls', 26)
        else
            line(nil, 'Play and loopback controls', 4)
            line(nil, if slots > 2 then 'F8 join    Seats '..localSeats else 'Loopback: focus window, press F8 for your seat', 26)
        end
        bindings(50)
        line('return', 'Back to session', 204)
    elseif selected then
        line(nil, selected, 4)
        if setup then
            local devices = if setup.desktop == 2 then 'P1 keys  P2 mouse' else 'P1 keys/mouse'
            if setup.desktop == 0 then devices = '' end
            if setup.single then devices = if slots == 1 then 'P1 Space' else 'P1 Space  P2 right mouse' end
            if slots > setup.desktop then
                local first = setup.desktop + 1
                devices ..= (if devices == '' then 'P' else '  P')..first..(if slots > first then '-'..slots else '')..' pad'
            end
            line(nil, 'Play: '..devices..'  F8 Join  F5 Reset', 26)
            line('play', 'Play: '..setup.name, 48)
        else
            line(nil, 'Select the session JSON supplied with this game.', 48)
        end
        line('session', 'Choose session file...', 70)
        if invited and setup and setup.inviteSlots > 0 and setup.inviteSlots ~= slots then
            line(nil, 'To join, choose the '..setup.inviteSlots..'-player session.', 116)
        elseif slots >= 2 then
            if setup.single then
                line(nil, if localCount > 1 then 'F8 join    Space, right mouse, pads    Esc Disconnect' else 'Loopback    F8 Enable Space    Esc Disconnect', 94)
            else
                line('controls', 'Controls...   Loopback: F8 Enable  Esc Disconnect', 94)
            end
            local host = if consoles > 2 then 'Host - open '..(consoles-1)..' more Consoles' else 'Host - open second Console'
            line(if invited then 'join' else 'host', if invited then 'Join as Console '..(owner+1)..' of '..consoles else host, 116)
            if slots > 2 then
                line('party', 'Seats here: '..localSeats, 138)
            elseif not invited then
                line('seat', 'Host seat: '..localSeats, 138)
            end
            line('input', if input then 'Clear: '..input else 'Choose seat recording...', 160)
            line('late', 'Delay tick: '..(late or 'Off')..'    Enter digits / Backspace', 182)
        elseif setup then
            bindings(94)
        end
        line('back', 'Back to cartridges', 204)
    else
        line(nil, if invited then 'Join as Console '..(owner+1)..' - Local cartridges' else 'Local cartridges', 12)
        line('open', 'Open cartridge...', 40)
        for i = 1, #names do line(i, names[i], 44 + i*24) end
    end
    if message ~= '' then line(nil, message, 225) end
    if windows then line(nil, if waiting then 'Enter / Esc Cancel' else 'Up / Down   Enter Select   Esc Back', 246) end
    if event == 'paint' then
        local focus = widgets.resolve(rows, state)
        if focus then rows[focus][6] = 0x154283ff end
        return nil, rows
    end
    if event == 'Escape' then
        if waiting then return if invited then 'close' else 'cancel' end
        if state.party then state = {focus='party'} return nil end
        if state.guide then state = {focus='controls'} return nil end
        if selected or #report > 0 then return 'back' end
    end
    if not waiting and slots >= 2 and state.focus == 'late' then
        if event == 'Backspace' then return 'erase' end
        if #event == 1 and event >= '0' and event <= '9' then return event end
    end
    local action = widgets.update(rows, state, event, x, y)
    if action then state.capture = nil end
    if action == 'page' then
        local next = (state.page or 1) + 9
        state.page = if next > #report then 1 else next
        return nil
    end
    if action == 'party' then state = {party=owners, count=consoles} return nil end
    if state.party and action then
        if action == 'apply' then
            local seats = state.party
            state = {focus='party'}
            return seats
        elseif action == 'count' then
            state.count = if state.count == slots then 2 else state.count+1
            for i = 1, slots do state.party[i] = (i-1)*state.count // slots end
        else
            state.party[action] = (state.party[action]+1) % state.count
        end
        return nil
    end
    if action == 'controls' or action == 'switch' then
        state = {guide=if state.guide == 'peer' then 'local' else 'peer'}
        return nil
    end
    if action == 'return' then state = {focus='controls'} return nil end
    if action == 'more' then
        local next = (state.first or 1) + count
        state.first = if next > #actions then 1 else next
        return nil
    end
    if action == 'late' then return nil end
    return action
end
