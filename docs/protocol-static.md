# Huion Keydial Remote K40 (256c:2002, "HUION_T221") — protocol from static RE

Source: `%APPDATA%\HuionKeyboard\TabletDriver.exe` (32-bit MFC, sha256 `05bbc788…e239`), disassembled
statically. Addresses are VAs in that image (base 0x400000). Nothing here has been confirmed against
live hardware yet.

Confidence legend: **OBS** = read directly from code, **INF** = inferred from code/context,
**GUESS** = plausible but unverified, **UNK** = unknown.

The driver is Huion's generic tablet driver; the K40 is handled as model `T221` with two small
K40-specific additions (key-report handler, OLED text commands). Class names from log strings:
`ZTabletObj` (device), `ZBltObj` (BLE transport), `ZDevDetector`, `VMInterface` (vmulti virtual HID output).

---

## 1. Transports

`ZTabletObj` talks to a device over one of three transports, tried in this order in every command
function (e.g. FUN_0043a030, FUN_00439c60):

| Transport | Handle field | Used for | Confidence |
|---|---|---|---|
| WinUSB (`this+0x04`) | WinUSB interface | older tablets; string descriptors via `WinUsb_ControlTransfer` (`80 06 <idx> 03 09 04`), input via `WinUsb_ReadPipe` | OBS (not expected for K40) |
| HID (`m_hHID`, `this+0x1c`; `m_hHID_SetFeature`, `this+0x20`) | HID collection handles | USB wired (and anything Windows exposes as USB HID, i.e. presumably the 2.4G dongle) | OBS |
| BLE GATT (`ZBltObj` at `this+0x24`) | `BluetoothApis.dll` GATT | Bluetooth | OBS |

### 1.1 USB HID discovery (FUN_004385c0, FUN_00437b30, FUN_00437da0, FUN_0046f3b0, FUN_004392d0)

| Item | Finding | Confidence |
|---|---|---|
| Enumeration | `SetupDiGetClassDevs(HidD_GetHidGuid)`; device paths are matched **by substring only**, no usage-page check | OBS |
| Main path | must contain `vid_%04x&pid_%04x&mi_00` for a VID/PID from a table (fallback: `vid_256c` + `&mi_00`), and must **not** match the col02 pattern. For the K40 this is `MI_00&Col01` | OBS (col01 INF) |
| SetFeature path | contains `vid_%04x&pid_%04x&mi_00&col02` (fallback `vid_256c` … `&mi_00&col02`) | OBS |
| VID | default 0x256c set at 0x0046893a | OBS |
| PID list | not in the exe; comes from encrypted config (`Res.rs` / `data.rs`, "DevCfgInfo"). Any `vid_256c…&mi_00` is accepted by the fallback | INF |
| `m_hHID` (`this+0x1c`) | `CreateFileW(mainPath, GENERIC_READ\|WRITE, share RW, OVERLAPPED)`; used for `ReadFile` (input) and all `HidD_GetIndexedString` | OBS |
| `m_hHID_SetFeature` (`this+0x20`) | `CreateFileW(path@this+0x138, GENERIC_WRITE, share RW, FILE_ATTRIBUTE_NORMAL)`; used only for `HidD_SetFeature`. Path is the `…&mi_00&col02` collection | OBS (path→col02 INF) |
| MI_01 / MI_02 | never opened by the driver (standard keyboard/consumer/mouse) | INF |

### 1.2 Bluetooth LE discovery (FUN_0046d5f0, FUN_00438ae0, FUN_00436bb0, FUN_00436f20, FUN_00436fc0)

| Item | Finding | Confidence |
|---|---|---|
| Interface class GUID | `0000FFE0-0000-1000-8000-00805F9B34FB` (bytes at 0x634f38) — vendor GATT service 0xFFE0 | OBS |
| Path filter | path contains `BTHLEDEVICE` and `256C` (also `bthledevice#`, `dev_vid&02256c`); HID-over-GATT paths are matched with `vid&02256c` in FUN_00437b30 | OBS |
| Notify characteristic | short UUID **0xFFE1**, must be notifiable. Event callback FUN_004368c0 queues raw values (input data) | OBS |
| Command characteristic | short UUID **0xFFE2**, must be writable-without-response. Written for commands; also registered for notifications, callback FUN_00436890 stores each value in a map keyed by `value[1]` (command responses) | OBS |
| BLE PID | none checked (VID string only) | OBS |

So on Bluetooth the driver bypasses HID entirely and uses service FFE0 / chars FFE1 + FFE2.

---

## 2. Init sequence and "string descriptor" commands

On USB the control channel is **USB string descriptor reads** (`HidD_GetIndexedString(m_hHID, index, buf, 0x80)`),
exactly like the K20. On Linux: `GET_DESCRIPTOR(STRING, index, langid 0x0409)`; the payload described
below starts **after** the 2-byte `bLength, bDescriptorType(03)` header (WinUSB code path indexes `+2`
for the same fields).

On BLE the same index is sent as an 8-byte write to FFE2: `CD <index> 00 00 00 00 00 00`
(FUN_00437060: `BluetoothGATTBeginReliableWrite`, `SetCharacteristicValue(flags 0x20 = write without response)`,
`Sleep(100)`, `EndReliableWrite`), and the reply arrives as an FFE2 notification whose byte 1 == index
(FUN_00436910 → FUN_004374a0). Reply payload starts at byte 2 for most queries.

| Index (dec) | Name (mine) | Returns / effect | Function | Confidence |
|---|---|---|---|---|
| 0xC9 (201) | firmware name | UTF-16LE string `CCCCC_RRRR_DDDDDD`, e.g. `HUION_T221_yymmdd`: chars 0-4 = CustomerCode, chars 6-9 = RDCode (model), chars 11-16 = firmware date. Read **first** | FUN_0046ed70 (`GetRDCode_HID`) | OBS |
| 0xC8 (200) | params / enable vendor mode | binary, see 2.1. Read second at detect, and re-read on resume from sleep (`APM_ResumeAutomatic`, FUN_00444de0). Switching the device to vendor reports is a side effect (as on K20) | FUN_0046ed70, FUN_00444de0 | OBS (mode switch INF) |
| 0xCD (205) | leave vendor mode | read once in `~ZTabletObj` (0xD5 instead for customer `OEM24`); on BLE `SendCmd(0xCD)` is sent on disconnect | FUN_0043ca70 @0x43cc4a, FUN_00436e80 | OBS (meaning INF) |
| 0xD1 (209) | battery | USB: `payload[0]` = percent (driver rounds up to 20/40/60/80/100). WinUSB path additionally checks `payload[1]==0x64`. BLE: T216/T218/T22B/**T221** use `reply[3]`, other models `reply[4]` | FUN_0043a030, IPC msg 0x11 → reply key `PowerRate` | OBS |
| 0xD9 (217) | get brightness | `payload[0]` = level 1..5 (BLE `reply[2]`) | FUN_0043a4e0 | OBS |
| 0xD7 (215) | brightness step up | one step per read | FUN_0043a640 | OBS (direction INF) |
| 0xD8 (216) | brightness step down | one step per read | FUN_0043a750 | OBS (direction INF) |
| 0xDC (220) | get dormant (sleep) time level | `payload[0]`; raw 0x0F is mapped to 1; level 0..4 | FUN_0043a8e0 | OBS |
| 0xDA (218) | dormant level step up | | FUN_0043aaa0 | OBS (direction INF) |
| 0xDB (219) | dormant level step down | | FUN_0043abb0 | OBS (direction INF) |
| 0xDE (222) | get rotation | value compared against 0/90/180/270 after mapping | FUN_0043add0 | OBS |
| 0xDD (221) | rotation step | | FUN_0043acc0 | OBS |
| 0xE8 (232) | unknown "Index" query | `payload[0]` (BLE `reply[2]`), returned to GUI as `Index` (IPC msg 0x23). **GUESS: current key-group index on the device** | FUN_0043a320, FUN_0046bd50 | OBS / meaning GUESS |
| 0xD5 (213), 0xD4/0xD3 (or 0x80/0x7F for OEM16 M193/T205), 0xE7/0xE6, 0xE5 (229), 0xD6 (214) | tablet function toggles (touch on/off etc., `EnableTouchMonitor`) | pen-tablet features; not expected to matter for K40 | FUN_00439b50, 00439c60, 00439f10, 00439860 via FUN_00444e90 | OBS |
| arbitrary | generic reader | `HidD_GetIndexedString(m_hHID, idx, buf, 0x80)` | FUN_0043afb0 | OBS |

Set-style settings (brightness, dormant, rotation) are closed-loop: read current, read the step index,
`Sleep(100)`, re-read, max 10 iterations (FUN_0043a440, FUN_0043a860, FUN_0043af50). They are driven by GUI
IPC messages 0x24 (`Brightness`), 0x25 (`DormantTime`), 0x26 (`RotateDegree`) in FUN_0046aea0.

There is **no** firmware-version command other than string 201, and no periodic battery push was found:
battery is polled on request from the GUI.

### 2.1 String 200 payload (after the 2-byte descriptor header) — FUN_0046ed70 @0x46f13e, FUN_0043bac0

| Offset | Size | Field (JSON key in driver) | Confidence |
|---|---|---|---|
| 0 | 3 LE | `MaxX` | OBS |
| 3 | 3 LE | `MaxY` | OBS |
| 6 | 2 LE | `MaxPressure` (0 → 0x1FFF) | OBS |
| 8 | 2 LE | `LPI` | OBS |
| 10 | 1 | `PenButtons` | OBS |
| 11 | 1 | `ExpressKeys` (hardware key count) | OBS |
| 12 | 1 | `SoftKeys` | OBS |
| 13 | 1 | `TabletFunction` (capability bits) | OBS |
| 14 | 1 | `ProductType` | OBS |
| 15 | 1 | `PenAngel` | OBS |

Per-model facts such as `hkeyNum`, `bLCD`, `bBattery`, `bDormant`, `bBluetooth`, `KeyGroupNum`, key layout
(`KeyCode0`/`KeyCode1`) come from the encrypted `data.rs`/`Res.rs` keyed by `CustomerCode_RDCode`
(`HUION_T221`), not from the device (FUN_004507c0, FUN_00470810). INF.

---

## 3. Input reports (vendor collection)

Read loop: thread FUN_0043fa60 → FUN_00439660 → `ZTabletObj::Parse` FUN_00444870.

* USB HID: `ReadFile(m_hHID, buf, 14)` overlapped, 100 ms wait. OBS.
* BLE: FFE1 notification values are dequeued; only 14-byte values are used. Bytes `value[1..12]` become the
  12-byte report, `value[1]` is overwritten with `0x08`; values with `value[2] == 0xD1` are dropped. OBS.
* Parse requires `buf[0] == 0x08` and length ≥ 12 (log strings "Parse recv Error Pack"). OBS.

Dispatch on `buf[1]` (FUN_00444870):

| buf[1] | Meaning | Handler | K40-specific? | Confidence |
|---|---|---|---|---|
| 0xE0 | hardware keys | T221: FUN_00440bf0; others: FUN_00441680 | **yes** (selected when CustomerCode==`HUION` and RDCode==`T221`) | OBS |
| 0xF1 | dial rotation | FUN_00440d90(dial, dir) | generic | OBS |
| 0xE3 | keys (alt report) | FUN_00441680 | generic | OBS |
| 0xE1 | handled, purpose unclear (looks up function type 3 for current app) | FUN_00444a62 | generic | UNK |
| 0xE2 | soft keys bitmask in `buf[4..7]` (0 → release) | FUN_00442070 / FUN_00467310 | generic | OBS |
| 0xE4 | two-finger/gesture-like data `buf[2..3]`, `buf[4..11]` | FUN_00441990 | generic | UNK |
| 0xE8 | forwarded to a window (`buf[2..9]`) | inline | generic | UNK |
| 0xF0 | touch strip/ring position `buf[5]` | FUN_00441ac0 | generic | OBS |
| 0x80-0x85, 0x88/0x89, 0xA0/0xA1 | pen data | FUN_00440900 / 004409f0 / 00441cf0 / 00441e10 | generic | OBS |
| 0x00 | release everything | inline | generic | OBS |

No report type for battery, charging, sleep/wake, connection state or group switch exists in the parser.
OBS (absence). Those are either polled via string indexes or not reported at all.

### 3.1 Key report `08 E0` (K40 handler FUN_00440bf0)

```
byte: 0   1   2   3   4    5    6    7    8..11
      08  E0  ??  ??  m0   m1   m2   m3   (unused)
```

* `buf[4..7]` = 32-bit key state bitmask, bit n of byte k = raw key `8*k+n`; **state, not edge** (the driver
  diffs against the previous mask to derive press/release; all-zero = everything released). OBS.
* `buf[2]`, `buf[3]` are not read by the K40 handler (K20 sends `01 01`). OBS (not read) / values GUESS.
* Raw bit → logical key is looked up in the model layout table by `KeyCode0`/`KeyCode1`
  (FUN_00445300 → FUN_004591b0 with `"HUION_T221"`); entries with both codes non-zero are skipped. The table
  lives in encrypted `data.rs`, so **the bit assignment of the 8 keys and 2 dial presses is unknown**. UNK.

### 3.2 Dial report `08 F1` (FUN_00444b6c → FUN_00440d90)

```
byte: 0   1   2   3     4   5
      08  F1  ??  dial  ??  dir
```

* `buf[3]` = dial number, 1-based (driver uses `max(buf[3]-1, 0)`), so K40 should send 1 and 2. OBS (K40 values INF).
* `buf[5]` = direction: `0x01` vs anything else (FUN_004413e0 `cmp arg, 1`). Following other Huion v2
  devices the other value is probably `0xFF` (signed -1). OBS / GUESS.
* One detent per report; the driver coalesces repeats within 25 ms into a count. OBS.
* Dial **press** is not in this report; it must arrive as a bit in `08 E0`. INF.

---

## 4. Output commands (OLED text) — the only writes the driver does

Only two `HidD_SetFeature` call sites exist in the binary (FUN_0043b030, FUN_0043b320); there are no
`HidD_SetOutputReport`/`WriteFile` paths to the K40. OBS.

Transport: USB = `HidD_SetFeature(m_hHID_SetFeature, buf, 64)`, so report ID = `buf[0]` = **0x18**, 64 bytes
total. BLE = the same 64 bytes written to FFE2 (FUN_004371d0, `DataSize=0x40`, flags `0x40`). OBS.

| Command | Bytes (64 total, zero padded) | Source | Confidence |
|---|---|---|---|
| `K40_SetGroupName(group, name)` | `18 01 05 03 <group+1> <len> <name UTF-16LE…>` — `len` = byte length (2×chars), max 0x3A (29 chars); name starts at **offset 6** | FUN_0043b030 | OBS |
| `K40_SetEKeyName(group, key, name)` | `18 02 05 03 <group+1> 00 <key+1> <len> <name UTF-16LE…>` — `len` max 0x38 (28 chars); name starts at **offset 8** (verified: `lea ecx,[ebp-0x48]` vs buffer at `ebp-0x50`) | FUN_0043b320 | OBS |

`group` and `key` are 0-based on the host, 1-based on the wire. Bytes 2-3 (`05 03`) are constant. UNK meaning.
On `ERROR_DEVICE_NOT_CONNECTED` (0x48F) the driver triggers `RemoveAndReScanDevHID`.

### 4.1 `DoK40ShowEKeyV` / "K40_SetLCDText" (FUN_0043f380)

Worker task (type 0x65, dispatched from FUN_00444d10) carrying JSON from the GUI
(`HuionKeyboard.exe`, probably IPC msg 0x20 `OnDoEKeyCfg`, FUN_0046b6c0 — INF):
`{ "Time": n, "Type": t, "GroupNum": g, "GroupName": "...", "KeyText": ["...", ...] }`.

1. Drop if `Time` is older than the last processed one; skip if content equals the last sent. OBS.
2. `Type` 0 or 1: `K40_SetGroupName(g, GroupName)`, then `Sleep(1000)`. OBS.
3. `Type` 0 or 2: for `i` in `KeyText`: `K40_SetEKeyName(g, i, KeyText[i])`, `Sleep(100)` each. OBS.

There is no "select active group", "set brightness" or "clear screen" feature command. Which group the
OLED shows is therefore decided by the device (or implied by the last write). UNK.

---

## 5. Where key bindings live

**On the host.** Evidence (all OBS unless noted):

* The device is only ever sent display strings (section 4); no binding/keycode payload exists.
* Key and dial handlers resolve the action per foreground application (FUN_0043f170 gets the current app
  path; FUN_004404e0/FUN_00441520/FUN_00454cb0 look up the function) and then execute it.
* Execution uses `SendInput` (10+ call sites, e.g. 0x460f35, 0x4638b6) and the vmulti virtual HID
  (`VMInterface::Connect`, usage page 0xFF00).
* Config keys in the binary: `HKeys`, `MKeys`, `KeyGroup`, `CurGroupIndex`, `KeyCfgGroupNum`, `EKFunc`,
  `ModifyKey`, `Keys`, `MouseKeyFun`, `PluginCmd`…, stored in `TabletCfg.dt`.
* INF: MI_01/MI_02 (keyboard/mouse) are what the K40 uses in its default, non-vendor mode; reading string
  200 silences them in favour of `08 E0`/`08 F1` (K20 behaviour).

---

## 6. USB vs Bluetooth vs dongle

| Aspect | USB wired | Bluetooth | Confidence |
|---|---|---|---|
| Discovery | HID path `vid_256c&pid_xxxx&mi_00[&col02]` | GATT service 0xFFE0, path contains `BTHLEDEVICE` + `256C` | OBS |
| Query (string index N) | `GET_DESCRIPTOR(STRING, N)` | write FFE2 `CD N 00 00 00 00 00 00`, reply = FFE2 notification with `[1]==N` | OBS |
| Query payload offset | 0 (after descriptor header) | 2 (battery on T221: 3) | OBS |
| Input | 12-byte report `08 …` via `ReadFile` (14-byte buffer) | FFE1 notification, 14 bytes, report = `08` + `value[2..12]` | OBS |
| OLED text | Feature report 0x18, 64 bytes, on MI_00 col02 | same 64 bytes written to FFE2 | OBS |
| Exit | read string 0xCD | `CD CD 00…` on FFE2 | OBS |
| JSON flag | — | `BluetoothConnected` in TabletInfo | OBS |

2.4G dongle: no dongle-specific code, PID or string was found. If the dongle enumerates as
`vid_256c…&mi_00` it goes through the USB HID path unchanged. INF.

---

## 7. Open questions for a live capture

1. HID report descriptors of MI_00 col01/col02: confirm input report ID 0x08 (12 bytes) on col01 and feature
   report ID 0x18 (64 bytes) on col02; confirm usage pages.
2. Does reading string 200 alone switch the K40 to vendor reports (and mute MI_01/MI_02)? Does string 0xCD
   restore default mode?
3. `08 E0` bit assignment for the 8 keys, both dial presses and any group/profile button; values of `buf[2..3]`.
4. `08 F1`: values of `buf[3]` for each dial, and of `buf[5]` for CW vs CCW (`01` / `FF`?); `buf[2]`, `buf[4]`.
5. Is the active group switched on the device (and reported how?) or purely by the host? What does string
   0xE8 return — the current group index?
6. Meaning of `05 03` in the `18 01`/`18 02` commands; how many `KeyText` entries the GUI sends (8? 10 with
   dials?) and their order; what the OLED shows before any name is written; max visible characters.
7. Battery string 0xD1: full payload (level, max 0x64?, charging flag?) on USB and the exact BLE reply layout
   (why T221 uses byte 3).
8. Brightness (0xD9/0xD7/0xD8) and dormant (0xDC/0xDA/0xDB): actually supported by K40 firmware? Value
   ranges, and which index is up vs down. Dormant level → minutes mapping.
9. Any unsolicited reports on sleep/wake, charger plug, or link change (none are parsed by the driver).
10. BLE: exact FFE1 14-byte frame (`value[0]`, `value[1]`, `value[13]`), FFE2 reply frame header, whether the
    K40 also exposes HID-over-GATT, and pairing/encryption requirements.
11. 2.4G dongle VID/PID and whether string-descriptor commands and feature report 0x18 are proxied to the
    remote (out of scope for now).
12. Exact string 201 text and string 200 bytes from this unit.
