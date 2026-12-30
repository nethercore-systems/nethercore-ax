-- Bundled System application. Only the host resolves file and transport requests.
local state = {}

local function button(fill, light, dark, accent)
    return {0,light,0, accent or light,fill,dark, 0,dark,0}
end
local quiet = button(0x0e192aff,0x1d3043ff,0x050911ff)
local item = button(0x070d17ff,0x111e2eff,0x050911ff)
local primary = button(0x043639ff,0x096160ff,0x021618ff,0x35dbc1ff)
local danger = button(0x37121bff,0x61202aff,0x1e080dff,0xff544fff)
local focus = button(0x062034ff,0x3bd9d5ff,0x3bd9d5ff,0xddffffff)
local warning = button(0x61121cff,0xff6c61ff,0xff6c61ff,0xffdedaff)
local important = {play=true, open=true, lan_offer=true, lan_connect=true, lan_accept=true, join=true, add=true}
local destructive = {remove_game=true, clean_shortcuts=true, remove=true, defaults=true, reset=true, clear=true}

-- Layout and interaction are complete. Only the bundled System app knows
-- which actions are primary or destructive. Games can supply their own skin.
local function paint(rows)
    for i = 1,rows.n do
        local r = rows[i]
        local id = r.id
        if id then
            local skin = if i == rows.focus then (if destructive[id] then warning else focus)
                elseif destructive[id] then danger elseif important[id] then primary
                elseif r.group == 'list' then item else quiet
            local parts = {}
            widgets.frame(r, skin, function(x,y,w,h,tint)
                parts[#parts+1] = {x,y,w,h,tint}
            end)
            r[6], r.parts = skin[5], parts
            if destructive[id] then r.ink = 0xffc4bfff end
            if r.split then
                r.detail = {r.split, if i == rows.focus then 0xbafff5ff else 0x63cfe1ff}
            end
        else
            r[6] = 0
            if r.title or i == 1 then
                r.ink = 0x8bf5e1ff
                if #r[5]*16+16 <= r[3] then r.size = 16 end
            else
                r.ink = 0x859bb3ff
            end
        end
    end
    return nil, rows
end
return function(event, x, y, names, selected, setup, slots, message, windows, owner, waiting, owners, input, late, report, room)
    if event == 'playing' then return playing(x, y) end
    local rows = {n=0, width=room.width, offset=(room.height-270)//2, visible=room.visible}
    local lostFocus = false
    local function line(id, text, top)
        widgets.row(rows, id, text, 12, top, 456, 20, 468, rows.bottom or 270)
    end
    if event == 'reset' or state.room ~= room.mode or state.pasting then
        -- A failed paste can leave the previous invite in the room.
        local failedPaste = state.pasting and message ~= ''
        state = {room=room.mode}
        if room.mode == 'host' then
            state.focus = if room.internet and not room.endpoint then 'lan_external' elseif selected then 'lan_offer' else 'lan_again'
        elseif room.mode == 'join' then
            state.focus = if room.address and not failedPaste then 'lan_connect' else 'lan_paste'
        elseif room.mode == 'player' then
            state.focus = 'lan_stop'
        elseif room.mode == 'review' then
            state.focus = 'lan_accept'
        elseif #report > 0 then
            state.focus = if #report > 10 then 'page' else 'back'
        elseif not room.mode and not selected then
            state.focus = 'open'
        end
    end
    if state.graphics then
        local first = state.firstAdapter or 1
        local function selectedGpu(i)
            return if room.adapter == i then '> ' else '  '
        end
        line(nil, 'Graphics    Saved on this PC', 4)
        line(0, selectedGpu(0)..'Automatic    Prefer high performance', 29)
        for i=first,first+3 do
            if not room.adapters[i] then break end
            line(i, selectedGpu(i)..room.adapters[i], 51+22*(i-first))
        end
        if #room.adapters > 4 then
            line('more', 'More adapters...', 139)
        elseif not room.adapter then
            line(nil, 'Saved GPU unavailable. Using Automatic.', 139)
        else
            line(nil, 'Selection applies to the next game window.', 139)
        end
        widgets.row(rows, 'bloom', if room.bloom then 'Bloom    On' else 'Bloom    Off', 12, 162, 224, 20, 468, 270)
        widgets.row(rows, 'msaa', 'MSAA    '..room.msaa..'x', 240, 162, 228, 20, 468, 270)
        line('meter', 'Performance monitor    '..room.monitor, 183)
        line(nil, 'In game    F3 Cycle monitor    F4 Copy stats', 204)
        line('return', 'Back', 225)
        if event == 'paint' then
            rows.focus = widgets.resolve(rows, state)
            if message ~= '' then line(nil, message, 246) end
            return paint(rows)
        end
        local action = if event == 'Escape' then 'return' else widgets.update(rows, state, event, x, y)
        if not action then return nil end
        state.capture = nil
        if action == 'return' then
            state = {focus='graphics'}
        elseif action == 'more' then
            state.firstAdapter = if first+4 > #room.adapters then 1 else first+4
        else
            return {display=if action == 'msaa' then -3 elseif action == 'bloom' then -2 elseif action == 'meter' then -1 else action}
        end
        return nil
    end
    local invited = owner ~= 0
    if state.progress and room.profiles then
        local request = progress(state.progress, room, slots, line, rows, event, x, y)
        if event == 'paint' then
            if message ~= '' then line(nil, message, 225) end
            line(nil, 'Up / Down   Enter Select   Esc Back', 246)
            return paint(rows)
        end
        if request == 'done' then state = {focus='progress'} return nil end
        return request
    end
    local game = if state.settings and state.settings.previous then room.lastGame else room.game or (setup and setup.game)
    if state.players and not state.assign then
        local request = players(state.players, room, line, rows, event, x, y)
        if event == 'paint' then
            if message ~= '' then line(nil, message, 225) end
            line(nil, 'Up / Down   Enter Select   Esc Back', 246)
            return paint(rows)
        end
        if request == 'done' then state.players, state.focus = nil, 'players' return nil end
        if request == 'assign' then state.assign, state.focus = true, nil return nil end
        if request and #state.players.seats == 1 then state.players, state.focus = nil, 'players' end
        return request
    end
    if state.settings then
        local request = settings(state.settings, game, if room.mode then nil else setup, line, rows, event, x, y)
        if request and state.settings.list == 'counts' then
            state = {focus=if request == 'done' and slots > setup.localLimit then 'friends' else 'play'}
            return if request == 'done' then nil else request
        end
        if request == 'done' then
            state.settings = nil
            if slots < 2 then state.friends = nil end
            return nil
        end
        if event == 'paint' then
            if message ~= '' then line(nil, message, 225) end
            line(nil, 'Up / Down   Enter Select   Esc Back', 246)
            return paint(rows)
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
    local localLimit = setup and setup.localLimit
    local networkOnly = localLimit and slots > localLimit
    local minimum = if localLimit then (slots + localLimit - 1) // localLimit else 0
    local inviteWarning
    if invited and setup then
        if setup.inviteSlots and setup.inviteSlots > 0 and setup.inviteSlots ~= slots then
            inviteWarning = 'Choose a mode for '..setup.inviteSlots..' players to join.'
        elseif setup.inviteOverLimit then
            inviteWarning = 'Invite exceeds '..localLimit..' per Console. Ask Host to regroup.'
        end
    end
    local function profile(count)
        local name = room.names[1]
        if count == 1 then return if name == '' then 'Set your name...' else 'Name   '..name end
        return 'Names and controls...'
    end
    local function showControls(peer)
        state = {guide=if peer then 'peer' else 'local', friends=state.friends}
        return {binding='show', seat=1, seats=if peer then localCount else slots}
    end
    if state.guide and not room.bindings then state = {focus='controls'} end
    if state.guide and not state.assign then
        local here = {}
        for i=1,#room.controls do
            local p = room.controls[i]
            if p <= slots and (state.guide == 'local' or owners[p] == owner) then here[#here+1] = p end
        end
        local request = controls(state, room.bindings, here, slots>1 and localCount>0 and not networkOnly, line, rows, event, x, y)
        if event == 'paint' then
            local bottom = rows.bottom or 270
            if message ~= '' then line(nil, message, bottom-45) end
            if not room.bindings.listening then line(nil, 'Up / Down   Enter Select   Esc Back', bottom-24) end
            return paint(rows)
        end
        if request == 'switch' then return showControls(state.guide == 'local') end
        if request == 'assign' then state.assign, state.focus = true, nil return nil end
        if request == 'return' then
            state = {focus='controls', friends=state.friends}
            return {binding='close'}
        end
        return request
    end
    if state.assign then
        local selected = {}
        local here = room.seats or (state.players and state.players.seats)
        if here then
            for i=1,#here do selected[here[i]] = true end
        else
            for i=1,slots do selected[i] = state.guide ~= 'peer' or owners[i] == owner end
        end
        line(nil, if state.swap then 'Swap with...' else 'Choose two players to swap controls on this PC', 4)
        local i = 0
        for pos=1,#room.controls do
            local player = room.controls[pos]
            if not selected[player] then continue end
            i += 1
            local device = if i == 1 then 'Primary controls' else 'Control set '..i
            if room.bindings then device = room.bindings.devices[i] end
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
        if event == 'F4' then return 'copy_report' end
        widgets.row(rows, 'back', 'Back to My games', 12, 218, 224, 20, 468, 270)
        local copy = if message == '' then 'Copy details    F4' else message
        widgets.row(rows, 'copy_report', copy, 244, 218, 224, 20, 468, 270)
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
            line(nil, if room.loopback then 'Other computers cannot join this room.' else 'Only people on your local network can join.', 26)
            line(if room.switch then 'lan_network' else nil, if room.loopback then 'This PC only'..(if room.switch then '    Change' else '') else 'This PC   '..room.ip..'    Change', 48)
            line(nil, 'For friends elsewhere, go back and use Internet.', 70)
        end
        if not selected then
            line('open', 'Open replacement...', 116)
        elseif room.internet and not room.endpoint then
            line(nil, 'Copy the WAN address from your router first.', 116)
        else
            local guests = (consoles-1)..(if consoles == 2 then ' guest' else ' guests')
            widgets.row(rows, 'lan_offer', 'Start hosting  '..(room.build or guests), 12, 116, 272, 20, 468, 270)
            widgets.row(rows, 'settings', if room.build then 'Match...   '..guests else 'Match details...', 288, 116, 180, 20, 468, 270)
        end
        if room.last and (not room.internet or room.endpoint) then
            widgets.row(rows, 'lan_again', 'Host last build  '..room.last, 12, 138, 272, 20, 468, 270)
            widgets.row(rows, 'previousMatch', 'Last match details...', 288, 138, 180, 20, 468, 270)
        end
        if room.displayName then line(nil, 'Share as   '..room.displayName, 160) end
        if room.last or room.reuse then
            widgets.row(rows, 'lan_end', 'End room and clear last build', 12, 182, 272, 20, 468, 270)
            widgets.row(rows, nil, if room.reuse then 'Same invite' else 'New invite needed', 288, 182, 180, 20, 468, 270)
        end
        widgets.row(rows, 'lan_leave', 'Back', 12, 204, 78, 20, 468, 270)
        widgets.row(rows, nil, 'Friends can keep and share this game.', 96, 204, 372, 20, 468, 270)
    elseif room.mode == 'sharing' then
        line(nil, room.title, 4)
        if state.build then
            line(nil, 'Unverified playtest    '..room.bytes..' bytes', 26)
            line(nil, 'SHA256  '..room.digest[1], 48)
            line(nil, '        '..room.digest[2], 70)
        else
            if room.loopback then
                line(nil, 'This PC only', 26)
                line(nil, 'Paste this invite in another Console here.', 48)
            else
                line(nil, if room.internet then 'Listening on this PC    TCP '..room.port else 'Local network only    '..room.ip, 26)
                line(nil, if room.internet then 'Invite address   '..room.endpoint else 'Only invite people on your network.', 48)
            end
            line(nil, if room.joined == room.count then 'Everyone joined. Waiting for approval and transfer.' else 'Waiting for friends    '..room.joined..' / '..room.count..' joined', 76)
        end
        line('lan_copy', 'Copy private invite    15 minutes from creation', 96)
        line('settings', 'Match details    '..game.name, 117)
        line('build', if state.build then 'Show connection' else 'Check game build...', 138)
        line(nil, 'Using Dev? Send the AX release tag separately.', 159)
        line('lan_stop', 'Stop hosting and keep invite for a retry', 180)
        line('lan_end', 'End room and revoke invite', 202)
    elseif room.mode == 'join' then
        line(nil, 'Join a private playtest', 4)
        line(nil, if room.loopback then 'This invite only works on the host PC.' elseif room.address and not room.internet then 'LAN invite. You must be on the same network.' else 'Only connect to people you trust.', 25)
        line(nil, if room.internet then 'Ask the host to keep the room open.' else 'You can review the game before downloading.', 46)
        if room.address then
            line(nil, room.address, 66)
            line('lan_connect', if room.loopback then 'Connect on this PC' elseif room.internet then 'Connect over the Internet' else 'Connect on LAN', 86)
            line('lan_forget', 'Forget this invite', 108)
        end
        line('lan_paste', 'Paste invite from clipboard', 130)
        if room.canSwitch then
            line('lan_tag', "Paste host's Dev tag to switch Console...", 152)
            line(nil, 'Use the full dev- tag from AX GitHub Releases.', 174)
        end
        line('lan_leave', 'Back to cartridges', 202)
    elseif room.mode == 'player' then
        line(nil, 'Use this Console once?', 4)
        line(nil, room.tag[1], 28)
        line(nil, room.tag[2], 48)
        line(nil, 'Verify and keep this Windows player from', 76)
        line(nil, 'GitHub at nethercore-systems/nethercore-ax.', 96)
        line(nil, 'Opens Join with this invite. No default change.', 122)
        line(nil, 'Choose Connect there. This window stays open.', 142)
        if waiting then
            line(nil, 'Checking and opening Console...', 174)
        else
            line('lan_player', 'Download if needed and open', 174)
        end
        line('lan_stop', 'Cancel', 196)
    elseif room.mode == 'review' then
        line(nil, room.title, 3)
        line(nil, 'Unverified   '..room.bytes..' bytes   Game build '..room.build, 24)
        local seats = ''
        for j=1,#room.seats do seats ..= (if j>1 then ',' else '')..room.seats[j] end
        line(nil, 'Host   '..room.address, 45)
        if state.build then
            line(nil, 'SHA256  '..room.digest[1], 66)
            line(nil, '        '..room.digest[2], 87)
        else
            line(nil, game.name..'    '..game.players..' players    Seed '..game.seed, 66)
            line(nil, if room.cached then 'In your library. No download needed.' else 'Only play games from people you trust.', 87)
        end
        local i = state.route or 1
        local peers = 'Peers '
        for j=i,i+2 do if room.peers[j] then peers ..= ' '..room.peers[j] end end
        if state.build and #room.peers > 0 then
            line(if #room.peers > 3 then 'routes' else nil, peers, 108)
        else
            line(nil, if #room.seats == 1 then 'Your seat   P'..seats else 'Your seats   '..seats, 108)
        end
        widgets.row(rows, 'settings', 'Match details...', 12, 129, 224, 20, 468, 270)
        widgets.row(rows, 'players', profile(#room.seats), 240, 129, 228, 20, 468, 270)
        line('build', if state.build then 'Show match' elseif #room.peers > 0 then 'Check game build and LAN peers...' else 'Check game build...', 150)
        if not room.cached and room.save then
            widgets.row(rows, 'lan_decline', 'Decline', 12, 176, 224, 20, 468, 270)
            widgets.row(rows, 'lan_once', 'Play once', 240, 176, 228, 20, 468, 270)
        else
            line('lan_decline', 'Decline', 176)
        end
        line('lan_accept', if room.cached then 'Join with my copy' elseif room.save then 'Save to library and play' else 'Play once', 198)
    elseif room.mode then
        line(nil, 'Host    '..room.address, 48)
        line(nil, if room.mode == 'connecting' then 'Connecting and waiting for all players...'
            elseif room.mode == 'admitted' then 'Game checked. Waiting for the group...'
            else 'Waiting for the host and checking the game...', 76)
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
            used[id] = (used[id] or 0) + 1
            local side = 'Console '..(id+1)..(if id == owner then ' (here)' else '')
            widgets.row(rows, i, 'Seat '..i..'   '..side, 12+(i-1)//8*228, 26+(i-1)%8*22, 224, 20, 468, 270)
        end
        local warning, needsKeyboard
        for i = 0, state.count-1 do
            if not used[i] then warning = 'Each Console needs at least one seat.'
            elseif used[i] > localLimit then
                warning = 'Console '..(i+1)..' needs fewer seats. Maximum '..localLimit..'.'
                break
            elseif used[i] == 5 then
                needsKeyboard = true
            end
        end
        if warning then
            line(nil, warning, 204)
        elseif needsKeyboard then
            line('apply', 'Apply seats    5 players need keyboard/mouse and pads', 204)
        else
            line('apply', 'Apply seats    Esc cancels', 204)
        end
    elseif selected then
        line(nil, selected, 4)
        local players = if slots == 1 then '1 player' else slots..' players'
        local match = (if setup.custom then 'Match details    ' else 'Match settings    ')..game.name
        if state.advanced then
            line('settings', match, 28)
            if setup.custom then
                widgets.row(rows, 'session', 'Load custom session...', 12, 53, 224, 20, 468, 270)
                widgets.row(rows, 'mode', 'Use game defaults', 240, 53, 228, 20, 468, 270)
            else
                line('session', 'Load custom session...', 53)
            end
            if slots >= 2 then
                if slots > 2 then
                    line('party', 'Network seats    '..consoles..' consoles    Here: '..localSeats, 77)
                elseif not invited then
                    line('seat', 'Online player    P'..localSeats..'    Swap', 77)
                end
                if invited then
                    line(if inviteWarning then nil else 'join', inviteWarning or 'Join as Console '..(owner+1)..' of '..consoles, 102)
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
            widgets.row(rows, 'settings', 'Match settings...', 12, 158, 224, 20, 468, 270)
            widgets.row(rows, 'players', profile(localCount), 240, 158, 228, 20, 468, 270)
            if slots > 2 then
                widgets.row(rows, 'party', 'Network seats...', 12, 180, 224, 20, 468, 270)
            elseif not invited then
                widgets.row(rows, 'seat', 'Swap online player', 12, 180, 224, 20, 468, 270)
            end
            widgets.row(rows, 'controls', 'Controls...', 240, 180, 228, 20, 468, 270)
            line('return', 'Back', 201)
        else
            if invited then
                line(nil, players..'    Seed '..game.seed, 27)
            elseif networkOnly then
                line(nil, players..'    Minimum '..minimum..' consoles', 27)
            elseif slots == 5 then
                line(nil, players..'    Requires keyboard/mouse and pads', 27)
            else
                line(nil, players..' on this PC'..(if setup.custom then '    Custom session' else ''), 27)
            end
            if invited and slots >= 2 then
                if inviteWarning then
                    line(nil, inviteWarning, 53)
                else
                    line('join', 'Join as Console '..(owner+1)..' of '..consoles, 53)
                end
                if not networkOnly then line('play', 'Play locally', 78) end
            elseif networkOnly then
                line('friends', 'Play with friends...', 53)
            else
                line('play', 'Play locally', 53)
                if not invited and (slots >= 2 or setup.multiplayer) then line('friends', 'Play with friends...', 78) end
            end
            if invited then
                line('settings', match, 103)
                if slots > 2 then line('party', 'Network seats    '..consoles..' consoles    Here: '..localSeats, 128) end
            elseif not setup.custom and #setup.counts > (if networkOnly then 0 else 1) then
                line('counts', 'Change players on this PC...', 103)
            end
            if room.profiles and not invited and not networkOnly then
                local ids = ''
                for i=1,slots do ids ..= (if i>1 then ', ' else '')..room.profiles[i] end
                line('progress', if room.progressWarning then 'Local progress...    Unavailable' else 'Local progress...    Profiles  '..ids, 128)
            end
            widgets.row(rows, 'controls', 'Controls...', 12, 160, 148, 20, 468, 270)
            if windows then widgets.row(rows, 'graphics', 'Graphics...', 164, 160, 148, 20, 468, 270) end
            widgets.row(rows, 'advanced', 'Advanced...', 316, 160, 152, 20, 468, 270)
            line('back', 'Back to games', 201)
        end
    elseif room.cleaning then
        line(nil, 'Checking shortcuts...', 12)
        line(nil, 'Keeping repaired games and all files.', 68)
        if event ~= 'paint' then return nil end
        return paint(rows)
    elseif state.cleanup then
        local count = state.cleanup
        line(nil, 'Forget '..count..' stale shortcut'..(if count == 1 then '?' else 's?'), 12)
        line(nil, 'Across all pages, forget missing games and', 56)
        line(nil, 'local shortcuts to changed or invalid files.', 78)
        line(nil, 'Game files, downloads and saves stay.', 106)
        line('cancel_cleanup', 'Cancel', 152)
        line('clean_shortcuts', 'Forget shortcuts', 180)
    elseif state.remove then
        local problem = state.remove.problem
        local owned = state.remove.owned
        line(nil, if owned then 'Delete this downloaded game?' else 'Forget this game?', 12)
        line(nil, state.remove.name, 40)
        line(nil, if owned then 'This deletes the saved copy. Game saves stay.' else 'Your original file and game saves stay.', 68)
        if problem ~= '' then
            local hint = if problem == 'Missing' then 'Open and play a matching copy.'
                elseif problem == 'Unreadable' then 'Check access or free memory and retry.'
                elseif problem == 'Unsupported' then 'Re-export with a control layout.'
                elseif problem == 'Invalid ROM' then 'Open a working export.'
                elseif owned then 'Rejoin to download this build.'
                else 'Retry to open the new build.'
            line(nil, problem..'   '..hint, 96)
            line('retry_game', 'Retry', 124)
        end
        line('cancel_remove', 'Cancel', 152)
        line('remove_game', if owned then 'Delete game' else 'Forget game', 180)
    else
        -- A library check can move a game or remove the paging controls.
        -- Never apply an in-flight click or Enter to their replacement.
        local page = room.visible
        local hidden = state.checking and room.firstHidden
        local paging = state.focus == 'next_games' or state.focus == 'prev_games'
        lostFocus = (paging and room.total <= page)
            or (hidden and state.group == 'list' and state.focus and state.focus >= hidden)
        if event ~= 'paint' then
            state.checking = room.checking
            if hidden then state.capture = nil end
            if lostFocus then
                state.focus, state.group = 'open', nil
                if event == 'Enter' then return nil end
            end
            local first = widgets.scroll(state, event, room.first+1, room.total, page)
            if first then return {scroll=first-1} end
        end
        widgets.expand(rows)
        local unavail = room.unavailable or 0
        if room.total > page then
            widgets.row(rows, 'prev_games', 'Previous', 280, 12, 92, 20, 468, 270)
            widgets.row(rows, 'next_games', 'Next', 376, 12, 92, 20, 468, 270)
            widgets.row(rows, nil, 'My games', 12, 12, 148, 20, 468, 270)
            rows[rows.n].title = true
            widgets.row(rows, nil, (room.first+1)..'-'..(room.first+#names)..' / '..room.total, 160, 12, 120, 20, 468, 270)
        else
            line(nil, if invited then 'Join as Console '..(owner+1)..' - Local cartridges' else 'My games', 12)
            if room.managing and #names == 0 then
                line(nil, 'No games left to manage.', 86)
            elseif not invited and #names == 0 then
                if unavail > 0 then
                    line(nil, 'No playable games.', 86)
                    line(nil, 'Open Fix or remove to review unavailable files.', 112)
                else
                    line(nil, 'Have an .axrom? Open it to play or host.', 86)
                    line(nil, 'Joining a friend? Paste their invite with Ctrl+V.', 112)
                    line(nil, 'Your games will appear here.', 146)
                end
            end
        end
        local canManage = windows and not invited and (room.managing or #names > 0 or unavail > 0)
        if canManage then
            widgets.row(rows, 'open', 'Open cartridge...', 12, 40, 218, 20, 468, 270)
        else
            line('open', 'Open cartridge...', 40)
        end
        for i = 1, #names do
            local title = names[i]
            if room.managing and room.problems[i] ~= '' then title = room.problems[i]..'   '..title end
            line(room.first+i, title, 63 + (i-1)*22)
            rows[rows.n].group = 'list'
        end
        if canManage then
            local caption = if room.managing then 'Done' elseif unavail > 0 then 'Fix or remove ('..unavail..')' else 'Remove games...'
            widgets.row(rows, 'manage', caption, 234, 40, 234, 20, 468, 270)
        end
        if room.managing then
            if room.stale and room.stale > 0 then
                line('cleanup', 'Clean up all stale shortcuts ('..room.stale..')', rows.bottom-74)
            elseif #names > 0 then
                line(nil, 'Choose a game to remove or retry if unavailable.', rows.bottom-74)
            end
        elseif not invited then
            widgets.row(rows, 'lan_find', if room.rejoin then 'Rejoin playtest...' else 'Join playtest...', 12, rows.bottom-74, 224, 20, 468, rows.bottom)
            if room.resume then
                widgets.row(rows, 'lan_resume', 'Resume your room...', 240, rows.bottom-74, 228, 20, 468, rows.bottom)
            elseif windows then
                widgets.row(rows, 'graphics', 'Graphics...', 240, rows.bottom-74, 228, 20, 468, rows.bottom)
            end
        end
    end
    local bottom = rows.bottom or 270
    if message ~= '' and #report == 0 and not state.cleanup and not state.remove then line(nil, message, bottom-45) end
    if room.roomProgress and (room.mode == 'host' or room.mode == 'review') then
        line(nil, "Everyone gets your full saves for this game.", bottom-24)
    elseif room.libraryWarning then
        line(nil, room.libraryWarning, bottom-24)
    elseif room.checking and not selected and not room.mode and not state.remove then
        line(nil, 'Checking saved games...  You can choose one now.', bottom-24)
    elseif windows then
        line(nil, if waiting and not room.mode then 'Enter / Esc Cancel' else 'Up / Down   Enter Select   Esc Back', bottom-24)
    end
    if event == 'paint' then
        rows.focus = widgets.resolve(rows, if lostFocus then {focus='open'} else state)
        return paint(rows)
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
        if room.managing then
            if state.cleanup then state = {focus='cleanup'} return nil end
            if state.remove then state = {focus=state.remove.row, group='list'} return nil end
            state = {focus='manage'}
            return 'manage'
        end
        if state.build then state.build = false return nil end
        if room.mode then return if waiting or room.mode == 'player' then 'lan_stop' else 'lan_leave' end
        if waiting then return if invited then 'close' else 'cancel' end
        if state.party then state = {focus='party', friends=state.friends, advanced=state.advanced} return nil end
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
    if action == 'manage' then return 'manage' end
    if action == 'cleanup' then
        state = {cleanup=room.stale, focus='cancel_cleanup'}
        return nil
    end
    if action == 'cancel_cleanup' or action == 'clean_shortcuts' then
        state = {focus=if action == 'cancel_cleanup' then 'cleanup' else 'manage'}
        return if action == 'clean_shortcuts' then action else nil
    end
    if action == 'next_games' or action == 'prev_games' then
        local start = room.first + (if action == 'next_games' then room.visible else -room.visible)
        return {scroll=if start < 0 or start >= room.total then 0 else start}
    end
    if room.managing and state.group == 'list' and action then
        local i = action-room.first
        state.remove = {row=action, name=names[i], problem=room.problems[i], owned=room.owned[i]}
        state.focus, state.group = 'cancel_remove', nil
        return nil
    end
    if action == 'remove_game' or action == 'cancel_remove' or action == 'retry_game' then
        local item = state.remove.row
        -- Keep the same slot ready for another selection. The list resolves
        -- a removed last row to its last remaining sibling.
        state = if room.total == 1 and action == 'remove_game' then {focus='manage'}
            else {focus=item, group='list'}
        if action == 'retry_game' then return item end
        return if action == 'remove_game' then {remove=item} else nil
    end
    if room.mode == 'join' and (event == 'Paste' or action == 'lan_paste') then
        state.pasting = true
        return 'lan_paste'
    end
    if event == 'Paste' and not room.mode and not room.managing and not selected and not invited and not waiting and #report == 0 then
        state.pasting = true
        return 'lan_invite'
    end
    if event == 'Paste' and room.mode == 'host' and room.forward then return 'lan_external' end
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
    if action == 'players' then
        local here = room.seats or {}
        if not room.seats then
            for i=1,slots do if owners[i] == owner then here[#here+1] = i end end
        end
        state.players = {seats=here}
        if #here == 1 then
            state.players.edit, state.players.text, state.players.focus = 1, {''}, 'save'
        end
        return nil
    end
    if action == 'party' then state = {party=owners, count=consoles, friends=state.friends, advanced=state.advanced} return nil end
    if state.party and action then
        if action == 'apply' then
            local seats = state.party
            state = {focus='party', friends=state.friends, advanced=state.advanced}
            return seats
        elseif action == 'count' then
            state.count = if state.count == slots then (if minimum > 2 then minimum else 2) else state.count+1
            for i = 1, slots do state.party[i] = (i-1)*state.count // slots end
        else
            state.party[action] = (state.party[action]+1) % state.count
        end
        return nil
    end
    if action == 'progress' then state.progress = {} return {progress='show'} end
    if action == 'graphics' then
        local gpu = room.adapter or 0
        state = {graphics=true, focus=gpu, firstAdapter=if gpu == 0 then 1 else (gpu-1)//4*4+1}
        return nil
    end
    if action == 'advanced' then state = {advanced=true} return nil end
    if action == 'counts' then state.settings = {list='counts'} return nil end
    if action == 'settings' or action == 'previousMatch' then
        state.settings = {previous=action == 'previousMatch'}
        return nil
    end
    if action == 'friends' then
        state = {friends=true}
        return if slots == 1 then 'multiplayer' else nil
    end
    if action == 'controls' then return showControls((networkOnly or invited or state.friends) and localCount > 0) end
    if action == 'return' then
        if state.friends then return 'lan_leave' end
        state = {focus='advanced'}
        return nil
    end
    if action == 'mode' and setup.custom then state = {} end
    if action == 'late' then return nil end
    return action
end
