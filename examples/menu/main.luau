--@import ui widgets
local active = {0,0x65cfdaff,0, 0x65cfdaff,0x116699ff,0x65cfdaff, 0,0x154262ff,0}
local idle = {0,0x243954ff,0, 0x243954ff,0x081221ff,0x243954ff, 0,0x02040aff,0}
local function tile(x,y,w,h,tint)
    ax.sprite(1,1,1,1,1,x,y,w,h,tint)
end
local state = {focus=1, selected=1, count=0}
local function layout(selected)
    local rows = {n=0}
    ui.row(rows, 1, '1', 32, 24, 96, 32, 128, 104, selected == 1)
    ui.row(rows, 2, '2', 32, 64, 96, 32, 128, 104, selected == 2)
    return rows
end
return {
    sample=state,
    init=function() assert(not project and not clipboard and not ime and not editor_clock) end,
    update=function()
        local event = if ax.pressed(1,1) then 'Down' elseif ax.pressed(2,1) then 'Enter' else ''
        local choice = ui.update(layout(state.selected), state, event, -1, -1)
        if choice then
            state.selected = choice
            state.count += 1
            if state.count == 1 then ax.finish_match({scores={choice,0}}) end
        end
    end,
    draw=function()
        local s = ax.view("shared").sample
        ax.canvas(160,128)
        local rows = layout(s.selected)
        local focus = ui.resolve(rows, s)
        for i = 1, rows.n do
            local r = rows[i]
            ui.frame(r, if r.selected then active else idle, tile)
            ax.text(2, if i == 1 then "Dash" else "Guard", r[1]+50, r[2]+10, 0xffffffff)
            ax.text(1,r[5],r[1]+10,r[2]+10,if i == focus then 0xffcc33ff else 0xffffffff)
        end
    end,
}
