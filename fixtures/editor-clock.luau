-- Trusted headless Editor fixture; not a cartridge or public event API.
local order = 0
local started = editor_clock()
return function(event, held)
    order += 1
    assert(editor_clock() >= started)
    if order == 1 then assert(event == "press" and held)
    elseif order == 2 then assert(event == "blur" and not held)
    else assert(order == 3 and event == "redraw" and not held) end
end
