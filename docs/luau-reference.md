# Luau author reference

AX has three host-selected profiles. Start with the profile that runs your code. Run commands from the repository root.

## Standard library

Check [availability by profile](luau-profiles.md) before using a builtin. The [name filter](luau-filter.json) lists qualified suggestions, not signatures or permission to call an operation in every phase.

### Catching Game errors

Use `local ok, value = pcall(fn, ...)` or `xpcall(fn, handler, ...)`. Success returns `true` and all results. On failure, `pcall` returns `false` and the thrown value. The handler in `xpcall` receives that value and supplies the first result after `false`.

A catch keeps earlier changes to Game tables. It never refunds work. If the work allowance, VM memory or host deadline runs out, AX still stops the call and the tick cannot commit.

### Game strings, numbers and tables

Use `type`, `typeof`, `rawequal`, `rawget` and `rawset` for ordinary values. Raw writes still respect frozen inputs, views, session data and libraries. Game does not grant metatable access or object formatting.

Use `tostring` for a number, boolean, string or nil. [Winch](../examples/winch/main.luau) puts both scores beside the winner with `string.format("%d   %s   %d", left, winner, right)`.

```luau
local cue = `bell{index}`
local clock = ("%02d:%02d"):format(seconds // 60, seconds % 60)
```

Use `%d` or `%i` for signed integers, `%u`, `%o`, `%x` or `%X` for unsigned integers, `%c` for a character, `%s` for text, `%q` for quoted text and `%%` for a percent sign. Integer conversions take numbers and truncate toward zero. Luau accepts up to two digits each for width and precision. For a fractional value use `%*` to get the same spelling as `tostring`. Game excludes platform-specific floating-point formats such as `%.2f`. For a timer in hundredths, keep an integer count and format it with `"%d.%02d"`.

Use `string.len(prompt)` or `prompt:len()` for a byte count. The built-in ASCII font advances eight pixels per character. On a 320-wide canvas, [Winch](../examples/winch/main.luau) centers a changing label with `ax.text(2, label, 160 - 4 * label:len(), 8, 0xffffffff)`. A byte count includes embedded zero bytes. It does not measure Unicode display width. For an ordered array, use [an `ipairs` loop](#game-source).

For an ASCII glyph atlas, read each code with `label:byte(i)`. Use `label:sub(i, j)` to keep a run of bytes as text. For example, `("HP 42"):sub(-2)` returns `"42"`. Both calls also work as `string.byte` and `string.sub`.

Positions start at 1 and the end is inclusive. Negative positions count back from the end. Numeric positions must fit a signed 32-bit integer after truncation. An empty range gives no results for `byte` and `""` for `sub`. Use a loop for long labels because `byte(i, j)` returns one value per byte. These operations can split a UTF-8 character.

Use `string.char(72, 80)` to build `"HP"` from bytes in 0–255. Repeat a run with `("."):rep(3)`. A count of zero or less gives an empty string. Repetition charges one unit per started 64 output bytes before allocating space.

For a delimiter, `local first, last = text:find("[hp]", 1, true)` finds the literal four bytes or returns nil. Use the fourth argument `true` for punctuation that could start a pattern. Use `text:split("|")` for literal fields. Empty fields are preserved. The default separator is a comma and an empty separator splits bytes.

Use Luau patterns to read item data and replace inline icons. `find` returns inclusive byte positions followed by captures. `match` returns just the captures, or the matched text if there are none. Both return nil on a miss.

```luau
local icons = {hp = utf8.char(0x2665)}
local row = "potion|:hp: Café|restore"
local id = row:match("^(%a+)|")
local label, count = row:split("|")[2]:gsub(":(%a+):", icons)
-- id is "potion", label is "♥ Café" and count is 1
local glyphs = 0
for glyph in string.gmatch(label, utf8.charpattern) do
    glyphs += 1
end
```

`gsub` accepts replacement text, a lookup table or a function of the captures. Returning nil or false keeps the original match. Pass a fourth argument to limit replacements. Use `utf8.len` to check unfamiliar input before iterating with `utf8.charpattern`. The pattern can skip malformed bytes. You can also keep the cursor from `local advance = label:gmatch(utf8.charpattern)` and call `advance()` once per update.

Short, anchored patterns are cheapest. Each new starting position and retry spends [work](core-vm.md) based on the length of both strings. Parse fixed labels in `init` and reuse the result when drawing.

Use one item name for a heading and a pickup message.

```luau
local item = "Iron Pin"
local heading = item:upper()                              -- IRON PIN
local message = "Picked up " .. string.lower(item) .. "."  -- Picked up iron pin.
```

`string.upper` and `string.lower` change ASCII letters only. For example, `("Café"):upper()` gives `"CAFé"`. `string.reverse` reverses bytes, so `("ABC"):reverse()` gives `"CBA"` but reversing a multibyte character can break UTF-8. All three accept method calls and charge one scan unit per started 64 input bytes. For a fixed label, prepare the text once when the item changes.

Use `utf8.len` and `utf8.offset` to shorten a label at a code point boundary. For example, keep the first 15 code points and add three dots when a label exceeds 18.

```luau
local count = utf8.len(label)
if not count then
    label = "?"
elseif count > 18 then
    local cut = assert(utf8.offset(label, 16))
    label = label:sub(1, cut - 1) .. "..."
end
local width = ax.text_size(2, label)
```

`utf8.len(s [, i [, j]])` counts code points starting in the byte range, including embedded zeros. Malformed text returns `nil` and the first bad byte position. Validate before calling `utf8.offset(s, n [, i])`. Positive n counts forward from byte i (default 1). Negative n counts back from just before i (default `#s + 1`). The result can be one byte past the end, or `nil` beyond that. Use `n = 0` to find the start of the code point containing i. Starting on a continuation byte with nonzero n raises an error.

Both calls charge for the whole input. Reuse the shortened label while the text stays the same. Combining marks can still separate from their base, and the chosen font determines glyphs and width.

For variable-width sprites, use `utf8.codes` to look up advances by code point. For example, give the heart an advance of 12 pixels, the space 3 and the digit 8.

```luau
local label = utf8.char(0x2665) .. " " .. tostring(3)
local advance = {[0x2665] = 12, [32] = 3}
local width = 0
for offset, code in utf8.codes(label) do
    width += advance[code] or 8
end
-- width is 23. The three byte offsets are 1, 4 and 5.
```

Use `utf8.codepoint(label, 1)` to read the first code point. Adding an inclusive end position returns one value per code point starting in that byte range. Use the loop to walk a long label in one pass. Both readers raise an error on malformed text, so check `utf8.len` first for data of unknown quality. For Unicode text, pass `utf8.char` values in 0–0x10FFFF excluding 0xD800–0xDFFF. Luau encodes those surrogate values into bytes that its own readers reject. The built-in font still covers printable ASCII. Supply your own glyphs for icons.

For a fixed list of moves, `table.pack` records how many arguments you supplied. Add a move in one place and the menu wraps at the new count.

```luau
local moves = table.pack("Jab", "Hook", "Kick")
local function nextMove(i)
    return i % moves.n + 1
end
```

`moves.n` includes any `nil` arguments. It stays at its original value when you add or remove entries later.

For a changing list, use `#` or `table.getn` to read the current length. Keep entries consecutive from 1.

```luau
local layouts = {"Canal", "Market", "Plaza"}
local current = table.remove(layouts, 1)
layouts[#layouts + 1] = current
table.insert(layouts, 2, "Tower")
-- Market, Tower, Plaza, Canal
```

`table.insert(t, value)` appends. A position from 1 through `#t` shifts the remaining entries right. An index outside that range writes directly at that key. `table.remove(t)` takes the last entry. With an index in the list it returns that entry and closes the gap. Removing outside the list returns no values. Use signed 32-bit integer positions and writable tables. A shift moves references, keeping nested objects shared. Moving a long tail costs more update work than removing the last entry. If a loop already knows the index, write `items[i] = value` directly. Repeatedly finding the end with `#` or `table.insert` costs more on longer lists.

A string's `#` counts bytes. In a table, `false` is an entry and `nil` makes a hole. With holes, the [chosen boundary](core-vm.md#game-list-boundaries) can skip entries or stop early. Use a separate count when gaps are meaningful.

For a leaderboard, sort the seat numbers so the score table stays indexed by seat. Break ties explicitly. Luau’s sort is unstable.

```luau
local scores = {12, 20, 20, 9}
local order = {1, 2, 3, 4}
table.sort(order, function(a, b)
    if scores[a] == scores[b] then return a < b end
    return scores[a] > scores[b]
end)
local podium = table.concat(order, " / ", 1, 3) -- 2 / 3 / 1
local rank = table.find(order, 1) -- 3
```

Use a dense list and a strict comparison. Game sorts a shallow snapshot of positions 1 through `#t` and copies it back. A hole inside that range fails. Leave the input alone during comparison. Changes there would be overwritten and freezing the destination prevents the copy. Comparisons use the current callback’s work allowance.

`table.find(t, value, start)` starts at 1 by default and stops at the first hole. `table.concat` joins strings and numbers. Both `unpack(t, first, last)` and `table.unpack` return the selected values, including holes. Concat and unpack default to 1 through `#t`. Use `unpack(t, 1, t.n)` to preserve trailing nils from `table.pack`.

`table.create(n)` reserves space for an empty array. Supply a second argument to fill all slots with the same value or reference. `table.move(t, first, last, to, destination)` copies an inclusive range, including nils. Omit the destination to shift within `t`. Overlap works in either direction. Use signed 32-bit indices.

`table.freeze(t)` protects just that table and returns it. Use `table.isfrozen(t)` before freezing it again. The tables reachable through a draw view stay read-only during draw, even behind a shallow freeze.

Use `table.clone` to edit a copy of a placement or a set of [node controls](#draw-an-intact-blender-model). The outer table is writable even when the original is frozen. Nested values still point to the originals. Replace a whole entry to leave the shared data alone.

```luau
local parts = table.clone(ax.view().sample.placement)
parts.box_nw = {visible = false}
ax.model("store", world, {nodes = parts})
```

These are the only Game operations in `string` and `table`. A copy allocates space for all array and hash slots, including unused capacity. Clearing entries can leave capacity allocated. Prefer a small table of changes when the source is large.

The read-only `math` table includes `abs`, `ceil`, `floor`, `round`, `min`, `max`, `clamp`, `sign`, `sqrt`, `pow`, `modf`, `fmod`, `frexp`, `ldexp`, `lerp`, `map`, `noise`, `deg`, `rad`, `isfinite`, `isinf`, `isnan`, `pi`, `tau`, `sqrt2`, `e`, `phi`, `huge` and `nan`. Use numeric arguments.

`math.frexp(x)` splits a finite number into a fraction and a power-of-two exponent. `math.ldexp(x, n)` multiplies `x` by 2 raised to `n`. The exponent must fit a signed 32-bit integer after truncation toward zero. For a score of 13, `local _, e = math.frexp(score)` gives 4. Use `math.ldexp(1, e - 1)` to show the highest milestone reached so far, 8. Handle zero separately.

`math.noise(x, y?, z?)` samples Luau’s smooth 3D noise. Omitted or `nil` Y and Z default to zero. For a drifting HUD label, try `local dx = math.round(18 * math.noise(tick / 51, 0.75, -2.3))`. The same coordinates give the same value without advancing the random stream. Use small fractional steps. Large coordinates lose detail as they round to [32-bit floats](core-vm.md#game-numeric-libraries). AX accepts numbers from −2147483776 inclusive to 2147483584 exclusive.

`math.lerp(start, finish, t)` interpolates between two values. `math.map(x, low, high, first, last)` converts between ranges. Both extrapolate. For a progress bar, keep the input range nonempty and clamp the fraction before drawing.

```luau
local t = math.clamp(math.map(distance, 60, 0, 0, 1), 0, 1)
local width = math.round(math.lerp(0, 120, t))
```

Use `math.sin`, `cos`, `tan`, `asin`, `acos`, `atan` and `atan2(y, x)` in radians. Game uses the [same scalar library](core-vm.md#game-numeric-libraries) in `init`, `update` and `draw`. To turn towards a stick with positive Y pointing up, keep your heading when the stick is at rest.

```luau
local stick = ax.input(slot).vectors[1] -- in update()
if stick[1] ~= 0 or stick[2] ~= 0 then
    local target = math.atan2(stick[2], stick[1])
    local turn = (target - heading + math.pi) % math.tau - math.pi
    heading += math.clamp(turn, -0.04, 0.04)
end
local dx, dy = math.cos(heading), math.sin(heading)
```

`%` and `%=` use Luau's floor rule. For example, `-7 % 3` is `2`. [Room](../examples/pickup/room.luau) wraps its camera path with `% 800`. Use a finite, nonzero divisor. A zero divisor gives NaN. Large ratios and fractional periods are subject to binary64 rounding. `math.fmod(-7, 3)` gives `-1` because it truncates the quotient toward zero.

`math.random()`, `math.random(upper)` and `math.random(lower, upper)` draw from the same session-seeded stream as `ax.random_u16()`. The first form draws a real. The others draw integers in inclusive ranges starting at 1 or the specified lower bound. Use numeric bounds that truncate to signed 32-bit integers. An empty interval or the entire signed range fails. Only the host can seed the stream. Calls made while drawing are discarded.

Use `x * x` for a square or `math.pow(base, exponent)` for a general power. For a gate easing open as `u` goes from 0 to 1, `local gap = 76 + 96 * (1 - math.pow(1 - u, 2))` gives 148 at halfway. Game rejects `^` and `^=` because those operators can [change a branch across machines](core-vm.md#game-numeric-libraries).

Use `bit32.lshift(1, seat - 1)` for a flag per seat. The first three seats give `1`, `2` and `4`. Combine flags with `seen = bit32.bor(seen, flag)` so seeing the same player twice keeps the same bit set. Shift a single bit by 0 through 31.

Use `bit32` for 32-bit masks, shifts, rotations, field operations, bit counts and byte swaps. For example, `bit32.btest(ax.input(slot).buttons.held[1], 0x05)` in `update()` checks whether button 1 or 3 is down. Pass numbers, including signed values. Word arguments must lie in [−2⁶³, 2⁶³), shifts and rotations strictly between −2³¹ and 2³¹. Fractions truncate toward zero. A field starts at bit 0–31 with positive width and must fit in the word. Invalid arguments stop the call. [Numeric checks and build scope](core-vm.md#game-numeric-libraries) apply to this development build.

### Packed Game state

A skill book with 432 flags fits in 54 bytes. Keep it packed and read just the flag you need. This example uses one-based skill IDs from 1 through 432.

```luau
local book

local function init()
    local saved = ax.session().starting_saves[1]
    book = if saved and #saved == 54 then buffer.fromstring(saved) else buffer.create(54)
end

local function learn(id) -- call from update
    if buffer.readbits(book, id - 1, 1) == 0 then
        buffer.writebits(book, id - 1, 1, 1)
        ax.save(1, buffer.tostring(book))
    end
end
```

`buffer.create(n)` starts with zeroes. Use `buffer.len(book)` for the byte count. Assignment shares the same bytes. Converting to or from a string makes an independent copy, including embedded zeroes. [Saves](#save-progress-in-update) take strings. The VM restores buffers with the rest of the game after a correction or draw. A frozen sample table protects the reference. Changes to the bytes during draw last only for that view.

- Byte and bit offsets start at zero. Bit fields start at the low bit of the first byte, span 0–32 bits and can cross bytes. The entire range must fit. A zero-length range can start at the end.
- Use `readu8`, `readi16`, `writeu32` and their signed or unsigned counterparts for 8, 16 and 32-bit fields. Multi-byte values are little-endian and allow unaligned access. Integer writes accept values in [−2⁶³, 2⁶³), truncate toward zero and keep the low bits. Use finite values in range for `writef32` and `writef64`. Reading raw bits as floats can produce infinities or NaNs.
- `buffer.copy(dst, offset, src, first, count)` handles overlap. The source starts at zero by default. Omit the count to copy the rest. `buffer.fill(dst, offset, byte, count)` repeats the low byte, by default through the end. `buffer.readstring(src, first, count)` reads a byte range and `buffer.writestring(dst, offset, text, count)` writes a prefix or the entire string.

Allocate reusable storage during startup. Large transfers consume [Game work and heap space](core-vm.md#game-buffers).

## Game

For a solo game put `entry = "main.luau"` in `ax.toml` and return the three functions below from `main.luau`. Add `actions = [["jump", "button"]]` for a jump button. Read it with `ax.pressed(1, 1)` in `update()`. Neither a session file nor a result call is required.

To play with friends, put `contract = 1` and your `actions` list above `[modes]`. Keep the jump button if you added it. For a game without controls, write `actions = []` explicitly. Omitting `actions` with explicit modes produces a ROM that passes inspection but fails to start with `missing_schema`. Under `[modes]`, put `race = [[1], [2], [3], [4]]`. The largest layout sets the match maximum. To require one human per machine, put `max_local_players = 1` above the tables. See [limits by mode](console.md#players-on-one-console-and-in-the-whole-match). Choose the number of seats in Console. Use ordinary input for car selection, track votes and sitting out a race. Those decisions belong in game code.

**[Run the pickup duel in the Console](console.md#try-the-pickup-duel).** The [project](../examples/pickup/ax.toml) declares `actions = [["move", "button"]]` and `default_params = { spawn_distance = 60 }` before `[modes]` (manifest schema 6). Its [playable entry](../examples/pickup/round.luau), copied to `main.luau` by `ax-devkit copy pickup race`, returns a table with three required functions. None takes a frame delta or returns a score to the host.

| Contract | When it runs | What it does |
| --- | --- | --- |
| `init()` | Once for a fresh session, after context is available | Set up game-owned data. Restoring the initial checkpoint does not call it again. |
| `update()` | Once per simulation tick, including ticks replayed after a correction | Read the tick’s ordered input and update game state. Do not read wall time or tell an external service about a predicted outcome. |
| `draw()` | At presentation cadence; zero calls are valid | Present the read-only `ax.view().sample` without changing authoritative state. Plain `ax-console run` skips drawing. `--check-draw` checks confirmed tick 0. [The draw command](console.md#check-the-final-draw-without-a-display) records the final views. |

To share state with `draw()`, return `{sample = state, init = init, update = update, draw = draw}` from the entry. Update `state` during simulation and read it through `ax.view().sample` when drawing. The optional `sample` table and all tables reachable from it are read-only during `draw()`, even through another reference.

Read the agreed, immutable context with `ax.session()`. Game seeds one random stream from the session before loading the entry. `ax.random_u16()` returns an integer from 0 through 65535. Pickup calls it once in `init()` to choose the pickup position. Keep simulation calls in the same order to reproduce a run. Random calls during `draw()` do not advance the simulation stream.

Use `ax.record("rise").shape` as one [static 3D target](collision-queries.md#bake-a-static-target). This field is `nil` when the record has no explicit shape. Pass the frozen table itself. For a moving target, pass its current pose and geometry in a target row.

During `update`, use [`ax.query`](collision-queries.md) for rays, overlaps and linear sweeps against balls, boxes, [capsules](collision-queries.md#move-a-character), [convex hulls](collision-queries.md#place-a-tapered-crossing), [compounds and triangle meshes](collision-queries.md#identify-a-part) in 2D or 3D. A hit’s optional `part` identifies the child or face. [Check reach](collision-queries.md#check-reach) with `distance` for the gap or `closest` for the gap and surface points. Use [a body sweep](collision-queries.md#move-a-body) to move a vehicle and [a named slope](collision-queries.md#use-a-named-slope) to share the same surface between wheels and shots. To mix nearest rays and sweeps of boxes or capsules, [use `ax.query_group`](collision-queries.md#share-a-target-list) with named `rows` and one shared list of targets. It returns one named hit or `false` for each row. On refusal, read the second return for the reason and the third for a diagnostic. Game chooses the response.

At the start of `draw`, use `ax.view("shared")` for one screen, `ax.view("split")` for side-by-side cameras or `ax.view("grid")` for a camera per local player in rows. Four local players in a grid get four 16:9 views at 1280×720. `ax.view()` reads the current view. Use `v.slot` to identify the viewer, `ax.is_local(slot)` for membership and `v.local_slots[1]` through `v.local_slots[v.local_count]` for the roster. See [local views and preview commands](console.md#local-views).

Use the returned `v.width` and `v.height` in physical pixels. `v.aspect` is their ratio. To keep 28 world units visible across a narrow view, set an orthographic camera's vertical span to `math.max(32, 28 / v.aspect)`. Shared and spectator views cover the full drawable area. Neighboring widths and heights can differ by a pixel. Read these values on each draw, even at the same tick.

Sprites and text start in view-local pixels. Call `local c = ax.canvas(w, h)` once to draw the rest of that view’s HUD in logical units. Earlier drawings keep their pixel positions, including in the margins. Later drawings clip to the fitted canvas and paint over earlier ones. Choose the layout first.

For example, a two-player game can separate the cameras with a two-pixel divider and keep its labels on a fitted grid. Use the local seat order so a player alone on another machine gets no divider.

```luau
local v = ax.view("grid")
if v.slot and v.slot == v.local_slots[2] then
    ax.sprite(1, 1, 1, 1, 1, 0, 0, 2, v.height, 0x030813ff)
end
ax.canvas(160, 180, "uniform")
ax.text(2, "GO", 4, 4, 0xffffffff)
```

Lay out against `w` and `h` in logical units. The fitted rectangle begins at `c.x, c.y` relative to this view's top left, spans `c.width, c.height` pixels and has `c.scale` pixels per unit. `v.fit` selects fractional fit. The default uses an integer scale whenever the canvas fits. See [Room](../examples/pickup/room.luau) for a HUD that grows and rearranges with the view.

By default each view fits separately. With `ax.canvas(w, h, "uniform")`, use the same logical size in each view to get the same scale across this screen. AX fits to the smallest local cell and centers the result in each actual view. For example, four 240×240 canvases in a 1920×1439 grid all use 2× instead of the bottom pair jumping to 3×. At 1920×1440 all four use 3×. Fractional fit also uses the common size. Camera aspect, local seats and remote screens stay independent.

Use `ax.sprite(id, sx, sy, sw, sh, x, y, w, h, rgba[, clip, material])` and `ax.text(font, string, x, y, rgba[, clip, align, material])` with a packed `0xRRGGBBAA` tint. Red, green and blue are **linear** multipliers on the decoded sprite or glyph. Alpha is straight opacity. Each byte runs from 0 to 255. Use `0xffffffff` to keep the source colors and opacity. On opaque white, `0xff766aff` gives about [255, 181, 173, 255] in an sRGB capture. See [check a HUD color](console.md#check-a-hud-color).

Use font 1 for digits and font 2 for printable ASCII. For a solid bar, stretch and tint the white texel at (1, 1) in sprite 1 as shown below. `ax.rect` records an opaque RGB24 rectangle in the draw receipt and draws no pixels.

Round projected positions after converting to canvas coordinates. Sprite and text positions and clip edges must be signed 32-bit integers. Sprite source coordinates must be nonnegative integers. Source and destination widths and heights must be positive integers.

### Inspect shader parameters in draw

[Change a sprite and text palette](canvas-shaders.md) with a Canvas material. For a [Screen effect](screen-shaders.md), call `m.screen("hdr")` or `m.screen("display")` on the material or instance during draw, at most once per stage in each view. For [Surface and direct-light hooks](surface-shaders.md), pass a material or instance as the `shader` of an imported finish in `ax.model` or `ax.mesh`. You can also inspect and change typed parameters without attaching an effect. The following example uses those values in ordinary draw calls.

Add a project-relative file to `ax.toml`.

```toml
[shaders.pulse]
file = "pulse.toml"
```

Create `pulse.toml` beside the manifest. Keep the multiline source and its declarations together.

```toml
domain = "canvas"
version = 1
source = """
fn pulse(x: f32) -> f32 { return x; }
"""
[parameters]
gain = { default = { scalar = 0.25 }, min = 0, max = 1, label = "Intensity" }
tint = { default = { color = [1.0, 0.5, 0.0, 1.0] } }
```

Inside `draw()`, compare the default with a local override. Change `0.25` to `0.5` in `pulse.toml` and export again. The top orange bar grows from 25 to 50 canvas units. The bottom bar stays at 75.

```luau
local m = ax.shader("pulse")
local gain = m.parameter("gain")
local a, b = m.instance(), m.instance()
b.set(gain, 0.75)
local first, second = a.get(gain), b.get(gain)
assert(type(first) == "number" and type(second) == "number")
ax.sprite(1, 1, 1, 1, 1, 10, 10, math.max(1, math.floor(first * 100)), 8, 0xff8020ff)
ax.sprite(1, 1, 1, 1, 1, 10, 22, math.max(1, math.floor(second * 100)), 8, 0xff8020ff)
```

Each `ax.shader` call creates a separate material. Use its parameter handles only with that material and its instances. Each handle exposes `name`, `kind` and `default`. An instance uses its override first, then the current shared value from `m.set(gain, value)`, then the default. Pass `nil` to clear an override. Vectors and colors are copied and frozen. All handles and changes disappear with the draw. Resolve them again after reload. Simulation has no access.

Use ordinary AX asset IDs for shader and parameter names. The declaration domains are `canvas`, `surface` and `screen`. In `default`, specify one of `scalar` (finite f32), `vec2`, `vec3`, `vec4` (arrays of finite f32), `integer` (signed 32-bit), `bool`, `color` (linear RGBA from 0 to 1) or `texture2d` (an ID from `[atlases]`). Optional inclusive `min` and `max` constrain scalars and integers. Use `label` for a control caption. Run `ax-devkit inspect rom game.axrom` and read `shader_block.assets` to see the validated types, defaults and control metadata.

### Draw a bitmap font or inline icons

Use a sprite atlas for letters, score digits or icons. The same sheet can supply sprites and several fonts. Try `ax-devkit copy riders race`. The copy already declares atlas 17. Append this to `race/ax.toml`.

```toml
[fonts.3]
atlas = 17
line_height = 11
baseline = 7

[fonts.3.glyphs]
" " = [3]
"◀" = [9, 0, 0, 8, 8, -1, -7]
"▶" = [11, 8, 0, 8, 8, 2, -5]
"?" = [8, 8, 0, 8, 8]
```

After `ax.canvas` in `race/main.luau`, draw the riders in race order. Run `ax-devkit test race --capture` to check the race and its replay.

```luau
local order = if s.steps[2] > s.steps[1] then "▶ ◀ " else "◀ ▶ "
local _w, h = ax.text_size(3, order)  -- 26, 11 including the trailing space
ax.text(3, order, 80, 45, 0xffffffff, {68, 45, 87, 45+h}, "center")
```

Choose a decimal font ID from 3 up. Map each Unicode character to one of these integer arrays.

| Entry | Meaning |
| --- | --- |
| `[advance]` | Move the pen without painting, as for a space. |
| `[advance, x, y, width, height]` | Copy the atlas rectangle with its bottom on the baseline. |
| `[advance, x, y, width, height, dx, dy]` | Place its top left at the pen plus `dx` and the baseline plus `dy`. Positive y goes down. |

Atlas coordinates start at zero. Give each font a visible `?` rectangle for missing characters. Advances are nonnegative. Rectangle dimensions and line height must be positive. Measure the baseline down from the top of each line, from zero through the line height. A glyph can overhang its advance.

Both calls run in `draw`. Use `\n` for a new line. The default `"left"` starts each line at x. `"center"` subtracts half the line advance rounded down and `"right"` subtracts the full advance. Pass `nil` for the clip to use alignment alone. Clipping trims the painted pixels and leaves spacing intact.

`ax.text_size` returns the widest line advance and the total height of all lines. An empty string measures 0 × 0. Built-in fonts 1 and 2 advance eight units with line heights 10 and 8 respectively. Each call costs four draw units per Unicode scalar, including spaces and line breaks. These bitmaps follow character order without automatic wrapping, shaping or system fonts.

### Fade distant scenery

Pass fog as the last argument to `ax.camera` in `draw`. For a quick comparison, run `ax-devkit copy pickup Ridge` and replace the body of `local function draw()` in `Ridge/main.luau` with this code.

```luau
ax.view("shared")
local fog = {color=0x246878, start=15, finish=288}
ax.camera("perspective", {0,0,0}, {0,0,-1}, math.pi/2, 0.1, 400, fog)
for i, d in ipairs({9, 36, 144, 288}) do
    local size = d * 0.44
    local x = (i - 2.5) * 0.68 * d
    ax.mesh("pickup", {size,0,0, 0,size,0, 0,0,1, x,0,-d}, 0x102030)
end
ax.text(2, "DISTANCE", 8, 8, 0xffffffff)
```

Run `ax-devkit play Ridge first`. Four diamonds have the same paint and apparent size. The nearest stays clear and the farthest takes on the blue-green air color. Remove `, fog` from the camera call and run `ax-devkit play Ridge second` to see all four in clear air.

`color` uses the same linear RGB24 as a light. Give distances in metres with `0 <= start < finish`. The gap must remain a positive normal number in 32-bit floating point. Surfaces stay clear through `start` and fade linearly to the air color at `finish`. The clipping planes do not set these distances. Perspective measures along the ray from the eye. Orthographic measures forward from the plane through the eye, so a wall facing the camera fades evenly across its width.

Each local view can choose its own fog or omit it. Omission and `nil` both mean clear air. Mesh paint and emission fade before tone mapping. Glass transmits the already fogged scenery. The sky background, sprites and text stay clear. Fog does not affect projection, shadow casting or simulation.

### Follow a world point with a label

During `draw`, choose the layout and set the camera first. `local x, y = ax.project({wx, wy, wz})` returns fractional pixels from the top left of this view. X increases right and Y increases down. Leave out any split-screen offset. With no custom camera, the call uses the same default camera as the renderer.

Both results are `nil` behind the camera or outside the frustum. The top and left edges belong to the view. The bottom and right edges do not. A point behind a wall can still project. The call never reads depth or tests for occlusion.

Try this in `draw` in a copy of Room. The camera below follows the cube for two local players and looks toward the origin for one. The label follows the cube in either view. Convert the pixel coordinates through the returned canvas fit, including its margins on odd-sized displays. If the HUD already uses a canvas, reuse its fit.

```luau
local v = ax.view("shared")
local cube = ax.record("cube")
local m = cube.world
local center = if v.local_count == 1 then 0 else m[10]
ax.camera("orthographic", {center,3,5}, {center,0.5,0}, 5, 0.1, 30)
ax.mesh(cube.mesh, m)
local x, y = ax.project({m[10], m[11], m[12]})
local c = ax.canvas(320, 180)
if x and y then
    local col = math.floor((x - c.x) / c.scale + 0.5)
    local row = math.floor((y - c.y) / c.scale + 0.5)
    ax.text(2, "P3", col - 8, row - 4, 0xffffffff)
end
```

### Game editor setup

Use `ax-devkit types` from the same kit as your Console. It prints the [Game declarations](ax-game.d.luau) with a signature, callback restrictions and a short example for every `ax` call and the global `random_u16` alias. This file is editor input only. Leave it out of `ax.toml`, imports and game code. Replace it when changing kits. To identify the exact pair, run `ax-devkit --version` and `ax-console --version` and compare their executable hashes with your kit.

With both applications on PATH, run `ax-devkit copy pickup race` and enter `race`. On Windows PowerShell pipe the copy command to `Out-Host` to wait for it. Save the declarations without a byte order mark. These commands replace an existing definitions file.

- PowerShell (including Windows PowerShell 5.1) — `ax-devkit types | Set-Content -Encoding ascii ax-game.d.luau`
- Bash — `ax-devkit types > ax-game.d.luau`

**Check a project.** Run `ax-devkit validate duel` from the parent of a saved game. It checks the Game entry and reachable imports, asset declarations, scene, recordings and other inputs. It also checks a supplied session and test cases. It leaves the project and any previous ROM alone. Use `--json` to read `errors`, `warnings` and `skipped`. Errors give a nonzero exit status.

For type checking, supply a trusted [luau-lsp 1.71.0](https://github.com/JohnnyMorganz/luau-lsp/releases/tag/1.71.0) executable. The analyzer runs locally with your user permissions. AX prepares a temporary copy of just the linked Game sources and the definitions for this kit. Diagnostics refer to your original files, including calls through `--@import`. The checker follows each file’s Luau mode. An ordinary editor checking a single file can still report an imported name as an unknown global.

```sh
ax-devkit copy pulse duel
ax-devkit validate duel --luau-lsp /path/to/luau-lsp
ax-devkit test duel
```

On Windows use a path such as `"C:\Tools\luau-lsp.exe"`. Only validation with this option runs the analyzer. Warnings and type errors are static findings. Export still decides whether the whole game fits. Run `ax-devkit check duel smoke` in a fresh location to try the first 14 ticks, then use the game's scenarios to exercise play and rollback.

**Try completion in Neovim 0.13.0.** Start `nvim --clean main.luau` in the project directory. Run the following as one editor command. It starts the standard Luau server for this buffer without running any project code or plugins.

```vim
:lua vim.lsp.start({name="luau-lsp",cmd={"luau-lsp","lsp","--stdio","--definitions=@AX="..vim.fn.fnamemodify("ax-game.d.luau",":p")},root_dir=vim.fn.getcwd(),settings={["luau-lsp"]={platform={type="standard"},sourcemap={enabled=false}}}})
```

1. In `update`, type `ax.` and press **Ctrl-X Ctrl-O**. Try `ax.input(1).buttons.` the same way to find `held`, `pressed` and `released`. Use **K** on `input` to see the slot, `AXInput` result and update restriction. Undo the edits.
2. For a diagnostic, open a new buffer with `:new help-check.luau` and repeat the command above. Enter the two lines below without saving. Expect an error on line 2 at column 8. Correct `inpt` to `input`. The diagnostic clears.
3. Restart the editor and server when changing definitions. To check the difference, start without the `"--definitions=@AX="..vim.fn.fnamemodify(...)` argument. AX completions disappear and `ax` becomes an unknown global. Restart with the full command to restore them. In the parent directory run `ax-devkit test race --scenario late` with the matching Console.

```luau
--!strict
return ax.inpt(1).buttons.held[1]
```

Use the checking mode appropriate for your source. Nonstrict inference can miss member errors. In strict code, luau-lsp 1.71.0 can reject a valid partial options table inside an overload. Name its type to check the fields directly. For `ax.query_group` use `AXRays`, `AXSweeps` or `AXRows` for mixed casts. Check for a miss or missing contact points before reading them. For lights and paint in `draw`, try these declarations.

```luau
local lamp: AXPoint = {position={0,3,0}, range=8}
ax.light("point", lamp)
local paint: AXPaint = {roughness=0.35, metallic=0.8}
ax.mesh("bell", world, paint)
```

**Scope and errors.** Game definitions describe AX calls. They exclude [Editor](#editor-and-authoring), [System](#system) and fixture globals. Upstream suggestions can include unavailable builtins. Check [profile availability](luau-profiles.md) and run your game. A source import alias, sample contents, asset IDs, compact positional rows, array lengths and numeric ranges depend on the project. Static types cannot enforce frozen values, callback timing, device grants or budgets.

Unless a return is shown, a command returns no values. Using the wrong callback or an invalid argument normally stops that callback with a Game error. `ax.view()` returns nil outside draw. A missing `ax.record("west")` returns nil. `ax.query` and `ax.query_group` report ordinary refusals with nil and a [reason](collision-queries.md#results-and-validation). For a successful `ax.query_group` call, a missed row is `false`. In a compact `ax.query` batch a missed row is an empty list. Empty lists are truthy in Luau, so check `hits[i][1] == nil`. Get the first failure and its tick from the Console report.

### Game source

Use UTF-8 Luau with LF or CRLF. Type annotations, generics, casts, methods, `continue`, conditionals, escaped and long strings, long comments and binary, hexadecimal and exponent literals work without new library grants. `--!strict` does not run a type checker. Numeric `for`, `//` and `//=` remain available.

Use `ipairs` directly in the loop to visit an array in order. [Winch](../examples/winch/main.luau) uses the same target list for scoring and drawing.

```luau
local rig = ax.nodes("courier")
local upper = {"Chest", "Head"}
local joints = {}
for i, name in ipairs(upper) do
    joints[i] = assert(rig.index[name], "Expected a unique joint")
end
```

The loop starts at index 1, reads each entry as it goes and stops at the first `nil`. It visits `false` and skips named fields. If gaps are intentional, use a numeric loop with explicit bounds. After `in`, call `ipairs(items)` for an array, [`utf8.codes(text)`](#game-strings-numbers-and-tables) for code points or `string.gmatch(text, pattern)` for captures. Use these globals directly. Game excludes aliases in this position, manual calls to `ipairs`, `pairs`, `next` and bare `in items`.

For a working multi-file Game, run `ax-devkit copy pulse duel`. The first line of [main.luau](../examples/pulse/main.luau), `--@import hit beam`, binds `hit` to the first value returned by [beam.luau](../examples/pulse/beam.luau). Put the module beside the entry and start it with `--@module game 1`. The first word after `--@import` names a local variable. Use an ASCII letter or underscore followed by letters, digits or underscores. Mixed case works, for example `--@import checkHit beam`. The second word names the module. Use a lowercase file stem without a path or extension. The development linker resolves [fixed imports](adr/0014-offline-modules.md) at export and each Game evaluates the module once at load. Give each directive its own comment line. Runtime `require` is unavailable. Run `ax-devkit test duel --scenario dodge` to exercise the imported hit test.

Game reserves `require`, `loadfile`, `loadstring`, `dofile` and `class`. It rejects other forms of generic iteration, `^`, `^=`, attributes, `--!native` and `--!optimize`. These are admission restrictions, not Luau syntax errors. Export checks each reachable file and the single linked entry without running it. Reading a ROM checks framing and text; starting Game checks the entry again inside the bounded compiler worker. Supplied bytecode is not accepted.

### Read actions in `update()`

In `update()` only, `ax.held(slot, button)`, `ax.pressed(slot, button)` and `ax.released(slot, button)` return booleans for one button. Slots start at 1. Number buttons from 1 to 64 in button declaration order, skipping other action kinds. Invalid indices raise an error; undeclared buttons in range return `false`.

The [playable round](../examples/pickup/round.luau) uses `ax.held(slot, 1)` for movement. A tap can set both edges even when the button ends up unheld. [Prediction](adr/0009-input-prediction.md) carries held state without repeating edges.

`local s = ax.input(slot)` gives the same read-only [tick sample](adr/0002-player-input.md#development-sample-209). Declaration order **within each kind** assigns bits or array positions. Undeclared fields are zero. Comparing an entire button word to `1` misses the first button when another bit is also set.

| Field | Value |
| --- | --- |
| `s.buttons.held`, `s.buttons.pressed`, `s.buttons.released` | Each mask is two unsigned 32-bit words: `[1]` for bits 0–31, `[2]` for bits 32–63. A tap can set both edges in one tick. |
| `s.vectors[i]` | Signed X and Y at `[1]` and `[2]`, within radius 32767. |
| `s.scalars[i]` | Unsigned travel, 0–65535. |
| `s.deltas[i]` | Signed X and Y displacement at `[1]` and `[2]`, −32768–32767 per axis. Apply once per tick, not per redraw. |

For vectors, scalars and deltas, `i` is 1 or 2. With look and wheel declared as deltas in that order, read `s.deltas[1]` for look and `s.deltas[2]` for wheel. To report a score, pickup calls `ax.finish_match({scores = score})` in `update()`. Only a [confirmed result](adr/0006-gameplay-lifecycle-and-multiplayer.md#when-an-outcome-may-leave-the-simulation) leaves Game.

### Save progress in update

Read `ax.session().starting_saves[slot]` in `init()`. Each one-based slot has a binary string or `nil` for no save. The empty string is a saved value. Loop from 1 to `ax.session().player_count` because there may be gaps. These initial values stay frozen. Keep current progress in your own game state.

[Pickup](../examples/pickup/round.luau) stores a format digit and the winner’s streak, capped at five. It validates both on load. At the finish it calls `ax.save(slot, "1" .. tostring(duel.streak[slot]))` and uses `ax.clear_save(loser)` when a streak ends. Run `ax-devkit copy pickup race` and `ax-devkit test race --scenario late` to see how the winning slot changes after correction.

For a fixed layout, use `string.pack` and `string.unpack` with an explicit byte order. For example, save a version byte and a little-endian 16-bit coin count in `update` with `ax.save(1, string.pack("<BI2", 1, coins))`. In `init`, read it like this.

```luau
local bytes = ax.session().starting_saves[1]
local coins = 0
if bytes and bytes:len() == string.packsize("<BI2") then
    local version, value = string.unpack("<BI2", bytes)
    if version == 1 then coins = value end
end
```

`unpack` returns the next byte position after the fields. The optional starting position is one-based. `packsize` needs a fixed layout, so check length-prefixed or zero-terminated strings separately. Pack integers within signed 64-bit range even for unsigned formats and use exact values within 53 bits of precision. Floats must be finite and fit their field. Keep format strings free of NUL, which ends the format. All three functions also work as methods of the format string.

- Call `ax.save` or `ax.clear_save` only in `update()` for a valid player. The last request for that slot on that tick wins. AX discards wrong predictions and publishes only confirmed changes. Leaving a game never creates a request.
- Version and validate your own bytes. Allow up to 65,536 bytes per slot, including your version. Binary zero is fine. Encode at milestones instead of on every tick. Use `string.char(version, item, count)` for three byte-sized fields.
- Every player’s starting bytes are visible to the game. Keep personal data out. The [Windows launcher](console.md#local-progress-on-windows) loads and stores progress. In a private room, all peers get every participating player’s full save for this cartridge. Only the owning Console writes that slot after confirmation. Load [test saves](console.md#testing-with-saves) in a project or replay without writing any profiles.

For a small field, read one byte with `bytes:byte(i)`. To scan many item IDs, read short runs and reuse the returned values. This example counts occupied slots in a bag where zero means empty. Luau clips the last read at the end of the string.

```luau
local function occupied(bytes)
    local count = 0
    for i = 1, bytes:len(), 64 do
        local ids = {bytes:byte(i, i + 63)}
        for _, id in ipairs(ids) do
            if id ~= 0 then count += 1 end
        end
    end
    return count
end
```

A range returns one value per byte. Reading an entire save into a table can consume much more memory than the save itself. Test with your full roster. Check `limits.load.init_work` and `limits.load.init_heap_peak_bytes` in the report. `limits.load.remaining_work` shows how much of the [shared startup budget](console.md#load-cost) remains after restoring those saves.

### Suggest controls and show live prompts

Declare actions in `ax.toml` before any tables. Add optional entries under `[controls]` by exact action name. Players can change button bindings in [Console Controls](console.md#local-controls-on-windows).

```toml
entry = "main.luau"
actions = [["walk", "vector"], ["bolt", "button"], ["shield", "button"]]

[controls]
walk = {description = "Move your hero."}
bolt = {key = "1", mouse = "Left", pad = "South", description = "Fire a bolt."}
shield = {key = "2", description = "Hold to block."}
```

Any action can have a nonblank, single-line description. Only buttons accept `key`, `mouse` and `pad`. Leave out a device to use its usual assignments. A suggestion swaps with a displaced default on that device. Two explicit suggestions cannot claim the same control. Suggestions use physical positions and ignore case.

- Keys include A–Z, 0–9, Space, Tab, Enter, ShiftLeft, ShiftRight, ArrowUp, ArrowDown, ArrowLeft, ArrowRight, Comma, Period, Slash, Backslash, Semicolon, Quote, BracketLeft, BracketRight, Minus, Equal, Backquote, Home, End, PageUp, PageDown, Insert, Delete, F1, F3, F4, F6, F7 and F12. A first movement vector reserves WASD, a second reserves the arrows. Unavailable keys fall back to the Console layout.
- Mouse buttons are Left, Right, Middle, Side1 and Side2. Console routes the mouse to the local seat that owns it.
- Pad buttons are South, East, West, North, LB, RB, L3, R3, D-up, D-down, D-left, D-right, Menu, View, LT and RT.

For the pad’s **Start** button, declare a button action named `menu` and set `menu = {pad = "Menu"}` under `[controls]`. For **Select**, try a `map` action with `map = {pad = "View"}`. Both are ordinary, remappable game actions. The Console’s [local pause](console.md#pause-a-local-game) leaves both available to your game.

Read prompts in `draw()`. On a shared screen, use the slot for each player whose prompt you draw.

```luau
local slot = ax.view().local_slots[1]
local key = slot and ax.binding(slot, "bolt")
ax.text(2, key or "Fire", 12, 12, 0xffffffff)
```

`ax.binding(slot, action, index?)` returns a display string. The index starts at 1 and defaults to 1. Ask for 2, 3 and so on to show alternatives. It returns `nil` for a remote player, an unknown action, a missing binding, or a display without live controls such as a replay. Keep using action samples in `update()`. See [Pulse](../examples/pulse/ax.toml) for defaults and [Cue Desk](../examples/cue/main.luau) for prompts.

### Choose the local mouse mode in `draw()`

```luau
ax.mouse_mode(if paused then "free" else "captured")
```

Use `"free"` for menus, `"confined"` to keep a visible cursor in the window, or `"captured"` to hide the cursor for continuous relative look. Keep reading the same delta actions in `update()`. Confinement adds no absolute pointer coordinates.

Request the mode each draw. The last call within a view wins. For split screens, the first local view that makes a request chooses the window's mode. If all views omit it, the cursor is free. Only live Windows play with an active mouse binding applies this request. It never grabs a cursor during simulation, headless checks or replay.

### Play samples in `update()`

Declare effects in [`ax.toml`](console.md#check-the-game-mix) under `[samples]`. The root `mesh` value and the keys in `[meshes]`, `[models]`, `[samples]`, `[streams]` and `[trackers]` share one set of asset IDs. Name a model `bell` and its sound `bell_hit`, for example. Sprite atlases have separate numeric IDs.

Give each playback event a numeric ID that you can reproduce on a corrected tick. Here a pilot keeps one motor running and can fire while moving.

```luau
ax.listener({x, y, -20}, {1, 0, 0}, pilot)
if moving then
    ax.loop(pilot, "drive", {position={x, y, 0}, distance=55, gain=0.17, pitch=0.9})
end
if justFired then
    ax.sound(100 + pilot, "fire", {gain=0.22, pan=-0.3})
end
```

- `ax.sound(id, sample, options?)` plays the whole recording once, ignoring any loop range. Reusing an ID on the next tick fires another shot. Keep IDs unique within one tick and kind. IDs are integers from 0 through 4294967295.
- `ax.loop(id, sample, options?)` starts at frame zero, then repeats the declared interval or the whole sample. Issue it each tick. The same ID and sample keep their playhead as options change. Omit the call for a tick to stop, or choose a different sample to restart.
- `ax.listener(position, right, slot?)` sets the ear for this tick. Supply three numbers in each array and a nonzero right vector. Supply at most one listener per slot and one common listener with no slot. The Console selects the first local slot, then the common listener if that slot has none, then the origin facing right along +X. A spectator uses the common listener or the origin. Emit for all players during simulation. Cameras and split views never multiply a sound.

Options are copied at the call. `gain` is a nonnegative multiplier, `pitch` a positive playback speed. Both default to 1. `pan` ranges from −1 (left) through 0 (unchanged) to +1 (right). A positioned source uses the direction along the listener’s right vector plus pan, clamped to that range. Center keeps both channels at full gain. A hard pan attenuates the opposite channel to silence. Beyond `distance` (positive, default 1), gain falls by the ratio of that distance to actual separation. `distance` requires `position`. A shot stays at its launch position. A loop can move.

Use `listener_gain` on a sound or loop when listeners should hear the same source at different volumes. Pass a table keyed by player slot. Multipliers range from 0 (silent) to 1 (unchanged). Omitted slots and spectators use 1. The mixer applies the selected slot's multiplier to `gain` even when that player uses the common listener position. Emit one cue in `update()` with the decisions for all players.

```luau
-- The game has checked which side of the door player 2 is on.
local levels = {[2] = if blocked then 0.25 else 1}
if stepped then ax.sound(33, "step", {position=foot, listener_gain=levels}) end
ax.loop(8, "fan", {position=vent, listener_gain=levels})
```

A shot keeps its launch gains. Change the gains on a loop each update to follow a moving door. A silent listener still hears the loop at the correct playback position when the sound returns.

Only confirmed ticks reach the device. A correction replaces the entire predicted tick, including any cancelled shot or changed parameters. Pending network confirmation delays playback. A later update cannot retract an audible one-shot. Game code never reads the device, PCM or playback position. Try the two pilots in [Pulse](../examples/pulse/main.luau) and [check the bank shot](console.md#check-the-game-mix).

### Start a soundtrack in update

Declare a recording or a self-contained [MOD, S3M, XM or IT module](adr/0004-cartridge-budget-and-export.md#envelope-5-native-tracker-music-322) in `ax.toml`. Recordings and modules can live in project subfolders. The recording below has a 16-second loop. Use `ax-devkit inspect rom FILE` to check its frame count after import.

```toml
[streams]
harbour = {source="harbour.wav", usage="ambience", loop=[0,768000]}

[trackers]
battle = "audio/scores/lantern.mod"
```

```luau
if roundStarted then
    ax.music(1, "harbour", {gain=0.35})
elseif roundEnded then
    ax.stop_music(1)
end
```

Call once on each transition. Start again on rematch. The same confirmed tick drives all local views. Persistent music keeps playing across updates without a call. Use a separate numeric ID for independent dialogue. The rules for IDs match sample voices. Issue at most one music command per ID per update.

- `ax.music(id, track, options?)` starts a song or recording. Reusing an ID with the same playing track sets its options without restarting. A different track on that ID replaces the old one. Other IDs continue.
- `gain` defaults to 1 and must be finite and nonnegative. By default a declared loop plays the introduction once and repeats the half-open interval. Without a loop the track plays once. Set `loop=false` to play the whole recording once, or `loop=true` to repeat the declared interval or the entire recording.
- For a stream, `seek` is a zero-based frame after encoder trim. Use an integer before the end of the stream and before the loop end when looping. Set it only when you want to jump. For example, `ax.music(1, "harbour", {gain=0.35, seek=96000})` jumps to two seconds. Seeking to zero restarts a playing track.
- For a module, `seek` is a zero-based **order** in the song’s pattern list. While another track is playing on ID 1, `ax.music(1, "battle", {seek=1, loop=true, fade=24000})` crossfades to the second entry of `battle` and follows the tracker's own tempo and effects. If `battle` is already playing on that ID, it jumps immediately. A jump starts at the entry point without playing earlier notes. Playback starts in the first sequence by default. An explicit order selects its sequence. The end marker is not a position. By default the song stops at the first complete sequence repeat. `loop=true` follows the authored restart. Instrument loops play in either mode.
- `fade` is the transition length in frames, default zero. A first start fades in, a level change ramps the existing gain and a replacement crossfades two independent players. With `battle` declared, `ax.music(1, "battle", {fade=24000})` changes tracks over half a second. A seek jumps immediately. `ax.stop_music(id, fade?)` ends the track now or fades to silence. Stream positions and all fades use 48,000 frames per second. The Game clock advances at 120 ticks per second.

Try `ax-devkit copy cue band` and `ax-devkit test band --scenario encore`. Listen to `case-0/mix.wav` in the test folder. The [editable Game](../examples/cue/main.luau) scores from its own beat clock. No device, player cursor or decoded data is visible to Game. See [mix checks](console.md#check-the-game-mix) for cue logs and playback budgets.

### Use a Blender material

Export indexed triangles. For several objects or moving parts, see [intact models](#draw-an-intact-blender-model). In `ax.toml`, add `[meshes]` with `sign = "sign/mesh.gltf"` or `sign = "sign/mesh.glb"`. Use a separate folder for each ID. For glTF Separate, keep `mesh.bin` and the PNG files alongside `mesh.gltf`. GLB embeds them. Use **Assets → Refresh** after a re-export. Use **Orbit** to check each side.

```luau
local world = {1,0,0, 0,1,0, 0,0,1, 0,0,0}
ax.mesh("sign", world)                        -- use the imported material
ax.mesh("vane", world, nil, "clip-0", seconds) -- same for a skinned mesh
ax.mesh("mine", world, {glow = if armed then 0.36 else 0})
```

Use `{glow = strength}` inside `draw` to brighten one instance while keeping its imported paint, maps, authored emission, opacity and face settings. AX adds the painted color times this nonnegative, finite strength. Zero looks like omitting the argument. This affects the surface itself and casts no light on its neighbors. For a skinned mesh, put the clip and time after the glow table.

Use `glow` alone in the material argument to keep the imported finish. To [dim or tint individual finishes](#switch-a-display-or-tint-a-uniform), pass `materials` in the options. An RGB24 number or a regular material table replaces the imported finish. The single-mesh form also accepts `ax.mesh(x, y, z)`. Without an imported material the default is white with roughness 0.8 and metallic 0.

A computed mesh ID can only select immutable geometry declared in `ax.toml`. Game cannot create or fracture meshes at runtime. For a breakable box, declare `box` and `box_broken` under `[meshes]`. Track damage in `update` and use the same `broken` flag for collision and line-of-sight checks. Expose the flag in `sample` so `draw` can switch meshes while keeping the same 12-number affine transform.

```luau
local id = if ax.view().sample.broken then "box_broken" else "box"
ax.mesh(id, world)
```

Keep **Normals** enabled. Export the UV set your material uses. For normal maps, include **Tangents** to keep an authored frame. If the file omits them, DevKit derives them from the triangles, normals and UVs. If a face has no usable UV direction, check its UV area or supply tangents. DevKit normalizes rotations and directions and aligns tangents to the surface. If it names a vertex or node, check for a zero direction, a tangent parallel to the normal, a sign other than ±1 or an invalid rotation. Use one UV set and Repeat sampler per material. Each image keeps its own size. A 2048×1024 color map can use a 512×512 normal map. When sizes differ, `ax-devkit inspect rom` lists `images.layer_sizes` in layer order. Set magnification and minification independently to nearest or linear. AX uses a single texture level. Enable **Backface Culling** for a front-only sheet or leave it off to light both faces.

For a sign or cartoon surface that keeps its color as the lights move, use glTF `KHR_materials_unlit`. AX multiplies the base color, base texture and vertex color and respects the alpha mode and sides. This finish can omit normals. A lit replacement then uses the face normal.

Run `ax-devkit inspect rom game.axrom` to check factors, sides, sampling, clips and the four `maps` entries. An unlit finish shows `"unlit": true`. Zero means a map is absent. A solid color needs no image.

For a replacement finish on a single primitive, look up its ID in `meshes`. Each of `base_map`, `orm`, `normal` and `emissive_map` takes a **one-based image layer on that mesh** from 1 through `images.layers`. Use the local layer number even when `layer_sources` points to shared pixels. Omit fields for unused maps. If `images` is null, draw with a color such as `{base=0xffffff}` or import a textured model with UVs. Room’s `block` has no image layers. On a model with several primitives, leave the finish out to keep each part’s maps or use a solid replacement.

| Map in order | What it controls |
| --- | --- |
| Base color | sRGB paint and linear opacity. Linear vertex color (`COLOR_0`) multiplies the paint. Opaque materials ignore alpha. |
| ORM | Red is occlusion, green is roughness, blue is metallic. |
| Normal | Tangent-space surface direction. |
| Emissive | sRGB light independent of the paint. Ignore alpha. |

For a lit screen, connect the same image to Base Color and Emission or give the screen its own emissive image. AX keeps the linear emissive factor including `KHR_materials_emissive_strength`. The same image can appear twice in `maps` and occupy one layer. A tube can emit a constant color without any textures. To replace a finish in Game, use `{base=0, emission={0.7,0.93,1}}` for a light on black paint, or `{base_map=1, orm=2, normal=3, emissive_map=4, emission=0.5}` for four assigned layers with half-strength emission. See [material fields and defaults](render-measurements.md#pickup-material-v1-standard-slots-43).

For subtle detail on wet glass, keep the [normal map scale](https://github.com/KhronosGroup/glTF/blob/main/specification/2.0/schema/material.normalTextureInfo.schema.json) in the glTF. A scale near 0.15 softens the surface. Zero leaves it smooth. Adjust `occlusionTexture.strength` from 0 to 1 to control indirect shading. Neither setting rewrites the image. The [thin glass profile](https://github.com/nethercore-systems/nethercore-ax/blob/main/docs/adr/0003-rendering-and-shader-contract.md#ax-gltf-material-profile) fixes IOR at 1.5. A file can include `KHR_materials_ior` in `extensionsUsed`. For example, a pane authored at 1.49 keeps its transmission and reflections at AX's fixed 1.5. Workshop shows the first change on open. See **Assets → Warnings** or the DevKit export report for each affected material and value. If `extensionsRequired` includes `KHR_materials_ior`, export stops because that finish needs an adjustable index.

Use [KHR_materials_specular](https://github.com/KhronosGroup/glTF/tree/main/extensions/2.0/Khronos/KHR_materials_specular) for plastic, glass or painted surfaces. Set `specularFactor` from 0 to 1. The strength texture uses **alpha**. The tint texture uses **sRGB color** and multiplies the linear `specularColorFactor`. They can share an image. Metal still reflects the base color. In Workshop’s ROM inspector, layer zero means the value comes from the factor alone.

Use [KHR_texture_transform](https://github.com/KhronosGroup/glTF/tree/main/extensions/2.0/Khronos/KHR_texture_transform) to tile, rotate or move each map independently. For example, two signs can pick different areas of the same sheet. The extension’s `texCoord` overrides the texture’s UV set. All active maps on one material must select the same set. A Game material replacement or pixel `source` rectangle uses the mesh coordinates directly.

Within a rigid model several finishes can share images. `layer_source` names the earlier part supplying the images. `material_source` supplies the entire finish. The inspector shows each part’s resolved settings. See [import limits and color rules](render-measurements.md#pickup-import-v1-static-gltf-and-glb-318).

Use `KHR_materials_variants` to choose a finish at import without duplicating geometry. In `ax.toml`, put each glTF or GLB mesh or model ID under `[material_variants]`. Select an exact unique variant name or a one-based number. In this example the sign uses `Blue` and the bench uses the second variant in its file.

```toml
[material_variants]
sign = "Blue"
bench = 2
```

The selector works with the root `mesh` and `mesh_source` and with glTF or GLB entries in `[meshes]` and `[models]`. `mesh.json` has no variants. Omit an asset’s entry to keep its original assignments. Any primitive without a matching assignment also keeps its original material, if present. Reopen the project after editing `ax.toml`. Use **Assets → Refresh** after changing the model file.

AX checks the material records and mappings for every finish. The selected finish determines which UV sets a primitive needs. For example, a mesh with only `TEXCOORD_0` can use a finish that samples UV set 0. Selecting a finish with `baseColorTexture.texCoord = 1` fails with `missing TEXCOORD_1`.

Declare the extension in `extensionsUsed`. You may also list it in `extensionsRequired`. AX reports an error for ambiguous names, unknown choices and invalid mappings. When two names match, select by number.

Use glTF `OPAQUE` for solid surfaces, `MASK` for cutouts such as grilles and leaves, and `BLEND` for alpha blending. For a cutout, AX multiplies base factor alpha, base texture alpha and vertex alpha. At or above `alphaCutoff` (default 0.5) the pixel is solid and writes depth. Below it the whole pixel disappears, including emission. The background remains visible even if drawn later. A cutoff of zero keeps every pixel. Use a positive normal 32-bit float for any other threshold. Inspect `material.alpha_cutoff` on the exported part. To keep its cutout, draw with the imported finish.

### Draw a saved finish

In a ROM with [verified material output](texture-generation.md#what-a-project-saves), each bound placement exposes a read-only `record.material` table. It maps one-based mesh slots to material IDs. Unbound records have `nil`. Use the original table, even when drawing the mesh at a different position. Two copies can share a position and still wear different colors.

```luau
local r = ax.record("left")
if r and r.mesh then
    ax.mesh(r.mesh, r.world, r.material)
end
```

Omitting the argument keeps the imported finish. You can pass another record's table for the same mesh. With `ax.model`, use `material` for the saved selection and `materials` for per-slot tint, emission and [Surface shaders](surface-shaders.md). Both work with independent poses and clips.

Each selected slot replaces its whole set of maps. Missing maps use glTF defaults. Numeric factors, UV transforms, sampling and alpha settings still come from that slot. A zero emissive factor stays dark even with an emissive image. In `ax-devkit inspect rom`, follow `scene.records` to `material_block.outputs` for image layers and `material_block.views` for the resolved primitive and factors.

### See through a glass surface

For a window or lens, use glTF `KHR_materials_transmission`. Leave coverage `OPAQUE` for an unbroken pane. Set `transmissionFactor` to 1 for clear glass or to 0 for ordinary paint. The optional texture multiplies the factor by its linear red channel. Inspect `material.transmission.factor` and `map` in the ROM. Map 0 uses the factor alone. Zero transmission omits the entry.

Draw the imported finish with `ax.model("window", world)` or `ax.mesh("window", world)`. Give the glass something to reflect with a [sky](#light-a-scene-with-a-sky) or lights. Set metallic to zero. Base color tints the view and roughness softens detail behind the pane. Reflections remain at full transmission. Use `MASK` for holes or `BLEND` for partial coverage.

AX models a thin sheet at IOR 1.5. Each camera takes [one copy of the scene](render-measurements.md#thin-glass-655) before its first transmitting surface. Stacked panes sample that same picture. A nearer solid pane replaces the farther tint, and a blended object between panes can disappear behind the nearer one. Transmitting pixels receive shadows but cast no solid shadow.

### Draw smoke and sparks

Draw a mesh with a material table to set its opacity or add light to the picture. For example, use two sheet meshes with soft edges in the alpha channel of their first image.

```luau
ax.mesh("smoke", smokeWorld, {base=0x818181, base_map=1, opacity=0.45})
ax.mesh("spark", sparkWorld, {
    base=0, base_map=1, emission={4,1,0.2}, blend="additive",
})
```

Use one textured card for several impacts. For a 512×384 sheet with four columns of 128×128 cells, the spark in column three, row three starts at pixel (256,256). Declare the card in `[meshes]`. Its glTF base image supplies the sheet. A HUD atlas declaration is unnecessary.

```luau
ax.mesh("flash", world, nil, {source={256,256,128,128}})
```

Pass `source={x,y,width,height}` in the final options table, after the material or after the clip and time. Use whole pixels from the top left, starting at zero, and positive extents that fit every active map. Selecting only a larger image in a replacement material lets you use its full area. AX maps UV (0,0) through (1,1) onto that rectangle for every active map and clamps to its edge texels. Omit `source` for normal repeating UVs. The card needs one mapped primitive. A hierarchy can place it repeatedly. Image numbers on different primitives are independent.

For moving cameras, start with an XY card facing +Z with corners at (±1,±1). Here the camera is level, looking toward the origin from the direction `{sin(yaw),0,cos(yaw)}`. Call this from each view's draw with that camera's yaw. The half-size is in metres.

```luau
local function puff(x, y, z, yaw, radius, cell, alpha, spark)
    local c, s = math.cos(yaw), math.sin(yaw)
    local pose = {radius*c,0,-radius*s, 0,radius,0, s,0,c, x,y,z}
    local region = {128*(cell%4), 128*(cell//4), 128, 128}
    local paint = {base_map=1, opacity=alpha}
    if spark then
        paint.base, paint.emission, paint.emissive_map = 0, {4,2,1}, 1
        paint.blend = "additive"
    end
    ax.mesh("flash", pose, paint, {source=region, cast_shadow=false})
end
```

In `update`, record the contact position and birth tick once per impact in the game sample. For a trail, save a few positions along the moving path with their own ticks. Replace the oldest when full. In `draw`, read each corrected record and skip expired ones. For example, use the first eight cells for expanding smoke and a short spark on top.

```luau
local age = now - hit.tick
if age >= 0 and age < 48 then
    puff(hit.x, hit.y+age*0.012, hit.z, yaw, 0.2+age*0.01, age//6, 1-age/48, false)
    if age < 6 then puff(hit.x, hit.y, hit.z, yaw, 0.45, 10, 1-age/6, true) end
    local t = age / 120
    for i = -1, 1 do
        ax.mesh("chip", {0.03,0,0, 0,0.03,0, 0,0,0.03,
            hit.x+i*t, hit.y+1.8*t-4.9*t*t, hit.z}, 0xffbc52)
    end
end
```

Declare `chip` as a small fragment mesh. The same record drives the flash and fragments on both cameras. Correction replays update, so a retracted hit leaves no emitter to stop. Each source rectangle adds four mesh work units. The Luau calculations and each submission also share the 40,000 work units per view. Check `graphics.last_frame.draw_work` and `blended_instances` with `check-texture`.

The default `blend="alpha"` covers the background in proportion to the final opacity. With `blend="additive"`, opacity scales the light added to the background. A spark behind smoke looks dimmer. A solid wall hides both.

AX orders the layers for each camera. At equal depths the later call appears on top. Sorting uses the center of each primitive’s bounds along the view direction, including joint motion. Intersecting sheets and triangles inside one primitive can still appear out of order. Split large crossing surfaces into separate parts or use cutouts for hard edges.

### Light a view

With no light calls, AX lights standard materials from above with a weaker light on the other side and a cool ambient fill. Omit the material to use the Blender surface, pass `{base = 0xff3850}` for a lit pink surface, or pass `0xff3850` for flat unlit pink. All three calls use the same `ax.mesh` geometry.

For your own setup, choose the screen layout first. [Winch](../examples/winch/main.luau) lights both cranes in a shared view.

```luau
-- Inside draw, after ax.view("shared") or ax.view("split")
ax.light("ambient", {color = 0xadc9ff, intensity = 0.18})
ax.light("directional", {toward = {3,4,4}, intensity = 3.9, shadows = true})
```

The first call replaces all default lights for this view. Further calls add light. Every mesh in the view gets the same lighting, including meshes drawn before the calls. Submit lights again on the next draw. You can give each split-screen view a different setup.

- For a directional, `toward` points **toward the source** in world coordinates. Positive Y lights a floor from above.
- For a point or spot, give the source's world `position` and a positive `range` in metres. A spot also needs a `direction` pointing **out along the beam**. AX normalizes either kind of direction. Supply a finite nonzero XYZ vector.
- Measure `inner` and `outer` from the beam axis in radians. The light has full strength through the inner angle. It fades to zero at the outer angle. Defaults are 0 and π/4. Use 0 ≤ inner < outer ≤ π/2.
- `color` is linear RGB24, default white. `intensity` scales that color, default 1, between 0 and 65,504. Ambient supplies diffuse fill, reduced by occlusion and the metallic and specular shares. Full metal has no ambient diffuse contribution.
- A local light uses candela and inverse-square falloff with a smooth range cutoff. For an unobstructed surface facing the light, doubling the distance well inside the range gives about a quarter as much light. [Lighting math and costs](render-measurements.md#daylight-and-explicit-lights-45) include the near-source guard.

[Winch](../examples/winch/main.luau) reads `ax.record("studio").properties` once. Its `ambient` and `directional` fields supply the intensities above. The `point` field sets the peak of the drop flash and `spot` sets the moving beam's intensity. [Edit the four values in Workshop](console.md#edit-winch-lighting) and select **Run saved** to preview them in Console.

For a flashlight and a switched fixture, submit the same lights in both cameras if both players should see them.

```luau
ax.light("ambient", {intensity = 0.08})
ax.light("spot", {
    position = {x, 1.5, z}, direction = {dx, -0.2, dz},
    range = 9, intensity = 32, inner = 0.15, outer = 0.4, shadows = true,
})
if powered then
    ax.light("point", {position = {2, 2.5, 0}, range = 3, color = 0xffaa56, intensity = 6})
end
```

Use `ax.light("ambient", {intensity = 0})` alone to see just emission and unlit surfaces. Omitting the last explicit light entirely brings back daylight.

Set `shadows = true` on a directional light or spot to let walls block it. Shadows default to off. A shadowed spot needs `outer` strictly below π/2. Ambient, sky and point lights do not take this option. The development profile supports four shadowed lights in total per view, enough for four torches. A fifth fails the draw.

Submit the blockers in each view that needs their shadows, even if the camera cannot see them. Opaque faces and solid parts of a cutout cast shadows. On an alpha-blended face, only fully opaque samples cast. Additive surfaces never cast. Standard materials receive shadows, including blended surfaces. Unlit geometry casts by default and stays its original color. A shadow removes only its own light’s direct contribution. Ambient, emission and other lights still work.

To keep a backdrop visible without blocking a light, pass `cast_shadow=false` on the placement. It applies to all lights in this view. Lit surfaces still receive shadows. For `ax.mesh`, pass the options after the material (use `nil` for imported surfaces) or after the clip and time when animating. For `ax.model`, set it on the whole placement or on a rigid subtree. A child cannot re-enable casting disabled by a parent.

```luau
ax.mesh("sky", world, 0x3388cc, {cast_shadow=false})
ax.mesh("flag", pole, nil, "Wave", seconds, {cast_shadow=false})
ax.model("horizon", farWorld, {cast_shadow=false})
ax.model("stadium", world, {nodes={Skyline={cast_shadow=false}}})
```

For example, raise the cube in [Room](../examples/pickup/room.toml) from 0.5 to 2 metres and aim the directional light above at the floor. From the Top camera the shadow moves away from the cube even though its outline stays fixed. Directional shadow detail depends on how far apart the casters are. Set `cast_shadow=false` on distant scenery that should only receive shadows. Choose a spot range close to the desired reach. See [shadow costs and fallback](render-measurements.md#shadows-61).

The development profile allows four directionals and 128 points and spots combined per view, subject to draw work. Exceeding either fails that draw. Keep ranges close to the surfaces you need. Overlapping wide lights can be expensive. [Winch](../examples/winch/main.luau) puts a spot on a moving crate during the scoring window and flashes a point at the hook after a good drop.

In a shared scene, submit the same meshes, materials, poses and casting flags in the same order to each camera. Adjacent views can then reuse a complete set of shadow maps even when each player submits their own torch first. Individual cameras can use different skies, brightness or colors. Changing a beam’s angle, position, range or direction can require new maps. Compare `graphics.last_frame.shadows.views` in `ax-console check-texture` to see why reuse stopped.

### Light a scene with a sky

In `ax.toml`, give each sky a distinct asset ID and six project-relative PNG paths.

```toml
[skies.harbour]
px = "harbour/px.png"
nx = "harbour/nx.png"
py = "harbour/py.png"
ny = "harbour/ny.png"
pz = "harbour/pz.png"
nz = "harbour/nz.png"
```

Use six matching square, opaque 8-bit RGB or RGBA images. Use sRGB colors, no interlacing and a power-of-two side. You can leave render notes in the PNGs. AX skips `tEXt`, `iTXt` and `zTXt` before or after the image data. Start at 128 pixels. The current baker accepts 8 through 512 when the shared artwork and workspace allowances fit. Treat each image as a view from the center. The file name indicates the direction through its center. Follow these axes across the file, starting at its top left.

| Face | Right | Down |
| --- | --- | --- |
| +X | −Z | −Y |
| −X | +Z | −Y |
| +Y | +X | +Z |
| −Y | +X | −Z |
| +Z | +X | −Y |
| −Z | −X | −Y |

In `draw()`, choose one sky per view. Positive `yaw` rotates around world Y in radians. A quarter turn moves a feature from +Z to +X. Moving the camera leaves the sky at infinity. Turning the camera changes the background and reflections together. An orthographic camera looks along one direction across the entire image.

```luau
ax.light("sky", {id = "harbour", yaw = math.pi / 2, intensity = 1.5})
ax.light("directional", {toward = {1,2,1}, intensity = 2, shadows = true})
```

Try just the sky first. A matte wall picks up a broad wash of light. A polished metal shows a tinted reflection that spreads as roughness increases. `color` and `intensity` scale the background and both contributions in linear light. Doubling intensity adds one stop before tone mapping. The red ORM channel affects indirect diffuse only. A sky replaces default daylight like any explicit light. Add a directional or spot for cast shadows, or ambient for more diffuse fill. In-game objects never appear in this baked reflection.

Export with `ax-devkit export`. Check `skies` in `ax-devkit inspect rom game.axrom` for the stored bytes, dimensions, mip count and planned GPU cost. [Filtering and costs](render-measurements.md#sky-lighting-44) explain the approximation.

### Draw an intact Blender model

Use `ax-devkit copy winch dock`, then `ax-devkit test dock --capture`. [Winch](../examples/winch/main.luau) runs two cranes from the same GLB on one screen. Each player drops a crate by pressing once as the marker crosses the line. On one PC, press Space for the left crane or right mouse for the right crane. With one player per Console, each uses Space for their crane. The supplied replay corrects a late first drop. At tick 198 only the left crate and its band disappear. Both lamps stay attached.

In Blender, give the moving objects, attachments and NLA tracks distinct names. Export one scene with indexed triangles, local translation, rotation and positive scale. Keep empty attachment nodes. Select **NLA Tracks** for independently timed motions. A linked mesh can appear on several nodes. Materials can differ between primitives.

```toml
[models]
crane = "crane/mesh.glb"
```

Use `[models]` to keep the pivot and hierarchy even for one object. A rigid glTF or GLB under `[meshes]` with several meshes, primitives, branches or node animations also becomes a model. A simple static chain under `[meshes]` keeps its baked transform. Choose IDs distinct from other [mesh, model and audio IDs](#play-samples-in-update). For an animated character, use [one skin across the weighted parts](#bind-a-motion). A rigid prop can stay on the character. Keep a separate asset for gear you swap in draw.

```luau
-- Inside draw, using the track names from Winch.
local crane = ax.record("left")
local nodes = ax.nodes("crane")
local hook = nodes[nodes.index.Lower]
local pose = ax.model(crane.mesh, crane.world, {
    material = crane.material,
    clips = {
        SwingMotion=0.4, ReachMotion=0.15,
        LowerMotion=0.5, ReelMotion=0.25,
    },
    materials = {Ivory = {tint = 0x32efff}},
    nodes = {
        Freight = {visible=false},
        Cab = {rotation={0,0,0,1}},
    },
})
local lamp = pose.Lamp
```

For a fixed model, use a literal ID as in `ax.nodes("crane")`. AX can then keep unrelated rigid and skinned hierarchies out of the Game heap and rollback snapshots. A dynamic ID such as `ax.nodes(crane.mesh)` or an alias such as `local read = ax.nodes` can select any model, so AX prepares every hierarchy at load. Named parts, pose sampling and custom poses work either way. Compare [load costs](console.md#load-cost) on a large scene.

* `ax.nodes(id)` returns the same read-only hierarchy on every call for that ID. AX prepares the tables and name lookups during load, before the first module runs. Iterate from 1 to `nodes.count` in parent-first order. A node has `name`, a one-based `parent` or nil for a root, `primitives` and rest-local `translation`, `rotation`, `scale`. An unnamed static node has an empty name and no name lookup. An empty socket has zero primitives. Identify a node by its model and index. Each node has its own entry. Matching translations, rotations or scales can share a frozen vector, even across models. Resolve names again after reimport.
* `ax.model(id, world)` uses the rest pose. For both `ax.model` and `ax.mesh`, supply a finite column-major 3×3 basis followed by finite XYZ translation. The basis must be invertible, including after composition with each node. The optional third argument applies clip times in seconds, clamped per channel. Two active clips targeting the same property of one node cause a draw error. Controls in `nodes` replace the sampled local properties before parent composition. Supply XYZ translation in metres, a unit XYZW quaternion or positive XYZ scale. Set `nodes.Freight.visible=false` to hide Freight and its descendants. Use `visible=false` at the top level to hide the whole placement, even if a child has `visible=true`. Use [`cast_shadow=false`](#light-a-view) to keep the model or subtree visible without casting shadows. Controls last one call.
* To brighten all visible parts of one instance, add `glow = 0.36` alongside `clips` or `nodes` in the options table. Each part keeps its own [paint](#use-a-blender-material). For a visible placement a positive glow adds one shared 27-unit material row to the inspector estimate.
* The returned read-only table contains world transforms by index and by node name, including hidden nodes. Use these for attachments during draw. Keep clocks and collision decisions in the simulation. `ax.mesh(id, world)` can also draw the whole model at rest. Omit the material to retain each part’s imported settings. An explicit color or material replaces them across the model. Image layer numbers are local to individual primitives.
* Use an exact, unique track name from this model as a key in `clips`. For names with spaces, write `clips = {["Raise Arm"] = 0.5}`. Run `ax-devkit inspect rom game.axrom` and find `models.assets.crane.clips.named` for the names and durations. An unknown or ambiguous name fails in draw. Use just one key per motion.
* To pin the motion to its targets, use the corresponding `bindings` entry as the key. A unique name plus the targeted node names and properties keeps this binding stable through reorder and resampling. Renames or retargeting can invalidate it. Blank or repeated labels require a binding based on exact motion data and may need rebinding after export. AX reserves `@` followed by 32 hexadecimal digits for bindings.
* For scenery and repeated props, use `ax.mesh(id, world)`. AX prepares the local matrices once at load. Use `ax.model` when you need attachment transforms, local edits or rigid animation. Both calls can [adjust individual finishes](#switch-a-display-or-tint-a-uniform).
* Before play, check `models.assets.crane.draw_work` in the same report. `mesh` estimates one `ax.mesh` placement. `rest` and `with_clocks` estimate one fully visible `ax.model` call with no options and with all clip times, respectively. Use `with_clocks` as an upper estimate when some clips are inactive or overlap. Multiply by the number on screen. Leave room for Luau, material edits, other objects and the HUD in the [per-view budget](render-measurements.md).
* A prepared placement costs one unit plus twice the larger of the node count and the number of visible primitive instances. `ax.model` adds three units per node to return the pose. Each node whose local transform is sampled or overridden costs one more unit, even if you change several properties on that node. Hiding a subtree or switching its shadows keeps its local transforms. Add one unit per clock you supply and one per channel in those clips. Unused clips add no sampling work. Add 27 units for the shared material row on `ax.mesh` or on `ax.model` with positive glow or material controls. An explicit RGB `emission` or `emissive_map` adds four more on `ax.mesh`. A [source rectangle](#draw-smoke-and-sparks) adds another four.
* Run `ax-console draw game.axrom --session session.json --ticks 2 --neutral --out cost` and check `limits.draw_work` in `cost/report.json` for actual usage per view. [Read the breakdown](console.md#local-views) in `limits.draw_breakdown` to see which calls used that allowance, even when a view failed. For a large library, also check [`limits.load`](console.md#load-cost) before adding more models. With `check-texture`, compare `graphics.last_frame.draw_work`, `instances`, `indexed_draws` and, when available, `gpu_ns`. The renderer shares geometry and image uploads and groups compatible draws automatically.

### Switch a display or tint a uniform

Use `ax.mesh` to change individual finishes without requesting a pose. Pass `nil` or `{glow = strength}` for the material, then put `materials` in the options (after the clip and time for an animated skin). A replacement color or paint cannot be combined with these controls. Use the same `materials` table in `ax.model` when you need the pose or node controls.

For a single rigid object, declare it under `[models]` to keep the material names. Each control lasts for this placement in this view. Make the gameplay decision in `update`. In `draw`, read the corresponding sample and submit the assembled model.

```luau
local state = ax.view().sample
local options: AXMeshOptions = {
    materials = {Display = {emission_scale = if state.power then 1 else 0}},
}
ax.mesh("register", world, nil, options)
ax.model("clerk", otherWorld, {
    clips = {Walk = seconds},
    materials = {TeamColor = {tint = 0x32efff}},
})
```

* In strict Luau, annotate the options as `AXMeshOptions` so the editor can select the correct `ax.mesh` overload.
* `emission_scale` is a dimmer from 0 to 1. Zero removes self-light while leaving the paint visible under external light. One keeps the full imported emissive color, texture and strength. Author the brightest setting in glTF. Any additive `glow` still applies to the whole instance.
* `tint` multiplies just the linear base RGB by the three bytes of `0xRRGGBB` divided by 255. White leaves the paint unchanged. Opacity, authored emission, roughness, metalness, normal map and face settings stay intact. Winch tints all three parts using the Ivory finish while each crane keeps its own color.
* In `ax-devkit inspect rom game.axrom`, find `models.assets.register.materials`. The `names` list follows glTF material order. The `slots` list gives the one-based material number for each primitive, or 0 for no assigned material. Several slots can share one physical image. Give every part using the same material the same adjustment with one entry.
* Use an exact, unique name or its one-based number, for example `materials = {[2] = {emission_scale = 0.5}}`. Use numbers for missing or repeated names. Check numbers after re-export. An animated skin with one unnamed imported finish uses slot 1 directly. Older cartridges need re-export to include names. Unknown slots, ambiguous names and setting a slot twice fail in draw.
* Each selected material adds three native work units plus Luau work. `ax.mesh` already includes the shared 27-unit mesh row and skips the three units per node for returning the pose. `ax.model` always returns the pose, even if you discard it. On a visible rigid model its first material control or positive glow adds one shared 27-unit mesh row. Visible skins already submit that row.

### Bind a motion

Declare the character once in `[meshes]`. A body, coat and boots can use separate meshes or material primitives on one glTF skin. Each call draws every piece with the same pose. Use `ax.mesh("runner", world)` to draw at rest, even before you have any clips. Omit the material or pass `nil` to keep each part’s paint. Each part owns its image layers, so a whole-character replacement can specify color and surface factors only.

Parent a torch to the wrist in the glTF hierarchy and leave its mesh unskinned. It follows the wrist, including the torch’s own offset, animation and materials. Its children move with it. `ax.mesh` draws the whole character. Use `ax.model` to get the torch’s world transform or pass an edited pose. A hidden character also hides the attached torch. For a separate first-person view, [draw a separate item at the socket](#attach-a-mesh-to-a-joint).

For ordinary playback, use a unique Blender animation name and a clock in seconds. This keeps working when you retime the motion or edit a key. AX clamps the time to each channel. Keep the tick counter, looping and hit-stop in Game.

```luau
ax.mesh("kite", world, nil, "Rise", seconds)
```

Export and run `ax-devkit inspect rom game.axrom`. Look under `mesh` for one mesh or find the first row for its ID in `meshes`. For a shared rig, `models.assets[id].skin` gives the one-based row with `joints` and `clips`. Match rows in `clips.named`, `clips.bindings` and `clips.ids`.

* Names are exact and case-sensitive. Give each skinned action a nonblank name before export. Use an explicit key or ID for duplicate names.
* To pin the motion across renames and reorders, use its binding. Flight's cyan kite uses `"@f0ab3e5df792f9ab91f5e07bbed848dc"`. Identical motions on the same rig share a binding. Editing targets, interpolation, times or values can change it. Inspect the new export and check the pose before updating the constant.
* `clip-0`, `clip-1` and so on select by source order. Older single-clip assets without `named` use their explicit ID. Avoid names that look like positional IDs or a binding (`@` and 32 hex digits). Those forms are reserved. Unknown, stale and ambiguous selections fail in draw.

### Attach a mesh to a joint

For an attachment, place the character with `ax.model` in place of `ax.mesh`. By default this draws the whole character and returns read-only world transforms for its joints and attachment nodes. Keep a named empty such as `KeyClip` under the pelvis in glTF. Its local offset follows the pelvis even though no vertex uses it. You can put a second empty under the first. Use `drawn.KeyClip` directly as the world transform of the prop, including on a second instance running at a different time.

```luau
local joints = ax.model("courier", world, {
    clips = {Run = seconds},
    visible = not blockingCamera,
})
ax.mesh("tag", joints.Badge)
```

Decide `blockingCamera` in each view's `draw`. Set `visible=false` to keep the same world pose while hiding this character and its shadow in that view. The tag still draws at the moving socket. This works at rest, with `clips` or with an edited `pose`. AX still validates the inputs and charges for composing the pose. The hidden placement submits no primitives or joint palette. A joint can influence many parts of a skin, so `nodes` visibility applies only to rigid assemblies.

Use `local rig = ax.nodes("courier")` to inspect the read-only rest hierarchy, prepared before Game runs. The ROM report lists the same `joints` in parent-first order. For `i` from 1 to `rig.count`, `rig[i]` has a name, parent index (nil at the root), zero primitives and local translation, rotation and scale. Resolve `rig.index.Badge` again after reimport. A repeated name maps to false, a missing or empty name to nil. In either case use the numeric index in the hierarchy and returned world pose. Re-export older ROMs to include Blender joint names.

### Mix two animations

`ax.sample_pose(id)` returns a fresh, editable array of rest-local joint transforms. Pass a motion and seconds for an animated sample. Sampling draws nothing. Supply the full array to `ax.model` with `pose` instead of `clips`. Each joint needs a finite XYZ translation in metres, unit XYZW rotation and XYZ scale. You can add `glow` to either call to `ax.model`. The `nodes` override option belongs to rigid assemblies.

AX prepares animated models when it loads the cartridge. The ROM inspection report shows the shared lookup size in `animation_index_bytes` for games with animation. This is part of `resident` and stays outside the Luau heap and rollback snapshots.

This example fades from running into a jump. It interpolates translation and scale, takes the shorter rotation path and normalizes the result. It edits the first sample. Each character can use its own clocks and weight.

```luau
local function fade(a, b, weight)
    if weight == 0 then return a end
    if weight == 1 then return b end
    for i, left in ipairs(a) do
        local right = b[i]
        for j = 1, 3 do
            left.translation[j] += weight * (right.translation[j] - left.translation[j])
            left.scale[j] += weight * (right.scale[j] - left.scale[j])
        end
        local q, r = left.rotation, right.rotation
        local dot = 0
        for j = 1, 4 do dot += q[j] * r[j] end
        local sign = if dot < 0 then -1 else 1
        local squared = 0
        for j = 1, 4 do
            q[j] += weight * (sign * r[j] - q[j])
            squared += q[j] * q[j]
        end
        local length = math.sqrt(squared)
        for j = 1, 4 do q[j] /= length end
    end
    return a
end

local function drawRunner(world, runSeconds, jumpTicks)
    local run = ax.sample_pose("courier", "Run", runSeconds)
    local spring = ax.sample_pose("courier", "Spring", jumpTicks / 120)
    local weight = math.clamp(jumpTicks / 12, 0, 1)
    local pose = fade(run, spring, weight)
    local joints = ax.model("courier", world, {pose = pose})
    ax.mesh("tag", joints.Badge)
end
```

Call `drawRunner` in draw. The samples, world transforms and draw commands last for that view. Budget one unit per pose call and six per joint. Sampling a clip adds one per joint and one per channel in that clip. A 64-joint character with 64 active channels costs 513 native units per sample, even with other clips available. Submitting this skin with `ax.model` also costs 27 units for the first mesh row and four for each additional primitive. Count attachment nodes when budgeting joint work. Luau work and temporary tables share the normal draw and heap allowances. For a single clock or rest pose, skip the extra samples and use `ax.model` directly. Use `ax.mesh` when you need no attachments or edits. Keep hit windows and movement in update. Rollback replays update without drawing.

### Compatibility and fixtures

Older Game entries can still read `s.held`, `s.pressed` and `s.released` (low eight bits only), `s.axis` (first vector X) and `s.motion` (first delta pair only). Holding just the ninth button gives `s.buttons.held[1] == 256` but `s.held == 0`. The global `random_u16()` is an alias, not a second stream. The [schema-1 duel](../examples/duel) uses `axis` and omits actions. It tests export; the Console rejects it with `missing_schema`.

**DevKit editor preview** uses a [separate Console process](adr/0013-playtest-isolation.md). Editor events and tools are not Game inputs.

**Try it:** [Edit Pickup and replay its ROM](first-duel.md). The playable round calls `ax.random_u16()` once to choose the target and keeps it across restarts.

## Editor and authoring

**Headless Editor fixture:** return one function `function(event, held)`; it takes a string and a boolean, and has no result to return. The host dispatches one event at a time. `press` sets held, `release` clears it, `blur` clears it before dispatch and `redraw` preserves it. An error stops the instance; later dispatch fails. Alongside `assert` and `error`, `editor_clock()` is available only if requested and granted at launch. It returns elapsed seconds for that instance, not simulation time. With no request the name is absent; a denied request fails startup. A captured clock cannot outlive the instance.

**Try it:** `cargo test --locked -p ax-core --lib host::tests::editor_grants_events_and_teardown -- --exact` checks press, focus loss, redraw and cancellation. Compare the [Luau handler](../fixtures/editor-clock.luau), [Rust dispatch and grant tests](../src/host.rs), and [lifecycle contract](adr/0010-application-lifecycle.md). The grant test also checks that Game and System cannot request this Editor clock.

To change one placement’s color, [duplicate Materials in Workshop](../README.md#change-a-material-in-workshop-on-windows). For imported meshes, see [how AX reads a material](#use-a-blender-material). The internal rendering fixture keeps its own `input`, `state` and `paint` functions private. The accepted [UI model](adr/0012-shared-luau-ui.md) and [document transactions](adr/0011-document-transactions.md) do not make a public widget, file or undo API available. For shaders, start with the [domain contract, #60](https://github.com/nethercore-systems/nethercore-ax/issues/60) and [implemented authoring examples tracked in #73](https://github.com/nethercore-systems/nethercore-ax/issues/73).

## System

Only the host starts the [bundled launcher](../apps/console/launcher.luau). Its handler returns selection requests to Console; it has no file handles, project bindings or clock. A cartridge cannot select System or call the launcher. Each launch uses ordinary Game bindings in a separate instance ([ADR 0010](adr/0010-application-lifecycle.md)).
