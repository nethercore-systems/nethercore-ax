# Paint an imported model and shade its lights

Try this on the two moving cranes in Winch. The orange and blue finishes keep their original tint. You can switch the procedural coating and the banded lighting independently, without duplicating the mesh.

Use DevKit and Console from the same kit in a writable directory.

```sh
ax-devkit copy winch Game
```

Append this to `Game/ax.toml`.

```toml
[shaders.coat]
file = "coat.toml"
```

Create `Game/coat.toml` beside it.

```toml
version = 1
domain = "surface"
source = """
fn surface(v: Surface) -> Surface {
    let phase = 12.0 * (v.local_position.x + v.local_position.y);
    let width = clamp(fwidth(phase), 0.002, 0.24);
    let stripe = smoothstep(0.25 - width, 0.25 + width, abs(fract(phase) - 0.5));
    if !ax_param_paint() { return v; }
    var s = v;
    s.albedo *= mix(0.18, 1.0, stripe);
    s.roughness = mix(0.24, 0.65, stripe);
    s.emission += vec3f(0.2, 1.5, 3.0) * (1.0 - stripe);
    return s;
}

fn light(v: Light) -> vec3f {
    if !ax_param_bands() { return v.standard; }
    let cosine = dot(v.normal, v.direction);
    let level = select(0.0, select(0.06, 0.35, cosine > 0.65), cosine > 0.0);
    return v.albedo * level;
}
"""
[parameters]
paint = { default = { bool = true } }
bands = { default = { bool = true } }
```

In `Game/main.luau`, add these lines immediately after `local color = colors[seat]`. Start with just the coating on player one, and just the light bands on player two.

```luau
local coat = ax.shader("coat")
coat.set(coat.parameter("paint"), seat == 1)
coat.set(coat.parameter("bands"), seat == 2)
```

Replace the `materials` line in the following `ax.model` call.

```luau
materials = {Ivory = {tint = color, shader = coat}},
```

```sh
ax-devkit validate Game --json
ax-devkit export Game cranes.axrom
```

Open `cranes.axrom` in Console. Set both booleans to `true` to combine the looks. Use `false` for both to see the original material response. Removing the `shader` field altogether also removes the custom work. Re-export to a fresh name and open it. You can move the ROM without the project directory.

For an offscreen check, put the exported ROM and a copy of `Game/session.json` in an empty folder. Run the following command there.

```sh
ax-console check-texture cranes.axrom --session session.json --ticks 2 --neutral --local-slots 1,2 --out look
```

In `look/report.json` check `graphics.surface_shaders.prepared` and `graphics.last_frame.surface`. Expect six paint batches across the two cranes and zero fallbacks. The smaller example sizes include linear HDR readback.

## Where a finish goes

Use a named or one-based **imported material slot** on a model or skin. For example, use either call below when the mesh on a scene record has a finish named `Paint`. Pass the record's saved material selection too if it has [generated maps](texture-generation.md).

```luau
local coat = ax.shader("coat")
local copy = coat.instance()
copy.set(coat.parameter("bands"), false)
local edits = {Paint = {shader = copy, tint = 0xff8030}}
ax.model(r.mesh, r.world, {material = r.material, materials = edits})
-- Or place the same mesh without requesting its node transforms.
ax.mesh(r.mesh, r.world, r.material, {materials = edits})
```

AX applies the saved maps and per-slot factors before the hook. Each placement snapshots the [effective values](luau-reference.md#inspect-shader-parameters-in-draw) once per edited slot, even if several primitives use it. Later edits affect later draws. A plain RGB replacement or a mesh without an imported slot has no finish to edit. The shader and its instances exist only during draw.

When a project declares a `surface` function, export retains the selected UVs and authored tangents with normals even on parts without image maps. On those parts AX uses `TEXCOORD_0`. Either attribute can be supplied independently. These extra vertex fields can increase mesh storage. A `light` function alone needs neither field.

## Surface version 1

Use either function or both in a single `domain = "surface"` asset. Start with `var s = v;`, change one field and return `s`. For example, `s.roughness = 0.3;` sharpens highlights on a rough surface without changing its color or lights.

| Input | Meaning |
| --- | --- |
| `v.local_position`, `v.world_position` | Mesh coordinates before posing and world coordinates after posing and placement, in metres. |
| `v.uv`, `v.color` | Mesh UV before slot transforms and linear RGBA vertex color. Missing values are zero UV and white. |
| `v.screen_uv` | Projected position in this camera, from top left (0,0) to bottom right (1,1). Offscreen casters can lie outside that range. |
| `v.view` | Unit world direction toward the eye, parallel on an orthographic camera. |
| `v.tangent`, `v.bitangent` | World directions around the mapped normal with the mesh handedness. They can be zero without a usable tangent frame. |

Only the following returned fields change the material.

| Field | Meaning |
| --- | --- |
| `albedo` | Linear base RGB including texture, tint and enabled vertex color, clamped to 0–1. |
| `normal` | World direction after mapping and face orientation. AX normalizes changes and keeps the input for a near-zero result. For a signed tangent-space unit vector `m`, use `v.tangent*m.x + v.bitangent*m.y + v.normal*m.z`. |
| `roughness`, `metallic`, `specular`, `occlusion` | Scalars from 0 to 1. Roughness is perceptual. Specular controls dielectric reflectance with the imported tint and strength. Occlusion scales indirect diffuse. |
| `emission` | Independent linear HDR RGB, clamped to 0–65504, before fog and tone mapping. |
| `alpha` | Straight coverage from 0 to 1 before a mask cutoff or blending. A solid pipeline stays opaque. |

A mask includes equality at its cutoff. Prefer a positive cutoff for a dissolve. On a blended finish, start from a material that already needs alpha blending. A shader cannot reorder geometry, enable transmission or choose a pipeline. AX applies the [ordinary glass and shadow rules](luau-reference.md#see-through-a-glass-surface). For a mask, blend or glass caster it evaluates the finish again before testing depth. Vertex position, UV, time, view direction and projected camera UV are available there too. Use UV or local position for a stable cutout. Raster derivatives and face orientation can differ from the camera pass. On unlit finishes only base color, emission and coverage affect the picture.

## Direct light

`fn light(v: Light) -> vec3f` returns a nonnegative linear RGB **response to unit white light**. The engine supplies one direction at a time. The shadow test and the light's color, intensity, range falloff and cone weight multiply this response once. The hook cannot sample the shadow map or inspect those factors. A point or spot outside its range contributes nothing.

- `v.direction` points from the surface toward the light. `v.view` points toward the camera. Both and `v.normal` are world directions.
- `v.albedo`, `v.roughness`, `v.metallic` and `v.specular` are the evaluated values after `surface`.
- `v.standard` includes the standard diffuse and GGX response and the clamped cosine. Return it unchanged or add a second lobe. For a custom response choose your own angle dependence, as in the bands example.
- AX accumulates direct light and combines it with ambient, sky, reflections, transmission and emission. These other terms never call `light`. To see them alone, set an ambient light and remove the direct lights. Omitting *all* lights restores default daylight.

For a texture ramp, add `17 = "ramp.png"` under `[atlases]` in the project and `ramp = { default = { texture2d = 17 } }` under `[parameters]` in the shader. A horizontal strip with four color swatches gives four bands from grazing to head-on. Replace the light function with this one.

```wgsl
fn light(v: Light) -> vec3f {
    let cosine = saturate(dot(v.normal, v.direction));
    let ramp = ax_param_ramp(vec2f(cosine, 0.5)).rgb;
    return v.albedo * ramp * cosine;
}
```

Both hooks can use `ax_time()` in corrected Game seconds and the [typed parameter getters](canvas-shaders.md#canvas-version-1). Declared atlas reads use nearest texels clamped to the image. Use derivatives such as `fwidth` only in uniform control flow in `surface`. The clustered light loop can diverge, so `light` and its helpers cannot take derivatives. AX supplies the fixed vertex outputs. There are no custom varyings, scene reads or framebuffer writes.

## More finishes

Replace the WGSL in `source` to try these separately. Leave the declarations in place if draw still calls `coat.parameter`.

**Rippling water.** The moving normal changes the standard highlight. This uses the world axes on a horizontal sheet.

```wgsl
fn surface(v: Surface) -> Surface {
    var s = v;
    let wave = sin(v.world_position.xz * vec2f(4,7) + ax_time() * vec2f(1,-2));
    s.normal = normalize(v.normal + vec3f(wave.x, 0, wave.y) * 0.18);
    s.albedo = vec3f(0.02,0.16,0.25);
    s.roughness = 0.15;
    return s;
}
```

**Dissolving cutout.** Use a UV-mapped glTF `MASK` slot with cutoff 0.5 and a directional light with `shadows = true`. Put a receiver behind it. The missing portion also disappears from the shadow.

```wgsl
fn surface(v: Surface) -> Surface {
    var s = v;
    let edge = 0.5 + 0.4 * sin(ax_time());
    s.alpha *= select(0.0, 1.0, v.uv.x < edge);
    return s;
}
```

**Energy shield.** Use a curved shell with a translucent imported finish for a see-through center. The same rim can illuminate a solid object. The refraction direction is analytic and reads no scene pixels.

```wgsl
fn surface(v: Surface) -> Surface {
    var s = v;
    let ray = refract(-v.view, v.normal, 0.67);
    let rim = pow(1.0 - saturate(dot(v.view, v.normal)), 2.0);
    s.emission = (vec3f(0.1,2,7) + abs(ray)) * (0.1 + rim);
    s.alpha = 0.15 + rim * 0.8;
    return s;
}
```

## Check a refusal

Use `ax-devkit validate Game --json` for module and type errors. During play look for `first_refusal` in `graphics.surface_shaders` at install or `graphics.last_frame.surface` at draw. A rejected batch uses its ordinary finish for both color and depth. Try fewer reads, simpler functions or fewer large hooked surfaces. The [workload settings](render-measurements.md#surface-and-direct-light) count direct-light work once for every admitted light over the covered area. A new layout or sample count can compile on first use. Different parameter values reuse the same pipeline.
