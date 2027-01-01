-- Shared arithmetic and closure fragment for issue #339.
-- The two blocks below are unmodified byte slices from Luau 0.748
-- conformance scripts basic.luau (lines 82-101) and closure.luau (lines 136-144).
-- Luau is MIT licensed; see docs/luau-LICENSE.txt and docs/luau-src-LICENSE.txt.

-- if
assert((function() local a = 1 if a then a = 2 end return a end)() == 2)
assert((function() local a if a then a = 2 end return a end)() == nil)

assert((function() local a = 0 if a then a = 1 else a = 2 end return a end)() == 1)
assert((function() local a if a then a = 1 else a = 2 end return a end)() == 2)

-- binary ops
assert((function() local a = 1 a = a + 2 return a end)() == 3)
assert((function() local a = 1 a = a - 2 return a end)() == -1)
assert((function() local a = 1 a = a * 2 return a end)() == 2)
assert((function() local a = 1 a = a / 2 return a end)() == 0.5)

-- binary ops with fp specials, neg zero, large constants
-- argument is passed into anonymous function to prevent constant folding
assert((function(a) return tostring(a + 0) end)(-0) == "0")
assert((function(a) return tostring(a - 0) end)(-0) == "-0")
assert((function(a) return tostring(0 - a) end)(0) == "0")
assert((function(a) return tostring(a - a) end)(1 / 0) == "nan")
assert((function(a) return tostring(a * 0) end)(0 / 0) == "nan")

-- testing closures x repeat-until

local a = {}
local i = 1
repeat
  local x = i
  a[i] = function () i = x+1; return x end
until i > 10 or a[i]() ~= x
assert(i == 11 and a[1]() == 1 and a[3]() == 3 and i == 4)

local function capture(fn)
  local ok, value = pcall(fn)
  local row = { ok = ok, kind = type(value) }
  if not ok then
    if type(value) == "table" then
      row.tag = value.tag
    elseif type(value) == "boolean" or type(value) == "number" then
      row.value = value
    end
  end
  return row
end

local function make_counter(start, step)
  local value = start
  return function(delta)
    value += delta
    return value + step
  end
end

local left, right = make_counter(10, 1), make_counter(-3, 2)
local closures = {
  left_first = left(2),
  right_first = right(5),
  left_second = left(4),
  right_second = right(1),
}

local arithmetic = {
  add = 1 + 2 * 3,
  subtract = 5 - 9,
  floor_div = -7 // 2,
  modulo = -7 % 3,
  fraction = 1 / 4,
  negative_zero = 1 / (-0.0) == -math.huge,
  nan = (0 / 0) ~= (0 / 0),
}

local errors = {
  table_error = capture(function() error({ tag = "closure" }) end),
  number_error = capture(function() error(42) end),
  boolean_error = capture(function() error(false) end),
  runtime_error = capture(function() local missing = nil; return missing() end),
}

return { arithmetic = arithmetic, closures = closures, errors = errors }
