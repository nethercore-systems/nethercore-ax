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
`@meta.string.__index.char` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`@meta.string.__index.find` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`@meta.string.__index.format` | upstream | Mod 7 | Pending 8 | Pending 8 | Pending 8 | Observed 9 | Observed 9 | Observed 9 | Pending 8 | Pending 8
`@meta.string.__index.gmatch` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`@meta.string.__index.gsub` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`@meta.string.__index.len` | upstream | Yes 10 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`@meta.string.__index.lower` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`@meta.string.__index.match` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`@meta.string.__index.pack` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`@meta.string.__index.packsize` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`@meta.string.__index.rep` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`@meta.string.__index.reverse` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`@meta.string.__index.split` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`@meta.string.__index.sub` | upstream | Mod 6 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`@meta.string.__index.unpack` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`@meta.string.__index.upper` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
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
`_G` | upstream | No 11 | No 11 | No 11 | No 11 | No 11 | No 11 | No 11 | No 11 | No 11
`_VERSION` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`assert` | upstream | Yes 12 | Yes 12 | Yes 12 | Yes 12 | Yes 12 | Yes 12 | Yes 12 | Yes 12 | Yes 12
`ax` | AX | Yes 13 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14
`ax.binding` | AX | Yes 15 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14
`ax.camera` | AX | Yes 15 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14
`ax.canvas` | AX | Yes 15 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14
`ax.clear_save` | AX | Yes 16 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14
`ax.finish_match` | AX | Yes 16 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14
`ax.held` | AX | Yes 16 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14
`ax.input` | AX | Yes 16 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14
`ax.is_local` | AX | Yes 15 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14
`ax.light` | AX | Yes 15 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14
`ax.listener` | AX | Yes 16 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14
`ax.loop` | AX | Yes 16 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14
`ax.mesh` | AX | Yes 15 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14
`ax.model` | AX | Yes 15 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14
`ax.mouse_mode` | AX | Yes 15 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14
`ax.music` | AX | Yes 16 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14
`ax.nodes` | AX | Yes 13 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14
`ax.pressed` | AX | Yes 16 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14
`ax.project` | AX | Yes 15 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14
`ax.query` | AX | Yes 16 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14
`ax.query_group` | AX | Yes 16 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14
`ax.random_u16` | AX | Mod 17 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14
`ax.record` | AX | Yes 13 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14
`ax.rect` | AX | Yes 15 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14
`ax.released` | AX | Yes 16 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14
`ax.sample_pose` | AX | Yes 15 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14
`ax.save` | AX | Yes 16 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14
`ax.session` | AX | Yes 13 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14
`ax.shader` | AX | Yes 15 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14
`ax.sound` | AX | Yes 16 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14
`ax.sprite` | AX | Yes 15 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14
`ax.stop_music` | AX | Yes 16 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14
`ax.text` | AX | Yes 15 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14
`ax.text_size` | AX | Yes 15 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14
`ax.view` | AX | Yes 18 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14
`bit32` | upstream | Mod 19 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.arshift` | upstream | Mod 19 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.band` | upstream | Mod 19 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.bnot` | upstream | Mod 19 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.bor` | upstream | Mod 19 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.btest` | upstream | Mod 19 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.bxor` | upstream | Mod 19 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.byteswap` | upstream | Mod 19 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.countlz` | upstream | Mod 19 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.countrz` | upstream | Mod 19 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.extract` | upstream | Mod 19 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.lrotate` | upstream | Mod 19 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.lshift` | upstream | Mod 19 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.replace` | upstream | Mod 19 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.rrotate` | upstream | Mod 19 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.rshift` | upstream | Mod 19 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Yes 20
`buffer.copy` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Mod 21
`buffer.create` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Mod 21
`buffer.fill` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Mod 21
`buffer.fromstring` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.len` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.readbits` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.readf32` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.readf64` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.readi16` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.readi32` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.readi8` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.readstring` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.readu16` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.readu32` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.readu8` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.tostring` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.writebits` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.writef32` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.writef64` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.writei16` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.writei32` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.writei8` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.writestring` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.writeu16` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.writeu32` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Mod 22
`buffer.writeu8` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Mod 22
`collectgarbage` | CLI/embedding only | No 23 | No 23 | No 23 | No 23 | No 23 | No 23 | No 23 | No 23 | No 23
`coroutine` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`coroutine.close` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`coroutine.create` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`coroutine.isyieldable` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`coroutine.resume` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`coroutine.running` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`coroutine.status` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`coroutine.wrap` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`coroutine.yield` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`debug` | upstream | No 24 | No 24 | No 24 | No 24 | No 24 | No 24 | No 24 | No 24 | No 24
`debug.info` | upstream | No 24 | No 24 | No 24 | No 24 | No 24 | No 24 | No 24 | No 24 | No 24
`debug.traceback` | upstream | No 24 | No 24 | No 24 | No 24 | No 24 | No 24 | No 24 | No 24 | No 24
`dofile` | CLI/embedding only | Syntax 25 | No 26 | No 26 | No 26 | No 26 | No 26 | No 26 | No 26 | No 26
`editor_clock` | AX | No 27 | No 27 | No 27 | Yes 28 | No 27 | No 27 | No 27 | No 27 | No 27
`error` | upstream | Yes 12 | Yes 12 | Yes 12 | Yes 12 | Yes 12 | Yes 12 | Yes 12 | Yes 12 | Yes 12
`gcinfo` | upstream | No 29 | No 29 | No 29 | No 29 | No 29 | No 29 | No 29 | No 29 | No 29
`getfenv` | upstream | No 11 | No 11 | No 11 | No 11 | No 11 | No 11 | No 11 | No 11 | No 11
`getmetatable` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`io` | CLI/embedding only | No 26 | No 26 | No 26 | No 26 | No 26 | No 26 | No 26 | No 26 | No 26
`ipairs` | upstream | Mod 30 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`load` | CLI/embedding only | No 31 | No 31 | No 31 | No 31 | No 31 | No 31 | No 31 | No 31 | No 31
`loadfile` | CLI/embedding only | Syntax 25 | No 26 | No 26 | No 26 | No 26 | No 26 | No 26 | No 26 | No 26
`loadstring` | CLI/embedding only | Syntax 32 | No 31 | No 31 | No 31 | No 31 | No 31 | No 31 | No 31 | No 31
`math` | upstream | Mod 33 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Yes 20
`math.abs` | upstream | Yes 34 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.acos` | upstream | Mod 35 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.asin` | upstream | Mod 35 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.atan` | upstream | Mod 35 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.atan2` | upstream | Mod 35 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.ceil` | upstream | Yes 34 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.clamp` | upstream | Yes 34 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.cos` | upstream | Mod 35 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.cosh` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.deg` | upstream | Yes 34 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.e` | upstream | Yes 34 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.exp` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.floor` | upstream | Yes 34 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Yes 20
`math.fmod` | upstream | Yes 34 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.frexp` | upstream | Mod 36 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.huge` | upstream | Yes 34 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.isfinite` | upstream | Yes 34 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Yes 20
`math.isinf` | upstream | Yes 34 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.isnan` | upstream | Yes 34 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.ldexp` | upstream | Mod 37 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.lerp` | upstream | Yes 34 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Yes 20
`math.log` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.log10` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.map` | upstream | Yes 34 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.max` | upstream | Yes 34 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.min` | upstream | Yes 34 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.modf` | upstream | Yes 34 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.nan` | upstream | Yes 34 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.noise` | upstream | Mod 38 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.phi` | upstream | Yes 34 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.pi` | upstream | Yes 34 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.pow` | upstream | Mod 35 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Mod 39
`math.rad` | upstream | Yes 34 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.random` | upstream | Mod 40 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.randomseed` | upstream | No 41 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.round` | upstream | Yes 34 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.sign` | upstream | Yes 34 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.sin` | upstream | Mod 35 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.sinh` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.sqrt` | upstream | Yes 34 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Yes 20
`math.sqrt2` | upstream | Yes 34 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.tan` | upstream | Mod 35 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.tanh` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.tau` | upstream | Yes 34 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`newproxy` | upstream | Pending 42 | Pending 42 | Pending 42 | Pending 42 | Pending 42 | Pending 42 | Pending 42 | Pending 42 | Pending 42
`next` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`os` | upstream | No 43 | No 43 | No 43 | No 43 | No 43 | No 43 | No 43 | No 43 | No 43
`os.clock` | upstream | No 43 | No 43 | No 43 | No 43 | No 43 | No 43 | No 43 | No 43 | No 43
`os.date` | upstream | No 43 | No 43 | No 43 | No 43 | No 43 | No 43 | No 43 | No 43 | No 43
`os.difftime` | upstream | Pending 44 | Pending 44 | Pending 44 | Pending 44 | Pending 44 | Pending 44 | Pending 44 | Pending 44 | Pending 44
`os.time` | upstream | No 43 | No 43 | No 43 | No 43 | No 43 | No 43 | No 43 | No 43 | No 43
`package` | CLI/embedding only | No 26 | No 26 | No 26 | No 26 | No 26 | No 26 | No 26 | No 26 | No 26
`pairs` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`pcall` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`print` | upstream | No 45 | No 45 | No 45 | No 45 | No 45 | No 45 | No 45 | No 45 | No 45
`project` | AX | No 14 | No 14 | No 14 | No 14 | Yes 46 | Yes 46 | Yes 46 | No 14 | No 14
`project.edit` | AX | No 14 | No 14 | No 14 | No 14 | Bound 47 | Yes 46 | Yes 46 | No 14 | No 14
`project.list` | AX | No 14 | No 14 | No 14 | No 14 | Yes 46 | Yes 46 | Yes 46 | No 14 | No 14
`project.read` | AX | No 14 | No 14 | No 14 | No 14 | Yes 46 | Yes 46 | Yes 46 | No 14 | No 14
`project.redo` | AX | No 14 | No 14 | No 14 | No 14 | Bound 47 | Yes 46 | Yes 46 | No 14 | No 14
`project.save` | AX | No 14 | No 14 | No 14 | No 14 | Bound 48 | Bound 48 | Yes 46 | No 14 | No 14
`project.undo` | AX | No 14 | No 14 | No 14 | No 14 | Bound 47 | Yes 46 | Yes 46 | No 14 | No 14
`random_u16` | AX | Mod 17 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14 | No 14
`rawequal` | upstream | Yes 49 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`rawget` | upstream | Yes 49 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`rawlen` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`rawset` | upstream | Yes 49 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`require` | CLI/embedding only | Syntax 25 | No 26 | No 26 | No 26 | No 26 | No 26 | No 26 | No 26 | No 26
`select` | upstream | Yes 50 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Yes 20
`setfenv` | upstream | No 11 | No 11 | No 11 | No 11 | No 11 | No 11 | No 11 | No 11 | No 11
`setmetatable` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`string` | upstream | Mod 3 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`string.byte` | upstream | Mod 6 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`string.char` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`string.find` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`string.format` | upstream | Mod 7 | Pending 8 | Pending 8 | Pending 8 | Observed 9 | Observed 9 | Observed 9 | Pending 8 | Pending 8
`string.gmatch` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`string.gsub` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`string.len` | upstream | Yes 10 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`string.lower` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`string.match` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`string.pack` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`string.packsize` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`string.rep` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`string.reverse` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`string.split` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`string.sub` | upstream | Mod 6 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`string.unpack` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`string.upper` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4 | Pending 4
`table` | upstream | Mod 51 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.clear` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.clone` | upstream | Yes 52 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.concat` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.create` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.find` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.foreach` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.foreachi` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.freeze` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.getn` | upstream | Mod 53 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.insert` | upstream | Mod 53 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.isfrozen` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.maxn` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.move` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.pack` | upstream | Yes 52 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.remove` | upstream | Mod 53 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.sort` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.unpack` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`tonumber` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`tostring` | upstream | Mod 54 | Pending 8 | Pending 8 | Pending 8 | Pending 8 | Pending 8 | Pending 8 | Pending 8 | Pending 8
`type` | upstream | Yes 49 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Yes 20
`typeof` | upstream | Yes 49 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`unpack` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`utf8` | upstream | Mod 55 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`utf8.char` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`utf8.charpattern` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`utf8.codepoint` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`utf8.codes` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`utf8.len` | upstream | Mod 56 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`utf8.offset` | upstream | Mod 56 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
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
`xpcall` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4

## Decision notes

1. Mod: host-selected frozen environment (ADR 0010)
2. Mod: writable document globals (tests/support/document.rs)
3. Mod: global and method lookup share one read-only subset (docs/core-vm.md #344)
4. Pending: no family-wide qualification inferred from registration (#333; docs/machine.md: Questions to settle with evidence)
5. Observed: no family-wide qualification inferred from registration (#333; docs/machine.md: Questions to settle with evidence)
6. Mod: native byte ranges with checked signed index conversion (docs/core-vm.md #344)
7. Mod: checked integer, text and scalar formats (docs/core-vm.md #344)
8. Pending: object identity text is not a stable representation (#350)
9. Observed: object identity text is not a stable representation (#350)
10. Yes: native byte length (docs/core-vm.md #344)
11. No: host selects the guest environment (ADR 0008)
12. Yes: protected call diagnostics (src/host.rs; src/game/authority.luau; document.rs)
13. Yes: read-only Game API and context (src/game/authority.luau)
14. No: other role's service (ADR 0008)
15. Yes: draw only (src/game/authority.luau)
16. Yes: update only (src/game/authority.luau)
17. Mod: host-seeded integer RNG in any Game phase. Advances during draw are discarded (src/game/authority.luau)
18. Yes: nil outside draw (src/game/authority.luau)
19. Mod: checked numeric operands before native integer conversion (docs/core-vm.md #345)
20. Yes: fixed work in a disposable texture invocation (src/cartridge/generation/guest.rs)
21. Mod: charge the entire byte range before the upstream operation (src/cartridge/generation/guest.rs)
22. Mod: guard the native cast before the upstream write (src/cartridge/generation/call.luau)
23. No: collection belongs to the host (#350)
24. No: no guest stack inspection (#350)
25. Syntax: no filesystem loader; #217 fixed imports link offline (ADR 0014)
26. No: no filesystem loader; #217 fixed imports link offline (ADR 0014)
27. No: no requested and authorized clock (ADR 0010)
28. Yes: requested elapsed-time grant (src/host.rs)
29. No: host heap usage is not guest input (#350)
30. Mod: native ordered prefix in direct for loops only (docs/core-vm.md #343)
31. No: no guest compiler grant (docs/machine.md)
32. Syntax: no guest compiler grant (docs/machine.md)
33. Mod: read-only subset of the pinned library (docs/core-vm.md #342)
34. Yes: native scalar operations and constants (docs/core-vm.md #342)
35. Mod: Luau arguments with a shared scalar libm for angles and powers (docs/core-vm.md #342)
36. Mod: native binary decomposition of finite numbers (docs/core-vm.md #342)
37. Mod: native binary scaling with a checked signed exponent (docs/core-vm.md #342)
38. Mod: native noise with numeric coordinates checked before rounding to signed cells (docs/core-vm.md #342)
39. Mod: use the same deterministic scalar power as Game (src/host/scalar.rs)
40. Mod: checked numeric bounds on the session stream (docs/core-vm.md #342)
41. No: only the host seeds Game (src/game/authority.luau)
42. Pending: userdata identity and lifetime unqualified (#350)
43. No: no ambient time or calendar; Editor clock is a separate grant (ADR 0008; src/host.rs)
44. Pending: pure difference; no clock read, not yet qualified (#350)
45. No: no host log grant (#350)
46. Yes: scoped document lease (ADR 0011; document.rs: Project::grant)
47. Bound: read-only lease (document.rs: Project::grant)
48. Bound: save not granted (document.rs: Project::grant)
49. Yes: value inspection and raw access preserve read-only tables (docs/core-vm.md #341)
50. Yes: Game argument selection (src/host.rs)
51. Mod: read-only subset of the pinned library (docs/core-vm.md #343)
52. Yes: shallow copies and counted lists within the Game heap (docs/core-vm.md #343)
53. Mod: fixed integer probes for sparse borders and metered native shifts (docs/core-vm.md #343)
54. Mod: native scalar text without object identity (docs/core-vm.md #344)
55. Mod: read-only subset for text length and byte positions (docs/core-vm.md #344)
56. Mod: native scans with checked signed indices and prepaid work (docs/core-vm.md #344)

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
