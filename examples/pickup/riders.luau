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
        ax.mesh(lead.mesh, lead.world, 0x00ffff, "clip-0", a * 0.5)
        ax.mesh(chase.mesh, chase.world, 0xffaa00, "clip-1", b * 0.75)
        ax.mesh(flag.mesh, flag.world, 0xffffff, "clip-0", (a + b) * 0.25)
        ax.mesh(lead.mesh, {1,0,0, 0,1,0, 0,0,1, 0,0.375,0}, 0xff00ff, "clip-2", b * 0.5)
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
