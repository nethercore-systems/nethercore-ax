# Grade the scene and pixelate the display

Use DevKit and Console from the same build. In a writable folder, start with the playable Flight example.

```sh
ax-devkit copy flight Game
```

Append these entries to `Game/ax.toml`.

```toml
[shaders.grade]
file = "grade.toml"

[shaders.crt]
file = "crt.toml"

[shaders.blocks]
file = "blocks.toml"
```

Create the three files beside `ax.toml`. In `grade.toml`, warm the kites before tone mapping. The riders and score keep their original colors at this stage.

```toml
version = 1
domain = "screen"
source = """
fn screen(v: Screen) -> vec4f {
    let scene = ax_input(v.uv);
    return vec4f(scene.rgb * ax_param_gain(), 1);
}
"""
[parameters]
gain = { default = { vec3 = [2.0, 0.85, 0.45] } }
```

In `crt.toml`, add alternating scanlines and darken the corners. This effect will cover the riders and score too.

```toml
version = 1
domain = "screen"
source = """
fn screen(v: Screen) -> vec4f {
    let c = ax_input(v.uv);
    let scan = select(1.0, 0.58, u32(v.position.y) % 2u == 1u);
    let edge = v.uv - 0.5;
    let falloff = 1.0 - 0.9 * dot(edge, edge);
    return vec4f(c.rgb * scan * falloff, 1);
}
"""
```

In `blocks.toml`, give every pixel in a six-pixel square the color of its center.

```toml
version = 1
domain = "screen"
source = """
fn screen(v: Screen) -> vec4f {
    let step = ax_param_pixels();
    let center = (floor(v.position / step) + 0.5) * step;
    return ax_input(center / v.size);
}
"""
[parameters]
pixels = { default = { scalar = 6.0 }, min = 1.0, max = 32.0 }
```

In `Game/main.luau`, add these two lines just above `ax.canvas(160, 128)` inside `draw`.

```luau
    ax.shader("grade").screen("hdr")
    ax.shader("crt").screen("display")
```

Validate and export the copy.

```sh
ax-devkit validate Game
ax-devkit export Game warm.axrom
```

Open `warm.axrom` in Console. Look for a warmer scene and fine dark lines across the score. To try a different look, replace **both** added lines with the following call, then export to `blocks.axrom`. Change the default in `blocks.toml` from 6 to 12 for larger squares.

```luau
    ax.shader("blocks").screen("display")
```

For an offscreen check, move the ROM and a copy of `Game/session.json` into an empty folder and run Console there. The ROM includes the effects.

```sh
ax-console check-texture warm.axrom --session session.json --ticks 1 --neutral --size 640x512 --out first
```

In `first/report.json`, expect one `hdr` draw, one `display` draw and zero `fallbacks` under `graphics.last_frame.screen`. For the blocks example, use the second ROM and a fresh output folder. Expect one display pass.

## Choose the stage

A Screen shader has one function, `fn screen(v: Screen) -> vec4f`. During draw, select up to one effect per stage for the current view. AX always executes them in the order below, even if the calls appear in reverse order. Duplicate selections are draw errors.

| Call on a material or instance | Completed color input | What happens to the result |
| --- | --- | --- |
| `m.screen("hdr")` | Linear HDR scene after glass and multisample resolve. No Game HUD. | AX stores opaque RGB in RGBA16F, clamped to 0–65,504. Optional player bloom and tone mapping follow. |
| `m.screen("display")` | Tone-mapped picture including Game sprites and text, decoded from sRGB to linear display RGB. | AX clamps RGB to 0–1, writes opaque sRGB and then handles any enlargement and host overlays. |

Use the [restricted WGSL subset](canvas-shaders.md#workload-checks) with plain value helpers. Fragment derivatives are available under WGSL uniformity rules. AX supplies the vertex stage and all bindings. The returned alpha is ignored. AX supplies a different output attachment, so sampling another pixel always reads the finished input. A hook cannot read its own writes, a neighboring seat, scene depth, a previous frame or the host controls. No image data returns to Game.

- `v.size` is the active viewport width and height in render pixels. `v.position` is the local pixel center, starting at (0.5, 0.5) in the upper left. Positive Y points down. `v.uv` is `v.position / v.size`. All three are `vec2f`.
- `ax_input(uv)` returns a `vec4f` from the nearest texel, clamped to the active viewport. To read one pixel to the right use `ax_input(v.uv + vec2f(1, 0) / v.size)`.
- Resize and split layout can change each view's size. Fit changes how the HUD sits in the view. The shader covers the whole view, including margins. If Console reduces the image during live play, the hook runs at that reduced size before enlargement. Padding in shared targets is inaccessible.
- `ax_time()` gives corrected Game time in seconds, starting at zero before the first update. Each `screen` call snapshots the [effective parameter values](luau-reference.md#inspect-shader-parameters-in-draw) of that material or instance. Use the [same getters as Canvas](canvas-shaders.md#canvas-version-1), including `ax_param_NAME(uv)` for a declared `texture2d` atlas.

For example, replace the grade call with a cooler version for a single view.

```luau
    local grade = ax.shader("grade")
    local cool = grade.instance()
    cool.set(grade.parameter("gain"), {0.55, 1, 1.6})
    cool.screen("hdr")
```

## Check a refusal

Use `ax-devkit validate Game --json` for source errors. The same [workload checks](canvas-shaders.md#workload-checks) apply to both domains. A Screen hook prepares two pipeline formats at install so changing stages during play requires no compilation. Check `graphics.screen_shaders.first_refusal` for a preparation failure.

Canvas draws, then HDR and display draws in view order, share one frame allowance. Each selected Screen stage costs one draw and a share of the reference screen divided among local views, rounded up. Every `ax_input` and auxiliary texture read counts. On refusal the view keeps its completed input for that stage. Read `graphics.last_frame.screen.first_refusal` for the reason. A refusal for a specific draw includes its stage and zero-based view. A frame-wide refusal has no selected view. Try fewer reads or simpler arithmetic. AX retries on the next draw.

AX budgets 128 operations per pixel on a 1280 × 720 reference screen. Capturing a full view at 960 × 540 leaves the charge and allowance unchanged. The static estimate counts both sides of a branch, even when a parameter disables a warp. If the idle pass would leave the picture unchanged, skip `.screen("hdr")` in draw. If it still adjusts the picture, try sharing an input sample between channels and check the result in motion. [Capture the affected ticks](console.md#capture-confirmed-frames-without-a-window) to see the first fallback in the test summary.

At most one HDR image the size of the largest view and one display image the size of the render target are needed. The frame report lists their combined `scratch_bytes` separately from `upload_bytes` for the parameters. Omitting the calls leaves the original path with no Screen pass or scratch image.
