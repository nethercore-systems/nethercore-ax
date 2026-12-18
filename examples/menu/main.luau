--@import ui widgets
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
            ax.sprite(1,1,1,1,1,r[1],r[2],r[3],r[4],if r.selected then 0x116699ff else r[6])
            ax.text(1,r[5],r[1]+10,r[2]+10,if i == focus then 0xffcc33ff else 0xffffffff)
        end
    end,
}
