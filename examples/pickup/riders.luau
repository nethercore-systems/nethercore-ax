-- Race to the gate. In Flight the two kites also signal progress by pose.
local race = {steps = {0, 0}}
local finish = ax.session().params.spawn_distance * 3
local function update()
    if race.winner then return end
    for seat = 1, 2 do
        if ax.held(seat, 1) then race.steps[seat] += 1 end
        if race.steps[seat] == finish and not race.winner then race.winner = seat end
    end
    if race.winner then ax.finish_match({scores = if race.winner == 1 then {1, 0} else {0, 1}}) end
end

local function draw()
    local s = ax.view("shared").sample
    local a, b = s.steps[1] / finish, s.steps[2] / finish
    local lead = ax.record("lead")
    if lead then
        local chase, flag = ax.record("chase"), ax.record("flag")
        -- Copy clips.bindings from ax-devkit inspect rom. Each rig has its own Rise.
        local rise = "@f0ab3e5df792f9ab91f5e07bbed848dc"
        local dive = "@f6a56efa4b5f6a20ecd20b5d04b217d7"
        local dash = "@52b5982dd81f45832b435642fa69741c"
        local wingRise = "@9364cc35d6447296a7888eda9600f6cd"
        ax.mesh(lead.mesh, lead.world, 0x00ffff, rise, a * 0.5)
        ax.mesh(chase.mesh, chase.world, 0xffaa00, dive, b * 0.75)
        ax.mesh(flag.mesh, flag.world, 0xffffff, wingRise, (a + b) * 0.25)
        ax.mesh(lead.mesh, {1,0,0, 0,1,0, 0,0,1, 0,0.375,0}, 0xff00ff, dash, b * 0.5)
    end
    ax.canvas(160, 128)
    for seat = 1, 2 do
        local y = if seat == 1 then 8 else 104
        local x = 8 + (120 * s.steps[seat]) // finish
        ax.sprite(17, (seat-1)*8, 0, 8, 8, x, y, 16, 16, 0xffffffff, {8, y, 140, y+16})
        ax.text(1, if s.winner == seat then "1" else "0", 146, y+2, 0xffffffff)
    end
end
return {sample = race, init = function() end, update = update, draw = draw}
