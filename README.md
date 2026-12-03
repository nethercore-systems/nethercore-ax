# Nethercore AX

[![CI](https://github.com/nethercore-systems/nethercore-ax/actions/workflows/check.yml/badge.svg?branch=main)](https://github.com/nethercore-systems/nethercore-ax/actions/workflows/check.yml)
[![License: MIT or Apache 2.0](https://img.shields.io/badge/license-MIT%20or%20Apache%202.0-blue)](#license)

Nethercore AX is a virtual console in early development for small, competitive 3D multiplayer games. Think Quake III Arena for movement and timing, Dreamcast for scale. There’s no playable console release yet.

AX specifies the machine, not how you build your game. Your Luau code owns movement, entities and rules; there’s no required scene graph or ECS. The host is designed to rewind and replay simulation ticks when input arrives late, without game-specific save and restore code. The target is 120 ticks per second for up to 16 players, not a qualified performance claim.

A finished cartridge has a hard **16 MiB** limit after compression; **1–8 MiB** is the aim for ordinary arcade games. Source projects have no AX size cap. The planned [exporter](docs/adr/0004-cartridge-budget-and-export.md) converts, deduplicates and packs ordinary assets alongside the game’s Luau code.

The [planned editor](docs/adr/0008-luau-first-applications.md) is itself a Luau application built on AX. Its tools will use the same project and asset operations as command-line builds. Playtesting will run a separate game instance with ordinary cartridge restrictions.

[Luau author reference](docs/luau-reference.md) · [Machine specification](docs/machine.md) · [Design philosophy](docs/design-philosophy.md) · [Development roadmap](https://github.com/orgs/nethercore-systems/projects/1/views/1) · [Contributing](CONTRIBUTING.md) · [Security](SECURITY.md)

**[Start here: change the pickup duel’s scoring rule](docs/first-duel.md).** Run four recorded ticks, change one line of Luau, and check who gets the points.

## Run the material inspector

From this checkout on Windows: `cargo run --locked -p material-inspector`. The left sphere is the reference; edit the right sphere with the sliders or select a field with Tab and adjust it with Left/Right. Drag to orbit (WASD), right-drag to move the light (IJKL), U for unlit, R to reset, Esc to close. Nothing is saved.

The [Luau sphere recipe](authoring/primitives/sphere.luau) runs at build time. Both samples use one retained indexed mesh and the [host renderer](crates/ax-graphics/src/lib.rs); editing a material does not rebuild the mesh. This is a trusted fixture, not the cartridge loader, primitive editor or renderer qualification suite.

## License

[MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE), at your option.
