-- Cue Desk. The beat follows the Game clock even with sound disabled.
-- Title Screen and the coin sound by Juhani Junkala (CC0).
local length = 542119 -- 16 beats in trimmed 48 kHz frames
local finish = 1525  -- let two more beats play across the loop
local s = {tick = -1, round = 1, score = {0, 0}, beat = {-1, -1}, hit = {-20, -20}}

local function update()
    if s.tick == finish then
        if not (ax.pressed(1, 1) or ax.pressed(2, 1)) then return end
        s.round += 1
        s.tick = -1
        s.score, s.beat, s.hit = {0, 0}, {-1, -1}, {-20, -20}
    end
    s.tick += 1
    if s.tick == 0 then
        ax.music(1, "title", {gain=0.45})
        return
    end
    if s.tick == finish then
        ax.stop_music(1)
        if s.round == 1 then ax.finish_match({scores=s.score}) end
        return
    end
    -- Change level on the surviving track just after it wraps.
    if s.tick == 1356 then ax.music(1, "title", {gain=0.22, fade=4800}) end

    local phase = s.tick * 400 * 16
    local beat = (phase + length // 2) // length
    if beat == 0 or math.abs(phase - beat * length) > 8 * 400 * 16 then return end
    for slot = 1, 2 do
        if ax.pressed(slot, 1) and s.beat[slot] ~= beat then
            s.beat[slot], s.hit[slot] = beat, s.tick
            s.score[slot] += 1
            ax.sound(10 + slot, "coin", {
                gain=0.20, pitch=if slot == 1 then 1 else 1.5,
                pan=if slot == 1 then -0.65 else 0.65,
            })
        end
    end
end

local white, ink = 0xeaf4ffff, 0x03050bff
local function box(x, y, w, h, color, clip)
    ax.sprite(1, 1,1,1,1, x,y,w,h, color,clip)
end

local function draw()
    local v = ax.view("shared")
    local state = v.sample
    local tick = math.max(0, state.tick)
    local done = tick == finish
    local pulse = tick * 400 * 16 / length
    local center = math.floor(pulse)
    ax.canvas(320,180)
    box(0,0,320,180,ink)
    ax.text(2, "CUE DESK",16,14,white)
    ax.text(2, if done then "REMATCH" else "TITLE  /  85", if done then 248 else 208,14,0x8296affe)
    for i=1,18 do
        box(16+(i-1)*16,31,13,3,if i <= center then white else 0x172333ff)
    end
    for slot=1,2 do
        local y = 47 + (slot-1)*51
        local color = if slot == 1 then 0x10ccbcff else 0xff5834ff
        local lit = tick-state.hit[slot] < 13
        box(16,y,288,42,0x0c1120ff)
        box(16,y,62,42,if lit then white else color)
        ax.text(2,if slot == 1 then "P1" else "P2",24,y+10,ink)
        if ax.is_local(slot) then
            local label = ax.binding(slot, "tap") or "Tap"
            if string.len(label) > 18 then label = string.sub(label,1,15) .. "..." end
            box(16,y+26,16+string.len(label)*8,16,if lit then white else color)
            ax.text(2,label,24,y+30,ink)
        end
        box(176,y+3,16,36,if lit then color else 0x28384aff)
        box(183,y+3,2,36,white)
        local lane = {86,y,264,y+42}
        for i=math.max(1,center-1),math.min(18,center+2) do
            local x = 184 + math.floor((i-pulse)*82)
            box(x-5,y+16,10,10,if i == state.beat[slot] then white else color,lane)
        end
        ax.text(2,""..state.score[slot],276,y+17,white)
    end
    local message = "TAP AS THE SQUARE CROSSES WHITE"
    if done then
        local win = if state.score[1] == state.score[2] then "DRAW" elseif state.score[1] > state.score[2] then "P1 WINS" else "P2 WINS"
        message = win .. "  /  TAP TO PLAY AGAIN"
    end
    ax.text(2,message,16,155,white)
end

return {sample=s, init=function() end, update=update, draw=draw}
