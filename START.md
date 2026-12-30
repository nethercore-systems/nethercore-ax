# Start with Nethercore AX Dev

Check the archive against a trusted publication before running downloaded programs. Extract the whole kit to a trusted folder. Keep DevKit and Console together in `apps`. Each Dev build may change the game format or behavior. Keep the exact pair you used for a project or recording.

**Windows and Linux cannot play together in this Dev release.** Everyone needs the same Console executable from the host’s exact Dev tag. On Windows, friends can use the player ZIP without DevKit. It contains the same `ax-console.exe` as the Windows kit. For scripted Linux sessions, use that tag’s Linux Console on every computer.

Hosting on Windows? Open the [AX release](https://github.com/nethercore-systems/nethercore-ax/releases) you downloaded. Copy the full tag starting with `dev-` beside the tag icon. Send it separately from **Copy private invite**. The game’s build label identifies the cartridge. After pasting the invite, a friend can choose **Paste host’s Dev tag** to open the matching Console for this session.

## Run your first game

Open a terminal in the extracted folder. The commands below add `apps` to this terminal's search path and make a separate work folder alongside the kit. Choose a new name if `ax-work` already exists. Use a local drive with hard links.

**Windows x86-64** · PowerShell

```powershell
$env:Path = "$(Resolve-Path .\apps);$env:Path"
New-Item -ItemType Directory -Path ..\ax-work -ErrorAction Stop
Set-Location ..\ax-work
ax-devkit examples | Out-Host
ax-devkit try queries sensor | Out-Host
```

**Linux x86-64** · Bash

We tested the published `c84bd723` kit on Ubuntu 24.04. Both Linux programs require glibc 2.39 or newer. Builds from source on other hosts may have different requirements.

```sh
export PATH="$PWD/apps:$PATH"
mkdir ../ax-work && cd ../ax-work
ax-devkit examples
ax-devkit try queries sensor
```

Queries runs without a display, sound device or controller. In `sensor/receipt/report.json` look for 14 forward ticks and scores of 126 and 3. The editable game is in `sensor`. Run `ax-devkit test sensor` to check it again. In PowerShell append `| Out-Host` to wait for a command to finish and check `$LASTEXITCODE` before continuing.

## Make a change

- [Change the Pickup reward](docs/first-duel.md). Start with `ax-devkit copy pickup race` and `ax-devkit test race`. Edit `race/main.luau` and `race/tests.json` in your copy. On Windows, `ax-devkit try pickup original` plays the round in a window.
- [Qualify load-time recipes](docs/texture-generation.md#qualify-load-time-recipes). Start with `ax-devkit copy winch game`. Use the helpers in [authoring/textures](authoring/textures). The final image check needs Vulkan.
- [Check a picture](docs/console.md#compare-frames). Copy the entire [Frames project](examples/frames) to a fresh folder named `Game` in your work folder. Follow the guide to select a Vulkan profile.
- [Read the Game API](docs/luau-reference.md). The [definitions](docs/ax-game.d.luau) also come from `ax-devkit types`. The optional Luau analyzer is separate.

The guides also cover the source repository. The opening Cargo check in the texture guide, tests, contributor tools and links to source files outside this kit require a checkout. The built-in examples come from DevKit itself.

## Identify this build

Run `ax-console --version` and `ax-devkit --version`. Match the two SHA-256 values with `SHA256SUMS` at the top of the kit. Its first line gives the full source revision. The list covers the contents of the extracted kit.
