-- Context and samples are host-built trees, never guest-supplied tables.
local function freeze_tree(t)
    for _, v in next, t do
        if type(v) == "table" then freeze_tree(v) end
    end
    if not table.isfrozen(t) then table.freeze(t) end
end

local function integer(v, lo, hi)
    return type(v) == "number" and v >= lo and v <= hi and v == math.floor(v)
end

local function copy_outcome(payload, players, team_ids, team_count)
    assert(type(payload) == "table", "outcome must be a table")
    local kind, body, teams = nil, nil, false
    for key, value in next, payload do
        if key == "teams" then
            assert(value == true, "teams must be true when specified")
            teams = true
        else
            assert(kind == nil, "one outcome form required")
            assert(key == "draw" or key == "winners" or key == "scores" or key == "ranks", "unknown outcome form")
            kind, body = key, value
        end
    end

    local values = {}
    if kind == "draw" then
        assert(body == true and not teams, "draw must stand alone")
    else
        assert(kind and type(body) == "table", "expected winners, scores or ranks")
        local limit = if teams then team_count else players
        local count = 0
        for k, v in next, body do
            count += 1
            assert(count <= limit, "too many outcome entries")
            local id = if kind == "winners" then v else k
            assert(integer(id, 1, 255) and (if teams then team_ids[id] else id <= players), "unknown participant")
            if kind == "winners" then
                assert(integer(k, 1, limit), "invalid winner list index")
                assert(values[id] == nil, "duplicate winner")
                values[id] = 1
            else
                if kind == "ranks" then
                    assert(integer(v, 1, limit), "invalid rank")
                else
                    assert(integer(v, -2147483648, 2147483647), "invalid score")
                end
                values[id] = v
            end
        end
        assert(count > 0, "empty outcome")
    end
    return {kind = kind, teams = teams, values = values}
end

return function(ctx, guestChunk)
    freeze_tree(ctx)
    local players = ctx.player_count
    local team_ids, team_count = {}, 0
    for slot = 1, players do
        local id = ctx.teams[slot]
        if id ~= nil and not team_ids[id] then
            team_ids[id] = true
            team_count += 1
        end
    end

    local inputs, first
    local function random_u16() return math.random(0, 65535) end
    local ax = table.freeze({
        session = function() return ctx end,
        input = function(slot)
            assert(inputs and integer(slot, 1, players), "input requires update and a valid slot")
            return inputs[slot]
        end,
        finish_match = function(payload)
            assert(inputs, "finish_match requires update")
            local result = copy_outcome(payload, players, team_ids, team_count)
            if first == nil then first = result end
        end,
        random_u16 = random_u16,
    })
    setfenv(guestChunk, table.freeze({
        ax = ax, assert = assert, error = error, select = select, random_u16 = random_u16,
    }))
    math.randomseed(ctx.seed)
    local cart = guestChunk()
    local function callback(name)
        local f = type(cart) == "table" and rawget(cart, name)
        return if type(f) == "function" then f else nil
    end
    local init, update = callback("init"), callback("update")
    local draw = callback("draw")

    local function tick(samples)
        assert(#samples == players, "expected one ordered sample per slot")
        freeze_tree(samples)
        inputs = samples
        update()
        inputs = nil
        local result = first
        first = nil
        return result
    end
    -- Signal absent callbacks by type, never by matching guest error text.
    return init, update and tick, draw
end
