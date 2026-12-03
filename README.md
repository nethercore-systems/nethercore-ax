# Nethercore AX

Nethercore AX is a virtual console in development for small competitive 3D games. Its reference points are Quake III Arena for movement and timing, and the Dreamcast for the scale of the games.

A finished cartridge can be at most 16 MiB after compression; 1–8 MiB is the aim for ordinary arcade games. Source projects have no AX size cap. The [optimizing exporter](docs/adr/0004-cartridge-budget-and-export.md) is designed to handle conversion and packing so authors can work with ordinary source assets.

Each cartridge contains the game's assets and Luau code. AX targets 120 simulation ticks per second for up to 16 players, with rendering independent of the tick rate. When a player's input arrives late, the console is designed to rewind and replay those ticks. Games don't need their own save and restore code for rollback.

[Machine specification](docs/machine.md)

Licensed under [MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE), at your option.
