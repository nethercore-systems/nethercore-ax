-- Private, compiled-in fixture. No save/load hooks and no native body handle.
local position, collider, velocity, frames, inits, sample
local function advance(v) velocity += v end
local function speed() return velocity end

function init(seed)
    inits = (inits or 0) + 1
    math.randomseed(seed)
    position = { x = 4 }
    collider = { transform = position }
    position.owner = collider
    velocity, frames, sample = 0, 0, 0
end

function update(input)
    advance(input)
    collider.transform.x += speed()
    sample = math.random(0, 65535)
    frames += 1
    -- Allocate live and transient tables across the fixed collection boundary.
    local scratch = {}
    for i = 1, 48 do scratch[i] = { value = position.x + i } end
    collider.last = scratch[48]
end

function observe()
    return position.x, collider.transform.x, speed(), frames, inits, sample,
        if collider.transform == position and position.owner == collider then 1 else 0,
        if collider.last then collider.last.value else 0
end
