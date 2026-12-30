# Luau availability by profile

Generated from the [checked inventory](core-vm.md#check-installed-luau-access-340). See [Game source admission](luau-reference.md#game-source) and [AX APIs and fixtures](luau-reference.md). These are observations and scoped decisions, not compatibility promises.

- libm `0.2.16`
- luau0-src `0.24.1+luau748`
- mlua `0.12.3`
- mlua-sys `0.14.0`

Vector width 3, Game O0, Editor/document O1. [Package checksums and filters](luau-filter.json). The local inventory records target, flags and test configuration.

Editor columns: clock off, allowed but unrequested, requested and granted. A refused request stops startup. Document columns: Read, Edit, EditAndSave; dropping the lease revokes captured operations. System: bundled launcher; local selection requests are handler results, not globals. Texture runs once per recipe in AX Core. Player does not yet load recipes. Trusted duel helpers are not Game grants.

**Yes** = supported; **Mod** = modified; **No** = intentionally denied; **Bound** = callable but operation denied; **Pending** = unqualified and absent; **Observed** = present but unqualified; **Syntax** = reserved in Game. `$` is the environment, `@meta` a lookup route and `@runtime` an upstream example, not a guest name or syntax verdict. CLI/embedding rows are negative controls, not linked standard globals.

Use `allow[profile]` for exact qualified-name suggestions only, not authorization. Check each member separately. For AX signatures in Game, use the [editor definitions](ax-game.d.luau) and [setup](luau-reference.md#game-editor-setup). Tools may still show builtins such as `print` and `math`.

Numbers refer to the [decision notes](#decision-notes). Game reserves `class` even when the runtime feature is off.

Path | Origin | Game | Editor.off | Editor.unrequested | Editor.on | Document.read | Document.edit | Document.save | System | Texture
---|---|---|---|---|---|---|---|---|---|---
`$` | upstream | Mod 1 | Mod 1 | Mod 1 | Mod 1 | Mod 2 | Mod 2 | Mod 2 | Mod 1 | Mod 1
`@meta.string` | upstream | Mod 3 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`@meta.string.__index` | upstream | Mod 3 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`@meta.string.__index.byte` | upstream | Mod 6 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`@meta.string.__index.char` | upstream | Mod 7 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`@meta.string.__index.find` | upstream | Mod 8 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`@meta.string.__index.format` | upstream | Mod 9 | Pending 10 | Pending 10 | Pending 10 | Observed 11 | Observed 11 | Observed 11 | Pending 10 | Pending 10
`@meta.string.__index.gmatch` | upstream | Mod 8 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`@meta.string.__index.gsub` | upstream | Mod 8 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`@meta.string.__index.len` | upstream | Yes 12 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`@meta.string.__index.lower` | upstream | Mod 13 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`@meta.string.__index.match` | upstream | Mod 8 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`@meta.string.__index.pack` | upstream | Mod 14 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`@meta.string.__index.packsize` | upstream | Mod 14 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`@meta.string.__index.rep` | upstream | Mod 15 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`@meta.string.__index.reverse` | upstream | Mod 13 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`@meta.string.__index.split` | upstream | Mod 16 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`@meta.string.__index.sub` | upstream | Mod 6 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`@meta.string.__index.unpack` | upstream | Mod 14 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`@meta.string.__index.upper` | upstream | Mod 13 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`@meta.vector` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@meta.vector.__index` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@runtime` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@runtime.comparison` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@runtime.component` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@runtime.concat` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@runtime.floor` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@runtime.length` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@runtime.method` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@runtime.modulo` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@runtime.negation` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@runtime.power` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@runtime.product` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@runtime.sum` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@runtime.types` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@runtime.types.boolean` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@runtime.types.buffer` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@runtime.types.callable` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@runtime.types.nothing` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@runtime.types.number` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@runtime.types.object` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@runtime.types.text` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@runtime.types.thread` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@runtime.types.userdata` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@runtime.types.vector` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`_G` | upstream | No 17 | No 17 | No 17 | No 17 | No 17 | No 17 | No 17 | No 17 | No 17
`_VERSION` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`assert` | upstream | Yes 18 | Yes 18 | Yes 18 | Yes 18 | Yes 18 | Yes 18 | Yes 18 | Yes 18 | Yes 18
`ax` | AX | Yes 19 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20
`ax.binding` | AX | Yes 21 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20
`ax.camera` | AX | Yes 21 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20
`ax.canvas` | AX | Yes 21 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20
`ax.clear_save` | AX | Yes 22 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20
`ax.finish_match` | AX | Yes 22 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20
`ax.held` | AX | Yes 22 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20
`ax.input` | AX | Yes 22 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20
`ax.is_local` | AX | Yes 21 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20
`ax.light` | AX | Yes 21 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20
`ax.listener` | AX | Yes 22 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20
`ax.loop` | AX | Yes 22 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20
`ax.mesh` | AX | Yes 21 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20
`ax.model` | AX | Yes 21 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20
`ax.mouse_mode` | AX | Yes 21 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20
`ax.music` | AX | Yes 22 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20
`ax.nodes` | AX | Yes 19 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20
`ax.pressed` | AX | Yes 22 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20
`ax.project` | AX | Yes 21 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20
`ax.query` | AX | Yes 22 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20
`ax.query_group` | AX | Yes 22 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20
`ax.random_u16` | AX | Mod 23 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20
`ax.record` | AX | Yes 19 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20
`ax.rect` | AX | Yes 21 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20
`ax.released` | AX | Yes 22 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20
`ax.sample_pose` | AX | Yes 21 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20
`ax.save` | AX | Yes 22 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20
`ax.session` | AX | Yes 19 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20
`ax.shader` | AX | Yes 21 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20
`ax.sound` | AX | Yes 22 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20
`ax.sprite` | AX | Yes 21 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20
`ax.stop_music` | AX | Yes 22 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20
`ax.text` | AX | Yes 21 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20
`ax.text_size` | AX | Yes 21 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20
`ax.view` | AX | Yes 24 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20
`bit32` | upstream | Mod 25 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.arshift` | upstream | Mod 25 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.band` | upstream | Mod 25 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.bnot` | upstream | Mod 25 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.bor` | upstream | Mod 25 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.btest` | upstream | Mod 25 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.bxor` | upstream | Mod 25 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.byteswap` | upstream | Mod 25 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.countlz` | upstream | Mod 25 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.countrz` | upstream | Mod 25 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.extract` | upstream | Mod 25 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.lrotate` | upstream | Mod 25 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.lshift` | upstream | Mod 25 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.replace` | upstream | Mod 25 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.rrotate` | upstream | Mod 25 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.rshift` | upstream | Mod 25 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer` | upstream | Mod 26 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Yes 27
`buffer.copy` | upstream | Mod 28 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Mod 29
`buffer.create` | upstream | Mod 28 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Mod 29
`buffer.fill` | upstream | Mod 28 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Mod 29
`buffer.fromstring` | upstream | Mod 28 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.len` | upstream | Yes 30 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.readbits` | upstream | Mod 31 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.readf32` | upstream | Mod 31 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.readf64` | upstream | Mod 31 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.readi16` | upstream | Mod 31 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.readi32` | upstream | Mod 31 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.readi8` | upstream | Mod 31 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.readstring` | upstream | Mod 28 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.readu16` | upstream | Mod 31 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.readu32` | upstream | Mod 31 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.readu8` | upstream | Mod 31 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.tostring` | upstream | Mod 28 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.writebits` | upstream | Mod 31 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.writef32` | upstream | Mod 31 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.writef64` | upstream | Mod 31 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.writei16` | upstream | Mod 31 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.writei32` | upstream | Mod 31 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.writei8` | upstream | Mod 31 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.writestring` | upstream | Mod 28 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.writeu16` | upstream | Mod 31 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.writeu32` | upstream | Mod 31 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Mod 32
`buffer.writeu8` | upstream | Mod 31 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Mod 32
`collectgarbage` | CLI/embedding only | No 33 | No 33 | No 33 | No 33 | No 33 | No 33 | No 33 | No 33 | No 33
`coroutine` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`coroutine.close` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`coroutine.create` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`coroutine.isyieldable` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`coroutine.resume` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`coroutine.running` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`coroutine.status` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`coroutine.wrap` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`coroutine.yield` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`debug` | upstream | No 34 | No 34 | No 34 | No 34 | No 34 | No 34 | No 34 | No 34 | No 34
`debug.info` | upstream | No 34 | No 34 | No 34 | No 34 | No 34 | No 34 | No 34 | No 34 | No 34
`debug.traceback` | upstream | No 34 | No 34 | No 34 | No 34 | No 34 | No 34 | No 34 | No 34 | No 34
`dofile` | CLI/embedding only | Syntax 35 | No 36 | No 36 | No 36 | No 36 | No 36 | No 36 | No 36 | No 36
`editor_clock` | AX | No 37 | No 37 | No 37 | Yes 38 | No 37 | No 37 | No 37 | No 37 | No 37
`error` | upstream | Yes 18 | Yes 18 | Yes 18 | Yes 18 | Yes 18 | Yes 18 | Yes 18 | Yes 18 | Yes 18
`gcinfo` | upstream | No 39 | No 39 | No 39 | No 39 | No 39 | No 39 | No 39 | No 39 | No 39
`getfenv` | upstream | No 17 | No 17 | No 17 | No 17 | No 17 | No 17 | No 17 | No 17 | No 17
`getmetatable` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`io` | CLI/embedding only | No 36 | No 36 | No 36 | No 36 | No 36 | No 36 | No 36 | No 36 | No 36
`ipairs` | upstream | Mod 40 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`load` | CLI/embedding only | No 41 | No 41 | No 41 | No 41 | No 41 | No 41 | No 41 | No 41 | No 41
`loadfile` | CLI/embedding only | Syntax 35 | No 36 | No 36 | No 36 | No 36 | No 36 | No 36 | No 36 | No 36
`loadstring` | CLI/embedding only | Syntax 42 | No 41 | No 41 | No 41 | No 41 | No 41 | No 41 | No 41 | No 41
`math` | upstream | Mod 43 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Yes 27
`math.abs` | upstream | Yes 44 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.acos` | upstream | Mod 45 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.asin` | upstream | Mod 45 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.atan` | upstream | Mod 45 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.atan2` | upstream | Mod 45 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.ceil` | upstream | Yes 44 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.clamp` | upstream | Yes 44 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.cos` | upstream | Mod 45 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.cosh` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.deg` | upstream | Yes 44 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.e` | upstream | Yes 44 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.exp` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.floor` | upstream | Yes 44 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Yes 27
`math.fmod` | upstream | Yes 44 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.frexp` | upstream | Mod 46 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.huge` | upstream | Yes 44 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.isfinite` | upstream | Yes 44 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Yes 27
`math.isinf` | upstream | Yes 44 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.isnan` | upstream | Yes 44 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.ldexp` | upstream | Mod 47 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.lerp` | upstream | Yes 44 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Yes 27
`math.log` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.log10` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.map` | upstream | Yes 44 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.max` | upstream | Yes 44 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.min` | upstream | Yes 44 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.modf` | upstream | Yes 44 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.nan` | upstream | Yes 44 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.noise` | upstream | Mod 48 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.phi` | upstream | Yes 44 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.pi` | upstream | Yes 44 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.pow` | upstream | Mod 45 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Mod 49
`math.rad` | upstream | Yes 44 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.random` | upstream | Mod 50 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.randomseed` | upstream | No 51 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.round` | upstream | Yes 44 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.sign` | upstream | Yes 44 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.sin` | upstream | Mod 45 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.sinh` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.sqrt` | upstream | Yes 44 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Yes 27
`math.sqrt2` | upstream | Yes 44 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.tan` | upstream | Mod 45 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.tanh` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.tau` | upstream | Yes 44 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`newproxy` | upstream | Pending 52 | Pending 52 | Pending 52 | Pending 52 | Pending 52 | Pending 52 | Pending 52 | Pending 52 | Pending 52
`next` | upstream | Pending 53 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`os` | upstream | No 54 | No 54 | No 54 | No 54 | No 54 | No 54 | No 54 | No 54 | No 54
`os.clock` | upstream | No 54 | No 54 | No 54 | No 54 | No 54 | No 54 | No 54 | No 54 | No 54
`os.date` | upstream | No 54 | No 54 | No 54 | No 54 | No 54 | No 54 | No 54 | No 54 | No 54
`os.difftime` | upstream | Pending 55 | Pending 55 | Pending 55 | Pending 55 | Pending 55 | Pending 55 | Pending 55 | Pending 55 | Pending 55
`os.time` | upstream | No 54 | No 54 | No 54 | No 54 | No 54 | No 54 | No 54 | No 54 | No 54
`package` | CLI/embedding only | No 36 | No 36 | No 36 | No 36 | No 36 | No 36 | No 36 | No 36 | No 36
`pairs` | upstream | Pending 53 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`pcall` | upstream | Yes 56 | Pending 57 | Pending 57 | Pending 57 | Pending 57 | Pending 57 | Pending 57 | Pending 57 | Pending 57
`print` | upstream | No 58 | No 58 | No 58 | No 58 | No 58 | No 58 | No 58 | No 58 | No 58
`project` | AX | No 20 | No 20 | No 20 | No 20 | Yes 59 | Yes 59 | Yes 59 | No 20 | No 20
`project.edit` | AX | No 20 | No 20 | No 20 | No 20 | Bound 60 | Yes 59 | Yes 59 | No 20 | No 20
`project.list` | AX | No 20 | No 20 | No 20 | No 20 | Yes 59 | Yes 59 | Yes 59 | No 20 | No 20
`project.read` | AX | No 20 | No 20 | No 20 | No 20 | Yes 59 | Yes 59 | Yes 59 | No 20 | No 20
`project.redo` | AX | No 20 | No 20 | No 20 | No 20 | Bound 60 | Yes 59 | Yes 59 | No 20 | No 20
`project.save` | AX | No 20 | No 20 | No 20 | No 20 | Bound 61 | Bound 61 | Yes 59 | No 20 | No 20
`project.undo` | AX | No 20 | No 20 | No 20 | No 20 | Bound 60 | Yes 59 | Yes 59 | No 20 | No 20
`random_u16` | AX | Mod 23 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20
`rawequal` | upstream | Yes 62 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`rawget` | upstream | Yes 62 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`rawlen` | upstream | Pending 63 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`rawset` | upstream | Yes 62 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`require` | CLI/embedding only | Syntax 35 | No 36 | No 36 | No 36 | No 36 | No 36 | No 36 | No 36 | No 36
`select` | upstream | Yes 64 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Yes 27
`setfenv` | upstream | No 17 | No 17 | No 17 | No 17 | No 17 | No 17 | No 17 | No 17 | No 17
`setmetatable` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`string` | upstream | Mod 3 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`string.byte` | upstream | Mod 6 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`string.char` | upstream | Mod 7 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`string.find` | upstream | Mod 8 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`string.format` | upstream | Mod 9 | Pending 10 | Pending 10 | Pending 10 | Observed 11 | Observed 11 | Observed 11 | Pending 10 | Pending 10
`string.gmatch` | upstream | Mod 8 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`string.gsub` | upstream | Mod 8 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`string.len` | upstream | Yes 12 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`string.lower` | upstream | Mod 13 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`string.match` | upstream | Mod 8 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`string.pack` | upstream | Mod 14 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`string.packsize` | upstream | Mod 14 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`string.rep` | upstream | Mod 15 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`string.reverse` | upstream | Mod 13 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`string.split` | upstream | Mod 16 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`string.sub` | upstream | Mod 6 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`string.unpack` | upstream | Mod 14 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`string.upper` | upstream | Mod 13 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`table` | upstream | Mod 65 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.clear` | upstream | Pending 66 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.clone` | upstream | Yes 67 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.concat` | upstream | Mod 68 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.create` | upstream | Mod 69 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.find` | upstream | Mod 69 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.foreach` | upstream | Pending 53 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.foreachi` | upstream | Pending 70 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.freeze` | upstream | Yes 71 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.getn` | upstream | Mod 72 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.insert` | upstream | Mod 72 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.isfrozen` | upstream | Yes 71 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.maxn` | upstream | Pending 66 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.move` | upstream | Mod 69 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.pack` | upstream | Yes 67 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.remove` | upstream | Mod 72 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.sort` | upstream | Mod 73 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.unpack` | upstream | Mod 68 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`tonumber` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`tostring` | upstream | Mod 74 | Pending 10 | Pending 10 | Pending 10 | Pending 10 | Pending 10 | Pending 10 | Pending 10 | Pending 10
`type` | upstream | Yes 62 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Yes 27
`typeof` | upstream | Yes 62 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`unpack` | upstream | Mod 68 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`utf8` | upstream | Mod 75 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`utf8.char` | upstream | Mod 7 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`utf8.charpattern` | upstream | Yes 76 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`utf8.codepoint` | upstream | Mod 77 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`utf8.codes` | upstream | Mod 78 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`utf8.len` | upstream | Mod 77 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`utf8.offset` | upstream | Mod 77 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`vector` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`vector.abs` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`vector.angle` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`vector.ceil` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`vector.clamp` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`vector.create` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`vector.cross` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`vector.dot` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`vector.floor` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`vector.lerp` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`vector.magnitude` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`vector.max` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`vector.min` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`vector.normalize` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`vector.one` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`vector.sign` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`vector.zero` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`xpcall` | upstream | Yes 56 | Pending 57 | Pending 57 | Pending 57 | Pending 57 | Pending 57 | Pending 57 | Pending 57 | Pending 57

## Decision notes

1. Mod: host-selected frozen environment (ADR 0010)
2. Mod: writable document globals (tests/support/document.rs)
3. Mod: global and method lookup share one read-only string library (docs/core-vm.md #344)
4. Pending: no family-wide qualification inferred from registration (#333; docs/machine.md: Questions to settle with evidence)
5. Observed: no family-wide qualification inferred from registration (#333; docs/machine.md: Questions to settle with evidence)
6. Mod: native byte ranges with checked signed index conversion (docs/core-vm.md #344)
7. Mod: native constructors with checked numeric conversions (docs/core-vm.md #344)
8. Mod: native search, captures and substitutions with metered attempts and output (docs/core-vm.md #344)
9. Mod: checked integer, text and scalar formats (docs/core-vm.md #344)
10. Pending: object identity text is not a stable representation (#350)
11. Observed: object identity text is not a stable representation (#350)
12. Yes: native byte length (docs/core-vm.md #344)
13. Mod: native byte transforms with prepaid scans and C locale case rules (docs/core-vm.md #344)
14. Mod: native binary layouts with checked conversions and prepaid work (docs/core-vm.md #344)
15. Mod: checked count and prepaid output before native repetition (docs/core-vm.md #344)
16. Mod: native delimiter split with prepaid scan and field storage (docs/core-vm.md #344)
17. No: host selects the guest environment (ADR 0008)
18. Yes: protected call diagnostics (src/host.rs; src/game/authority.luau; document.rs)
19. Yes: read-only Game API and context (src/game/authority.luau)
20. No: other role's service (ADR 0008)
21. Yes: draw only (src/game/authority.luau)
22. Yes: update only (src/game/authority.luau)
23. Mod: host-seeded integer RNG in any Game phase. Advances during draw are discarded (src/game/authority.luau)
24. Yes: nil outside draw (src/game/authority.luau)
25. Mod: checked numeric operands before native integer conversion (docs/core-vm.md #345)
26. Mod: read-only library for mutable bytes in the Game arena (docs/core-vm.md #346)
27. Yes: fixed work in a disposable texture invocation (src/cartridge/generation/guest.rs)
28. Mod: check lengths and prepay native zeroing and transfers (docs/core-vm.md #346)
29. Mod: charge the entire byte range before the upstream operation (src/cartridge/generation/guest.rs)
30. Yes: native stored byte length (docs/core-vm.md #346)
31. Mod: native fields with checked indices, integer casts and finite float writes (docs/core-vm.md #346)
32. Mod: guard the native cast before the upstream write (src/cartridge/generation/call.luau)
33. No: collection belongs to the host (#350)
34. No: no guest stack inspection (#350)
35. Syntax: no filesystem loader; #217 fixed imports link offline (ADR 0014)
36. No: no filesystem loader; #217 fixed imports link offline (ADR 0014)
37. No: no requested and authorized clock (ADR 0010)
38. Yes: requested elapsed-time grant (src/host.rs)
39. No: host heap usage is not guest input (#350)
40. Mod: native ordered prefix in direct for loops only (docs/core-vm.md #343)
41. No: no guest compiler grant (docs/machine.md)
42. Syntax: no guest compiler grant (docs/machine.md)
43. Mod: read-only subset of the pinned library (docs/core-vm.md #342)
44. Yes: native scalar operations and constants (docs/core-vm.md #342)
45. Mod: Luau arguments with a shared scalar libm for angles and powers (docs/core-vm.md #342)
46. Mod: native binary decomposition of finite numbers (docs/core-vm.md #342)
47. Mod: native binary scaling with a checked signed exponent (docs/core-vm.md #342)
48. Mod: native noise with numeric coordinates checked before rounding to signed cells (docs/core-vm.md #342)
49. Mod: use the same deterministic scalar power as Game (src/host/scalar.rs)
50. Mod: checked numeric bounds on the session stream (docs/core-vm.md #342)
51. No: only the host seeds Game (src/game/authority.luau)
52. Pending: userdata identity and lifetime unqualified (#350)
53. Pending: object-key traversal exposes allocation order (docs/core-vm.md #343)
54. No: no ambient time or calendar; Editor clock is a separate grant (ADR 0008; src/host.rs)
55. Pending: pure difference; no clock read, not yet qualified (#350)
56. Yes: Luau catches guest errors while Game retains host stops (#348; docs/core-vm.md)
57. Pending: HostVm can lose an allocator refusal caught inside Luau (#348; src/host.rs)
58. No: no host log grant (#350)
59. Yes: scoped document lease (ADR 0011; document.rs: Project::grant)
60. Bound: read-only lease (document.rs: Project::grant)
61. Bound: save not granted (document.rs: Project::grant)
62. Yes: value inspection and raw access preserve read-only tables (docs/core-vm.md #341)
63. Pending: identical writes can give different native sparse borders on independent heaps (docs/core-vm.md #343)
64. Yes: Game argument selection (src/host.rs)
65. Mod: read-only subset of the pinned library (docs/core-vm.md #343)
66. Pending: unpolled scans include empty allocated slots (docs/core-vm.md #343)
67. Yes: shallow copies and counted lists within the Game heap (docs/core-vm.md #343)
68. Mod: use the Game list boundary for an omitted end and charge bytes or entries (docs/core-vm.md #343)
69. Mod: check integer conversion and prepay the native range or search bound (docs/core-vm.md #343)
70. Pending: callbacks observe the native sparse border fixed at entry (docs/core-vm.md #343)
71. Yes: native shallow protection, with a separate visited set for draw views (docs/core-vm.md #343)
72. Mod: fixed integer probes for sparse borders and metered native shifts (docs/core-vm.md #343)
73. Mod: native sort on a dense snapshot with metered comparisons and checked writeback (docs/core-vm.md #343)
74. Mod: native scalar text without object identity (docs/core-vm.md #344)
75. Mod: read-only text library with guarded byte positions (docs/core-vm.md #344)
76. Yes: native byte pattern for iterating valid text (docs/core-vm.md #344)
77. Mod: native scans with checked signed indices and prepaid work (docs/core-vm.md #344)
78. Mod: native iterator with checked cursor and prepaid text scan (docs/core-vm.md #344)

## Disabled in this build

- `buffer.readvectorf32x2`: `DebugLuauBufferVectorLibrary`
- `buffer.readvectorf32x3`: `DebugLuauBufferVectorLibrary`
- `buffer.readvectorf32x4`: `DebugLuauBufferVectorLibrary && width=4`
- `buffer.writevectorf32x2`: `DebugLuauBufferVectorLibrary`
- `buffer.writevectorf32x3`: `DebugLuauBufferVectorLibrary`
- `buffer.writevectorf32x4`: `DebugLuauBufferVectorLibrary && width=4`
- `class`: `DebugLuauUserDefinedClassesRuntime`
- `class.classof`: `DebugLuauUserDefinedClassesRuntime`
- `class.isinstance`: `DebugLuauUserDefinedClassesRuntime`
- `coroutine.finally`: `LuauCoroutineFinally`
