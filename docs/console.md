# Console: run a cartridge without devices

By default, `ax-console run` runs an exported Game with local seats, silent audio and no editor, graphics, audio device, controllers or service. It requires `init`, `update` and `draw`, calls `init` once and never draws. It returns the first confirmed `ax.finish_match` outcome, if any, and continues to the requested tick count.

For a script-only obstacle sensor, see [Game lane queries](collision-queries.md). The example uses the same two-seat session and one-button schema as the duel below.

## Comparing builds and receipts (#338)

ADR 0028 permits same-executable reproduction only. Keep the source ROM and ordered samples, not a VM image. For an upgrade run the same old ROM, session, schema and samples through each Console separately. Archive both complete receipts, the [linked compiler/VM inventory](core-vm.md#reproduce-the-linked-luau-inventory-334) (lock checksums, target, features, flags, vector width, O0/debug 1, type info/coverage off), [qualified semantics and budgets](core-vm.md) and the #335 production trace and fault controls. Compare these observations separately from admission. No upgrade or cross-host admission follows from equal traces.

| Evidence or change | Decision |
| --- | --- |
| Missing executable, source/rules, ROM, format/contract, ordered actions, session, samples or required settings | Unknown provenance; refuse reproduction, not a divergent tick. |
| Exact Console, inputs, context and settings | Compare confirmed observations and work, not elapsed time. Peer setup still compares the complete local offer including build, seats and session. |
| Rebuild with unchanged behavior | Refresh build evidence only. Even identical source or readable bytecode does not authorize mixed builds. |
| Numeric, RNG, iteration, fault, work, source or API semantics may differ | Reject mixing unless the owner approves a new simulation/replay identity. Additive APIs need a minimum supporting revision; incompatible semantics need a new contract or refusal. |
| Envelope, recording, sample or wire interpretation changes | Version only the affected format; reject unsupported versions. Compiled module policy remains with #217. Never transfer snapshots between instances. |

## Check an official Dev build

From a trusted DevKit on x86-64 Windows or Linux, run `ax-devkit builds check` to find the most recently published Dev prerelease. To request a retained build, copy its full tag from [AX Releases](https://github.com/nethercore-systems/nethercore-ax/releases).

```text
ax-devkit builds check --json
ax-devkit builds check --exact dev-737037064609a1f19b0227920b5237d1f3d12b84-52454817114-1 --json
```

This explicit command reads public GitHub release metadata without credentials. It verifies the signed `dev.json` against the AX publisher on `main` and checks the three published archive records. A successful JSON result has `status` set to `metadata_verified` and identifies the build, revision, release, target, kit size, SHA-256 and URL, and both application digests. It downloads no programs, checks no local files and changes no installation. Verify the [actual download](https://github.com/nethercore-systems/nethercore-ax#dev-downloads) separately. Keep your current kit for existing projects and replays.

Failure returns a nonzero exit code and, with `--json`, a single object on stdout with `status` set to `error`, a `reason` code and a `message`. An incomplete list or a tie for newest cannot select a build. Retry later or use `--exact` to check just the requested tag. A missing or unverified build never selects another release. Ordinary play and project checks stay offline.

### Stage a creator kit and list local builds

Use `ax-devkit builds install` to download and stage the newest verified kit for this host. Pass the same full tag to request an exact release. **Installation only stages files.** It never opens a program, changes the default, modifies a project or replaces your running copy.

```text
ax-devkit builds install --exact dev-737037064609a1f19b0227920b5237d1f3d12b84-52454817114-1 --json
ax-devkit builds list --json
```

Each full tag has a separate folder under `%LOCALAPPDATA%\Nethercore\AX\Builds` on Windows or `$XDG_DATA_HOME/Nethercore/AX/Builds` on Linux. Linux uses `$HOME/.local/share` when the data home is unset or relative. The `kit` folder contains `START.md`, the tools in `apps`, and the matching guides, examples and notices. Keep the original archive and release records beside `kit` for offline checks. Work on copies of examples outside this folder.

An install result with `status` set to `staged` includes `build`, `target`, the kit `path`, both application paths (`console` and `devkit`) and `reused`. With `--exact`, a healthy copy is verified and reused offline. Without it, DevKit must first confirm the newest release online. It checks the archive length and SHA-256 before decoding, then checks the application pair and the full file list against that release. Allow space for the download and unpacked files. Only a complete kit becomes visible. Retry an interrupted download or a busy install after the other operation ends.

`builds list` always runs offline. It rechecks the stored attestation, archive and unpacked kit for each tag. The JSON result has `status` set to `listed`, the `store` path and a `builds` array. Each entry has `state` set to `staged` or `invalid`. Invalid entries include a path and reason. DevKit leaves changed or occupied folders alone. Preserve any work there before moving the affected tag folder out of the store and retrying that exact tag.

### Use an installed DevKit

Run these offline commands from your trusted DevKit. Replace `DEV_TAG` with a full staged tag from `builds list`. Selecting a build affects only `builds run`. Opening a portable DevKit or running an ordinary command still uses that copy.

```text
ax-devkit builds select DEV_TAG
ax-devkit builds run -- --version
ax-devkit builds run --
ax-devkit builds pin "My Project" DEV_TAG
ax-devkit builds run --project "My Project" -- test "My Project"
ax-devkit builds run --exact DEV_TAG -- validate "My Project" --json
```

With no choice, `run` uses the default. With `--project` it requires that directory's pin. With `--exact` it uses just that tag once. Each run rechecks the entire kit before starting it. Missing, damaged or unverified choices stop the run. Use only one choice and always include `--`. An empty command opens Workshop. Otherwise the selected DevKit receives your command, working directory and streams, and its exit code is returned. Put a command's `--json` after the separator. The project option chooses the tools only, so pass the project to the command as usual.

`builds revert` swaps the default with the previous build after checking it. Selecting the same tag again keeps that history. Pins are independent of the default. Use `builds unpin "My Project"` to release one, or use its exact listed absolute path after a move. DevKit records resolved local directories in the per-user store without editing projects. `builds list --json` includes `default`, `previous` and `pins`, even when a referenced kit is missing. Selection changes accept `--json` and report the build, path and whether anything changed. A failed change preserves the prior selection. Keep the private `selection.json` file intact (256 KiB maximum).

Use `builds remove DEV_TAG` to remove one verified, unused kit. Release any pins first. The default, previous build, running manager and kits held by `builds run` are protected. You can change choices during a run. Wait for every managed run to finish before removing its kit. Close directly started programs and children of interrupted managers yourself, since only a live manager holds the kit for its child. Unexpected files stop removal. If a disk error interrupts cleanup after the kit leaves the list, check the reported `.removing-` folder in the store.

## Play and copy staged examples

For a Dev kit, start with [START.md](../START.md) in the extracted folder. Keep both programs in `apps`. The examples listed by DevKit are embedded. Follow the commands in your writable copy if a source link in this guide points into the repository. The kit also includes [Frames](../examples/frames) and the [texture helpers](../authoring/textures).

On Windows, open DevKit and choose **Examples** in Workshop. Select **Scenes** to place objects, **Materials** to change one instance, **Local play** for Pickup, **3D room** for split views, **3D race** for a shared camera or **Articulated models** for animation. Browse the source tabs in the read-only example. Choose **Run** or **Check**, whichever appears. To edit, choose **Duplicate**, enter a fresh folder name and press Enter. [Save and export your copy](#export-from-workshop-on-windows).

Run `ax-devkit --help` or `ax-console --help` for an offline walkthrough. Each tool’s `--version` prints its own executable SHA-256, Luau runtime and tick rate. The Console hash matches `identity.player_sha256` in a run receipt.

`ax-devkit examples` lists built-in projects and controls. Only those names work with `copy` and `try`. If your kit includes separate projects such as `tide` or `fleet` beside the tools, copy the whole folder containing `ax.toml` to a new writable folder named `work`. From its parent, with the paired tools on PATH, run `ax-devkit check work out` using a fresh output name. Edit the copy and run `ax-devkit test work` to check its scenarios.

For a longer Windows playtest, open `ax-console game.axrom`, select **Play locally**. The launcher has no CLI tick limit. Two Consoles using [Host and Join](peer-input.md#host-and-join-on-windows-260) with live controls and Delay tick off can also keep playing until they leave. DevKit `play` lasts 3,600 ticks (30 seconds at 120 Hz). A live `window --split-kbm` accepts up to 4,096 ticks. Scripted runs and project tests accept up to 65,535 ticks (9 minutes 6 seconds). Windows live play uses the cartridge’s [declared actions and local seats](#local-controls-on-windows).

Open PowerShell in a private, writable Windows folder containing `ax-devkit.exe` and `ax-console.exe` from the same trusted build. Keep the installation separate from untrusted projects. Use a stable local filesystem with hard links. DevKit carries the example sources; no checkout, network, Cargo, Python or session setup is needed. For `copy` and Workshop **Duplicate**, choose a new folder in the current directory: 1–128 ASCII letters, digits, dots, hyphens or underscores. Start with a letter or digit, avoid reserved device names and don’t end with a dot. In Workshop, use Backspace to correct a refused name, Enter to retry or Escape to cancel. Both applications are GUI executables; wait explicitly and check the exit code before continuing.

```powershell
Start-Process .\ax-devkit.exe -ArgumentList 'examples' -Wait -PassThru
Start-Process .\ax-devkit.exe -ArgumentList 'try pickup original' -Wait -PassThru
Start-Process .\ax-devkit.exe -ArgumentList 'copy pickup mine' -Wait -PassThru
Move-Item mine moved
```

`try` copies, builds and runs the project. For the 30-second [race](#race-for-one-pickup), focus the window with the pointer inside and both controls up. Hold Space or the right mouse button to win one point. Release both, press together, then release to restart. For a nonvisual CPU example, use `try queries sensor` as the argument list. Look for scores 126 and 3 after 14 neutral ticks in `sensor/receipt/report.json`.

The editable project includes `ax.toml`, [round.luau](../examples/pickup/round.luau) as `main.luau`, `mesh.json` and an optional [session.json](../examples/pickup/session.json) for scripted runs. Without that file, DevKit validation, check, play, tests and Workshop previews use the first smallest layout in ROM order, seed 0, empty saves and the cartridge's default parameters. DevKit stages the settings only in the run folder. An invalid file still fails. Keep the example's session to reproduce its specific seed and teams. Ordinary Console Play chooses a fresh seed.

For [editor completion and diagnostics](luau-reference.md#game-editor-setup), get the matching Game definitions with `ax-devkit types`. In your editor change `local reward = 1` to `local reward = 2` in `moved/main.luau`, save and run the following commands.

```powershell
Start-Process .\ax-devkit.exe -ArgumentList 'play moved edited' -Wait -PassThru
```

Win again: the winner now gets two. Try `local reward = )` and repeat with `play moved retry`. Expect `main.luau:2:` and no launch. Restore `2`, save and repeat the same command. The original and previous runs stay intact. Existing destinations are refused, even empty folders. After a disk or Console failure, keep any partial folder for diagnosis and choose a fresh name.

Try [`ax-devkit validate moved`](luau-reference.md#game-editor-setup) before launching. It can diagnose independent broken assets and Luau mistakes together, even in a branch that the opening ticks never reach. Supply `--luau-lsp` with a trusted executable path to include static type checking.

`play` builds `game.axrom` and stages the project's session in the new directory, then runs the sibling Console there. The standalone equivalent is `ax-console.exe window game.axrom --session session.json --ticks 3600 --split-kbm --out receipt`. `check` uses `run` with `--ticks 14 --neutral --check-draw` to exercise the first screen without a GPU or input devices. Neither activates project tools. Check `receipt/report.json` for the Console and ROM SHA-256. For export alone use `ax-devkit export moved my.axrom` (replaces that ROM on success). In cmd.exe use `start "" /b /wait ".\ax-devkit.exe" export moved my.axrom > build.txt 2> build.err` and check `echo %ERRORLEVEL%` on the next line.

DevKit launches carry a private build tag checked before Game admission. This catches mixed installations, not tampering. If Console rejects the launch without a receipt, replace both applications from one trusted build and retry in a fresh folder. Independently rebuilt copies can differ even at the same revision.

For a Game error, look for a line like
`drive.luau:12: update tick 4: drive vector must be finite` in the DevKit
output. The file and one-based line refer to the sources used for that
build, including imported modules. During rollback the tick is the update
that failed. Load and init run before tick 0. Local developer receipts can
contain the linked Game line and a short, single-line cause. Keep assertion
text free of private information. Standalone numeric ratios like `HP 25/100`
stay visible. Other slash-containing messages are withheld and long
messages marked `[truncated]`. The map stays in DevKit. Standalone Console
keeps the fault code, phase and available tick without guest text.

If a game stops in the Windows launcher, **Game stopped** shows the reason,
where the game stopped and short fingerprints for Console and the cartridge.
Ticks start at zero. **Initial frame** means the game was drawing before its
first update. Choose **Copy details** or press **F4** to pass the report to
the author. **Back to My games** or **Esc** lets you retry or pick a different
cartridge. Authors can reproduce the stop on the matching project in DevKit
to see the source location.

Contributors: [verify a fresh installation](#check-the-distribution) without copying a release directory. For the independent score and pixel checks see [Race for one pickup](#race-for-one-pickup).

## Export from Workshop on Windows

1. Open DevKit from a private writable folder. Drop the project folder or `ax.toml` on the window. For an editable example, open **Examples**, choose **Local play** (Pickup), then **Duplicate**. Enter a new folder name. Tab and Shift+Tab move between actions; Enter activates one.
2. In **Scene**, save changes first. For a Luau edit, save `main.luau` in your IDE and reopen **Source** to read it. Workshop keeps the saved snapshot on the host and shows a page at a time. **Check** runs the saved project for 14 ticks with neutral inputs. **Run saved** launches a separate Console. Both prepare the game in the background. Choose **Cancel** or press Escape during preparation. A large conversion can finish before cancellation takes effect. Once Console starts, use **Stop** before exporting.
3. Choose **Export** in **Scene** or **Assets**. Wait for any asset refresh to finish or cancel it. Enter a file name such as `race.axrom` in DevKit’s working folder (the same name rules as Duplicate, including the extension in the 128 bytes). Press Enter. If the file exists, check the full name and choose **Replace**. Escape cancels before publication. A completed replacement cannot be undone.
4. Check the byte count and compiler report. Only a successful export publishes a ROM. On failure, correct the reported source or choose another destination and retry. For a changed `ax.toml`, reopen the project first. No session or project files are bundled beside the ROM.
5. Move only `race.axrom` to the player. Open it with Console and choose **Play locally** or customize **Advanced → Match settings**. For Pickup, export an untouched copy, then change `local reward = 1` to `local reward = 2` in the duplicate and export under a second name. Compare the winner’s points in both ROMs with the same session and controls.

During **Refresh** and **Export**, Workshop keeps the last good preview while it prepares one model at a time for display. It rechecks the saved sources in the background after the last model. Drives without reliable file versions need a second read. You can cancel until the final swap and keep your previous preview and ROM. If you edit files outside Workshop during an import, refresh again. An external save can still race the final check.

In `[scene.fields]` in `ax.toml`, use `amount = "number"` for a number without range limits. To constrain it, supply **both** bounds, as in `amount = { type = "number", min = 1, max = 40 }`. Both must be finite and `min` must be less than or equal to `max`. Records can use either endpoint. In this example a value of 1 passes and 0 fails.

## Give a game a title

Put `title = "Dusk ROAD"` at the top of `ax.toml`, before any table. Use one nonblank line. Reopen the project after editing the file outside Workshop. Save and export as usual. Drop the ROM into Workshop to see the title with the filename. Run `ax-devkit inspect rom game.axrom` to see the full UTF-8 title.

The Console shows the title on selection and in **My games**, even after you open the file under another name. It uses the filename when the title is absent. The launcher displays up to 49 characters with its built-in font. The title has no role in choosing modes, seats or saves. Changing it changes the exported bytes, so use the new ROM on all peers and make fresh recordings. Renaming the same file keeps its identity.

### My games on Windows

Use the wheel or Up and Down to scroll through games and bindings. Enter selects and Esc goes back. On the first Windows gamepad, use the D-pad up or down, A to select and B to go back. Release held buttons before choosing a new binding. The launcher fits more rows as the window grows and respects display scaling.

Console remembers a local game when you leave or reset it after its first frame appears, even if it stops with an error later. If startup fails before that frame or the file changes during play, Console keeps the previous entry. Hosting still requires confirmed play. Console stores the title, full digest and path under `%LOCALAPPDATA%\Nethercore\AX\Library`. Playing the same bytes under another name keeps one entry. Different builds with the same title show **Build** and the first 12 digits of their SHA-256. Console checks the full digest when reusing a download. Invitations, player names, session settings and saves stay out of this folder.

**My games** shows remembered games immediately while Console checks their files in the background. Choose one at any time. Console validates the full cartridge when you open it and checks for a changed file before hosting. Choose **Fix or remove** to review missing, unreadable, unsupported, invalid or changed files. For an unreadable game, check file access or free memory and choose **Retry**. A legacy cartridge without a control layout needs a new export. Use **Open cartridge** and play a matching copy to repair a missing entry. If you replaced a local file with a newer export, choose **Retry** and play it to remember the new build.

Choose **Remove games** or **Fix or remove**. When the background check finishes, **Clean up all stale shortcuts** shows how many entries across all pages point to missing games or to changed or invalid local files. Choose **Forget shortcuts** to confirm. Console rechecks each candidate and keeps repaired games. It leaves game files, downloads and saves alone. If a shortcut could not be removed, check file access and try again. Reopen Console to refresh changes from another window.

To manage one build, select its row. **Forget game** keeps the original file. **Delete game** removes only that Console-managed download after confirmation. Neither action deletes your saves. You stay in the list to manage the next game. Choose **Done** or press **Esc** to return to **My games**.

An invited player can choose **Play once** or **Save to library and play**. To repair a download, play another exact copy or rejoin the host and save it again. If a locked download prevents repair, the good copy still plays. Console warns you and keeps the original entry.

### Testing with saves

In a project's optional `session.json`, use one entry in `starting_saves` for each seat. Use `null` for no save, `""` for a saved empty string or standard padded Base64 for up to 65,536 bytes. The game reads the decoded bytes in `ax.session().starting_saves`. A project without this file starts with empty slots.

For example, in a fresh [Pickup](first-duel.md) project, set `"starting_saves": ["MTQ=", null]`. Seat one loads the two bytes `14`, meaning format 1 and four prior wins. Run `ax-devkit test race --scenario late`. The original check should report 4 instead of 0 for `streak.1` at tick 0. Restore `[null, null]` to run the original scenario.

Scripted runs and previews leave local profiles alone. An `.axr` recording includes the entire starting session, so replay works without the project or any profiles. Use synthetic saves for recordings you intend to share. Invites and room settings cannot supply test saves for players.

### Local progress on Windows

Open the ROM in Console and choose **Play locally**. P1 starts with profile 1, P2 with profile 2, and so on. To change seats, open **Local progress**, choose a player, then **Change profile or swap players**. Console remembers the assignments for this build. Changing a controller or name leaves progress alone. **Restore default assignments** puts the profiles back in order.

For a quick test, [export Pickup](first-duel.md#3-move-the-rom-and-replay-the-late-release), win a round and press F5. The score resets and the winner keeps a mark below it. Return to setup, swap profiles and play again. The mark should follow the winner. Only the game can request a save or clear during play. F5 and return finish pending writes. Playing a custom session locally, running a preview or watching a replay leaves local saves alone.

**Play with friends** in the standalone Console shares each local player’s entire save for this game with everyone in the room, even when the host uses custom match settings. Only accept invites from people you trust. **Play once** skips adding the game to your library. It still loads and saves progress.

Console assigns your local profiles to your seats in ascending order. If your seats are P2 and P4, they use the first and second profiles in your local order. A friend can take P1 on another PC without touching either profile. After a correction, only confirmed requests reach the owning PC. Rejoining starts a fresh match with the latest saved progress.

Moving or renaming the same ROM keeps its saves. A different build starts fresh. To transfer progress, check that the game supports the older format. Select the destination profile, choose **Copy progress from another build**, verify the source build ID and confirm. This replaces the destination with the same profile’s data from that build. The source stays intact. **Clear progress for this build** removes just the selected profile’s progress after confirmation.

Check F1 or the message on return if saving stops. Close other copies of the game, check disk space and folder access, then reopen. A damaged profile or a failed write stops saving for everyone in that local session. Console keeps each last successful write and refuses stale changes. To back up or recover, close Console first. Keep a copy of `%LOCALAPPDATA%\Nethercore\AX\Progress`. Files use the full ROM SHA-256 followed by a dot and the profile number. Number 0 stores assignments. Restore a damaged record from the matching backup or move it aside to start fresh. Leave lock files alone.

### Starting from one cartridge

Choose a game in **My games** or open its `.axrom`. Console starts with the smallest group that can play on this PC. If all matches need friends, it selects the smallest online group. Press **Enter** on **Play locally** to start. If the group needs more than one Console, choose **Play with friends** and check **Network seats**. The game may show its own menu or begin play immediately.

For couch play, **Change players on this PC** lists the sizes you can play locally. Selecting a size picks the first eligible layout in cartridge order. Choosing your current local size preserves your match settings. From an online-only mode you can switch to a local mode with the same number of players. Use **Controls** to check local assignments.

To set up a specific match, open **Advanced → Match settings**. Choose **Mode**, then **Players**. Options with a single choice are fixed. In **Team assignments**, select two players to swap their teams without changing team sizes. Each fresh selection gets a new seed. You can set it to any number from 0 to 65535. **F5** restarts with the same settings.

Open **Game parameters** to change a starting value. **Add by name** works with games that document a setting without declaring a default. Type or paste its exact name, then an integer. **Ctrl+V** replaces the focused value. For Pickup, try `spawn_distance` set to 20 and compare the shorter race. Console can check the name and integer format. Only the game knows which values make sense. Restore a default or remove a custom key from its edit page. Use **Back** to return to **Play locally** with the changes applied. In a private playtest, the host supplies the settings and guests can review them before accepting.

If your game needs parameters, put its ordinary starting values in `ax.toml` before the first table. For example, Pickup declares `default_params = { spawn_distance = 60 }`. An equivalent `[default_params]` table works too. Use up to 32 parameter IDs with signed 32-bit integer values. A custom session in **Advanced**, a scripted run or a replay can override individual keys, including setting one to zero. The merged set must fit the same 32 keys. Inspect the export with `ax-devkit inspect rom game.axrom` to see its defaults. Only these declared values ship. A test session beside the ROM is never loaded automatically.

## Inspect a moved ROM

Drop a local `.axrom` onto DevKit to inspect it read-only. Back returns to the editor without replacing your project. Dropping another ROM replaces the report, even on failure. Use Previous/Next and Left/Right for longer reports. Preview uses the selected mesh’s imported material when present. See [Blender export and drawing](luau-reference.md#use-a-blender-material). Use Previous mesh or Next mesh to select a complete asset. [Rigid models](luau-reference.md#draw-an-intact-blender-model) show their assembled rest pose. Run Winch to see animated controls. Switching checks the ROM against the inspected bytes before loading the selected mesh. For individual meshes, cycle RGBA layers as base color and step through two poses per skinned clip (start and midpoint for named clips, otherwise start and 0.5 s). Game-selected materials, continuous animation and audio playback are unavailable.

Open in Console checks the file against the inspected bytes and opens a private copy in the matching Console. Select **Play locally** for a local game or [**Play with friends**](peer-input.md#private-playtests) to invite testers. Only the host needs the cartridge. You can play the preview again in this window. To keep a game in **My games** across launches, open and play the original ROM directly in Console. The report covers inspection only. Closing Console does not certify a successful game. Stop closes the separate process and removes its copy.

### Race in 2D and 3D

In Workshop, choose 2D race (`riders`) or 3D race (`flight`) and Run. Alternatively use `ax-devkit copy riders race`, `ax-devkit test race` and `ax-devkit play race first-run` in a writable directory. Repeat with `flight` and fresh directory names. Release both buttons, focus the window with the pointer inside and hold Space or the right mouse button. Restart for a new race. Both riders start at zero. With the supplied session (seed 2, no saves), 180 held ticks reach the gate; seat one wins ties.

Riders and Flight request one shared screen. Room keeps separate cameras. See [local views](#local-views).

Both projects use [one Game](../examples/pickup/riders.luau) and [one atlas](../examples/pickup/riders.png). In `ax.toml`, `[atlases]` maps decimal sprite IDs above 2 to PNG paths such as `17 = "riders.png"` or `17 = "ui/riders.png"`. Use non-interlaced 8-bit RGB or RGBA. AX reads atlas colors as sRGB and [accepts common PNG metadata](render-measurements.md#pickup-import-v1-static-gltf-and-glb-318). AX compresses the atlas block with Zstd. After decoding, a 1,024 × 1,024 sheet needs 4 MiB of RGBA8 pixels plus a 12-byte entry. Use `atlas_block.stored` to see how many bytes the block occupies in the ROM and `atlas_block.decoded` for the unpacked size. glTF material images compress with their mesh. The complete ROM must fit in 16 MiB. Both kinds of image use bounded [import and upload space](render-measurements.md#pickup-import-v1-static-gltf-and-glb-318). Missing sprite IDs and out-of-bounds regions skip that sprite. Bitmap fonts 1 and 2 are separate from sprite IDs. Without an atlas the existing envelopes still apply.

Use `[samples]` for short effects and `[streams]` for longer recordings. The same file can supply both. DevKit packs and inspects these assets. Games can [play QOA samples](luau-reference.md#play-samples-in-update), [stream Opus](luau-reference.md#start-a-soundtrack-in-update) and [check the mix](#check-the-game-mix).

For example, move `riders.png` into `ui` and change the path in the existing `[atlases]` section. A project with a 16-second stereo PCM16 master at 48 kHz could use these sections together in `ax.toml`.

```toml
[atlases]
17 = "ui/riders.png"

[samples]
fire = "audio/fire.wav"
engine = { source = "audio/motor.wav", sample_rate = 24000, mono = true, loop = [0, 24000] }

[streams]
harbour = { source = "audio/port/harbour.wav", usage = "ambience", loop = [0, 768000] }
```

The engine example needs at least one second of audio. By default an effect keeps its rate and channels. Use `sample_rate` (integer, 8,000–48,000 Hz) and `mono = true` to save memory. QOA has no bitrate setting. For a whole loop, inspect first and use `[0, frames]` from that sample’s report. Each sample uses two decoded bytes per frame per channel. An alias can use a different loop without storing its own PCM. See **Assets → Refresh → Saved sizes → Samples** or `ax-devkit inspect rom FILE`.

Atlas, sample, stream and tracker paths start at the project folder. Separate components with `/`. Use 1–32 characters per folder and file stem, starting with a lowercase ASCII letter, then lowercase letters, digits, `_` or `-`. Use lowercase file extensions. No links, device names, empty segments, `.` or `..`. Keep each `[meshes]` or `[models]` source and its sidecars in a distinct direct subfolder. Keep Luau modules at the root. Moving only an atlas or audio asset and updating its path keeps the ROM identical. After export, `ax-devkit inspect rom FILE` shows each stream’s ID, usage, channel count, sample rate, audible frame count and loop, including aliases. Use `frames` as the exclusive end for a full 48 kHz loop. A null stream loop means play once unless Game enables looping.

Workshop reads up to 256 KiB for the manifest and the read-only `main.luau` viewer. Check, Run, Tests, Refresh and Export use the saved Game files under the same linked-source budget as the command line. For effects, music, dialogue and ambience, import [mono or stereo WAVs](adr/0004-cartridge-budget-and-export.md#wav-to-the-same-stream-record-327) from 8 through 48 kHz. Use 8-, 16-, 24- or 32-bit integer PCM or 32-bit float. Workshop checks WAV headers when opening a project or detecting changed recordings. Export reads WAV samples incrementally and converts to PCM16 before encoding. FLAC masters can use 8, 16 or 24 bits at the same rates. A three-minute stereo WAV at 48 kHz uses about 33 MiB at 16 bits, 49 MiB at 24 bits or 66 MiB at 32 bits. Large sources can produce small cartridges. Workshop and the CLI use [available host memory](adr/0004-cartridge-budget-and-export.md#static-gltf-source-221) for import. You can keep editing a scene with large original files. Use **Refresh** after changing assets outside Workshop. Export and playable previews must fit the same 16 MiB cartridge and Console memory budgets.

Workshop reads and validates a project in the background and uploads one model at a time. Choose **Cancel** or press **Esc** while opening to stay in the current project. A failed open leaves your current selection and preview intact. Edits check for changed files. **Save** verifies the artwork in the background before replacing `ax.toml`. During the check, choose **Cancel** or press **Esc** to keep editing. Wait for **Saved.** before reopening the project. If you re-export a mesh or replace a sidecar, choose **Assets → Refresh** before editing again. This keeps your unsaved scene changes. Restore missing files first. A failed import keeps the previous preview and export.

Flight pins motions on two different rigs. Use a unique name like `Rise` to follow Blender key edits. For joint attachments and crossfades, see [the Luau pose examples](luau-reference.md#attach-a-mesh-to-a-joint). Run `ax-devkit test race --scenario tie --capture` on the Flight copy to check all four poses with Vulkan. Swap the first two animations in `kite/mesh.gltf` and repeat. The cyan kite still rises. Now pass `dive` instead of `rise` on the first mesh call. The score still matches and the pose check fails. See [binding a motion](luau-reference.md#bind-a-motion). From a release checkout, `python tools/round_check.py fresh-directory` checks moved ROMs in shared and split layouts.

In PowerShell, put `ax-devkit.exe` and the regular file `game.axrom` in a stable local folder. No project, session or Console is needed:

```powershell
$p = Start-Process .\ax-devkit.exe -ArgumentList 'inspect rom game.axrom' -Wait -PassThru -RedirectStandardOutput view.json -RedirectStandardError view.err
if ($p.ExitCode -eq 0) { Get-Content view.json } else { Get-Content view.err }
```

This reads only the selected file. It prints JSON after structural validation, never opens a project, compiles or runs Luau, activates tools or writes back. On refusal, discard the view, check the error on stderr and retry with a complete export.

For the staged pickup round expect envelope 3, manifest 6, contract 1, `spawn_distance` defaulting to 60, `pickup-duel` with two seats (empty `teams` means unteamed; `[1,1]` means two teams of one), one `move` button and no advisory duration. `actions: null` means the schema is missing and the Console will refuse it; `[]` declares no actions. Reader support does not establish session compatibility, code validity or successful play.

Sizes are in bytes. Compare `packaged` with `final` in the export report. Use `stored` and `decoded` to compare a compressed block with its size after loading. Scene records share a Zstd block. Images and clips belong to their mesh. Tracker costs count each compressed module once. Stream rows include their directory entry and the first use of each indexed Opus payload. Follow `alias` to the owner. Block totals include shared metadata. `resident`, `planned_gpu` and `reader_temporary_peak` show the reader’s reservations. The report omits measured runtime memory, original project sizes and decoded PCM. This CLI has no media previews.

For an intact model, read the two lines under its mesh in the export report. `primitives` counts stored parts. `placements` counts placed groups, including repeated uses of one part. `nodes` counts rigid nodes or skin joints, including sockets. `directory_decoded` is this model’s contribution to the decoded directory. The directory compresses as a single block, so count `models zstd stored` once. `prepared` counts native rigid transforms in memory. For the [actual Luau cost](#load-cost), open a test receipt. If a project exceeds 16 MiB, `ax-devkit test` prints the export breakdown before refusing to play. Workshop Test shows the total and suggested fix.

## Wait for Console on Windows

Console is a GUI executable. A shell prompt can return before the process exits. For a trusted pickup export, put the matching `ax-console.exe`, `game.axrom` and [session.json](../examples/pickup/session.json) together. Choose one form below and use a fresh output name. Wait before reading the receipt. In PowerShell:

```powershell
$p = Start-Process .\ax-console.exe -ArgumentList 'run game.axrom --session session.json --ticks 14 --neutral --out receipt' -Wait -PassThru -RedirectStandardError receipt.err
$p.ExitCode
```

In cmd.exe, read the status on the next line:

```bat
start "" /b /wait ".\ax-console.exe" run game.axrom --session session.json --ticks 14 --neutral --out receipt 2> receipt.err
echo %ERRORLEVEL%
```

Check `receipt/report.json` for initialization, confirmed ticks and ROM hash. An unsupported mode reports `context_mismatch` before initialization. For interactive play use the [window command](#play-and-copy-staged-examples).

## Try the pickup duel

Start in an empty writable folder with a matching DevKit and Console on PATH. In Windows PowerShell, pipe each AX command to `Out-Host` to wait for it. Check `$LASTEXITCODE` before continuing.

```sh
ax-devkit copy pickup race
ax-devkit test race
```

Open `race/main.luau`. This is the [playable round](../examples/pickup/round.luau) with one [move button](luau-reference.md#read-actions-in-update) per seat. With seed 2, each player starts 60 pixels from the pickup. Each pixel takes three held ticks. In `tie` both arrive on tick **179**, counting from zero. Seat one wins **1–0**. In `second` only seat two moves and wins **0–1**.

DevKit prints the test folder. Enter it to run the exported ROM directly. Console only needs the files in this folder. Use a fresh name after `--out` each time.

```sh
ax-console run game.axrom --session session.json --ticks 180 --input-schema schema.json --inputs inputs-0.bin --expect expect-0.json --out tie
ax-console run game.axrom --session session.json --ticks 180 --input-schema schema.json --inputs inputs-0.bin --paced --out paced
ax-console run game.axrom --session session.json --ticks 180 --neutral --out neutral
ax-console run game.axrom --replay case-2.axr --inspect confirmed:179 --watch score.2 --out contact
```

In each of the first three folders, open `report.json`. Look for `forward` 180 and `last_confirmed` 179. The first two show the same 1–0 result. `--paced` runs at 120 ticks per second. With neutral inputs the players stand still and `result` is null. The last command replays `late`, where a release at 179 changes the winner. In `contact/report.json`, `inspection.value` is 1 and the score is 0–1.

To check an input error, copy `schema.json` to `wrong.json` in a test folder. In the copy change `move` to `fire`. Repeat the tie command, substituting `wrong.json` for `schema.json` and `refused` for the output name. Expect exit 2 with `schema_mismatch` at `actions[0].name` before the first tick.

Return to the folder containing `race`. Rename the test folder first if you want to keep it. Follow [Change Pickup’s reward](first-duel.md#2-make-the-test-fail-then-recover) from step 2 to catch a deliberate **2–0** failure, restore the original rule and move just the ROM and recording.

For an independent asset edit, change the tip’s Z in [race/mesh.json](../examples/pickup/mesh.json) from 0.25 to 0.5. From the parent of `race`, run `ax-devkit test race --scenario tie`. In `case-0/report.json`, `identity.mesh` shows a different maximum Z and geometry hash. The mesh ID and score stay the same.

## Read two placements of one pickup

This separate scene example uses [record declarations](../examples/pickup/records.toml) and [Luau rules](../examples/pickup/records.luau) from the repository. With the matching pair on PATH, start at the checkout root in Bash. To edit a scene using only the kit, see [Workshop](#export-from-workshop-on-windows).

```sh
work=$(mktemp -d)
mkdir "$work/records"
cp examples/pickup/records.toml "$work/records/ax.toml"
cp examples/pickup/records.luau "$work/records/main.luau"
cp examples/pickup/mesh.json "$work/records/"
cp examples/pickup/session.json "$work/"
cd "$work"
ax-devkit export records first.axrom
ax-console run first.axrom --session session.json --ticks 4 --neutral --out first
```

`ax.record("lane")` returns an immutable region; its `properties.start` names the `west` marker. Look up either kind by stable ID, not file order. A missing ID or absent scene returns nil. Each record has `id`, `kind`, optional `mesh` ID, `properties` and `world`. The latter holds four XYZ columns: the transformed X, Y and Z axes, then position in metres at indices 10–12. Records and their nested tables are read-only even through aliases. No collision or movement is implied.

Scene records and modes share the [cartridge ID format](adr/0004-cartridge-budget-and-export.md). Use 1–32 ASCII bytes, starting with a lowercase letter and continuing with lowercase letters, digits, underscores or hyphens. For example, use `[scene.records.bank_n]`. Export rejects the uppercase `N` in `bankN` and points to the key in `ax.toml`. When renaming a record, update its parent and property references and Game lookups to match. Developer-defined property names have separate rules.

The Luau runners collect 25 and 10 on tick 0. In `records/ax.toml`, change only `west` to `amount = 40` and `translation = [1, 1, 3]`. Repeat the export and run with `second.axrom` and `--out second`. Parent scale and rotation move west from world X = 1 to 3. Expect 40 and 10 on tick 2, a different ROM hash, and identical mesh, rules and Console hashes. See [development encoding and limits](adr/0004-cartridge-budget-and-export.md#envelope-4-flat-scene-records-220).

### Edit the source without a window

Run one trusted Luau file with `ax-devkit script PROJECT_DIR TOOL.luau OUTPUT.axrom`. Give the tool's path relative to the project. No window, renderer, audio device or editor extension is required. An ordinary export ignores unselected tools.

To try this from the checkout, make a directory named `study`. Copy [records.toml](../examples/pickup/records.toml) as `ax.toml`, [records.luau](../examples/pickup/records.luau) as `main.luau`, and [mesh.json](../examples/pickup/mesh.json) unchanged. Place [session.json](../examples/pickup/session.json) beside the `study` directory. Save this as `study/choose.luau`.

```luau
local d = assert(project.read("ax.toml"))
local seed = 17
local value = 1 + (seed * 7) % 40
local text = d.source:gsub("amount = 25", "amount = " .. value, 1)
return project.edit("ax.toml", d.revision, text)
```

```text
ax-devkit script study choose.luau game.axrom
ax-console run game.axrom --session session.json --ticks 4 --neutral --out check-score
```

Seed 17 sets west's value to 40. Check for a 40–10 result at tick 0. The tool gets the Editor's `Edit` grant below. Return true or no values to accept. AX refuses the run if a project operation fails, even if the script ignores its diagnostic. `project.save` is unavailable inside the tool. Use [`--bake MATERIAL_ID`](texture-generation.md#bake-a-material) to generate one selected material from your edits before export.

Standard output holds one JSON object with `version: 1` and `ok`. Success includes `build.saved` (whether the document changed), `build.rom_bytes` and `build.rom_sha256`. Failure exits nonzero and includes `error.code`, `error.detail` and, where available, `error.context`, `error.record` and `error.field`. The detail is at most 2,048 UTF-8 bytes. To cancel from a parent process, add `--cancel-on-eof`, keep the child's standard input pipe open and close it to stop the run.

AX checks the complete build and the inputs before replacing either file. A refusal or cancellation before commit leaves the previous document and ROM intact. Once commit begins, let the command finish. Each file is replaced separately. If the final ROM rename fails after the document was saved, `saved: true` and `saved_without_rom` tell you to retry ordinary export.

Run `cargo test --locked --release -p ax-core --test console --test script_export records -- --nocapture --test-threads=1` from the repository root. The [authoring check](../tests/support/document.rs) starts with west unbound and a developer range of 1–40. The [Luau command](../examples/pickup/edit.luau) moves west, changes 25 to 40 and binds it to east's `pickup` in one edit. A second VM undoes and redoes it. A blocked save leaves 25:10 playable; retry, reopen and ordinary export produce 40:10 at tick 2 with unchanged geometry. The check also measures a grouped edit of two custom records among 255, not a UI drag or a performance target.

The trusted host opens [one project](../src/cartridge/export/document.rs) with per-input and history byte allowances. `Project::grant` creates a fresh metered Editor VM and a revocable lease before trusted code runs. `Read` grants `project.list()` (document names and mesh ID → source name) and `project.read("ax.toml")` (source text, detached typed scene, generator declarations and materials when present, opaque revision and dirty flag). `Edit` adds `project.edit(name, revision, fullSource)`, `undo(name, revision)` and `redo(name, revision)` on that same table. Only `EditAndSave` adds `save(name, revision)`. The host drops the lease on teardown. Opening a project never loads a tool.

For [a shared material](texture-generation.md#what-a-project-saves), read `local id = doc.scene.records.east.materials["1"]` and `local material = doc.materials[id]`. Slot keys are TOML strings. An omitted mode reads as `"load"` without rewriting the source. The material's optional `params` hold authored overrides. Defaults live in `doc.generators[material.generator].params`. Both read signed zero as positive zero. Edit defaults, materials and placement references together through the same revision and history. For export, select `mode = "bake"` and [bake the material](texture-generation.md#bake-a-material) explicitly. Generation at load remains in development.

Mutations return true or, like failed reads, `nil, diagnostic` with `code` and human-readable `detail`. For field faults, use `context`, `field` and, when applicable, `record`. Context identifies `root`, `modes`, `scene`, `fields` (property declarations), `records` (ID, record shape or composed transform), `record` (direct keys), `properties` (developer values), `generators`, `params` or `materials`. For example, `east.parent` and `east.properties.parent` both report `record = "east"` and `field = "parent"`, but their contexts are `record` and `properties` respectively. Keys longer than 255 UTF-8 bytes or matching `sha256:` plus 64 lowercase hex digits are represented by `sha256:` plus the key's SHA-256 hex digest.

Edits cannot redefine the scene or generator schemas, module IDs, Game contract or asset catalog. History counts whole source versions including the current one, evicts oldest first and refuses an edit if both endpoints cannot fit. On `external`, retain both versions for reconciliation. Only deliberate host `reload()` replaces the buffer and clears history. [ADR 0011](adr/0011-document-transactions.md) assumes stable local files. A sibling stage and final byte comparison leave concurrent writers and power loss outside that guarantee.

## Check the final draw without a display

For a completed or failed update, `report.json` shows the highest work charged in `limits.peak_update_work` and the highest [query reservation](collision-queries.md#development-admission) in `limits.query_scratch.peak`. Compare them with `limits.work_per_update` (25,000) and `limits.query_scratch.budget` (1 MiB native). Result tables use the Game heap. `limits.base_work` is the separate 10,000-unit allowance for observation. Each maximum includes attempted predictions and corrections. The two peaks may occur on different ticks.

In the full [Pickup test folder](#try-the-pickup-duel), run the second scenario with `draw` to record a frame after the final confirmed update, once per local slot in order.

```sh
ax-console draw game.axrom --session session.json --ticks 180 --input-schema schema.json --inputs inputs-1.bin --out views
```

In `views/report.json`, seat two wins 0–1 at tick 179. The `views` array has slots 1 and 2. Both `rects` arrays are empty because Pickup uses sprites and text. Check the `sprite` and `text` charges in `limits.draw_breakdown` or [capture the winning frame](#reproduce-a-late-pickup-release) with Vulkan.

The [playable round](../examples/pickup/round.luau) exposes its gameplay table as `sample`. Only during `draw()` does `ax.view()` return a read-only view with that recursively frozen sample and the current [view selection](#local-views). `ax.rect(x, y, width, height, rgb)` copies integer view-local coordinates, positive dimensions and an opaque RGB24 color. The development recorder allows 32 rectangles per view and up to 16 views to bound work and fit the receipt. A failed view discards the frame.

For a clock or prompt, use `ax.text(2, "P1 READY  1:09", 8, 8, 0xffffffff)` in `draw`. Font 2 draws 8×8 printable ASCII, with `?` for other scalars. Font 1 keeps the digit face and hollow replacement box. Both advance eight logical units. Use `\n` for a new line or [declare a bitmap font](luau-reference.md#draw-a-bitmap-font-or-inline-icons) for custom advances and icons. Check the smallest view you support. For example, four side-by-side views at 640×256 each have 160 pixels of width. `ax.canvas(160,256)` keeps text at full size there. A 320-wide canvas shrinks the same text to four pixels high.

Each view gets 40,000 work units (`limits.work_per_view`) for Luau and recording together. Allow 25 for fixed results, camera, light count and display mapping, one per local slot, 27 per direct mesh row (31 for an explicit RGB `emission` or `emissive_map`, see [model costs](luau-reference.md#draw-an-intact-blender-model)), 6 per rectangle, ambient, sky or directional light, 12 per [point or spot](luau-reference.md#light-a-view) and 4 per sprite or character, even for spaces, clipped text and missing handles. Add three units to `fixed` for [camera fog](luau-reference.md#fade-distant-scenery) when supplied, four units for a mesh source rectangle and one per light with `shadows = true`. Plain `ax-console run` skips `draw`. Add `--check-draw` to record the first confirmed screen at tick 0 without a GPU. See [the draw report](#load-cost).

`limits.draw_breakdown` lists the last frame’s views in submission order. A shared screen has one entry. Add `fixed`, `luau` (including AX wrapper calls and the read-only view), `model`, `mesh`, `rect`, `light`, `binding`, `project`, `sprite`, `text` and, when present, `shader` to get the units charged. The `shader` field counts lookups and sets at one unit each, plus four units per attached nonempty sprite or text run, selected Screen stage or edited finish with a shader, and four per copied effective override. For [Surface and direct-light hooks](surface-shaders.md), inspect `graphics.surface_shaders` at installation and `graphics.last_frame.surface` for mesh batches, estimated light work and fallbacks. [Canvas effects](canvas-shaders.md) and [Screen effects](screen-shaders.md) share a separate rendering allowance. `remaining` is the balance. If recording stopped, the final entry has `complete=false`. Check the failed row in `detail` and the largest contributors in that entry. A row that needed more than the balance was never charged. Use the [graphics measurements](render-measurements.md) separately for CPU and GPU time.

AX makes the view and its sample read-only before each camera runs. Each newly frozen table costs one unit plus one per entry. Shared tables and cycles are visited once per view. Keep data needed only by `update` outside `sample`.

`Game::draw` saves one temporary image (up to 8 MiB) and restores it after each view, including errors. Draw-local changes, including captured values and RNG progress, do not persist even to the next view. Run `cargo test --locked --release -p ax-core --lib game::draw_tests -- --nocapture --test-threads=1` for rollback, effect isolation and cadence. A frame here covers both seats; maximum update burst excludes drawing.

### Load cost

Use `ax-devkit check PROJECT OUTPUT` to export and start the cartridge with the project's session. Check `OUTPUT/receipt/report.json` before sharing. A plain export skips Game execution.

**First screen.** DevKit requests `ax-console run --check-draw` for `check` and each ordinary test scenario. Console waits for tick 0 to be confirmed, then records the Game's draw commands at 1920×1080 and discards them. For more than four seats, Console checks consecutive groups of up to four at that same tick. It stops at the first error. Each group gets one shared draw or one draw per local view. The report lists each group’s slots and view count in `limits.draw_groups`. The view count is null for a failed group. `limits.draw_breakdown` describes the last group, with view numbers starting at 1. A successful check records `limits.draw_tick`.

The rollback comparison and detached replay skip this extra draw. Only updates run during resimulation. To check pixels or later screens, request [frame capture](#capture-confirmed-frames-without-a-window). Scenarios with requested pictures use their own tick and view selections.

In `report.json`, `limits.load.model_nodes` counts prepared model nodes and skin joints, including invisible parts and sockets. `limits.startup_work` is the 32,000-unit maximum for each startup phase. `limits.load.setup_work` records the native setup charge for the session, scene and asset catalog, checked before Game code. The session uses one unit plus two per slot and one per parameter. The asset catalog charges three units per mesh or model declaration, one per clip, one per sample or sky and four per music stream. `module_work` records linked module execution and excludes setup. `init_work` measures `init`, including one native unit. AX prepares models in [separately metered batches](core-vm.md) before the first module runs. The node count includes rigid nodes and skin joints that stay outside the Game heap. Luau keeps each name index and only the hierarchies the linked code might read through [`ax.nodes`](luau-reference.md#draw-an-intact-blender-model). A correction never builds those tables.

To check the scene's share before playing, run `ax-devkit inspect rom game.axrom` and read `scene.load_work`. AX charges one unit for the directory, one per 16 bytes of decoded scene data rounded up, 18 per record and one per property. The host freezes the records as it writes them. A native setup refusal reports the scene charge alongside the asset charge.

Compare `limits.load.heap_peak_bytes` with `limits.vm_heap_bytes` to see how close loading came to filling the Game heap. The peak includes aligned blocks, allocator headers and temporary allocations while building the module and model tables. `luau_bytes` counts only Luau storage left after successful load and collection, before `init`. When init runs, `init_heap_peak_bytes` separately includes the module's retained blocks plus init temporaries. These measurements stop before gameplay.

If the allocator refuses a load, `limits.load.refusal.used_bytes` records occupancy at the refusal and `requested_bytes` gives the size of the request. The allocator needs a contiguous block with space for its header and padding. This request can be a Luau page shared by many small values. For large libraries, check tables built at module scope and the exported node counts in `ax-devkit inspect rom game.axrom`. Retain empty nodes that serve as pivots or sockets.

## Watch a recording

With matching DevKit and Console on PATH and a desktop display, try Pickup’s late release.

    ax-devkit copy pickup race
    ax-devkit test race --scenario late

In the printed test folder, play the recording or watch the same inputs and delivery plan from seat two.

    ax-console window game.axrom --replay case-2.axr --out watched
    ax-console window game.axrom --session session.json --ticks 183 --input-schema schema.json --inputs inputs-2.bin --expect expect-2.json --record case-2.json --local-slots 2 --out watched-plan

Player two wins at tick 179 and the players reset at 181. The win is brief. Check `result` in `watched/report.json` or [inspect a specific tick](#reproduce-a-late-pickup-release). Both commands play once and close automatically. The second also writes `watched-plan/run.axr`. To hear music, run `ax-devkit copy cue band` and `ax-devkit test band --scenario encore` from a fresh directory. Inside that test folder use `ax-console window game.axrom --replay case-0.axr --out concert`.

- Use the original ROM and exact Console executable that recorded the match. Playback keeps the recorded inputs, delivery schedule, checks and CPU identity. It requires no live player controls. On a plan, `--paced` records the same pacing flag as `run --paced`. A window always plays in real time. By default the first four seats, or the whole roster if smaller, are local for viewing. The game chooses shared or split views. Use `--local-slots 1,3` for selected players or `--spectator` for a spectator view. The first selected player is the listener.
- Pictures and sound follow the confirmed 120 Hz timeline. Stalls and repeated updates add no time. A slower display skips intermediate pictures. `graphics.playback` reports local slots (empty for spectator) and elapsed microseconds from the first presentation through audio drain. `graphics.last_frame` includes the last tick and submission count. Check `audio.device` for drops and underruns when a device is available.
- **F9** toggles sound, **F10** changes canvas scaling and **F11** toggles fullscreen. Start with `--mute` to keep the audio device closed. **Esc** or closing the window early stops the run with an incomplete receipt and no score or recording.
- Window playback writes no images or audio files. To [save pictures](#capture-confirmed-frames-without-a-window) without a display, use `run --replay` with `--frames`. Add `--audio` to export sound in the same pass. With just `--neutral` or a script and no recording plan, `window` shows the final state until closed. Adding `--paced` alone spaces updates without animating that final view. For Windows live play use `--split-kbm`.

## Window size and scaling

Play starts in a resizable 16:9 window. On Windows it opens centered on the launcher's display, leaving room for the title bar, borders and taskbar. The game starts at 1600×900 on a 1920×1080 desktop when it fits, or up to 1920×1080 on a larger desktop. Drag the edges to any aspect ratio or press **F11** for borderless fullscreen on the current monitor. Press F11 again to return.

3D cameras use the whole view. Sprites and labels start in view-local pixels. After `ax.canvas(w,h)`, **F10** switches later sprites and labels between integer scaling and fractional fit. A divider drawn earlier stays at the view edge. Both modes center the canvas, preserve aspect and shrink it to fit smaller windows. Pass `"uniform"` as the third argument to fit equal canvases to the smallest local view. For example, a 320×180 canvas at 1440×810 starts at 4× with bars. Fit uses 4.5×. Neither mode changes the scene resolution, player inputs or game clock.

To check native detail in an exported Room, use a fresh directory with the SDK pair on PATH.

```sh
ax-devkit copy room studio
ax-devkit test studio --scenario finish --capture
ax-devkit export studio room.axrom
cp studio/session.json .
ax-console check-texture room.axrom --session session.json --ticks 1 --neutral --size 3840x2160 --out uhd
ax-console check-texture room.axrom --session session.json --ticks 1 --neutral --local-slots 1 --size 1920x1080 --fit --out solo
```

With `--size WIDTHxHEIGHT`, Console writes the final display pixels at that size. Each `frame-N.raw` contains four bytes per pixel, top down, with channel order in `graphics.format` in `report.json`. Check `artifacts[].frame.size`, `views`, `canvas_scale` and `charges`. Without `--size`, the two smaller regression sizes also exercise HDR readback on standard materials, [skies](luau-reference.md#light-a-scene-with-a-sky) and [HDR Screen effects](screen-shaders.md). The linear scene includes the HDR hook. The final pixels also include any display hook. The separate PNG requests in `run --frames` retain their own memory limits. Explicit captures use the requested size or return an error if the adapter or [frame limits](render-measurements.md) cannot support it.

In regular play, `graphics.resize_ack` means the window reported a drawable client size different from the configured surface. Initial and same-size events do not count. The flag stays true across later redraws. Use `graphics.last_frame.size` and `presented` to verify the resulting image independently. In `check-window` the acknowledgement requires the prescribed second size after all first-size submissions.

Console tries native resolution first. If an interactive frame needs a larger HUD lookup buffer than the device supports or runs out of target memory, Console tries a smaller image and scales it to fill the same window. The recorded views, camera aspect, HUD layout and pointer coordinates stay tied to the window. Press **F3** during play to compare the window size (**Out**) with the actual image size (**Render**). When they differ, the monitor shows whether Console reduced the image to fit HUD buffers or display memory. In a window report, compare `graphics.last_frame.render_size` with `size` and look for `fallback_reason`. `graphics.last_fallback` keeps the most recent reduction even after native rendering resumes.

During a resize or surface reconfiguration, Console can keep the previous image for one redraw. See `graphics.refused_resize`, `graphics.refused_tick` and `graphics.resize_reason` in the window report. If the redraw also fails, Console reports the error even if the window changed size again. A successful submission restores the retry. At a fixed size, Console reports a failure immediately. A smaller image cannot fix a game graphics reservation failure (`frame_memory`). Explicit picture checks always require the requested size. If a check stops on a particular frame, `failed_tick` identifies the recording that failed. A two-frame check can fail on either tick.

`charges.planned_graphics` covers Game resources such as mesh buffers, textures and draw data. `charges.display` estimates host memory for the display, including color, depth, one output image, HUD sample indices and any requested readback. It excludes driver overhead and additional swapchain images. At 3840×2160 a single 3D view needs about 126.6 MiB for output, color and depth. None of those bytes use the Game’s 512 MiB graphics allowance.

## Local views

The Console supplies the ordered player slots on this machine. In `draw`, choose a layout before the camera, lights, geometry or HUD. All local cameras must choose the same layout for this frame. `ax.view()` reads the current view, initially a single player's column.

* `ax.view("shared")` draws once for everyone on this machine, as in a fighting game.
* `ax.view("split")` keeps the default side-by-side columns. Two local players at 1001×607 get widths 500 and 501.
* `ax.view("grid")` places local players left to right, then top to bottom. Two players share one row. Three or four use a 2×2 grid. At 1280×720 each cell is 640×360. With local slots 1, 3 and 4, slot 4 is at bottom left and bottom right stays black. For larger groups, the number of columns is the square root of the local count rounded up. AX uses only as many rows as needed.

Use the returned `width` and `height` in drawable pixels and `aspect` (width divided by height). A solo player or spectator gets the full display. Boundaries round down to whole pixels. A layout needs at least one pixel per row and column or returns `target_size`. Recompute framing in each draw. Resizing or switching F10 may call draw again without advancing the game. For [a player label](luau-reference.md#follow-a-world-point-with-a-label), `ax.project({x,y,z})` returns pixels in this camera’s view.

`draw`, `check-texture` and window playback preview the first four seats by default, or all seats in a smaller match. Use `--local-slots 2,5,8,16` to preview a different group. Explicit diagnostic previews can request more views than a playable local group. They still use normal rendering budgets. Match inputs always cover the full roster.

To check just the first player's view, try `ax-console draw game.axrom --session session.json --local-slots 1 --ticks 2 --neutral --size 960x540 --out solo`. You can also put `--local-slots 1` after `--neutral`.

Use `ax-console check-texture --help`, `ax-console run --help` or `ax-devkit test --help` to look up the options for a capture. Each also accepts `-h` without a project or an output folder.

`ax-console draw` uses 1920×1080 by default. Add `--size 1001x607` to check other sizes without a GPU. Add `--fit` for fractional scaling. Try the same options with `check-texture` to inspect actual pixels. [Room's guide](../examples/pickup/ROOM.txt) shows camera framing, corner anchors and the canvas mapping.

```luau
local function draw()
    local v = ax.view()
    -- Share the results screen. During play each local player sees their own hand.
    v = ax.view(if v.sample.finished then "shared" else "grid")
    for i = 1, ax.session().player_count do
        drawHand(i, v.slot == i)
    end
end
```

Each split call starts from the same saved state. `v.slot` identifies the viewing player. Use `v.local_slots[1]` through `v.local_slots[v.local_count]` for the complete local roster. Checking `ax.is_local(i)` in place of the equality above would reveal **every** local hand. A shared local view has `v.shared` true and a nil slot. A spectator has a nil slot, `v.shared` false and zero local players. The roster is read-only and available only in draw. A hidden card remains part of the peer simulation.

To preview multiple screens, use the same exported four-player game, session and inputs. Run `ax-console check-texture game.axrom --session session.json --ticks 2 --neutral --local-slots 1,2 --out pair`, then repeat with `3` and `4` and fresh output names. Compare `artifacts[].frame.views` and the pixels. The split game should show two views, one and one. The shared game should show one every time. `draw` also accepts `--local-slots`. Input files must still contain all players. For [provisioned peer play](peer-input.md#consoles-on-private-loopback-223), pass `--owners 0,0,1,2` on all three Consoles. Supply only that Console’s players in ascending order. A pair of Consoles can also use `peer --local-slots`. An explicit `--spectator` in the preview commands selects no local players. A `slot:N` frame request previews that slot alone.

## Race for one pickup

Start with the matching pair on PATH and a fresh folder on Windows. In PowerShell, wait for each command and check its exit code.

```powershell
ax-devkit copy pickup race | Out-Host
ax-devkit play race race1 | Out-Host
```

To race for two points, set `local reward = 2` in `race/main.luau` and run `ax-devkit play race race2 | Out-Host`. Each window lasts 30 seconds (120 Hz, including unfocused time). The supplied session uses seed 2, two local seats and no saves. For manual play follow these steps.

1. Focus the window with the pointer inside and both controls up. The underline identifies your seat. Hold **Space** for the square 1 or the **physical right mouse button** for the winged 2. Release to stop. Each three held ticks move one step toward the white diamond. Continuous movement takes 1.5 seconds.
2. The first arrival takes the diamond. A same-tick tie goes to 1. The winner’s panel turns white. The number beside the badge is the score. Holding won't score again.
3. Up arrows mean **release both**. At **1 + 2** press both controls so they overlap. The score clears and the diamond returns. Release both again before racing. The game starts another round. `receipt/report.json` keeps the first confirmed result even if the other player wins next.

For physical input checks, [record each seat and replay the inputs](#record-two-local-seats-in-a-windows-window). For the independent score and pixel checks from a checkout, build the release pair and run `python tools/round_check.py NEW_DIR` on a graphics host. The [check](../tools/round_check.py) compares both reward values at two sizes and includes a wrong-winner control. Keep its frames private.

### Give the round to a player

Give the player `game.axrom` and `session.json` from `race2`, the matching `ax-console.exe` and the [round controls](#race-for-one-pickup). Another author can edit the separate `race` project. The player needs Windows, a GPU, keyboard and mouse. From a fresh folder containing just those three files, run in PowerShell.

```powershell
$p = Start-Process .\ax-console.exe -ArgumentList 'window game.axrom --session session.json --ticks 3600 --split-kbm --out played' -Wait -PassThru
$p.ExitCode
```

Use a new output name on replay. For interactive play use the [Windows launcher](../README.md#open-nethercore-ax-console-on-windows) or [Host and Join](peer-input.md#host-and-join-on-windows-260). [#218](https://github.com/nethercore-systems/nethercore-ax/issues/218) will check the independent author handoff with prebuilt tools outside the checkout.

## Run project tests

In the editor, open a saved project and choose **Test**. Opening the panel prepares the saved inputs without running the game. Choose **Run suite**, or use **Previous case** / **Next case** and **Run case**. **Cancel** or Escape stops the run. Closing DevKit also stops Console. Before showing results, Workshop rechecks the saved sources, selected test plans and output files in the background. If a file changed, reload the tests and run them again.

Workshop and `ax-devkit test` create a fresh `ax-test-*` folder in the working directory. For the same project, a verified pass or completed mismatch replaces the previous complete result, even for one scenario. A game fault, interruption or device error leaves that result intact. The latest incomplete attempt can remain alongside it until the next run reaches staging. Rename or move either folder before retesting to keep it.

AX leaves edited sets, added files and folders without an ownership stamp alone. If two runs finish together or Workshop still offers a replay, both folders can stay until the next test. Console's explicit `--out` folders remain yours.

For a complete mismatch, choose **Replay failure**. Console replays the checked recording or repeats the same scripted case when there is no recording. Use **Reload** after changing source, assets, session or `tests.json`; reopen the project after external `ax.toml` changes. For example, change `late`'s `from` from 179 to 178 in Pickup, reload and run `late`. Replay the tick 182 mismatch (expected `max_depth` 2, actual 1), restore 179, reload and rerun. The commands below use the same CPU tests.

From a writable folder with the paired applications on PATH, run `ax-devkit copy pickup race`, then `ax-devkit test race` or `ax-devkit test race --scenario tie`. For Queries use `ax-devkit copy queries sensor` and `ax-devkit test sensor --scenario lanes`. `check` remains a short smoke run. `test` exports once and prints a fresh test folder, the Console replay command for each selected case and its receipt. Run that command inside the folder with a fresh output name. Only Console executes the game. A changed reward in `race/main.luau` should fail `tie`; restore it and rerun the same command.

**Choose a suite and roster.** Keep a quick `tests.json` and a longer suite in the same project. For a suite saved as `full match.json`, run `ax-devkit test race --suite "full match.json" --scenario opening`. Omit `--scenario` to run all its cases. Scenario names are local to each suite. DevKit exports once per run.

Set `"session": "crew.json"` beside `"version": 1` in the suite to give all its cases the same roster. Put both JSON files directly in the project folder. Use a single portable filename ending in `.json` for each. Explicit files must exist. Omitting `session` uses `session.json` when present and the project's preview layout otherwise. Workshop **Test** and `ax-devkit test` without `--suite` follow the roster specified by `tests.json`.

`ax-devkit validate` checks the default session used by Play and Check as well as any roster named in `tests.json`. Only the suite's roster determines its scenario seats and expected results. Running a named suite checks its own selected session independently.

Read the suite, session, scenario, tick count and ROM digest alongside the printed Console command. Run it in that attempt's folder. It uses the staged `session.json` even when the source file had a different name. A refused request can leave an earlier completed folder in place. Check this command's exit status and pass lines before using any result.

Use `ax-devkit test race --scenario opening --paced` to follow the 120 Hz clock. Each pass waits when ahead, including replay, rollback checks and audio export. This leaves the watchdog unchanged. It cannot speed up a slow run. The printed Console commands preserve the option. Omit it to run at full speed, as Workshop does.

**Automatic rollback check.** For example, `ax-devkit test race --scenario tie` runs the submitted inputs on time, then delays one player’s input long enough for Console to predict incorrectly. Both runs use the same seats, local views and match rules. A verified correction requires an actual restore and repeated updates. Console hashes the inputs consumed by the confirmed simulation. DevKit checks that both hashes match the staged inputs, compares the result and checks every recorded watch when present. A score-only case compares inputs and result. Add watches to check intermediate game state.

The output identifies the delayed slot, tick and number of repeated updates. A requested delay already supplies this check. Keep it to test a particular event or deeper correction. Solo play and scripts with no prediction change before the last tick report `rollback not exercised`. Their other checks still run. A saved delay that fails to produce its requested work still fails the test.

[tests.json](../examples/pickup/round-tests.json) version 1 lists button names in bit order and one or more uniquely named scenarios. Workshop and the CLI read the saved suite under the host’s import memory safeguard. Both validate all scripted events and expand inputs one selected scenario at a time. Each generated Console replay plan has its own 768 KiB limit. Session setup and input schema allow 16 KiB each. [Starting saves](#testing-with-saves) have a separate allowance. Use JSON objects with named fields for the suite, each scenario, score expectations and replays. Scenario names are case-sensitive labels, not filenames (`aux.run` is valid). Use 1–128 ASCII letters, digits, dots, underscores or hyphens; start with a letter or digit and do not end with a dot. Each scenario supplies 1–65,535 ticks and one held mask per seat (pressed on the first tick). Expanded inputs use 44 bytes per seat per tick. Without `--capture`, tests stay CPU-only and do not record live input. An optional `audio` field names a [mix plan](#check-the-game-mix) for that scenario.

**Checking a whole match.** A five-minute game at 120 Hz takes 36,000 updates. If it ends on the last one, set `expect.tick` to 35999. To test release and rematch as well, increase `ticks`, add the input changes and check the reset fields after that boundary. The first confirmed result stays at 35999. Leave the Game clock unchanged. Run `ax-devkit test PROJECT --scenario NAME` to compare corrected, replayed and straight play for a delayed case.

Set `expect` to the first confirmed result. Match the session seed, zero-based tick and the outcome the game passed to `ax.finish_match`. The same object works in a Console `--expect` file.

- `{"version":1,"seed":7,"tick":2,"teams":true,"winners":[1]}` checks a win for team 1.
- `{"version":1,"seed":7,"tick":2,"winners":[2,4]}` checks a shared win for seats 2 and 4.
- `{"version":1,"seed":7,"tick":2,"scores":[0,1,0,1]}` checks all four scores in seat order.

List every winning ID exactly once, in any order. For a shared team win, include all winning team IDs from the session and set `"teams":true`. Omit `teams` for seat winners and scores. An incorrect outcome fails even when the tick matches.

To check part of a longer game, supply a `replay` with watched values and checks, then omit `expect` or set it to `null`. The game must still be in progress after the last tick. An early finish fails at its first result tick. Every scenario needs an expected result or replay checks.

### Players on one Console and in the whole match

Declare exact match sizes in `[modes]`. For a game that needs a mouse per player, put `max_local_players = 1` at the top of `ax.toml` before any tables. A four-player match will start with four Consoles. The limit applies to the host and every guest, including a new match after a rematch request.

To give different modes different limits, use a table instead of that single line.

```toml
contract = 1
entry = "main.luau"
actions = [["jump", "button"]]

[modes]
practice = [[1]]
coop = [[2], [3], [4]]
arena = [[4], [8], [16]]

[max_local_players]
coop = 1
arena = 4
```

Here, eight people can play arena as 4+2+1+1. Sixteen can play as 4+4+4+4, but 5+4+4+3 exceeds the first Console's limit. The largest layout sets `max_total_players`. The arena still needs exactly four, eight or sixteen players. Team sizes must also match a declared layout.

`ax-devkit inspect rom game.axrom` shows both effective maxima under `player_limits` for each mode. Local values must be integers from 1 to 5. Omit the setting or a mode to keep the normal device rules. A solo layout still has only one seat. A game with one human and fifteen game-controlled bots should declare one seat. Only session slots take input and save profiles. Spectator views take none. The game still chooses a shared screen or [separate cameras](#local-views) in draw. Explicit diagnostic previews can group other slots without creating a playable local session.

### Check a solo or local game

For a solo mode, put `training = [[1]]` under `[modes]` in `ax.toml`. Inspection shows an empty list of team sizes for this layout. The session still needs one team entry and one starting save per seat. Use `null` for each unteamed seat. This is a complete `session.json` for that mode.

```json
{"version":1,"mode":"training","player_count":1,"slots":[1],"teams":[null],"seed":2,"params":{},"starting_saves":[null]}
```

In a scenario, keep `watches` and `checks` inside `replay` and leave out the delay fields. This works with one player or a whole local roster. This solo scenario checks a `sample.ticks` counter on the eighth update and a score of 8 at the same tick. It assumes seed 2 and a game that finishes on that update.

```json
{
  "name":"counter", "ticks":9, "held":[0],
  "expect":{"version":1,"seed":2,"tick":7,"scores":[8]},
  "replay":{"watches":[["ticks",null]],"checks":[[7,[8]]]}
}
```

In Workshop choose **Test**, select the case and choose **Run case**. On the CLI run `ax-devkit test PROJECT --scenario counter`. DevKit records the run and replays it with Console. A wrong value identifies the watch and first differing tick. For a CPU run, use the printed command with the staged ROM and `case-N.axr` to reproduce it. An explicit `"remote":null` also selects local play.

### Check a delayed input

Try `ax-devkit test race --scenario opening` in the [first duel](first-duel.md). Seat one starts a tick late. The 15-tick test corrects 12 updates and checks the players' positions at ticks 0, 3 and 14. Change 21 to 20 at tick 3 to see the first wrong position. Restore 21 and rerun.

### Script sticks, triggers and relative motion

Run `ax-devkit copy pulse duel` and `ax-devkit test duel --scenario dodge`. [Pulse](../examples/pulse) uses two sticks and two buttons per player. The first pilot dodges a shot with a late turn, then fires back. Console checks the corrected run, its recording and the straight run. In [tests.json](../examples/pulse/tests.json), change `[4,1,"drive",[0,32767]]` to `[4,1,"drive",[0,0]]`. Rerun to see `y.1` at tick 4 change from 56 to 58. Restore the original row and rerun. This scripted test does not require live device bindings.

For a bank shot, run `ax-devkit test duel --scenario bank --capture` with a Vulkan device. The first pilot fires up and right on tick 1. [The beam](../examples/pulse/beam.luau) asks for the nearest [rail normal](collision-queries.md), reflects the aim in Luau and tests the opponent up to the next wall. After 12 corrected updates, check the lit top rail, both legs of the shot and the 1–0 score. Change the aim from `[16000,20000]` to `[0,20000]` to miss. Restore it and run `ax-devkit test duel` to include two simultaneous bank shots in `crossfire`.

DevKit uses the ordered actions compiled from `ax.toml`. List just the buttons in `buttons`, in their relative declaration order, or use `[]` for none. The first button has mask 1, the second 2, and so on. Start with `held`. Each optional `changes` row is `[tick, [maskForSlot1, maskForSlot2, ...]]` and replaces all masks on that tick. Use strictly increasing ticks after 0. DevKit derives press and release edges.

In each scenario, optional `axes` rows are `[tick, slot, actionName, value]`. Ticks start at 0, slots at 1. Use chronological order, with at most one change per action per slot on a tick. Use the exact action name from the manifest. All axes start at zero.

| Kind | Value | Following ticks |
| --- | --- | --- |
| `vector` | Integer pair `[x,y]` of length at most 32767 | Holds until changed |
| `scalar` | Integer from 0 to 65535 | Holds until changed |
| `delta` | Integer pair `[x,y]`, each from -32768 to 32767 | Returns to zero |

### Compare frames

Run `ax-devkit test p --scenario late` on a fresh `ax-devkit copy pickup p` first. Add `--capture` to test the display too. If `frames.json` requests `software-vulkan`, the Vulkan loader must see a fallback device of type CPU, such as Mesa Lavapipe. The `vulkan` profile also permits hardware. AX never silently changes profiles. If available, run `vulkaninfo` in the same environment and check the device type and driver. The renderer needs an sRGB output, an RGBA16F scene, depth, and a read-only storage buffer per shader stage for meshes and labels.

Exit 6 with `adapter` means Console could not select a matching device. With `device` it selected one but could not open it. Both can follow a complete simulation with zero captured frames. A pixel mismatch instead records the first differing tick, position and color. Inspect the new case directory in the printed test folder. If Console reports `publish_failed`, check the named operation and OS error. The directory must allow creating, syncing and hard-linking files. Retry in a fresh writable location. A receipt from a previous run cannot validate this one.

Copy [Frames](../examples/frames) as an ordinary folder named `Game` beside the matching applications. In the copy, keep `software-vulkan` for a software adapter or set `profile` to `vulkan` in `frames.json` to allow a hardware adapter. Run `ax-devkit test Game --capture` or `ax-devkit test Game --capture --scenario late`. Expect a 0:1 win on tick 1. The corrected run stalls once and restores two ticks; the straight run needs neither. Both must match the declared pixels and produce identical PNGs and confirmed traces. The intervening `.axr` replay stays CPU-only.

In Workshop open that folder, choose **Test**, switch **Frames: off** to **Frames: on**, then **Run suite** or **Run case**. **Compare** shows the Console image and the expected and actual RGBA samples at the first mismatched pixel, or the first checked pixel on success. **Report** returns to the result. The references are individual pixels, not an inferred reference image. The folder contains every requested picture.

In `Game/frames.json` change the initial green `[0, 188, 0, 255]` to cyan `[0, 188, 188, 255]`. **Reload** and run again. Expect a mismatch at `initial`, `slot:2`, (226,128), blue delta 188. Choose **Replay failure**, or run the printed `--record … --frames …` command inside the test folder with a fresh output name. Frame reproduction repeats the saved input plan, not a replay override. Restore green, reload and rerun. No command rewrites the reference.

To add checks to another project, set `"frames": "frames.json"` on each captured [scenario](../examples/frames/tests.json). Name a regular file directly in the project with a portable filename. Start with a [Console request](#capture-confirmed-frames-without-a-window) such as the one below. On a Pickup copy, save this as `frames.json` and run `ax-devkit test p --scenario late --capture`. Open `case-2/frame-1.png` in the printed folder or choose **View** in Workshop. The report counts captured frames and frames with reference pixels separately.

```json
{"version":1,"profile":"vulkan","view":"spectator","size":[320,180],"frames":[{"at":"confirmed:179","pixels":[]}]}
```

Omit `pixels` or use an empty list to inspect a frame before choosing landmarks. AX still verifies the published picture and compares corrected and on-time play when a correction is available. Add pixel checks for colors the game should display. **Compare** shows the first mismatch, otherwise the first checked point. A scenario can also include a [mix plan](#check-the-game-mix).

With **Frames on** or `--capture`, the suite runs every scenario and checks pictures wherever a scenario declares them. For example, `ax-devkit test studio --capture` on a Room copy runs `tie` and `second` without images, then checks `finish` with images. **View** or **Compare** selects the scenario that produced the picture. Capture fails if none of the selected scenarios declare pictures. Missing files, unavailable adapters, invalid or incomplete results and unsupported checks still fail. Use **Reload** after edits.

### Reproduce a late Pickup release

From a fresh writable directory with the matching pair on PATH:

    ax-devkit copy pickup race
    ax-devkit check race smoke
    ax-devkit test race --scenario late

To check the prompts too, use `ax-devkit test race --capture --scenario late`. Keep `software-vulkan` in [race/frames.json](../examples/pickup/frames.json) for a software adapter or change it to `vulkan` to allow hardware. Only `late` declares frames. In slot 2 at 160×128, expect the white pickup at (80,64) initially and through the last approach sample (178). At 179 it disappears: the winner border (101,7), local underline (101,31) and release arrow (54,90) are white. At 180 the plus (80,107) replaces the arrow. At 181 the pickup and arrow return without the border; at 182 only the pickup remains among those four changing cues. The streak below P2 at (107,37) changes from background at 178 to gold at 179 and remains gold at 181. P1 has no mark. The checks allow one code of rounding for gold and require exact white and background away from edges.

In `race/main.luau` change `box(75, 106, 10, 2, white)` to use `black`. The CPU test still passes; capture should fail at 180. Restore the bar and repeat.

Inside the printed test folder, use fresh output names:

    ax-console run game.axrom --session session.json --ticks 183 --input-schema schema.json --inputs inputs-2.bin --expect expect-2.json --record case-2.json --out recorded
    ax-console run game.axrom --replay case-2.axr --inspect confirmed:179 --watch score.2 --out contact
    ax-console run game.axrom --replay case-2.axr --inspect confirmed:179 --watch x.2 --out position
    ax-console run game.axrom --replay case-2.axr --inspect initial --watch x.1 --out start
    ax-console run game.axrom --replay case-2.axr --out reproduced

**Choosing a watch.** `--watch x.2` reads `sample.x[2]`. For a scalar such as `sample.tick`, use `--watch tick`. An unknown name lists the exact choices from this recording in the terminal and in `report.json` under `detail`. To add a field, include it in the game's `sample`, append a pair such as `["tick",null]` to `replay.watches` in `tests.json`, extend each check with the expected value and run the test again. A saved recording only knows the fields it recorded.

**Sampling.** Every watched value must be a signed 32-bit integer after init and every update, even between the ticks selected in `checks`. Corrections replace predicted observations. If a confirmed observation fails, the error identifies the watch number, field and boundary. For a fractional position, expose a separate integer measurement such as millimetres. Check ticks start at zero and end at `ticks - 1`.

**Sending a replay.** Keep the original ROM and exact Console executable. Before init, a mismatch reports the conflicting fields. Compare `player_sha256` with `ax-console --version`. Windows and Linux have different executables even from the same revision. To compare those builds, run the same project test on both and compare confirmed traces. Changes to Luau source bytes, including line endings, can change both `rules_sha256` and `rom_sha256`.

Seed 2, 120 Hz, two seats, no starting progress. Both hold through tick 178 (x = 79,81). Withhold seat one's release at 179: held prediction would award it the tie. Stall at next tick 181; deliver 179–181 before attempt 182 (zero based). Restore before 179 and repeat two updates. Seat two wins 0:1 at 179. Release seat two at 180 so both buttons are up, press together at 181 to reset positions to 20,140 and scores to 0:0, then release. Seat two keeps one streak mark and the confirmed finish remains. Expect 183 forward, 184 attempts, one stall, one restore, depth two. The scheduled replay and straight run must match every corrected row (`trace_sha256`); the latter has no rollback or stalls.

For a negative control change the first value in the tick 181 check to 21 in `race/tests.json`. Rerun `test race --scenario late`: expect exit 1, `x.1` expected 21, actual 20. Copy only `game.axrom` and `case-2.axr` from that new test folder to an empty directory and repeat the last Console command there. Restore 20 and rerun the test. For faults or timeouts rerun the printed original command with its inputs; no unfinished recording is published.

To add a case to another button project, use increasing `changes` pairs `[tick, held_masks]`; DevKit derives press/release edges. For delayed play use at least two players. Inside `replay`, name a one-based `remote` seat, first delayed tick `from`, positive restore `depth` and `stalls`. The other seats are local. `from` and `stalls` default to zero.

To test longer delays, copy Pickup, keep the `late` inputs and checks and change its `ticks` to 199. At 120 Hz use `"depth":12,"stalls":0` for 100 ms or `"depth":17,"stalls":1` for 150 ms. Run `ax-devkit test p --scenario late` after each edit. Both must show seat two scoring at 179, reset at 181 and the same confirmed trace through tick 198. If the first delayed sample equals the prediction, the actual correction can be shorter. Console reports that mismatch.

DevKit selects the GGRS prediction window from the schedule. After the first confirmed tick it includes that tick, so depth can reach 17 with the existing 18-tick window. From tick zero it can reach 18. At tick zero a one-update delay needs zero stalls because the input producer needs at least a two-tick window. Recordings, replays and straight controls use the same window. Direct Console plans can specify `prediction_window` from 2 through 18. Omitting it retains the three-tick default. The receipt records the actual window under `identity`.

DevKit stages a v1 plan with `arrivals[t]` the zero-based attempt before which remote sample t arrives, in tick order (local control: `remote:null`, empty arrivals). DevKit includes optional `expected_work` in the plan (`restores`, `max_depth`, `resimulated`, `stalls`). Console checks these totals at the last tick on record and replay, independently of the measured work. Use unique `[key,index]` watches of signed 32-bit integers in the game's `sample` table, ASCII letters, digits or underscore, 1–64 bytes, index null or 1–255. Supply increasing `[tick, values]` checks in watch order. The recording must fit the header below, including all watched values after init and every update. Console also accepts empty watches and checks for a result-only correction. No expressions. Inspection reruns to completion and returns the corrected copy after that tick, or after init (tick −1), with the local result as of that boundary.

`--record` requires scripted inputs and works with `--paced` and `--expect`. A file containing JSON `null` after `--expect` asserts that the match is unfinished. Omitting `--expect` on a direct Console run skips the result assertion. Plan limit 768 KiB. `run.axr` v1 (54 MiB maximum) contains a canonical single-line JSON header (10 MiB maximum), LF, then the actual ordered 44-byte samples. The header retains exact session, schema and optional expectation text, identity, plan, initial and corrected rows, each attempt's forward count and confirmation frontier, work and result. A replay accepts no simulation overrides. [Window playback](#watch-a-recording) can select cameras and mute audio. It writes only a receipt, not saves or live outcomes. Exit 1 means a completed mismatch; see `first_difference`. Partial runs have no result. On a correction fault, `forward` counts completed forward updates and `failed_tick` identifies the repeated update. Unknown or different identity is exit 2 before init. This is a development format, not a peer protocol.

## Edit and replay the 3D room

Run `ax-devkit copy room studio`. Open `studio` in DevKit, select `plinth`, open **Assets**, orbit `block`, advance to `globe` and compare **Saved sizes**. Return to **Scene**. Change the first scale from 1.5 to 2, undo, redo, save and reopen. The plinth remains under the rotated `stand`; the other blocks keep their dimensions. Run `ax-devkit test studio`. Move the generated ROM and session to a fresh directory. On Windows, from that directory run `ax-console window game.axrom --session session.json --ticks 3600 --split-kbm --out play`. Release both controls, then hold Space or the right mouse button to move the two cameras independently.

Run `ax-devkit test studio --scenario finish --capture` with Vulkan. At tick 179 a late release changes a tie to an ECHO win. The two bars, wall lights and winner text come from the same game sample. Compare the confirmed frames under `case-2` and `straight-2`. For a CPU-only replay, move just `game.axrom` and `case-2.axr` to a fresh folder and run `ax-console run game.axrom --replay case-2.axr --out replay`. To repeat the camera and pixel checks, also copy `frames-2.json` and run `ax-console run game.axrom --replay case-2.axr --frames frames-2.json --out pictures`. DevKit prints this form after recording a test with capture.

In `draw`, `ax.mesh(id, world[, material[, clip, seconds][, options]])` uses the twelve column-major affine values from `ax.record(idOfPlacement).world`. Set `options.source` to [select a cell of a world-space sheet](luau-reference.md#draw-smoke-and-sparks). The translation-only form remains for single-mesh projects. `ax.camera(mode, eye, target, vertical, near, far[, fog])` sets one camera per draw with +Y up. Use `perspective` with vertical radians in (0, π) or `orthographic` with positive vertical span in metres. Use positive near and larger far. Omit the camera for the original fixed view. To [fade distant surfaces](luau-reference.md#fade-distant-scenery), pass `{color=0x246878, start=15, finish=288}` as `fog`. The color is linear RGB24. Both distances are in metres. `check-texture` accepts `--spectator` after the input arguments for one slotless view of the same simulation.

The Console draws ordinary solids and cutouts first. [Glass](luau-reference.md#see-through-a-glass-surface), [smoke and sparks](luau-reference.md#draw-smoke-and-sparks) follow in camera depth order. A view with glass uses two color passes. Other views use one. In a sequence A, B, A the last A can join the first when the instances are compatible and either miss B on screen or belong to the other group (solid or blended). Blended or transmitting instances must also share a depth and the same coverage and transmission modes to merge. Overlapping depth ties keep their original order within each group. The HUD follows the scene.

In a `check-texture` report, compare `graphics.mesh_assets` (declared primitives) with `mesh_uploads` (distinct geometry uploads). Within each frame, check `blended_instances` per camera and compare total `instances` with `indexed_draws`, `mesh_passes`, `pipeline_binds` and `view_uploads`. For glass, `transmission` reports instance counts per camera, extra passes and the shared HDR copy's size in bytes. CPU time for camera, pose and batch planning is `mesh_plan_ns`. Encoding and submission times are separate.

From the checkout after building both release binaries, run `python tools/mesh_check.py FRESH_DIRECTORY --room` with an offscreen adapter. It moves the exports, removes the editable copies and compares Console frames at two sizes. Seed 2, neutral ticks 0 and 1: gold globe between cyan and pink blocks, opposite walls. At tick 179 compare both buttons held with only seat two held. The wrong mesh, material, parent position, winner label and camera must each fail a landmark even though the score agrees. The check validates any reported mesh allocations. If unavailable, it reports `UNKNOWN` and still checks the exports and pixels. Append `--require-allocations` to require Vulkan allocation evidence as well.

## Edit a scene in DevKit

With both executables together, run `ax-devkit copy workshop mine` in a writable folder. Launch `ax-devkit` with no arguments and drop `mine` or its `ax.toml` on the window. Starting in `mine` opens it directly. CLI commands bypass the window. Opening a project does not run its scripts.

The host passes private helpers only to the bundled Workshop, not to Game or project tools. `preview` runs the scene baker, `replace` splices a candidate using TOML spans, and `projectPoint` projects a position with the viewport camera. Preview and splicing charge the active Editor meter for the project input allowance before parsing. Projection, string quoting and single-token number validation charge per call. None can publish a revision or save a file. If the VM stops, a fresh Editor grant reads the same host document and history; uncommitted typing and drags are discarded.

Click a viewport label marked `+` repeatedly to cycle through overlapping records. The inspector shows the selected ID. Large windows may use a lower-resolution 3D preview. If the window itself exceeds the graphics budget, resize it to resume editing.

1. Select **New scene**, type `arena` and press Enter. Select `target`, type `50` and press Enter. Fields take replacement values; Escape cancels.
2. Select **Place pickup**, enter `west`, set `amount` to `25` and `pickup type` to `healthpack`. Repeat for `east` with `10` and `healthpack`. Save. These are project fields, not built-in pickup rules.
3. Select `west` in the hierarchy or by its viewport label. Use **Move X** to drag left or enter `-2` in the first Position field. Change `amount` to `40`. Undo and redo; `east` should stay at `10`. Tab or Shift-Tab moves focus; Enter activates. Orbit and zoom change only the view.
4. Save, close and reopen `mine`. The scenes are named region records in one `ax.toml`; each placement has a distinct ID and references the same mesh. From the parent directory run `ax-devkit check mine result` with a fresh output name. The separate Console reports scores `40` and `10` in `result/receipt/report.json`. The untouched starter produces no result.

For material editing, [duplicate Materials in Workshop](../README.md#change-a-material-in-workshop-on-windows) as `palette`. With the matching applications on `PATH`, you can also run `ax-devkit copy materials palette` and open the copy. Select `west`, then `material` → `red`. Save and reopen. `east` stays blue. From the parent folder, use the PowerShell check in the walkthrough or run `ax-devkit check palette colors` with DevKit on `PATH` and a fresh output name. In `colors/receipt/report.json`, `result.outcome.values` gives the packed RGB24 scores `16711680` for red and `255` for blue. This project declares `material` as a record reference and `base` as a number bounded by 0 and 16777215. The inspector offers records with integral base colors for this convention. **Mesh** attaches a catalog mesh or detaches it with **None**; it does not edit the source asset.

## Check the Game mix

```text
ax-devkit copy cue band
ax-devkit test band --scenario encore
```

Open `case-0/mix.wav` in the printed test folder. In [Cue Desk](../examples/cue/main.luau), a coin lands on the final beat of the 16-beat recording during a 12-tick correction. The music wraps once, changes level, stops and starts once on rematch. Expect a 2–1 score at tick 1525. `case-0/cues.tsv` lists the two music starts at ticks 0 and 1540 and the strikes at 85, 169 and 1355. In `band/encore.toml`, change 1355 to 1356. The next test should report tick 1355, frame 542000. Restore the plan. On Windows use `ax-devkit play band staged` for a live round. Tap Space or right mouse as the square crosses white.

Add `"audio":"encore.toml"` to a scenario in `tests.json` to check a [plan](../examples/cue/encore.toml) from the project root. DevKit passes the same saved bytes to Console on each run and compares the resulting WAV and cue log across correction, replay and straight play. Set `slot` to keep the same listener as the local roster changes. This works without a device or GPU. Use `--capture` as well for scenarios with frame checks.

[Pulse](../examples/pulse) checks its bank shot the same way. Run `ax-devkit copy pulse duel`, then `ax-devkit test duel --scenario bank`. The muzzle, rail and hit each start once at tick 1 after an intentional rest. Expect 6,000 stereo frames in `case-2/mix.wav`. To check a smaller window or retry the staged plan, run these commands from the test folder with the matching Console on your path.

```text
ax-console run game.axrom --replay case-2.axr --audio audio-2.toml --out heard
ax-console run game.axrom --replay case-2.axr --audio 1..4 --out attack
```

`heard/cues.tsv` gives tick, logical ID, asset name and kind. `heard/report.json` includes artifact paths and hashes, plan hash, listener, starts, confirmation lag in ticks and float peaks. See the Game calls for [moving effects](luau-reference.md#play-samples-in-update) and [music controls](luau-reference.md#start-a-soundtrack-in-update).

**Capture.** Add `--audio START..END` or `--audio FILE` to a run or replay. A pair of decimal ticks such as `0..15` always selects a range. A bare file name such as `0..15.toml` selects a plan in the current directory. Console advances playback through the lead-in, then mixes and saves the requested ticks without opening a device. Export runs at full speed by default, even for a paced recording. Add `--paced` to follow the 120 Hz clock. With `--replay`, that option requires a recording made with `--paced`. Every confirmed tick advances 400 frames. All ranges include the start and exclude the end. Frame numbers start at the beginning of the run. The WAV rounds the final mix to signed PCM16 and clamps it. Checks use stereo floats before clamping.

**Checks.** [bank.toml](../examples/pulse/bank.toml) shows version 1. Supply `start` and `end` in ticks within the run. Optional `slot` selects one listener. `cues` checks an exact ordered list of starts in this interval, each with tick, ID, asset and a loop boolean. Omit it to allow any, use `[]` for no starts. A continuing loop can still be audible. Each `[[peaks]]` checks absolute peaks against inclusive left and right bounds in a frame range. Use `every` to split it into equal windows and detect dropouts. An overshoot points to the first excessive frame on either channel. A missing peak points to the start of the affected window. For a signed landmark add `[[marks]]` with `frame = 400`, `value = [0.0, 0.0]` and a nonnegative `tolerance` appropriate to your recording. Clipping fails unless `allow_clipping = true`. Nonfinite samples always fail.

Mix plans share the 256 KiB allowance for editable test documents. Peak checks may scan up to four times the capture length, and the start log holds 16,384 rows. For a long match, choose the interval you need. For example, `--audio 35880..36000` captures the last second of a five-minute match. Ticks and PCM frame numbers stay relative to the start of the run. A game without samples or streams, a bad plan, an incomplete capture or unavailable output fails the command. Inspect `partial`, `audio.complete` when present and the artifact list before consuming results.

**Choosing a longer interval.** Look at `limits.audio` in `report.json` from a short capture of the same run. `available_bytes` is the space left for audio capture after mixer setup and any pictures already recorded. `capture_bytes` is the request, including the fixed cue and WAV buffers. Each tick adds 400 stereo float frames (`bytes_per_tick` is 3,200). Console checks the floats and writes the WAV one tick at a time. `max_capture_ticks` gives the audio capacity for this setup. If pictures are pending, both figures allow space to record the next one. Each picture you keep can reduce the space available for later ones. Smaller output dimensions won’t shrink the draw commands.

To capture the end of a long match, keep `--ticks` unchanged. If the interval is too long, `audio_memory` suggests a shorter `--audio START..END` ending on the same boundary. Retry in a fresh output directory. For a TOML plan, shorten its range and update affected checks instead. Console never shortens a request automatically. If even one tick cannot fit, try without other captures. If a later picture fails with `recording_memory`, shorten the audio, request fewer pictures, or split the run. Shortening the recording cannot fix a mixer that fails to load.

**Live playback.** In a game with audio started from the Windows launcher, open **F1 → Sound**. Use **Ctrl+F1** if the game uses F1. The [match continues](#local-controls-on-windows) while you adjust the sound on this PC.

- **Music** controls streamed and tracker music together. **SFX** controls samples, including loops. Use the buttons or press **Left** and **Right** on either row to adjust it in 10% steps. Each **Mute** preserves that row’s level.
- Console remembers both levels and individual mutes across games and launches. **F9** toggles all sound for this session. The mix keeps moving while muted. These settings stay out of other players’ audio, game state, recordings and WAV checks.
- If the output device drops out, Console tries the default device again. If the game stays silent, connect your device and choose **Reconnect audio device** in **Sound**.

For a command-line run add `--paced` and `--listen`, or use `--listen` with a paced recording. Use `--mute` instead to keep the device closed. The `run` command is silent by default. Without a device, Console mixes samples only for the ticks you capture. Voices, loops, fades and music decoders still advance on each confirmed tick, so a late capture begins at the same point as a full recording. Audio memory requirements and playback statistics still apply. [Window playback](#watch-a-recording) sends confirmed sound to the default output. With no usable device, playback continues silently and reports `device_unavailable`. The device report separates queue drops, underruns and the driver’s estimated output delay from confirmation lag. These counters cannot prove what someone heard.

The current host budgets 128 sample voices, eight concurrent music players including fades, and 27 queued device blocks. When full it keeps playing the existing sources and counts additional refused starts in `audio.mix.refused` for samples and `audio.music.refused` for music. A crossfade needs a free player. `audio.music` also reports starts, seeks, loop wraps, packets decoded, active and peak players, reserved bytes and decoder errors. The compressed packets and seek index stay in the resident cartridge. Each Opus player keeps two decoded packets (7,680 PCM bytes), independent of track length.

For [native tracker music](luau-reference.md#start-a-soundtrack-in-update), Console prepares a playback cursor per declared track before the first tick. To play the same score at two independent positions, give it two names in `[trackers]`. The ROM stores one copy. Each cursor needs its own decoded instruments and mixer state, up to eight cursors per score. Starting more independent clocks than prepared increments `audio.music.refused` and leaves existing music alone. `tracker_players` reports the prepared count. `tracker_bytes` is the additional resident charge, including setup scratch. A track that won't fit reports `audio_memory` at load. The audio device receives only completed stereo blocks.

Before playback the host queues enough ticks to fill one device request plus one scheduling tick. Scheduled remote playback adds the selected prediction window. Live private peers keep three extra ticks of audio even though the simulation can predict up to eighteen. A longer wait may leave an audible gap. With a 10 ms device request that means three blocks for local play or six at the normal three-tick remote setting. See `initial_lead_ticks` for queued ticks beyond the first at startup, `callback_us` for the latest request duration and `first_underrun_after_ticks` for the first gap, if any. An overfull device queue drops the incoming block. These provisional playback budgets need hardware qualification.

## DevKit workflow

On Windows, [open the project in Workshop](#export-from-workshop-on-windows) and edit Luau in an [external editor with Game completions](luau-reference.md#game-editor-setup). The same project files work with the command-line tools.

1. Declare [meshes and audio](adr/0004-cartridge-budget-and-export.md#export-a-script-project) in `ax.toml`. In **Assets**, refresh the import and check sizes or import errors.
2. [Place and edit two instances](#edit-a-scene-in-devkit) of the same mesh, then save. The [Luau example](#read-two-placements-of-one-pickup) reads `west.mesh` and `west.properties.amount` by ID.
3. [Run project tests](#run-project-tests) or choose **Run saved** to play in a separate Console. Stop play before exporting. [Export the saved project](#export-from-workshop-on-windows) and open the ROM in the matching Console.

[Clip scrubbing](https://github.com/nethercore-systems/nethercore-ax/issues/164), [cue audition](https://github.com/nethercore-systems/nethercore-ax/issues/165) and [mesh reference completion through reimport](https://github.com/nethercore-systems/nethercore-ax/issues/248) remain open. [The integrated arena check](https://github.com/nethercore-systems/nethercore-ax/issues/261) tracks verification through offline and peer play.

## Record one player on Windows

Use a solo game with a single button and the default bindings. With the matching apps beside your `solo` project, run `Start-Process .\ax-devkit.exe -ArgumentList 'play solo staged' -Wait -PassThru` in PowerShell. For a longer game, open the exported ROM with Console, select **Play locally**. Focus the window, release Space, then tap **Space**. The title shows one seat and counts ticks with a fresh press. Holding Space across a focus change requires releasing it before the next press. In this layout the mouse and F2 transfer are inactive. Solo games with multiple buttons can also use the mouse.

For a timed recording, `--split-kbm` uses the session's actual player count. After Play exits successfully, run these commands in the new `staged` directory. Expect 44 bytes per tick for one player, 158,400 bytes in `live/inputs.bin`, and matching input hashes and results in both reports.

```powershell
$live = Start-Process ..\ax-console.exe -ArgumentList 'window game.axrom --session session.json --ticks 3600 --split-kbm --out live' -WorkingDirectory $PWD -Wait -PassThru
if ($live.ExitCode -ne 0) { throw 'Recording failed. Check live/report.json.' }
Copy-Item live/inputs.bin,live/schema.json . -ErrorAction Stop
$replay = Start-Process ..\ax-console.exe -ArgumentList 'run game.axrom --session session.json --ticks 3600 --input-schema schema.json --inputs inputs.bin --out replay' -WorkingDirectory $PWD -Wait -PassThru
if ($replay.ExitCode -ne 0) { throw 'Playback failed. Check replay/report.json.' }
```

## Graphics on Windows

Choose **Graphics** in **My games** or on a game's setup screen. **Automatic** prefers a compatible high-performance GPU. You can select a GPU and backend for the next game window. Console remembers your preference on this PC. If that option is unavailable, it tries another compatible adapter. The monitor shows which one opened.

**Bloom** gives bright reflections and glowing surfaces a soft edge. It defaults to **Off**. Turn it on for the next game window you open from Console. Each PC in a match can choose independently. Light stays within each split view, and text and HUD graphics stay sharp. DevKit previews and command-line captures keep bloom off.

**MSAA** smooths the edges of 3D objects. Select **1x** (default), **2x** or **4x** for the next game window. Higher counts use more display memory. This setting is independent of bloom and leaves HUD pixels, shadows, DevKit previews and command-line captures at 1x.

The performance monitor shows the requested and active sample counts. Console uses 1x if the selected GPU cannot support the requested combination of color, depth and resolve. If display memory runs short, Console tries 1x before reducing resolution. Resizing the window lets it try the requested quality again.

Set **Performance monitor** here or press **F3** during play to cycle between compact, detailed and off for this window. The detailed view identifies the Console and, for games launched from My games, the ROM by the first 12 hex digits of their SHA-256 hashes. **F4** with the monitor visible copies the details. No player names, addresses or invitations are included. If a game button uses **F3** or **F4**, hold **Ctrl** with that key for the monitor.

FPS and p95/p99 measure the last 120 intervals between returns from presenting a frame. Simulation runs at 120 Hz. **Update** includes repeated ticks, **Game draw** records views and **Render** prepares GPU commands. Detailed timings are averages per presented frame. **GPU** samples GPU work when supported and reads **n/a** otherwise. **GPU wait** is time the CPU spent waiting for completion. Catch-up counts extra forward ticks beyond one per frame. Rollbacks and repeated ticks are separate. Compare the same scene windowed and fullscreen with **F11** and note both output and render sizes.

In a peer match, **F3** shows the connection and number of confirmed ticks. **Waiting for input** means this Console cannot advance until another input arrives. The detailed monitor and **F4** include match totals even if you turned the monitor on late.

- **Predicted ticks** are simulated ticks still awaiting confirmation. The peak can be high even when every prediction was correct. **Deepest rollback** counts the longest correction. Repeated ticks sum the work across corrections.
- **Match stalls** counts simulation attempts that could not advance. Polling for missing input does not add more stalls. A timed match can wait for its final input without a stall.
- **Added input delay** is the configured delay of zero ticks. Network travel time is separate. AX has no live latency or packet loss reading for this connection and adds no probes.

After a disconnect the launcher distinguishes leaving locally, a connection closing, a timeout and a connection error. A closed connection alone cannot tell you why the other Console went away.

## Local controls on Windows

### Pause a local game

Press **F6** or the **Pause** key during **Play locally**, or open **F1 → Pause game**. If the game uses F6, press **Ctrl+F6**. The Console freezes all local players and game audio together, even when the cartridge has no pause menu. You can resize the window or switch apps and the game stays paused.

Press the shortcut again or press **Esc** to resume. In launcher play you can also click the **Paused** bar. The game continues from the same tick. Time spent paused adds no catch-up steps. Release held controls and center the sticks before using them again. Esc during play returns to the launcher.

**Workshop Run**, **`ax-devkit play`** and live **`window --split-kbm`** accept the same pause keys. Only time you explicitly pause is excluded from the live test watchdog. A 3,600-tick test still gives you 30 seconds of play. Automated tests and recorded playback keep their usual timing.

Online matches keep running. A game can also offer its own menu or pause rules using [Start and Select](luau-reference.md#suggest-controls-and-show-live-prompts).

### Help and bindings

During a game started from the Windows launcher, press **F1** for shortcuts and choose **Controls**. If a game binding uses F1, F3 or F4, hold **Ctrl** with that key to use the Console command. Help shows the shortcuts for this match. You can edit your local players’ buttons after the round starts, including as a guest.

**Opening help leaves the match running**, including against AI and online. It frees the pointer and releases gameplay input for everyone on this PC. Menu actions stay out of the match. Press **Esc** to back out, then choose **Resume play** or press **Esc** on the shortcut screen. Release held buttons and center the sticks before using the new bindings. Click inside the game or press **F8** to resume captured mouse control. Command-line runs, timed recordings and replays do not open this editor.

Open the game in Windows Console and choose **Controls**. Use **Next player** to select a local player and **Next** to see more actions. When the author includes help, select an action to read the full description. For a button, choose an existing control to change or **Add another control**, then press the key, mouse button or assigned controller button. **Esc** cancels. **Backspace** removes the selected binding. A conflict names the other action so you can swap or cancel. **Reset** restores the selected player's defaults. Console warns before reclaiming a default button another player uses. Movement keys and Console shortcuts stay reserved.

Console saves changes on this PC for this exact cartridge and local control set, including when a friend hosts the same game. Replacing a ROM with a different build gives it separate settings. **Assign controllers** exchanges two players' control sets for this session. **Show online controls** shows only this PC's players. A guest can swap sets during invite review. To customize individual buttons before joining, open the same game from a file or **My games** first. A game can ship suggested controls. Your personal overrides stay on this PC. Games using [live prompts](luau-reference.md#suggest-controls-and-show-live-prompts) reflect those changes in play. Older games may have fixed instructions.

Local controls start when the game gets focus. Release held buttons first and move the pointer inside the window. In a [private playtest](peer-input.md#private-playtests), press **Enter** or **F8** when ready. The round waits for every Console to do this with all required pads connected. Timed keyboard and mouse recordings use the cartridge defaults without your saved changes. The game chooses its own views.

Try **Inputs** in Workshop or run `ax-devkit copy pulse arena` and `ax-devkit play arena staged`. In Pulse, player one steers with WASD, aims with the arrows, fires with Space or left mouse and guards with E or right mouse. Player two uses the left and right sticks, South and East. Guard to block a shot, release and fire back.

| Actions in declaration order within each kind | Keyboard and mouse | Standard gamepad |
|---|---|---|
| Vector | Physical WASD cluster, arrows | Left stick, right stick |
| Button | Space, E, Q, F, R, C, Z, X, T, G, 1 through 6. Mouse adds left, right, middle and two side buttons | South, East, West, North, LB, RB, stick clicks, D-pad up/down/left/right, Menu, View, LT, RT |
| Scalar | Requires a pad | LT, RT |
| Delta | Relative motion with Y up, wheel in units of 120 per notch | No default |

By default the keyboard and mouse share player one. In a solo one-button game use Space. For two to four local players with only one to five buttons, the keyboard stays on player one and the mouse belongs to player two, starting with **right**, then left, middle and the side buttons. In this split arrangement, F2 transfers a single right mouse binding between the first two players in a one-button game. With five local players, the keyboard and mouse stay together by default and the other four players get pads.

A game can keep the visible pointer inside the window or hide it for continuous mouse look. Press **Ctrl+F8** to free the pointer and keep playing. The match continues. Click inside the game or press **F8** to resume mouse control. The resume click won't fire a weapon. Switching away also releases the pointer. **Esc** leaves play and releases it. If Windows cannot grab the pointer, it stays visible and **F8** retries. See [mouse modes](luau-reference.md#choose-the-local-mouse-mode-in-draw).

When local play starts or you press F8, Console assigns connected standard gamepads in Windows list order to seats without desktop controls first, then to the remaining players in order. For four-player twin-stick play with one keyboard, connect three pads. Games with scalar actions need a pad per player, starting with player one. Only the first local player receives mouse movement. If another player can use the keyboard for every button, a mouse delta action alone adds no gamepad requirement. A gamepad cannot supply a second mouse. The title shows current Windows pad numbers. If a pad disconnects, the others keep their seats. Press F8 to fill vacant seats again. On focus return or rejoin, release held controls and center the sticks before pressing again. Keyboard and mouse taps can report both edges in a single tick. Windows pad polling can miss changes between reads.

A match supports 1–16 slots. Each Console supports up to four gamepads. A [game or mode](#players-on-one-console-and-in-the-whole-match) can set a lower local limit. A fifth local player needs a keyboard or mouse layout that covers the game’s controls. If a saved layout leaves a seat without controls or requires five pads, open **Controls** and reset the affected player or restore missing bindings. Console checks this before hosting or confirming a live seat. Games with scalar triggers support four local players. Use more Consoles for larger groups. Buttons above 16 have no live default. Mouse deltas belong to player one. The stick dead zone is 4096/32767 per axis, the trigger dead zone is 2048/65535. After calibration, a trigger button presses at 32768 and releases at 24575. Stick, trigger-axis and movement-direction remapping, full hardware qualification and Linux live play remain open.

In [private loopback](peer-input.md#host-and-join-on-windows-260), count only the seats on this Console, in ascending slot order unless you swapped controls. For example, with seats 2 and 4 in a two-button game, Space and E control slot 2 while right and left click control slot 4. With one local seat, a one-button game uses Space or the first joined pad. For several actions the keyboard, mouse and first joined pad all control that seat. Mouse buttons start with left click. **Controls** lets you switch guides when Play splits the mouse and keyboard and this Console has just one seat. Focus one window at a time. For simultaneous control on one PC use **Play**.

## Record two local seats in a Windows window

Use a fresh folder with the matching pair on PATH. Run the two windows separately. The [Pickup round](#race-for-one-pickup) uses one button per seat, a keyboard and a mouse.

```powershell
ax-devkit copy pickup race | Out-Host
ax-devkit play race keyboard | Out-Host
ax-devkit play race mouse | Out-Host
```

The 120 Hz clock runs for 30 seconds including unfocused time. Focus the window with the pointer inside. The title shows seat assignments, held state and the number of ticks with a press. Closing early aborts the recording.

1. In `keyboard`, hold only **Space** until the first score. In `mouse`, hold only the **physical right mouse button**. Each race takes 180 held ticks (1.5 seconds). Expect `result.outcome.values` of `{"1":1,"2":0}` and `{"1":0,"2":1}` respectively. Only the first confirmed score counts. Shorter taps can register both edges without moving.
2. Hold both, then release Space. With only the right button down, press **F2** to move the mouse from slot 2 to slot 1 at the next tick boundary. Both slots should be up until you release and press right again. Space stays on slot 1. On slot 1 either control can hold the action. Repeat the held-right transfer with Space up to return the mouse to slot 2.
3. Return to split controls. With Space down, switch focus to a safe window and back without releasing it. Both actions should be up. A fresh right click works immediately; Space must go up before it can press again.
4. Only with a safely removable mouse and a way to restore focus, hold both and unplug that mouse. Only slot 2 releases. Press F8 while disconnected. Reconnect with right held: slot 2 must remain up before and after pressing F8 again. Release right, then press it once; only now should slot 2 fire. Also try a fresh run with right already down on first focus: unplug before releasing it, reconnect with right up, press F8, then check that the first right press works. Use a new output name for each extra run.

After the window closes normally, open its `keyboard` or `mouse` folder. Keep `game.axrom`, `session.json` and the same Console. Copy the recorded inputs next to the ROM and replay without devices.

```powershell
Copy-Item -LiteralPath receipt/schema.json -Destination schema.json
Copy-Item -LiteralPath receipt/inputs.bin -Destination inputs.bin
ax-console run game.axrom --session session.json --ticks 3600 --input-schema schema.json --inputs inputs.bin --out replay | Out-Host
```

Compare `receipt/report.json` and `replay/report.json`. Look for matching Console, ROM, context, actions and input hashes, 3,600 updates, last confirmed tick 3599 and an identical `result` including its tick.

Windows raw events are timestamped on delivery against the drive's monotonic origin, not the hardware clock. Equal times retain delivery order. More than 4096 pending transitions and transfer requests aborts instead of dropping edges. The first bound keyboard event selects that keyboard until removal. Holding Alt, Windows or Ctrl when a gameplay key goes down reserves that press through key-up.

A laptop touchpad and a separate mouse share the same pointer and seat. Both can aim or scroll. If both hold the same button, it stays down until the last release. Unplugging one leaves the other's buttons and motion active. A pad on that seat can stay active throughout. Removing the last mouse binding in Controls also disables capture unless the game reads a delta action.

After plugging in a new mouse or reconnecting one, release its buttons and press **F8**. If a touchpad is already active, it keeps working. Releasing the touchpad cannot turn a button held on the new mouse into a fresh press. Moving or clicking the new mouse frees the pointer and shows the F8 prompt until you connect it. An arrival or unidentified removal also requires F8 for a device class that has yet to send input. F8 and focus recovery read the window thread's current message state. A button held at acquisition must return to neutral before it can fire.

Windows 11 (build 26200): `cargo test --locked --release --bin ax-console local:: -- --nocapture` exercises generated events across dispatch cadences. `cargo test --locked --release --test console unarmed_window -- --ignored` exercises a real unarmed window, recording, rejection and CPU replay. Neither demonstrates physical presses, focus recovery or unplug. Those checks remain pending; this is not hardware qualification.

## Embedding Game in a Rust executable

Call `ax_core::game::init_compiler();` as the first statement of `main`, before parsing arguments, opening files or starting application services. The [Console](../apps/console/main.rs) already does this. It opts the executable into running its own bounded compiler children. In a child the call handles compilation and exits; only the parent continues into application startup. Keep the executable and its directory trusted and stable.

Use `Game::start` for admitted source or `Game::from_rom` for a validated ROM. Without the bootstrap, both refuse compilation before spawning a process or starting a VM. A library that doesn't control `main` must leave setup to the executable, not register during a Game launch. Run `cargo test --locked -p ax-core --test game_embedding` for the [standalone host and unconfigured control](../tests/game_embedding.rs).

## Check a HUD color

Use these two calls in an otherwise empty `draw`, with no logical canvas. The first tints an opaque white texel. Both tints are packed **linear** `0xRRGGBBAA`. Frame checks compare the final **sRGB** bytes.

```luau
ax.sprite(1, 1, 1, 1, 1, 0, 0, 320, 240, 0xff766aff)
ax.text(2, "P1", 8, 8, 0x102441ff)
```

Export and run `ax-console run game.axrom --session session.json --ticks 2 --neutral --frames hud.json --out colors` with this `hud.json`. The first pixel checks the background and the second checks the P, with one byte of tolerance per channel. Substituting [255, 118, 106, 255] for the first color produces `pixel_mismatch`.

```json
{"version":1,"profile":"vulkan","view":"slot:1","size":[320,240],"frames":[
  {"at":"confirmed:1","pixels":[[25,25,[255,181,173,255],1],[8,8,[71,105,138,255],1]]}
]}
```

## Capture confirmed frames without a window

`run --frames` renders an ordinary ROM with the Console's mesh, tone mapping and bitmap passes. It does not invoke a window, read live input or give the game readback access. The editable [sphere project](../examples/frames/main.luau) uses the Pickup rules. Change its draw and export again to experiment; keep the original inputs and binary for comparisons.

From the checkout in Bash, build the pair with `cargo build --locked --bin ax-devkit --bin ax-console`. Use an absolute `CARGO_TARGET_DIR` if set. This example needs Python 3 for the script bytes and an available CPU Vulkan adapter. Use a private local filesystem with hard links. For a provisioned Lavapipe host point `VK_DRIVER_FILES` at its ICD manifest before running. On Windows use native backslashes in that variable. The second run deliberately points both loader variables at a nonexistent file.

```sh
set -eu
unset DISPLAY WAYLAND_DISPLAY
bin="${CARGO_TARGET_DIR:-$PWD/target}/debug"
work=$(python -c 'import tempfile; from pathlib import Path; print(Path(tempfile.mkdtemp()).as_posix())')
cp -R examples/frames "$work/source"
mkdir "$work/play"
cp examples/frames/{session,frames}.json "$work/play/"
python -B -c 'import sys; sys.path.insert(0,"tools"); from pathlib import Path; from pickup_support import MOVE_SCHEMA, recording; p=Path(sys.argv[1]); (p/"move.json").write_text(MOVE_SCHEMA); (p/"wait.bin").write_bytes(recording([(1,3),(1,2),(1,0),(1,3)]))' "$work/play"
cd "$work"
"$bin/ax-devkit" export source game.axrom
mv game.axrom play/
cd play
capture() {
    "$bin/ax-console" run game.axrom --session session.json --ticks 4 \
        --input-schema move.json --inputs wait.bin --frames frames.json --out "$1"
}
capture pictures
python -m json.tool pictures/report.json
if VK_DRIVER_FILES=absent.json VK_ICD_FILENAMES=absent.json capture missing; then
    exit 1
else
    test "$?" = 6
fi
python -m json.tool missing/report.json
```

The [request](../examples/frames/frames.json) draws slot 2 at 324×256. `pictures/frame-1.png` shows initial green at (226,128). Frames 2–5 show confirmed ticks 0–3: green at y=64, then blue at 192, 128 and 64. The lit sphere stays centered at (98,128). The project uses the default orthographic camera and no logical canvas. `missing/report.json` should show exit 6, presentation failure at −1, zero completed frames and no artifacts. Never accept a prior output directory or a missing receipt.

To save a screenshot from an existing recording, use the original Console, matching ROM and `.axr`. For the [late Pickup finish](#try-the-pickup-duel), save this as `frame.json` beside `game.axrom` and `case-2.axr`. You can leave the session, inputs, schema and schedule behind.

```json
{"version":1,"profile":"vulkan","view":"spectator","size":[320,180],"frames":[{"at":"confirmed:179","pixels":[]}]}
```

```sh
ax-console run game.axrom --replay case-2.axr --frames frame.json --out seen
```

Open `seen/frame-1.png` for the 0–1 finish. In `seen/report.json`, `identity.rom_sha256` identifies the game, `replay_sha256` identifies the exact recording and `capture.sha256` identifies the request. Each image in `artifacts` lists its tick, view, size and path. To see another angle, change `view` and use a new output directory. Add `--inspect confirmed:179 --watch score.2` to check the score in the same run. Pickup is silent. For a game with audio, such as Cue Desk, you can also pass its `--audio` plan to save the mix with the pictures. Replay picture export runs at full speed by default. For a paced recording, use `--paced` to follow the clock or `--listen` to hear the game as it runs.

- Use `--frames FILE` with scripted or neutral inputs, `--record PLAN` or `--replay FILE.axr`. A picture request cannot replace the recorded inputs or timing. Without `--frames`, `run` stays CPU-only. Request v1 is a JSON object. Like mix plans, it can use 256 KiB including whitespace. Console hashes the original file and counts the compact request toward the 64 KiB report. `software-vulkan` requires a CPU adapter; `vulkan` allows any Vulkan adapter. Select `slot:N` (one-based) or `spectator`, and a positive `[width,height]` up to 4096 per axis. One view fills the target; no split-screen crop.
- Select one or more distinct frames in order. `initial` means after init, before update 0. `confirmed:T` means immediately after update T, using an unpadded decimal tick in the run. Console uses the same corrected checkpoints as playback. It draws each selected frame once after confirmation, even when several ticks confirm together. A stall or redo adds no picture. Use `pixels` to specify `[x,y,[r,g,b,a],tolerance]` samples in top-left target coordinates, byte channels, absolute RGB tolerance in codes and exact alpha.
- The compact request and artifact descriptions must fit the 64 KiB report. Allow 32 KiB for the rest of the report and 1 KiB for each PNG, scene or index file. If the estimate is too large, remove optional readbacks or split the checks across requests using the same recording. For a bad tick, duplicate or invalid pixel, count frames and pixel samples from 1 in the file. Tick numbers and pixel coordinates start at 0. DevKit reports the same detail with the request filename.
- The host budgets one 8 MiB restore image alongside normal rollback. Selected ticks share existing history. Only their draw commands stay queued until rendering. Console reads back and writes one picture at a time. `limits.frames.padded_bytes_each` counts the display copy and any optional scene and index data in memory. `output_bound` covers losslessly compressed PNG files and requested raw attachments for this run. DevKit can also save a second set for comparison with on-time delivery. At 3840×2160 a PNG capture needs about 95 MiB for readback, packing and encoding, in addition to the render targets. Leave room for the files and the previous verified run until its replacement succeeds. Normal rendering work, upload and device limits still apply. GPU polling waits up to five seconds per drain; no second blocking map wait. If interrupted, discard any directory without a complete receipt and retry with a new name.
- Look up artifacts by role and tick, not array position. `frame` is a complete top-down RGBA8 sRGB PNG, single sample. `stride` describes the GPU copy, not PNG scanlines. Camera values are eye XYZ, target XYZ, signed vertical extent (negative orthographic height or positive perspective radians), near and far. `coverage` is target x,y,width,height. Bitmap coordinates map to `(origin + logical_coordinate × step) / denominator` per axis; `logical:null` means view pixels. `ax.rect` commands are not rendered pixels.
- Optional `texture:"scene"` writes the pre-tone-map linear scene before bitmap overlay as `frame-N.rgba16f` (little-endian half RGBA, skip padding after width × 8 bytes in each row). Optional `buffer:["indices",offset,length]` writes `frame-N.indices` from the first uploaded mesh, little-endian u32, aligned byte range, positive length up to 65536. Here the strides are 2816 scene and 1536 display; bytes 4–11 encode 1 and 2. No arbitrary resource names or guest handles.
- `capture` records the request and hash, required/effective capabilities and completed count, separate from the CPU recording identity. `graphics` identifies the actual adapter, driver, formats and sample count. Files publish individually without replacement, then `report.json` last. Exit 1 means completed mismatch; `first_difference` identifies the earliest failed check, including view, pixel, expected, actual and absolute delta for image assertions. Exit 5 includes host, map and device failures; 6 includes unavailable capabilities. A partial run may list already published files but never counts as a pass.

After a release build of both binaries, run `python tools/direct_check.py --frames fresh-directory` with Pillow and the intended software Vulkan driver. It checks a moved export, the original late Pickup correction, repeated, straight and replay captures, CPU-only parity, refused requests and wrong draws. It retains expected RGBA and absolute differences alongside the run folders. All pixels including edges count. Linear RGB uses `0.00015 + 0.005 × abs(reference)` and finite samples, display RGB allows one code for half/sRGB rounding, and alpha is exact. Windows SwiftShader with four subpixel bits failed the frozen sphere comparison (131 linear pixels and 11 display channels per frame, maximum three codes). The projected vertices need finer precision. The check keeps the reference and tolerances fixed.

The [headless Linux check](../CONTRIBUTING.md#headless-linux) uses `--linux-headless` to run the same comparison on Mesa Lavapipe alongside the sphere fixture, mapping and shader checks. For `slot:2`, see the initial image and confirmed ticks 0–3 under `frames.images` in `target/headless/report.json`. Paths are relative to the temporary corrected run. Each tick includes a 324×256 sRGB PNG, linear RGBA16F rows with a 2,816-byte stride and two little-endian indices at byte offset 4. On failure, look in `target/headless/failure/` for the first affected tick.

## Inputs and receipt v1

Start with the command and ROM. Put named options in any order, then finish with `--out NEW_DIR`. For [window playback](#watch-a-recording) use `--replay FILE` alone as the input source or add `--record PLAN` to a script. For a scripted session, choose either `--neutral` or both `--input-schema` and `--inputs`. Only `window` on Windows also accepts `--split-kbm` for live input. It is already paced. Use regular files in the working directory and a new output directory name. Start each name with an ASCII letter or digit. The rest may include ASCII letters, digits, dots, underscores, hyphens and interior spaces. Quote names with spaces, as in `ax-console run "Dusk ROAD.axrom" --session session.json --ticks 14 --neutral --out first`. Use at most 128 bytes and avoid device names, trailing spaces and trailing dots. No symlinks, reparse points, path components or concurrent changes to the directory. Windows inherits its permissions. Linux needs `/proc/self/exe` to identify the running binary.

- The [project](../examples/pickup/ax.toml) declares actions and a starting distance in [manifest schema 6](adr/0004-cartridge-budget-and-export.md#export-a-script-project). Every script declares its own ordered names and kinds in JSON v1. Both must match exactly before any sample decode or guest execution. Neutral generates zeros. Supply exactly `ticks × player_count × 44` bytes for a script.
- Session v1 requires every field shown. Use 1–16 ordered slots numbered from 1, a declared mode/layout, all null teams or assigned team IDs (1–255), a 0–65535 seed, up to 32 integer parameters (signed 32-bit, valid AX IDs), and one starting value per seat. The input schema, expected result and session setup each allow 16 KiB. Only the Base64 characters of admitted saves are extra. See [testing with saves](#testing-with-saves).
- In `ax.toml`, declare `match = [[3,2,1]]` under `[modes]` once for three players on teams of two and one. Sessions with `"teams":[1,2,1]` pair seats 1 and 3. With `"teams":[1,2,2]`, seats 2 and 3 play together. Both use the same layout. Adding `[3,1,2]` would repeat it because the order of team sizes does not matter.
- The complete package must fit in 16 MiB. The expanded entry, including linked modules and their generated code, shares the 512 MiB resident pool with the manifest and other assets. `compiler_input_bytes` estimates worker input, which has its own 128 MiB limit. Compiler memory, time and output can run out earlier.
- DevKit checks the complete linked program before publication. The CLI uses a disposable compiler process. Workshop runs Refresh and Export in a disposable process with a memory allowance based on available host resources and 60 seconds for the entire job. After admission the Console runs the pinned compiler in a fresh copy of itself. Keep the installed binary and its directory trusted and stable. In the CLI and Console compiler workers the wrapper and entry share a 128 MiB process limit (Linux address space, Windows job commit), one CPU second and a separate five-second watchdog. These host limits allow for process startup and compiler scratch; they are not deterministic simulation units. Windows also samples process CPU time every 10 ms and checks it at reply. Scheduling and OS accounting can delay termination. Only the child's private, bounded reply (at most 4 MiB) supplies code; there is no file cache or fallback.
- `compiler_stopped` (exit 5, phase `compile`) means the host could not set up or complete bounded compilation, not a guest fault or proof of a particular quota hit. Check that the host permits child processes and OS limits, then retry with a fresh output. If only one entry fails, simplify large expressions or generate literal tables procedurally. Syntax errors remain `invalid_source` (exit 3). The Game VM starts only after compilation succeeds; its 8 MiB heap, phase-specific work allowances and five-second call watchdog are separate.
- Request 1–65,535 scripted ticks or 1–4,096 ticks with `window --split-kbm`. [Direct peer recordings](peer-input.md#peer-receipt-v1) accept the same script lengths, with eight ticks for GPU readbacks. The host allows up to twice the requested tick count for attempts and for updates including repeats, with at least 8,192 of each. It stops at 32 consecutive stalls or the elapsed drive limit in `limits.timeout_seconds`. Both paced and unpaced runs and replays get 60 seconds plus the duration of the ticks beyond 4,096 at 120 Hz, rounded up to whole seconds. For example, a 64,800-tick match gets 566 seconds. DevKit allows another 15 seconds per Console process for startup and reporting. Only forward updates count toward completion. `restores`, `max_depth`, `resimulated` and `stalls` measure separate work. Local seats don't simulate late delivery.
- For `host_fault: watchdog (game)`, read `detail` in the receipt or the DevKit summary. **Total drive time** covers the whole run, including waiting and repeated updates. **Game update took … (callback limit …)** times a single call. Load, init and draw use the same per-call guard. Each message includes elapsed wall time and the applicable limit. A timeout on a busy host can move between ticks. Check `peak_update_work` separately for the deterministic work budget.
- Require exit 0 and a complete `report.json` (UTF-8, at most 64 KiB, published only after writing). `identity` includes hashes of the executable, ROM, source rules, resolved session (including any cartridge defaults), ordered actions and sample bytes plus runtime, rate, prediction and capability settings. On an invalid session document, `identity.required` still includes `draw_rects` for `draw`. Only `cpu_game` is effective, and the receipt has no views. For `run`, `session_file_sha256` and (when supplied) `schema_file_sha256` identify the exact input files even without `--record`. Keep the original inputs and binary for reproduction; the receipt is not a recording. No cross-build promise.
- `graphics.cpu_artwork` compares allocated mesh, sky and atlas payload bytes before upload (`decoded`) and after completion (`retained`). When uploads drain, Console discards the CPU vertex, index and pixel buffers. It keeps embedded rig data, including its original allocation if the rig could not be separated at load. The resident ledger also covers directories, shared rigs, animation, audio and other assets. Check its peak for upload pressure. Declared atlases upload at setup (`atlases_uploaded`), so the first HUD can report `texture_upload: false`.
- Standalone `check-texture` without `--size` with meshes or skies on Vulkan can include `graphics.mesh_allocations`. Each sample gives `[live count, summed bytes]` for `vertices`, `indices`, `images`, `skies` and the shared 1 × 1 fallback cube `sky_placeholder` from wgpu's labelled suballocations on one device. Compare `before` installation, `pending` after preparing uploads and before the final installation drain, `first` and `last` completed frames, then `after` dropping retained meshes and skies and draining again. Compare `after` with `before`, not with AX's `unloaded` charges. Missing or null observations mean unknown, not zero. These snapshots exclude staging and other targets; they do not measure VRAM, peaks or allocation identity. `python tools/mesh_check.py NEW_DIRECTORY --room --require-allocations` requires this evidence for every texture check and compares shared and distinct images.
- A `gpu_wait` failure concerns presentation. `limits.gpu_wait_seconds` applies to each wait for submitted GPU work. It is separate from `call_timeout_seconds` for Game code and `timeout_seconds` for the run. On a failed frame, check the elapsed wait and adapter in `detail`. Try a smaller image or check software rendering throughput. Use a fresh output folder for the retry.
- A `device_error` (exit 5) reports the first GPU failure category, the stage where Console noticed it and the adapter. For presentation failures it also gives the number of frames submitted when Console detected the problem. A delayed callback may concern an earlier frame. Check `detail` for validation, memory, internal or device loss errors. If setup fails or a device error interrupts `check-texture`, Console checks the remaining Game draws without submitting more frames. A faulty draw still identifies its tick. If the draws succeed, the graphics failure stands. A missing adapter reports `adapter` (exit 6).
- Exit 2 means invalid input; 3 invalid ROM, source or callbacks; 4 guest error or budget exhaustion; 5 host, I/O, timeout or stall failure; 6 unsupported required capability. Where writable, failures return `partial: true`, a safe reason, field, phase and relevant zero-based tick, without a winner or guest logs. Invalid output or publication failure can leave no report. Stdout is silent; stderr is bounded to 4 KiB. Use a different output name for retry.
- In a split window, a failed update reports the tick it attempted. A failed draw reports the tick whose state it drew, or `null` before the first update. Once the window is active, a fault retains the observed capabilities, including `standard_mesh` if a recorded view used it. Neither fault publishes an input recording.

[ADR 0028](adr/0028-cpu-player.md) separates CPU reproduction from media capture. The split window writes only the input schema and canonical samples alongside the receipt, not a correction timeline or media capture.

## Check the distribution

Only Nethercore AX Console and Nethercore AX DevKit ship ([ADR 0029](adr/0029-production-applications.md)). From a fresh native target directory run `./tools/check.sh ci` first. It checks the workspace inventory and negative controls and provides the deliberately mismatched debug Console. It must not prebuild release dependencies: [CI](../.github/workflows/check.yml) records cold query compilation, verifies the pair's SHA-256 after release tests and reuses those binaries. To run just the release handoff after preflight, outside a cold measurement:

```sh
cargo build --locked --release -p ax-core --bin ax-console --bin ax-devkit
python tools/console_check.py "${CARGO_TARGET_DIR:-target}/release"
```

Use a system temporary directory outside the checkout. The check creates the native Dev archive, verifies its contents and runs embedded projects from the extracted `apps` folder with an empty PATH. Only `ax-console` and `ax-devkit` (`.exe` on Windows) belong in that folder. The Windows checks also run Console from its standalone ZIP. Additional process controls deliberately put a decoy Console on PATH. The check prints revision, application and ROM hashes, exits and scores. It does not qualify Explorer, graphics, physical controls or a human playtest.

The temporary installations are removed on exit. Add `--archives target/dev` to retain the checked archives and `receipt.json` in a fresh directory. The receipt records the revision, target, byte lengths and SHA-256 values of the applications and archives. See the [CI handoff](../CONTRIBUTING.md#dev-archives) for retention and eligibility.

For the isolated [binary regression](../tests/console.rs) and [compiler controls](../apps/console/compile_tests.rs), run `cargo test --locked --release -p ax-core --bin ax-console --test console -- --nocapture --test-threads=1`. These check detached launches and pacing, refusal before Game load and recovery with the same ROM.

On a Windows desktop with a GPU, run `cargo test --locked --release --bin ax-console desktop::idle_surface -- --ignored --exact --nocapture --test-threads=1` to check window presentation and resource release.

CI also [compares the confirmed Pickup races](core-vm.md#replay-pickup-on-both-hosts) on Windows and Linux. The following internal tools stay outside the distribution.

- `copy-floor` and `tools/compare.py` measure raw byte copies independently of gameplay.
- `fixtures/material-inspector` retains the sphere reference, roughness test and #171/#176 checks until an ordinary material project (#206/#27) reproduces those observations. It isn't a shipped editor.

When coverage transfers, remove redundant fixture targets, scripts, selectors and instructions together. Keep independent oracles. These migrations do not block distribution checks.

### Shared widgets

The [Game menu](../examples/menu/main.luau) uses the same row layout and focus logic as the launcher. In `update`, call `ui.update` once with canonical actions. In `draw`, resolve focus and call `ui.frame(row, skin, drawTile)` with nine row-major colors. The corners stay one logical pixel wide and high. The edges and center stretch to the row, and zero skips a tile. Selection belongs to the game. Moving focus alone does not change it.

After editing widgets, copy `apps/shared/widgets.luau` to `examples/menu/widgets.luau` and run `cargo test --locked --test console menu_widgets_match_shared_source`. This vendored module keeps the editable Game self-contained; neither application loads it from the example.
