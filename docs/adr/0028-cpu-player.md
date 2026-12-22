# ADR 0028: Run a ROM on Nethercore AX Console and return a bounded receipt

**Accepted CPU direction ([#175](https://github.com/nethercore-systems/nethercore-ax/issues/175#issuecomment-7538868706)).** Use one production Console command with an explicit, bounded, versioned machine-readable report for same-build reproduction. A thin CLI over the same host isolates startup but adds another entry point to ship and maintain. Logs and filenames cannot reliably distinguish completion from a prefix. No second runtime, debugger service, scenario language or cross-build promise.

[#212](https://github.com/nethercore-systems/nethercore-ax/issues/212) owns run and report; [#49](https://github.com/nethercore-systems/nethercore-ax/issues/49) adds recording, correction replay, watches and seek. Neither replay nor media blocks CPU boot.

[#213](https://github.com/nethercore-systems/nethercore-ax/issues/213) retains the late-input capture example and decision: initial/confirmed versus diagnostic timeline, view and canvas without changing context, exact frame and 48 kHz stereo interval, rounding, block splits, pauses, stalls, bounded tails and rerun settings. [Frames #177](https://github.com/nethercore-systems/nethercore-ax/issues/177) and [PCM #178](https://github.com/nethercore-systems/nethercore-ax/issues/178) use that decision and #212's report. No change to the renderer, mixer, live presentation or finality.

[Distribution decision](0029-production-applications.md): The ordinary Player here means Nethercore AX Console (`ax-console`). The bounded CPU command and graphical application use one executable.

## Proposed CPU examples

The [#227 examples](https://github.com/nethercore-systems/nethercore-ax/issues/175#issuecomment-7639466723) illustrate expected behavior, not a frozen API or machine limits. See [the runnable commands](../console.md) for the implemented subset and [editable pickup game](../../examples/pickup). Expectation, recording and inspection commands below remain proposals.

```sh
ax-console run pickup.axrom --session duel.json --ticks 4 --neutral --out neutral
ax-console run pickup.axrom --session duel.json --ticks 4 --input-schema both.schema.json --inputs both.bin --out tie
ax-console run pickup.axrom --session duel.json --ticks 4 --input-schema wait.schema.json --inputs wait.bin --expect both.json --out changed
ax-console run pickup.axrom --session duel.json --ticks 4 --input-schema wait.schema.json --inputs wait.bin --schedule late.json --record --out late
ax-console run pickup.axrom --replay late/run.axr --inspect confirmed:1 --watch x1 --out check
```

In a fresh process use [bounded ROM admission](0004-cartridge-budget-and-export.md), validate the session and inputs, then start [Game](0008-luau-first-applications.md) with host-selected grants and limits. Resolve `init/update/draw`, call `init` once and drive fixed updates through host rollback. The default CPU run needs no fixture globals, editor, extensions, display, GPU, audio device, controller, live service, sleeps or draws. Wall time, diagnostics and artifact I/O never feed simulation.

For [project tests](../console.md), `--check-draw` records the first confirmed screen once on the CPU using the ordinary Game view path. It restores the running state after each view and writes no images. Rollback stays update-only.

`duel.json` at the working 120 Hz:

```json
{"version":1,"mode":"pickup-duel","player_count":2,"slots":[1,2],"teams":[1,2],"seed":2,"params":{"spawn_distance":2},"starting_saves":[null,null]}
```

Assume the admitted cart declares `[move:button]`. Neutral generates zeros under that schema. Every `--inputs` needs the script author's independent declaration, here `{"version":1,"actions":[{"name":"move","kind":"button"}]}` in both schema files. This is input metadata, not session data or a ROM sidecar. Replay uses the recorded declaration alone as its source schema. Compare exact ordered names and kinds against the admitted cart **before sample decoding or guest execution**. Never infer intent from bits, a hash or the cart itself.

Each script is exactly 4 ticks × 2 slots × [44 bytes](0002-player-input.md#development-sample-209) = 352 bytes, tick then slot. In held/pressed/released order `P=110 H=100 R=001 I=000` denote bit zero only, everything else zero. These are notes, not opcodes or device events.

`initial` is after init, before tick 0: pickup 0, positions (−2,2), score 0:0, `last_confirmed=null`. Held moves each player inward one unit. Resolve both moves before awarding one point in slot order. The update after contact resets positions instead of moving, retaining scores.

| Slot pairs at ticks 0–3 | Confirmed 0: x | Confirmed 1: x / score | Confirmed 3: x / score |
| --- | --- | --- | --- |
| Neutral `II II II II` | −2,2 | −2,2 / 0:0 | −2,2 / 0:0 |
| Both `PP HH RR PP` | −1,1 | 0,0 / 1:0 | −1,1 / 1:0 |
| Wait `PP RH IR PP` | −1,1 | −1,0 / 0:1 | −1,1 / 0:1 |

`both.json` expects the Both observations in `x1,x2,score1,score2` order. Against Wait, initial and 0 match; `first_difference={"tick":1,"watch":"x1","expected":0,"actual":-1}`. Finish through 3, exit 1. The [distribution check](../../tools/console_check.py) also compares the exact recorded actions against the requested inputs.

**Refusal control:** keep all 352 Both bytes, change only `actions[0].name` to `fire` in the input declaration and use a fresh output. Expect `invalid_input` (2), `schema_mismatch` at `actions[0].name`, zero forward ticks and null failed/confirmed ticks, before init.

## Correction and inspection (proposed)

`late.json`: slot 1 remote, slot 2 local, delay 0, window 3. Deliver remote 0 before step 0; withhold 1–3. [Predict held without edges](0009-input-prediction.md) at 1 and 2: apparent 1:0, confirmed only through 0. Stall once at next=3. Deliver 1,2,3 in order before retrying the same pending local P. Restore before 1, redo 1–2, advance 3: four forward updates plus two repeated, one restore of depth two, one stall. Corrected score 0:1. Straight Wait matches every confirmed row but needs no restore.

`confirmed:t` selects a copied post-update observation, not the latest VM. Replace speculative rows on correction; expose only after the ordered batch succeeds and confirms them. A score alone leaves [result](0006-gameplay-lifecycle-and-multiplayer.md) null. Even if the cart reports an outcome at 1, run all N ticks. Success requires `forward=N` and `last_confirmed=N−1`; stalls and correction-only work consume no forward ticks. Never add a tick to force confirmation. Without resumed delivery, exit 5 at the stall limit with `forward=3,last_confirmed=0`, not a winner.

Clean replay and seek back to confirmed 1 must return `x1=−1` and the same local outcome. Watch only bounded named scalar copies. No evaluation, heap dumps, profile access, save writes or live publication.

## Proposed receipt and failure behavior

Write `report.json` last (UTF-8 JSON v1). Include identity, limits, confirmed result or null, first difference or null, and each artifact's role, report-relative path, byte count, SHA-256 and completeness. Give a safe field path and first relevant tick where applicable. Example: update 2 exhausts its work budget after two confirmed ticks (excerpt).

```json
{"version":1,"status":"guest_fault","exit":4,"reason":"work_budget","phase":"update","failed_tick":2,"requested":4,"forward":2,"last_confirmed":1,"restores":0,"max_depth":0,"resimulated":0,"stalls":0,"partial":true,"artifacts":[]}
```

Stop dispatch on fault. Discard failed work and unfinished recording; retain only complete artifacts and a failure receipt where writable. Before init, progress is zero and state boundaries are null. Rerun the original fault ROM and inputs, not a prefix.

| Exit / status | Meaning |
| --- | --- |
| 0 `ok` | Complete, all required checks and outputs succeeded |
| 1 `mismatch` | Completed scenario differs from expectation |
| 2 `invalid_input` | Arguments, context, input schema, recording or identity invalid |
| 3 `invalid_rom` | Size, framing, version, trust or callback rejection |
| 4 `guest_fault` | Guest error or deterministic work exhaustion |
| 5 `host_fault` | I/O, watchdog, session loss or stall limit |
| 6 `unsupported` | Required capability unavailable; no silent fallback |

**Same build.** Match Player/runtime and ROM hashes, rules and toolchain, format and multiplayer contract versions, canonical resolved context, rate, ordered schema, input/expectation/schedule hashes, prediction settings and required/effective capabilities before play. Replay without overrides through the same predictor. Compare confirmed values, correction work and deterministic fault location, not elapsed time.

The opt-in v1 recording carries reconstructible context and settings, the validated declaration once, ordered confirmed actual samples and, separately, deliveries (attempt, order, slot, source tick) and stall/resume boundaries. Include versioned [per-slot starting saves](0023-player-save-slots.md) only when supported and authorized; otherwise require explicit empty baselines.

**Development host bounds.** [Whole-round scripted tests](https://github.com/nethercore-systems/nethercore-ax/issues/179#issuecomment-7866132191) can use the full nonzero 16-bit tick count. Bound attempts and updates including resimulation separately at the greater of 8192 and twice the requested ticks. Keep 32 consecutive stalls and a 64 KiB report. At 16 seats, 65,535 ticks of ordered samples need just under 44 MiB. Allow 10 MiB of header for observations, boundaries and settings within a 54 MiB recording. Watch histories share that header allowance. DevKit validates sparse events, expands one selected scenario at a time and checks real correction against on-time play when an input can defeat prediction before the final tick. Compare the confirmed input digest, result and any recorded observations. Report when no correction occurred. Direct peer recordings use the same tick range. [Peer readbacks](../peer-input.md#peer-receipt-v1) and the [timed live window](../console.md) have separate bounds. Ordinary live Host and Join use the peer input timeout without a match timer. Check actual lengths, products, nesting, versions, exact coverage, slots and values before dependent allocation or dispatch. Keep the 16 MiB finished-ROM ceiling and separate expansion and work budgets.

Use regular files under caller-selected roots and a fresh private output directory. Create exclusively and publish atomically; reject traversal, absolute artifact names, link/reparse escapes, devices and collisions. Silent stdout; at most 4 KiB sanitized stderr. Flag diagnostic truncation, never omit required evidence for success. Report write failure means exit 5 with bounded stderr. Exclude raw guest logs, profile paths, accounts, secrets, packets and save contents from default outputs.

## Evidence and remaining integration

At `ac9fe2c` on Windows, [export and readback](../../tests/script_export.rs) checked a 243-byte [duel](../../examples/duel/main.luau). It adds signed [first-vector X](../../src/game/vm.rs) via `axis` and calls `finish_match` for the first slot at zero. It has no seeded pickup, score counter or reset. The [cross-host check](../core-vm.md#replay-pickup-on-both-hosts) now uses exported Pickup for Both and Wait at seed 2 and Both at seed 1. [Game tests](../../tests/game_host.rs) exercise stall and recovery, not the proposed receipt.

The [Player](../../apps/console/main.rs) passes the [admitted ROM](../../src/cartridge/reader.rs) and context to `Game::from_rom`, sharing startup with `Game::start`. [Decoded samples](../../src/input/actions.rs) go through [InputSession::step](../../src/lib.rs) and the [Game dispatcher](../../src/game/mod.rs). The [binary regression](../../tests/console.rs) checks the confirmed boundary and the cart's independent schema against the script author's. This decision selects no permanent encoding.

Run that regression on Windows and clean Linux. Verify the late schedule and straight control separately under #49. No hardware qualification or human playtest is implied.
