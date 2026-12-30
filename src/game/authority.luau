local function integer(v, lo, hi)
    return type(v) == "number" and v >= lo and v <= hi and v == math.floor(v)
end

-- Luau 748 converts words through a signed 64-bit cast and positions through
-- a signed int. Check the cast domain before calling the original functions.
-- In particular, an INT_MIN displacement can be negated by the shift helpers.
local function word(v, message)
    assert(type(v) == "number" and v >= -0x8000000000000000 and v < 0x8000000000000000, message)
    return v
end

-- Luau also formats object addresses. Keep its scalar conversion, including
-- the same number spelling used by concatenation.
local function printable(v)
    local kind = type(v)
    return kind == "string" or kind == "number" or kind == "boolean" or kind == "nil"
end

local function scalar_text(...)
    assert(printable(...), "tostring expects a number, string, boolean or nil")
    return tostring(...)
end

local function format(pattern, ...)
    assert(type(pattern) == "string", "string.format expects a format string")
    local values, i = {...}, 0
    -- Visit each conversion once. Luau checks widths and precision, formats
    -- the arguments and preserves literal bytes, including embedded NUL.
    for form, code in string.gmatch(pattern, "%%([-+ #.0-9]*)(.?)") do
        if code == "%" and form == "" then continue end
        i += 1
        local v = values[i]
        if code == "*" then
            assert(form == "" and printable(v), "string.format %* expects a scalar")
        elseif code == "d" or code == "i" then
            assert(not string.find(form, "#", 1, true), "string.format cannot use # with %d or %i")
            word(v, "string.format %d and %i expect a number in the signed 64-bit range")
        elseif code == "o" or code == "u" or code == "x" or code == "X" then
            assert(not string.find(form, if code == "u" then "[+ #]" else "[+ ]"),
                "string.format cannot use these flags with an unsigned number")
            assert(type(v) == "number" and v >= -0x8000000000000000 and v < 18446744073709551616,
                "string.format unsigned conversions expect a number from -2^63 up to but excluding 2^64")
        elseif code == "s" or code == "c" then
            assert(not string.find(form, "[+ #]") and not string.find(form, "^%-*0"),
                "string.format accepts only the - flag for %s and %c")
            if code == "c" then
                assert(not string.find(form, ".", 1, true), "string.format %c cannot use precision")
                assert(type(v) == "number" and v >= -2147483648 and v < 2147483648,
                    "string.format %c expects a number in the signed 32-bit range")
            end
        elseif code ~= "q" then
            error("string.format supports integers, characters, strings and %* for scalars")
        end
    end
    return string.format(pattern, ...)
end

-- Open endpoints include fractions that truncate to a signed int.
local INT_LO, INT_HI = -2147483649, 2147483648
local MAX_F32 = 3.4028234663852886e38
local function slice(op, scan)
    return function(s, first, last)
        if scan then scan(0, s, first, last) end
        -- A missing endpoint uses Luau's default. A failed conversion must not.
        local i = if first == nil then nil else tonumber(first)
        local j = if last == nil then nil else tonumber(last)
        if (first == nil or i and i > INT_LO and i < INT_HI)
            and (last == nil or j and j > INT_LO and j < INT_HI) then
            return op(s, i, j)
        end
        error("expected a signed 32-bit string index")
    end
end

-- A 0xff lead with seven continuations would shift a 32-bit word by 35
-- in Luau 748. Leave invalid indices and all other decoding to Luau.
local function decode(s, first, last, points)
    local bad = type(s) == "string" and string.find(s, "\255", first, true)
    if bad then
        local stop = math.modf(last or (if points then first or 1 else -1))
        if stop < 0 then stop += #s + 1 end
        if bad <= stop and stop <= #s then
            if points then error("invalid UTF-8 code") end
            -- Keep the first error position even for a clipped scalar.
            local _, earlier = utf8.len(s, first, bad - 1)
            return nil, earlier or bad
        end
    end
    if points then return utf8.codepoint(s, first, last) end
    return utf8.len(s, first, last)
end

local function signed(v)
    local n = tonumber(v)
    assert(n and n > INT_LO and n < INT_HI, "expected a signed 32-bit number")
    return n
end

-- Buffer storage belongs to the VM. Luau checks the actual extent, but
-- converts offsets to signed indices first and does not poll on bulk copies.
local function buffers(charge)
    local function index(v)
        if type(v) == "string" then
            charge(0, v)
            v = tonumber(v)
        end
        assert(v and v > -1 and v < INT_HI, "expected a nonnegative buffer index or size")
        return v
    end

    local function size(count)
        local n = index(count)
        charge(n)
        return n
    end

    local function span(bytes, first, count)
        -- Optional lengths use the truncated offset, including for a
        -- zero-byte transfer exactly at the end of a buffer.
        if count ~= nil then return size(count) end
        local n = buffer.len(bytes) - math.modf(first)
        charge(n)
        return n
    end

    local function value(v)
        if type(v) == "string" then charge(0, v) end
        return word(tonumber(v), "expected a buffer word in the signed 64-bit range")
    end

    local function read(op)
        return function(b, i) return op(b, index(i)) end
    end

    local function write(op)
        return function(b, i, v) return op(b, index(i), value(v)) end
    end

    local function float(op, single)
        return function(b, i, v)
            if type(v) == "string" then charge(0, v) end
            local n = tonumber(v)
            assert(n and math.isfinite(n) and (not single or math.abs(n) <= MAX_F32),
                "expected a finite value in range for this buffer field")
            return op(b, index(i), n)
        end
    end

    return table.freeze({
        len = buffer.len,
        create = function(n) return buffer.create(size(n)) end,
        fromstring = function(s)
            charge(2 * string.len(s)) -- native zeroing, then copy
            return buffer.fromstring(s)
        end,
        tostring = function(b)
            charge(buffer.len(b))
            return buffer.tostring(b)
        end,
        readi8 = read(buffer.readi8), readu8 = read(buffer.readu8),
        readi16 = read(buffer.readi16), readu16 = read(buffer.readu16),
        readi32 = read(buffer.readi32), readu32 = read(buffer.readu32),
        readf32 = read(buffer.readf32), readf64 = read(buffer.readf64),
        writei8 = write(buffer.writei8), writeu8 = write(buffer.writeu8),
        writei16 = write(buffer.writei16), writeu16 = write(buffer.writeu16),
        writei32 = write(buffer.writei32), writeu32 = write(buffer.writeu32),
        writef32 = float(buffer.writef32, true), writef64 = float(buffer.writef64, false),
        readbits = function(b, bit, width) return buffer.readbits(b, index(bit), index(width)) end,
        writebits = function(b, bit, width, v) return buffer.writebits(b, index(bit), index(width), value(v)) end,
        readstring = function(b, i, n) return buffer.readstring(b, index(i), size(n)) end,
        writestring = function(b, i, s, n)
            local count = size(if n == nil then string.len(s) else n)
            return buffer.writestring(b, index(i), s, count)
        end,
        copy = function(to, i, from, j, n)
            local first = if j == nil then 0 else index(j)
            return buffer.copy(to, index(i), from, first, span(from, first, n))
        end,
        fill = function(b, i, v, n)
            local first = index(i)
            return buffer.fill(b, first, value(v), span(b, first, n))
        end,
    })
end

local function unary(op)
    return function(v) return op(word(v)) end
end

local function shift(op)
    return function(v, n)
        assert(type(n) == "number" and n > -2147483648 and n < 2147483648)
        return op(word(v), n)
    end
end

local function reduce(op)
    return function(...)
        local n = select("#", ...)
        if n == 2 then
            local a, b = ...
            return op(word(a), word(b))
        end
        local args = {...}
        for i = 1, n do word(args[i]) end
        return op(...)
    end
end

local function field(start, width)
    -- Prevent signed overflow in fieldargs' start + width. Upstream still
    -- checks the truncated field, width, and their sum against the word size.
    assert(type(start) == "number" and start > -1 and start < 32)
    assert(width == nil or (type(width) == "number" and width >= 1 and width < 33))
end

local bits = table.freeze({
    band = reduce(bit32.band), bor = reduce(bit32.bor), bxor = reduce(bit32.bxor), btest = reduce(bit32.btest),
    bnot = unary(bit32.bnot), byteswap = unary(bit32.byteswap),
    countlz = unary(bit32.countlz), countrz = unary(bit32.countrz),
    lrotate = shift(bit32.lrotate), rrotate = shift(bit32.rrotate),
    lshift = shift(bit32.lshift), rshift = shift(bit32.rshift), arshift = shift(bit32.arshift),
    extract = function(v, start, width)
        field(start, width)
        return bit32.extract(word(v), start, width)
    end,
    replace = function(v, value, start, width)
        field(start, width)
        return bit32.replace(word(v), word(value), start, width)
    end,
})

-- Luau 748's sparse border depends on the table layout. Probe the same
-- integer keys on every peer. A dense list has exactly one possible answer.
local listLimit = 2147483648
local function count(t)
    if type(t) ~= "table" then error("expected a list") end
    if t[1] == nil then return 0 end
    local lo, hi = 1, 2
    while t[hi] ~= nil do
        if hi == listLimit then error("list index overflow") end
        lo, hi = hi, 2 * hi
    end
    while hi - lo > 1 do
        local m = (lo + hi) // 2
        if t[m] == nil then hi = m else lo = m end
    end
    return lo
end

local function position(i)
    assert(type(i) == "number" and i >= -listLimit and i < listLimit and i % 1 == 0,
        "expected a 32-bit integer position")
    return i
end

-- Shift in overlap order with a metered loop for every 32 references.
local function insert(t, ...)
    local n = count(t)
    local args = select("#", ...)
    local i, value = ...
    if args == 1 then
        i, value = n + 1, i
    elseif args == 2 then
        position(i)
    else
        error("expected a value or a position and value")
    end
    if n + 1 == listLimit and i >= 1 then error("list index overflow") end
    if i >= 1 and i <= n then
        t[n + 1] = t[n]
        for last = n - 1, i, -32 do
            local first = math.max(i, last - 31)
            table.move(t, first, last, first + 1)
        end
    end
    t[i] = value
end

local function remove(t, i)
    local n = count(t)
    i = if i == nil then n else position(i)
    if i < 1 or i > n then return end
    local value = t[i]
    for first = i + 1, n, 32 do
        table.move(t, first, math.min(n, first + 31), first - 1)
    end
    t[n] = nil
    return value
end

local function lists(scan)
    -- Like string slices, accept Luau's numeric strings and truncate toward
    -- zero, but check the signed conversion before entering the native call.
    local function index(v)
        if type(v) == "string" then scan(0, v) end
        local i = tonumber(v)
        assert(i and i > INT_LO and i < INT_HI, "expected a signed 32-bit table index")
        return (math.modf(i))
    end

    -- Shifts above move 32 entries per loop. Use the same unit here.
    local function create(size, value)
        size = index(size)
        if size > 0 then scan(2 * size) end
        return table.create(size, value)
    end

    local function move(t, first, last, to, target)
        first, last, to = index(first), index(last), index(to)
        if first <= last then scan(2 * (last - first + 1)) end
        return table.move(t, first, last, to, target)
    end

    local function range(t, first, last)
        return if first == nil then 1 else index(first), if last == nil then count(t) else index(last)
    end

    -- Luau registers two distinct closures for the two spellings.
    local function expand(op)
        return function(t, first, last)
            first, last = range(t, first, last)
            if first <= last then scan(2 * (last - first + 1)) end
            return op(t, first, last)
        end
    end

    local function concat(t, sep, first, last)
        first, last = range(t, first, last)
        -- Luau 748 subtracts one from the signed index in addfield.
        assert(first > -listLimit, "table.concat index underflow")
        local bytes = 0
        if sep ~= nil and last > first then
            bytes = (last - first) * (if type(sep) == "string" then #sep else 48)
        end
        for i = first, last do
            local v = t[i]
            if type(v) == "string" then bytes += #v
            elseif type(v) == "number" then bytes += 48
            else break end -- let Luau diagnose the first invalid field
        end
        scan(bytes)
        return table.concat(t, sep, first, last)
    end

    local function find(t, ...)
        local value, start = ...
        assert(select("#", ...) > 0, "expected a value to find")
        local first = if start == nil then 1 else index(start)
        assert(first >= 1, "index out of range")
        -- Native find stops at the first hole or match. Probe an upper
        -- bound without assuming the search starts at the list's first key.
        local n = 1
        while true do
            local v = t[first + n - 1]
            if v == nil or v == value then break end
            if first + n == listLimit then
                -- A skipped hole or match would stop native find before
                -- its signed cursor overflows. Check those keys in order.
                for i = first, listLimit - 2 do
                    local item = t[i]
                    if item == nil or item == value then return table.find(t, value, first) end
                end
                error("list index overflow")
            end
            n = math.min(2 * n, listLimit - first)
        end
        scan(2 * n)
        return table.find(t, value, first)
    end

    local function sort(t, less)
        assert(not table.isfrozen(t), "cannot sort a frozen table")
        assert(less == nil or type(less) == "function", "expected a comparison function")
        -- Native sort uses its own sparse border and keeps swapping even
        -- if a callback freezes the destination. Sort a dense snapshot.
        local n = count(t)
        if n < 2 then return end
        local items = create(n)
        for i = 1, n do
            local v = t[i]
            if v == nil then error("table.sort expects a dense list") end
            items[i] = v
        end
        table.sort(items, function(a, b)
            if less then return less(a, b) end
            if type(a) == "string" then scan(0, a, b) end
            return a < b
        end)
        move(items, 1, n, 1, t)
    end

    return table.freeze({
        clone = table.clone, pack = table.pack,
        freeze = table.freeze, isfrozen = table.isfrozen,
        getn = count, insert = insert, remove = remove,
        create = create, move = move, unpack = expand(table.unpack),
        concat = concat, find = find, sort = sort,
    }), expand(unpack)
end

-- Luau 748 rounds each coordinate to float before flooring to a signed cell.
-- At the two outer midpoints ties round to -2^31 (valid) and +2^31 (invalid).
local function noise_coordinate(v)
    assert(type(v) == "number" and v >= -2147483776 and v < 2147483584,
        "math.noise expects coordinates that round to signed 32-bit cells")
    return v
end

local numbers = table.freeze({
    pi = math.pi, huge = math.huge, nan = math.nan, e = math.e,
    phi = math.phi, sqrt2 = math.sqrt2, tau = math.tau,
    abs = math.abs, ceil = math.ceil, floor = math.floor, round = math.round,
    min = math.min, max = math.max, clamp = math.clamp, sign = math.sign,
    sqrt = math.sqrt, pow = math.pow, deg = math.deg, rad = math.rad, modf = math.modf,
    lerp = math.lerp, map = math.map, fmod = math.fmod,
    sin = math.sin, cos = math.cos, tan = math.tan,
    asin = math.asin, acos = math.acos, atan = math.atan, atan2 = math.atan2,
    isfinite = math.isfinite, isinf = math.isinf, isnan = math.isnan,
    frexp = function(x)
        assert(type(x) == "number" and math.isfinite(x), "math.frexp expects a finite number")
        return math.frexp(x)
    end,
    ldexp = function(x, n)
        assert(type(x) == "number" and type(n) == "number" and n > INT_LO and n < INT_HI,
            "math.ldexp expects a number and an exponent that truncates to a signed 32-bit integer")
        return math.ldexp(x, n)
    end,
    noise = function(x, y, z)
        return math.noise(noise_coordinate(x), if y == nil then 0 else noise_coordinate(y),
            if z == nil then 0 else noise_coordinate(z))
    end,
    random = function(...)
        local n = select("#", ...)
        assert(n <= 2)
        for i = 1, n do
            local v = select(i, ...)
            assert(type(v) == "number" and v > -2147483649 and v < 2147483648)
        end
        return math.random(...)
    end,
})

-- A caught error and the work before it are visible to Game. Use next
-- only to count fields, then check values in schema or participant order.
local function field_count(row, limit, reason)
    local n = 0
    for _ in next, row do
        n += 1
        if n > limit then error(reason) end
    end
    return n
end

local function copy_outcome(payload, players, team_ids)
    assert(type(payload) == "table", "outcome must be a table")
    local teams = payload.teams
    assert(teams == nil or teams == true, "teams must be true when specified")
    field_count(payload, if teams then 2 else 1, "one outcome form required")
    local kind = if payload.draw ~= nil then "draw" elseif payload.winners ~= nil then "winners"
        elseif payload.scores ~= nil then "scores" elseif payload.ranks ~= nil then "ranks" else nil
    assert(kind, "unknown outcome form")
    local body = payload[kind]
    local values = {}
    if kind == "draw" then
        assert(body == true and not teams, "draw must stand alone")
    else
        assert(type(body) == "table", "expected winners, scores or ranks")
        local limit = if teams then #team_ids else players
        local remaining = field_count(body, limit, "too many outcome entries")
        assert(remaining > 0, "empty outcome")
        for i = 1, limit do
            local k = if teams and kind ~= "winners" then team_ids[i] else i
            local v = body[k]
            if v == nil then continue end
            remaining -= 1
            if kind == "winners" then
                assert(integer(v, 1, 255) and (if teams then table.find(team_ids, v) else v <= players), "unknown participant")
                assert(values[v] == nil, "duplicate winner")
                values[v] = 1
            else
                if kind == "ranks" then
                    assert(integer(v, 1, limit), "invalid rank")
                else
                    assert(integer(v, -2147483648, 2147483647), "invalid score")
                end
                values[k] = v
            end
        end
        assert(remaining == 0, if kind == "winners" then "invalid winner list index" else "unknown participant")
    end
    return {kind = kind, teams = teams == true, values = values}
end

return function(ctx, records, assets, assetCount, bank, tracks, skies, query, read_input, freeze_tree, charge_scan, pattern_call, env, guestChunk)
    local defaultID, default = next(assets)
    default = default or {0, 0}
    local camera, lights
    local suns, shadows = 0, 0
    local function position(v)
        return type(v) == "number" and math.abs(v) <= MAX_F32
    end
    -- CPU placement bit in MeshDraw, stripped before material upload.
    local NO_CAST = 32
    local function cast_flag(value)
        assert(type(value) == "boolean", "expected boolean cast_shadow")
        return if value then 0 else NO_CAST
    end
    local function valid_source(rect, width, height)
        if type(rect) ~= "table" or #rect ~= 4 then return false end
        for i in next, rect do
            if not integer(i, 1, 4) then return false end
        end
        local x, y, w, h = rect[1], rect[2], rect[3], rect[4]
        return integer(x, 0, 65535) and integer(y, 0, 65535)
            and integer(w, 1, 65535) and integer(h, 1, 65535)
            and x+w <= width and y+h <= height
    end
    local function glow(value)
        assert(position(value) and value >= 0, "expected nonnegative glow")
        return value
    end
    freeze_tree(ctx)
    local players = ctx.player_count
    local team_ids = {}
    for slot = 1, players do
        local id = ctx.teams[slot]
        if id ~= nil and not table.find(team_ids, id) then
            team_ids[#team_ids+1] = id
        end
    end

    local inputs, samples, first, view, layout, rects, meshes, rectLimit, record
    local hud, canvasWidth, canvasHeight, screenWidth, screenHeight, gridWidth, gridHeight
    -- Only handles minted in this paint can supply effective values. Keep
    -- the private tables in the arena and snapshot each changed value once.
    local materials, screenSet
    local function hud_shader(material)
        local send = materials and materials[material]
        assert(send, "expected a draw-local shader material or instance")
        return send
    end
    local function random_u16() return math.random(0, 65535) end
    local function check_slot(slot)
        assert(inputs and integer(slot, 1, players), "input requires update and a valid slot")
    end
    local function input(slot)
        check_slot(slot)
        if not samples then samples = table.create(players) end
        if not samples[slot] then samples[slot] = read_input(inputs, slot) end
        return samples[slot]
    end
    local function button(field)
        return function(slot, index)
            check_slot(slot)
            assert(integer(index, 1, 64), "expected button 1-64")
            return read_input(inputs, slot, index, field)
        end
    end
    -- Capture values now. Game code can reuse or mutate its option tables
    -- before update returns. The host chooses a listener only after confirmation.
    local has_audio = next(bank) ~= nil or next(tracks) ~= nil
    local sounds, emitted
    -- Private per-update requests. False means clear, nil means no request.
    local saves
    local function stage(slot, bytes)
        assert(inputs and integer(slot, 1, players), "save requires update and a valid player slot")
        if not saves then saves = {} end
        saves[slot] = bytes
    end
    local function emit(kind, id, row)
        if not sounds then sounds, emitted = {}, {} end
        if not emitted[kind] then emitted[kind] = {} end
        assert(not emitted[kind][id], "duplicate sound, loop, music or listener ID in one update")
        emitted[kind][id] = true
        sounds[#sounds+1] = row
    end
    local function point(p)
        assert(type(p) == "table", "expected a position or direction")
        local x,y,z = p[1], p[2], p[3]
        assert(position(x) and position(y) and position(z), "expected a finite XYZ vector")
        return x,y,z
    end
    local function voice(kind, id, sample, options)
        assert(inputs and integer(id, 0, 4294967295), "sound and loop require update and a u32 ID")
        local asset = bank[sample]
        assert(asset, "unknown sample, check [samples] in ax.toml")
        local gain, pitch, pan, x,y,z, distance = 1, 1, 0, 0,0,0, 0
        local listenerGain
        if options ~= nil then
            assert(type(options) == "table", "expected sound options")
            local remaining = field_count(options, 6, "unknown sound option")
            if options.gain ~= nil then
                gain = options.gain
                assert(position(gain) and gain >= 0, "expected nonnegative gain")
                remaining -= 1
            end
            if options.listener_gain ~= nil then
                listenerGain = options.listener_gain
                assert(type(listenerGain) == "table", "expected a table of gains by listener slot")
                remaining -= 1
            end
            if options.pitch ~= nil then
                pitch = options.pitch
                assert(position(pitch) and pitch > 0, "expected positive pitch")
                remaining -= 1
            end
            if options.pan ~= nil then
                pan = options.pan
                assert(position(pan) and math.abs(pan) <= 1, "expected pan from -1 to 1")
                remaining -= 1
            end
            if options.position ~= nil then
                x,y,z = point(options.position)
                distance = 1
                remaining -= 1
            end
            if options.distance ~= nil then
                distance = options.distance
                assert(options.position and position(distance) and distance > 0, "distance needs a position and a positive value")
                remaining -= 1
            end
            assert(remaining == 0, "unknown sound option")
        end
        local row = {kind, id, asset, gain, pitch, pan, x,y,z, distance}
        if listenerGain then
            local remaining = field_count(listenerGain, players, "expected a player slot in listener_gain")
            for slot = 1, players do
                local factor = listenerGain[slot]
                if factor ~= nil then
                    assert(position(factor) and factor >= 0 and factor <= 1, "expected listener_gain from 0 to 1")
                    remaining -= 1
                end
                row[10+slot] = factor or 1
            end
            assert(remaining == 0, "expected a player slot in listener_gain")
        end
        emit(kind, id, row)
    end
    -- Commands persist after confirmation. Omitting a command leaves playback alone.
    local function music(id, name, options)
        assert(inputs and integer(id, 0, 4294967295), "music requires update and a u32 ID")
        local track = tracks[name]
        assert(track, "unknown music, check [streams] or [trackers] in ax.toml")
        local gain, looping, seek, fade = 1, track[3] > 0, -1, 0
        if options ~= nil then
            assert(type(options) == "table", "expected music options")
            local remaining = field_count(options, 4, "unknown music option")
            if options.gain ~= nil then
                gain = options.gain
                assert(position(gain) and gain >= 0, "expected nonnegative gain")
                remaining -= 1
            end
            if options.loop ~= nil then
                looping = options.loop
                assert(type(looping) == "boolean", "expected boolean loop flag")
                remaining -= 1
            end
            if options.seek ~= nil then
                seek = options.seek
                assert(integer(seek, 0, track[2]-1), if track[3] < 0 then
                    "seek must be an order within the module" else "seek must be a frame within the trimmed stream")
                remaining -= 1
            end
            if options.fade ~= nil then
                fade = options.fade
                assert(integer(fade, 0, 4294967295), "expected fade duration in frames")
                remaining -= 1
            end
            assert(remaining == 0, "unknown music option")
        end
        assert(not looping or track[3] <= 0 or seek < track[3], "seek must precede the loop end")
        emit(3, id, {3, id, track[1], gain, if looping then 1 else 0, seek, fade})
    end
    local function stop_music(id, fade)
        assert(inputs and integer(id, 0, 4294967295), "stop_music requires update and a u32 ID")
        assert(fade == nil or integer(fade, 0, 4294967295), "expected fade duration in frames")
        emit(3, id, {3, id, 0, 0, 0, -1, fade or 0})
    end
    -- Check the named shape before any geometry. The native scan reads
    -- these same rows directly and returns one named hit or false per row.
    local groupFields = {dimension=true, targets=true, rays=true, sweeps=true, rows=true}
    local rayFields = {origin=true, direction=true, distance=true, mask=true, exclude=true, limit=true, normal=true}
    local sweepFields = {origin=true, body=true, motion=true, mask=true, exclude=true, limit=true}
    local function unknown_field(row, allowed)
        -- Meter by the number of keys, never the position of a bad key in
        -- hash order. No form has more than seven legal fields.
        local bad, count, visited = nil, 0, 0
        for key in next, row do
            visited += 1
            if visited > 8 then return "unknown fields" end
            if not allowed[key] then
                count += 1
                bad = key
            end
        end
        if count == 0 then return nil end
        if count > 1 then return "unknown fields" end
        if type(bad) == "string" and #bad > 0 and #bad <= 32 then
            return "unknown field " .. bad
        end
        return "unknown field"
    end
    local function query_group(group)
        if not inputs or type(group) ~= "table" then return nil, "invalid", "query_group requires update and a group" end
        local rays = group.rays ~= nil
        local sweeps = group.sweeps ~= nil
        local rows = if rays then group.rays elseif sweeps then group.sweeps else group.rows
        if type(rows) ~= "table" or (rays and sweeps) or ((rays or sweeps) and group.rows ~= nil) then
            return nil, "invalid", "supply one of rows, rays or sweeps"
        end
        local extra = unknown_field(group, groupFields)
        if extra then return nil, "invalid", extra .. " in query group" end
        -- Requiring a table at each index 1..count also rules out stray keys.
        local count = 0
        for _ in next, rows do
            count += 1
            if count > 16 then return nil, "batch_limit", "at most 16 rows" end
        end
        if count == 0 then return nil, "invalid", "expected at least one row" end
        for i = 1, count do
            local r = rows[i]
            if type(r) ~= "table" then return nil, "invalid", "expected table at row " .. i end
            -- A mixed list uses the same named rows. Reject crossed fields.
            local ray = rays or (not sweeps and r.body == nil and r.motion == nil)
            local problem = unknown_field(r, if ray then rayFields else sweepFields)
            if problem then return nil, "invalid", problem .. " in row " .. i end
            if ray and type(r.normal) ~= "boolean" then
                return nil, "invalid", "row " .. i .. ".normal must be true or false"
            end
        end
        local hits, reason, row, field = query(group, rows)
        if not hits then
            return nil, reason, if row then "row " .. row .. "." .. field .. " (" .. reason .. ")" else reason
        end
        return hits, nil
    end
    local function clip_slot(data, id, key, caller)
        local slot = data.clips[key] or (data.named and data.named(key))
        if not slot or slot == 0 then record("clip", id, key, slot, caller) end
        return slot
    end
    -- Snapshot factors and shader values now. The game can reuse its options for
    -- another instance before the host reads this view's commands.
    local function material_controls(data, id, values, caller)
        assert(type(values) == "table", "expected materials table")
        local edits = {[0] = data.slot_offset}
        for key, change in next, values do
            local slot = if type(key) == "number" then key else data.material_name and data.material_name(key)
            if not integer(slot, 1, data.material_count or 0) then
                local ambiguous = slot == 0 and type(key) == "string"
                record("material", id, key, if ambiguous then 0 else nil, caller)
            end
            if edits[slot] then record("material", id, key, slot, caller) end
            assert(type(change) == "table", "expected material controls")
            local tint, scale, shader = 0xffffff, 1, nil
            for field, value in next, change do
                if field == "tint" then
                    assert(integer(value, 0, 0xffffff), "expected RGB24 tint")
                    tint = value
                elseif field == "emission_scale" then
                    assert(type(value) == "number" and value >= 0 and value <= 1, "expected emission scale from 0 to 1")
                    scale = value
                elseif field == "shader" then
                    local send = materials and materials[value]
                    assert(send, "expected a draw-local shader material or instance")
                    shader = send("surface", slot)
                else
                    error("expected tint, emission_scale or shader")
                end
            end
            record("modulate", meshes[0] + 1, caller)
            edits[slot] = {tint, scale, shader}
        end
        return if next(values) then edits else nil
    end
    local ax
    ax = table.freeze({
        music = music,
        stop_music = stop_music,
        sound = function(id, sample, options) voice(1, id, sample, options) end,
        loop = function(id, sample, options) voice(2, id, sample, options) end,
        listener = function(at, right, slot)
            assert(inputs and (slot == nil or integer(slot, 1, players)), "listener requires update and an optional player slot")
            local x,y,z = point(at)
            local rx,ry,rz = point(right)
            local scale = math.max(math.abs(rx),math.abs(ry),math.abs(rz))
            assert(scale > 0, "listener needs a right direction")
            emit(0, slot or 0, {0, slot or 0, x,y,z, rx/scale,ry/scale,rz/scale})
        end,
        session = function() return ctx end,
        save = function(...)
            local slot, bytes = ...
            assert(select("#", ...) == 2 and type(bytes) == "string" and #bytes <= 65536,
                "save requires a slot and a string of at most 65536 bytes")
            stage(slot, bytes)
        end,
        clear_save = function(...)
            assert(select("#", ...) == 1, "clear_save requires one slot")
            stage((...), false)
        end,
        query = function(...)
            local hits, reason = query(inputs ~= nil, ...)
            return hits, reason
        end,
        query_group = query_group,
        record = function(id) return if records then records[id] else nil end,
        view = function(mode)
            if mode == nil then return view end
            assert(view and (mode == "shared" or mode == "split" or mode == "grid"),
                "expected shared, split or grid during draw")
            assert(not layout or layout == mode, "choose one screen layout per draw")
            if layout then return view end
            if view.slot and mode ~= "split" then
                assert(not camera and not lights and not canvasWidth and not screenSet and #rects == 0 and hud == 0 and #meshes == 0,
                    "choose the screen layout before drawing")
                local screen = table.clone(view)
                if mode == "shared" then
                    assert(view.slot == view.local_slots[1], "choose a shared screen on the first local view")
                    screen.slot, screen.shared, screen.width = nil, true, screenWidth
                else
                    screen.width, screen.height = gridWidth, gridHeight
                end
                screen.aspect = screen.width / screen.height
                view = table.freeze(screen)
            end
            layout = mode
            return view
        end,
        is_local = function(slot)
            assert(view and integer(slot, 1, players), "is_local requires draw and a valid slot")
            return table.find(view.local_slots, slot) ~= nil
        end,
        binding = function(slot, action, index)
            assert(view and integer(slot, 1, players), "binding requires draw and a valid slot")
            assert(type(action) == "string", "expected action name")
            if index == nil then index = 1 end
            assert(integer(index, 1, 2147483647), "expected a positive binding index")
            if not table.find(view.local_slots, slot) then return nil end
            return record("binding", slot, action, index)
        end,
        mouse_mode = function(mode)
            assert(view, "mouse_mode requires draw")
            record("mouse", mode)
        end,
        shader = function(id)
            assert(view and type(id) == "string", "shader requires draw and a shader ID")
            record("shader", id)
            -- Only the trusted draw closure can mint a handle. Cloning the
            -- visible descriptor cannot give it another material's identity.
            local handles, names, shared = {}, {}, {}
            local function parameter(name)
                assert(type(name) == "string", "expected shader parameter name")
                if names[name] then return names[name] end
                local default, kind = record("shader", id, name)
                local handle = table.freeze({name=name, kind=kind, default=default})
                handles[handle], names[name] = name, handle
                return handle
            end
            local function layer(overrides)
                local result = {
                    set = function(handle, value)
                        local name = handles[handle]
                        assert(name, "foreign shader parameter")
                        if value == nil then overrides[name] = nil
                        else overrides[name] = record("shader", id, name, value) end
                    end,
                    get = function(handle)
                        local name = handles[handle]
                        assert(name, "foreign shader parameter")
                        if overrides[name] ~= nil then return overrides[name] end
                        if shared[name] ~= nil then return shared[name] end
                        return handle.default
                    end,
                }
                if not materials then materials = {} end
                local function submit(op, first)
                    local token = record(op, id, first)
                    if overrides ~= shared then
                        for key, value in shared do
                            if overrides[key] == nil then record(op, id, key, value) end
                        end
                    end
                    for key, value in overrides do record(op, id, key, value) end
                    return token
                end
                materials[result] = submit
                result.screen = function(stage)
                    assert(stage == "hdr" or stage == "display", "screen expects hdr or display")
                    submit("screen", stage)
                    screenSet = true
                end
                return result
            end
            local material = layer(shared)
            material.parameter = parameter
            material.instance = function() return table.freeze(layer({})) end
            return table.freeze(material)
        end,
        canvas = function(w, h, sizing)
            assert(hud and not canvasWidth, "choose a canvas once during draw")
            assert(integer(w, 1, 2147483647) and integer(h, 1, 2147483647))
            assert(sizing == nil or sizing == "uniform", "expected uniform or no canvas sizing")
            canvasWidth, canvasHeight = w, h
            local count = if sizing and not view.shared then view.local_count else 0
            local x, y, scale = record("canvas", view.width, view.height, w, h, view.fit,
                count, layout == "grid", screenWidth, screenHeight)
            return table.freeze({x=x, y=y, scale=scale, width=w*scale, height=h*scale})
        end,
        sprite = function(id, sx, sy, sw, sh, x, y, w, h, rgba, clip, material)
            assert(hud, "HUD requires draw")
            local send = if material ~= nil then hud_shader(material) else nil
            local last = record("sprite", id, sx, sy, sw, sh, x, y, w, h, rgba, clip)
            if send then send("effect", hud) end
            hud = last
        end,
        text = function(font, s, x, y, rgba, clip, align, material)
            assert(hud and type(s) == "string", "text requires draw and a string")
            local send = if material ~= nil then hud_shader(material) else nil
            if #s > 0 then
                local last = record("text", font, s, x, y, rgba, clip, align)
                if send and last ~= hud then send("effect", hud) end
                hud = last
            end
        end,
        text_size = function(font, s)
            assert(hud and type(s) == "string", "text_size requires draw and a string")
            return record("text_size", font, s)
        end,
        light = function(kind, options)
            assert(meshes, "light requires draw")
            local spatial = kind == "point" or kind == "spot"
            assert(spatial or kind == "ambient" or kind == "directional" or kind == "sky",
                "expected ambient, directional, point, spot or sky light")
            assert(type(options) == "table", "expected light options")
            for key in next, options do
                assert(key == "color" or key == "intensity" or (kind == "directional" and key == "toward")
                    or (kind == "sky" and (key == "id" or key == "yaw"))
                    or (key == "shadows" and (kind == "directional" or kind == "spot"))
                    or (spatial and (key == "position" or key == "range"))
                    or (kind == "spot" and (key == "direction" or key == "inner" or key == "outer")),
                    "unknown light option")
            end
            local color = if options.color == nil then 0xffffff else options.color
            local intensity = if options.intensity == nil then 1 else options.intensity
            assert(integer(color, 0, 0xffffff), "expected a linear RGB24 light color")
            assert(type(intensity) == "number" and intensity >= 0 and intensity <= 65504,
                "expected light intensity in 0..65504")
            local x,y,z = 0,0,0
            if kind == "directional" or kind == "spot" then
                local t = if kind == "spot" then options.direction else options.toward
                assert(type(t) == "table", if kind == "spot" then "supply direction = {x,y,z} along the beam"
                    else "supply toward = {x,y,z} pointing at the light")
                x,y,z = t[1],t[2],t[3]
                assert(type(x) == "number" and type(y) == "number" and type(z) == "number"
                    and math.isfinite(x) and math.isfinite(y) and math.isfinite(z),
                    "expected a finite light direction")
                -- Scale before the binary32 conversion, including very small directions.
                local scale = math.max(math.abs(x),math.abs(y),math.abs(z))
                assert(scale > 0, "expected a nonzero light direction")
                x,y,z = x/scale,y/scale,z/scale
            end
            local cast
            if options.shadows ~= nil then
                assert(type(options.shadows) == "boolean", "expected a boolean shadows option")
                if options.shadows then cast = shadows + 1 end
            end
            -- Commit the light counts only if both validation and recording succeed.
            local batch = lights or {[0]=0}
            local row = #batch + 1
            if kind == "sky" then
                assert(not batch.sky, "set one sky per view")
                local index = skies and skies[options.id]
                assert(index, "unknown sky, check [skies] in ax.toml")
                local yaw = if options.yaw == nil then 0 else options.yaw
                assert(position(yaw), "expected sky yaw in radians")
                record("light", row, suns)
                batch.sky = {index, yaw, color, intensity}
            elseif spatial then
                local p, range = options.position, options.range
                assert(type(p) == "table", "supply position = {x,y,z} for the light")
                local px,py,pz = point(p)
                assert(position(range) and range >= 1.1754943508222875e-38,
                    "expected a positive light range in metres")
                local inner, outer = 0, 0
                if kind == "spot" then
                    inner = if options.inner == nil then 0 else options.inner
                    outer = if options.outer == nil then math.pi/4 else options.outer
                    assert(type(inner) == "number" and type(outer) == "number"
                        and inner >= 0 and inner < outer and outer <= math.pi/2,
                        "expected spot angles 0 <= inner < outer <= pi/2 radians")
                    assert(not cast or outer < math.pi/2, "shadowed spot requires outer < pi/2")
                end
                record("local_light", row, batch[0] + 1, cast)
                batch[0] += 1
                batch[row] = {x,y,z,color,intensity,px,py,pz,range,inner,outer,cast}
            else
                local count = if kind == "directional" then suns + 1 else suns
                record("light", row, count, cast)
                suns = count
                batch[row] = {x,y,z,color,intensity,cast}
            end
            lights = batch
            if cast then shadows = cast end
        end,
        project = function(at)
            assert(view, "project requires draw")
            return record("project", view.width, view.height, camera, point(at))
        end,
        camera = function(mode, eye, target, vertical, near, far, fog)
            assert(meshes and not camera, "set one camera per draw")
            assert(mode == "perspective" or mode == "orthographic", "unknown camera projection")
            assert(position(vertical) and vertical > 0 and (mode == "orthographic" or vertical < math.pi))
            assert(position(near) and position(far) and near > 0 and far > near)
            for i = 1, 3 do assert(position(eye[i]) and position(target[i])) end
            assert(eye[1] ~= target[1] or eye[3] ~= target[3], "camera direction must not be parallel to Y")
            if fog ~= nil then
                assert(type(fog) == "table", "expected camera fog with color, start and finish")
                for key in next, fog do
                    assert(key == "color" or key == "start" or key == "finish", "unknown camera fog option")
                end
                assert(integer(fog.color, 0, 0xffffff), "expected a linear RGB24 fog color")
                assert(position(fog.start) and position(fog.finish) and fog.start >= 0 and fog.start < fog.finish,
                    "expected fog distances 0 <= start < finish in metres")
                record("fog", fog.color, fog.start, fog.finish)
            end
            camera = {eye[1],eye[2],eye[3],target[1],target[2],target[3],if mode == "perspective" then vertical else -vertical,near,far}
        end,
        nodes = function(id)
            local data = assets[id] and assets[id][3]
            assert(data, "expected a model or skinned mesh ID")
            return data.nodes
        end,
        sample_pose = function(id, clip, seconds)
            assert(meshes, "sample_pose requires draw")
            local data = assets[id] and assets[id][3]
            assert(data and data.pose, "expected a skinned mesh ID")
            local slot
            if clip ~= nil or seconds ~= nil then
                slot = clip_slot(data, id, clip, 2)
                assert(position(seconds), "expected finite clip seconds")
            end
            return data.pose(nil, slot, seconds, nil, meshes[0] + 1)
        end,
        model = function(id, world, options)
            assert(meshes, "model requires draw")
            local data = assets[id] and assets[id][3]
            assert(data, "expected a model or skinned mesh ID")
            assert(type(world) == "table" and #world == 12, "expected affine model world")
            local clocks, overrides, strength, slot, time, pose, edits, binding
            local flags, hidden = 0, false
            if options ~= nil then
                assert(type(options) == "table", "expected model options")
                for kind, values in next, options do
                    if kind == "visible" then
                        if type(values) ~= "boolean" then record("visible", id) end
                        hidden = not values
                    elseif kind == "cast_shadow" then
                        flags = cast_flag(values)
                    elseif kind == "glow" then
                        strength = glow(values)
                    elseif kind == "material" then
                        binding = type(values) == "table" and assets[id][values]
                        if not binding then record("saved_material", id, "ax.model") end
                    elseif kind == "materials" then
                        edits = material_controls(data, id, values, 0)
                    elseif kind == "clips" then
                        assert(type(values) == "table", "expected clips table")
                        clocks = {}
                        for key, seconds in next, values do
                            local index = clip_slot(data, id, key, 0)
                            if clocks[index] ~= nil then record("clip", id, key, index, 0) end
                            assert(position(seconds), "expected finite model clip seconds")
                            if data.pose then
                                assert(not slot, "use ax.sample_pose to mix skeletal clips")
                                slot, time = index, seconds
                            end
                            clocks[index] = seconds
                        end
                    elseif kind == "pose" then
                        assert(data.pose and type(values) == "table" and #values == data.nodes.count,
                            "expected one local transform per joint")
                        pose = values
                    elseif kind == "nodes" then
                        if data.pose then record("skinned_nodes", id) end
                        assert(type(values) == "table", "expected nodes table")
                        overrides = {}
                        for name, part in next, values do
                            local index = data.nodes.index[name]
                            assert(type(name) == "string", "address model nodes by name")
                            if not index then error("Unknown node " .. name .. " on " .. id) end
                            assert(type(part) == "table", "expected local node controls")
                            for field, v in next, part do
                                if field == "visible" or field == "cast_shadow" then
                                    assert(type(v) == "boolean", "expected boolean visible or cast_shadow")
                                else
                                    assert(field == "rotation" or field == "translation" or field == "scale", "unknown model node control")
                                    local n = if field == "rotation" then 4 else 3
                                    assert(type(v) == "table" and #v == n, "expected XYZ or XYZW")
                                end
                            end
                            overrides[index] = {part.translation, part.rotation, part.scale,
                                part.visible == false, part.cast_shadow == false}
                        end
                    else
                        error("expected clips, nodes, pose, material, materials, glow, visible or cast_shadow in model options")
                    end
                end
            end
            if data.pose then
                assert(not (pose and clocks), "use either pose or clips")
                local matrices, joints = data.pose(world, slot, time, pose, meshes[0] + 1)
                if not hidden then
                    ax.mesh(id, world, if strength then {glow=strength} else nil)
                    local entry = meshes[#meshes]
                    entry.flags, entry.pose, entry.materials = flags, matrices, edits
                    if binding then entry.material = binding[1] end
                    meshes[-1] += data.nodes.count
                end
                for name, index in next, data.nodes.index do
                    if index then joints[name] = joints[index] end
                end
                return table.freeze(joints)
            end
            local surface
            if not hidden and (edits or binding or (strength and strength > 0)) then
                local row = record("mesh", meshes[0] + 1, strength, nil, nil, nil, assets[id][1])
                surface = {row = row, materials = edits}
                if binding then surface.material = binding[1] end
            end
            return data.submit(meshes, world, clocks, overrides, surface, flags ~= 0, hidden)
        end,
        mesh = function(x, y, z, rgb, clip, seconds, options)
            assert(meshes, "mesh requires draw")
            local named = type(x) == "string"
            local id, asset, world = defaultID, default, nil
            if named then
                id, asset, world = x, assets[x], y
                assert(asset and type(world) == "table" and #world == 12,
                    if asset then "expected a 12-number affine world transform"
                    else "Unknown mesh ID. Declare it under [meshes] in ax.toml. Game cannot create or fracture geometry at runtime.")
                rgb, clip, seconds, options = z, rgb, clip, seconds
            else
                assert(assetCount <= 1, "specify a mesh ID")
            end
            local imageCount, data = asset[2], asset[3]
            local rest = data and data.rest
            local roughness, metallic, specular
            local opacity, ao, emission, surfaceFlags = 1, 1, 0, 0
            local baseMap, orm, normal = 0, 0, 0
            local material = type(rgb) == "table" and rgb
            local binding = material and asset[material]
            if binding then
                rgb = nil
            elseif material and material.glow ~= nil then
                assert(next(material) == "glow" and next(material, "glow") == nil, "glow keeps imported materials")
                emission = glow(material.glow)
                rgb = nil
            elseif material then
                for key, value in next, material do
                    if key == "base_map" or key == "orm" or key == "normal" or key == "emissive_map" then
                        if (asset[4] or 1) ~= 1 or not integer(value, 1, imageCount) or value > 65535 then
                            record("map", id, key, value, imageCount, asset[4] or 1)
                        end
                    elseif key == "vertex_color" then
                        assert(type(value) == "boolean")
                    elseif key == "blend" then
                        assert(value == "alpha" or value == "additive", "expected alpha or additive blending")
                    elseif key == "emission" then
                        if type(value) == "table" then
                            assert(#value == 3, "expected linear emission RGB")
                            for i in next, value do assert(integer(i, 1, 3), "expected linear emission RGB") end
                            emission = {glow(value[1]), glow(value[2]), glow(value[3]), material.emissive_map or 0}
                        else
                            emission = glow(value)
                        end
                    elseif type(key) == "number" then
                        record("saved_material", id, "ax.mesh")
                    elseif key ~= "base" then
                        assert(key == "roughness" or key == "metallic" or key == "specular" or key == "opacity" or key == "ao")
                        assert(type(value) == "number" and value >= 0 and value <= 1)
                    end
                end
                rgb = if material.base == nil then 16777215 else material.base
                roughness, metallic, specular = material.roughness or 0.8, material.metallic or 0, material.specular or 1
                if material.emissive_map and type(emission) ~= "table" then
                    local scale = material.emission or 1
                    emission = {scale, scale, scale, material.emissive_map}
                end
                opacity, ao = material.opacity or 1, material.ao or 1
                -- Match Surface.VERTEX_COLOR and Surface.ADDITIVE in ax-graphics.
                surfaceFlags = if material.vertex_color then 1 else 0
                if material.blend == "additive" then surfaceFlags += 16 end
                baseMap, orm, normal = material.base_map or 0, material.orm or 0, material.normal or 0
            end
            if type(clip) == "table" and seconds == nil and options == nil then
                options, clip = clip, nil
            end
            local source, edits
            if options ~= nil then
                assert(type(options) == "table", "expected mesh options")
                for key, value in next, options do
                    if key == "cast_shadow" then
                        surfaceFlags += cast_flag(value)
                    elseif key == "materials" then
                        assert(data and rgb == nil, "materials require a model or skin with imported finishes")
                        edits = material_controls(data, id, value, 1)
                    elseif key == "source" then
                        local mapped = binding or (rgb == nil and asset[7]) or baseMap > 0 or orm > 0
                            or normal > 0 or (material and material.emissive_map)
                        if not mapped or (asset[4] or 1) ~= 1 then record("source") end
                        local w, h = asset[5], asset[6]
                        if binding then
                            w, h = binding[2], binding[3]
                        elseif asset[8] and rgb ~= nil then
                            -- A Game finish can select any subset of the maps.
                            w, h = math.huge, math.huge
                            for name, layer in next, material do
                                if name == "base_map" or name == "orm" or name == "normal" or name == "emissive_map" then
                                    local at = 8 + (layer - 1) * 2
                                    w, h = math.min(w, asset[at]), math.min(h, asset[at + 1])
                                end
                            end
                        end
                        if not valid_source(value, w, h) then
                            if asset[8] and not binding then record("source", w, h, table.unpack(asset, 8, 7+imageCount*2)) end
                            record("source", w, h)
                        end
                        source = value
                    else
                        error("expected source, materials or cast_shadow in mesh options")
                    end
                end
            end
            -- An omitted material selects this asset's imported settings.
            assert((world or (position(x) and position(y) and position(z))) and (rgb == nil or integer(rgb, 0, 16777215)))
            local index = 0
            if clip ~= nil or seconds ~= nil then
                assert(data and data.pose, "this mesh has no clips")
                index = clip_slot(data, id, clip, 1) - 1
                assert(position(seconds), "expected finite clip seconds")
            end
            -- Capture the numeric fields once. Only models need extra
            -- placement, material or joint data when the list expands.
            local row = record("mesh", meshes[0] + 1, emission, world, rest or asset[4], source, asset[1],
                x, y, z, rgb, seconds, roughness, metallic, specular, opacity, ao,
                surfaceFlags, baseMap, orm, normal, index)
            if data or asset[4] or binding then
                local entry = {row = row, parts = rest or asset[4], links = asset[0], materials = edits}
                if binding then entry.material = binding[1] end
                meshes[#meshes + 1] = entry
            else
                meshes[#meshes + 1] = row
            end
            if rest and rest.parents > (meshes.parents or 0) then meshes.parents = rest.parents end
            meshes[0] += if rest then rest.parts else asset[4] or 1
        end,
        rect = function(x, y, w, h, rgb)
            assert(rects, "rect requires draw")
            assert(#rects < rectLimit, "ax.rect exceeds 32 rectangles per view")
            record("rect", #rects + 1)
            assert(integer(x, -2147483648, 2147483647) and integer(y, -2147483648, 2147483647))
            assert(integer(w, 1, 2147483647) and integer(h, 1, 2147483647))
            assert(integer(rgb, 0, 16777215))
            rects[#rects + 1] = {x, y, w, h, rgb}
        end,
        input = input,
        held = button(0),
        pressed = button(1),
        released = button(2),
        finish_match = function(payload)
            assert(inputs, "finish_match requires update")
            local result = copy_outcome(payload, players, team_ids)
            if first == nil then first = result end
        end,
        random_u16 = random_u16,
    })
    env.ax, env.random_u16 = ax, random_u16
    env.pcall, env.xpcall = pcall, xpcall
    env.type, env.typeof, env.ipairs = type, typeof, ipairs
    env.rawget, env.rawset, env.rawequal = rawget, rawset, rawequal
    env.math, env.bit32 = numbers, bits
    env.buffer = buffers(charge_scan)
    env.table, env.unpack = lists(charge_scan)
    env.tostring = scalar_text

    local function characters(op, ...)
        local n = select("#", ...)
        if n == 1 then
            local v = ...
            if type(v) == "string" then charge_scan(0, v) end
            return op(signed(v))
        end
        charge_scan(0, ...)
        local args = {...}
        for i = 1, n do signed(args[i]) end
        return op(...)
    end

    local function rep(s, times)
        if type(times) == "string" then charge_scan(0, times) end
        local n = signed(times)
        if n >= 1 then charge_scan(string.len(s) * math.floor(n)) end
        return string.rep(s, n)
    end

    -- Between two native matcher interrupts a repeated byte class can
    -- inspect the whole subject against the whole class. Empty patterns
    -- and empty subjects still pay for the other operand.
    local function attempt(s, pattern)
        return (string.len(s) + 1) * (string.len(pattern) + 1)
    end

    local function find(s, needle, first, plain)
        charge_scan(0, needle, first)
        local start = if first == nil then 1 else signed(first)
        -- SPECIALS in lstrlib. Keep literal search on its prepaid path.
        if not plain and string.find(needle, "[-^$*+?.([%%]") then
            return pattern_call(attempt(s, needle), string.find, s, needle, start)
        end
        local size, width = string.len(s), string.len(needle)
        if width <= size then charge_scan((size - width + 1) * width) end
        return string.find(s, needle, start, true)
    end

    local function match(s, pattern, first)
        if first ~= nil then
            charge_scan(0, first)
            first = signed(first)
        end
        return pattern_call(attempt(s, pattern), string.match, s, pattern, first)
    end

    local function gmatch(s, pattern)
        local next_match = string.gmatch(s, pattern)
        local cost = attempt(s, pattern)
        return function() return pattern_call(cost, next_match) end
    end

    local function gsub(s, pattern, replacement, limit)
        local n = string.len(s)
        charge_scan(n, limit, replacement)
        if limit ~= nil then limit = signed(limit) end
        local cost = attempt(s, pattern)
        local kind = type(replacement)
        if kind == "function" or kind == "table" then
            local fn = if kind == "function" then replacement else function(key) return replacement[key] end
            local function checked(...)
                local value = pattern_call(0, fn, ...)
                charge_scan(0, value)
                return value
            end
            return pattern_call(cost, string.gsub, s, pattern, checked, limit)
        end
        -- Matches are disjoint. Each capture reference can copy at most n
        -- bytes in total, or a position of at most seven digits per match.
        local maximum = if string.byte(pattern) == 94 then 1 else n + 1 -- leading ^
        local count = math.clamp(limit or maximum, 0, maximum)
        local width = string.len(replacement)
        if count > 0 and string.find(replacement, "%", 1, true) then
            charge_scan((n + 7 * count) * width)
        else
            charge_scan(count * width)
        end
        return pattern_call(cost, string.gsub, s, pattern, replacement, limit)
    end

    local function split(s, separator)
        local n = string.len(s)
        local width = if separator == nil then 1 else string.len(separator)
        local comparisons = math.max(0, n - width + 1) * width
        -- The native splitter copies the text and writes one slot per field.
        local fields = if width == 0 then n else math.floor(n / width) + 1
        charge_scan(n + comparisons + 16 * fields)
        return string.split(s, separator)
    end

    local function pack(fmt, ...)
        charge_scan(0, fmt, ...)
        -- The native format ends at NUL. X consumes the following field
        -- only for alignment. Leave layout, widths and byte order to Luau.
        local prefix = string.match(fmt, "^[^%z]*")
        local values, i, extra = {...}, 0, 0
        for align, code, width in string.gmatch(prefix, "(X?)(%a)(%d*)") do
            if align ~= "" or code == "x" then continue end
            i += 1
            if code == "c" then
                extra += tonumber(width) or 0
            elseif code == "s" or code == "z" then
                if type(values[i]) == "number" then extra += 48 end
            elseif code == "d" or code == "n" or code == "f" then
                local v = tonumber(values[i])
                assert(v and math.abs(v) < math.huge and (code ~= "f" or math.abs(v) <= MAX_F32),
                    "string.pack expects a finite value in range for this float")
            else
                -- Luau 748 casts through long long even for unsigned fields.
                word(tonumber(values[i]), "string.pack expects a number in the signed 64-bit range")
            end
        end
        -- At most 16 bytes of scalar or length and 15 bytes of alignment.
        -- String arguments were charged above. Fixed padding is additional.
        charge_scan(32 * #prefix + extra)
        return string.pack(fmt, ...)
    end

    local function unpack(fmt, bytes, first)
        charge_scan(16 * string.len(fmt), fmt, bytes, first)
        if first ~= nil then first = signed(first) end
        return string.unpack(fmt, bytes, first)
    end

    local function codepoint(s, i, j)
        charge_scan(0, s, i, j)
        if i ~= nil then i = signed(i) end
        if j ~= nil then j = signed(j) end
        return decode(s, i, j, true)
    end

    local function codes(s)
        local next_code, text, first = utf8.codes(s)
        charge_scan(0, text)
        -- A valid subject bounds each native step to one code point. The
        -- returned iterator can also be called by hand on unrelated bytes.
        local valid = decode(text) ~= nil
        local function advance(subject: any, cursor)
            if type(cursor) == "string" then charge_scan(0, cursor) end
            local i = tonumber(cursor) or 0
            -- iter_aux subtracts one from a signed int before clipping.
            assert(i > -2147483648 and i < INT_HI, "invalid UTF-8 cursor")
            if (not valid or subject ~= text) and type(subject) == "string" and i < #subject then
                charge_scan(0, subject)
                -- Skip the same continuation run as iter_aux. Do not reject
                -- a valid prefix just because a later start is malformed.
                local p = if i < 1 then 1 else string.find(subject, "[^\128-\191]", math.floor(i) + 1)
                if p and string.byte(subject, p) == 255 then error("invalid UTF-8 code") end
            end
            return next_code(subject, i)
        end
        return advance, text, first
    end

    local function transform(op, ...)
        charge_scan(0, (...))
        return op(...)
    end
    env.string = table.freeze({
        len = string.len, byte = slice(string.byte), sub = slice(string.sub), format = format,
        char = function(...) return characters(string.char, ...) end,
        rep = rep, find = find, match = match, gmatch = gmatch, gsub = gsub, split = split,
        pack = pack, unpack = unpack,
        packsize = function(fmt)
            charge_scan(0, fmt)
            return string.packsize(fmt)
        end,
        lower = function(...) return transform(string.lower, ...) end,
        upper = function(...) return transform(string.upper, ...) end,
        reverse = function(...) return transform(string.reverse, ...) end,
    })
    env.utf8 = table.freeze({
        len = slice(decode, charge_scan), offset = slice(utf8.offset, charge_scan),
        char = function(...) return characters(utf8.char, ...) end,
        codepoint = codepoint, codes = codes, charpattern = utf8.charpattern,
    })
    -- Primitive method lookup must use exactly the same grants as string.*.
    local methods = getmetatable("")
    methods.__index = env.string
    table.freeze(methods)
    table.freeze(env)
    math.randomseed(ctx.seed)
    -- The compiler supplies bindLength. Keep the implementation out of
    -- Game frames and pass zero visible varargs to the authored module.
    local cart = guestChunk()
    if bindLength then
        cart = cart(function(v)
            if type(v) == "string" then return string.len(v) end
            return count(v)
        end)
    end
    local function callback(name)
        local f = type(cart) == "table" and rawget(cart, name)
        return if type(f) == "function" then f else nil
    end
    local init, update = callback("init"), callback("update")
    local draw = callback("draw")

    local function tick(rows, count)
        assert(count == players, "expected one ordered sample per slot")
        inputs = rows
        update()
        inputs, samples = nil, nil
        local result, audio, requests = first, if has_audio then sounds else nil, saves
        first, sounds, emitted, saves = nil, nil, nil, nil
        return result, audio, requests
    end
    -- The host rolls back this whole call, including the freeze and closure cells.
    local function paint(slot, locals, capacity, charge, width, height, fullWidth, tileW, tileH, fit)
        screenWidth, screenHeight, gridWidth, gridHeight = fullWidth, height, tileW, tileH
        view = {
            slot = slot, sample = cart.sample, local_slots = locals, local_count = #locals, shared = false,
            width = width, height = height, aspect = width / height, fit = fit,
        }
        freeze_tree(view)
        -- Each model occupies one list entry but may emit many primitives.
        materials, screenSet = nil, false
        rects, meshes, hud, rectLimit, record = {}, {[0]=0, [-1]=0}, 0, capacity, charge
        draw()
        local mode = if view.shared then 1 elseif slot and layout == "grid" then 2 else 0
        return rects, meshes, hud, canvasWidth, canvasHeight, camera, lights, mode
    end
    -- Signal absent callbacks by type, never by matching guest error text.
    return init, update and tick, draw and paint, cart
end
