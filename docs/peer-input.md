# Development peer input (#29)

[Host codec](../src/peer.rs) for [ADR 0006](adr/0006-gameplay-lifecycle-and-multiplayer.md). These widths, windows and ordered-delivery policy are provisional, not a public protocol or permanent machine limits.

## Trust and setup

The host assigns a fresh session ID, session-local peer handles and an ordered list of `(Game slot, owning peer)` pairs. `Endpoint` is **trusted input from outside the packet**. A transport must authenticate the session, sender and integrity of the exact bytes together, distinguish setup from play, and bind the connection to this agreement. Never infer identity from an address, the packet header or an unauthenticated claim. Never reuse an ID across matches or changed agreements. The offline fixture supplies these facts directly. No channel authentication, proof of remote execution, anti-cheat or delivery mechanism is implemented here.

`Setup::new` takes the host's local packaged ROM, build compatibility digest and resolved Game context. Use the local Player binary SHA-256 for strict same-build admission; the tests use a fixed stand-in and a different-build control. This does not qualify different builds as compatible. The normal reader checks the manifest, complete mode/team layout and bounded parameters under its reservations. Slots must be exactly 1 through player count, as exposed to Game. An owner can have multiple seats. Physical routes are local only.

Exchange one exact 171-byte offer per peer: codec `u8 = 1`, match contract `u16`, session `u64` (little endian), then five 32-byte digests: build, complete ROM, expanded rules source, ordered actions, match. The last four use SHA-256. Actions use the Player's compact JSON array of `[name,kind]` pairs. Match uses compact JSON `[contract,mode,count,slot_owner_pairs,teams,seed,params]` with null for no team and keys sorted by the Game parameter map. Only digests travel, not JSON. No account, platform, device, save data or local perspective enters this agreement.

`agree` requires one matching offer from every other distinct owner. It compares borrowed bytes without decoding peer collections. Only success yields `Peers` and access to `start` for the admitted ROM, roster and schema. A mismatch drops the candidate and releases its reservations before creating GGRS history or initializing Game. Digests check equality; they do not authenticate a sender.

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

## Two Players on private loopback (#223)

Run `cargo test --locked --release -p ax-bench --test direct_peer -- --nocapture`. The [test parent](../tests/direct_peer.rs) exports `examples/pickup`, starts two ordinary `ax-console` processes and prints their PIDs, timings and receipt directory under `target`. The parent supplies **only one seat's script to each Player**. It is not in the gameplay path. Keep this directory private; it contains no session keys. The two-Player runs use the same binary and ROM, not two replays.

The development invocation is `ax-console peer pickup.axrom --session duel.json --ticks 4 --input-schema actions.json --inputs wait --bind 0 --late 1 --out a`. Use the test for provisioning, not an interactive terminal. As for [CPU runs](cpu-player.md), the working directory must be stable and caller-controlled. The script contains one canonical sample per tick, not both seats. Omit `--late T` for straight delivery. Both ends must select the same schedule; T must leave a subsequent forward tick.

* Each [socket](../tools/player/direct/wire.rs) binds and connects only to `127.0.0.1`. Port zero requests an ephemeral port; the parent can reuse the same pair after exit. The Player publishes the bound port as two little-endian bytes in `out/bound`, then removes it after the ticket wait. The trusted parent writes exactly 44 bytes to each private stdin pipe: local peer (0 or 1), local Game slot (1 or 2), other port `u16`, session `u64`, 32-byte shared key. Generate a fresh random session and key for every pair; never put them in arguments, files or logs. The parent, both executables and private pipes are trusted. No confidentiality, third-party identity, anti-cheat or remote execution proof.
* Each UDP payload starts with a full RustCrypto HMAC-SHA256 tag. The MAC covers `AX.direct.1`, session, expected sender, phase (offer 1, ready 2, input 3, done 4), 32-byte binding and exact body, in order. Integers are little endian. The offer binding is zero; thereafter it is SHA-256 of the agreed offer body. The body contains the unchanged 171-byte offer, four SHA-256 digests of compact JSON (mode, teams, seed and parameters, for diagnostics), then ticks and delayed tick (`u16`, 65535 for none). Both `Setup::agree` and authenticated empty Ready must succeed before `Peers::start`. Done is empty too. One 63-byte input per direction per tick costs **95 bytes** with authentication. Four ticks including setup and completion cost **779 bytes each way**, excluding UDP/IP.
* The [Player](../tools/player/direct.rs) accepts one exact-size datagram per round. Missing, reordered, duplicate or invalid traffic aborts rather than skipping inputs. No external retry queue. Ticket and socket waits have five-second bounds; the transport checks a 60-second session deadline. No background listener survives exit. The local GGRS link caps each inbox at 64 messages and synchronization at two seconds. GGRS provides local input submission, not a remote sample setter. A state-free GGRS endpoint turns only authenticated `Peers::receive` samples into trusted in-process messages; it runs no Game and cannot supply a result. Only the Game's GGRS history schedules corrections and finality.
* Straight runs exchange before each fixed update. The impairment moves that round's exchange **after** the speculative update. Missing input cannot confirm a tick. On the next successful dispatch the Player reads the corrected previous boundary from the GGRS save, draws it in isolation, restores the current VM and draws the forward boundary. `peer.trace_sha256` hashes successive compact JSON spectator rectangle arrays, with the first eight confirmed rows also in `peer.confirmed`. This projection covers pickup, positions and scores for this cart, not arbitrary VM state. `max_step_us` times dispatch including any replay, not network waits or diagnostic draws. `queue_peak` counts local messages per inbox, not OS buffers.

The Wait script changes the predicted tie (1–0) to 0–1 with one publication. Repeat with the owners swapped; holding instead of releasing should require no restore. Separate ordinary exports add guest assertions about the exact initial context and a deliberate one-sided update fault for disconnect. The test also exercises refused offers, bad packets, silent startup and fresh sessions on the same ports. This does not qualify WAN delivery, 16 processes, cross-host play, native host/join, visible presentation or audio.

### Peer receipt v1

`identity.presentation` names the requested sink, not proof of a draw. `limits.ticks` is 4096 for `rects` (default) and `disabled`, 8 for `slow` and `texture`. A nine-tick GPU request reports that sink and ceiling with `texture_tick_range` before opening any files or sockets for play. It has no admitted tick count, ROM digest or frames. When present, `identity.rom_sha256` is the whole packaged ROM digest from the local offer. Check `peer.agreed` before treating it as a shared identity.

The [local driver](cpu-player.md#inputs-and-receipt-v1) alone reports `limits.attempts`, `updates` and `consecutive_stalls`. Peers attempt one dispatch per tick (`limits.stall_retries: 0`). Inbox overflow, failure to advance or missing confirmation on a non-predicted tick stops play with `peer_stall`. This need not increment the Game's `stalls` counter. Top-level `attempts` counts dispatches, not the remote input producer or replayed updates.

`limits.sync_timeout_seconds` (2) applies to the in-process GGRS link after startup. `wait_timeout_seconds` (5) applies to the ticket and each socket wait, with socket waits also capped by the remaining `timeout_seconds` (60) from socket startup. A transport timeout is not a simulation stall. As for local runs, require a complete report (at most 64 KiB) and exit 0. A failed run has no result even if `peer.publications` records an earlier live publication.

### Confirmed spectator HUD (#428)

On a complete, successful `rects` or `texture` run, compare `peer.hud_trace` alongside the unchanged rectangle trace and the separate `result`. `rows` must equal the requested tick count. `quads` counts sprites and glyphs across those rows: zero means the spectator emitted no HUD quads, not that a winner was visible. `hud_trace` is null for `disabled`, `slow` or failed runs with a peer receipt; a missing field (including older receipts) is not evidence either. Never use a partial report's prefix or digest as a completed run.

`sha256` covers one validated command list per confirmed tick in order, including empty lists. The late row comes from the corrected boundary, never initialization, prediction or an extra redraw. Each row starts with canvas width and height (both zero if unset), then quad count. In painter order, encode `0, image, source x/y/w/h` for a sprite or `1, font, scalar` for a glyph, then destination x/y/w/h, RGBA and clip left/top/right/bottom. All words are little-endian 32-bit integers; signed coordinates use two's complement. This compares commands, not mesh draws, asset contents, pixels, hidden VM state or a peer's honesty.

The host streams at most 32 quads per existing view (12 header bytes plus at most 60 bytes per quad) into one extra hash with two counters. No extra draw, stored HUD history, guest work or network bytes. At 4096 ticks the added compact report field costs at most 117 bytes including its comma. The 64 KiB report cap still applies.

The ordinary workspace test `peer_hud::confirmed_round` exports the two-point [round](../examples/pickup/round.luau) at distance 60. Over 182 ticks both held gives 2–0; releasing slot 1 on tick 179 gives 0–2. Both hash 182 empty rectangle arrays. Compare HUD hashes across owners and delivery schedules, then change only the winning digit at fixed input. On a graphics host run `cargo test --locked --release -p ax-bench --test direct_peer peer_hud -- --include-ignored --nocapture --test-threads=1` to include distance 2 with the same ROM. The wrong prediction at tick 5 must match the held control; the corrected and next frames must match straight delivery on that host.

## Offscreen rollback check (#74)

Append one local option before `--out`, after any `--late T`. It does not change agreement or input delivery. `--no-draw` skips draw entirely. `--check-slow` draws odd ticks, plus the prediction, correction and next forward boundary. `--check-texture` draws twice per forward tick without pacing, plus one corrected draw. Both GPU checks use the [Player mesh and HUD passes](render-measurements.md) with one spectator, at most eight ticks and 17 readbacks. Only the default and full-rate paths hash every confirmed rectangle row.

Simulation time is the recording's `tick`: the zero-based fixed update whose sample was drawn (elapsed simulation seconds = `(tick + 1) / 120`; −1 is initialization). A `predicted` image is diagnostic, never a confirmed result. After successful replay, the first draw reads the corrected previous boundary, then the current one. Each submission drains before returning. Rebuild transforms, tints and transient HUD commands from the sample; only immutable mesh and atlas uploads persist. `presentation_ns` is monotonic host time since scene creation at frame start. It does not rewind. Neither it, visibility, readback nor GPU timings enter Game or its checkpoints.

The scene borrows the admitted mesh. Recordings and device callbacks weakly identify one installation, even across identical reloads. A stale frame fails before submission; an old callback cannot flag a new device. Readback completion uses a private per-frame channel. On teardown `graphics.unloaded` includes the peer receipt's temporary reservation (11 views until serialization), not a live cartridge. Standalone unload checks require zero live resident, temporary and planned graphics bytes.

Run on a graphics host without a window:

```sh
cargo test --locked --release -p ax-bench --test direct_peer rollback_presentation -- --include-ignored --nocapture --test-threads=1
cargo test --locked --release -p ax-bench --bin ax-console -- --ignored --exact presentation::retained_installation presentation::visual_deformation --nocapture --test-threads=1
```

[`pickup-rollback-v1`](../tests/support/rollback_presentation.rs) exports the pickup variant and retains source, ROM, inputs, reports and frames. For each seat the confirmed result packs four base-100 digits, `10 × (position + 2) + score`, with pickup fixed at zero. Check these independently of draw. Compare all 640×256 BGRA pixels (RGB ±1 code, alpha exact): the wrong cyan left diamond and flash must fail the corrected yellow right reference; the next tick has no flash. The deformation control halves the top vertex height on a host copy, restores it and checks both images and a fixed hit/miss ray pair against an explicit box. Moving the box top too must lose the hit. This is not shader displacement qualification (#65) or a visible display test.
