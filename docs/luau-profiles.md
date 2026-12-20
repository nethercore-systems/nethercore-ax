# Luau availability by profile

Generated from the [checked inventory](core-vm.md#check-installed-luau-access-340). See [Game source admission](luau-reference.md#game-source) and [AX APIs and fixtures](luau-reference.md). These are observations and scoped decisions, not compatibility promises.

- libm `0.2.16`
- luau0-src `0.24.1+luau748`
- mlua `0.12.3`
- mlua-sys `0.14.0`

Vector width 3, Game O0, Editor/document O1. [Package checksums and filters](luau-filter.json). The local inventory records target, flags and test configuration.

Editor columns: clock off, allowed but unrequested, requested and granted. A refused request stops startup. Document columns: Read, Edit, EditAndSave; dropping the lease revokes captured operations. System: bundled launcher; local selection requests are handler results, not globals. Trusted duel helpers are not Game grants.

**Yes** = supported; **Mod** = modified; **No** = intentionally denied; **Bound** = callable but operation denied; **Pending** = unqualified and absent; **Observed** = present but unqualified; **Syntax** = reserved in Game. `$` is the environment, `@meta` a lookup route and `@runtime` an upstream example, not a guest name or syntax verdict. CLI/embedding rows are negative controls, not linked standard globals.

Use `allow[profile]` for exact qualified-name suggestions only, not authorization. Check each member separately. No inferred signatures, type overrides or method completion; tools may still show builtins such as `print` and `math`. Use matching upstream types only where independently verified.

Numbers refer to the [decision notes](#decision-notes). Game reserves `class` even when the runtime feature is off.

Path | Origin | Game | Editor.off | Editor.unrequested | Editor.on | Document.read | Document.edit | Document.save | System
---|---|---|---|---|---|---|---|---|---
`$` | upstream | Mod 1 | Mod 1 | Mod 1 | Mod 1 | Mod 2 | Mod 2 | Mod 2 | Mod 1
`@meta.string` | upstream | Mod 3 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`@meta.string.__index` | upstream | Mod 3 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`@meta.string.__index.byte` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`@meta.string.__index.char` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`@meta.string.__index.find` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`@meta.string.__index.format` | upstream | Pending 6 | Pending 6 | Pending 6 | Pending 6 | Observed 7 | Observed 7 | Observed 7 | Pending 6
`@meta.string.__index.gmatch` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`@meta.string.__index.gsub` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`@meta.string.__index.len` | upstream | Yes 8 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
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
`_G` | upstream | No 9 | No 9 | No 9 | No 9 | No 9 | No 9 | No 9 | No 9
`_VERSION` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`assert` | upstream | Yes 10 | Yes 10 | Yes 10 | Yes 10 | Yes 10 | Yes 10 | Yes 10 | Yes 10
`ax` | AX | Yes 11 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12
`ax.camera` | AX | Yes 13 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12
`ax.canvas` | AX | Yes 13 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12
`ax.finish_match` | AX | Yes 14 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12
`ax.held` | AX | Yes 14 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12
`ax.input` | AX | Yes 14 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12
`ax.is_local` | AX | Yes 13 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12
`ax.light` | AX | Yes 13 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12
`ax.listener` | AX | Yes 14 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12
`ax.loop` | AX | Yes 14 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12
`ax.mesh` | AX | Yes 13 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12
`ax.model` | AX | Yes 13 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12
`ax.music` | AX | Yes 14 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12
`ax.nodes` | AX | Yes 11 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12
`ax.pressed` | AX | Yes 14 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12
`ax.query` | AX | Yes 14 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12
`ax.query_group` | AX | Yes 14 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12
`ax.random_u16` | AX | Mod 15 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12
`ax.record` | AX | Yes 11 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12
`ax.rect` | AX | Yes 13 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12
`ax.released` | AX | Yes 14 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12
`ax.sample_pose` | AX | Yes 13 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12
`ax.session` | AX | Yes 11 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12
`ax.sound` | AX | Yes 14 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12
`ax.sprite` | AX | Yes 13 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12
`ax.stop_music` | AX | Yes 14 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12
`ax.text` | AX | Yes 13 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12
`ax.view` | AX | Yes 16 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12
`bit32` | upstream | Mod 17 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.arshift` | upstream | Mod 17 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.band` | upstream | Mod 17 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.bnot` | upstream | Mod 17 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.bor` | upstream | Mod 17 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.btest` | upstream | Mod 17 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.bxor` | upstream | Mod 17 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.byteswap` | upstream | Mod 17 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.countlz` | upstream | Mod 17 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.countrz` | upstream | Mod 17 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.extract` | upstream | Mod 17 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.lrotate` | upstream | Mod 17 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.lshift` | upstream | Mod 17 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.replace` | upstream | Mod 17 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.rrotate` | upstream | Mod 17 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`bit32.rshift` | upstream | Mod 17 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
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
`collectgarbage` | CLI/embedding only | No 18 | No 18 | No 18 | No 18 | No 18 | No 18 | No 18 | No 18
`coroutine` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`coroutine.close` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`coroutine.create` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`coroutine.isyieldable` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`coroutine.resume` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`coroutine.running` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`coroutine.status` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`coroutine.wrap` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`coroutine.yield` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`debug` | upstream | No 19 | No 19 | No 19 | No 19 | No 19 | No 19 | No 19 | No 19
`debug.info` | upstream | No 19 | No 19 | No 19 | No 19 | No 19 | No 19 | No 19 | No 19
`debug.traceback` | upstream | No 19 | No 19 | No 19 | No 19 | No 19 | No 19 | No 19 | No 19
`dofile` | CLI/embedding only | Syntax 20 | No 21 | No 21 | No 21 | No 21 | No 21 | No 21 | No 21
`editor_clock` | AX | No 22 | No 22 | No 22 | Yes 23 | No 22 | No 22 | No 22 | No 22
`error` | upstream | Yes 10 | Yes 10 | Yes 10 | Yes 10 | Yes 10 | Yes 10 | Yes 10 | Yes 10
`gcinfo` | upstream | No 24 | No 24 | No 24 | No 24 | No 24 | No 24 | No 24 | No 24
`getfenv` | upstream | No 9 | No 9 | No 9 | No 9 | No 9 | No 9 | No 9 | No 9
`getmetatable` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`io` | CLI/embedding only | No 21 | No 21 | No 21 | No 21 | No 21 | No 21 | No 21 | No 21
`ipairs` | upstream | Mod 25 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`load` | CLI/embedding only | No 26 | No 26 | No 26 | No 26 | No 26 | No 26 | No 26 | No 26
`loadfile` | CLI/embedding only | Syntax 20 | No 21 | No 21 | No 21 | No 21 | No 21 | No 21 | No 21
`loadstring` | CLI/embedding only | Syntax 27 | No 26 | No 26 | No 26 | No 26 | No 26 | No 26 | No 26
`math` | upstream | Mod 28 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.abs` | upstream | Yes 29 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.acos` | upstream | Mod 30 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.asin` | upstream | Mod 30 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.atan` | upstream | Mod 30 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.atan2` | upstream | Mod 30 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.ceil` | upstream | Yes 29 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.clamp` | upstream | Yes 29 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.cos` | upstream | Mod 30 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.cosh` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.deg` | upstream | Yes 29 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.e` | upstream | Yes 29 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.exp` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.floor` | upstream | Yes 29 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.fmod` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.frexp` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.huge` | upstream | Yes 29 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.isfinite` | upstream | Yes 29 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.isinf` | upstream | Yes 29 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.isnan` | upstream | Yes 29 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.ldexp` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.lerp` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.log` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.log10` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.map` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.max` | upstream | Yes 29 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.min` | upstream | Yes 29 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.modf` | upstream | Yes 29 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.nan` | upstream | Yes 29 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.noise` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.phi` | upstream | Yes 29 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.pi` | upstream | Yes 29 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.pow` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.rad` | upstream | Yes 29 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.random` | upstream | Mod 31 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.randomseed` | upstream | No 32 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.round` | upstream | Yes 29 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.sign` | upstream | Yes 29 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.sin` | upstream | Mod 30 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.sinh` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.sqrt` | upstream | Yes 29 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.sqrt2` | upstream | Yes 29 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.tan` | upstream | Mod 30 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.tanh` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`math.tau` | upstream | Yes 29 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`newproxy` | upstream | Pending 33 | Pending 33 | Pending 33 | Pending 33 | Pending 33 | Pending 33 | Pending 33 | Pending 33
`next` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`os` | upstream | No 34 | No 34 | No 34 | No 34 | No 34 | No 34 | No 34 | No 34
`os.clock` | upstream | No 34 | No 34 | No 34 | No 34 | No 34 | No 34 | No 34 | No 34
`os.date` | upstream | No 34 | No 34 | No 34 | No 34 | No 34 | No 34 | No 34 | No 34
`os.difftime` | upstream | Pending 35 | Pending 35 | Pending 35 | Pending 35 | Pending 35 | Pending 35 | Pending 35 | Pending 35
`os.time` | upstream | No 34 | No 34 | No 34 | No 34 | No 34 | No 34 | No 34 | No 34
`package` | CLI/embedding only | No 21 | No 21 | No 21 | No 21 | No 21 | No 21 | No 21 | No 21
`pairs` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`pcall` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`print` | upstream | No 36 | No 36 | No 36 | No 36 | No 36 | No 36 | No 36 | No 36
`project` | AX | No 12 | No 12 | No 12 | No 12 | Yes 37 | Yes 37 | Yes 37 | No 12
`project.edit` | AX | No 12 | No 12 | No 12 | No 12 | Bound 38 | Yes 37 | Yes 37 | No 12
`project.list` | AX | No 12 | No 12 | No 12 | No 12 | Yes 37 | Yes 37 | Yes 37 | No 12
`project.read` | AX | No 12 | No 12 | No 12 | No 12 | Yes 37 | Yes 37 | Yes 37 | No 12
`project.redo` | AX | No 12 | No 12 | No 12 | No 12 | Bound 38 | Yes 37 | Yes 37 | No 12
`project.save` | AX | No 12 | No 12 | No 12 | No 12 | Bound 39 | Bound 39 | Yes 37 | No 12
`project.undo` | AX | No 12 | No 12 | No 12 | No 12 | Bound 38 | Yes 37 | Yes 37 | No 12
`random_u16` | AX | Mod 15 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12 | No 12
`rawequal` | upstream | Yes 40 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`rawget` | upstream | Yes 40 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`rawlen` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`rawset` | upstream | Yes 40 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`require` | CLI/embedding only | Syntax 20 | No 21 | No 21 | No 21 | No 21 | No 21 | No 21 | No 21
`select` | upstream | Yes 41 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`setfenv` | upstream | No 9 | No 9 | No 9 | No 9 | No 9 | No 9 | No 9 | No 9
`setmetatable` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`string` | upstream | Mod 3 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`string.byte` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`string.char` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`string.find` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`string.format` | upstream | Pending 6 | Pending 6 | Pending 6 | Pending 6 | Observed 7 | Observed 7 | Observed 7 | Pending 6
`string.gmatch` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`string.gsub` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
`string.len` | upstream | Yes 8 | Pending 4 | Pending 4 | Pending 4 | Observed 5 | Observed 5 | Observed 5 | Pending 4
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
`table` | upstream | Mod 42 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.clear` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.clone` | upstream | Yes 43 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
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
`table.pack` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.remove` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.sort` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`table.unpack` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`tonumber` | upstream | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`tostring` | upstream | Pending 6 | Pending 6 | Pending 6 | Pending 6 | Pending 6 | Pending 6 | Pending 6 | Pending 6
`type` | upstream | Yes 40 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
`typeof` | upstream | Yes 40 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4 | Pending 4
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
6. Pending: object identity text is not a stable representation (#350)
7. Observed: object identity text is not a stable representation (#350)
8. Yes: native byte length (docs/core-vm.md #344)
9. No: host selects the guest environment (ADR 0008)
10. Yes: protected call diagnostics (src/host.rs; src/game/authority.luau; document.rs)
11. Yes: read-only Game API and context (src/game/authority.luau)
12. No: other role's service (ADR 0008)
13. Yes: draw only (src/game/authority.luau)
14. Yes: update only (src/game/authority.luau)
15. Mod: host-seeded integer draw only (src/game/authority.luau)
16. Yes: nil outside draw (src/game/authority.luau)
17. Mod: checked numeric operands before native integer conversion (docs/core-vm.md #345)
18. No: collection belongs to the host (#350)
19. No: no guest stack inspection (#350)
20. Syntax: no filesystem loader; #217 fixed imports link offline (ADR 0014)
21. No: no filesystem loader; #217 fixed imports link offline (ADR 0014)
22. No: no requested and authorized clock (ADR 0010)
23. Yes: requested elapsed-time grant (src/host.rs)
24. No: host heap usage is not guest input (#350)
25. Mod: native ordered prefix in direct for loops only (docs/core-vm.md #343)
26. No: no guest compiler grant (docs/machine.md)
27. Syntax: no guest compiler grant (docs/machine.md)
28. Mod: read-only subset of the pinned library (docs/core-vm.md #342)
29. Yes: native scalar operations and constants (docs/core-vm.md #342)
30. Mod: Luau arguments with a shared scalar libm for angles (docs/core-vm.md #342)
31. Mod: checked numeric bounds on the session stream (docs/core-vm.md #342)
32. No: only the host seeds Game (src/game/authority.luau)
33. Pending: userdata identity and lifetime unqualified (#350)
34. No: no ambient time or calendar; Editor clock is a separate grant (ADR 0008; src/host.rs)
35. Pending: pure difference; no clock read, not yet qualified (#350)
36. No: no host log grant (#350)
37. Yes: scoped document lease (ADR 0011; document.rs: Project::grant)
38. Bound: read-only lease (document.rs: Project::grant)
39. Bound: save not granted (document.rs: Project::grant)
40. Yes: value inspection and raw access preserve read-only tables (docs/core-vm.md #341)
41. Yes: Game argument selection (src/host.rs)
42. Mod: read-only subset of the pinned library (docs/core-vm.md #343)
43. Yes: writable shallow copy within the Game heap (docs/core-vm.md #343)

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
