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
