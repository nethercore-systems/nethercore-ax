-- Only a local pause stops Game. Use the launcher editor
-- with the actual local seat order and no invitation or assignment actions.
local s
return function(event, p)
    if event == 'open' then
        s = {focus='controls'}
        return
    end
    local rows = {n=0}
    local function line(id, text, top, x, w, group)
        widgets.row(rows, id, text, x or 12, top, w or 456, 20, 468, 270, nil, group)
        if id then rows[rows.n][6] = 0x182e45ff end
    end
    local g = p.bindings
    local function key(n)
        return (if g['f'..n] then 'Ctrl+' else '')..'F'..n
    end
    if p.paused then
        line('resume', 'Paused    '..key(6)..' or Esc to resume', 238, 92, 296)
        if event == 'paint' then return nil, rows end
        if event == 'pause' or event == 'Escape' or widgets.update(rows, s, event, p.x, p.y) == 'resume' then
            return {binding='close'}
        end
        return
    end
    widgets.row(rows, nil, '', 0, 0, 480, 270, 480, 270)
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
    if s.sound then
        local sound = p.sound
        local function channel(id, title, y)
            local level, muted = sound[id], sound[id..'Muted']
            line(nil, title..'    '..level..'%'..(if muted then '    Muted' else ''), y)
            local function bar(w, color)
                widgets.row(rows, nil, '', 232, y+7, w, 6, 468, 270)
                rows[rows.n][6] = color
            end
            bar(220, 0x23384dff)
            if level > 0 then
                bar(level*220//100, if muted or sound.muted then 0x607387ff else 0x41cebcff)
            end
            line(id..'Down', 'Lower   -10%', y+21, 12, 144, id)
            line(id..'Up', 'Raise   +10%', y+21, 168, 144, id)
            line(id..'Mute', if muted then 'Unmute' else 'Mute', y+21, 324, 144, id)
        end
        line(nil, 'Sound    Match continues    Local input off', 4)
        channel('music', 'Music', 30)
        channel('sfx', 'SFX', 82)
        line('master', if sound.muted then 'All sound muted    F9 Unmute' else 'F9 Mute all sound', 134)
        if sound.device == 'unavailable' then
            line('reconnect', 'Sound unavailable    Reconnect audio device', 158)
        elseif sound.device == 'connecting' then
            line(nil, 'Sound connecting...', 158)
        end
        if p.message ~= '' then line(nil, p.message, 182) end
        line('back', 'Back    Return to main page', 208)
        line(nil, 'Left/Right Adjust   Up/Down Move   Enter   Esc Back', 234)
        if event == 'paint' then
            rows[widgets.resolve(rows, s, nil, nil, 'master')][6] = 0x154283ff
            return nil, rows
        end
        if event == 'Escape' then
            s = {focus='sound'}
            return
        end
        local id = widgets.update(rows, s, event, p.x, p.y, 'master')
        if id == 'back' then
            s = {focus='sound'}
            return
        end
        if id == 'master' or id == 'reconnect' then return {binding=id} end
        local group = s.group
        if not group then return end
        if event == 'Left' or id == group..'Down' then
            sound[group] = if sound[group] <= 10 then 0 else sound[group]-10
        elseif event == 'Right' or id == group..'Up' then
            sound[group] = if sound[group] >= 90 then 100 else sound[group]+10
        elseif id == group..'Mute' then
            sound[group..'Muted'] = not sound[group..'Muted']
        else
            return
        end
        return {binding='levels', levels=sound}
    end
    line(nil, 'Console    '..(if p.online then 'Online' else 'Local')..' match continues    Local input off', 4)
    line('controls', 'Controls    View or change player bindings', 29)
    local sound = p.sound
    if sound then line('sound', 'Sound    Music, SFX and master mute', 50) end
    local shift = if sound then 21 else 0
    line(nil, key(1)..' Help  '..key(3)..' Monitor  '..key(4)..' Copy if visible', 55 + shift)
    line(nil, if g.f1 or g.f3 or g.f4 then 'Ctrl shown when the game uses the key alone.' else 'In play    F8 reconnect devices', 76 + shift)
    line(nil, (if sound then 'F9 Sound    ' else '')..'F10 Canvas scale    F11 Fullscreen', 97 + shift)
    line(nil, if p.online then 'Esc Disconnect    '..key(3)..' Connection details' else 'F5 Restart game    Esc Return to launcher', 118 + shift)
    line(nil, 'Ctrl+F8 Free grabbed mouse    Click or F8 to resume', 139 + shift)
    local extra = if g.f1 or g.f3 or g.f4 then 'F8 Reconnect    ' else ''
    if g.transfer then extra ..= 'F2 Pass right mouse (now P'..g.mouse..')' end
    if extra ~= '' then line(nil, extra, 160 + shift) end
    local y = if sound and extra ~= '' then 206 else 195
    if p.online then
        line('resume', 'Resume play', y)
    else
        line('pause', key(6)..' Pause game', y, 12, 222)
        line('resume', 'Resume play', y, 246, 222)
    end
    line(nil, p.warning or 'Up / Down   Enter Select   Esc Resume', 231)
    if event == 'paint' then
        rows[widgets.resolve(rows, s)][6] = 0x154283ff
        return nil, rows
    end
    local id = if event == 'Escape' then 'resume' else widgets.update(rows, s, event, p.x, p.y)
    if id == 'controls' then
        s = {playing=true, guide=if p.online then 'peer' else 'local'}
        return {binding='show', seat=1}
    end
    if id == 'sound' then
        s = {sound=true, focus='musicDown', group='music'}
        return
    end
    if not p.online and (id == 'pause' or event == 'pause') then
        s = {focus='resume'}
        return {binding='pause'}
    end
    if id == 'resume' then return {binding='close'} end
end
