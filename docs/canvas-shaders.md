# Change a sprite and text palette

Use DevKit and Console from the same build. Start in a writable folder with both tools on your path. These steps use a copy of Riders for its two-player session.

```sh
ax-devkit copy riders Game
```

Append this entry to `Game/ax.toml`.

```toml
[shaders.palette]
file = "palette.toml"
```

Create `Game/palette.toml`. The fragment hook turns bright pixels red and darker pixels cyan. It keeps the sprite or letter's opacity.

```toml
version = 1
domain = "canvas"
source = """
fn canvas_fragment(v: Canvas) -> vec4f {
    let ink = ax_param_ink();
    let rgb = select(vec3f(0, 1, 1), ink.rgb, v.color.r > 0.5);
    return vec4f(rgb, ink.a * v.color.a);
}
"""
[parameters]
ink = { default = { color = [1.0, 0.0, 0.0, 1.0] } }
```

Replace `Game/main.luau` in the copy. The two bars use the same white and gray texels from built-in sprite 1. Each label uses the same palette as its bar.

```luau
local function noop() end

local function draw()
    ax.canvas(320, 180)
    ax.sprite(1, 1, 1, 1, 1, 0, 0, 320, 180, 0x101010ff)
    local palette = ax.shader("palette")
    local ink = palette.parameter("ink")
    local second = palette.instance()
    second.set(ink, {0, 1, 0, 1})

    ax.sprite(1, 1, 1, 2, 1, 80, 48, 160, 24, 0xffffffff, nil, palette)
    ax.text(2, "P1", 48, 56, 0xffffffff, nil, nil, palette)
    ax.sprite(1, 1, 1, 2, 1, 80, 96, 160, 24, 0xffffffff, nil, second)
    ax.text(2, "P2", 48, 104, 0xffffffff, nil, nil, second)
end

return {init = noop, update = noop, draw = draw}
```

Check the project and export it.

```sh
ax-devkit validate Game
ax-devkit export Game palette.axrom
```

Copy `Game/session.json` beside `palette.axrom`. In that folder, inspect one frame without opening a window. Console takes bare filenames for both files.

```sh
ax-console check-texture palette.axrom --session session.json --ticks 1 --neutral --local-slots 1 --size 320x180 --out first
```

On Windows, open `palette.axrom` in Console and choose **Play locally**. Look for a red P1 and a green P2. Each bar ends in cyan. Change `{0, 1, 0, 1}` to `{1, 1, 0, 1}` in the copy, export to `yellow.axrom` and open that ROM. Only P2 and the left half of its bar turn yellow. The ROM contains the shader. Move it anywhere to play. For another command-line check, take `session.json` too and use a fresh output folder.

In `first/report.json`, check `graphics.canvas_shaders` for one prepared variant and no refusal. In `graphics.last_frame.hud`, expect five batches and six custom quads. If an effect falls back to ordinary drawing, read `canvas_shaders.first_refusal` and `last_frame.hud.effects.first_refusal`. The first covers preparation, the second covers frame work. The original draw stays in place. See [workload checks](#workload-checks).

## Select an effect

Pass an optional material after the clip in `ax.sprite` or after the alignment in `ax.text`. Use `nil` for skipped arguments. A material from `ax.shader` or one of its instances works. Each call captures the [effective values](luau-reference.md#inspect-shader-parameters-in-draw) of that draw, including all glyphs in a text call. Later changes apply to later draws. Omit the material for ordinary rendering.

Visible neighbors batch when their pipeline, source atlas, used texture bindings and projected clip match. A change in any of those starts another batch. Numeric values, tint, source region and unused texture slots can vary within a batch. A fully clipped quad draws nothing. AX keeps submission order and composites the HUD after scene exposure and bloom.

## Canvas version 1

Each hook is optional. The host calls your function and supplies both WGSL entry points. A Canvas file with helpers alone draws normally. For whole-view effects, use a [Screen shader](screen-shaders.md). To paint a model or change its response to each light, use a [Surface shader](surface-shaders.md).

| Function | Inputs | Return |
| --- | --- | --- |
| `fn canvas_vertex(v: Canvas) -> Canvas` | `v.position` and `v.uv` are local `vec2f` coordinates. `v.color` is the straight linear RGBA tint. | Return a copy with any changes to position, UV or tint. AX keeps the projected geometry inside the submitted rectangle and applies the scissor. |
| `fn canvas_fragment(v: Canvas) -> vec4f` | The interpolated local position and UV plus `v.color`, the sprite or glyph sample times the tint. | Straight linear RGBA. AX clamps the result to 0–1, premultiplies the RGB and blends in submission order. |

Local position runs from (0, 0) at the top left to (1, 1) at the bottom right of the original quad. UV uses the same convention within the selected image region. Clipping preserves that range. Unchanged coordinates use the ordinary pixel-center rules. Modified UV samples the nearest texel, clamped to the region. For a horizontal flip, add this function inside the same source string.

```wgsl
fn canvas_vertex(v: Canvas) -> Canvas {
    var out = v;
    out.uv.x = 1.0 - v.uv.x;
    return out;
}
```

Both stages can read `ax_time()`, seconds since the initial state. It is zero before the first update and advances by one tick with each corrected simulation step. Tick 59 at 120 Hz supplies a half-second value. Shader results never enter simulation.

Call `ax_param_NAME()` for a declared value. Scalars, vectors, integers, booleans and colors give `f32`, `vec2f` through `vec4f`, `i32`, `bool` and straight linear `vec4f`, respectively. For a `texture2d` parameter use `ax_param_NAME(uv)` with a `vec2f` over the whole declared atlas. It returns a clamped nearest sample as linear RGBA. In the accessor name encode an underscore as `_u` and a hyphen as `_h`. For example, `rim-light` becomes `ax_param_rim_hlight()`.

Call WGSL built-ins such as `mix` normally. AX rejects a hook if an AX call for projection, sampling or parameter access would resolve to your helper. For example, name a helper `mixer` so `mix` still blends the quad edges. Local names inside a function are fine. Give types and aliases names distinct from WGSL built-ins. AX supplies `vertex`, `fragment`, `Canvas`, `ax_time` and the parameter accessors.

Use local values, math, helpers, branches and bounded loops. A supported loop has the form `for (var i = 0u; i < 4u; i++)`. Use a constant unsigned bound and leave the counter alone in the body. Derivatives such as `fwidth` belong in fragment code. Omit stage attributes, resource declarations, pointers, atomics, storage writes, discard and pipeline overrides. The host owns resources, projection, targets and compositing.

## Draw a procedural shape

Replace the fragment function in the example with this one. Set each bar's width and height to 32 and use a single white texel as its source. Omit the material on the two text calls. Each sprite becomes a colored disk with a soft edge. The quad and clip still belong to the original sprite.

```wgsl
fn canvas_fragment(v: Canvas) -> vec4f {
    let d = length(v.uv - vec2f(0.5)) - 0.4;
    let ink = ax_param_ink();
    return vec4f(ink.rgb, ink.a * (1.0 - smoothstep(-0.02, 0.02, d)));
}
```

## Workload checks

DevKit and Console apply the same experimental Canvas policy. The [measurements and reproduction steps](render-measurements.md#canvas-workload-protocol-v1) explain its scope. These are host settings for this implementation. They can change independently of version 1.

| Check | Current allowance | What to change if the check fails |
| --- | --- | --- |
| Values per active asset | 1,024 packed bytes | Remove unused parameters. Each scalar, integer or boolean costs four bytes. A vector or color costs four per component. |
| Extra textures per active asset | 15 declared slots | Reuse an accessor for the same atlas. Repeated declarations count separately. |
| Interpolants | Five host locations | Use the supplied `Canvas` fields. Only AX generates the stage interface. |
| Work per hook | 512 weighted operations and eight additional samples | Reduce loop bounds, shorten helpers or read an atlas once and reuse the value. |

For an `admission` error, read the requested and allowed quantities at the named hook. A helper costs work each time the hook calls it. Both sides of a branch count. The checker multiplies nested loop bounds and includes the final condition check. Each call to `ax_param_NAME(uv)` costs one sample in addition to the accessor's operations. The normal sprite or glyph sample belongs to the host. Files with helpers alone still undergo source validation. Only a linked Canvas hook incurs these workload checks.

Try a finite negative control in the example. Replace `source` with the following text. Validate with 44 iterations, then change 44 to 45 and validate again. The latter should report **stage operations**. Restore the working version before exporting.

```wgsl
fn canvas_fragment(v: Canvas) -> vec4f {
    var c = v.color;
    for (var i = 0u; i < 44u; i++) {
        c = c * 0.99;
    }
    return c;
}
```

Canvas and Screen share up to eight pipeline variants per installation in asset ID order. They share 16 compile attempts, including failures. Each frame shares one allowance across all views, including 4,096 custom draws and four logical canvases of coverage. Count each custom quad and each selected Screen stage as one draw. A vertex hook can cover the same pixel twice, so both triangles count. [Frame work and sampling](render-measurements.md#what-the-host-meters) also count. Reduce the reported quantity or leave the effect off less important draws. Unused helper files need no pipeline.

## Read a failure

Use `ax-devkit validate PROJECT --json` and inspect `errors[].shader`. For a refused ROM, inspect `shader` in the Console report. `manifest_sha256` identifies the manifest and `shader` names the asset. When parsing stops before a function can be identified, the report gives `stage = "module"` and `entry = "unknown"`. Lines and columns start at 1. If no location is available, the report uses `#module` and omits the line and column. DevKit maps a verbatim source string to its TOML file. A ROM holds only the decoded string, so `#source` counts within that string. Escaped strings can use this form too.

| Phase | What to check |
| --- | --- |
| `parse` | WGSL spelling, syntax or conversion errors. |
| `ir` | Naga's type, control-flow or stage checks. |
| `admission` | Hook signatures, resource access, loop proof or the requested workload. |
| `workspace` | AX needs more temporary space for the generated source and typed material data. |
| `module`, `pipeline`, `backend` | Host compilation. Check the format, layout and adapter in `graphics`. A generated location includes a short excerpt. |

An unsupported interface version names the asset in the project error. A failed load keeps the installed cartridge. AX validates every shader at export and again when reading the cartridge. During installation it can reuse the Canvas checks for the same directory position and exact record, including the shader name, source, interface and defaults. A missing or changed record needs a fresh check. Each preparation still needs the same workspace and takes values and atlas references from the current asset.

Only the current device in the running process can reuse a compiled pipeline. The generated source, contract version and target format must match. A failed compilation leaves the last good pipeline intact and submits no draw for the failed candidate. The cache never travels in the ROM.

## Renderer regression

On a Linux host provisioned with a CPU Vulkan adapter, select its manifest as in the [Frames check](console.md). From the source checkout run the following command.

```sh
cargo test --release --locked -p ax-core --bin ax-console presentation::shaders::software_vulkan -- --exact --ignored --nocapture
```

Require one passing test. The test uses a fixed exported project, compares ordinary and identity draws, checks a clipped glyph, fragment tint and vertex flip, changes a default on a warm pipeline, switches devices and deliberately requests an incompatible integer target. A missing software adapter must fail. This proves the tested rendering path only. See the [workload protocol](render-measurements.md#canvas-workload-protocol-v1) for the separate cost and recovery test. Use the [palette walkthrough](#change-a-sprite-and-text-palette) to check a real Game and the report in a matching kit.
