-- Winch. Drop your crate when the carriage crosses the white line.
local state = {tick = 0, drops = {0, 0}, score = {0, 0}}
local target = {200, 260}

local function update()
    if state.tick == 440 then return end
    state.tick += 1
    for seat = 1, 2 do
        if state.drops[seat] == 0 and ax.pressed(seat, 1) then
            state.drops[seat] = state.tick
            state.score[seat] = math.max(0, 100 - math.abs(state.tick - target[seat]))
        end
    end
    if state.tick == 440 then ax.finish_match({scores = state.score}) end
end

-- From models.assets.crane.clips in ax-devkit inspect rom.
local swing = "@c9f744afeb6ba1bf959341f65687f4fa"
local reach = "@44e97f3dacfb642e4f60f1d4e68ce693"
local lower = "@18c1cd74cad1349a1d1a05efc6b1f2bf"
local reel = "@a7f5abf31e3e7fea661b7b25f82087a4"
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
    ax.light("ambient", {color = 0xadc9ff, intensity = 0.18})
    ax.light("directional", {toward = {3,4,4}, intensity = 3.9})
    ax.canvas(320, 180)
    for seat = 1, 2 do
        local stand = ax.record(if seat == 1 then "left" else "right")
        local carrying = s.drops[seat] == 0
        local time = if carrying then s.tick else s.drops[seat]
        local offset = time - target[seat]
        local sweep = math.clamp(0.5 + offset / 360, 0, 1)
        local pose = ax.model(stand.mesh, stand.world, {
            clips = {
                [swing] = sweep, [reach] = 1 - math.abs(2 * sweep - 1),
                [lower] = math.clamp(1 - math.abs(offset) / 100, 0, 1),
                [reel] = (time % 45) / 45,
            },
            nodes = {Freight = {visible = carrying}},
        })
        local p = pose[lamp]
        local color = colors[seat]
        ax.mesh("lamp", {0.11,0,0, 0,0.11,0, 0,0,0.11, p[10],p[11],p[12]}, color)

        local x = if seat == 1 then 80 else 240
        bar(x-61, 148, 122, 8, 0x0b1725ff)
        bar(x-1, 146, 2, 12, 0xffffffff)
        bar(x-60+math.floor(sweep*120)-2, 148, 4, 8, color*256+255)
        local key = if seat == 1 then "P1 SPACE" else "P2 RMB"
        ax.text(2, key, x-(if seat == 1 then 32 else 24), 162, color*256+255)
    end
    local label = "DROP ON WHITE"
    if s.tick == 440 then
        label = if s.score[1] == s.score[2] then "DRAW" elseif s.score[1] > s.score[2] then "P1 WINS" else "P2 WINS"
    end
    ax.text(2, label, if s.tick < 440 then 108 elseif label == "DRAW" then 144 else 132, 8, 0xffffffff)
end

return {sample = state, init = function() end, update = update, draw = draw}
