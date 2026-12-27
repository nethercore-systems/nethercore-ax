-- The same match page edits a local setup and explains an offered game.
return function(s, game, choices, line, rows, event, x, y)
    local edit = choices and not choices.custom
    local list, field = s.list, s.field
    local counts = list == 'counts'
    local currentLocal = counts and game.players <= choices.localLimit
    local options = if counts then choices.counts elseif list == 'modes' then choices.modes
        elseif list == 'layouts' then choices.layouts else game.params
    local first = s.first or 1
    local function start(id)
        s.list, s.focus, s.first, s.capture, s.team = id, nil, 1, nil, nil
    end
    local function input(id, name, old)
        s.field, s.name, s.old, s.focus, s.capture = id, name, old, nil, nil
        s.text, s.warning = {''}, nil
    end
    local function back()
        if field then
            s.field, s.text, s.focus = nil, nil, nil
        elseif list and not counts then
            start(nil)
            s.focus = list
        else
            return 'done'
        end
        return nil
    end
    if field then
        local text = s.text[#s.text]
        line(nil, if field == 'seed' then 'Match seed' elseif field == 'name' then 'Add game parameter' else s.name, 8)
        if s.old then line(nil, 'Current value    '..s.old, 36) end
        line(nil, if s.warning then s.warning else text..'_', 68)
        if field == 'name' then
            line(nil, 'Type the name from the game instructions.', 96)
            line(nil, 'Start with a-z. Then use a-z, 0-9, - or _.', 118)
        else
            line(nil, if field == 'seed' then 'Type a number from 0 to 65535.' else 'Type a whole number. Use - for negative values.', 96)
        end
        widgets.row(rows, 'save', if field == 'name' then 'Next' else 'Apply', 12, 148, 224, 20, 468, 270)
        widgets.row(rows, 'paste', 'Paste    Ctrl+V', 240, 148, 228, 20, 468, 270)
        if field == 'value' and s.old then line('remove', 'Restore default or remove custom value', 173) end
        line('return', 'Cancel', 200)
        if event == 'Paste' then return 'paste_'..field end
        if event == 'ClearField' then
            s.text, s.warning, s.focus = {''}, nil, 'save'
            return nil
        elseif event == 'Backspace' then
            if s.warning then s.warning = nil elseif #s.text > 1 then s.text[#s.text] = nil end
            return nil
        elseif #event == 1 then
            local digit = event >= '0' and event <= '9'
            local valid = if field == 'name' then #text < 32 and ((event >= 'a' and event <= 'z') or (#text > 0 and (event == '-' or event == '_' or digit)))
                else #text < 11 and (digit or (field == 'value' and text == '' and event == '-'))
            if s.warning or not valid then
                s.warning = 'Invalid input. Backspace undoes the last key.'
            else
                s.text[#s.text+1] = text..event
            end
            return nil
        end
    elseif list == 'teams' then
        line(nil, if not edit then 'Teams' elseif s.team then 'Swap P'..s.team..' with...' else 'Choose two players to swap teams', 4)
        for i=1,game.players do
            local label = 'P'..i..'     Team '..game.sides[i]..(if i == s.team then '   Selected' else '')
            widgets.row(rows, if edit then i else nil, label, 12+(i-1)//8*228, 26+(i-1)%8*22, 224, 20, 468, 270)
        end
        line('return', 'Back', 204)
    elseif list then
        local named = list == 'params'
        line(nil, if counts then 'Players on this PC' elseif named then 'Game parameters'
            elseif list == 'modes' then 'Game mode' else 'Player count and teams', 4)
        local current = if list == 'modes' then choices.mode elseif list == 'layouts' then choices.layout else nil
        for i=first,first+5 do
            local option = options[i]
            if not option then break end
            local text
            if counts then
                local n = option[1]
                text = (if currentLocal and n == game.players then '> ' else '  ')..(if n == 1 then '1 player' else n..' players')
            elseif named then
                text = option[1]..'    '..option[2]
            else
                text = (if i == current then '> ' else '  ')..option
            end
            line(if edit then i else nil, text, 27+(i-first)*21)
        end
        if #options == 0 then line(nil, 'No game parameters set.', 27) end
        if #options > 6 then
            widgets.row(rows, 'previous', 'Previous', 12, 155, 224, 20, 468, 270)
            widgets.row(rows, 'next', 'Next    '..first..' of '..#options, 240, 155, 228, 20, 468, 270)
        end
        if edit and named then line('add', 'Add by name...', 178) end
        line('return', 'Back', 201)
    else
        local players = if game.players == 1 then '1 player' else game.players..' players'
        local teams = if game.teams then '    '..game.teams elseif game.players > 1 then '    Free for all' else ''
        line(nil, if edit then 'Match settings' else 'Match details', 4)
        line(if edit and #choices.modes > 1 then 'modes' else nil, 'Mode       '..game.name, 29)
        line(if edit and #choices.layouts > 1 then 'layouts' else nil, 'Players    '..players..teams, 52)
        if game.sides then
            line(if game.players > 1 then 'teams' else nil, if game.players == 1 then 'Team       '..game.sides[1] else 'Team assignments...', 75)
        end
        line(if edit then 'seed' else nil, 'Seed       '..game.seed, 98)
        line(if edit or #game.params > 0 then 'params' else nil, 'Game parameters    '..#game.params, 121)
        for i=1,2 do
            local p = game.params[i]
            if p then line(nil, '  '..p[1]..'    '..p[2], 142+(i-1)*20) end
        end
        line('return', 'Back', 201)
    end
    if event == 'paint' then
        rows.focus = widgets.resolve(rows, s)
        return nil
    end
    if event == 'Escape' then return back() end
    local action = widgets.update(rows, s, event, x, y)
    if not action then return nil end
    s.capture = nil
    if action == 'return' then return back() end
    if field then
        local value = s.text[#s.text]
        if action == 'paste' then return 'paste_'..field end
        if s.warning then return nil end
        if action == 'remove' then
            back()
            s.first = 1
            return {edit='remove', name=s.name}
        end
        if value == '' or value == '-' then return nil end
        if field == 'name' then
            for i=1,#options do
                if options[i][1] == value then input('value', value, options[i][2]) return nil end
            end
            input('value', value)
            return nil
        end
        back()
        return {edit=if field == 'seed' then 'seed' else 'set', name=s.name, value=value}
    elseif action == 'next' or action == 'previous' then
        local last = (#options-1)//6*6+1
        local page = first + (if action == 'next' then 6 else -6)
        s.first = if page < 1 then last elseif page > last then 1 else page
    elseif action == 'add' then
        input('name')
    elseif action == 'seed' then
        input('seed', nil, game.seed)
    elseif list == 'teams' then
        if not s.team then s.team = action else
            local prev = s.team
            s.team = nil
            return {edit='swap', first=prev, second=action}
        end
    elseif counts then
        local choice = options[action]
        -- Keep an explicit mode, teams and seed when the count is unchanged.
        return if currentLocal and choice[1] == game.players then 'done' else choice[2]
    elseif list == 'params' then
        input('value', options[action][1], options[action][2])
    elseif list then
        local index = if list == 'modes' then choices.starts[action] else choices.starts[choices.mode] + action - 1
        start(nil)
        s.focus = if list == 'modes' then 'layouts' else 'modes'
        if action == (if list == 'modes' then choices.mode else choices.layout) then return nil end
        return index
    else
        start(action)
    end
    return nil
end
