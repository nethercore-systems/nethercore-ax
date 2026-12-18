-- Bundled System application. Only the host resolves file and transport requests.
local state = {}
return function(event, x, y, names, selected, setup, slots, message, windows, invited, waiting, seat, input, late, report)
    local rows = {n=0}
    local function line(id, text, top)
        widgets.row(rows, id, text, 12, top, 456, 20, 468, 270)
    end
    if event == 'reset' then state = {} end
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
    elseif selected then
        line(nil, selected, 4)
        if setup then
            local controls = if slots == 1 then 'Space' else 'Space / right mouse'
            line(nil, 'Local: '..controls..'    F8 Enable    F5 Reset', 26)
            line('play', 'Play: '..setup, 48)
        else
            line(nil, 'Select the session JSON supplied with this game.', 48)
        end
        line('session', 'Choose session file...', 70)
        if slots == 2 then
            line(nil, 'Loopback    F8 Enable Space    Esc Disconnect', 94)
            line(if invited then 'join' else 'host', if invited then 'Join' else 'Host - open second Console', 116)
            if not invited then line('seat', 'Host seat: '..seat, 138) end
            line('input', if input then 'Clear: '..input else 'Choose seat recording...', 160)
            line('late', 'Delay tick: '..(late or 'Off')..'    Enter digits / Backspace', 182)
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
        if selected or #report > 0 then return 'back' end
    end
    if not waiting and slots == 2 and state.focus == 'late' then
        if event == 'Backspace' then return 'erase' end
        if #event == 1 and event >= '0' and event <= '9' then return event end
    end
    local action = widgets.update(rows, state, event, x, y)
    if action then state.capture = nil end
    if action == 'late' then return nil end
    return action
end
