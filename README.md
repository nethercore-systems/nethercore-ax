# Nethercore AX

[![CI](https://github.com/nethercore-systems/nethercore-ax/actions/workflows/check.yml/badge.svg?branch=main)](https://github.com/nethercore-systems/nethercore-ax/actions/workflows/check.yml)
[![License: MIT or Apache 2.0](https://img.shields.io/badge/license-MIT%20or%20Apache%202.0-blue)](#license)

Nethercore AX is a virtual console for small, competitive 3D games. Write the rules in Luau and ship one `.axrom` cartridge of **up to 16 MiB**. AX handles multiplayer input, rollback, rendering and audio. Builds can change during early development.

[Play on Windows](#open-nethercore-ax-console-on-windows) · [Download DevKit](#dev-downloads) · [Change a game](docs/first-duel.md) · [Luau reference](docs/luau-reference.md)

## Try the cartridges

[![Pearlescent blue concept car on a mirrored turntable in AX Shader Studio. Watch the film.](docs/showcase/studio.png)][studio-film]

**AX Shader Studio** · 4.04 MiB · [Watch 1 min 25 s][studio-film] · [Play][studio-rom] · [Edit][studio-code]

Click to open the layers, drag to orbit and scroll to zoom. Pick one of eight paint colors. Right-click to release the pointer. Choose Pearl, Weathered, Salvage, Ion or Print. Switch the material, lighting, instruments and color grade independently. Two 1024 × 1024 maps give the paint its grain at load time.

| [![Original and glazed doughnuts in Sugar Shift](docs/showcase/sugar.png)][sugar-film] | [![Delivery bay, waybill and route map in Night Freight](docs/showcase/freight.png)][freight-rom] |
| --- | --- |
| **Sugar Shift** · 114 KiB · [Watch 24 s][sugar-film] · [Play][sugar-rom] · [Edit][sugar-code] | **Night Freight** · 9.4 KiB · [Play][freight-rom] · [Edit][freight-code] |
| Compare each shader with the original. Press Space to toggle the effect and X to change it. Watch which pass turns the score into ink. | Deliver nine loads in 45 seconds. Move with WASD and send with Space. The cartridge generates 108 MiB of texture data for the nine bays. |

**Play** downloads one cartridge. Open it in the [tested Windows Console][tested-kit] and choose **Play locally**. **Edit** downloads the source, assets and a guide. [Check downloads](#dev-downloads) · [All showcase files and checksums][showcase]

## Build for AX

- **Organize your game** however you like. AX imposes no scene graph or entity system. When input arrives late, AX rewinds and replays the affected ticks. The target is 120 ticks per second for up to 16 players. Performance depends on the game and hardware.
- **Import animated glTF models** and use PBR materials, reflections, glass and shadows. Change a material with [Surface](docs/surface-shaders.md) or how it responds to each [Light](docs/surface-shaders.md#direct-light). Style a sprite with [Canvas](docs/canvas-shaders.md) or the final image with [Screen](docs/screen-shaders.md).
- **[Generate textures at load time](docs/texture-generation.md#qualify-load-time-recipes)** or pack finished images. Try [brickwork](docs/texture-generation.md#lay-a-running-bond) or [concrete](docs/texture-generation.md#pour-concrete). The [exporter](docs/adr/0004-cartridge-budget-and-export.md#export-a-script-project) limits the compressed cartridge. Aim for 1–8 MiB for a typical arcade game. Source projects have no AX size cap.
- **Play locally**, [host a private playtest](docs/peer-input.md#private-playtests) or [replay a match with sound](docs/console.md#watch-a-recording). In **Join playtest**, paste your private invite. If you need the host’s Windows Console, copy their separate Dev tag and choose **Paste host’s Dev tag**. Check the host and game before accepting.

[Copy an example](docs/console.md#play-and-copy-staged-examples) in [Workshop](docs/console.md#export-from-workshop-on-windows) or [edit it by script](docs/console.md#edit-the-source-without-a-window). Use `ax-devkit validate` to check the saved project and `ax-devkit types` for [editor completion](docs/luau-reference.md#game-editor-setup).

[Machine specification](docs/machine.md) · [Design philosophy](docs/design-philosophy.md) · [Roadmap](https://github.com/orgs/nethercore-systems/projects/1/views/1) · [Contributing](CONTRIBUTING.md) · [Local preflight](CONTRIBUTING.md#fresh-checkout) · [Security](SECURITY.md)

## Dev downloads

Open [official AX releases](https://github.com/nethercore-systems/nethercore-ax/releases). Downloads are public and need no account. For a new project, choose the newest **Dev** prerelease. Dev follows a recent passing `main`. Breaking changes are expected.

**Windows and Linux cannot play together with these Dev downloads.** Everyone needs the same Console executable. Ask the host for the exact Dev tag. A matching commit alone does not guarantee a matching build. On Windows, the player ZIP is enough. The Windows kit from that tag includes the identical `ax-console.exe`. For scripted Linux sessions, use that tag’s Linux Console on every computer.

| Goal | Asset |
| --- | --- |
| Play on Windows x86-64 | `ax-console-windows-x86_64.zip` |
| Create on Windows x86-64 | `ax-dev-windows-x86_64.zip` |
| Create on Linux x86-64 | `ax-dev-linux-x86_64.tar.gz` · Tested on Ubuntu 24.04. Both published `c84bd723` apps require glibc 2.39 or newer. |

Download **dev.json**, **dev.jsonl** and your archive from the same release. Before extracting, verify the signed manifest with a current GitHub CLI. Verification can require network access, GitHub authentication and current trust roots. Replace `FULL_COMMIT` with the 40-character commit from the official release tag.

```sh
gh attestation verify dev.json --bundle dev.jsonl --repo nethercore-systems/nethercore-ax --source-ref refs/heads/main --source-digest FULL_COMMIT --signer-workflow nethercore-systems/nethercore-ax/.github/workflows/dev.yml --deny-self-hosted-runners
```

Check that the verified `revision` and `build` match the commit and tag. Find your filename under `hosts` → your platform → `archives`. Compare the byte count and full SHA-256 with the downloaded file. Use `Get-Item FILE` and `Get-FileHash FILE -Algorithm SHA256` in PowerShell or `wc -c FILE` and `sha256sum FILE` on Linux. Stop on any mismatch or failed verification. Extract the whole archive. Creator kits include [START.md](START.md) and a matching pair in `apps`. Keep them together. Dev has no automatic installer or updater.

To return to a build, save its tag, manifest and bundle. Look up `dev-<full-commit>-<publisher-run>-<publisher-attempt>` in Releases and repeat verification. The publisher keeps prior releases. GitHub links can change or disappear. Use the signed release and asset IDs and digests to identify exact files, and keep a local copy you can verify.

## Open Nethercore AX Console on Windows

1. In File Explorer, double-click `ax-console.exe`. Under **Local cartridges**, choose **Open cartridge...** and pick a local `.axrom`. You can also drag one ROM onto the executable. Use the mouse or Up/Down and Enter. Cancel leaves the launcher open.
2. Press **Enter** on **Play locally** to go straight into the game. Console starts with the smallest group the game supports. For couch play, choose **Change players on this PC** if available. The game decides whether to split the screen. **Advanced → Match settings** lets you choose a specific mode, teams, seed and game options.
3. [Controls](docs/console.md#local-controls-on-windows) work as soon as the game has focus. Release any held buttons first. In Pickup, use Space for player 1 and right mouse for player 2. In Pulse, use WASD, arrows, Space and E for player 1 and a standard gamepad for player 2. **F1** opens shortcuts and controls while play continues. Use **Ctrl+F1** if the game uses F1. Outside the menu, **F5** restarts with the same setup and **Esc** returns to the launcher. Close the launcher to quit.

To [play with friends](docs/peer-input.md#private-playtests), check the seats and choose **Play with friends**. Pick **Host over the Internet** for remote friends or **Host on the same network** for local play. Only share with trusted testers. They can retain the game. Share your exact Dev tag so everyone can get the same Windows Console. Playing across Windows and Linux requires a separately [matched Console release](docs/peer-input.md#matched-console-releases).

For [testing multiple windows on one PC](docs/peer-input.md#host-and-join-on-windows-260), select a multiplayer group, then open **Advanced**. Adjust **Network seats** for three or more players and choose **Test in … windows on this PC**. In each new Console, open the same ROM and choose **Join**.

**My games** lists each playable build once. Invited guests can keep a copy or play once. Open **Fix or remove** to retry a game or choose **Clean up all stale shortcuts** to forget stale entries across pages. Forgetting a local game leaves the original in place. See [the library](docs/console.md#my-games-on-windows) for storage details. Reset reopens the selected cartridge and checks its contents. If you replaced or moved the file, open it again from the menu. Choose **Local progress** to [swap player profiles or carry a save to a new build](docs/console.md#local-progress-on-windows). Reset and return finish pending writes. Only the game decides when to save. For scripts, [wait for Console and check its exit code](docs/console.md#wait-for-console-on-windows). Contributors can [verify the two applications](docs/console.md#check-the-distribution) separately.

## Change a material in Workshop on Windows

The public player download includes only Console. Keep matching copies of `ax-devkit.exe` and `ax-console.exe` together in a separate trusted folder.

Open PowerShell in a fresh, writable project parent folder. Set `$devkit` to the full path of `ax-devkit.exe` and open [Workshop](docs/console.md#export-from-workshop-on-windows).

```powershell
$devkit = 'C:\AX\ax-devkit.exe'
Start-Process $devkit -WorkingDirectory $PWD.Path
```

1. Choose **Examples**, then **Materials**. The example is read-only. Run **Check**.
2. Choose **Duplicate**, enter `palette` for a new folder and press **Enter**.
3. Open **Scene**, select `west` and set `material` to `red`.
4. Choose **Save** and reopen `palette`. `west` is red and `east` stays blue.

Before using **Duplicate**, you can [copy from PowerShell](docs/console.md#play-and-copy-staged-examples) instead. Confirm `ExitCode` is `0`, open `palette` in Workshop and continue at step 3.

```powershell
$copy = Start-Process $devkit -WorkingDirectory $PWD.Path -ArgumentList 'copy materials palette' -Wait -PassThru
$copy.ExitCode
```

After saving either copy, check it from the same PowerShell session with `colors` as a fresh output folder.

```powershell
$check = Start-Process $devkit -WorkingDirectory $PWD.Path -ArgumentList 'check palette colors' -Wait -PassThru
$check.ExitCode
```

Confirm `ExitCode` is `0` and `colors/receipt/report.json` contains both RGB24 scores, `16711680` for red and `255` for blue.

## License

The AX code is available under [MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE), at your option.

Shader Studio adapts [Car Concept](https://github.com/KhronosGroup/glTF-Sample-Assets/tree/44b6f9bdb08a5b16e92b91857ec3c87de9401dfa/Models/CarConcept) by Eric Chadwick, Darmstadt Graphics Group GmbH, 2024, under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). The adaptation changes geometry, textures, paint and staging. The [project][studio-code] includes the credits and conversion notes.

[tested-kit]: https://github.com/nethercore-systems/nethercore-ax/releases/tag/dev-c84bd723d20981d494fb060f2473a00ef0c1f8f0-52514278733-1
[showcase]: https://github.com/nethercore-systems/nethercore-ax/releases/tag/showcase-c84bd723d209
[studio-film]: https://github.com/nethercore-systems/nethercore-ax/releases/download/showcase-c84bd723d209/AX-Shader-Studio.mp4
[studio-rom]: https://github.com/nethercore-systems/nethercore-ax/releases/download/showcase-c84bd723d209/AX-Shader-Studio.axrom
[studio-code]: https://github.com/nethercore-systems/nethercore-ax/releases/download/showcase-c84bd723d209/AX-Shader-Studio.zip
[sugar-film]: https://github.com/nethercore-systems/nethercore-ax/releases/download/showcase-c84bd723d209/Sugar-Shift.mp4
[sugar-rom]: https://github.com/nethercore-systems/nethercore-ax/releases/download/showcase-c84bd723d209/Sugar-Shift.axrom
[sugar-code]: https://github.com/nethercore-systems/nethercore-ax/releases/download/showcase-c84bd723d209/Sugar-Shift.zip
[freight-rom]: https://github.com/nethercore-systems/nethercore-ax/releases/download/showcase-c84bd723d209/Night-Freight.axrom
[freight-code]: https://github.com/nethercore-systems/nethercore-ax/releases/download/showcase-c84bd723d209/AX-Night-Freight.zip
