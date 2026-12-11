-- Host wrapper for the bundled two-slot duel. Each session owns a fresh VM.
local slots, teams = {1, 2}, {1, 2}
local agreed = {player_count=2, mode='pickup-duel', slots=slots, teams=teams, params={spawn_distance=2}}
table.freeze(slots); table.freeze(teams); table.freeze(agreed.params); table.freeze(agreed)
local state = {input={0, 0}}
local frame, updating, first = 0, false, nil
local function integer(v, lo, hi)
    return type(v)=='number' and v>=lo and v<=hi and v==math.floor(v)
end
-- Bounded fixture encoding: kind, player/team scope, presence mask, two values.
-- Winners are a set of IDs; scores/ranks map IDs to i32s/positive places; draw stands alone.
local function finish(p)
    assert(updating and type(p)=='table', 'result requires update and a table')
    local kind, byTeam, v, result = 0, false, nil, nil
    for key, value in next, p do
        if key=='teams' then assert(value==true); byTeam=true
        else
            assert(kind==0, 'one outcome form required')
            if key=='draw' then kind=1 elseif key=='winners' then kind=2
            elseif key=='scores' then kind=3 elseif key=='ranks' then kind=4
            else error('unknown outcome form') end
            v=value
        end
    end
    if kind==1 then
        assert(v==true and not byTeam); result={frame,1,0,0,0,0}
    else
        assert(kind>=2 and type(v)=='table')
        local ids = if byTeam then teams else slots
        local values, mask, count = {}, 0, 0
        for k, val in next, v do
            count+=1; assert(count<=2 and integer(k,1,2))
            local id=if kind==2 then val else k
            assert((id==ids[1] or id==ids[2]) and values[id]==nil, 'unknown or duplicate participant')
            if kind==2 then values[id]=1
            else
                assert(integer(val,if kind==4 then 1 else -2147483648,if kind==4 then 2 else 2147483647))
                values[id]=val
            end
            mask+=if id==1 then 1 else 2
        end
        assert(count>0); result={frame,kind,if byTeam then 1 else 0,mask,values[1] or 0,values[2] or 0}
    end
    if first==nil then first=result end
end
local function load_cart(ax, fixture_session, fixture, random_u16)
    -- CART_BODY
end
local cart=load_cart({finish_match=finish},agreed,state,function() return math.random(0,65535) end)
for _, name in {"init", "update", "draw"} do
    assert(type(cart) == "table" and type(cart[name]) == "function", "missing or non-callable callback: " .. name)
end
function init(seed) math.randomseed(seed); cart.init() end
function update(packed)
    state.input[1]=math.floor(packed/256)-128; state.input[2]=packed%256-128
    updating=true; cart.update(); updating=false; frame+=1
end
function observe()
    local d=state.duel
    return d.pickup,d.x[1],d.x[2],d.score[1],d.score[2],frame,0,0
end
function candidate()
    if first then return first[1],first[2],first[3],first[4],first[5],first[6] end
    return -1,0,0,0,0,0
end
