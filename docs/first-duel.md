# Change the pickup duel’s scoring rule

Two players race to one pickup. You’ll play the same four steps twice: first the winner gets one point, then you change one line of Luau to award two. The game runs in your terminal with recorded input. There’s no window, network connection between players or packaged cartridge.

**Quick path:** [Game source](../fixtures/duel/duel.luau) · [input recordings and expected positions](../fixtures/duel/replay.rs). From the repository root, run:

```sh
cargo run --locked --quiet --bin trusted-tick -- trace both 2
```

## 1. Find the winning tick

Start from a clean checkout with the tools in [Fresh checkout](../CONTRIBUTING.md#fresh-checkout). Run the command above. `both` picks the recording in which both players reach the pickup together; `2` is the starting random seed. A **tick** is one call to `update()` with both players’ moves. The first line identifies the seed and recorded input. Each numbered line shows the state *after* that tick, starting at `0`.

Look for the line beginning with `1`, the second tick:

```text
1 0000000000000000000000000100000000000000
```

Read the hex string in five groups of eight digits: pickup position, player 1 position, player 2 position, player 1 score, player 2 score. At this tick all three positions are zero: both players are on the pickup. The final two groups are `01000000` and `00000000`. That’s **1–0**. The low byte comes first, so `01000000` means one, not sixteen million. The scoring loop checks player 1 first and stops when it finds a winner. The next tick resets the positions, not the scores.

## 2. Change the reward, not the race

In [duel.luau](../fixtures/duel/duel.luau), find `duel.score[slot] += 1`. Change only the `1` to `2` and save. Before rerunning: should anyone arrive sooner? Should the other player win?

Run the same command. On tick `1` the first three groups are unchanged, but the last two now read `02000000 00000000`: **2–0**. Only the value of the pickup changed. To see why the distinction matters, run:

```sh
cargo run --locked --quiet --bin trusted-tick -- trace wait 2
```

Player 1 waits for one tick, so player 2 reaches the pickup first. The same two-point rule now gives **0–2**. With the original rule that recording gives **0–1**.

## 3. Put the game back

Change `+= 2` back to `+= 1`, save, and rerun the `both` command. You should see **1–0** again. Check the original recordings against their expected results:

```sh
cargo test --locked --bin trusted-tick duel::pickup_duel -- --exact
```

If the test reports a score of two where it expected one, check the line you edited; don’t change the expected result. This lesson was exercised on Windows 11, Rust 1.94.1, against `924a254`.

**Next:** [Replay the headless pickup duel](../CONTRIBUTING.md#replay-the-headless-pickup-duel) · [Game callbacks and the trusted fixture surface](machine.md#deterministic-luau-trusted-pickup-duel-profile) · [Run the material inspector](../README.md#run-the-material-inspector).
