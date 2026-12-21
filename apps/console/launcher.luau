-- Bundled System application. Only the host resolves file and transport requests.
local state = {}
return function(event, x, y, names, selected, setup, slots, message, windows, owner, waiting, owners, input, late, report, room)
    local rows = {n=0}
    local function line(id, text, top)
        widgets.row(rows, id, text, 12, top, 456, 20, 468, 270)
        if id then rows[rows.n][6] = 0x182e45ff end
    end
    if event == 'reset' or state.room ~= room.mode then
        state = {room=room.mode}
        if room.mode == 'host' then
            state.focus = if room.internet and not room.endpoint then 'lan_external' elseif selected then 'lan_offer' else 'lan_again'
        end
    end
    local invited = owner ~= 0
    local game = if state.settings and state.settings.previous then room.lastGame else room.game or (setup and setup.game)
    if state.settings then
        local request = settings(state.settings, game, if room.mode then nil else setup, line, rows, event, x, y)
        if request == 'done' then
            state.settings = nil
            if slots < 2 then state.friends = nil end
            return nil
        end
        if event == 'paint' then
            if message ~= '' then line(nil, message, 225) end
            line(nil, 'Up / Down   Enter Select   Esc Back', 246)
            return nil, rows
        end
        return request
    end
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
    local count = 6
    local function bindings(top)
        local first = state.first or 1
        for i = first, first + count - 1 do
            if not actions[i] then break end
            line(nil, actions[i], top + (i-first)*22)
        end
        if #actions > count then
            widgets.row(rows, 'more', 'More    '..first..' of '..#actions, 12, 182, 224, 20, 468, 270)
        end
        if (if state.guide == 'peer' then localCount else slots) > 1 then
            widgets.row(rows, 'assign', 'Assign controllers...', 240, 182, 228, 20, 468, 270)
        end
    end
    if state.assign then
        local selected = {}
        if room.seats then
            for i=1,#room.seats do selected[room.seats[i]] = true end
        else
            for i=1,slots do selected[i] = state.guide ~= 'peer' or owners[i] == owner end
        end
        line(nil, if state.swap then 'Swap with...' else 'Choose two players to swap controls on this PC', 4)
        local total = if room.seats then #room.seats elseif state.guide == 'peer' then localCount else slots
        local i = 0
        for pos=1,#room.controls do
            local player = room.controls[pos]
            if not selected[player] then continue end
            i += 1
            local device = if i == 1 then 'Primary controls' else 'Control set '..i
            if not room.seats then
                local desktop = setup.desktop
                local pad = if i > desktop then i-desktop else total-desktop+i
                local keys = if i == 1 then (if setup.mouse and desktop ~= 2 then 'Keys+mouse / ' else 'Keys / ') elseif i == 2 and desktop == 2 then 'Mouse / ' else ''
                device = keys..'Pad '..pad
            end
            local label = (if state.swap == pos then '> ' else '')..'P'..player..'  '..device
            widgets.row(rows, pos, label, 12+(i-1)//8*228, 26+(i-1)%8*22, 224, 20, 468, 270)
        end
        line('return', 'Back', 204)
    elseif not windows then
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
            line(nil, 'Host over the Internet    Trusted friends only', 4)
            if room.forward then
                line(nil, '1. Forward TCP '..room.port..' on your router to this PC.', 26)
                line(if room.switch then 'lan_network' else nil, '   This PC   '..room.ip..(if room.switch then '    Change' else ''), 48)
                line('lan_external', if room.endpoint then '2. Public address   '..room.endpoint..'    Change' else '2. Paste your router\'s public IPv4 address', 70)
            else
                line(nil, if room.v6 then 'Everyone needs IPv6 to join this address.' else 'Your friends will connect to this PC directly.', 26)
                line(if room.switch then 'lan_network' else nil, 'PC  '..room.ip..(if room.switch then '   Change' else ''), 48)
                line(nil, 'Allow incoming TCP '..room.port..' on this PC.', 70)
            end
            line(nil, 'Allow Console in Windows Firewall if prompted.', 92)
        else
            line(nil, 'Host on the same network    Trusted friends only', 4)
            line(nil, 'Only people on your local network can join.', 26)
            line(if room.switch then 'lan_network' else nil, if room.ip == '127.0.0.1' then 'This PC only'..(if room.switch then '    Change' else '') else 'This PC   '..room.ip..'    Change', 48)
            line(nil, 'For friends elsewhere, go back and use Internet.', 70)
        end
        if room.internet and not room.endpoint then
            line(nil, 'Copy the WAN address from your router first.', 116)
        elseif selected then
            widgets.row(rows, 'lan_offer', 'Start hosting    '..(consoles-1)..(if consoles == 2 then ' guest' else ' guests'), 12, 116, 272, 20, 468, 270)
            widgets.row(rows, 'settings', 'Match details...', 288, 116, 180, 20, 468, 270)
        else
            line(nil, 'Open another game to offer a new build.', 116)
        end
        if room.last and (not room.internet or room.endpoint) then
            widgets.row(rows, 'lan_again', 'Host last build  '..room.last, 12, 138, 272, 20, 468, 270)
            widgets.row(rows, 'previousMatch', 'Last match details...', 288, 138, 180, 20, 468, 270)
        end
        line(nil, 'Friends can keep and share the game you send.', 160)
        if room.last or room.reuse then line('lan_end', 'End room and clear last build', 182) end
        line('lan_leave', 'Back', 204)
    elseif room.mode == 'sharing' then
        line(nil, room.title, 4)
        if state.build then
            line(nil, 'Unverified playtest    '..room.bytes..' bytes', 26)
            line(nil, 'SHA256  '..room.digest[1], 48)
            line(nil, '        '..room.digest[2], 70)
        else
            line(nil, if room.internet then 'Listening on this PC    TCP '..room.port else 'Local network only    '..room.ip, 26)
            line(nil, if room.internet then 'Invite address   '..room.endpoint else 'Only invite people on your network.', 48)
            line(nil, if room.joined == room.count then 'Everyone joined. Waiting for approval and transfer.' else 'Waiting for friends    '..room.joined..' / '..room.count..' joined', 76)
        end
        line('lan_copy', 'Copy private invite    Valid for 15 minutes', 100)
        line('settings', 'Match details    '..game.name, 122)
        line('build', if state.build then 'Show connection' else 'Check game build...', 144)
        line('lan_stop', 'Stop hosting and keep invite for a retry', 180)
        line('lan_end', 'End room and revoke invite', 202)
    elseif room.mode == 'join' then
        line(nil, 'Join a private playtest', 4)
        line(nil, if room.address and not room.internet then 'LAN invite. You must be on the same network.' else 'Only connect to people you trust.', 25)
        line(nil, if room.internet then 'Ask the host to keep the room open.' else 'You can review the game before downloading.', 46)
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
        if #room.seats > 1 then
            widgets.row(rows, 'settings', 'Match details...', 12, 129, 224, 20, 468, 270)
            widgets.row(rows, 'assign', 'Assign controls...', 240, 129, 228, 20, 468, 270)
        else
            line('settings', 'Match details    '..game.name, 129)
        end
        line(nil, 'Ask before sharing the game. F8 when ready.', 150)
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
        line(nil, if peer then 'Online controls    Your seats: '..localSeats else 'Local controls', 4)
        if slots > 1 then
            line('switch', if peer then 'Show local controls' else 'Show online controls', 26)
        else
            line(nil, 'F5 resets local play. Esc returns to Console.', 26)
        end
        bindings(50)
        line('return', 'Back', 204)
    elseif selected then
        line(nil, selected, 4)
        local players = if slots == 1 then '1 player' else slots..' players'
        local style = if game.teams and slots > 1 then '  '..game.teams elseif slots > 1 then '  Free for all' else ''
        if state.advanced then
            line(nil, game.name..'    Seed '..game.seed, 28)
            line('session', 'Load custom session...', 54)
            if setup.custom then line('mode', 'Use game defaults', 77) end
            if slots >= 2 then
                if invited then
                    line('join', 'Join as Console '..(owner+1)..' of '..consoles, 102)
                else
                    line('host', 'Test in '..consoles..' windows on this PC', 102)
                end
                line('input', if input then 'Clear: '..input else 'Choose seat recording...', 127)
                line('late', 'Delay tick: '..(late or 'Off')..'    Enter digits / Backspace', 151)
                line(nil, 'Recordings and delays apply to local testing.', 174)
            end
            line('return', 'Back', 201)
        elseif state.friends then
            line(nil, players..'    '..consoles..' consoles    Here: '..localSeats, 27)
            line('lan_internet', 'Host over the Internet', 58)
            line(nil, 'For friends on other networks. One TCP port.', 80)
            line('lan_share', 'Host on the same network', 108)
            line(nil, 'For friends on your Wi-Fi or LAN.', 130)
            line('settings', 'Match settings    '..game.name, 158)
            if slots > 2 then
                line('party', 'Network seats...', 180)
            elseif not invited then
                line('seat', 'Swap online player', 180)
            end
            line('return', 'Back', 201)
        else
            line(nil, players..style..'  Seed '..game.seed, 27)
            if invited and slots >= 2 then
                if setup.inviteSlots > 0 and setup.inviteSlots ~= slots then
                    line(nil, 'Choose a mode for '..setup.inviteSlots..' players to join.', 53)
                else
                    line('join', 'Join as Console '..(owner+1)..' of '..consoles, 53)
                end
                line('play', 'Play locally', 78)
            else
                line('play', 'Play locally', 53)
                if not invited and (slots >= 2 or setup.multiplayer) then line('friends', 'Play with friends...', 78) end
            end
            line('settings', (if setup.custom then 'Match details    ' else 'Match settings    ')..game.name, 103)
            if slots > 2 then
                line('party', 'Network seats    '..consoles..' consoles    Here: '..localSeats, 128)
            elseif slots == 2 and not invited then
                line('seat', 'Online player    P'..localSeats..'    Swap', 128)
            end
            widgets.row(rows, 'controls', 'Controls...', 12, 160, 224, 20, 468, 270)
            widgets.row(rows, 'advanced', 'Advanced...', 240, 160, 228, 20, 468, 270)
            if #game.params > 0 then
                local p = game.params[1]
                local more = if #game.params > 1 then '   +'..(#game.params-1) else ''
                line(nil, p[1]..'    '..p[2]..more, 181)
            end
            line('back', 'Back to games', 201)
        end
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
    if state.assign then
        local action = widgets.update(rows, state, event, x, y)
        if event == 'Escape' or action == 'return' then
            state.assign, state.swap, state.capture, state.focus = nil, nil, nil, 'assign'
        elseif action then
            state.capture = nil
            local prev = state.swap
            if not prev then state.swap = action else
                state.swap = nil
                return {controls={prev-1, action-1}}
            end
        end
        return nil
    end
    if event == 'Escape' then
        if state.build then state.build = false return nil end
        if room.mode then return if waiting then 'lan_stop' else 'lan_leave' end
        if waiting then return if invited then 'close' else 'cancel' end
        if state.party then state = {focus='party', friends=state.friends} return nil end
        if state.guide then state = {focus='controls'} return nil end
        if state.advanced then state = {focus='advanced'} return nil end
        if state.friends then return 'lan_leave' end
        if selected or #report > 0 then return 'back' end
    end
    if not waiting and slots >= 2 and state.focus == 'late' then
        if event == 'Backspace' then return 'erase' end
        if #event == 1 and event >= '0' and event <= '9' then return event end
    end
    local action = widgets.update(rows, state, event, x, y)
    if action then state.capture = nil end
    if action == 'build' then state.build = not state.build return nil end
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
    if action == 'assign' then state.assign, state.focus = true, nil return nil end
    if action == 'party' then state = {party=owners, count=consoles, friends=state.friends} return nil end
    if state.party and action then
        if action == 'apply' then
            local seats = state.party
            state = {focus='party', friends=state.friends}
            return seats
        elseif action == 'count' then
            state.count = if state.count == slots then 2 else state.count+1
            for i = 1, slots do state.party[i] = (i-1)*state.count // slots end
        else
            state.party[action] = (state.party[action]+1) % state.count
        end
        return nil
    end
    if action == 'advanced' then state = {advanced=true} return nil end
    if action == 'settings' or action == 'previousMatch' then
        state.settings = {previous=action == 'previousMatch'}
        return nil
    end
    if action == 'friends' then
        state = {friends=true}
        return if slots == 1 then 'multiplayer' else nil
    end
    if action == 'controls' or action == 'switch' then
        state = {guide=if state.guide == 'local' then 'peer' else 'local'}
        return nil
    end
    if action == 'return' then
        if state.friends then return 'lan_leave' end
        state = {focus=if state.guide then 'controls' else 'advanced'}
        return nil
    end
    if action == 'mode' and setup.custom then state = {} end
    if action == 'more' then
        local next = (state.first or 1) + count
        state.first = if next > #actions then 1 else next
        return nil
    end
    if action == 'late' then return nil end
    return action
end
