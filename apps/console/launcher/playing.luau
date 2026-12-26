-- System owns this state while Game keeps running. Use the launcher editor
-- with the actual local seat order and no invitation or assignment actions.
local s
return function(event, p)
    if event == 'open' then
        s = {focus='controls'}
        return
    end
    local rows = {n=0}
    widgets.row(rows, nil, '', 0, 0, 480, 270, 480, 270)
    local function line(id, text, top)
        widgets.row(rows, id, text, 12, top, 456, 20, 468, 270)
        if id then rows[rows.n][6] = 0x182e45ff end
    end
    if s.guide then
        local request = controls(s, p.bindings, p.players, false, line, rows, event, p.x, p.y)
        if event == 'paint' then
            if p.message ~= '' then
                line(nil, p.message, 225)
            elseif p.bindings.handoff then
                line(nil, 'Editing saved controls. F2 lent right mouse to P'..p.bindings.mouse, 225)
            end
            line(nil, if p.bindings.listening then 'Match continues    Esc Cancel' else 'Match continues    Up / Down   Enter Select   Esc Back', 246)
            return nil, rows
        end
        if request == 'return' then
            s = {focus='controls'}
            return
        end
        return request
    end
    local g = p.bindings
    local function key(n)
        return (if g['f'..n] then 'Ctrl+' else '')..'F'..n
    end
    line(nil, 'Console    '..(if p.online then 'Online' else 'Local')..' match continues    Local input off', 4)
    line('controls', 'Controls    View or change player bindings', 29)
    line(nil, key(1)..' Help  '..key(3)..' Monitor  '..key(4)..' Copy if visible', 55)
    line(nil, if g.f1 or g.f3 or g.f4 then 'Ctrl shown when the game uses the key alone.' else 'In play    F8 reconnect devices', 76)
    line(nil, (if p.sound then 'F9 Sound    ' else '')..'F10 Canvas scale    F11 Fullscreen', 97)
    line(nil, if p.online then 'Esc Disconnect    '..key(3)..' Monitor details show connection' else 'F5 Restart game    Esc Return to launcher', 118)
    line(nil, 'Ctrl+F8 Free grabbed mouse    Click or F8 to resume', 139)
    local extra = if g.f1 or g.f3 or g.f4 then 'F8 Reconnect    ' else ''
    if g.transfer then extra ..= 'F2 Pass right mouse (now P'..g.mouse..')' end
    if extra ~= '' then line(nil, extra, 160) end
    line('resume', 'Resume play', 195)
    line(nil, 'Up / Down   Enter Select   Esc Resume', 231)
    if event == 'paint' then
        rows[widgets.resolve(rows, s)][6] = 0x154283ff
        return nil, rows
    end
    local id = if event == 'Escape' then 'resume' else widgets.update(rows, s, event, p.x, p.y)
    if id == 'controls' then
        s = {playing=true, guide=if p.online then 'peer' else 'local'}
        return {binding='show', seat=1}
    end
    if id == 'resume' then return {binding='close'} end
end
