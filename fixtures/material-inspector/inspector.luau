-- Trusted authoring app. Everything here is transient, including the selected field.
local defaults = {0.58, 0.26, 0.09, 0.25, 0.50}
local names = {"Red", "Green", "Blue", "Roughness", "Metallic"}
local values, selected, yaw, pitch, sun, elevation, lit, drag, lastX, lastY
local function reset()
    values = table.clone(defaults)
    selected, yaw, pitch, sun, elevation, lit, drag = 4, 0, 0.10, -0.55, 0.65, true, nil
end
reset()
local function direction(a, b)
    return {math.sin(a)*math.cos(b), math.sin(b), math.cos(a)*math.cos(b)}
end
local function state()
    return defaults, values, direction(yaw, pitch), direction(sun, elevation), lit
end
local function orbit(dx,dy) yaw += dx; pitch = math.clamp(pitch+dy,-1.35,1.35) end
local function light(dx,dy) sun += dx; elevation = math.clamp(elevation+dy,-1.5,1.5) end
local function slide(x)
    values[selected] = math.clamp((x - (12+(selected-1)*126))/110, 0, 1)
end
local function input(key,x,y)
    if key == "reset" then reset()
    elseif key == "mode" then lit = not lit
    elseif key == "next" then selected = selected % 5 + 1
    elseif key == "prev" then selected = (selected + 3) % 5 + 1
    elseif key == "less" or key == "more" then values[selected] = math.clamp(values[selected] + (if key == "more" then 0.05 else -0.05),0,1)
    elseif key == "orbit" then orbit(x,y)
    elseif key == "light" then light(x,y)
    elseif key == "up" then drag = nil
    elseif key == "left" or key == "right" then
        if y < 0 then drag = if key == "left" then "orbit" else "light"
        elseif key == "left" and y >= 38 and y < 83 and x >= 12 and x < 628 then
            selected = math.clamp(math.floor((x-12)/126)+1,1,5); slide(x); drag = "slide"
        elseif key == "left" and y >= 6 and y < 29 then
            if x >= 554 and x < 631 then reset() elseif x >= 433 and x < 549 then lit = not lit end
        end
        lastX,lastY = x,y
    elseif key == "move" and drag then
        if drag == "slide" then slide(x)
        elseif drag == "orbit" then orbit((lastX-x)*0.009,(y-lastY)*0.009)
        else light((x-lastX)*0.012,(lastY-y)*0.012) end
        lastX,lastY = x,y
    end
end
local function paint(rect,text)
    local ink, dim, accent = 0xe6edf4, 0xaab8c9, 0x72dac9
    rect(0,0,640,120,0x18212d)
    text(12,13,"AX / MATERIAL LAB",ink); text(166,13,"A: REFERENCE  |  B: EDIT",dim)
    rect(433,6,116,22,0x314253); text(441,13,if lit then "GGX / LIT [U]" else "UNLIT     [U]",ink)
    rect(554,6,77,22,0x314253); text(557,13,"Reset [R]",ink)
    for i=1,5 do
        local x = 12+(i-1)*126
        local color = if i==selected then accent else dim
        text(x,39,names[i],color); text(x,53,string.format("%.2f",values[i]),ink)
        rect(x,70,110,5,0x3b4b5e); rect(x,70,math.floor(values[i]*110),5,color)
        rect(x+math.floor(values[i]*107),67,3,11,ink)
    end
    text(12,92,"Drag scene: orbit   Right-drag: light   Tab: field   Arrows: adjust",dim)
    text(12,106,"WASD: orbit   IJKL: light   RGB: linear base color",dim)
end
return {input=input, state=state, paint=paint}
