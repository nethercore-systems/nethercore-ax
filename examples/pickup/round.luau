-- Playable entry for the pickup project. One action per seat.
local reward = 1
local move = 1
local distance = ax.session().params.spawn_distance
assert(distance and distance > 0, "spawn_distance must be positive")
local duel = {}

local function reset()
    if not duel.pickup then
        -- Each profile stores the format version and one digit. A new round keeps the streak.
        local saves = ax.session().starting_saves
        duel.streak = {0, 0}
        for slot = 1, 2 do
            local raw = saves[slot]
            if raw and string.len(raw) == 2 and string.sub(raw, 1, 1) == "1" then
                local wins = string.byte(raw, 2) - string.byte("0")
                if wins >= 1 and wins <= 5 then duel.streak[slot] = wins end
            end
        end
        -- Shift toward the narrower token so the gold wing still fits at distance 69.
        duel.pickup = if ax.random_u16() < 32768 then 80 else 79
    end
    duel.x = {duel.pickup - distance, duel.pickup + distance}
    duel.ticks = {0, 0}
    duel.score = {0, 0}
    duel.winner = nil
end

local function update()
    if duel.release then
        -- A release followed by a press in the same tick can end held.
        if (ax.released(1, move) or ax.released(2, move)) and not ax.held(1, move) and not ax.held(2, move) then
            duel.release = false
        end
        return
    end
    if duel.winner then
        -- Both players must opt in after letting go. Consume the chord.
        if ax.held(1, move) and ax.held(2, move) and (ax.pressed(1, move) or ax.pressed(2, move)) then
            reset()
            duel.release = true
        end
        return
    end

    -- Three held ticks per pixel. Resolve both moves before breaking ties.
    for slot = 1, 2 do
        if ax.held(slot, move) then duel.ticks[slot] += 1 end
        if duel.ticks[slot] == 3 then
            duel.ticks[slot] = 0
            duel.x[slot] += if slot == 1 then 1 else -1
        end
    end
    for slot = 1, 2 do
        if duel.x[slot] == duel.pickup then
            duel.winner = slot
            duel.score[slot] = reward
            duel.release = true
            duel.streak[slot] = math.min(5, duel.streak[slot] + 1)
            ax.save(slot, "1" .. tostring(duel.streak[slot]))
            local loser = 3 - slot
            if duel.streak[loser] > 0 then
                duel.streak[loser] = 0
                ax.clear_save(loser)
            end
            if not duel.reported then
                ax.finish_match({scores = duel.score})
                duel.reported = true
            end
            break
        end
    end
end

local white, black = 4294967295, 255
local colors = {16777215, 4291559679} -- cyan, gold (linear RGBA8)
local digits = {"0", "1", "2"}
local function box(x, y, w, h, color)
    ax.sprite(1, 1, 1, 1, 1, x, y, w, h, color)
end

local function token(slot, x, y)
    box(x-7, y-7, 14, 14, colors[slot])
    if slot == 2 then box(x-11, y-3, 22, 6, colors[slot]) end
    ax.text(1, if slot == 1 then "1" else "2", x-3, y-5, black)
end

local function draw()
    local view = ax.view()
    local s = view.sample
    ax.canvas(160, 128)
    box(0, 0, 160, 128, 33819391)
    for slot = 1, 2 do
        local left = if slot == 1 then 12 else 104
        local y = if slot == 1 then 50 else 78
        local won = s.winner == slot
        if won then box(left-4, 6, 52, 22, white) end
        token(slot, left+9, 17)
        ax.text(1, digits[s.score[slot]+1], left+32, 12, if won then black else white)
        if slot == view.slot then box(left-4, 31, 52, 2, white) end
        for i = 1, s.streak[slot] do
            box(left+1 + (i-1)*9, 36, 6, 3, colors[slot])
        end
        box(if slot == 1 then s.pickup-distance else s.pickup, y-1, distance, 2, 808993791)
        token(slot, s.x[slot], y)
    end
    if not s.winner then
        box(s.pickup-2, 57, 4, 14, white)
        box(s.pickup-5, 59, 10, 10, white)
        box(s.pickup-7, 62, 14, 4, white)
    end
    if s.release or s.winner then
        -- Up arrows: release both. Plus: press together to replay.
        token(1, 54, 107)
        token(2, 106, 107)
        if s.release then
            for x = 54, 106, 52 do
                box(x-1, 89, 2, 9, white)
                box(x-3, 91, 6, 2, white)
                box(x-5, 93, 10, 2, white)
            end
        else
            box(79, 102, 2, 10, white)
            box(75, 106, 10, 2, white)
            -- Return arrow beneath the chord.
            box(88, 115, 2, 6, white)
            box(71, 119, 18, 2, white)
            box(73, 117, 2, 6, white)
            box(75, 115, 2, 10, white)
        end
    end
end

return {sample = duel, init = reset, update = update, draw = draw}
