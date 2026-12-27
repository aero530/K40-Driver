# Presets taken from Huion's Windows driver

The groups and dial functions in `crates/k40d/src/presets.toml` reproduce what Huion's Windows
driver (HuionKeyboard 20.0.1.67) ships for the K40 (`HUION_T221`). This file records where
each one comes from. Nothing here needed the device: bindings live entirely on the host, so
the settings files and the driver binary are the whole story.

## Sources

- `%APPDATA%\HuionKeyboard\data.rs` is a plain ZIP. Its `EKeySetting.dt` (JSON) holds the
  factory settings, `TabletLayout.dt` the position of every control in the device picture.
- `HuionKeyboard.exe` holds the lists shown in the dial settings page.
- `TabletDriver.exe` turns a dial step into input with `SendInput`. The function addresses
  below are from that binary.

## Groups

Six groups exist; the first three are filled in, the others are empty. `key0`–`key7` are our
keys 1–8, `key8`/`key9` the preset buttons (previous/next group).

| Key | General presets (`通用预设`) | Photoshop1 | Photoshop2 |
|---|---|---|---|
| 1 | Ctrl+Z | Ctrl+Z | L |
| 2 | Backspace | Delete | K |
| 3 | Ctrl+C | Ctrl+C | Ctrl+D |
| 4 | V | Ctrl+V | Ctrl+Shift+I |
| 5 | Ctrl+V | V | Ctrl |
| 6 | B | B | Alt |
| 7 | Space | Space | Ctrl+S |
| 8 | E | E | nothing |
| Inner dial | Default 1, rotate canvas | Default 1, rotate canvas | Default 2, brush size |
| Outer ring | Default 3, scroll | Default 3, scroll | Default 0, zoom canvas |

Huion shows the key combination on the screen. Our labels name what the key does in Photoshop
where that is clearer.

`MKey0` is the inner dial and `MKey1` the outer ring: `MKey<n>` is dial byte `n + 1` of the
input report (`FUN_00444870`), and in `TabletLayout.dt` dial 0 is the smaller rectangle.

## Dial functions

A dial has a class (`CurMuxFuncClass`) and, within it, a function index. Clockwise is report
direction `01`. "Reverse" swaps the two columns.

| Class | Function | Clockwise | Counter-clockwise | In `presets.toml` |
|---|---|---|---|---|
| 1 Default (`FUN_004626a0`) | 0 Zoom In/Out Canvas | Ctrl+= | Ctrl+- | General: Zoom canvas |
| | 1 Rotate Canvas | Alt+F13 | Alt+F14 | General: Rotate canvas |
| | 2 Zoom In/Out Brush Size | ] | [ | General: Brush size |
| | 3 Scroll up/down | wheel up | wheel down | General: Scroll |
| 4 Multimedia (`FUN_00467920`) | 0 previous/next track | previous track | next track | Media: Previous/next track |
| | 1 Volume Adjustment | volume up | volume down | Media: Volume |
| | 2 Previous/Next Frame | Left | Right | Media: Previous/next frame |
| 5 Photoshop (`FUN_00462c90`) | Adjust Selected Parameters | Up | Down | Photoshop: Adjust selected parameter |
| | Switch Layers | Alt+] | Alt+[ | Photoshop: Switch layers |
| | Brush Size | ] | [ | General: Brush size |
| | Brush Flow | Shift+digits | Shift+digits | not included |
| | Brush Opacity | digits | digits | not included |
| | Rotate Canvas | Alt+F13 | Alt+F14 | General: Rotate canvas |
| 5 Lightroom (`FUN_004630e0`) | Adjust the Selected Slider | wheel up | wheel down | General: Scroll |
| 5 Premiere Pro (`FUN_00463190`) | Previous Frame/Next Frame | Left | Right | Media: Previous/next frame |
| | Adjust the Selected Slider | wheel up | wheel down | General: Scroll |
| | Time Unit Scaling | - | = | Premiere Pro: Time unit scaling |
| 5 Clip Studio Paint (`FUN_00463330`) | Zoom In/Out Canvas | wheel up | wheel down | General: Scroll |
| | Rotate Canvas | ' | - | Clip Studio Paint: Rotate canvas |
| 5 TVPaint Animation (`FUN_00463480`) | Previous Frame/Next Frame | Right | Left | TVPaint Animation: Previous/next frame |
| | Adjust Selected Parameters | wheel up | wheel down | General: Scroll |
| | Switch Layers | Up | Down | Photoshop: Adjust selected parameter |

Functions that send the same input appear once in `presets.toml`.

The other two classes are not functions with a fixed meaning:

- 2 Custom: one key combination for each direction. Any dial action in our config does this.
- 3 Mouse (`FUN_00462870`): the wheel with any of Ctrl, Shift, Alt and Win held
  (`ModifyKeyForMouse`, bits 1, 2, 4, 8). Our scroll action does this with `with`, as in
  `{ scroll = "up", with = "ctrl" }`. `presets.toml` has Ctrl+scroll, Shift+scroll and
  Alt+scroll under "Mouse"; other mixes can be set by hand. The Windows driver lets go of the
  keys 200 ms after the last step, we do so after every step.

## Differences

- Brush Flow and Brush Opacity keep a number in the driver (starting at 50), change it with
  each step and type it into Photoshop. Our actions have no state, so they are left out.
- The Windows driver drops dial steps that arrive within 25 ms of the previous one. We act on
  every step.
- The names of functions 0–3 in the Default class follow the order of the list in
  `HuionKeyboard.exe`; the driver itself only has the numbers.
- "Sensibility" is stored per dial but read nowhere in the driver's dial handling.
- Alt+F13/Alt+F14 (rotate canvas) is not a shortcut Photoshop has out of the box; it has to be
  assigned there, as on Windows.
