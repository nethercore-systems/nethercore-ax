# ADR 0004: Budget the shipped cartridge, not the source project

**Status:** Owner-approved product decision. The exporter and reader acceptance tests are not yet implemented.

## What counts

The hard ROM ceiling is **16 MiB (16,777,216 bytes)**. Measure the byte length of the complete distributable cartridge after compilation, optimization, packaging and final lossless compression. Count all bundled gameplay code, shaders, assets, metadata, game data and container overhead, including headers, tables, padding and trailers. An otherwise valid file exactly at the ceiling passes the size check; one byte more fails. An external build report or debug sidecar does not count and must not be needed to play.

AX targets small, polished, easily shared multiplayer games. **1–8 MiB** is a comfortable target for ordinary arcade games, not a minimum or a second ceiling. There is no AX limit on source-project size. Asset reuse, compression and procedural generation are encouraged; budget the bytes actually shipped, not an uncompressed equivalent. Generated content still consumes the normal runtime budgets when used. No borrowing between ROM, mutable simulation RAM, host rollback history, decoded assets, temporary decode/upload memory or GPU resources. This decision changes none of the runtime limits.

## Default export path

Authors supply normal source assets, not hand-packed console files. The compiler converts them, deduplicates equivalent compiled payloads while preserving logical IDs, packages them in stable order and losslessly compresses the package. Reuse proven ZX tools and packing routines where they fit; do not import its ROM ABI or limits. Choose codecs and error tolerances from measured AX fixtures. Optimize distribution size, decode time/peak memory, GPU residency and rendering cost separately: ROM storage need not match GPU layout.

- **Meshes:** quantize positions and UVs (e.g. scale/bias UNORM16, with a suitable representation for tiled or negative UVs); octahedrally encode normals and tangents, retaining handedness. Compact colors, joint indices and normalized weights. Deduplicate full vertex tuples without losing seams or skinning, then optimize index order for the vertex cache and vertex order for fetch locality where draw order permits. Do not quantize authoritative collision as a side effect.
- **Textures:** select formats by use, alpha, color space and supported adapters. Generate suitable mip chains and use GPU-native blocks where appropriate; provide a portable fallback. Respect sRGB color, linear ORME, cutout coverage, normals and pixel-art sampling.
- **Skeletal clips:** quantize local transforms and remove redundant keys within stated position, angular and scale error. Measure poses between keys as well as at endpoints; preserve STEP discontinuities, quaternion interpolation and clip timing.
- **Audio:** Route ordinary recordings by usage: QOA for samples/effects, streamed Opus for long recordings (64 kbps default for stereo music). Retain native MOD/S3M/XM/IT module samples. Include audio payloads, loop metadata and seek/index overhead in the same report and 16 MiB gate; preserve bounded stream access. See the [audio contract](0005-audio-architecture.md).
- **Code:** use the pinned Luau toolchain to optimize, safely minify distributed source and strip debug-only data where applicable. Keep useful source diagnostics in external build artifacts. Preserve confirmed gameplay traces and the existing code trust policy. Shader assets must retain versioning and validation data required at load.

## Report and rejection

On success **and** oversize refusal, report original source and compiled bytes by individual asset and category, final compressed ROM bytes, and remaining capacity (`16,777,216 − final bytes`, reported as bytes over if negative). Show shared source containers, deduplicated aliases and container overhead without double-charging them. If joint compression makes exact per-asset compressed attribution impossible, label estimates or shared bytes; sums of separately compressed assets are not the final file length. Name oversized or inefficient assets and give a specific next action.

The exporter measures the finished artifact **before publishing** and preserves the last good cart on failure. The untrusted reader independently checks actual input length before unpacking. An in-budget file still has to pass expansion, decoded-memory and GPU checks. Test cap−1/cap/cap+1, a larger source that compresses to fit, duplicate assets, and a fitting ROM that exceeds a separate runtime budget.

## Evidence and ownership

[Envelope and reader](https://github.com/nethercore-systems/nethercore-ax/issues/13) → [decode ledger](https://github.com/nethercore-systems/nethercore-ax/issues/14) → [deterministic export and report](https://github.com/nethercore-systems/nethercore-ax/issues/15). The first script-only export does not wait for [mesh packing](https://github.com/nethercore-systems/nethercore-ax/issues/42), [glTF conversion](https://github.com/nethercore-systems/nethercore-ax/issues/24) or shader support. Reuse the [arena](https://github.com/nethercore-systems/nethercore-ax/issues/33) for ordinary size evidence and [Budget Bay](https://github.com/nethercore-systems/nethercore-ax/issues/59) for boundary/recovery checks. Measurements may change an encoding or default, not this ceiling without a new owner decision.

ZX starting points: [attribute packing](https://github.com/nethercore-systems/nethercore/blob/b39531611831d3f7eee08b591daa48cf90fd98bc/zx-common/src/packing.rs) · [texture compression](https://github.com/nethercore-systems/nethercore/blob/b39531611831d3f7eee08b591daa48cf90fd98bc/tools/nether-export/src/texture.rs) · [animation conversion](https://github.com/nethercore-systems/nethercore/blob/b39531611831d3f7eee08b591daa48cf90fd98bc/tools/nether-export/src/animation.rs) · [ROM writer](https://github.com/nethercore-systems/nethercore/blob/b39531611831d3f7eee08b591daa48cf90fd98bc/tools/nether-cli/src/pack/output.rs).
