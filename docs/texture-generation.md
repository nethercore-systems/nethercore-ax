# Generating a texture in Luau

**Development contract 1.** You can run the [examples](../authoring/textures) against the AX host in this checkout. The downloadable DevKit cannot yet put one into a cartridge. Use normal images in current projects. [#354](https://github.com/nethercore-systems/nethercore-ax/issues/354) tracks delivery, including an ordinary game running from its ROM.

```sh
cargo test --locked --release -p ax-core --lib cartridge::export::textures -- --nocapture
```

[rows.luau](../authoring/textures/rows.luau) builds two different scanlines and copies the right one into each row. [tiles.luau](../authoring/textures/tiles.luau) uses a reusable [checker sampler](../authoring/textures/sample.luau) instead. Both write exactly the same bytes. [deck.luau](../authoring/textures/deck.luau) is an independent developer example. Change its stripe width or seed to change a scuffed metal floor. Use the helper only where it earns its cost.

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

**Checker settings.** `columns` and `rows` are integers from 1 through 256, both default 2. The optional sampler’s seamless mode requires even counts. `light` and `dark` are four encoded bytes each, defaulting to `[255, 0, 188, 0]` and `[10, 11, 128, 255]` here. Both implementations declare only `base` and no seed. Deck declares `base`, takes no settings and uses an explicit seed of 7 in the example. These are recipe choices. There is no global limit on the number of panels in a texture.

Texel centres are `((x + 0.5) / width, (y + 0.5) / height)`, from the upper left, right and down. Write RGBA8 at zero-based byte offset `4 * (y * width + x)`, no padding. The little-endian word in `buffer.writeu32` has red in its low byte. Preserve RGB at zero alpha. [solid.luau](../authoring/textures/solid.luau) samples straight **linear** channels. Pass four numbers by value so the color stays constant. `solid(1, 0, 0.5, 0)` corresponds to light above after sRGB encoding and nearest-byte rounding. Do not gamma-correct alpha.

Use the same [glTF material meanings and defaults](adr/0003-rendering-and-shader-contract.md) in both modes. Default base is white, roughness and metallic are 1. Emission and transmission default to zero. Omit unused slots. Base and emissive RGB are sRGB. Tangent normal XYZ, ORM (occlusion, roughness, metallic) and transmission R are linear data. Emissive color and strength are independent of paint. Specular color uses sRGB and strength uses linear alpha. Use ordinary material factors, sampler and placement transforms separately. A factor edit does not regenerate pixels unless it also changes an explicit recipe input.

Return **no values**. The host validates the entire declared set before publishing any immutable layer, then destroys the invocation. An omitted write keeps zero. An unknown slot, malformed input, write outside a buffer, extra return, error or exhausted budget discards the candidate. Report material, layer or parameter, module and line when known, and the failing phase. For a limit include contributor, used, request and available allowance. A fresh invocation starts clean.

## Authority and accounting

Use the same isolated AX Core call for explicit preview, headless generation, explicit bake and pre-Game load. Only the last runs automatically, once per distinct eligible job before **any** Game code. The game still has `init`, `update` and `draw`. No generation on first draw, resize or rollback. Opening, saving and exporting projects must not run their scripts.

The [linked inventory](luau-profiles.md) and [host access check](core-vm.md#check-installed-luau-access-340) distinguish native availability from guest grants. The linked build supplies floor, isfinite, sqrt, clamp, lerp, noise, bit32 and buffer operations. Game exposes the first four and checked bit operations. Neither Game nor the base Editor exposes buffers, lerp or noise. Base Editor has no math or bit32 table. The [development probe](../src/cartridge/export/textures.rs) selects only assert, error, select, native math.floor and math.isfinite, and buffer.create, writeu8, writeu32, fill and copy. These observations alone do not qualify production grants. No Game APIs or snapshots, input, gameplay RNG, mutable shared globals, time, files, network, project tools or dynamic code loading. A buffer containing source remains data.

Reserve validated output sizes first. Account for all records before deduplication. Share one cumulative generator allowance across the whole load, including linking, compilation, setup, interpreted work, native calls, staging and validation. Reserve scratch through cancellation and worker teardown, including overlap with any previous live result. Charge finished resources to normal asset and graphics pools. A native fill of a MiB took only three Luau interrupt units. Charge variable work before the native call and bound intervals between cancellation checks. Never depend on a timer for deterministic eligibility. A watchdog is a host failure. [#413](https://github.com/nethercore-systems/nethercore-ax/issues/413), [#432](https://github.com/nethercore-systems/nethercore-ax/issues/432) and [#400](https://github.com/nethercore-systems/nethercore-ax/issues/400) own enforcement and measurement before permanent limits.

## What a project saves

AX can save shared recipes in `ax.toml` and edit them through the existing [project grant](console.md). **Bound materials cannot yet ship.** Validation and export identify the placement, slot, material and mode instead of silently using the mesh's original paint. Unbound recipes have no effect on the ROM. Opening, editing and saving need no generator installation, preview or bake.

For the [Pickup scene](../examples/pickup/records.toml), add this declaration and recipe. On each of the existing `east` and `west` records add `materials = { 1 = "landing" }` next to `mesh = "pickup"`. Slots are one-based and may be sparse. Leave a slot out to keep its imported material.

```toml
[generators.tiles]
version = 1
dependencies = ["sample"]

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

The ID `tiles` names the root [tiles.luau](../authoring/textures/tiles.luau). The optional `dependencies` snapshot lists the other modules it imports, here [sample](../authoring/textures/sample.luau). The linker follows the actual imports. A difference means the snapshot is stale. Follow the `--@import` headers through each module and update the list in `ax.toml` or omit it. Neither step runs a script. Matching IDs alone cannot prove unchanged contents or qualify a build. Missing files leave the snapshot and mode intact. You can still edit defaults and overrides.

Use `boolean` for flags. A `number` or `integer` default sets the shape to a scalar or a vector of two through four finite components. Optional inclusive bounds apply to each component. Editing a default affects every recipe that omits that setting. Override only declared settings. When a generator declares `seeded = true`, supply an unsigned 32-bit `seed` on every material using it. Otherwise omit the seed. Declare positive integer width and height and at least one `rgba8` output from `base`, `orm`, `normal`, `emissive`, `specular` and `transmission`.

Both placements now use four columns. To make west unique, copy `landing` to `[materials.west-tile]` and change only west's slot to `"west-tile"` in the same edit. Set the copy's columns to 8. Undo twice to restore sharing. The [headless check](../tests/support/document.rs) exercises this through `project.edit`, save and reopen. Run `cargo test --locked --test console document::shared_material_document -- --exact`.

The default `mode = "load"` needs no pixels. Explicit `mode = "bake"` keeps the recipe too. An optional `last_bake = "landing-r3"` identifies the last complete revision independently of mode and subsequent edits. It confers no evidence of freshness. [Bake publication](https://github.com/nethercore-systems/nethercore-ax/issues/396) must stage a fresh revision, validate every layer and its [provenance](adr/0015-generated-assets.md), then publish by switching one reference with the mode. Cancellation, a stale edit or an error on layer two must leave the old revision intact for existing readers. A stale bake must refuse export. No PNG intermediate is required.

## Deciding what can ship

Use one rule for every author. Parse all fields strictly, reject duplicates and undeclared fields, expand versioned defaults, validate exact shapes, reject nonfinite numbers and out-of-range or fractional integers. Check dimensions and offsets with overflow detection. Use finite binary32 for ordinary material factors, normalize negative zero and apply the existing material ranges. Byte settings are integers 0–255.

For **load**, use this decision at export, without running code.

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

Windows x64 release probe, i9-12900K, 512×512 RGBA8, one warm-up and 11 fresh VMs per source. Times are local medians, including compilation and shutdown, excluding offline linking. Framed bytes use the AX section codec before material metadata. Full cartridge sizes also include code, references and metadata.

| Implementation | Luau units | Whole call | Copy out | First fitting tested VM heap | Framed source | Framed pixels |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Two scanlines | 11,779 | 1.41 ms | 0.24 ms | 1,536 KiB | 422 B | 885 B |
| Sampler | 2,097,684 | 94.91 ms | 0.35 ms | 1,600 KiB | 694 B | 885 B |
| Deck, seed 7 | 1,049,091 | 122.53 ms | 0.54 ms | 1,536 KiB | 726 B | 72,595 B |

The next lower heap tested (64 KiB less) failed each time. Each VM held a 1 MiB output, with one extra 1 MiB host copy before teardown. These bounds exclude compiler scratch and driver allocations. The 5 s watchdog, 8 MiB heap and work allowances in this probe are test inputs. The fast checker gains little ROM space. The floor gains much more but costs real loading time. Measure a complete room before setting limits.
