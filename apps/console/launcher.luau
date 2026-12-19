-- Bundled System application. Only the host resolves file and transport requests.
local state = {}
return function(event, x, y, names, selected, setup, slots, message, windows, invited, waiting, seat, input, late, report)
    local rows = {n=0}
    local function line(id, text, top)
        widgets.row(rows, id, text, 12, top, 456, 20, 468, 270)
    end
    if event == 'reset' then state = {} end
    local actions = setup and (if state.guide == 'peer' then setup.peer or setup.actions else setup.actions)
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
        for i = 1, #report do line(nil, report[i], i*21-18) end
        line('back', 'Return to cartridges', 218)
    elseif waiting then
        if invited then
            line(nil, 'Waiting for host. This window closes on timeout.', 80)
            line('close', 'Cancel and close this Console', 110)
        else
            line(nil, 'Select Join in the second Console.', 80)
            line('cancel', 'Cancel', 110)
        end
    elseif state.guide then
        local peer = state.guide == 'peer'
        if setup.peer then
            line(nil, if peer then 'Loopback - one seat per window' else 'Play - P1 keyboard, P2 mouse', 4)
            line('switch', if peer then 'Show Play controls' else 'Show loopback controls', 26)
        else
            line(nil, 'Play and loopback controls', 4)
            line(nil, 'Loopback: focus window, press F8 for your seat', 26)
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
        if slots == 2 then
            if setup.single then
                line(nil, 'Loopback    F8 Enable Space    Esc Disconnect', 94)
            else
                line('controls', 'Controls...   Loopback: F8 Enable  Esc Disconnect', 94)
            end
            line(if invited then 'join' else 'host', if invited then 'Join' else 'Host - open second Console', 116)
            if not invited then line('seat', 'Host seat: '..seat, 138) end
            line('input', if input then 'Clear: '..input else 'Choose seat recording...', 160)
            line('late', 'Delay tick: '..(late or 'Off')..'    Enter digits / Backspace', 182)
        elseif setup then
            bindings(94)
        end
        line('back', 'Back to cartridges', 204)
    else
        line(nil, if invited then 'Join - Local cartridges' else 'Local cartridges', 12)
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
        if state.guide then state = {focus='controls'} return nil end
        if selected or #report > 0 then return 'back' end
    end
    if not waiting and slots == 2 and state.focus == 'late' then
        if event == 'Backspace' then return 'erase' end
        if #event == 1 and event >= '0' and event <= '9' then return event end
    end
    local action = widgets.update(rows, state, event, x, y)
    if action then state.capture = nil end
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
