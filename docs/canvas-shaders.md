# Check a Canvas shader

DevKit can check your WGSL on a machine without a graphics adapter. Console repeats these checks when it loads a ROM. **Games cannot attach a hook to a draw yet.** Use the [two-bar example](luau-reference.md#inspect-shader-parameters-in-draw) to see a parameter change in a running Game. Only the fixed renderer tests draw with hooks.

Start with that example and replace just the `source` field in `pulse.toml`. Keep the version, domain and both parameters.

```toml
source = """
fn canvas_fragment(v: Canvas) -> vec4f {
    let tint = mix(vec4f(1.0), ax_param_tint(), ax_param_gain());
    return v.color * tint;
}
"""
```

Run `ax-devkit validate PROJECT` and `ax-devkit export PROJECT game.axrom`. A valid hook passes both commands. Remove the closing brace and try again. DevKit names the shader, file, location and reason. Correct the source before exporting again.

## Canvas version 1

Each hook is optional. The host calls your function and supplies both WGSL entry points. A file with helpers alone remains valid. Surface and Screen declarations can contain helpers, but those domains have no implemented hooks.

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

Both stages can read `ax_time()`, seconds since the initial state. It is zero before the first update and advances by one tick with each corrected simulation step. The renderer test supplies tick 59 at 120 Hz for a half-second value. Shader results never enter simulation.

Call `ax_param_NAME()` for a declared value. Scalars, vectors, integers, booleans and colors give `f32`, `vec2f` through `vec4f`, `i32`, `bool` and straight linear `vec4f`, respectively. For a `texture2d` parameter use `ax_param_NAME(uv)` with a `vec2f` over the whole declared atlas. It returns a clamped nearest sample as linear RGBA. In the accessor name encode an underscore as `_u` and a hyphen as `_h`. For example, `rim-light` becomes `ax_param_rim_hlight()`.

Call WGSL built-ins such as `mix` normally. AX rejects a hook if an AX call for projection, sampling or parameter access would resolve to your helper. For example, name a helper `mixer` so `mix` still blends the quad edges. Local names inside a function are fine. Give types and aliases names distinct from WGSL built-ins. AX supplies `vertex`, `fragment`, `Canvas`, `ax_time` and the parameter accessors.

Use local values, math, helpers, branches and bounded loops. A supported loop has the form `for (var i = 0u; i < 4u; i++)`. Use a constant unsigned bound and leave the counter alone in the body. Derivatives such as `fwidth` belong in fragment code. Omit stage attributes, resource declarations, pointers, atomics, storage writes, discard and pipeline overrides. The host owns resources, projection, targets and compositing.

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

## Read a failure

Use `ax-devkit validate PROJECT --json` and inspect `errors[].shader`. For a refused ROM, inspect `shader` in the Console report. `manifest_sha256` identifies the manifest and `shader` names the asset. When parsing stops before a function can be identified, the report gives `stage = "module"` and `entry = "unknown"`. Lines and columns start at 1. If no location is available, the report uses `#module` and omits the line and column. DevKit maps a verbatim source string to its TOML file. A ROM holds only the decoded string, so `#source` counts within that string. Escaped strings can use this form too.

| Phase | What to check |
| --- | --- |
| `parse` | WGSL spelling, syntax or conversion errors. |
| `ir` | Naga's type, control-flow or stage checks. |
| `admission` | Hook signatures, resource access, loop proof or the requested workload. |
| `workspace` | AX needs more temporary space for the generated source and typed material data. |
| `module`, `pipeline`, `backend` | Host compilation. Check the format, layout and adapter in `graphics`. A generated location includes a short excerpt. |

A failed load keeps the installed cartridge. The host revalidates before considering a cached pipeline. Only the current device in the running process can reuse it. The generated source, contract version and target format must match. New values and atlas references come from the current asset. A failed compilation leaves the last good pipeline intact and submits no draw for the failed candidate. The cache never travels in the ROM.

## Renderer regression

On a Linux host provisioned with a CPU Vulkan adapter, select its manifest as in the [Frames check](console.md). From the source checkout run the following command.

```sh
cargo test --release --locked -p ax-core --bin ax-console presentation::shaders::software_vulkan -- --exact --ignored --nocapture
```

Require one passing test. The test uses a fixed exported project, compares ordinary and identity draws, checks a clipped glyph, fragment tint and vertex flip, changes a default on a warm pipeline, switches devices and deliberately requests an incompatible integer target. A missing software adapter must fail. This proves the tested rendering path only. See the [workload protocol](render-measurements.md#canvas-workload-protocol-v1) for the separate cost and recovery test. Game-facing controls remain a separate step.
