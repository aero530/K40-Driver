# Huion Keydial Remote K40 — USB protocol

Status: wired USB, from a live capture on Windows (Huion driver 20.0.1.67, firmware
`HUION_T221_250807`). Decoded capture: `captures/decoded/01-plug-init.txt`.
Static-analysis notes live in `protocol-static.md`. Bluetooth is not covered yet.

Confidence: **O** = observed on the wire, **I** = inferred, **?** = unknown.

## Device

| | |
|---|---|
| VID:PID | `256c:2002`, bcdDevice 1.12, product string "Huion Keydial K40" |
| Huion model name | `HUION_T221` |
| Power | bus powered flag set, remote wakeup, 480 mA |

| Interface | Class | Endpoint | Report IDs | Purpose |
|---|---|---|---|---|
| 0 | HID, no subclass | `0x81` IN 64 B / 2 ms, `0x01` OUT 64 B | `0x08` input (11 B payload), `0x18` feature (63 B payload) | Vendor channel, usage page `0xFF00` |
| 1 | HID boot keyboard | `0x82` IN 16 B | `0x03` keyboard (+LED output), `0x04` consumer (16-bit usage) | Default-mode keystrokes |
| 2 | HID | `0x83` IN 64 B | `0x05` mouse: 5 buttons, 16-bit X/Y, 8-bit wheel | Default-mode mouse/scroll |

Raw report descriptors:

```
if0: 0600ff0901a10185087558950109018102c0 0600ff0901a10185187508953f0901b102c0
if1: 05010906a1018503050719e029e7150025017501950881027508950181010508190129057501950591027503950191010507190029f1150025f1750895068100c0050c0901a1018504050c19002a80031500268003751095018100c0
if2: 05010902a10109018505a1000509190129051500250175019505810275039501810105010930093116008026ff7f751095028106050109381581257f750895018106c0c0
```

## Vendor mode and startup (O)

The Huion driver reads these string descriptors (langid `0x0409`) with plain
`GET_DESCRIPTOR(STRING)` control requests. Reading index 200 is what switches the K20 into
vendor mode; the K40 is assumed to behave the same (I — confirm from Linux).

| Index | Response | Meaning |
|---|---|---|
| 201 | `HUION_T221_250807` | Firmware name and date (O) |
| 200 | `14 03 01 00 00 01 00 00 00 00 00 00 00 0e 00 80 40 00 32 10` | Capability "magic bytes"; `0e` is probably the button count (I) |
| 202 | `HUION Animation Technology Co.,ltd` | Vendor (O) |
| 209 | `06 03 64 00 00 00` | Battery percent in byte 2 (I: only 100 seen). Polled about every 3 min |
| 220 | `06 03 0f 00 00 00` | Get sleep time in minutes. Values seen: 15, 30, 60 |
| 218 / 219 | `06 03 01 00 00 00` | Step sleep time up / down one notch; re-read 220 afterwards |
| 222 | `06 03 01 00 00 00` | Get screen rotation, 1–4 |
| 221 | `06 03 0n 00 00 00` | Step rotation to the next value (1→2→3→4→1) |
| 217 | (garbage) | Not implemented on the K40: returns 130 bytes of firmware memory. Brightness (215–217) is therefore treated as unsupported |

After this, interface 0 reports all input and interfaces 1 and 2 stay silent (O).

## Input reports, interface 0, report ID `0x08` (O)

12 bytes including the report ID.

**Buttons:** `08 e0 01 01 <mask, little-endian> 00 ...`. Sent on every change; all-zero mask
means everything released.

Bit map (O, `captures/decoded/02-settings.txt`):

Physical layout: two concentric dials at the top (they only rotate), a screen flanked by two
columns of four keys, and two preset buttons (`<` `>`) at the bottom.

| Bits | Control |
|---|---|
| 0, 2, 4, 6 | Left column keys, top to bottom (keys 1, 3, 5, 7) |
| 1, 3, 5, 7 | Right column keys, top to bottom (keys 2, 4, 6, 8) |
| 12 | Preset button `<` (previous) |
| 13 | Preset button `>` (next) |

**Dials:** `08 f1 01 <dial> 00 <dir> 00 ...`, one report per detent.

- `dial`: `01` = inner dial, `02` = outer ring
- `dir`: `01` = clockwise, `02` = counter-clockwise

**Preset (group) switching is done by the host (O).** When a preset button is pressed the
device sends only the button event. The driver then sends the new group's name and all eight
labels.

## Feature report `0x18`, interface 0 (O)

64 bytes, sent with HID `SET_REPORT(feature)`. The driver leaves about 100 ms between
commands and 1 s after a group name.

**Set group name** — `18 01 05 03 <group> <len> <name UTF-16LE> 00...`

**Set key label** — `18 02 05 03 <group> 00 <key> <len> <label UTF-16LE> 00...`

- `len` is the label length in bytes (2 × characters, max `0x38`).
- `key` runs 1–8.
- `group` runs 1–6. The device shows whichever group was written last; there is no separate
  "select group" command. Huion's defaults: 1 "General presets", 2 "Photoshop1",
  3 "Photoshop2"; unused groups have an empty name and "No Function" labels.
- Changing one binding in the app re-sends that group's labels.

Example: `18 02 05 03 01 00 01 0c 43 00 74 00 72 00 6c 00 2b 00 5a 00` labels key 1 "Ctrl+Z".

## Verified from Linux (O)

On Fedora 45 (kernel 7.2) the device binds to `hid-generic` and gets `hidraw0..2`.
`tools/k40-probe.py` reads the string indexes through usbfs without detaching any driver and
writes labels with `HIDIOCSFEATURE` on the interface-0 hidraw node.

## Other traffic

- `SET_REPORT(output) id 0x03` on interface 1, payload `00`/`01`: the host keyboard LED state
  (Num Lock). Not part of the K40 protocol.

## Host-side behaviour (I)

Bindings are not stored on the device in vendor mode. The device sends raw button and dial
events and the Huion driver injects the bound keystrokes through its `vmulti` virtual HID
driver. Only names and labels are pushed to the screen.

## From static analysis, not yet seen on the wire (I)

Details and function addresses are in `protocol-static.md`.

**More string-descriptor indexes**

| Index | Use |
|---|---|
| 205 | Read when the driver exits; may restore default mode |
| 215 / 216 / 217 | Brightness step, step, get |
| 218 / 219 / 220 | Sleep time step, step, get |
| 221 / 222 | Rotation |
| 232 | Returns an "Index" of unknown meaning |

This revises the table above: 222 is rotation-related, not charging status.

**Limits:** the group name can be up to `0x3A` bytes, a key label up to `0x38`. Button masks
are 32-bit (bytes 4–7). Group and key numbers on the wire are the app's zero-based numbers
plus one.

**Bluetooth is not HID.** The driver uses a GATT service:

| UUID | Role |
|---|---|
| `0xFFE0` | Service |
| `0xFFE1` | Notify: 14-byte values; `08` followed by `value[2..12]` is the same report as on USB |
| `0xFFE2` | Write: queries are `CD <index> 00 00 00 00 00 00` (same indexes as the string descriptors, reply arrives as a notification with byte 1 = index); the 64-byte `18 ...` label packets are written here unchanged |

So the Linux daemon needs two transports: hidraw + USB control requests when wired, and
BlueZ GATT over D-Bus on Bluetooth.

## Bluetooth, verified on hardware (O)

Tested from Fedora 45 with BlueZ 5.87 (`tools/k40-ble-probe.py`). This supersedes the
static-analysis sketch above where they differ.

- Advertises as `Keydial Remote-920`, public address, appearance keyboard. Pairing mode: hold
  the left preset key (Bluetooth icon). It will not pair while the USB cable is plugged in.
- PnP ID `256c:8251`. Plain "Just Works" pairing and bonding.
- Services: standard HID over GATT (`0x1812`, appears as `hidraw` with HID ID
  `0005:256C:8251`), Battery (`0x180F`), Device Information, vendor `0xFFE0`, and a Telink
  OTA service (`00010203-...-1912`; never write to it).

**Vendor service `0xFFE0`**

| Characteristic | Direction | Format |
|---|---|---|
| `FFE1` notify | input events | `55 54 <11 bytes> <sum>` |
| `FFE2` write-without-response | queries and label packets | see below |
| `FFE2` notify | query replies | `<len> <index> <payload>` |

- Input: the 11 bytes are the USB report without its leading `08`. `sum` is the low byte of
  their sum. Dial reports carry a signed 16-bit delta after the direction byte
  (`01 01 00` clockwise, `02 ff ff` counter-clockwise). Only ±1 has been seen; larger values
  are taken to mean several detents (I).
- Query: write `CD <index> 00 00 00 00 00 00`. Index numbers are the USB string indexes.
  The reply's second byte echoes the index instead of the `03` descriptor type:

| Index | Reply | Note |
|---|---|---|
| 201 | `13 c9 "HUION_T221_250801"` | ASCII here, UTF-16 on USB; the date differs from the USB string |
| 200 | `14 c8 01 00 00 01 ... 32 10` | Same capability bytes as USB |
| 209 | `06 d1 63 64 00 00` | Battery; two bytes here (`63 64`) against one on USB. Prefer the standard Battery service |
| 220 | `06 dc 0f 00 00 00` | Sleep minutes |
| 222 | `06 de 01 00 00 00` | Rotation |
| 202 | none | Answered on USB only; over Bluetooth the query is ignored |
| 218, 219, 221 | not tested | Sleep and rotation steps. `k40d` does not depend on a reply; it reads 220 or 222 again |

- Labels and group names: the same 64-byte `18 ...` packet as USB, written unchanged to
  `FFE2`. Confirmed on the screen.
- Vendor input notifications flow as soon as `FFE1` is subscribed; no query is needed first.
- Keys, both dials and both preset buttons all report this way, with the same bit map as USB.
- After every (re)connect the device is in default mode: until the first vendor query is
  answered it sends its built-in shortcuts on the standard HID channel (a dial detent is
  `KEY_NEXTSONG`, for example) and nothing on `FFE1`. The first query after a connect is
  usually lost, so retry quickly. Once a query has been answered the HID channel goes silent
  and events arrive on `FFE1`. A driver should grab the HID input nodes to keep the built-in
  events away from applications during that window.
- The press that wakes the device from sleep is consumed by the reconnect and never reported.

## Open questions

1. Battery values below 100 and any charging indication.
2. Whether string 205 restores default mode, and what 232 returns.
3. Bluetooth: confirm the GATT framing and pairing on hardware.
