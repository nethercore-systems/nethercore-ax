# Development peer input (#29)

[Host codec](../src/peer.rs) for [ADR 0006](adr/0006-gameplay-lifecycle-and-multiplayer.md). These widths, windows and ordered-delivery policy are provisional, not a public protocol or permanent machine limits.

## Trust and setup

The host assigns a fresh session ID, session-local peer handles and an ordered list of `(Game slot, owning peer)` pairs. `Endpoint` is **trusted input from outside the packet**. A transport must authenticate the session, sender and integrity of the exact bytes together, distinguish setup from play, and bind the connection to this agreement. Never infer identity from an address, the packet header or an unauthenticated claim. Never reuse an ID across matches or changed agreements. The offline fixture supplies these facts directly. No channel authentication, proof of remote execution, anti-cheat or delivery mechanism is implemented here.

`Setup::new` takes the host's local packaged ROM, build compatibility digest and resolved Game context. Console offers the SHA-256 of its own executable. It can also recognize [one qualified counterpart](#matched-console-releases). The normal reader checks the manifest, complete mode/team layout and bounded parameters under its reservations. Slots must be exactly 1 through player count, as exposed to Game. An owner can have multiple seats. Physical routes are local only.

Exchange one exact 171-byte offer per peer: codec `u8 = 1`, match contract `u16`, session `u64` (little endian), then five 32-byte digests: build, complete ROM, expanded rules source, ordered actions, match. The last four use SHA-256. Actions use the Console's compact JSON array of `[name,kind]` pairs. Match uses compact JSON `[contract,mode,count,slot_owner_pairs,teams,seed,params]` with null for no team and keys sorted by the Game parameter map. Only digests travel, not JSON. No account, platform, device, save data or local perspective enters this agreement.

`agree` requires one matching offer from every other distinct owner. `agree_with_companion` also permits an exact copy of that offer with the verified companion’s executable hash in the build field. It compares borrowed bytes without decoding peer collections. Only success yields `Peers` and access to `start` for the admitted ROM, roster and schema. A mismatch drops the candidate and releases its reservations before creating GGRS history or initializing Game. Digests check equality; they do not authenticate a sender.

## Play

One seat per packet. No padding, trailer, sender claim or repeated setup data. Integers are little endian.

| Offset | Field |
|---:|---|
| 0 | Codec version `u8 = 1` |
| 1 | Session `u64` |
| 9 | Game slot `u8`, owned by the authenticated sender |
| 10 | Per-slot batch sequence `u32` |
| 14 | First tick `i32` |
| 18 | Tick count `u8`, 1–18 |
| 19 | Consecutive [44-byte action samples](adr/0002-player-input.md#development-sample-209) in ascending tick order |

Sequence and tick start at zero per slot. Require the exact next sequence and contiguous range; advance by one and by count respectively, only after every sample passes schema validation. The exclusive end must fit a signed GGRS frame. Sequences cannot wrap first. Require the whole batch within ±18 ticks of the host's next forward frame, never a replay cursor. The batch and both margins use the existing maximum prediction window to bound work without adding a second history. Stop before frame exhaustion. Reject duplicates, overlaps and gaps; an ordered channel must retain/retry unchanged bytes rather than resample or skip missing input.

Cap input at 811 bytes before buffering. `receive` validates into fixed storage; failure returns no partial batch and cannot advance a cursor, Game or history. [GGRS](adr/0009-input-prediction.md) still owns prediction and rollback. Its socket here is trusted in-process only. The correction test submits decoded samples at their owning fixture endpoint and delays one submission. It does not decode untrusted GGRS messages or implement the two-process transport (#223).

## Reproduce

`cargo test --locked --release --test peer_input -- --nocapture --test-threads=1` runs the [offline controls](../tests/peer_input.rs). The ordinary Windows and Linux workspace tests include the same hand-specified golden batch. Mouse and pad events are synthetic.

For `arena16` (`fire:button`, `move:vector`, `brake:scalar`, `look:delta`), one sample per packet is the worst overhead: 19 + 44 = **63 bytes/player/tick**, **1,008 bytes/tick** for 16 seats. The test sums actual packet lengths across 1,024 ticks and times encode plus admission, including assertions, for two logical peers. Count each original packet once, excluding setup, transport framing, authentication, retransmission and fan-out. This is not a network throughput or latency result.

## Matched Console releases

Identical executables pass the build check without a list. A release can ship the same 144-byte `ax-console.pair` in both archives. Only Windows x64 and Linux x64 check it. Missing, invalid or stale files leave the identical-executable rule in force. The list qualifies a combination of builds for trusted playtests. A peer can misrepresent what it runs. Local diagnostic identity and replay checks always use the actual local executable.

For release qualification, generate a fresh Ed25519 key offline. Set `AX_PAIR_PUBLIC_KEY` for both Cargo builds to the unpadded URL-safe Base64 of the raw 32-byte public key. Keep the signing key in the release process only. Sign the 80 bytes formed by `AX.console.pair`, byte 1, then the raw SHA-256 hashes of the Windows and Linux Console executables in that order. Append the 64-byte signature. Discard the key. Distribute only the exact executables and list that passed mixed admission, transfer, rollback, confirmed result and refusal checks.

An invited host checks each joining build. The offer names the host and the other build in use, repeating the host hash for a single build. Each guest checks both against its own release before approval or download. All routes also check the exact offers before Game starts. When builds differ, Ready binds SHA-256 of `AX.direct.paired.1`, the 171-byte offers in ascending owner order, then the common diagnostic digests and agreed schedule. There is no extra network round trip.

## Private playtests

Extract the same Console release on each computer. You need Windows to use the interactive launcher, join with just Console and a private invite, or play with live local input. The host supplies the exported cartridge. Windows x64 and Linux x64 builds from a [matched release](#matched-console-releases) can run together in a trusted session with the same `ax-console.pair` beside both executables. On Linux, use the [scripted headless peer commands](#two-consoles-on-a-private-lan-30) with your own local inputs and schema. Every guest needs a route to the host. AX runs without a public lobby, account or hosted service.

Choose a connection before offering the game.

- **Host on the same network** uses the host’s private IPv4 address. Select `127.0.0.1` only for windows on this PC.
- **Host over the Internet** uses one TCP port, normally `42670`. AX suggests the local IPv4 on the interface Windows would use to route off the local network. It never contacts an address lookup service. Select **Change** if the suggested address belongs to a VPN or another adapter. For a public IPv6 address all guests need IPv6 connectivity. For a host behind an IPv4 router, forward that port to the selected local address and paste the router’s public IPv4 address. To choose another port, paste `IP:PORT` and forward that same port. Use only a network you control. AX never changes the router or firewall. If your ISP shares a public address or inbound traffic is blocked, another player may need to host. Remove temporary access after testing.

1. Open the `.axrom` in Console, or drop it into Workshop and choose **Open in Console**. Choose **Play with friends**. Console selects a multiplayer group if needed. Use **Match settings** for the mode, player count, team assignments, seed and game parameters. For two players use **Swap online player** to change which seat belongs to this Console. With four, **Network seats** starts with two per machine. Select **Consoles** once for 2+1+1 or twice for four solo machines, then **Apply seats**. The game controls shared and split views.
2. Pick the connection above. For forwarded IPv4, **This PC** must match the router’s forwarding target. Paste the router’s **public IPv4** separately. Choose **Start hosting**, allow Console through Windows Firewall on your trusted network if prompted and leave that screen open. Listening locally does not prove the port is reachable from outside. Verify the invite address, choose **Copy private invite** and send the whole code privately. Anyone with it who can connect can claim a seat and keep or redistribute the game. Keep codes out of logs, screenshots and public issues.
3. Each guest pastes the private invite with **Ctrl+V** on **My games**, or opens **Join playtest** and selects **Paste invite from clipboard**. Check the address, then **Connect**. Everyone needs the same release. Connections fill the remaining Consoles in arrival order.
4. On the guest screen, check the host, game, size, build and seats. **Match details** shows the host’s mode, teams, seed and game parameters. **Check game build** shows the full SHA-256 and any proposed LAN peers. Compare it with the host if unsure. **Decline** cancels the offer for everyone. Choose **Save to library and play** to keep a copy, **Play once** to use memory only, or **Join with my copy** to reuse verified bytes without a transfer.
5. Before hosting or accepting, use **Set your name** or **Names and controls** for optional display names. On a shared PC, choose **Assign controls** and select two players to exchange devices. These settings last until you close Console. The keyboard goes to the lowest local seat by default. Check the players and route on the ready screen. Your seats appear in green with a **>**. Connect any required gamepads, focus the window, release held controls and press **Enter** or **F8**. The round waits for everyone. If a controller disconnects, plug it in and press **F8** to reconnect. See [controls](console.md#local-controls-on-windows).
6. During play **F1** opens shortcuts and local **Controls**. Use **Ctrl+F1** if the game uses F1. The match keeps running while you edit. **Esc** backs out of the menu. In the game, **Esc** disconnects. To host again after leaving or a drop, choose which build to offer.

   - **New or replacement game.** Reopen the intended ROM in the same Console, even if its file path has not changed. Choose **Play with friends** and check **Match settings**. With the same player count, an active room suggests the last confirmed seat layout. Check **Network seats** and choose **Apply seats** if needed. Pick the connection, then choose **Start hosting**.
   - **Last confirmed build.** From **My games**, choose **Resume your room**, then **Host last build**. This offers the last confirmed version, not the current file on disk. It does not resume match progress.

   The room keeps the last confirmed build even if the file changes or a replacement drops before its first confirmed tick. The replacement takes its place only when it reaches its first confirmed tick. If the room’s first game drops before any tick is confirmed, **Host last build** is unavailable. Reopen the ROM and follow the new game steps instead.

   While the host is offering the game and the invite is valid, guests select **Rejoin playtest** and review the build. They take seats in connection order, so check who has each seat.

   **Stop hosting** stops new joins. **End room** discards the invite and previous build. Invites expire 15 minutes after creation. After expiry or a network change, copy a fresh invite. No listener stays open between offers.

### How the room connects

The invite pins a fresh TLS certificate. It does not establish a real-world identity. Only join people you trust. The host proposes the validated match setup for review. Once everyone approves, the host sends the roster to all guests before sending the ROM (at most 16 MiB) to those who need it. A guest with a matching length and SHA-256 can check their copy while others download. Both paths run normal admission on exactly those bytes. **Game checked** means this Console is ready to join. You can still cancel while the group finishes setup. Names are optional, visible to the group and limited to 16 printable ASCII characters so the full roster fits. They stay outside Game, replays and saved library records. For a cartridge without a title, **Share as** shows the display name guests will see and save. It comes from the file name without the extension or a previous share. Rename your file before opening it if you want a different label. Source files, editor tools, device access and local directories stay on their own PCs.

- **Direct** keeps the encrypted connection for two Consoles.
- **LAN mesh** connects each pair in a private LAN group of three or more. Each link must pass an authenticated exchange before the whole group switches. As in provisioned LAN play, game inputs on this mesh are authenticated and unencrypted. Only use this on a trusted LAN.
- **Via host** keeps one encrypted connection per guest when a LAN link is unreachable or the room uses one advertised port. No guest listener or guest address exchange is needed for Internet rooms. The host sees guest inputs and forwards only rows that pass sender, seat, session, order and sample checks. This adds a network hop between guests. A bad credential, changed game or invalid packet stops setup or play.

The route stays fixed during a match. Every Console runs the simulation and checks the confirmed inputs and result. A lost player ends the round without filling in missing inputs. Reoffer to try again.

Console accounts for compressed packages separately from decoded assets and reader scratch. One room can retain the previous game and one replacement (up to 32 MiB together). Reoffering the same stored game shares its bytes. A cancelled transfer stays charged until its worker releases the buffer.

Receipts name the route in `identity.transport` (`direct_tls`, `direct_tcp` or `player_relay_tls`). Wire byte counts cover agreement through completion, including forwarding. They exclude setup probes, ROM transfer, TLS and network overhead. The forwarding host also reports `peer.relay_inputs`. It counts input broadcasts, the records and plaintext bytes addressed to guests, and application writes. One write can carry several records. System calls and network packets can differ from both counts.

In a paced room the host sends all available inputs before it waits for a missing guest or starts another catch-up tick. It combines at most one row per destination, up to 975 bytes for 15 other seats. Blocking exchanges send each record immediately. `peer.room_peak_bytes` tracks peak plaintext held across the current incoming record, deferred records and queued output. A receiving guest can defer up to one prediction window of records, each at most 947 bytes. OS and TLS buffers are separate.

### Scripted invite checks

A trusted parent can test the handoff with the [same Cue recording](#two-consoles-on-a-private-lan-30) on Windows or Linux. Each participant needs its own schema and local inputs for this check. The guest starts without a ROM or session file. Use one release across all peers.

```text
ax-console peer game.axrom --session session.json --share HOST_IPV4 --owners 0,1 --input-schema schema.json --inputs local.bin --ticks 1555 --paced --out host
ax-console peer --receive ROM_SHA256 --owner 1 --input-schema schema.json --inputs local.bin --ticks 1555 --paced --out guest
```

For a single-port room, add `--advertise IP:PORT` or `--advertise [IPV6]:PORT` to the host command. `--share` names the local interface. The certificate uses the advertised address. For a private test on this machine use `--share 127.0.0.1 --advertise 127.0.0.1:0` to select an available port. The guest command stays the same.

Read a little-endian `u16` byte count and exactly that many ASCII bytes from the host's private stdout pipe. Start each guest and forward the header and code intact to its private stdin pipe within five seconds. Never log this pipe. Supply the expected 64-digit digest independently for consent. Use consecutive owner IDs from zero, one per seat. For example, `--owners 0,0,1,2` needs guests with `--owner 1` and `--owner 2`. Give each the corresponding seat inputs. Compare the same confirmed traces, outcome and publication count as in the provisioned check. A wrong expected digest must decline before transfer, with no initialized match or result.

On Windows, using `--live` instead of recordings on every invited Console with no tick limit enables the same ready screen as the launcher. The group has up to 15 minutes from establishing gameplay connections to get ready. Press **Esc** to leave. A timed run (even one timed peer) starts automatically for unattended checks.

## Host and Join on Windows (#260)

1. Open the exported ROM and choose a multiplayer group. Open **Advanced** to check the seats or change **Match settings**. For a two-player match, **Swap** selects player 1 or 2. With more players open **Network seats**. Choose the number of **Consoles** first, then select a seat to move it to the next Console. Each Console needs at least one player. Choose **Apply seats** or press Esc to discard the edit.
2. In **Advanced**, select **Test in … windows on this PC**. The launcher opens one copy of the same executable for each other Console on this Windows desktop. The host is Console 1. Each invited window shows its number. Open the same ROM there and select **Join**. For that exact ROM the host's mode, teams, settings, seed and seats are preselected. If testing with an explicit session file, select it under **Advanced** in every window. The game chooses whether local players share a view.
3. For 16 players the default assigns four to each of four Consoles. For four players, the default gives players 1 and 2 to Console 1 and players 3 and 4 to Console 2. Select **Consoles** once to give player 3 and player 4 their own windows. To try 1 and 3 together, move player 2 to Console 2 and player 3 to Console 1. Check that all windows agree on every seat. Conflicting assignments stop the match before Game starts.
4. Each window checks its cartridge, session and optional recording before opening an invitation or sending ports. Correct a local file error in that window. To try a mismatch, load a custom session with a different seed in one window. After the error, reopen the files in the same windows, correct the seed and select Host **before** Join. A refused agreement keeps only the private launcher connection for retry with the same roster. Changing the host assignment issues fresh invitations.
5. For games with several actions, open **Controls** before starting. If **Play locally** splits the keyboard and mouse and you selected just one local seat, the guide lets you switch between Play and loopback bindings. Each game window lists its own seats. Focus it, put the pointer inside, and release held controls. Local controls use the [Play bindings](console.md#local-controls-on-windows) in ascending local slot order by default. With seats 2 and 4 in a one-button game, Space moves 2 and right mouse moves 4. With one local seat in a multi-action game, keyboard, mouse and the first joined pad control that player. In Pickup hold Space to move. In Pulse drive with WASD, aim with the arrows, fire with Space and guard with E on a US keyboard. Switch windows to control the other player. Losing focus releases input. For simultaneous control use **Play locally** or choose matching seat recordings under **Advanced** before testing.
6. Press **Esc** or close a game mid-round. The other Consoles should report disconnection on the next exchange or timeout without publishing a partial score. In each launcher choose the same ROM and **Play locally**. Check the initial positions, no held controls or old flash, both local bindings, reset and return. Close unneeded launchers normally. A subsequent Host starts a new invitation.

System handles files and pairing. Each invited process receives its window number and the suggested seat layout. Each publishes one bound port per other Console on private stdout. The host sends a fresh session and a separate ticket for each pair on private stdin using OS randomness. Keys stay out of files, arguments, environment, Luau and diagnostics. [Authenticated loopback](#consoles-on-private-loopback-223) checks identity and the complete roster. Two unrelated launches cannot connect.

Take the time you need to choose files. Join waits for everyone. **Cancel** or **Esc** stops waiting. Cancelling Host releases the invitation. An invited window that has already selected Join closes on cancellation or loss of its private pipe. Once paired, each network exchange has a five-second deadline. Before Join it can still run a local game and return to the invitation.

**With live input in every window and Delay tick off, play until you leave.** A confirmed score can lead to a results screen or another round. The launcher imposes no match timer. Each Console draws its own view without generating a spectator trace. Each window sends its local inputs once per tick. If a player reaches the prediction limit the simulation waits while the window still handles events. Esc disconnects the group. Local Play needs no transport.

**For a repeatable result**, open **Advanced** and select one recording per Console with the same number of ticks, from 1 to 65,535. Pack one 44-byte sample per local seat in ascending order for each tick. Changing seats clears the recording, as does losing an invitation before Join. A host cancelling and retrying with the same seats keeps the selected recording. The recording, decoded samples and ROM acquisition share the 32 MiB temporary memory pool. Long recordings with several seats may need fewer ticks to fit. A single recording can also set the length for a live opponent with Delay tick off. With a manual delay and no recording a seat uses the timed 4,096-tick demonstration. All Consoles must choose the same delay and leave at least one later tick for correction.

### Repeat a correction

Run `cargo test --locked --release -p ax-core --test direct_peer peer_hud::confirmed_round -- --exact --nocapture --test-threads=1`. It prints the score and hashes, then releases its private files. For the same manual check in an empty folder, use the matching apps on PATH and Python 3.

```python
from pathlib import Path
from subprocess import run
from struct import pack
run(["ax-devkit", "copy", "pickup", "source"], check=True)
main = Path("source/main.luau")
main.write_bytes(main.read_bytes().replace(b"local reward = 1", b"local reward = 2"))
run(["ax-devkit", "export", "source", "pickup.axrom"], check=True)
Path("duel.json").write_bytes(Path("source/session.json").read_bytes())
Path("schema.json").write_text('{"version":1,"actions":[{"name":"move","kind":"button"}]}')
for name, end in [("hold", 182), ("release", 179)]:
    Path(name + ".bin").write_bytes(b"".join(
        pack("<QQQ20x", t < end, t == 0, t == end) for t in range(182)))
```

Keep `pickup.axrom`, `duel.json`, `schema.json`, `hold.bin` and `release.bin` together in a fresh player folder. Use the same prebuilt Console throughout.

- Seed 2, `pickup-duel`, teams 1 and 2, null saves, `spawn_distance=60`. Before Host and Join choose **Choose seat recording** in each launcher. This replaces only that seat’s Space input with #223 samples, one 44-byte row per tick, validated against adjacent `schema.json`. Each process still exchanges live authenticated packets and runs its own Game. No playback of results or remote samples. Match lengths and delay settings.
- Both hold from tick 0: expect 2–0 at 179. Then seat 1 releases at 179 while seat 2 holds: expect 0–2. Repeat the release with **Delay tick** selected on both sides, type `179` (Backspace clears digits). A delay needs a following tick. Swap host seats and repeat, keeping the files assigned by Game seat.
- Compare the white seat underline and winning frame on both displays. With delayed release, seat 2 should briefly see the wrong left/cyan winner, then the right/gold winner and 0–2. Recorded delivery holds the prediction for half a second after submission. Ordinary redraws show the latest due frame after up to eight updates; the prediction, correction, following frame and final frame are submitted separately. Check the corrected boundary and following view against straight delivery, not against each other alone. Seat 2 should report depth 1; seat 1 knows its release and should report 0. Both straight depths should be 0. Verify 182 confirmed rows, identical HUD and rectangle SHA-256 for the release runs, and **different HUD** for held input. Each digest wraps onto a second line. Record build and ROM digests too. The hashes compare spectator commands, not the underlined local views or GPU pixels. Keep visible, input, audio and teardown checks separate from the offscreen tests below.

## Two Consoles on a private LAN (#30)

For automated play on two machines, use the **same Console release**, exported ROM, session and schema on both. Give each process only its local seats’ recording. For automatic game handoff see [private playtests](#private-playtests). This provisioned CLI path has no discovery, relay, port forwarding or public listener.

1. Run `ax-devkit copy cue band` and `ax-devkit test band --scenario encore`. In the printed test directory, split `inputs-0.bin` into alternating 44-byte samples. Give the first sample of each tick to seat 1, the second to seat 2. Keep the original file for comparison.
2. From a separate working directory per Console, start `ax-console peer game.axrom --session session.json --input-schema schema.json --inputs local.bin --owners 0,1 --ticks 1555 --paced LINK --out match`. Replace `LINK` with `--lan-host LOCAL_IP:0,GUEST_IP` on the listener and `--lan-join HOST_IP` on the guest. Supply literal private IPv4 addresses. For a local control, use `127.0.0.1` throughout. The listener accepts only the designated source IP and closes after pairing. TCP handles loss and ordering. Either end can own either seat.
3. A trusted parent reads each two-byte `match/bound` file, waiting for both before writing either ticket. The listener publishes its selected port. The joining side publishes zero. Write the **listener’s port in both** [44-byte tickets](#consoles-on-private-loopback-223). For example, in the parent use `pair = os.urandom(40)` once per match and send `struct.pack("<BBH", owner, owner + 1, port) + pair` to each private stdin, with `owner` 0 then 1 for this roster. Use existing trusted pipes to both machines. Never put these bytes in a command, file or log. The direct link carries authenticated setup, input and completion records. Traffic is unencrypted.
4. Require two successful exits, `last_confirmed = 1554`, one publication per Console, 2–1 at tick 1525, and matching confirmed HUDs through the rematch at 1540. Compare `peer.confirmed_inputs_sha256` to the SHA-256 of the original `inputs-0.bin`. Check 1,555 mixed ticks, five starts and two music starts. This headless run mixes silently. To test correction, delay delivery across a button edge and require positive `restores` and `resimulated`. To test a disconnect, terminate one process during the round. Require a bounded failure without a result on the other, then retry with fresh tickets and output directories.

### Play on Windows with local controls

Use the same Console pair, private links and tickets as above. Add `--window` to a recording to watch this Console’s local seats. For real controls replace `--input-schema … --inputs … --ticks 1555 --paced` with `--live` on one or both machines. For example, the listening Console can run this command once you substitute the two addresses.

```text
ax-console peer game.axrom --session session.json --owners 0,1 --lan-host LOCAL_IP:0,GUEST_IP --live --out match
```

Focus the game window to start using local controls. **F8** reconnects devices after a change. **Esc** disconnects the group. Use `--mute` to mix silently without opening a device. The Game chooses shared or split views. Linux supports the headless commands.

Live players run at 120 ticks/s. With only live players, leave off `--ticks` to keep playing through results and rematches. For a completed receipt, set `--ticks N` or let a recording determine the length. All specified lengths must match. Use `--paced` on recorded opponents. Keep `--late` for fully recorded runs. Leaving early or disconnecting ends the command with a partial report and no result.

`identity.window` is `live` or `recording` for these runs. The separate `identity.presentation` field describes the spectator diagnostic. Live controls disable that extra draw and have no input file hash. Recordings still produce the spectator HUD trace. Compare `peer.confirmed_inputs_sha256` and results on all machines.

### More than two Consoles (#482)

For three to sixteen Consoles use the same command with the full `--owners` list. A Console joins every lower owner and listens for every higher one. List the remote addresses in owner order, skipping yourself. Omit an option when its list is empty. For example, put four players on three machines with `--owners 0,0,1,2` and a four-player session.

| Console | Local slots | LINK |
| --- | --- | --- |
| 0 | 1, 2 | `--lan-host 10.61.0.1:0,10.61.0.2,10.61.0.3` |
| 1 | 3 | `--lan-join 10.61.0.1 --lan-host 10.61.0.2:0,10.61.0.3` |
| 2 | 4 | `--lan-join 10.61.0.1,10.61.0.2` |

Wait for all `bound` files. Each lists one little-endian `u16` per remote in the same order. The first listener uses the requested port (0 selects a free one), additional listeners use free ports and joins publish zero. For each pair copy the listener's published port into **both** tickets. Use the same random eight-byte session across the group, a fresh 32-byte key per pair and the lowest local slot on each ticket (here 1, 3 and 4). Send one ticket per remote, in order, over each Console's private stdin. All links share one five-second connection deadline after provisioning. Recorded seats on the same Console share one input file in ascending slot order. The Game chooses its local camera layout.

Each stream carries the same fixed-size authenticated records as loopback, with no length fields from the network. Read sizes follow the agreed phase and roster. Only the LAN Done body differs. It carries the 32-byte digest of confirmed inputs and the 32-byte SHA-256 of the compact JSON result (including `null` if unfinished). A mismatch reports `peer_disagreement` before returning a result. Confirmed input and outcome agreement cannot prove equality of every internal variable. Compare the spectator traces as an independent observation.

## Consoles on private loopback (#223)

Run `cargo test --locked --release -p ax-core --test direct_peer -- --nocapture`. The [test parent](../tests/direct_peer.rs) exports `examples/pickup` for the duel and runs a three-seat game on both two and three ordinary `ax-console` processes. Each receives only its own players’ inputs. Use the same binary and ROM in each match. Test files live in private temporary directories and are released on exit.

The development invocation is `ax-console peer pickup.axrom --session duel.json --ticks 4 --input-schema actions.json --inputs wait --bind 0 --late 1 --out a`. It requires a trusted parent. As for [CPU runs](console.md), the working directory must be stable and caller-controlled.

Keep each Console to four pad players plus an optional keyboard and mouse player. A game with scalar actions needs a pad for every local player. Use more Consoles for the remaining seats, up to one per player. The simulation still includes all players.

* With two Consoles, each controls its ticket's slot by default. In a three-player match use `--local-slots 1,3` on one Console and `--local-slots 2` on the other. Each assigns the remaining slots to its peer.
* With two to sixteen Consoles, give every process the same `--owners` list instead. Each position is a Game slot starting at 1. Each value identifies its Console starting at 0, with no gaps. For example, `--owners 0,0,1,2` gives slots 1 and 2 to Console 0, slot 3 to Console 1 and slot 4 to Console 2. Supply 88 bytes per tick to Console 0 (slot 1 then 2) and 44 to each other Console. Only the game decides whether local seats share a camera. The [Windows launcher](#host-and-join-on-windows-260) provisions the same layout through its Seats screen.
* For step-by-step diagnostics omit `--late T` for straight delivery. All owners must agree on T and it must leave a subsequent forward tick. For real-time delivery use `--paced` in place of `--late T`. Pacing is local and changes no packet or agreement bytes.

Each process opens one connected [socket](../apps/console/direct/wire.rs) per other owner on `127.0.0.1`, in ascending owner order skipping itself. `--bind` sets the first port (0 for ephemeral). Further ports are ephemeral. The Console publishes the ports as consecutive little-endian `u16` values in `out/bound`, then removes the file after provisioning. For each port the parent writes a 44-byte ticket to the private stdin pipe in the same order. Include local owner `u8`, lowest local slot `u8`, corresponding port on the other Console `u16`, session `u64` and 32-byte pairwise key. For example, Console 0's second port connects to Console 2's first. Use one fresh random session per match and a fresh random key for each pair. Keep them out of arguments, files and logs. This trusts the parent, the executables and private pipes. It provides no confidentiality, third-party identity, anti-cheat or remote execution proof.

* Each UDP payload starts with a full RustCrypto HMAC-SHA256 tag. The MAC covers `AX.direct.1`, session, expected sender, phase (offer 1, ready 2, loaded 5, input 3, done 4), 32-byte binding and exact body, in order. Integers are little endian. The offer binding is zero. After agreement it is SHA-256 of the agreed offer body for identical builds. [Mixed-platform rooms](#matched-console-releases) bind every owner’s actual offer. The body contains the unchanged 171-byte offer, four SHA-256 digests of compact JSON (mode, teams, seed and parameters, for diagnostics), then two `u16` values for ticks (zero for open play) and delayed tick (65535 for none). A live seat takes the other seat’s finite length if given. Two finite lengths must match. Ready binds the agreed length and delay before play. Both offer admission and authenticated empty Ready must succeed before `Peers::start`. Console uses `Setup::agree_with_companion`, which enforces `Setup::agree`’s strict rule unless a verified companion is available. After Game initialization, history synchronization and audio setup, every owner sends an empty authenticated Loaded. A paced window also waits for its scene upload before sending, while continuing to pump events during the exchange. Wait for every Loaded before starting the input clock, so a slow start does not spend the prediction window. On an open-ended private playtest, Loaded also signals local controls are ready. The longer wait above applies only to that barrier. Other exchanges retain the five-second deadline. This adds 32 bytes per link in each direction. No clock or deadline confirms a missing input. Done is empty on loopback. Each tick sends every other owner one authenticated datagram containing one 63-byte #29 packet per local seat in ascending slot order. All packets must describe the same tick. The receiver knows each length from the agreed roster. A single seat costs **95 bytes** with authentication, two cost **158**, and the largest side (15 seats) costs **977**. With one seat on each Console, four ticks including setup and completion cost **811 bytes each way**, excluding UDP/IP.
* The [Console](../apps/console/direct.rs) accepts one exact-size datagram per owner per round. It keeps at most one partial row between polls. Only after every owner’s input passes validation does GGRS receive the complete remote row in Game slot order. Missing, reordered, duplicate or invalid traffic aborts rather than skipping inputs. No external retry queue. All tickets share a five-second wait. Each exchange has one five-second deadline across all its owners. Only timed sessions have an overall play deadline. No background listener survives exit. The local GGRS link caps each inbox at 64 messages and synchronization at two seconds. GGRS provides local input submission, not a remote sample setter. A state-free GGRS endpoint turns only authenticated `Peers::receive` samples into trusted in-process messages; it runs no Game and cannot supply a result. Only the Game's GGRS history schedules corrections and finality.
* Straight diagnostics and seat recordings exchange before each fixed update. Explicit `--late` moves that round's exchange **after** the speculative update. Use these controls for a reproducible comparison.
* `--paced` and ordinary live controls run at 120 Hz. Send once per local tick, then admit available authenticated rows in order up to that tick. GGRS can predict up to 18 ticks from startup or 17 after a confirmed tick. At the limit hold the local sample through retries. In a timed run the last update waits for the last real row. A delay can recover. A missing input never becomes confirmed by elapsed time. The five-second input wait runs from a missing row until the next admitted row, even when the application polls repeatedly.
* When a paced Console stalls during the first 18 confirmed ticks, it can adjust its local clock once. To estimate a head start, AX takes the smallest delay between a tick being due and its confirmation, then subtracts half the setup exchange for transit. A slow launch or asymmetric route can skew the estimate. AX can only postpone future updates. Submitted samples stay fixed and local events during the wait enter the next unsampled row in order. Later interruptions use ordinary catch-up.
* Apply every GGRS request before drawing or publishing. When several ticks confirm together, read their corrected boundaries from GGRS saves. Spectator hashes and confirmed audio each consume every new confirmed row once. If a correction replaces the current state while the next tick is still blocked, the visible camera repaints that same tick. The waiting sample stays unchanged. With a long interruption audio can run out of buffered samples. No sound is emitted for a predicted outcome.

`peer.trace_sha256` hashes successive compact JSON spectator rectangle arrays, with the first eight confirmed rows also in `peer.confirmed`. This projection covers pickup, positions and scores for this cart, not arbitrary VM state. `max_step_us` times dispatch including any replay, not network waits or diagnostic draws. `queue_peak` counts local messages per inbox, not OS buffers.

`cargo test --locked -p ax-core --test direct_peer peer_hud::paced_release -- --exact --nocapture` runs the 20-tick Pickup game twice. The second pair withholds the first 19 input packets in both directions until each Console has sent its nineteenth sample. The parent passes through the original bytes in order. Both peers must correct 18 predicted updates, match all 20 straight HUD rows, publish the same winner once and send the same number of bytes.

The Wait script changes the predicted tie (1–0) to 0–1 with one publication. Repeat with the owners swapped; holding instead of releasing should require no restore. Separate ordinary exports add guest assertions about the exact initial context and a deliberate one-sided update fault for disconnect. The test also exercises refused offers, bad packets, silent startup and fresh sessions on the same ports. The automated check covers up to three processes. Qualify larger sessions, other machines, desktop play, actual pictures and audio separately.

### Peer receipt v1

`identity.inputs_sha256` covers the local file. `peer.confirmed_inputs_sha256` covers the canonical samples actually consumed across all slots, ordered by tick then Game slot. The hash follows the existing rollback checkpoints, so it discards predictions that were corrected. Only compare it on fully confirmed, successful runs.

`identity.owners` lists each Game slot with its peer ID. `identity.local_slots` lists the seats here. `peer.slot` is the first one and selects the local listener. `identity.presentation` names the requested sink, not proof of a draw. Timed runs have `limits.ticks` of 65535 for `rects` (default) and `disabled`, 8 for `slow` and `texture`. For open live play, `limits.ticks` and the overall timeout are null. A nine-tick GPU request reports that sink and ceiling with `texture_tick_range` before opening any files or sockets for play. It has no admitted tick count, ROM digest or frames. When present, `identity.rom_sha256` is the whole packaged ROM digest from the local offer. Check `peer.agreed` before treating it as a shared identity.

On Windows, a completed `--window` or `--live` run includes `peer.window`. Compare `forward` with `recordings` (local pictures built), `draws` (Game draw calls across local views) and `submissions` (frames sent to the GPU). These counts include startup, inspections and repaints. They exclude spectator diagnostics. Several updates may share one picture during catch-up. A resize may need a new recording without a new update. GPU submissions do not measure monitor refreshes.

The [local driver](console.md#inputs-and-receipt-v1) alone reports `limits.attempts`, `updates` and `consecutive_stalls`. Step-by-step diagnostics still require one dispatch per tick (`limits.stall_retries: 0`). In `identity.paced` runs the Console waits for new input before retrying a stalled dispatch. `attempts` counts Game dispatches, excluding socket polls, input production and replayed updates. `peer.peak_unconfirmed` counts the most outstanding simulated ticks. A correct prediction can leave `max_depth` at zero. Inbox overflow, failed input production or an incomplete final confirmation stops the run.

`limits.sync_timeout_seconds` (2) applies to the in-process GGRS link after startup. `wait_timeout_seconds` (5) applies to the ticket and each socket wait. The overall `timeout_seconds` starts at socket creation. After agreement, timed runs get 60 seconds plus the duration beyond 4,096 ticks, rounded up to whole seconds. A 36,000-tick recording allows 326 seconds. Open play retains the missing-input deadline throughout. A failed first exchange reports `phase: admission`, a missing input reports `phase: play` with its tick, and a failed Done exchange reports `phase: complete` with a nonzero exit and the actual confirmation and publication counts. As for local runs, require a complete report (at most 64 KiB) and exit 0. A failed run has no result even if `peer.publications` records an earlier live publication.

### Confirmed spectator HUD (#428)

On a complete, successful `rects` or `texture` run, compare `peer.hud_trace` alongside the unchanged rectangle trace and the separate `result`. `rows` must equal the requested tick count. `quads` counts sprites and glyphs across those rows: zero means the spectator emitted no HUD quads, not that a winner was visible. `hud_trace` is null for `disabled`, `slow` or failed runs with a peer receipt; a missing field (including older receipts) is not evidence either. Never use a partial report's prefix or digest as a completed run.

`sha256` covers one validated command list per confirmed tick in order, including empty lists. The late row comes from the corrected boundary, never initialization, prediction or an extra redraw. Each row starts with canvas width and height (both zero if unset), then quad count. If a canvas was declared after any HUD quads, append tag `2` and the number of preceding view-pixel quads. In painter order, encode `0, image, source x/y/w/h` for a sprite or `1, font, scalar` for a glyph, then destination x/y/w/h, RGBA and clip left/top/right/bottom. All words are little-endian 32-bit integers; signed coordinates use two's complement. This compares commands, not mesh draws, asset contents, pixels, hidden VM state or a peer's honesty.

The host hashes each confirmed spectator HUD as it is drawn. At 4 units per quad and 40,000 draw units per view, 10,000 quads is an upper bound before other work. Each list uses 12 header bytes, 8 more for an optional transition and at most 60 bytes per quad. No stored HUD history or network bytes. At 65,535 ticks the compact HUD field costs at most 121 bytes including its comma. The 64 KiB report cap still applies.

The ordinary workspace test `peer_hud::confirmed_round` exports the two-point [round](../examples/pickup/round.luau) at distance 60. Over 182 ticks both held gives 2–0; releasing slot 1 on tick 179 gives 0–2. Both hash 182 empty rectangle arrays. Compare HUD hashes across owners and delivery schedules, then change only the winning digit at fixed input. On a graphics host run `cargo test --locked --release -p ax-core --test direct_peer peer_hud -- --include-ignored --nocapture --test-threads=1` to include distance 2 with the same ROM. The wrong prediction at tick 5 must match the held control; the corrected and next frames must match straight delivery on that host.

## Offscreen rollback check (#74)

Choose one local option. Keep `--out NEW_DIR` last. It does not change agreement or input delivery. `--no-draw` skips draw entirely. `--check-slow` draws odd confirmed ticks. `--check-texture` draws twice per confirmed tick. With the explicit `--late T` control, slow also draws the prediction, correction and next forward boundary. Texture draws the prediction twice and the corrected row once in that case. Both GPU checks use the [Console mesh and HUD passes](render-measurements.md) with at most eight ticks and 17 readbacks. With `--local-slots` or `--owners` the pixels show this Console’s actual shared, split or grid view, including corrections. Omit both for the single spectator. The common hashes always describe the spectator so they can be compared across different screens. Only the default and full-rate paths hash every confirmed rectangle row.

Simulation time is the recording's `tick`: the zero-based fixed update whose sample was drawn (elapsed simulation seconds = `(tick + 1) / 120`; −1 is initialization). A `predicted` image is diagnostic, never a confirmed result. After successful replay the diagnostic draws newly confirmed boundaries in order. With `--late T` these are the corrected previous boundary and the current one. Each submission drains before returning. Rebuild transforms, tints and transient HUD commands from the sample; only immutable mesh and atlas uploads persist. `presentation_ns` is monotonic host time since scene creation at frame start. It does not rewind. Neither it, visibility, readback nor GPU timings enter Game or its checkpoints.

The scene borrows the admitted mesh. Recordings and device callbacks weakly identify one installation, even across identical reloads. A stale frame fails before submission; an old callback cannot flag a new device. Readback completion uses a private per-frame channel. The spectator draws one view at a time. On teardown `graphics.unloaded` includes the actual rectangle storage for the peer receipt through serialization. The initial draw, prediction and first eight confirmed ticks retain no mesh or HUD commands. Standalone unload checks require zero live resident, temporary and planned graphics bytes.

Run on a graphics host without a window:

```sh
cargo test --locked --release -p ax-core --test direct_peer rollback_presentation -- --include-ignored --nocapture --test-threads=1
cargo test --locked --release -p ax-core --bin ax-console -- --ignored --exact presentation::retained_installation --nocapture --test-threads=1
python tools/mesh_check.py NEW_DIRECTORY --gltf-texture
```

[`pickup-rollback-v1`](../tests/support/rollback_presentation.rs) exports the pickup variant and checks source, ROM, inputs, reports and frames in temporary storage. Both Rust checks release their files on exit. The mesh check keeps its explicit output directory. For each seat the confirmed result packs four base-100 digits, `10 × (position + 2) + score`, with pickup fixed at zero. Check these independently of draw. Compare all 640×256 BGRA pixels (RGB ±1 code, alpha exact): the wrong cyan left diamond and flash must fail the corrected yellow right reference; the next tick has no flash. The mesh check exports Pickup again with a shorter visual mesh. In each variant the game casts rays through the original explicit box at two heights. Shortening the box must lose the upper hit. Returning to the first ROM must restore all four original frames byte for byte. Shader displacement (#65) and visible play still need separate evidence.
