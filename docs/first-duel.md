# Change the pickup duel’s scoring rule

Two players race for one pickup. Change the reward, catch the wrong score, then replay a race where a late release changes the winner. Place the matching `ax-devkit` and `ax-console` binaries side by side in one trusted directory on `PATH`. Start in a fresh writable directory using Bash (including Git Bash). No checkout, window or network connection is needed.

## 1. Run the unedited game

```sh
ax-devkit copy pickup race
ax-devkit test race
```

Keep the `Test folder: ax-test-…` name from this run. DevKit exports the game and asks Console to play the four cases in [race/tests.json](../examples/pickup/round-tests.json). `tie`, `second` and `late` check the winner. `opening` checks the first 15 ticks with a delayed start by seat one. The race must still be in progress.

Open [race/main.luau](../examples/pickup/round.luau). The round uses one seeded random draw to place the pickup. With seed 2 and no saves, it starts at x = 80 and the players start at 20 and 140. Each moves one pixel per three held ticks. In `tie` both hold for 180 ticks. They arrive together on tick **179** (counting from zero). The game moves both players before checking for contact in seat order, so seat one wins **1–0**.

## 2. Make the test fail, then recover

Change `local reward = 1` to `local reward = 2` in `race/main.luau`, save it and run:

```sh
ax-devkit test race --scenario tie
```

Expect exit 1: `result_mismatch` at tick 179, expected **1–0**, actual **2–0**. The race took exactly as long. Restore `local reward = 1`, save and repeat the command. It should pass. Leave the expected scores alone.

## 3. Move the ROM and replay the late release

Export the restored game. Replace `ax-test-REPLACE_ME` with the **first** test folder from step 1, not either tie-only run. Replay requires the same ROM and Console build. If your editor changed other bytes such as line endings, run `ax-devkit test race` again and use that new folder instead.

```sh
suite=ax-test-REPLACE_ME
ax-devkit export race race.axrom
mkdir replay
mv race.axrom replay/
cp "$suite/case-2.axr" replay/
cd replay
ax-console run race.axrom --replay case-2.axr --inspect initial --watch pickup --out start
ax-console run race.axrom --replay case-2.axr --inspect confirmed:179 --watch score.2 --out contact
ax-console run race.axrom --replay case-2.axr --inspect confirmed:181 --watch score.2 --out reset
```

Open `report.json` in each output directory and read `inspection.value`. Use fresh output names if you repeat a command.

| Directory | Value | What happened |
| --- | ---: | --- |
| `start` | 80 | The pickup is between the players before tick 0. |
| `contact` | 1 | Seat one releases at tick 179. After correcting the late input, the players are at 79 and 80. Seat two wins **0–1**. |
| `reset` | 0 | Seat two releases at 180, so both buttons are up. Both players press together at 181. Positions reset to 20 and 140 and both round scores clear. The confirmed `result` still says **0–1** at 179. |

The `late` checks follow both positions, both scores and the target, in that order. To see a wrong position fail even with the right winner, try the [late replay negative control](console.md#reproduce-a-late-pickup-release) from the parent directory with a fresh project name.
