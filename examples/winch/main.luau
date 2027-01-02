-- Winch. Drop your crate when the carriage crosses the white line.
local state = {tick = 0, drops = {0, 0}, score = {0, 0}}
local targets = {200, 260}
-- Workshop edits these bounded fields on the studio marker record.
local studio = ax.record("studio").properties
local ambient, directional, point, spot = studio.ambient, studio.directional, studio.point, studio.spot

local function update()
    if state.tick == 440 then return end
    state.tick += 1
    for seat, target in ipairs(targets) do
        if state.drops[seat] == 0 and ax.pressed(seat, 1) then
            state.drops[seat] = state.tick
            state.score[seat] = math.max(0, 100 - math.abs(state.tick - target))
        end
    end
    if state.tick == 440 then ax.finish_match({scores = state.score}) end
end

local colors = {0x32efff, 0xff9950}

-- Keep the signal on the moving hook even after the cargo drops.
local rig = ax.nodes("crane")
local lamp = rig.index.Lamp
assert(rig[lamp].parent == rig.index.Lower, "Parent the Lamp socket to Lower")

local function bar(x, y, w, h, rgba)
    ax.sprite(1, 1, 1, 1, 1, x, y, w, h, rgba)
end

local function draw()
    local v = ax.view("shared")
    local s = v.sample
    ax.camera("orthographic", {2,5,11}, {0,1.4,0}, math.max(5.2, 8.4 / v.aspect), 0.1, 40)
    -- Skylight keeps the underside visible as the carriers swing.
    ax.light("ambient", {color = 0xadc9ff, intensity = ambient})
    ax.light("directional", {toward = {3,4,4}, intensity = directional})
    ax.canvas(320, 180)
    for seat, target in ipairs(targets) do
        local stand = ax.record(if seat == 1 then "left" else "right")
        local carrying = s.drops[seat] == 0
        local time = if carrying then s.tick else s.drops[seat]
        local offset = time - target
        local sweep = math.clamp(0.5 + offset / 360, 0, 1)
        local color = colors[seat]
        local pose = ax.model(stand.mesh, stand.world, {
            materials = {Ivory = {tint = color}},
            clips = {
                SwingMotion = sweep, ReachMotion = 1 - math.abs(2 * sweep - 1),
                LowerMotion = math.clamp(1 - math.abs(offset) / 100, 0, 1),
                ReelMotion = (time % 45) / 45,
            },
            nodes = {Freight = {visible = carrying}},
        })
        local p = pose[lamp]
        -- Light the cargo during the high-score window. A good drop leaves a
        -- brief flash on the hook, starting on the corrected press.
        if carrying and math.abs(offset) <= 12 then
            ax.light("spot", {
                position = {p[10], p[11], p[12]+0.38}, direction = {0,-1,-0.6},
                color = color, intensity = spot, range = 0.95, inner = 0.25, outer = 0.72,
            })
        elseif not carrying and s.score[seat] >= 88 and s.tick - time < 24 then
            ax.light("point", {
                position = {p[10], p[11]+0.1, p[12]}, color = color,
                intensity = point * (1 - (s.tick-time)/24), range = 0.65,
            })
        end
        ax.mesh("lamp", {0.11,0,0, 0,0.11,0, 0,0,0.11, p[10],p[11],p[12]}, color)

        local x = if seat == 1 then 80 else 240
        bar(x-61, 148, 122, 8, 0x0b1725ff)
        bar(x-1, 146, 2, 12, 0xffffffff)
        bar(x-60+math.floor(sweep*120)-2, 148, 4, 8, color*256+255)
        local key = "P" .. seat
        if ax.is_local(seat) then
            key ..= if seat == v.local_slots[1] then " SPACE" else " RMB"
        end
        ax.text(2, key, x - 4 * key:len(), 162, color*256+255)
    end
    local label = "DROP ON WHITE"
    if s.tick == 440 then
        local left, right = s.score[1], s.score[2]
        local winner = if left == right then "DRAW" elseif left > right then "P1 WINS" else "P2 WINS"
        label = string.format("%d   %s   %d", left, winner, right)
    end
    ax.text(2, label, 160 - 4 * label:len(), 8, 0xffffffff)
end

return {sample = state, init = function() end, update = update, draw = draw}
