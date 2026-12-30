-- Alternate entry for examples/pickup. Two held bits per turn form a decimal history.
local session = ax.session()
local state = {turn = 0, total = 0}
local alias = state
local initialized, carry, random = false, 0, 0
local function add(bits)
    alias.total = carry * 10 + bits
    carry = state.total
    error(alias)
end
local function finish()
    ax.finish_match({scores = {carry, random}})
end

-- Distinguish types without tostring, and classify NaN rather than its payload.
local values = {nil, false, true, '1', 1, 0, -0.0, 1/0, -1/0, 0/0, 0.5}
local function tag(v)
    if v == nil then return 1 end
    if v == false then return 2 end
    if v == true then return 3 end
    if v == '1' then return 4 end
    if v == 1 then return 5 end
    if v == 0 then return if 1/v > 0 then 6 else 7 end
    if v == 1/0 then return 8 end
    if v == -1/0 then return 9 end
    if v ~= v then return 10 end
    assert(v == 0.5)
    return 11
end

return {
    sample = state,
    init = function()
        assert(not initialized and session.slots[2] == 2 and session.params.spawn_distance == 2)
        initialized = true
        random = ax.random_u16()
    end,
    update = function()
        assert(initialized and alias == state and carry == state.total)
        assert(rawequal(alias, state) and type(rawget(state, "turn")) == "number")
        state.turn += 1
        local a, b = ax.input(1).buttons.held[1], ax.input(2).buttons.held[1]
        if state.turn == 2 and b == 0 then
            local params = session.params
            params.spawn_distance = 9
        end
        local mask = bit32.bor(a, bit32.lshift(b, 1))
        assert(mask == a + 2*b and math.isfinite(mask))
        local heading = math.atan2(-1, 1) + (mask % 2) * math.pi / 2
        assert(heading == math.lerp(-math.pi / 4, math.pi / 4, mask % 2))
        assert(math.map(mask, 0, 3, 0, 5) == mask * 5 / 3)
        assert(math.fmod(-mask, 2) == -(mask % 2))
        assert(math.sin(heading) == (2 * (mask % 2) - 1) * 0.7071067811865475)
        state.heading = heading
        -- Catching an error preserves this tick's writes. A correction restores both.
        local ok, changed = pcall(add, math.clamp(mask, 0, 3))
        assert(not ok and changed == state)
        -- Neither object key is a slot. Their hash order must not decide
        -- which value Game sees rejected first, even on a corrected tick.
        local bad = {winners = {[{}] = 0, [{}] = 1}}
        local accepted, reason = pcall(ax.finish_match, bad)
        assert(not accepted and string.find(reason, "invalid winner list index", 1, true))
        -- Neither object key is a slot. Their hash order must not decide
        -- which value Game sees rejected first, even on a corrected tick.
        local bad = {winners = {[{}] = 0, [{}] = 1}}
        local accepted, reason = pcall(ax.finish_match, bad)
        assert(not accepted and string.find(reason, "invalid winner list index", 1, true))
        -- Each form consumes one word and gives the same inclusive range.
        random += if state.turn == 1 then math.random(65536) - 1
            elseif state.turn == 2 then math.random(0,65535) else ax.random_u16()
        if state.turn == 2 and a == 1 then
            local scratch = {}
            for i = 1,64 do scratch[i] = {carry, i} end
            finish()
        elseif state.turn == 3 then
            finish()
        elseif state.turn == 4 and carry == 3203 then
            state.bonus = random
        end
    end,
    draw = function()
        local s = ax.view().sample
        if s.heading then
            assert(math.cos(s.heading) == 0.7071067811865476)
            assert(math.sin(s.heading) == (2 * (s.total % 2) - 1) * 0.7071067811865475)
        end
        ax.rect(s.turn, s.total, 1, 1, random)
        ax.rect(s.bonus or -1, ax.random_u16(), 1, 1, carry)
        for i = 1,11 do ax.rect(i, tag(values[i]), 1, 1, 0) end
        ax.mesh(s.total / 4, -0.0, 0, {base = random, roughness = 0.5})
        ax.canvas(320, 180)
        ax.sprite(1, 1, 1, 1, 1, s.turn, 8, 16, 16, 4294967295)
        ax.text(1, 'A\000\195\169', 8, 8, 255)
        assert(math.random() >= 0 and math.random(7) <= 7)
        -- Both this shared upvalue write and the random draw must be discarded.
        carry += 1
    end,
}
