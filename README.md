# Nethercore AX

[![CI](https://github.com/nethercore-systems/nethercore-ax/actions/workflows/check.yml/badge.svg?branch=main)](https://github.com/nethercore-systems/nethercore-ax/actions/workflows/check.yml)
[![License: MIT or Apache 2.0](https://img.shields.io/badge/license-MIT%20or%20Apache%202.0-blue)](#license)

Nethercore AX is a virtual console in early development for small, competitive 3D multiplayer games. Think Quake III Arena for movement and timing, Dreamcast for scale. [Find the latest Dev kit or Windows Console](#dev-downloads) or [download a Windows Console prerelease](https://github.com/nethercore-systems/nethercore-ax/releases) for trusted playtests.

AX specifies the machine, not how you build your game. Your Luau code owns movement, entities and rules; there’s no required scene graph or ECS. The host is designed to rewind and replay simulation ticks when input arrives late, without game-specific save and restore code. The target is 120 ticks per second for up to 16 players, not a qualified performance claim.

A finished cartridge has a hard **16 MiB** limit after compression; **1–8 MiB** is the aim for ordinary arcade games. Source projects have no AX size cap. The [development exporter](docs/adr/0004-cartridge-budget-and-export.md#export-a-script-project) packages a Luau entry, its declarations and assets.

**Playing?** Open a trusted `.axrom` in [Nethercore AX Console for Windows](#open-nethercore-ax-console-on-windows). That’s the only game file you need.

**Invited to a [private playtest](docs/peer-input.md#private-playtests)?** Open the matching Windows Console and select **Join playtest**. Paste the private invitation, verify the host and review the build before accepting. Console can receive the game directly from the host or reuse a matching local copy.

**Making a game?** With DevKit and the matching Console, [list examples, play the Windows pickup round and change its score](docs/console.md#play-and-copy-staged-examples). No checkout or build tools needed. Open a project or copy an example in [Workshop](docs/console.md#export-from-workshop-on-windows). Run [`ax-devkit validate` on a saved project](docs/luau-reference.md#game-editor-setup) for diagnostics or use `ax-devkit types` for Game signatures and examples. You can also [edit a project by script](docs/console.md#edit-the-source-without-a-window) and bake procedural textures. Try [brickwork with a painted stripe](docs/texture-generation.md#lay-a-running-bond) or [pitted concrete](docs/texture-generation.md#pour-concrete) on the cranes in Winch. The public playtest download includes only Console.

[Change a sprite and text palette](docs/canvas-shaders.md) in a copy of Riders, then run the exported effect in Console.

[Grade the scene and pixelate the display](docs/screen-shaders.md) in Flight with Screen shaders.

[Paint an imported model and shade its lights](docs/surface-shaders.md) on the moving cranes in Winch.

[Luau author reference](docs/luau-reference.md) · [Editor completion](docs/luau-reference.md#game-editor-setup) · [Machine specification](docs/machine.md) · [Design philosophy](docs/design-philosophy.md) · [Development roadmap](https://github.com/orgs/nethercore-systems/projects/1/views/1) · [Contributing](CONTRIBUTING.md) · [Local contributor preflight](CONTRIBUTING.md#fresh-checkout) · [Security](SECURITY.md)

[Change Pickup’s reward and replay an exported ROM](docs/first-duel.md) without a window, or [watch a recorded match with sound](docs/console.md#watch-a-recording).

## Dev downloads

Open [official AX releases](https://github.com/nethercore-systems/nethercore-ax/releases) and choose the newest **Dev** prerelease. Downloads are public and need no account. Dev follows a recent passing `main`. Breaking changes are expected. For an invitation, use the host's exact build. A matching commit alone does not guarantee a matching build.

| Goal | Asset |
| --- | --- |
| Play on Windows x86-64 | `ax-console-windows-x86_64.zip` |
| Create on Windows x86-64 | `ax-dev-windows-x86_64.zip` |
| Create on Linux x86-64 | `ax-dev-linux-x86_64.tar.gz` |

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

To [play with friends](docs/peer-input.md#private-playtests), check the seats and choose **Play with friends**. Pick **Host over the Internet** for remote friends or **Host on the same network** for local play. Only share with trusted testers. They can retain the game. Extract the same Console release on every computer. Keep the [pair file](docs/peer-input.md#matched-console-releases) beside the executable when playing across Windows and Linux.

For [testing multiple windows on one PC](docs/peer-input.md#host-and-join-on-windows-260), select a multiplayer group, then open **Advanced**. Adjust **Network seats** for three or more players and choose **Test in … windows on this PC**. In each new Console, open the same ROM and choose **Join**.

**My games** lists each playable build once. Invited guests can keep a copy or play once. Use **Fix or remove** to retry unavailable games or **Remove games** to clean up the list. Forgetting a local game leaves the original in place. See [the library](docs/console.md#my-games-on-windows) for storage details. Reset reopens the selected cartridge and checks its contents. If you replaced or moved the file, open it again from the menu. Choose **Local progress** to [swap player profiles or carry a save to a new build](docs/console.md#local-progress-on-windows). Reset and return finish pending writes. Only the game decides when to save. For scripts, [wait for Console and check its exit code](docs/console.md#wait-for-console-on-windows). Contributors can [verify the two applications](docs/console.md#check-the-distribution) separately.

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

[MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE), at your option.
