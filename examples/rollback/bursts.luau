-- One simulation heap. Each pair plays the unmodified #6 pickup duel.
local function pair(fixture)
    local fixture_session = {player_count=2, mode="pickup-duel", params={spawn_distance=2}}
    local function random_u16() return math.random(0,65535) end
    -- DUEL_CART
end
local carts, states, tick, pad, latest = {}, {}, 0, nil, 0
function init(seed)
    math.randomseed(seed)
    for i=1,PAIR_COUNT do
        local s={input={0,0}}; states[i]=s; carts[i]=pair(s); carts[i].init()
    end
    pad=buffer.create(PAD_BYTES)
end
function update(packed)
    tick+=1
    for i=1,PAIR_COUNT do
        for j=1,2 do states[i].input[j]=packed%3-1; packed=math.floor(packed/3) end
        carts[i].update()
    end
    local p=(tick*997)%PAD_BYTES
    latest=(buffer.readu8(pad,p)+1)%256; buffer.writeu8(pad,p,latest)
end
function observe()
    local d=states[1].duel
    return d.pickup,d.x[1],d.x[2],d.score[1],d.score[2],tick,latest,0
end
function pair_state(i)
    local d=states[i].duel
    return d.pickup,d.x[1],d.x[2],d.score[1],d.score[2]
end
