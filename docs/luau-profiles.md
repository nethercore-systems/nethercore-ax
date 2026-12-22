# Luau availability by profile

Generated from the [checked inventory](core-vm.md#check-installed-luau-access-340). See [Game source admission](luau-reference.md#game-source) and [AX APIs and fixtures](luau-reference.md). These are observations and scoped decisions, not compatibility promises.

- libm `0.2.16`
- luau0-src `0.24.1+luau748`
- mlua `0.12.3`
- mlua-sys `0.14.0`

Vector width 3, Game O0, Editor/document O1. [Package checksums and filters](luau-filter.json). The local inventory records target, flags and test configuration.

Editor columns: clock off, allowed but unrequested, requested and granted. A refused request stops startup. Document columns: Read, Edit, EditAndSave; dropping the lease revokes captured operations. System: bundled launcher; local selection requests are handler results, not globals. Trusted duel helpers are not Game grants.

**Yes** = supported; **Mod** = modified; **No** = intentionally denied; **Bound** = callable but operation denied; **Pending** = unqualified and absent; **Observed** = present but unqualified; **Syntax** = reserved in Game. `$` is the environment, `@meta` a lookup route and `@runtime` an upstream example, not a guest name or syntax verdict. CLI/embedding rows are negative controls, not linked standard globals.

Use `allow[profile]` for exact qualified-name suggestions only, not authorization. Check each member separately. For AX signatures in Game, use the [editor definitions](ax-game.d.luau) and [setup](luau-reference.md#game-editor-setup). Tools may still show builtins such as `print` and `math`.

Numbers refer to the [decision notes](#decision-notes). Game reserves `class` even when the runtime feature is off.

Path | Origin | Game | Editor.off | Editor.unrequested | Editor.on | Document.read | Document.edit | Document.save | System
---|---|---|---|---|---|---|---|---|---
`$` | upstream | Mod 1 | Mod 1 | Mod 1 | Mod 1 | Mod 2 | Mod 2 | Mod 2 | Mod 1
`@meta.string` | upstream | Mod 3 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`@meta.string.__index` | upstream | Mod 3 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`@meta.string.__index.byte` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`@meta.string.__index.char` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`@meta.string.__index.find` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`@meta.string.__index.format` | upstream | Mod 6 | Pending 7 | Pending 7 | Pending 7 | Observed 8 | Observed 8 | Observed 8 | Pending 7
`@meta.string.__index.gmatch` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`@meta.string.__index.gsub` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`@meta.string.__index.len` | upstream | Yes 9 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`@meta.string.__index.lower` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`@meta.string.__index.match` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`@meta.string.__index.pack` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`@meta.string.__index.packsize` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`@meta.string.__index.rep` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`@meta.string.__index.reverse` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`@meta.string.__index.split` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`@meta.string.__index.sub` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`@meta.string.__index.unpack` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`@meta.string.__index.upper` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`@meta.vector` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@meta.vector.__index` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@runtime` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@runtime.comparison` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@runtime.component` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@runtime.concat` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@runtime.floor` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@runtime.length` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@runtime.method` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@runtime.modulo` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@runtime.negation` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@runtime.power` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@runtime.product` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@runtime.sum` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@runtime.types` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@runtime.types.boolean` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@runtime.types.buffer` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@runtime.types.callable` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@runtime.types.nothing` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@runtime.types.number` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@runtime.types.object` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@runtime.types.text` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@runtime.types.thread` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@runtime.types.userdata` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`@runtime.types.vector` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`_G` | upstream | No 10 | No 10 | No 10 | No 10 | No 10 | No 10 | No 10 | No 10
`_VERSION` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`assert` | upstream | Yes 11 | Yes 11 | Yes 11 | Yes 11 | Yes 11 | Yes 11 | Yes 11 | Yes 11
`ax` | AX | Yes 12 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13
`ax.camera` | AX | Yes 14 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13
`ax.canvas` | AX | Yes 14 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13
`ax.finish_match` | AX | Yes 15 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13
`ax.held` | AX | Yes 15 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13
`ax.input` | AX | Yes 15 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13
`ax.is_local` | AX | Yes 14 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13
`ax.light` | AX | Yes 14 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13
`ax.listener` | AX | Yes 15 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13
`ax.loop` | AX | Yes 15 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13
`ax.mesh` | AX | Yes 14 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13
`ax.model` | AX | Yes 14 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13
`ax.mouse_mode` | AX | Yes 14 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13
`ax.music` | AX | Yes 15 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13
`ax.nodes` | AX | Yes 12 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13
`ax.pressed` | AX | Yes 15 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13
`ax.project` | AX | Yes 14 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13
`ax.query` | AX | Yes 15 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13
`ax.query_group` | AX | Yes 15 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13
`ax.random_u16` | AX | Mod 16 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13
`ax.record` | AX | Yes 12 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13
`ax.rect` | AX | Yes 14 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13
`ax.released` | AX | Yes 15 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13
`ax.sample_pose` | AX | Yes 14 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13
`ax.session` | AX | Yes 12 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13
`ax.sound` | AX | Yes 15 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13
`ax.sprite` | AX | Yes 14 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13
`ax.stop_music` | AX | Yes 15 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13
`ax.text` | AX | Yes 14 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13
`ax.view` | AX | Yes 17 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13
`bit32` | upstream | Mod 18 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.arshift` | upstream | Mod 18 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.band` | upstream | Mod 18 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.bnot` | upstream | Mod 18 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.bor` | upstream | Mod 18 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.btest` | upstream | Mod 18 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.bxor` | upstream | Mod 18 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.byteswap` | upstream | Mod 18 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.countlz` | upstream | Mod 18 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.countrz` | upstream | Mod 18 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.extract` | upstream | Mod 18 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.lrotate` | upstream | Mod 18 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.lshift` | upstream | Mod 18 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.replace` | upstream | Mod 18 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.rrotate` | upstream | Mod 18 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.rshift` | upstream | Mod 18 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.copy` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.create` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.fill` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.fromstring` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.len` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.readbits` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.readf32` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.readf64` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.readi16` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.readi32` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.readi8` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.readstring` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.readu16` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.readu32` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.readu8` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.tostring` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.writebits` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.writef32` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.writef64` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.writei16` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.writei32` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.writei8` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.writestring` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.writeu16` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.writeu32` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`buffer.writeu8` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`collectgarbage` | CLI/embedding only | No 19 | No 19 | No 19 | No 19 | No 19 | No 19 | No 19 | No 19
`coroutine` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`coroutine.close` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`coroutine.create` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`coroutine.isyieldable` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`coroutine.resume` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`coroutine.running` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`coroutine.status` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`coroutine.wrap` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`coroutine.yield` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`debug` | upstream | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20
`debug.info` | upstream | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20
`debug.traceback` | upstream | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20 | No 20
`dofile` | CLI/embedding only | Syntax 21 | No 22 | No 22 | No 22 | No 22 | No 22 | No 22 | No 22
`editor_clock` | AX | No 23 | No 23 | No 23 | Yes 24 | No 23 | No 23 | No 23 | No 23
`error` | upstream | Yes 11 | Yes 11 | Yes 11 | Yes 11 | Yes 11 | Yes 11 | Yes 11 | Yes 11
`gcinfo` | upstream | No 25 | No 25 | No 25 | No 25 | No 25 | No 25 | No 25 | No 25
`getfenv` | upstream | No 10 | No 10 | No 10 | No 10 | No 10 | No 10 | No 10 | No 10
`getmetatable` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`io` | CLI/embedding only | No 22 | No 22 | No 22 | No 22 | No 22 | No 22 | No 22 | No 22
`ipairs` | upstream | Mod 26 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`load` | CLI/embedding only | No 27 | No 27 | No 27 | No 27 | No 27 | No 27 | No 27 | No 27
`loadfile` | CLI/embedding only | Syntax 21 | No 22 | No 22 | No 22 | No 22 | No 22 | No 22 | No 22
`loadstring` | CLI/embedding only | Syntax 28 | No 27 | No 27 | No 27 | No 27 | No 27 | No 27 | No 27
`math` | upstream | Mod 29 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.abs` | upstream | Yes 30 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.acos` | upstream | Mod 31 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.asin` | upstream | Mod 31 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.atan` | upstream | Mod 31 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.atan2` | upstream | Mod 31 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.ceil` | upstream | Yes 30 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.clamp` | upstream | Yes 30 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.cos` | upstream | Mod 31 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.cosh` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.deg` | upstream | Yes 30 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.e` | upstream | Yes 30 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.exp` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.floor` | upstream | Yes 30 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.fmod` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.frexp` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.huge` | upstream | Yes 30 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.isfinite` | upstream | Yes 30 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.isinf` | upstream | Yes 30 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.isnan` | upstream | Yes 30 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.ldexp` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.lerp` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.log` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.log10` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.map` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.max` | upstream | Yes 30 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.min` | upstream | Yes 30 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.modf` | upstream | Yes 30 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.nan` | upstream | Yes 30 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.noise` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.phi` | upstream | Yes 30 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.pi` | upstream | Yes 30 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.pow` | upstream | Mod 31 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.rad` | upstream | Yes 30 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.random` | upstream | Mod 32 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.randomseed` | upstream | No 33 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.round` | upstream | Yes 30 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.sign` | upstream | Yes 30 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.sin` | upstream | Mod 31 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.sinh` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.sqrt` | upstream | Yes 30 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.sqrt2` | upstream | Yes 30 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.tan` | upstream | Mod 31 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.tanh` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.tau` | upstream | Yes 30 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`newproxy` | upstream | Pending 34 | Pending 34 | Pending 34 | Pending 34 | Pending 34 | Pending 34 | Pending 34 | Pending 34
`next` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`os` | upstream | No 35 | No 35 | No 35 | No 35 | No 35 | No 35 | No 35 | No 35
`os.clock` | upstream | No 35 | No 35 | No 35 | No 35 | No 35 | No 35 | No 35 | No 35
`os.date` | upstream | No 35 | No 35 | No 35 | No 35 | No 35 | No 35 | No 35 | No 35
`os.difftime` | upstream | Pending 36 | Pending 36 | Pending 36 | Pending 36 | Pending 36 | Pending 36 | Pending 36 | Pending 36
`os.time` | upstream | No 35 | No 35 | No 35 | No 35 | No 35 | No 35 | No 35 | No 35
`package` | CLI/embedding only | No 22 | No 22 | No 22 | No 22 | No 22 | No 22 | No 22 | No 22
`pairs` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`pcall` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`print` | upstream | No 37 | No 37 | No 37 | No 37 | No 37 | No 37 | No 37 | No 37
`project` | AX | No 13 | No 13 | No 13 | No 13 | Yes 38 | Yes 38 | Yes 38 | No 13
`project.edit` | AX | No 13 | No 13 | No 13 | No 13 | Bound 39 | Yes 38 | Yes 38 | No 13
`project.list` | AX | No 13 | No 13 | No 13 | No 13 | Yes 38 | Yes 38 | Yes 38 | No 13
`project.read` | AX | No 13 | No 13 | No 13 | No 13 | Yes 38 | Yes 38 | Yes 38 | No 13
`project.redo` | AX | No 13 | No 13 | No 13 | No 13 | Bound 39 | Yes 38 | Yes 38 | No 13
`project.save` | AX | No 13 | No 13 | No 13 | No 13 | Bound 40 | Bound 40 | Yes 38 | No 13
`project.undo` | AX | No 13 | No 13 | No 13 | No 13 | Bound 39 | Yes 38 | Yes 38 | No 13
`random_u16` | AX | Mod 16 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13 | No 13
`rawequal` | upstream | Yes 41 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`rawget` | upstream | Yes 41 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`rawlen` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`rawset` | upstream | Yes 41 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`require` | CLI/embedding only | Syntax 21 | No 22 | No 22 | No 22 | No 22 | No 22 | No 22 | No 22
`select` | upstream | Yes 42 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`setfenv` | upstream | No 10 | No 10 | No 10 | No 10 | No 10 | No 10 | No 10 | No 10
`setmetatable` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`string` | upstream | Mod 3 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`string.byte` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`string.char` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`string.find` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`string.format` | upstream | Mod 6 | Pending 7 | Pending 7 | Pending 7 | Observed 8 | Observed 8 | Observed 8 | Pending 7
`string.gmatch` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`string.gsub` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`string.len` | upstream | Yes 9 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`string.lower` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`string.match` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`string.pack` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`string.packsize` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`string.rep` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`string.reverse` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`string.split` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`string.sub` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`string.unpack` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`string.upper` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`table` | upstream | Mod 43 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.clear` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.clone` | upstream | Yes 44 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.concat` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.create` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.find` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.foreach` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.foreachi` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.freeze` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.getn` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.insert` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.isfrozen` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.maxn` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.move` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.pack` | upstream | Yes 44 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.remove` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.sort` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.unpack` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`tonumber` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`tostring` | upstream | Mod 45 | Pending 7 | Pending 7 | Pending 7 | Pending 7 | Pending 7 | Pending 7 | Pending 7
`type` | upstream | Yes 41 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`typeof` | upstream | Yes 41 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`unpack` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`utf8` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`utf8.char` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`utf8.charpattern` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`utf8.codepoint` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`utf8.codes` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`utf8.len` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`utf8.offset` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`vector` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`vector.abs` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`vector.angle` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`vector.ceil` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`vector.clamp` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`vector.create` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`vector.cross` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`vector.dot` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`vector.floor` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`vector.lerp` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`vector.magnitude` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`vector.max` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`vector.min` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`vector.normalize` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`vector.one` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`vector.sign` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`vector.zero` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`xpcall` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4

## Decision notes

1. Mod: host-selected frozen environment (ADR 0010)
2. Mod: writable document globals (tests/support/document.rs)
3. Mod: global and method lookup share one read-only subset (docs/core-vm.md #344)
4. Pending: no family-wide qualification inferred from registration (#333; docs/machine.md: Questions to settle with evidence)
5. Observed: no family-wide qualification inferred from registration (#333; docs/machine.md: Questions to settle with evidence)
6. Mod: checked integer, text and scalar formats (docs/core-vm.md #344)
7. Pending: object identity text is not a stable representation (#350)
8. Observed: object identity text is not a stable representation (#350)
9. Yes: native byte length (docs/core-vm.md #344)
10. No: host selects the guest environment (ADR 0008)
11. Yes: protected call diagnostics (src/host.rs; src/game/authority.luau; document.rs)
12. Yes: read-only Game API and context (src/game/authority.luau)
13. No: other role's service (ADR 0008)
14. Yes: draw only (src/game/authority.luau)
15. Yes: update only (src/game/authority.luau)
16. Mod: host-seeded integer RNG in any Game phase. Advances during draw are discarded (src/game/authority.luau)
17. Yes: nil outside draw (src/game/authority.luau)
18. Mod: checked numeric operands before native integer conversion (docs/core-vm.md #345)
19. No: collection belongs to the host (#350)
20. No: no guest stack inspection (#350)
21. Syntax: no filesystem loader; #217 fixed imports link offline (ADR 0014)
22. No: no filesystem loader; #217 fixed imports link offline (ADR 0014)
23. No: no requested and authorized clock (ADR 0010)
24. Yes: requested elapsed-time grant (src/host.rs)
25. No: host heap usage is not guest input (#350)
26. Mod: native ordered prefix in direct for loops only (docs/core-vm.md #343)
27. No: no guest compiler grant (docs/machine.md)
28. Syntax: no guest compiler grant (docs/machine.md)
29. Mod: read-only subset of the pinned library (docs/core-vm.md #342)
30. Yes: native scalar operations and constants (docs/core-vm.md #342)
31. Mod: Luau arguments with a shared scalar libm for angles and powers (docs/core-vm.md #342)
32. Mod: checked numeric bounds on the session stream (docs/core-vm.md #342)
33. No: only the host seeds Game (src/game/authority.luau)
34. Pending: userdata identity and lifetime unqualified (#350)
35. No: no ambient time or calendar; Editor clock is a separate grant (ADR 0008; src/host.rs)
36. Pending: pure difference; no clock read, not yet qualified (#350)
37. No: no host log grant (#350)
38. Yes: scoped document lease (ADR 0011; document.rs: Project::grant)
39. Bound: read-only lease (document.rs: Project::grant)
40. Bound: save not granted (document.rs: Project::grant)
41. Yes: value inspection and raw access preserve read-only tables (docs/core-vm.md #341)
42. Yes: Game argument selection (src/host.rs)
43. Mod: read-only subset of the pinned library (docs/core-vm.md #343)
44. Yes: shallow copies and counted lists within the Game heap (docs/core-vm.md #343)
45. Mod: native scalar text without object identity (docs/core-vm.md #344)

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
