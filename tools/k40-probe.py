#!/usr/bin/env python3
"""Poke a wired Huion K40 from Linux using only the standard library. Run as root.

  k40-probe.py info                 read firmware, magic bytes, battery, settings
  k40-probe.py get <index>          read one string-descriptor index and print the raw bytes
  k40-probe.py listen [seconds]     switch to vendor mode and print decoded input reports
  k40-probe.py group <n> <name>     set a group name on the screen
  k40-probe.py label <group> <key> <text>
"""
import ctypes
import fcntl
import glob
import os
import select
import sys
import time

VID, PID = "256c", "2002"
USBDEVFS_CONTROL = 0xC0185500


class CtrlTransfer(ctypes.Structure):
    _fields_ = [("bRequestType", ctypes.c_uint8), ("bRequest", ctypes.c_uint8),
                ("wValue", ctypes.c_uint16), ("wIndex", ctypes.c_uint16),
                ("wLength", ctypes.c_uint16), ("timeout", ctypes.c_uint32),
                ("data", ctypes.c_void_p)]


def find():
    for d in glob.glob("/sys/bus/usb/devices/*"):
        try:
            if open(d + "/idVendor").read().strip() == VID and open(d + "/idProduct").read().strip() == PID:
                bus = int(open(d + "/busnum").read())
                dev = int(open(d + "/devnum").read())
                raws = glob.glob(d + "/*:1.0/*/hidraw/hidraw*")
                return f"/dev/bus/usb/{bus:03d}/{dev:03d}", "/dev/" + os.path.basename(raws[0])
        except (OSError, IndexError):
            continue
    sys.exit("K40 not found")


def get_string(usb_fd, index, length=130):
    buf = ctypes.create_string_buffer(length)
    ct = CtrlTransfer(0x80, 6, 0x0300 | index, 0x0409, length, 1000, ctypes.addressof(buf))
    n = fcntl.ioctl(usb_fd, USBDEVFS_CONTROL, ct)
    return buf.raw[:n]


def set_feature(hid_fd, data):
    buf = ctypes.create_string_buffer(bytes(data), len(data))
    fcntl.ioctl(hid_fd, 0xC0004806 | (len(data) << 16), buf)


def name_packet(header, text):
    raw = text.encode("utf-16-le")[:0x38]
    return bytes(header) + bytes([len(raw)]) + raw + bytes(64 - len(header) - 1 - len(raw))


def decode(r):
    if len(r) < 7 or r[0] != 0x08:
        return "? " + r.hex()
    if r[1] == 0xE0:
        mask = int.from_bytes(r[4:8], "little")
        names = [f"key{b + 1}" for b in range(8) if mask >> b & 1]
        names += [n for b, n in ((12, "prev"), (13, "next")) if mask >> b & 1]
        return "buttons: " + (" ".join(names) or "released") + (f"  (mask {mask:#x})" if mask >> 14 or mask & 0xF00 else "")
    if r[1] == 0xF1:
        return f"{ {1: 'inner dial', 2: 'outer ring'}.get(r[3], r[3]) } { {1: 'cw', 2: 'ccw'}.get(r[5], r[5]) }"
    return "? " + r.hex()


def main():
    args = sys.argv[1:] or ["info"]
    usb_path, hid_path = find()
    usb = os.open(usb_path, os.O_RDWR)
    cmd = args[0]
    if cmd == "info":
        for idx, what in ((201, "firmware"), (200, "magic"), (202, "vendor"), (209, "battery"),
                          (217, "brightness"), (220, "sleep minutes"), (222, "rotation")):
            try:
                d = get_string(usb, idx)
                text = d[2:].decode("utf-16-le", "replace") if idx in (201, 202) else ""
                print(f"{idx} {what:14} {d.hex()} {text}")
            except OSError as e:
                print(f"{idx} {what:14} error: {e}")
    elif cmd == "get":
        print(get_string(usb, int(args[1])).hex())
    elif cmd == "listen":
        # Watches all three interfaces so default-mode keyboard/mouse reports show up too.
        # Stops after the time limit, or 10 s after the last event once something arrived.
        print("magic:", get_string(usb, 200).hex(), flush=True)
        fds = {}
        for path in sorted(glob.glob(os.path.dirname(os.path.dirname(os.path.dirname(
                os.path.realpath("/sys/class/hidraw/" + os.path.basename(hid_path))))) + "/../*/*/hidraw/hidraw*")):
            fds[os.open("/dev/" + os.path.basename(path), os.O_RDONLY)] = os.path.basename(path)
        end = time.time() + float(args[1] if len(args) > 1 else 15)
        last = None
        while time.time() < end and (last is None or time.time() - last < 10):
            for fd in select.select(list(fds), [], [], 0.5)[0]:
                r = os.read(fd, 64)
                last = time.time()
                print(f"{fds[fd]} {r.hex():26} {decode(r)}", flush=True)
    elif cmd == "group":
        hid = os.open(hid_path, os.O_RDWR)
        set_feature(hid, name_packet([0x18, 1, 5, 3, int(args[1])], args[2]))
    elif cmd == "label":
        hid = os.open(hid_path, os.O_RDWR)
        set_feature(hid, name_packet([0x18, 2, 5, 3, int(args[1]), 0, int(args[2])], args[3]))
    else:
        sys.exit(__doc__)


if __name__ == "__main__":
    main()
