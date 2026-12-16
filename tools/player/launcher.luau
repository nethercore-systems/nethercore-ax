-- Bundled System application. Only the host resolves file and catalog requests.
local state = {}
return function(event, x, y, names, selected, setup, message, windows)
    local rows = {n=0}
    local function line(id, text, top)
        widgets.row(rows, id, text, 12, top, 456, 20, 468, 270)
    end
    if event == 'reset' then state = {} end
    if not windows then
        line(nil, 'Offline play requires Windows.', 16)
    elseif selected then
        line(nil, selected, 12)
        line(nil, '2 local players: Space / right mouse', 36)
        line(nil, 'F8 Enable input    F5 Reset    Esc Return to launcher', 58)
        if not setup then line(nil, 'Select the session JSON supplied with this game.', 92) end
        if setup then
            line('play', 'Play: '..setup, 92)
        end
        line('session', 'Choose session file...', 116)
        line('back', 'Back to cartridges', 140)
    else
        line(nil, 'Local cartridges', 12)
        line('open', 'Open cartridge...', 40)
        for i = 1, #names do line(i, names[i], 44 + i*24) end
    end
    if message ~= '' then line(nil, message, 216) end
    if windows then line(nil, if selected then 'Up / Down   Enter Select   Esc Back' else 'Up / Down   Enter Select', 244) end
    if event == 'paint' then
        local focus = widgets.resolve(rows, state)
        if focus then rows[focus][6] = 0x154283ff end
        return nil, rows
    end
    if event == 'Escape' and selected then return 'back' end
    local action = widgets.update(rows, state, event, x, y)
    if action then state.capture = nil end
    return action
end
