#!/usr/bin/env python3
"""Poke a Bluetooth-connected Huion K40 through BlueZ. Needs python3-dbus and python3-gobject.

  k40-ble-probe.py chars                      list GATT characteristics
  k40-ble-probe.py query <index> [...]        send CD <index> queries, print notifications
  k40-ble-probe.py listen [seconds]           print notifications (stops 10 s after the last)
  k40-ble-probe.py write <hex>                write raw bytes to the command characteristic
  k40-ble-probe.py label <group> <key> <text> / group <n> <name>

The device must already be paired and connected (bluetoothctl pair/connect).
"""
import sys
import time

import dbus
import dbus.mainloop.glib
from gi.repository import GLib

FFE1 = "0000ffe1-0000-1000-8000-00805f9b34fb"
FFE2 = "0000ffe2-0000-1000-8000-00805f9b34fb"


def main():
    dbus.mainloop.glib.DBusGMainLoop(set_as_default=True)
    bus = dbus.SystemBus()
    objs = dbus.Interface(bus.get_object("org.bluez", "/"), "org.freedesktop.DBus.ObjectManager").GetManagedObjects()
    dev = next((p for p, i in objs.items() if "org.bluez.Device1" in i
                and "Keydial" in str(i["org.bluez.Device1"].get("Name", "")) and i["org.bluez.Device1"]["Connected"]), None)
    if not dev:
        sys.exit("no connected Keydial device")
    chars = {}
    for p, i in sorted(objs.items()):
        c = i.get("org.bluez.GattCharacteristic1")
        if c and p.startswith(dev):
            chars[p] = (str(c["UUID"]), [str(f) for f in c["Flags"]])

    def find(uuid):
        return next(dbus.Interface(bus.get_object("org.bluez", p), "org.bluez.GattCharacteristic1")
                    for p, (u, _) in chars.items() if u == uuid)

    args = sys.argv[1:] or ["chars"]
    cmd = args[0]
    if cmd == "chars":
        svc = {p: str(i["org.bluez.GattService1"]["UUID"]) for p, i in objs.items() if "org.bluez.GattService1" in i}
        for p, (u, f) in chars.items():
            print(p[len(dev):], svc.get(p.rsplit("/", 1)[0], "?")[4:8], u, ",".join(f))
        return

    loop = GLib.MainLoop()
    last = [time.time()]
    seen = [False]

    def on_props(iface, changed, _inv, path=None):
        if "Value" in changed:
            v = bytes(changed["Value"])
            last[0] = time.time()
            seen[0] = True
            print(f"{time.strftime('%H:%M:%S')} {chars[path][0][4:8]} {v.hex()}", flush=True)

    bus.add_signal_receiver(on_props, "PropertiesChanged", "org.freedesktop.DBus.Properties",
                            "org.bluez", path_keyword="path")
    find(FFE1).StartNotify()
    tx = find(FFE2)
    try:
        tx.StartNotify()  # replies may come back on the command characteristic
    except dbus.DBusException as e:
        print("ffe2 notify:", e.get_dbus_message())

    def write(data):
        tx.WriteValue(dbus.Array([dbus.Byte(b) for b in data], signature="y"), {"type": "command"})

    def name_packet(header, text):
        raw = text.encode("utf-16-le")[:0x38]
        return bytes(header) + bytes([len(raw)]) + raw + bytes(64 - len(header) - 1 - len(raw))

    limit = 15.0
    if cmd == "query":
        for n, idx in enumerate(args[1:]):
            GLib.timeout_add(300 * (n + 1), lambda i=int(idx): (print(f"-> CD {i}", flush=True), write([0xCD, i, 0, 0, 0, 0, 0, 0])) and False)
        limit = 0.3 * len(args) + 2
    elif cmd == "write":
        GLib.timeout_add(300, lambda: write(bytes.fromhex(args[1])) and False)
        limit = 3
    elif cmd == "group":
        GLib.timeout_add(300, lambda: write(name_packet([0x18, 1, 5, 3, int(args[1])], args[2])) and False)
        limit = 2
    elif cmd == "label":
        GLib.timeout_add(300, lambda: write(name_packet([0x18, 2, 5, 3, int(args[1]), 0, int(args[2])], args[3])) and False)
        limit = 2
    elif cmd == "listen":
        limit = float(args[1]) if len(args) > 1 else 15.0
    else:
        sys.exit(__doc__)

    start = time.time()

    def tick():
        idle_stop = cmd == "listen" and seen[0] and time.time() - last[0] > 10
        if time.time() - start > limit or idle_stop:
            loop.quit()
            return False
        return True

    GLib.timeout_add(200, tick)
    loop.run()


if __name__ == "__main__":
    main()
