# ADR 0002: A standard pad and native keyboard/mouse, bound to game actions

**Status:** Working design for #16; not implemented or a frozen wire format. Applies on Windows and Linux without Steam running.

## What a player can use

| Source | AX controls |
|---|---|
| Pad face and center | South, East, West, North by physical position, not printed letter; Menu/Start and View/Select. Guide/Home is reserved for the host. |
| Pad directions | Four D-pad buttons (adjacent pairs form diagonals); two independent two-axis sticks, each clickable (L3/R3). X right and Y up are positive. |
| Pad shoulders | Digital LB/RB and separate analog LT/RT, each zero at rest and one at full travel. Pressing one trigger never cancels the other. |
| Keyboard | Bind any available physical key, including modifiers, function keys and keypad; display the current layout’s key label. OS-reserved shortcuts and text/IME are not gameplay input. |
| Mouse | Bind primary, secondary, middle and reported side buttons, horizontal/vertical wheel and relative X/Y motion. Pointer motion is displacement, not a joystick position. No forced cursor recenter or virtual-stick speed cap. |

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

**Why this shape:** an Xbox-letter ABI mislabels other pads; routing all KBM through a virtual pad loses native mouse aim. Borrow [Steam Input’s action/binding distinction](https://partner.steamgames.com/doc/features/steam_controller/concepts) and [mixed-input guidance](https://partner.steamgames.com/doc/features/steam_controller/getting_started_for_devs), not its SDK. Revisit if physical Input Bench runs or measured 16-player packets cannot meet the machine targets.
