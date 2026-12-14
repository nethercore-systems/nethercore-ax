# Game API help

Use the [pickup entry](../examples/pickup/main.luau) with the [matching CPU Player](cpu-player.md#try-the-pickup-duel). These are development bindings at `2e90cca`, not a compatibility promise. The host installs `ax` before loading your entry. Its fields are read-only. Game has neither the trusted fixture’s `fixture_session` nor the Editor’s `editor_clock` or project grants. System adds nothing to Game.

## Optional VS Code setup

Target: VS Code 1.149.0 with JohnnyMorganz.luau-lsp 1.71.0, standard platform. The extension manifest was checked, but interactive verification is pending. This setup needs no project execution, imports or changes to Luau source.

1. Copy `examples/pickup` outside the checkout as `source`. Before opening it, create `source/.vscode`, put [ax-game.d.luau](ax-game.d.luau) there and save the following as `source/.vscode/settings.json`. Use a clean editor profile with only Luau Language Server enabled. Do not enable project tasks or tools.

```json
{
    "luau-lsp.platform.type": "standard",
    "luau-lsp.sourcemap.enabled": false,
    "luau-lsp.sourcemap.autogenerate": false,
    "luau-lsp.types.definitionFiles": {"AX": ".vscode/ax-game.d.luau"},
    "editor.wordBasedSuggestions": "off",
    "editor.inlineSuggest.enabled": false,
    "chat.disableAIFeatures": true
}
```

2. Open `source` as the folder, not its parent. Run **Developer: Reload Window** from the Command Palette. Open `main.luau` in Luau mode. At the first `ax.input` in `update`, trigger suggestions (Ctrl+Space) just after `ax.`. Compare with the `ax.` rows below. Hover `input` for `slot: number` and `AXUpdateOnlyInput`. Trigger suggestions after `ax.input(1).buttons.` for `held`, `pressed` and `released`. Change `input` to `inpt`, check Problems at the edited word, then undo and check the diagnostic clears. Neither of the other profiles’ names above should complete as globals.
3. Set `luau-lsp.types.definitionFiles` to `{}` and reload the window. Check that AX completions and hover disappear. Restore the mapping, reload and repeat. Do not save edits to `main.luau`. From the copy’s parent, run `ax-export source off.axrom` while disabled and `ax-export source on.axrom` after restoring, using the same build. Compare with `cmp off.axrom on.axrom` in Bash. Run the [four-tick tie](cpu-player.md#try-the-pickup-duel) with each ROM: expect slot 1 to win 1–0 on tick 1.

Only declared payloads belong in the ROM. A file in the folder is not a new asset binding. The declarations describe AX calls, not the [standard-library compatibility matrix](https://github.com/nethercore-systems/nethercore-ax/issues/351). Editor builtins can exceed Game grants. Static types cannot enforce phase, frozen tables, numeric ranges, asset IDs, the shape of your sample or every positional ray field.

## Calls by phase

**Any** means entry load, `init`, `update` and `draw`. Writes to frozen tables fault. Unless noted, invalid arguments or phases below fault the call rather than returning an error code. All calls share Game work and memory limits.

| Example | When | Arguments, result and failure behavior |
| --- | --- | --- |
| `ax.session()` | Any | No arguments. Frozen context: version, mode, seed, player_count, slots, optional team IDs by slot and integer params. Missing keys give nil. No call-specific errors. |
| `ax.record("west")` | Any | String ID → frozen [record](cpu-player.md#read-two-placements-of-one-pickup) with id, kind, optional mesh, world and properties. Missing ID or scene gives nil, not a fault. |
| `ax.random_u16()` | Any | No arguments. Integer 0–65535 from the session-seeded stream; draw advances only its temporary copy. No call-specific errors. |
| `random_u16()` | Any | Same no-argument function and result as `ax.random_u16()`, not another stream. No call-specific errors. |
| `ax.input(1)` | Update only | Integer slot 1 through `ax.session().player_count` → frozen [tick sample](luau-reference.md#read-actions-in-update). Invalid slot or phase faults. |
| `ax.finish_match({scores = {1, 0}})` | Update only | Copies one outcome; no return values. Use `draw = true` alone, or one nonempty table: `winners` (distinct IDs), `scores` (signed 32-bit integers by ID) or `ranks` (1 to participant count by ID). For non-draw forms add `teams = true` to use team IDs instead of slots. Unknown IDs, mixed forms and invalid values fault. Only the first confirmed result leaves Game. |
| `ax.query({"ray", 2, {0,0}, {1,0}, 6, {}, 1, {}, 1})` | Update only | [Axis ray](collision-queries.md): dimension, origin, direction, range, boxes, mask, exclusions, limit. Returns ordered distance/ID pairs and nil (empty list on miss), or nil and `invalid` (including wrong phase), `unsupported` or `budget`. |
| `ax.view()` | Draw | No arguments. Frozen view with `slot` (nil for spectator) and the entry’s `sample` (nil if omitted). Returns nil outside draw; indexing nil faults. |
| `ax.rect(8, 4, 6, 2, 65535)` | Draw only | Integer x, y, positive width and height, RGB24. Records a rectangle. Invalid geometry or color faults. |
| `ax.mesh(0, 0, 0, 16777215)` | Draw only | Finite binary32 x, y, z offsets in metres, RGB24 or [standard material](render-measurements.md); optionally supply both a known clip ID and finite seconds. Records the cartridge mesh. Bad fields, unknown maps or invalid clip/time pairs fault. |
| `ax.canvas(160, 128)` | Draw only | Positive integer logical width and height for the HUD. Repeating or calling after a HUD quad faults. Omit for view pixels. |
| `ax.sprite(1, 1, 1, 1, 1, 8, 4, 6, 2, 4294967295)` | Draw only | Atlas ID, source x/y/width/height, destination x/y/width/height, RGBA8, optional clip. Records one quad. Negative source origin or nonpositive sizes fault. |
| `ax.text(1, "2", 8, 4, 255)` | Draw only | Font ID, UTF-8 string, x, y, RGBA8, optional clip. Records one quad per scalar, advancing eight units. Invalid UTF-8 faults; unsupported glyphs use a replacement box. |

Draw commands return no values. Each view allows 32 rectangles, 32 meshes and 32 shared sprite/glyph quads; overflow faults. Use signed 32-bit integer pixel coordinates and sizes, unsigned 32-bit HUD IDs and straight linear RGBA8 (red first). The optional clip is a half-open `{left, top, right, bottom}`. Malformed coordinates fault; missing HUD handles and out-of-atlas regions skip the affected quad with a renderer diagnostic. See the [playable round](../examples/pickup/round.luau) for atlas 1 and font 1.

After a binding change run `cargo test --locked -p ax-bench --lib game::vm::baseline::game_author_help -- --exact`. It compares the actual pickup Game environment against the names in the declarations and example column, not signatures or editor behavior. Repeat the editor checks above for those.
