# ADR 0002: A standard pad and native keyboard/mouse, bound to game actions

**Status:** Working design for #16; not implemented or a frozen wire format. Applies on Windows and Linux without Steam running.

## What a player can use

| Source | AX controls |
|---|---|
| Pad face and center | South, East, West, North by physical position, not printed letter; Menu/Start and View/Select. Guide/Home is reserved for the host. |
| Pad directions | Four D-pad buttons (adjacent pairs form diagonals); two independent two-axis sticks, each clickable (L3/R3). X right and Y up are positive. |
| Pad shoulders | Digital LB/RB and separate analog LT/RT, each zero at rest and one at full travel. Pressing one trigger never cancels the other. |
| Keyboard | Bind any available physical key, including modifiers, function keys and keypad; display the current layout’s key label. OS-reserved shortcuts and text/IME are not gameplay input. |
| Mouse | Bind primary, secondary, middle and reported side buttons, horizontal/vertical wheel and relative X/Y motion. Pointer motion is displacement, not a joystick position. No virtual-stick speed cap. The cursor is free by default. A live game can [request confinement or hidden capture](../luau-reference.md#choose-the-local-mouse-mode-in-draw) in draw. Only the local host controls the cursor and releases it on focus loss or exit. |

## What a cartridge reads

A cart declares named actions and default bindings; the player can override them per cart on the host. Luau reads one action sample per player slot per simulation tick, not device IDs or OS events. Types: **button** (held, pressed, released), **scalar** (e.g. trigger travel), **vector** (e.g. movement or stick look rate), and **delta** (e.g. mouse look or wheel steps). Every control above is independently bindable; there is no keyboard-to-gamepad emulation requirement. Menu/navigation and play can use distinct action sets. Gameplay-affecting set changes take effect at a defined tick boundary; do not reinterpret old input using the current menu or bindings.

| Arena example | Gamepad default | Keyboard/mouse default |
|---|---|---|
| Move | Left stick | Physical WASD cluster |
| Look | Right stick → look rate | Relative mouse → look delta |
| Jump / fire | South / RT | Space / primary mouse |
| Menu confirm / back | South / East | Enter / Escape |

Assign each device to one explicit local seat; keyboard and mouse share a seat by default. Reconnecting a pad must not silently claim another player's slot. A digital action bound to a trigger uses a documented press threshold and lower release threshold after calibration; the independent analog value is still available.

The game integrates stick rate over the **fixed tick** and adds mouse displacement once (not times frame delta). A pad and mouse can be active together on one assigned seat; changing the displayed prompt must not disable either. Digital bindings combine as OR: releasing one source does not release a still-held action. Opposite digital directions cancel; clamp diagonal movement to unit length. For simultaneous movement vectors choose the greatest magnitude, breaking ties by declared binding order. Accumulate deltas within the tick. Show the bound key/button with a text fallback; glyphs, calibration, sensitivity and device identity are local presentation/settings, never authority.

## Tick and rollback boundary

Apply host calibration/dead zones and quantize **once** before committing the immutable per-seat tick record. Keep both edges of a tap between ticks; suppress OS key repeat. Drain relative motion/wheel once, not on redraw or during replay. Focus loss, disconnect and seat reassignment clear stale buttons/axes/deltas; a held input must return to neutral before it can fire on reacquisition. Rebind at a tick boundary without synthesizing a press. Absolute UI pointer and text input stay local unless a cart explicitly encodes a gameplay action.

History, networking and replays consume the same canonical action sample, identified by the cart’s action schema. Replay must not need the original devices, bindings, sensitivity or keyboard layout. Exact bit widths, rounding/saturation, packet budget and overflow policy belong to #16/#29 and qualification, not to this layout decision. Gyro, paddles, touch surfaces, haptics, online profiles and an action-layer stack are not baseline requirements.

Cartridges can [suggest button bindings and describe actions](../luau-reference.md#suggest-controls-and-show-live-prompts). Console resolves defaults, player overrides and device assignments locally. During draw, `ax.binding(slot, action, index?)` returns one effective display label for a local player. Replays and scripted tests need no device profile. The ROM digest includes the author's suggestions. The action schema and tick bytes exclude all labels, defaults and overrides.

### Development sample (#209)

A session or recording associates its ordered slots with one action schema: the exact ordered list of unique, nonblank names (at most 64 UTF-8 bytes each) and kinds. Within each kind, declaration order assigns the bit or array index. This profile admits 1–16 slots, up to 64 buttons and two each of scalar, vector and delta. Local bindings and physical IDs are not part of schema identity. A replay supplies its recorded schema and ordered samples, not events; both replay and local submission reject mismatched schemas, incorrect slot counts, nonzero undeclared fields and invalid values.

The sample retains the 44-byte little-endian layout from #162: three `u64` masks (held, pressed, released), two X/Y vectors (`i16`), two scalars (`u16`), and two X/Y deltas (`i16`). A button may have both edges in one tick, regardless of its final held state; a press alone must end held and a release alone must end up. Button bindings combine as OR, so releasing one source need not release the action. Scalars use the maximum calibrated travel among their bindings, from 0 to 65535. Each declared vector lies inside the integer disk of radius 32767. Opposite digital directions cancel. To clamp an overlength vector, divide each axis times 32767 by the ceiling of its length, truncating toward zero; choose the greatest resulting squared magnitude, with ties going to the first binding.

Timestamp order uses one monotonic session origin: `floor(ns * hz / 1_000_000_000)`. Exact boundary ties go to the new tick; equal timestamps preserve source order. Seal a tick only after its event prefix is complete. Apply the host-selected dead zone per calibrated stick axis or trigger before mapping: clamp to the input range, map the dead zone to zero and rescale the remaining travel, rounding nearest with ties away from neutral. Digital trigger bindings press at 32768 and release at 24575. Relative X/Y and wheel use signed integer host units; sum all assigned contributions per action before saturating to −32768…32767. Drain once per tick. Focus loss discards earlier relative reports for the seat; device loss discards that device's earlier reports. Route changes happen between ticks; on reacquisition the host supplies current physical button states so a held button must go up but a fresh press can register immediately.

This is a development data contract for the trusted mapper, local input history and replay. It is not a packet format, public guest API, or live device qualification. The same independent two-seat byte fixture runs in the Windows and Linux `Check` matrix via `cargo test --locked --test action_samples` (included by workspace tests).

**Why this shape:** an Xbox-letter ABI mislabels other pads; routing all KBM through a virtual pad loses native mouse aim. Borrow [Steam Input’s action/binding distinction](https://partner.steamgames.com/doc/features/steam_controller/concepts) and [mixed-input guidance](https://partner.steamgames.com/doc/features/steam_controller/getting_started_for_devs), not its SDK. Revisit if physical Input Bench runs or measured 16-player packets cannot meet the machine targets.
