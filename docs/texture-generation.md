# Generating a texture in Luau

**Development contract 1.** [Bake a material](#bake-a-material) for a shorter startup or [generate it at launch](#qualify-load-time-recipes) to save ROM space. A cartridge can mix both. Compare the compressed sizes before choosing. Try the [examples](../authoring/textures) with the matching DevKit and Console. The [Workshop authoring action](https://github.com/nethercore-systems/nethercore-ax/issues/403) is still in development.

```sh
cargo test --locked --release -p ax-core --lib -- cartridge::export::textures cartridge::export::materials cartridge::generation --test-threads=1 --nocapture
```

[rows.luau](../authoring/textures/rows.luau) builds two different scanlines and copies the right one into each row. [tiles.luau](../authoring/textures/tiles.luau) calls a reusable [sampler](../authoring/textures/sample.luau) for every texel. Both write exactly the same bytes. [deck.luau](../authoring/textures/deck.luau) is an independent developer example. Change its stripe width or seed to change a scuffed metal floor. Use the helper only where it earns its cost.

## One call per recipe

A module starts with `--@module texture 1`. Fixed imports such as `--@import checker sample` bind the return value of `sample.luau` to a local. Use the [ordinary offline linker](../src/cartridge/export/modules.rs) with a separate texture root. Every dependency must have the same role and version. Reject cycles, missing files, unknown versions and dynamic imports. Link and validate without evaluating the module.

The root returns a function. The host calls it once with a read-only job. This small fill is a complete example with no imports, settings or seed.

```luau
--@module texture 1
return function(job)
    buffer.fill(job.layers.base, 0, 255)
end
```

| Job field | Meaning |
| --- | --- |
| `width`, `height` | Positive integer texel counts. Check products, remaining resource capacity and device support before allocation. |
| `params` | The recipe’s named, typed, effective settings including defaults. Nested tables are read-only. |
| `seed` | An unsigned integer from 0 through 4294967295 if declared, otherwise absent. Always supply it for seeded recipes. No implicit random stream. |
| `layers` | Fixed map from declared slot to a zero-filled output buffer owned by AX. Only the bytes are writable. |

**Settings for `rows` and `tiles`.** `columns` and `rows` are integers from 1 through 256, both default 2. The optional sampler’s seamless mode requires even counts. `light` and `dark` are four encoded bytes each, defaulting to `[255, 0, 188, 0]` and `[10, 11, 128, 255]` here. Both implementations declare only `base` and no seed. Deck declares `base`, takes no settings and uses an explicit seed of 7 in the example. These are recipe choices. There is no global limit on the number of panels in a texture.

Texel centres are `((x + 0.5) / width, (y + 0.5) / height)`, from the upper left, right and down. Write RGBA8 at zero-based byte offset `4 * (y * width + x)`, no padding. The little-endian word in `buffer.writeu32` has red in its low byte. Preserve RGB at zero alpha. [solid.luau](../authoring/textures/solid.luau) samples straight **linear** channels. Pass four numbers by value so the color stays constant. `solid(1, 0, 0.5, 0)` corresponds to light above after sRGB encoding and nearest-byte rounding. Do not gamma-correct alpha.

Use the same [glTF material meanings and defaults](adr/0003-rendering-and-shader-contract.md) in both modes. Default base is white, roughness and metallic are 1. Emission and transmission default to zero. Omit unused slots. Base and emissive RGB are sRGB. Tangent normal XYZ, ORM (occlusion, roughness, metallic) and transmission R are linear data. Emissive color and strength are independent of paint. Specular color uses sRGB and strength uses linear alpha. Use ordinary material factors, sampler and placement transforms separately. A factor edit does not regenerate pixels unless it also changes an explicit recipe input.

Return **no values**. The host validates the entire declared set before publishing any immutable layer, then destroys the invocation. An omitted write keeps zero. An unknown slot, malformed input, write outside a buffer, extra return, error or exhausted budget discards the candidate. Report material, layer or parameter, module and line when known, and the failing phase. For a limit include contributor, used, request and available allowance. A fresh invocation starts clean. Keep the important part of an error near the start. AX retains up to 200 characters of a generator’s message and releases the compiler and VM storage even while a caller retains the error.

## Check scale and seams on a mesh

For a project with UVs, put [checker.luau](../authoring/textures/checker.luau), [grid.luau](../authoring/textures/grid.luau), [rgba8.luau](../authoring/textures/rgba8.luau) and [paint.luau](../authoring/textures/paint.luau) alongside `ax.toml`. Add these tables. This saves the settings. To run the generator from the checkout, use `cargo test --locked -p ax-core --lib -- cartridge::export::textures::diagnostic_checker --nocapture`.

```toml
[generators.checker]
version = 1

[generators.checker.params]
cells = { type = "integer", default = 8, min = 2, max = 64 }
dark = { type = "integer", default = [18, 24, 40, 255], min = 0, max = 255 }
light = { type = "integer", default = [255, 255, 240, 255], min = 0, max = 255 }

[materials.scale]
generator = "checker"
version = 1
width = 128
height = 128
layers = { base = "rgba8", orm = "rgba8" }
```

This preset uses ink and ivory. Each side has eight cells. Add `params = { cells = 16 }` under `[materials.scale]` to halve their width. Use an even count from 2 to 64 so the pattern alternates across each seam. The generator checks parity and requires equal positive dimensions. Choose a multiple of the cell count for uniform cell widths. The pattern has no variation, so omit the seed.

At 128×128 the first row changes from ink to ivory at x = 16. At (16, 16) it is ink again. Each color covers 8,192 texels. The optional ORM layer stays [255, 255, 0, 255] at both densities. If you omit it, set metallic to 0 and roughness to 1 on the mesh.

For a scale check, use nearest sampling with repeat and inspect UVs from −1 to 2 on both axes. Expect three identical tiles across and down. Use an unlit glTF material to check the pattern after tone mapping. Switch to a lit material to check the matte finish. The displayed colors will depend on the lighting.

### Use the checker from a project module

A developer module can import the same preset with `--@import pattern checker`. Call `pattern` with the job’s dimensions and layers, and your own `params` table containing `cells`, `light` and `dark`. For a two-color flag, see the [Winch example and its generator](../src/cartridge/export/textures.rs). Run it in this checkout with `cargo test --locked -p ax-core --lib -- cartridge::export::materials::winch_placements`.

The CPU host lends each consumer the complete set through `Batch::layers(record)`. Each layer carries its slot, dimensions and RGBA8 bytes. The example passes two flags through the ordinary mesh image encoder and loads the cartridge. Both cranes share their geometry. A short final row fails before a replacement can publish. This checks the handoff inside AX Core. Ordinary export still needs a verified bake or a qualified load recipe.

### Read the UV axes and ruler

Use the [developer grid](../authoring/textures/devgrid.luau) to spot a flipped texture or compare UV density on two meshes. The outlined square marks the upper left. Red points toward +U and the cyan notch points toward +V. Each repeat covers one UV unit on both axes, regardless of the mesh’s world size.

Start with `ax-devkit copy winch game`. Append [devgrid.toml](../authoring/textures/devgrid.toml) to `game/ax.toml`. Copy `devgrid.luau`, `pattern.luau`, `rgba8.luau` and `paint.luau` from the same folder into `game`. Add `materials = { 2 = "devgrid" }` just below each `mesh = "crane"` line. In `game/main.luau` add `material = stand.material,` beside `materials` in the `ax.model` call. Save `return true` in `game/choose.luau`.

```sh
ax-devkit script game choose.luau winch.axrom --bake devgrid
ax-devkit test game --scenario crates
```

The 128×128 tile has eight cells per axis, a brighter line every four cells and a numbered tick every cell. To double the tick spacing from 16 to 32 texels, add this line to `[materials.devgrid]` and bake again.

```toml
params = { cells = 4, major = 2, slate = [49, 34, 78, 255], line = [145, 97, 174, 255] }
```

- Choose 2–256 whole `cells`. Both `major` (bright lines) and `unit` (cells between labels) must be positive whole divisors of `cells`. Leave at least two ticks. For example, `unit = 2` on the default grid reads 0, 2, 4, 6.
- Use a square at least 42 texels wide for the axes and ruler. Allow at least four texels per cell and 6, 10 or 14 texels per tick for one, two or three digits. Increase the size or space labels farther apart if they don’t fit.
- `slate`, `line`, `bright`, `right` and `down` take four RGBA8 integers each (0–255). The matte ORM is constant. If you omit it, set metallic to 0 and roughness to 1 on the mesh. There is no seed.

## Lay a running bond

Give both cranes in Winch a brick finish, then try a new seed and paint a stripe. With DevKit and the matching Console on your path, you can work offline. This example bakes the finished pixels into the ROM.

1. In an empty working folder run `ax-devkit copy winch game`. Run all the commands below from this folder.
2. Append [brick.toml](../authoring/textures/brick.toml) to `game/ax.toml`. From the same `authoring/textures` folder copy [brick.luau](../authoring/textures/brick.luau), `white.luau`, `blend.luau`, `solid.luau`, `rgba.luau`, `paint.luau` and `relief.luau` into `game`.
3. Add `materials = { 2 = "brick" }` directly below each `mesh = "crane"` line. That selects one finish for slot 2 on both models. In `game/main.luau` add `material = stand.material,` alongside `materials` in the existing `ax.model` call. Keep the tint and animation settings.
4. Save `return true` in `game/choose.luau`. This [project tool](#bake-a-material) accepts your saved settings unchanged. Bake the finish, then verify that the project can export and play from the saved result.

```text
ax-devkit script game choose.luau winch.axrom --bake brick
ax-devkit validate game --json
ax-devkit export game winch.axrom
ax-devkit test game --scenario crates
```

The first command writes the ROM and updates `last_bake` in `game/ax.toml`. Keep the manifest and its matching `.axbake` file with the sources. The other commands reuse that bake. You can open `winch.axrom` in Console by itself. For a closer look with a Vulkan adapter, run `ax-devkit test game --scenario crates --capture` and open `case-0/frame-1.png` in the reported test folder.

### Change the seed and repair a stale bake

Under `[materials.brick]`, change `seed = 7` to `seed = 8`. Try the export command alone. DevKit asks you to bake again and keeps the previous ROM. Run all four commands again to update it. The fired clay changes color on both cranes. The mortar, roughness and normal map stay put.

Rebake after editing a generator or helper too. Leave `last_bake` to DevKit. Two bakes with unchanged inputs report the same `build.bake.revision`.

### Change the brickwork

A 128×128 tile spans four bricks across and eight courses down. Even rows have a joint at U = 0 and odd rows at U = ⅛. The split brick has the same color at both edges. Mortar is rougher than clay and normals slope into the joints.

- Use equal positive dimensions, an even `rows` count of at least two and a positive whole `columns` count. The `mortar` fraction uses row height for both axes. At the default 0.08 the joint spans 1.28 texels before sampling. Allow at least one texel for the joint and more than two for the remaining brick face on each axis. Centers on a joint edge count as mortar.
- `fired` and `clay` set the dark and light endpoints. `grout` colors the mortar. Each takes three linear RGB values from 0 to 1. The seed is an unsigned 32-bit integer.

Try adding `params = { rows = 7 }` under `[materials.brick]` and running the bake. The next tile would meet the wrong course, so the generator reports `expected even rows`. Replace that line with the following settings and run the four commands again for larger blue bricks.

```toml
params = { rows = 4, columns = 2, mortar = 0.125, fired = [0.04, 0.09, 0.12], clay = [0.15, 0.31, 0.38] }
```

For a seam check, use a mesh with nearest repeat and UVs from −1 to 2 on both axes. On the default tile, texels (0, 24) and (127, 24) sample the same clay and (16, 24) hits mortar. On the blue tile try (0, 48), (127, 48) and (32, 48). An unlit mesh needs only base color.

### Paint a stripe with your own module

Rename `game/brick.luau` to `game/bond.luau`. Save this as the new `game/brick.luau`. It calls the original recipe, then changes one row in base color only.

```luau
--@module texture 1
--@import lay bond
--@import paint paint
return function(job)
    lay(job)
    local blue = paint.color(0.08, 0.31, 0.65, 1)
    local y = math.floor(job.height * 5 / 16)
    for x = 0, job.width - 1 do
        buffer.writeu32(job.layers.base, 4 * (y * job.width + x), blue)
    end
end
```

Run the four commands again. The blue band crosses row 40 of the 128×128 tile. The stripe follows the original grooves because it keeps their normals and roughness.

## Pour concrete

Give the two Winch cranes different pitted finishes. Console generates the six 256×256 maps at launch from one Luau program and two seeds.

1. In an empty folder run `ax-devkit copy winch game`. Copy [concrete.luau](../authoring/textures/concrete.luau), `noise.luau`, `white.luau`, `blend.luau`, `solid.luau`, `rgba.luau` and `paint.luau` from `authoring/textures` into `game`.
2. In `game/ax.toml` add `materials = { 2 = "m0" }` under `[scene.records.left]` and `materials = { 2 = "m1" }` under `[scene.records.right]`. In `game/main.luau` add `material = stand.material,` before `materials` in the existing `ax.model` options. Keep the tint and animation.
3. Append the `[generators.concrete]` and `[generators.concrete.params]` sections of [concrete.toml](../authoring/textures/concrete.toml) to `game/ax.toml`. Use the following finishes in place of the example's 128×128 bake. Omitting `mode` selects generation at load.

```toml
[materials.m0]
generator = "concrete"
version = 1
seed = 7
width = 256
height = 256
layers = { base = "rgba8", orm = "rgba8", normal = "rgba8" }

[materials.m1]
generator = "concrete"
version = 1
seed = 8
width = 256
height = 256
layers = { base = "rgba8", orm = "rgba8", normal = "rgba8" }
```

Run these commands from the parent folder, then open just `winch.axrom` in Console.

```text
ax-devkit qualify game
ax-devkit export game winch.axrom
ax-devkit inspect rom winch.axrom
```

Expect two jobs in `material_block.generation`. Three octaves of grain vary the color. Small pits darken the surface and increase its roughness. The pattern and normals wrap across the edges. To see it repeat, use a plane with UVs from −1 to 2 along both axes and a repeating sampler.

The generator reuses interpolated rows of grain and pores, reads adjacent heights directly for the normals and packs the dry surface once. On Windows x64 with the `a42ae3dd` tools, one shared finish went from 24,803,374 to 11,632,195 work units. The two seeds previously exceeded the original 25 million limit. Together they used 23,037,792 units, leaving 1,962,208 in that trial. At the [current limit](machine.md#asset-generator-budget) that generation charge leaves 2,058,208 for setup, modules and `init`.

The 19,066-byte ROM produced the same six maps as the original seeds run separately, totaling 1,572,864 bytes in memory. Peak temporary reservation was 16,794,768 bytes. The slower of two qualification passes took 751 ms for generation alone, so DevKit warned about startup time.

- Set `seed` to a whole number from 0 through 4,294,967,295. A different seed moves the pits.
- `scale` sets the number of broad cells per edge, from 1 to 32. Use square tiles. Allow at least 8 texels per broad cell for the grain and 16 when pits are enabled. For example, scale 4 with pits needs at least 64×64.
- `contrast` runs from 0 to 0.5 and `pits` from 0 to 0.25. The defaults are 0.15 and 0.08. Try `params = { contrast = 0, pits = 0 }` under `[materials.m0]` for flat gray.
- `shadow` and `cement` each take three linear RGB components from 0 to 1. Keep the base layer. Omit `orm` or `normal` from `layers` if the material won't use it.

For cooler stone with coarser grain, change the seed to 19 and set this single `params` line under `[materials.m0]`. Qualify and export again after each edit.

```toml
params = { scale = 3, contrast = 0.3, pits = 0.14, shadow = [0.05, 0.11, 0.13], cement = [0.62, 0.68, 0.70] }
```

## Lay out lines and gradients

Copy [pattern.luau](../authoring/textures/pattern.luau) beside your generator and add `--@import p pattern` below its module header. Build the samplers once and call them with finite numbers `u` and `v`. This example turns the bands clockwise and fades them along the same axis.

```luau
local uv = p.transform(1, 1, 1, 0, 0)
local bars = p.stripes(8, 0, 0.25, 0)
local fade = p.linear(0, 0, 1, 0)

local function strength(u, v)
    local x, y = uv(u, v)
    return bars(x, y) * fade(x, y)
end
```

| Sampler | Result and settings |
| --- | --- |
| `transform(sx, sy, q, du, dv)` | Scale about (½, ½), rotate clockwise around that centre, then offset. Each scale is positive and at most 256. Use 0–3 integer quarter turns and offsets in [−256, 256]. Returns two coordinates without wrapping. |
| `grid(n, w, k)` | Repeat `n` cells on each axis. Use 1–256 whole cells and a positive integer `k` dividing `n`. At distances below `w` cells, return 1 for a minor line or 2 for every `k`th line, including zero. Major wins at crossings. Else return 0. Half-width `w` runs from 0 (empty) to just below ½. |
| `stripes(a, b, duty, phase)` | Return 1 where the fractional part of `a*u + b*v + phase` is below the duty, else 0. Both frequencies are integers in [−256, 256] with at least one nonzero. Duty and phase are in [0, 1]. Phase counts turns. |
| `linear(ax, ay, bx, by)` | Project onto the line from A to B and clamp to [0, 1]. A is 0 and B is 1. Use distinct endpoints. |
| `radial(cx, cy, r)` | Return distance from the centre divided by a positive radius, capped at 1. The radius is in UV units. On a rectangular texture the same UV distance covers different texel counts on each axis. |

Use the upper-left texel centres above. For grids and stripes, shifting by whole tiles preserves the pattern as long as the coordinates retain their fractions and the scaled values stay finite. The [CPU checks](../src/cartridge/export/textures.rs) require exact matches for the line classes, the quarter-turn examples and the RGBA8 bytes in both scan directions. The radial reference allows 10⁻¹² absolute error. Run `cargo test --locked -p ax-core --lib -- cartridge::export::textures::pattern`.

## A painted panel with a glowing indicator

[Plate](../authoring/textures/plate.luau) generates base color, ORM, normals and a separate emissive image. The ribs only vary along U, so it shades one row and copies it. The green light needs just two row patterns. In the [CPU check](../src/cartridge/export/textures.rs), use a 16×16 job with `strength = 0.06` and all four layers. At (7, 6) the RGBA bytes are `270000FF`, `FF8040FF`, `B380F4FF` and `00FF00FF`, respectively. Changing the red paint leaves the green light alone. Give the material a nonzero emissive factor to see the light.

Use the helpers independently in your own texture modules.

```luau
--@module texture 1
--@import blend blend
--@import solid solid
--@import paint paint
local fade = blend.ramp(0, solid(1,0,0,0), 1, solid(0,1,0,1))
return function(u)
    return paint.color(fade(u))
end
```

- [Blend](../authoring/textures/blend.luau) mixes two numbers or two solid colors. Construct the two colors outside your pixel loop and pass them directly to the mixer. `mix(a,b,t)` clamps the weight to [0,1]. `step(edge,x)` includes the edge. `smooth(lo,hi,x)` eases from zero to one with the cubic `t*t*(3-2*t)`. For fixed edges, call `local ease = blend.smoothRange(lo,hi)` once and sample `ease(x)` inside the loop. A ramp captures 2–8 strictly increasing position/color pairs and holds the endpoint colors outside their range. Construct it once, then sample in straight linear RGBA.
- [Paint](../authoring/textures/paint.luau) returns words for `buffer.writeu32`. `color(r,g,b,a)` applies the sRGB transfer to RGB only. Half gray gives byte 188. Half alpha gives 128. `orm(o,r,m)` stores linear occlusion, roughness and metallic in that order. `normal(x,y,z)` normalizes and remaps a tangent vector to [0,1]. Each channel rounds to the nearest byte with ties up.
- [Relief](../authoring/textures/relief.luau) takes width, height, a single height sample function of (u,v) in [0,1], strength in [0,8] and `"wrap"` or `"clamp"`. Call the result with zero-based texel indices. Pass its three components to `paint.normal` for pixels or `paint.direction` for a unit vector. Subtract the left neighbour from the right and multiply by half the width. Use down minus up and half the height for V. The vector is `(-strength*du, -strength*dv, 1)`. A singleton axis has zero slope. Leave handedness to the mesh tangent frame.

The checks require exact bytes in both traversal orders. The interior unit-slope sample allows absolute error below 1e-14 per normalized component. Use finite numbers and nonzero normals. Overflowing intermediates, mixed shapes, invalid stops and out-of-range channels fail the job before publication.

## Repeat a seeded surface

For a grayscale tile, put this in a texture root with `seeded = true`, seed 7 and a base layer. Copy [noise.luau](../authoring/textures/noise.luau), `white.luau`, `blend.luau`, `rgba.luau`, `solid.luau` and `paint.luau` beside it. Construct the field once per job. The four-by-three repeat spans one UV tile.

```luau
--@module texture 1
--@import noise noise
--@import paint paint
return function(job)
    local field = noise.fbm(noise.value(job.seed, 4, 3), 3, 0.5)
    local w, h = job.width, job.height
    for y = 0, h-1 do
        for x = 0, w-1 do
            local t = field(4*(x+0.5)/w, 3*(y+0.5)/h)
            buffer.writeu32(job.layers.base, 4*(y*w+x), paint.color(t,t,t,1))
        end
    end
end
```

- `noise.value(seed)` blends the four [cell samples](#chipped-paint-with-a-reusable-noise-sample) along X then Y with the cubic smooth step. `noise.gradient(seed)` blends signed dot products instead. The top two bits select +X, +Y, −X or −Y. The fade is `t³(10 − 15t + 6t²)`.
- `noise.cell(seed, jitter)` returns the distance to the nearest point and its two cell coordinates. Zero jitter puts points at cell centres. At one they can move half a cell on each axis. Add `0x9e3779b9` and `0x85ebca6b` to the seed modulo 2³² for X and Y. Ties choose the lower X then lower Y.
- All three take an optional pair of integer periods (1–256) after their other arguments. Only the lattice lookup wraps. Winning cell coordinates stay in the original space. Repeated fields remember the samples they use, at most one per lattice site per field and seed. Keep every corner in signed 32-bit range, including two neighbours on each side for `cell`.
- `noise.fbm(field, count, gain)` takes a pure scalar field, 1–6 octaves and gain 0–1. Each octave doubles both coordinates and multiplies the weight by the gain. The result is the weighted mean. Every octave runs, even with zero gain. Use the distance alone when combining cells.
- `noise.warp(u,v,dx,dy,amount)` returns the point plus the displacement times the amount. Supply offsets in [−1,1] and amount in [0,1]. A repeated source needs a repeating displacement too. The result can leave the original tile.

Use finite values. Compare values and slopes at matching UV positions on opposite edges, away from cell ties. The first and last texel centres are different positions. Run `cargo test --locked -p ax-core --lib -- cartridge::export::textures::noise_ --nocapture` for exact packed bytes in both directions, work counts and scalar probes (absolute error below 2×10⁻¹⁴, one-sided slope difference below 10⁻⁵ at a step of 2⁻¹⁸).

## Chipped paint with a reusable noise sample

[Speckle](../authoring/textures/speckle.luau) uses [white](../authoring/textures/white.luau) to decide which cells expose metal. One decision writes both the paint color and the matching roughness and metallic values. Keep the files together. The example uses these settings.

```toml
[generators.speckle]
version = 1
seeded = true
dependencies = ["white"]

[generators.speckle.params]
cell = { type = "integer", default = 2, min = 1, max = 64 }
coverage = { type = "number", default = 0.125, min = 0, max = 1 }

[materials.enamel]
generator = "speckle"
version = 1
seed = 7
width = 128
height = 128
layers = { base = "rgba8", orm = "rgba8" }
```

`cell` is the chip width in texels. `coverage` is the probability of a worn cell. On this 128×128 surface, seed 7 exposes 2,172 texels and seed 8 exposes 2,072. Both layers stay aligned. The test above also runs the loops backwards and compares every byte.

`white(x, y, seed)` takes two signed 32-bit cell coordinates and an unsigned 32-bit seed. For each mix, wrap the input to an unsigned word `n` modulo 2³², then wrap `1664525*n + 1013904223 + 25173*(n % 65536)^2 + floor(n/65536)` the same way. Mix `738563*x + seed`, add `193939*y` and mix again. The largest intermediate magnitude is below 2⁵³, so Luau numbers represent every integer exactly. Dividing by 2³² gives an exact value in [0, 1). For example, `white(-1, 2, 7)` returns `897433715 / 4294967296`. No call changes the next sample.

An optional **Editor** tool can read the Pickup project to choose coverage.

```luau
local name = assert(project.list()).documents[1]
local doc = assert(project.read(name))
return doc.scene.records.west.properties.amount / 100
```

For Pickup this returns 0.25. To keep the recipe independent of the project, save that number as `params = { coverage = 0.25 }` under `[materials.enamel]`. If the material needs to read the scene itself, choose an explicit bake while the Editor has the project grant. The cartridge cannot perform that read. The tool is separate from both texture modules.

## Authority and accounting

DevKit and Console use the same isolated Texture environment. Opening, saving, validating and exporting a project do not execute its generators. Console runs each distinct job once per cartridge load before **any** Game code. The game keeps `init`, `update` and `draw`. There is no generation on first draw, resize or rollback.

The [texture invocation](../src/cartridge/generation/guest.rs) installs only `assert`, `error`, `select`, `type`, `math.floor`, `math.isfinite`, `math.lerp`, `math.sqrt`, the [same deterministic `math.pow` as Game](core-vm.md), `buffer.create`, `buffer.writeu8`, `buffer.writeu32`, `buffer.fill` and `buffer.copy`. Use nonnegative integer offsets and lengths. Word writes use Luau’s low bits, so filling with −1 writes 255. The [Luau guard](../src/cartridge/generation/call.luau) rejects nonfinite values and numbers outside the native conversion range. The [linked inventory](luau-profiles.md) and [access check](core-vm.md#check-installed-luau-access-340) distinguish available libraries from these grants. Game state, snapshots, RNG, player input, clock, files, network, project tools and dynamic loading are absent.

A [load](../src/cartridge/generation.rs) shares [25,096,000 work units](machine.md#asset-generator-budget) across all generation requests, Game setup, linked modules and `init`. Generation can use 64 MiB of temporary memory. The 32 MiB generator VM fits inside that temporary allowance. Its heap covers working memory, including buffers you create and the headers of the output buffers. At launch AX reserves the pixels in `job.layers` as resident assets. They remain ordinary Luau buffers.

For the 512 MiB resident pool, count each distinct job’s RGBA8 bytes once, its descriptors and one extra copy of the largest job. AX reuses the transfer space when joining layers for upload. Three 2048×2048 maps use 48 MiB of pixels, so budget 96 MiB plus descriptors while loading this one job. The 512 MiB planned graphics pool counts one 48 MiB upload. Placing the same finish on a second mesh adds no new images.

Each declaration and its inputs count before deduplication. Equal recipes with the same identity share a single set of output bytes within a batch. Different recipes cannot claim the same identity. AX reserves the candidate’s asset and graphics charges alongside any existing installation. Each distinct call uses the isolated compiler and a fresh, disposable VM. The caller receives the complete immutable batch only after every call succeeds. A rejected replacement leaves the previous one intact.

The meter charges for planning, compilation inputs, bytecode, setup and Luau execution. Each creation, zero fill, fill, copy and output transfer prepays one unit per started 64-byte block in this experiment. That includes the implicit remainder in `buffer.copy` and `buffer.fill`. An entire MiB can otherwise cost just three Luau interrupts. Known budget failures identify the record and operation, usage, request, limit and remedy. Allocation failures inside the VM can also stop with a memory error. Cancellation and host timeouts abort locally. See the [whole-load measurements](#whole-load-calibration) for mixed assets, startup and replacement costs.

## What a project saves

Save shared recipes in `ax.toml` and edit them through the existing [project grant](console.md). Opening, editing and saving need no generator installation, preview or bake. Unbound recipes have no effect on the ROM. Validation and export report missing products and source geometry issues. A finished cartridge uses [ordinary mesh images](adr/0004-cartridge-budget-and-export.md#envelope-14-for-placement-materials).

For the [Pickup scene](../examples/pickup/records.toml), add this declaration and recipe. On each of the existing `east` and `west` records add `materials = { 1 = "landing" }` next to `mesh = "pickup"`. Slots are one-based and may be sparse. Leave a slot out to keep its imported material. Pickup's plain mesh has no UVs, so this editing example also exercises the missing-surface diagnostic. For a textured placement use a mesh with UVs and [pass the saved finish in draw](luau-reference.md#draw-a-saved-finish).

```toml
[generators.tiles]
version = 1
dependencies = ["rgba8", "sample"]

[generators.tiles.params]
columns = { type = "integer", default = 2, min = 1, max = 256 }
rows = { type = "integer", default = 2, min = 1, max = 256 }
light = { type = "integer", default = [255, 0, 188, 0], min = 0, max = 255 }
dark = { type = "integer", default = [10, 11, 128, 255], min = 0, max = 255 }

[materials.landing]
generator = "tiles"
version = 1
width = 512
height = 512
layers = { base = "rgba8" }
params = { columns = 4 }
```

The ID `tiles` names the root [tiles.luau](../authoring/textures/tiles.luau). The optional `dependencies` snapshot lists the other modules it imports, here [rgba8](../authoring/textures/rgba8.luau) and [sample](../authoring/textures/sample.luau). The linker follows the actual imports. A difference means the snapshot is stale. Follow the `--@import` headers through each module and update the list in `ax.toml` or omit it. Neither step runs a script. Matching IDs alone cannot prove unchanged contents or qualify a build. Missing files leave the snapshot and mode intact. You can still edit defaults and overrides.

Use `boolean` for flags. A `number` or `integer` default sets the shape to a scalar or a vector of two through four finite components. Optional inclusive bounds apply to each component. Editing a default affects every recipe that omits that setting. Override only declared settings. When a generator declares `seeded = true`, supply an unsigned 32-bit `seed` on every material using it. Otherwise omit the seed. Declare positive integer width and height and at least one `rgba8` output from `base`, `orm`, `normal`, `emissive`, `specular` and `transmission`.

Both placements now use four columns. To make west unique, copy `landing` to `[materials.west-tile]` and change only west's slot to `"west-tile"` in the same edit. Set the copy's columns to 8. Undo twice to restore sharing. The [headless check](../tests/support/document.rs) exercises this through `project.edit`, save and reopen. Run `cargo test --locked --test console document::shared_material_document -- --exact`.

The default `mode = "load"` selects generation at launch and ignores any previous baked pixels. Use `mode = "bake"` to include the finished pixels instead. Both modes keep the editable recipe and can retain a separate `last_bake` reference.

## Qualify load-time recipes

Use this workflow with a matching development build. The [cartridge](adr/0004-cartridge-budget-and-export.md#envelope-14-for-placement-materials) carries its own inputs and expected pixel hashes. Older players can reject this format. [Compatibility testing](https://github.com/nethercore-systems/nethercore-ax/issues/418) and [kit distribution](https://github.com/nethercore-systems/nethercore-ax/issues/424) are separate.

1. Run `ax-devkit copy winch game`. Add the [checker](#check-scale-and-seams-on-a-mesh) and [speckle](#chipped-paint-with-a-reusable-noise-sample) TOML examples to `game/ax.toml`. Copy `checker.luau`, `grid.luau`, `rgba8.luau`, `paint.luau`, `speckle.luau` and `white.luau` from [authoring/textures](../authoring/textures) into `game`.
2. In `[scene.records.left]` add `materials = { 2 = "scale" }`. In `[scene.records.right]` add `materials = { 2 = "enamel" }`. In `game/main.luau`, add `material = stand.material,` beside `materials` in the existing `ax.model` options.
3. Run the following from the parent directory.

```sh
ax-devkit qualify game
ax-devkit validate game
ax-devkit export game winch.axrom
ax-devkit inspect rom winch.axrom
ax-devkit test game --scenario crates --capture
```

`qualify` starts two fresh loads, compares every layer byte and records the combined work, peak temporary reservation and output hashes in `game/ax.textureproof`. Qualification measures generation only. Check the [full load](console.md#load-cost) with `ax-devkit check game OUTPUT` before sharing. A failed qualification leaves the previous proof intact. Time is advisory. Export checks the file and plans resident and graphics usage. Workshop’s **Refresh** and **Export** show the original mesh assets. They leave the generated finishes for Console to prepare at launch. Inspection reads the declarations under `material_block.generation` without allocating the finished layers. Expect two jobs and four 128×128 maps, totaling 262,144 bytes when generated.

Move just the `winch.axrom` file to a clean folder. Open it in Console, choose local play and compare the checker on the left crane with the chipped paint on the right. To try a variation, change the enamel seed to 8 and repeat step 3. Only the paint on the right should change. A Workshop drop can show the declarations and open the cartridge in Console. The mesh browser stays off because inspecting a ROM never runs its generators.

Console checks the whole set in one isolated compiler and reuses a compiled program for identical linked source. Each job starts with a fresh VM. If any job stops, exceeds the shared [startup allowance](machine.md#asset-generator-budget), or produces unexpected bytes, the load fails before Game starts and leaves an existing installation intact. After CPU admission, a graphics upload can still fail separately. Try a smaller finish for a memory error or [bake](#bake-a-material) an expensive job.

Qualify once per distinct set of load-time jobs. Keep the proof with that project or recreate it locally. Unrelated Game edits, moving the folder and additional placements of identical recipes keep it valid. Change a helper such as `rgba8.luau`, a declared default, an effective setting, a seed, dimensions or layers and you must qualify again. Rerun `ax-devkit qualify game` after a change to the tested Texture implementation, toolchain, grants, meter or launch limits, including the change to a shared startup budget. [Previously exported Texture 1 ROMs](console.md#check-old-texture-cartridges-before-a-runtime-or-vm-upgrade-418) keep their original layer hashes and need no new project proof. Check their full load against the new budget, especially for large model hierarchies. The proof grants no permissions and never travels in the ROM.

For a mixed build, select `mode = "bake"` on one material and requalify the remaining load-time set before [baking](#bake-a-material) the selected material. Only selected bakes need their current `.axbake` files. An all-baked project needs no qualification.

## Bake a material

Start with `ax-devkit copy winch game`. Put the [checker and its three helpers](#check-scale-and-seams-on-a-mesh) in `game`. Append that section's TOML example to `game/ax.toml`. Add `mode = "bake"` under `[materials.scale]`. In both `[scene.records.left]` and `[scene.records.right]`, add `materials = { 2 = "scale" }`. In `game/main.luau`, add `material = stand.material,` next to `materials` in the existing `ax.model` options.

Save this [document tool](console.md#edit-the-source-without-a-window) as `game/choose.luau`. It appends a palette and a new scale once. Leave `[materials.scale]` last in the file for this example.

```luau
local d = assert(project.read("ax.toml"))
if d.materials.scale.params == nil then
    local change = [[
params = { cells = 14, dark = [28, 44, 156, 255], light = [240, 213, 24, 255] }
]]
    return project.edit("ax.toml", d.revision, d.source .. "\n" .. change)
end
```

```text
ax-devkit script game choose.luau winch.axrom --bake scale
ax-devkit inspect rom winch.axrom
ax-devkit test game --scenario crates
```

Both cranes now share a blue and yellow checker with 14 cells per side. Inspect `scene.records` for the slot assignments and `material_block` for the single output and its views. Run the same command again. The reported `build.bake.revision` and ROM digest stay the same. To rebake an already edited material without changing its settings, the selected tool can just `return true`. Save the script with your project if you want to repeat the edit from scratch.

Check in the changed `ax.toml` and `<revision>.axbake` alongside the generator and its imports. AX writes one immutable file containing the [receipt](adr/0015-generated-assets.md) followed by all declared RGBA8 planes. The receipt covers the texture tool version, module names and exact file digests, effective settings, seed, dimensions, slots and each output digest. No PNG conversion is required. After checking the staged result and the original inputs AX saves the edits and the new `last_bake` reference together. An interrupted write can leave an unreferenced file. Prior revisions remain readable.

A fresh checkout can now run `ax-devkit validate game --json` and `ax-devkit export game winch.axrom` with the project in `game`. Neither command runs the generator. The cartridge carries the selected pixels. Changing a used helper, seed or effective setting requires an explicit rebake. Restore a missing file or bake it again. If a file is damaged, move it aside first. AX never overwrites a conflicting revision.

## Deciding what can ship

Use one rule for every author. Parse all fields strictly, reject duplicates and undeclared fields, expand versioned defaults, validate exact shapes, reject nonfinite numbers and out-of-range or fractional integers. Check dimensions and offsets with overflow detection. Use finite binary32 for ordinary material factors, normalize negative zero and apply the existing material ranges. Byte settings are integers 0–255.

DevKit checks **load** mode at export without running author code.

```text
eligible = supported(version, schema, formats)
       and admitted(closed_sources, required_operations)
       and evidence.key == key
       and evidence.qualification == current_qualification
       and evidence.complete_and_repeatable
       and fits_whole_load(evidence.cost, other_jobs)
```

- The key covers the behavior and schema versions, root ID, every reachable module ID and content digest, typed schema and effective settings, seed presence and value, dimensions and named output formats. Use sorted logical IDs, explicit types and lengths and canonical numeric bytes. Exclude paths on the host, timestamps and author identity. Validate UTF-8 source and compare content when interning.
- Static checks establish syntax, reachable imports, allowed capabilities, output sizes and known minima. They cannot establish completion, actual cost or pixel equality. Explicit preview or a headless authoring run must measure complete fresh executions with the same inputs, compare every output byte and record the cost and per-layer digests. The qualification identifies the tested host behavior and supported builds. AX checks cross-host reproducibility. Authors need no second computer.
- The project can retain that evidence separately. Export recomputes the key, checks evidence and the aggregate plan, and packages only the selected linked UTF-8 source, behavior/interface versions, typed effective inputs, seed if declared, dimensions, output bindings and expected content digests. Count the whole compressed record toward the ROM. No bytecode, extension, preview, baked pixels or authoring receipt goes into a load recipe. [#407](https://github.com/nethercore-systems/nethercore-ax/issues/407) owns encoding.
- At load, recheck declarations and capabilities, compile locally, enforce actual cumulative limits and compare output digests before publishing. Evidence cannot grant authority or bypass a runtime check. Report exhaustion or mismatched output and leave the previous installation intact. Never silently substitute a bake.
- A new deck or checker with matching evidence qualifies under the same rule. A dependency edit, missing run, changed default, different seed, disallowed operation or excessive cost fails that rule. Offer explicit requalification or a bake. An Editor-only tool can provide verified baked files via the ordinary asset path. It cannot run inside the generator profile.

**Version example.** A version 1 record for tiles with omitted columns resolves to 2 and carries 2 in the ROM. If a future version 2 defaults to 4, explicitly migrating and requalifying that project can produce a version 2 record with 4. Preserve 2 explicitly when migrating for the old result. Today a version 2 record is refused before execution. A baked layer is never implicitly regenerated.

Keep one Luau implementation. Dispatch supported behavior versions, including defaults and output semantics. Check old ROMs and sample vectors against baseline and candidate compilers on the supported targets. Compare admission, complete output bytes, work, memory, failures and recovery, including just over each limit. If behavior drifts, repair it or retain the old behavior in the shared implementation before upgrading. Intentional incompatibility needs a new version and explicit migration or rebake. There is no fixed retention promise here. Version support does not replace [exact build and ROM identity for play](peer-input.md#matched-console-releases).

## Reference results

The test above checks 2×2 texel centres in row order (01 then 10), u = 0.5 and −0.01 at v = 0 (both 1), 3×2 boundaries, reversed traversal and the four corners of a straight-alpha fill. Changing parity in the imported helper produces 10 then 01 and changes the source digest. Each axis contributes its own parity bit, so even at u = 2⁵², v = 0.5 the result is 1. Reject overflow of the cell sum, the wrong number of channels, a count of 2.5, a channel of 1.01, a wrong module role, unsupported version, invalid dimensions, unauthorized access, out-of-range writes and exhausted work or memory. A fresh white fill succeeds afterward.

Windows x64 release on an i9-12900K, 512×512 RGBA8 with the shared scanline and RGBA8 helpers. Medians of 11 runs after one warm-up include worker startup, compilation, VM setup, checking, copying and shutdown. Offline linking is separate. Framed bytes use the AX section codec before material metadata.

| Implementation | Work units | Whole call | Peak reserved host scratch | Framed source | Framed pixels |
| --- | ---: | ---: | ---: | ---: | ---: |
| Two scanlines | 58,078 | 8.99 ms | 8,391,169 B | 742 B | 885 B |
| Sampler | 2,917,047 | 105.37 ms | 8,391,508 B | 944 B | 885 B |
| Deck, seed 7 | 1,868,412 | 115.36 ms | 8,391,391 B | 726 B | 72,595 B |

The two checker implementations produce identical pixels. Copying two reusable rows saves about 96 ms here. On this simple image the sampler source alone costs 59 bytes more than the compressed pixels. The deck saves about 70 KiB before metadata. Each call uses a 1 MiB output and one 1 MiB copy into the candidate. The scratch column includes the reserved 8 MiB VM or compiler staging, whichever peaks higher. Including the isolated compiler’s process ceiling gives an upper bound of 142,606,353 bytes, separate from measured process memory and GPU use. The heap, watchdog and work allowances are test inputs.

### Whole-load calibration

The following historical measurements and trade-offs use the earlier concrete preset. See [Pour concrete](#pour-concrete) for current costs with row reuse. The [current work budget](machine.md#asset-generator-budget) covers all startup phases. The warning threshold still applies.

**Bake slow surfaces when startup matters.** In [the load experiment](../src/cartridge/export/textures/calibration.rs) the two checkers produced identical bytes. The scanline version took 9 ms, the per-pixel version 36 ms. Generating three 128² concrete maps took 241 ms. Allocating and decoding the same pixels from one baked section took 0.22 ms. The generation tests below supply already linked recipes directly to AX Core. To ship a cartridge that generates textures at launch, [qualify its load-time recipes](#qualify-load-time-recipes).

Run from the repository root with the pinned release toolchain.

```sh
cargo test --release --locked -p ax-core --lib cartridge::generation::tests
cargo test --release --locked -p ax-core --lib -- --ignored --exact cartridge::export::textures::calibration::load_cost --test-threads=1 --nocapture
```

Run the second test in 30 fresh processes to measure the following workloads. Use the printed work counts before the fixed startup weights unless indicated below. Each case starts with a new load, then immediately repeats with fresh VMs and no persistent cache. Cold and repeat include compilation, setup, execution and copy-out. Linking, hashing, compression and GPU upload are outside the interval. Cold means first run of that case in the process, with no attempt to flush the OS cache. The baked comparison starts with framed bytes in memory and ends after allocation and decoding. Check equality outside the timer.

Windows x64, i9-12900K, Rust 1.94.1, release, shared workstation at 39% average CPU use. Times are median / nearest-rank p95 (29th of 30), in ms. Peak is reserved parent scratch in bytes. Output is unique RGBA8 bytes, also the extra planned graphics charge. Last column gives compressed pixel bytes and median decode in µs. These figures exclude material metadata. For this first set of experiments the harness allows up to 16 records, 16 million units, an 8 MiB VM and 32 MiB parent scratch. The counted outputs range from one pixel to 8 MiB.

| Load | Cold | Repeat | Work | Peak | Output | Baked B / µs |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1×1 fill | 9.3 / 11.9 | 8.9 / 11.5 | 51 | 8,389,741 | 4 | 17 / 13 |
| 256² checker, rows | 9.3 / 12.2 | 9.5 / 12.3 | 16,830 | 8,391,169 | 262,144 | 744 / 111 |
| 256² checker, pixels | 35.9 / 48.2 | 34.1 / 43.1 | 729,527 | 8,391,508 | 262,144 | 744 / 97 |
| 256² deck, seed 7 | 35.5 / 51.2 | 35.4 / 45.3 | 467,324 | 8,391,391 | 262,144 | 24,238 / 240 |
| 64² concrete, seed 7 | 98.7 / 129.7 | 101.5 / 123.1 | 2,770,846 | 8,406,450 | 49,152 | 14,039 / 81 |
| 128² concrete, seed 7 | 240.6 / 267.2 | 242.2 / 286.4 | 7,125,918 | 8,406,450 | 196,608 | 49,701 / 219 |
| One 256² band | 9.0 / 10.9 | 9.1 / 11.2 | 13,611 | 8,389,741 | 262,144 | 596 / 120 |
| Same bytes, 16 bands | 143.6 / 170.3 | 147.7 / 175.6 | 14,320 | 8,389,981 | 262,144 | 596 / 124 |
| 16 references to one band | 9.4 / 11.3 | 9.3 / 12.7 | 13,750 | 8,389,981 | 262,144 | 596 / 123 |
| 16 seeds × two 256² layers | 157.0 / 183.6 | 154.2 / 181.4 | 414,528 | 8,389,981 | 8,388,608 | 3,860 / 2,268 |
| Rows, deck, concrete twice | 298.8 / 381.2 | 289.7 / 345.1 | 7,610,340 | 8,406,498 | 720,896 | 74,548 / 500 |
| Same mix replacing a live install | 296.7 / 353.3 | 292.1 / 323.0 | 7,610,340 | 8,406,498 | 720,896 | 74,548 / 506 |

**What predicts cost.** Only 12,288 native buffer units pay for the zero, fill and copy of a 256² band in either layout. Including setup and planning gives 12,318 host and 1,293 Luau units for one band, 12,832 and 1,488 for 16. The mixed job spends 27,940 on host work and 7,582,400 in Luau. At scale four the concrete generator fills 65 rows of 64 grain samples, three octaves with four corner reads each. A 128² surface adds four pore corners, one grit sample and four normal neighbours per texel. Even with shared corners this took 7,118,976 Luau and 6,942 host units. The two checkers took 4,402 and 721,205 Luau units respectively.

To separate the counters, sample remaining work around the successful VM call and subtract the sum of `Native::charge` inside it. Attribute the rest of the load to the host. An instrumented run matched all original digests and totals. With collection stopped, the largest `used_memory()` sample just before returning from a job was 1,059,304 B. This is a sample within the reservation. Even an empty 8 MiB scratch pool cannot hold the compiler reply staging (8 MiB + 1 B) plus 16 B per record. During execution the heap reservation replaces that staging and shares scratch with live bytecode. Including the compiler child’s separate 128 MiB process ceiling, the largest reservation envelope was 142,606,593 B. Physical memory use was not measured.

**Repeated source.** In the instrumented split case, 16 calls to `compile_generator` took 128 ms combined. In a separate trial retain just the preceding successful wrapper, program and charge until the next call in the same batch. Reuse only on identical linked text. Clear on a miss and at batch end. Still create an isolated VM and charge all existing work on every distinct recipe. Alternate fresh compilation and this variant for 30 pairs. With 65% host load, cold median / p95 went from 177 / 189 to 14.5 / 16.1 ms for 16 bands. Padding the two-layer program to 4,096 source bytes per record gave 187 / 204 to 23.0 / 24.9 ms for the 8 MiB case. Both improved in every pair. A single band and the aliases each stayed around 11–12 ms. The experiment preserved all bytes and charges. Consider a disk cache only after including validated reads, writes and eviction in a repeat-launch study.

**Installed costs.** In the overlap test, hold 255 MiB in each ordinary asset pool plus one generated 256² band. The mixed replacement adds 721,160 B resident including directories and 720,896 B graphics. Peak totals are 268,370,240 and 268,369,920 B. Every reservation returns to zero on teardown. The generation tests also exercise exact and one-short work, scratch, resident and graphics bounds. Cancellation and timeout release the candidate and preserve the prior pixels. A later load succeeds.

For a device control, bake the documented concrete on both Winch cranes. Add the rigid glTF from `tools/test_gltf_material.py` with OPAQUE coverage and repeat the five 2×2 source PNGs to 4090². AX packs AO into ORM. On RTX 3080 Vulkan at 640×360 the 113,412 B ROM used 267,846,208 image bytes, 268,238,848 staging bytes and 267,929,196 B planned graphics. Resident usage peaked at 267,908,370 B and fell to 34,953 B after upload. These are AX charges. Driver allocations are opaque. The baked concrete bytes matched the generated layers. At 4096² the panel exceeded resident capacity. The previous ROM survived and still ran.

**Trade-off.** The 100 ms cold p95 goal fits simple presets on this machine. Even 64² concrete missed it here. For the larger follow-up run 30 fresh processes at 32 million work and 16 MiB heap, using the same concrete at 256² and a single 1024² job with three full-buffer fills (base 127, ORM 211, normal 176). Raising 16 million work to 32 million let 256² concrete finish at 24,545,182 units and 798 / 937 ms cold. Its three maps occupy 786,432 B. Increasing the generator heap from 8 to 16 MiB let a 1024² three-layer solid fill finish at 589,876 units and 15.9 / 18.6 ms cold. The fill needs 12 MiB just for its pixels. Repeat medians / p95 were 844 / 1,038 ms and 16.0 / 19.5 ms respectively. Peak parent reservations were 16,795,058 and 16,778,295 B. A 1 ms watchdog on the 256² job stopped it locally. The same inputs succeeded on a fresh load.

**Original calibration for [#400](https://github.com/nethercore-systems/nethercore-ax/issues/400).** The original decision set 25 million units per cartridge load and 32 MiB peak temporary memory including a 16 MiB generator VM. The [current limits](machine.md#asset-generator-budget) pool that work with Game startup and double both memory allowances. A 16 million allowance would have required baking the original large concrete. Raising it to 32 million would give a slow job more room without improving startup. There is no separate quota on texture count, dimensions, presets or output bytes. Gameplay, rollback, older baked games and offline baking are unchanged.

**Warn about slow starts.** Aim for roughly 500 ms from Play to first frame on the development PC. The [host boot mark](https://github.com/nethercore-systems/nethercore-ax/issues/896) can cover about 1.5 s on slower machines. When a launch is slow, show the author how long the load took, which jobs cost the most and how to bake those materials. Keep loading past the animation when needed. A missed timing goal cannot invalidate a cartridge or silently switch storage modes. These are targets for Player and DevKit. The measurements below cover generation alone.

The launch checks reserve 250,000 units per distinct compilation and 8,192 per fresh VM before metering the same jobs. These proposed weights correspond to roughly 8 ms and 0.26 ms at the observed cost of the concrete loop. Charge independently of platform, scheduling and cache hits. The 256² concrete then needs 24,803,374 units, leaving 196,626 for everything else. It fits the work allowance but already exceeds the 500 ms goal.

Vary only the concrete size in the mixed case above, or use two distinct 128² concrete jobs with seeds 7 and 8. Rotate the starting case across 30 fresh processes at 40% average CPU use. Each line includes the startup weights in work. Cold and repeat show median / p95 in ms. The timing trial used a 32 million ceiling. Repeating the cases with the original 25 million allowance and startup charges gave identical output and execution counts.

| Load | Work | Cold | Repeat | Cold runs within 500 ms |
| --- | ---: | ---: | ---: | ---: |
| Mix with 144² concrete | 9,927,284 | 356 / 388 | 344 / 394 | 30 of 30 |
| Mix with 176² concrete | 13,556,340 | 471 / 540 | 470 / 559 | 25 of 30 |
| Mix with 192² concrete | 15,643,028 | 541 / 639 | 535 / 635 | 4 of 30 |
| Two 128² concrete finishes | 14,518,222 | 513 / 582 | 508 / 574 | 12 of 30 |
