# Luau availability by profile

Generated from the [checked inventory](../CONTRIBUTING.md#check-installed-luau-access-340). See [Game source admission](luau-reference.md#game-source) and [AX APIs and fixtures](luau-reference.md). These are observations and scoped decisions, not compatibility promises.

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
`@meta.string` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Observed 4 | Observed 4 | Observed 4 | Pending 3
`@meta.string.__index` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Observed 4 | Observed 4 | Observed 4 | Pending 3
`@meta.string.__index.byte` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Observed 4 | Observed 4 | Observed 4 | Pending 3
`@meta.string.__index.char` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Observed 4 | Observed 4 | Observed 4 | Pending 3
`@meta.string.__index.find` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Observed 4 | Observed 4 | Observed 4 | Pending 3
`@meta.string.__index.format` | upstream | Pending 5 | Pending 5 | Pending 5 | Pending 5 | Observed 6 | Observed 6 | Observed 6 | Pending 5
`@meta.string.__index.gmatch` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Observed 4 | Observed 4 | Observed 4 | Pending 3
`@meta.string.__index.gsub` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Observed 4 | Observed 4 | Observed 4 | Pending 3
`@meta.string.__index.len` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Observed 4 | Observed 4 | Observed 4 | Pending 3
`@meta.string.__index.lower` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Observed 4 | Observed 4 | Observed 4 | Pending 3
`@meta.string.__index.match` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Observed 4 | Observed 4 | Observed 4 | Pending 3
`@meta.string.__index.pack` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Observed 4 | Observed 4 | Observed 4 | Pending 3
`@meta.string.__index.packsize` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Observed 4 | Observed 4 | Observed 4 | Pending 3
`@meta.string.__index.rep` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Observed 4 | Observed 4 | Observed 4 | Pending 3
`@meta.string.__index.reverse` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Observed 4 | Observed 4 | Observed 4 | Pending 3
`@meta.string.__index.split` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Observed 4 | Observed 4 | Observed 4 | Pending 3
`@meta.string.__index.sub` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Observed 4 | Observed 4 | Observed 4 | Pending 3
`@meta.string.__index.unpack` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Observed 4 | Observed 4 | Observed 4 | Pending 3
`@meta.string.__index.upper` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Observed 4 | Observed 4 | Observed 4 | Pending 3
`@meta.vector` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`@meta.vector.__index` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`@runtime` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`@runtime.comparison` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`@runtime.component` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`@runtime.concat` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`@runtime.floor` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`@runtime.length` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`@runtime.method` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`@runtime.modulo` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`@runtime.negation` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`@runtime.power` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`@runtime.product` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`@runtime.sum` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`@runtime.types` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`@runtime.types.boolean` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`@runtime.types.buffer` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`@runtime.types.callable` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`@runtime.types.nothing` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`@runtime.types.number` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`@runtime.types.object` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`@runtime.types.text` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`@runtime.types.thread` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`@runtime.types.userdata` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`@runtime.types.vector` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`_G` | upstream | No 7 | No 7 | No 7 | No 7 | No 7 | No 7 | No 7 | No 7
`_VERSION` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`assert` | upstream | Yes 8 | Yes 8 | Yes 8 | Yes 8 | Yes 8 | Yes 8 | Yes 8 | Yes 8
`ax` | AX | Yes 9 | No 10 | No 10 | No 10 | No 10 | No 10 | No 10 | No 10
`ax.camera` | AX | Yes 11 | No 10 | No 10 | No 10 | No 10 | No 10 | No 10 | No 10
`ax.canvas` | AX | Yes 11 | No 10 | No 10 | No 10 | No 10 | No 10 | No 10 | No 10
`ax.finish_match` | AX | Yes 12 | No 10 | No 10 | No 10 | No 10 | No 10 | No 10 | No 10
`ax.held` | AX | Yes 12 | No 10 | No 10 | No 10 | No 10 | No 10 | No 10 | No 10
`ax.input` | AX | Yes 12 | No 10 | No 10 | No 10 | No 10 | No 10 | No 10 | No 10
`ax.mesh` | AX | Yes 11 | No 10 | No 10 | No 10 | No 10 | No 10 | No 10 | No 10
`ax.pressed` | AX | Yes 12 | No 10 | No 10 | No 10 | No 10 | No 10 | No 10 | No 10
`ax.query` | AX | Yes 12 | No 10 | No 10 | No 10 | No 10 | No 10 | No 10 | No 10
`ax.random_u16` | AX | Mod 13 | No 10 | No 10 | No 10 | No 10 | No 10 | No 10 | No 10
`ax.record` | AX | Yes 9 | No 10 | No 10 | No 10 | No 10 | No 10 | No 10 | No 10
`ax.rect` | AX | Yes 11 | No 10 | No 10 | No 10 | No 10 | No 10 | No 10 | No 10
`ax.released` | AX | Yes 12 | No 10 | No 10 | No 10 | No 10 | No 10 | No 10 | No 10
`ax.session` | AX | Yes 9 | No 10 | No 10 | No 10 | No 10 | No 10 | No 10 | No 10
`ax.sprite` | AX | Yes 11 | No 10 | No 10 | No 10 | No 10 | No 10 | No 10 | No 10
`ax.text` | AX | Yes 11 | No 10 | No 10 | No 10 | No 10 | No 10 | No 10 | No 10
`ax.view` | AX | Yes 14 | No 10 | No 10 | No 10 | No 10 | No 10 | No 10 | No 10
`bit32` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`bit32.arshift` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`bit32.band` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`bit32.bnot` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`bit32.bor` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`bit32.btest` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`bit32.bxor` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`bit32.byteswap` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`bit32.countlz` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`bit32.countrz` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`bit32.extract` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`bit32.lrotate` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`bit32.lshift` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`bit32.replace` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`bit32.rrotate` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`bit32.rshift` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`buffer` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`buffer.copy` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`buffer.create` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`buffer.fill` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`buffer.fromstring` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`buffer.len` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`buffer.readbits` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`buffer.readf32` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`buffer.readf64` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`buffer.readi16` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`buffer.readi32` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`buffer.readi8` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`buffer.readstring` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`buffer.readu16` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`buffer.readu32` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`buffer.readu8` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`buffer.tostring` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`buffer.writebits` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`buffer.writef32` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`buffer.writef64` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`buffer.writei16` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`buffer.writei32` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`buffer.writei8` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`buffer.writestring` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`buffer.writeu16` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`buffer.writeu32` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`buffer.writeu8` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`collectgarbage` | CLI/embedding only | No 15 | No 15 | No 15 | No 15 | No 15 | No 15 | No 15 | No 15
`coroutine` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`coroutine.close` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`coroutine.create` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`coroutine.isyieldable` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`coroutine.resume` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`coroutine.running` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`coroutine.status` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`coroutine.wrap` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`coroutine.yield` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`debug` | upstream | No 16 | No 16 | No 16 | No 16 | No 16 | No 16 | No 16 | No 16
`debug.info` | upstream | No 16 | No 16 | No 16 | No 16 | No 16 | No 16 | No 16 | No 16
`debug.traceback` | upstream | No 16 | No 16 | No 16 | No 16 | No 16 | No 16 | No 16 | No 16
`dofile` | CLI/embedding only | Syntax 17 | No 18 | No 18 | No 18 | No 18 | No 18 | No 18 | No 18
`editor_clock` | AX | No 19 | No 19 | No 19 | Yes 20 | No 19 | No 19 | No 19 | No 19
`error` | upstream | Yes 8 | Yes 8 | Yes 8 | Yes 8 | Yes 8 | Yes 8 | Yes 8 | Yes 8
`gcinfo` | upstream | No 21 | No 21 | No 21 | No 21 | No 21 | No 21 | No 21 | No 21
`getfenv` | upstream | No 7 | No 7 | No 7 | No 7 | No 7 | No 7 | No 7 | No 7
`getmetatable` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`io` | CLI/embedding only | No 18 | No 18 | No 18 | No 18 | No 18 | No 18 | No 18 | No 18
`ipairs` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`load` | CLI/embedding only | No 22 | No 22 | No 22 | No 22 | No 22 | No 22 | No 22 | No 22
`loadfile` | CLI/embedding only | Syntax 17 | No 18 | No 18 | No 18 | No 18 | No 18 | No 18 | No 18
`loadstring` | CLI/embedding only | Syntax 23 | No 22 | No 22 | No 22 | No 22 | No 22 | No 22 | No 22
`math` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`math.abs` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`math.acos` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`math.asin` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`math.atan` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`math.atan2` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`math.ceil` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`math.clamp` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`math.cos` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`math.cosh` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`math.deg` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`math.e` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`math.exp` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`math.floor` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`math.fmod` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`math.frexp` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`math.huge` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`math.isfinite` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`math.isinf` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`math.isnan` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`math.ldexp` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`math.lerp` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`math.log` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`math.log10` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`math.map` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`math.max` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`math.min` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`math.modf` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`math.nan` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`math.noise` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`math.phi` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`math.pi` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`math.pow` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`math.rad` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`math.random` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`math.randomseed` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`math.round` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`math.sign` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`math.sin` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`math.sinh` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`math.sqrt` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`math.sqrt2` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`math.tan` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`math.tanh` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`math.tau` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`newproxy` | upstream | Pending 24 | Pending 24 | Pending 24 | Pending 24 | Pending 24 | Pending 24 | Pending 24 | Pending 24
`next` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Observed 4 | Observed 4 | Observed 4 | Pending 3
`os` | upstream | No 25 | No 25 | No 25 | No 25 | No 25 | No 25 | No 25 | No 25
`os.clock` | upstream | No 25 | No 25 | No 25 | No 25 | No 25 | No 25 | No 25 | No 25
`os.date` | upstream | No 25 | No 25 | No 25 | No 25 | No 25 | No 25 | No 25 | No 25
`os.difftime` | upstream | Pending 26 | Pending 26 | Pending 26 | Pending 26 | Pending 26 | Pending 26 | Pending 26 | Pending 26
`os.time` | upstream | No 25 | No 25 | No 25 | No 25 | No 25 | No 25 | No 25 | No 25
`package` | CLI/embedding only | No 18 | No 18 | No 18 | No 18 | No 18 | No 18 | No 18 | No 18
`pairs` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`pcall` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`print` | upstream | No 27 | No 27 | No 27 | No 27 | No 27 | No 27 | No 27 | No 27
`project` | AX | No 10 | No 10 | No 10 | No 10 | Yes 28 | Yes 28 | Yes 28 | No 10
`project.edit` | AX | No 10 | No 10 | No 10 | No 10 | Bound 29 | Yes 28 | Yes 28 | No 10
`project.list` | AX | No 10 | No 10 | No 10 | No 10 | Yes 28 | Yes 28 | Yes 28 | No 10
`project.read` | AX | No 10 | No 10 | No 10 | No 10 | Yes 28 | Yes 28 | Yes 28 | No 10
`project.redo` | AX | No 10 | No 10 | No 10 | No 10 | Bound 29 | Yes 28 | Yes 28 | No 10
`project.save` | AX | No 10 | No 10 | No 10 | No 10 | Bound 30 | Bound 30 | Yes 28 | No 10
`project.undo` | AX | No 10 | No 10 | No 10 | No 10 | Bound 29 | Yes 28 | Yes 28 | No 10
`random_u16` | AX | Mod 13 | No 10 | No 10 | No 10 | No 10 | No 10 | No 10 | No 10
`rawequal` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`rawget` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`rawlen` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`rawset` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`require` | CLI/embedding only | Syntax 17 | No 18 | No 18 | No 18 | No 18 | No 18 | No 18 | No 18
`select` | upstream | Yes 31 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`setfenv` | upstream | No 7 | No 7 | No 7 | No 7 | No 7 | No 7 | No 7 | No 7
`setmetatable` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`string` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Observed 4 | Observed 4 | Observed 4 | Pending 3
`string.byte` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Observed 4 | Observed 4 | Observed 4 | Pending 3
`string.char` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Observed 4 | Observed 4 | Observed 4 | Pending 3
`string.find` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Observed 4 | Observed 4 | Observed 4 | Pending 3
`string.format` | upstream | Pending 5 | Pending 5 | Pending 5 | Pending 5 | Observed 6 | Observed 6 | Observed 6 | Pending 5
`string.gmatch` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Observed 4 | Observed 4 | Observed 4 | Pending 3
`string.gsub` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Observed 4 | Observed 4 | Observed 4 | Pending 3
`string.len` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Observed 4 | Observed 4 | Observed 4 | Pending 3
`string.lower` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Observed 4 | Observed 4 | Observed 4 | Pending 3
`string.match` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Observed 4 | Observed 4 | Observed 4 | Pending 3
`string.pack` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Observed 4 | Observed 4 | Observed 4 | Pending 3
`string.packsize` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Observed 4 | Observed 4 | Observed 4 | Pending 3
`string.rep` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Observed 4 | Observed 4 | Observed 4 | Pending 3
`string.reverse` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Observed 4 | Observed 4 | Observed 4 | Pending 3
`string.split` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Observed 4 | Observed 4 | Observed 4 | Pending 3
`string.sub` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Observed 4 | Observed 4 | Observed 4 | Pending 3
`string.unpack` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Observed 4 | Observed 4 | Observed 4 | Pending 3
`string.upper` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Observed 4 | Observed 4 | Observed 4 | Pending 3
`table` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`table.clear` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`table.clone` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`table.concat` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`table.create` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`table.find` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`table.foreach` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`table.foreachi` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`table.freeze` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`table.getn` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`table.insert` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`table.isfrozen` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`table.maxn` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`table.move` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`table.pack` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`table.remove` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`table.sort` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`table.unpack` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`tonumber` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`tostring` | upstream | Pending 5 | Pending 5 | Pending 5 | Pending 5 | Pending 5 | Pending 5 | Pending 5 | Pending 5
`type` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`typeof` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`unpack` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`utf8` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`utf8.char` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`utf8.charpattern` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`utf8.codepoint` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`utf8.codes` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`utf8.len` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`utf8.offset` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`vector` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`vector.abs` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`vector.angle` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`vector.ceil` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`vector.clamp` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`vector.create` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`vector.cross` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`vector.dot` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`vector.floor` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`vector.lerp` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`vector.magnitude` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`vector.max` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`vector.min` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`vector.normalize` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`vector.one` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`vector.sign` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`vector.zero` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3
`xpcall` | upstream | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3 | Pending 3

## Decision notes

1. Mod: host-selected frozen environment (ADR 0010)
2. Mod: writable document globals (tests/support/document.rs)
3. Pending: no family-wide qualification inferred from registration (#333; docs/machine.md: Questions to settle with evidence)
4. Observed: no family-wide qualification inferred from registration (#333; docs/machine.md: Questions to settle with evidence)
5. Pending: object identity text is not a stable representation (#350)
6. Observed: object identity text is not a stable representation (#350)
7. No: host selects the guest environment (ADR 0008)
8. Yes: protected call diagnostics (src/host.rs; src/game/authority.luau; document.rs)
9. Yes: read-only Game API and context (src/game/authority.luau)
10. No: other role's service (ADR 0008)
11. Yes: draw only (src/game/authority.luau)
12. Yes: update only (src/game/authority.luau)
13. Mod: host-seeded integer draw only (src/game/authority.luau)
14. Yes: nil outside draw (src/game/authority.luau)
15. No: collection belongs to the host (#350)
16. No: no guest stack inspection (#350)
17. Syntax: no filesystem loader; #217 fixed imports link offline (ADR 0014)
18. No: no filesystem loader; #217 fixed imports link offline (ADR 0014)
19. No: no requested and authorized clock (ADR 0010)
20. Yes: requested elapsed-time grant (src/host.rs)
21. No: host heap usage is not guest input (#350)
22. No: no guest compiler grant (docs/machine.md)
23. Syntax: no guest compiler grant (docs/machine.md)
24. Pending: userdata identity and lifetime unqualified (#350)
25. No: no ambient time or calendar; Editor clock is a separate grant (ADR 0008; src/host.rs)
26. Pending: pure difference; no clock read, not yet qualified (#350)
27. No: no host log grant (#350)
28. Yes: scoped document lease (ADR 0011; document.rs: Project::grant)
29. Bound: read-only lease (document.rs: Project::grant)
30. Bound: save not granted (document.rs: Project::grant)
31. Yes: Game argument selection (src/host.rs)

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
