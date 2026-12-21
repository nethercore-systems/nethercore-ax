-- Bundled System application. Only the host resolves file and transport requests.
local state = {}
return function(event, x, y, names, selected, setup, slots, message, windows, owner, waiting, owners, input, late, report, room)
    local rows = {n=0}
    local function line(id, text, top)
        widgets.row(rows, id, text, 12, top, 456, 20, 468, 270)
    end
    if event == 'reset' or state.room ~= room.mode then state = {room=room.mode} end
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
    elseif room.mode == 'host' then
        if room.internet then
            line(nil, 'Internet playtest    Only invite people you trust.', 4)
            line(nil, 'You host. Allow TCP '..room.port..'. Guests just connect.', 26)
            line(if room.switch then 'lan_network' else nil, (if room.switch then 'Change: ' else 'Local: ')..room.ip, 48)
            if room.forward then
                line('lan_external', if room.endpoint then 'Change public address: '..room.endpoint else 'Paste public IPv4 after forwarding TCP '..room.port, 70)
            else
                line(nil, 'Your guests need '..(if room.v6 then 'IPv6' else 'IPv4')..'. They can keep your game.', 70)
            end
            line(nil, if room.forward then 'Guests can keep your game. Invites last 15 min.' else 'The invite includes your IP and lasts 15 min.', 92)
        else
            line(nil, 'Private LAN playtest    Live controls only', 4)
            line(nil, 'Use matching Consoles on a trusted network.', 26)
            if room.switch then
                line('lan_network', 'Network: '..room.ip..'    Select to change', 48)
            else
                line(nil, 'This computer only    No private LAN found', 48)
            end
            line(nil, 'Testers can keep and redistribute your game.', 70)
            line(nil, if room.reuse then 'Reuse your invite until it expires.' else 'New invite, valid for 15 minutes.', 92)
        end
        if room.internet and not room.endpoint then
            line(nil, 'Use your router address. Include :port if needed.', 116)
        elseif selected then
            line('lan_offer', 'Offer to '..(consoles-1)..'    '..selected, 116)
        else
            line(nil, 'Open another cartridge to offer a new build.', 116)
        end
        if room.last and (not room.internet or room.endpoint) then line('lan_again', 'Offer last working build    '..room.last, 138) end
        if room.last or room.reuse then line('lan_end', 'End room and clear last build', 160) end
        line('lan_scope', if room.internet then 'Use private LAN' else 'Host over the Internet...', 182)
        line('lan_leave', 'Back', 204)
    elseif room.mode == 'sharing' then
        line(nil, if room.internet then 'Host    '..room.endpoint else 'LAN playtest    '..room.ip, 4)
        line(nil, room.title, 26)
        line(nil, 'Unverified    '..room.bytes..' bytes', 48)
        line(nil, 'SHA256  '..room.digest[1], 70)
        line(nil, '        '..room.digest[2], 92)
        line(nil, 'Testers can keep and share it. F8 when ready.', 114)
        line(nil, if room.joined == room.count then 'All joined. Waiting for approval and transfer.' else 'Joined  '..room.joined..' / '..room.count, 136)
        line('lan_copy', 'Copy private invite    Expires 15 min after creation', 158)
        line('lan_stop', 'Stop offering    Keep room for a retry', 180)
        line('lan_end', 'End room and revoke invite', 202)
    elseif room.mode == 'join' then
        line(nil, 'Join a private playtest', 4)
        line(nil, 'Only connect to people you trust.', 25)
        line(nil, 'You can review the build before downloading.', 46)
        if room.address then
            line(nil, room.address, 66)
            line('lan_connect', if room.internet then 'Connect over the Internet' else 'Connect on LAN', 86)
            line('lan_forget', 'Forget this invite', 108)
        end
        line('lan_paste', 'Paste invite from clipboard', 130)
        line('lan_leave', 'Back to cartridges', 202)
    elseif room.mode == 'review' then
        line(nil, if #room.peers==0 then 'UNVERIFIED PLAYTEST' else 'UNVERIFIED PLAYTEST    '..room.address, 3)
        line(nil, room.title, 24)
        local seats = ''
        for j=1,#room.seats do seats ..= (if j>1 then ',' else '')..room.seats[j] end
        line(nil, room.bytes..' bytes    Your seats: '..seats, 45)
        line(nil, 'SHA256  '..room.digest[1], 66)
        line(nil, '        '..room.digest[2], 87)
        local i = state.route or 1
        local peers = 'Peers '
        for j=i,i+2 do if room.peers[j] then peers ..= ' '..room.peers[j] end end
        line(if #room.peers > 3 then 'routes' else nil, if #room.peers==0 then 'Host    '..room.address else peers, 108)
        line(nil, if #room.peers > 3 then 'Select Peers for more. F8 in game to ready up.' else 'Press F8 when ready. Esc disconnects.', 129)
        line(nil, 'You receive the game. Ask before sharing it.', 150)
        line('lan_decline', 'Decline', 176)
        line('lan_accept', 'Receive and play', 198)
    elseif room.mode then
        line(nil, 'Host    '..room.address, 48)
        line(nil, if room.mode == 'connecting' then 'Connecting and waiting for all players...' else 'Waiting for the host and checking the game...', 76)
        line('lan_stop', 'Cancel', 120)
    elseif waiting then
        if invited then
            line(nil, 'Waiting for everyone to join. Seats '..localSeats, 80)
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
        if not setup then
            line('beside', 'Use session.json beside game', 94)
        elseif invited and setup.inviteSlots > 0 and setup.inviteSlots ~= slots then
            line(nil, 'To join, choose the '..setup.inviteSlots..'-player session.', 116)
        elseif slots >= 2 then
            if setup.single then
                line(nil, if localCount > 1 then 'F8 join    Space, right mouse, pads    Esc Disconnect' else 'Loopback    F8 Enable Space    Esc Disconnect', 94)
            else
                line('controls', 'Controls...   Loopback: F8 Enable  Esc Disconnect', 94)
            end
            if invited then
                line('join', 'Join as Console '..(owner+1)..' of '..consoles, 116)
            else
                widgets.row(rows, 'host', 'Host - '..consoles..' windows here', 12, 116, 224, 20, 468, 270)
                widgets.row(rows, 'lan_share', 'Share playtest...', 240, 116, 228, 20, 468, 270)
            end
            if slots > 2 then
                line('party', 'Seats here: '..localSeats, 138)
            elseif not invited then
                line('seat', 'Host seat: '..localSeats, 138)
            end
            line('input', if input then 'Clear: '..input else 'Choose seat recording...', 160)
            line('late', 'Delay tick: '..(late or 'Off')..'    Enter digits / Backspace', 182)
        else
            bindings(94)
        end
        line('back', 'Back to cartridges', 204)
    else
        line(nil, if invited then 'Join as Console '..(owner+1)..' - Local cartridges' else 'Local cartridges', 12)
        line('open', 'Open cartridge...', 40)
        for i = 1, #names do line(i, names[i], 42 + i*21) end
        if not invited then
            widgets.row(rows, 'lan_find', if room.rejoin then 'Rejoin playtest...' else 'Join playtest...', 12, 196, 224, 20, 468, 270)
            if room.resume then widgets.row(rows, 'lan_resume', 'Resume your room...', 240, 196, 228, 20, 468, 270) end
        end
    end
    if message ~= '' then line(nil, message, 225) end
    if windows then line(nil, if waiting and not room.mode then 'Enter / Esc Cancel' else 'Up / Down   Enter Select   Esc Back', 246) end
    if event == 'paint' then
        local focus = widgets.resolve(rows, state)
        if focus then rows[focus][6] = 0x154283ff end
        return nil, rows
    end
    if event == 'Escape' then
        if room.mode then return if waiting then 'lan_stop' else 'lan_leave' end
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
    if action == 'routes' then
        local next = (state.route or 1) + 3
        state.route = if next > #room.peers then 1 else next
        return nil
    end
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
