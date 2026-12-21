# Nethercore AX

[![CI](https://github.com/nethercore-systems/nethercore-ax/actions/workflows/check.yml/badge.svg?branch=main)](https://github.com/nethercore-systems/nethercore-ax/actions/workflows/check.yml)
[![License: MIT or Apache 2.0](https://img.shields.io/badge/license-MIT%20or%20Apache%202.0-blue)](#license)

Nethercore AX is a virtual console in early development for small, competitive 3D multiplayer games. Think Quake III Arena for movement and timing, Dreamcast for scale. There’s no playable console release yet.

AX specifies the machine, not how you build your game. Your Luau code owns movement, entities and rules; there’s no required scene graph or ECS. The host is designed to rewind and replay simulation ticks when input arrives late, without game-specific save and restore code. The target is 120 ticks per second for up to 16 players, not a qualified performance claim.

A finished cartridge has a hard **16 MiB** limit after compression; **1–8 MiB** is the aim for ordinary arcade games. Source projects have no AX size cap. The [development exporter](docs/adr/0004-cartridge-budget-and-export.md#export-a-script-project) packages a Luau entry, its declarations and assets.

**Playing?** Get the trusted `.axrom`, matching **Nethercore AX Console**, session settings and controls from the author. Open the ROM in the [Windows launcher](#open-nethercore-ax-console-on-windows) and choose the session file.

**Invited to a [private playtest](docs/peer-input.md#private-playtests)?** Open the matching Windows Console and select **Join playtest**. Paste the private invitation, verify the host and review the build before accepting. Console receives the game directly from the developer.

**Making a game?** With DevKit and the matching Console, [list examples, play the Windows pickup round and change its score](docs/console.md#play-and-copy-staged-examples). No checkout or build tools needed. Open a project or copy an example in [Workshop](docs/console.md#export-from-workshop-on-windows). There’s no public bundle yet.

[Luau author reference](docs/luau-reference.md) · [Editor completion](docs/luau-reference.md#game-editor-setup) · [Machine specification](docs/machine.md) · [Design philosophy](docs/design-philosophy.md) · [Development roadmap](https://github.com/orgs/nethercore-systems/projects/1/views/1) · [Contributing](CONTRIBUTING.md) · [Local contributor preflight](CONTRIBUTING.md#fresh-checkout) · [Security](SECURITY.md)

[Change Pickup’s reward and replay an exported ROM](docs/first-duel.md) without a window, or [watch a recorded match with sound](docs/console.md#watch-a-recording).

## Open Nethercore AX Console on Windows

1. In File Explorer, double-click `ax-console.exe`. Under **Local cartridges**, choose **Open cartridge...** and pick a local `.axrom`. You can also drag one ROM onto the executable. Use the mouse or Up/Down and Enter. Cancel leaves the launcher open.
2. Select **Use session.json beside game** if the author supplied that file next to the ROM. Otherwise select **Choose session file**. Check the mode, seed and [local controls](docs/console.md#local-controls-on-windows), then select **Play**. The game chooses whether local players share a view or see separate views. No project, account or network is needed.
3. Focus the game with the pointer inside, release the controls and press **F8**. In Pickup, use Space for player 1 and right mouse for player 2. In Pulse, use WASD, arrows, Space and E for player 1 and a standard gamepad for player 2. **F5** starts fresh with the same ROM and session. **Esc** or closing the game returns to the launcher. Select another cartridge or reopen a recent one and choose its session again. Close the launcher to quit.

To host a [private playtest](docs/peer-input.md#private-playtests), open the cartridge and session, check the seats and choose **Share playtest**. Use LAN or **Host over the Internet** on one reachable TCP port. Only share with trusted testers. They can retain the game.

For [private loopback](docs/peer-input.md#host-and-join-on-windows-260), choose a multiplayer session. With three or more players, set **Seats here** in each Console so every player belongs to exactly one window. For example, assign 1 and 3 here and 2 and 4 in the other window. Select **Host** to open the second Console, choose the same ROM and session there, then **Join**. Focus a window and press **F8** to enable its local controls. The game chooses shared or split views.

The trusted [System](docs/adr/0010-application-lifecycle.md) menu remembers up to six successfully started cartridges until Console closes. Reset reopens the selected cartridge and checks its contents. If you replaced or moved the file, open it again from the menu. Neither reset nor return writes saves. For scripts, [wait for Console and check its exit code](docs/console.md#wait-for-console-on-windows). Contributors can [verify the two applications](docs/console.md#check-the-distribution) separately.

For a single-file build with the MSVC runtime linked statically, run from the repository root in Git Bash on Windows:

```sh
CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS='-Ctarget-feature=+crt-static' cargo build --locked --release --bin ax-console --target x86_64-pc-windows-msvc
cargo test --locked --release --bin ax-console desktop::idle_surface -- --ignored --exact --nocapture --test-threads=1
```

This standalone build produces `target/x86_64-pc-windows-msvc/release/ax-console.exe`. Don't mix it with DevKit from another build. The opt-in surface test requires a desktop and GPU. Before consolidation, on Windows 11 x64 (build 26200) it refused a frame before acquisition under memory pressure, then presented at 800×450 and released the window and all 1,444,864 charged graphics bytes on close. Isolated process launches from an empty working directory showed the message before and after resize/minimize/restore, exited 0 on close and reopened. An oversized window request produced a readable Windows error, then exit 1 on dismissal. These checks didn't exercise File Explorer, real focus switching or a disconnected machine; repeat the steps above offline for interactive acceptance.

## Run the material inspector

From this checkout on Windows, run `cargo run --locked -p material-inspector`. No texture or shader source is needed. The two spheres start with the same material: **A** (left) is the reference; **B** (right) is yours to edit.

1. **Change one property.** Roughness starts selected at `0.25`. Press Right nine times to reach `0.70` on B. Its highlight spreads out; A keeps the original finish. [Compare the two finishes.](fixtures/material-inspector/captures/roughness.png)
2. **Try a flat color.** Press U for unlit. Tab to Red, Green or Blue and use Left/Right or drag a slider. RGB values are linear, from `0` to `1`, not 8-bit display colors. Right-drag the scene (or use IJKL) to move the light: the unlit colors stay put. U switches both spheres back to lit.
3. **Try a metal.** Select Metallic and move it toward `1`; the base color now tints the reflection rather than the diffuse surface. Drag the scene (or use WASD) to orbit. R restores both samples to the [starting state](fixtures/material-inspector/captures/reference.png). Esc closes the lab. Edits are not saved.

### Controls reference

| Input | Control |
| --- | --- |
| Left-drag scene / WASD | Orbit the view |
| Right-drag scene / IJKL | Move the light |
| Tab / Down Arrow | Select the next material field |
| Up Arrow | Select the previous material field |
| Left / Right Arrow | Decrease / increase the selected value by `0.05` |
| Left-drag slider | Select a field and set its value |
| U | Toggle lit / unlit shading |
| R | Reset materials, view and light |
| Esc | Close the inspector |

Both draws use the same [baked sphere](authoring/primitives/sphere.luau); editing B neither changes A’s material nor rebuilds the mesh. The five sliders belong to this trusted fixture, not a public cartridge API. Texture maps, saved shader parameters, canvas palette swaps and screen color grading are not available here. The [rendering contract](docs/adr/0003-rendering-and-shader-contract.md#permanent-shader-domains) describes the planned hooks; raw GPU bindings are not part of that contract.

## License

[MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE), at your option.
