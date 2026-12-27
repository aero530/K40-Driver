"""Decode a USBPcap capture of the Huion K40 without needing tshark.

Usage: python decode.py capture.pcap [--addr N] [--all] [--no-dedupe]

Prints, for the K40 (VID 256c), every control transfer (request + response paired by IRP)
and every interrupt/bulk transfer with payload.
"""
import argparse
import struct
import sys

XFER = {0: "ISO", 1: "INT", 2: "CTRL", 3: "BULK"}
DESC = {1: "DEVICE", 2: "CONFIG", 3: "STRING", 6: "QUALIFIER", 0x21: "HID", 0x22: "HID_REPORT"}


def packets(path):
    with open(path, "rb") as f:
        gh = f.read(24)
        magic, _, _, _, _, _, link = struct.unpack("<IHHiIII", gh)
        if magic != 0xA1B2C3D4 or link != 249:
            raise SystemExit(f"not a USBPcap pcap (magic={magic:#x} link={link})")
        t0 = None
        while True:
            ph = f.read(16)
            if len(ph) < 16:
                return
            sec, usec, incl, _ = struct.unpack("<IIII", ph)
            data = f.read(incl)
            if len(data) < 27:
                continue
            hlen, irp, status, func, info, bus, dev, ep, xfer, dlen = struct.unpack_from("<HQIHBHHBBI", data)
            t = sec + usec / 1e6
            t0 = t if t0 is None else t0
            yield {
                "t": t - t0, "irp": irp, "status": status, "func": func, "resp": bool(info & 1),
                "dev": dev, "ep": ep, "xfer": xfer,
                "stage": data[27] if xfer == 2 and hlen >= 28 else None,
                "data": data[hlen:],
            }


def describe_setup(s):
    bm, req, wval, widx, wlen = struct.unpack("<BBHHH", s[:8])
    if bm == 0x80 and req == 6:
        return f"GET_DESCRIPTOR {DESC.get(wval >> 8, hex(wval >> 8))} idx={wval & 0xff} lang={widx:#06x} len={wlen}"
    if bm == 0x81 and req == 6:
        return f"GET_DESCRIPTOR(if) {DESC.get(wval >> 8, hex(wval >> 8))} iface={widx} len={wlen}"
    if bm & 0x60 == 0x20:
        names = {1: "GET_REPORT", 2: "GET_IDLE", 3: "GET_PROTOCOL", 9: "SET_REPORT", 0xA: "SET_IDLE", 0xB: "SET_PROTOCOL"}
        rt = {1: "in", 2: "out", 3: "feature"}.get(wval >> 8, "")
        return f"HID {names.get(req, req)} {rt} id={wval & 0xff:#04x} iface={widx} len={wlen}"
    return f"bm={bm:#04x} req={req} wValue={wval:#06x} wIndex={widx:#06x} wLen={wlen}"


def utf16(b):
    if len(b) >= 2 and b[1] == 3:
        return b[2:b[0]].decode("utf-16-le", "replace")
    return None


def main():
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    ap = argparse.ArgumentParser()
    ap.add_argument("pcap")
    ap.add_argument("--addr", type=int)
    ap.add_argument("--all", action="store_true", help="include standard enumeration requests")
    ap.add_argument("--no-dedupe", action="store_true")
    a = ap.parse_args()

    pk = list(packets(a.pcap))
    addr = a.addr
    if addr is None:
        for p in pk:  # last device whose device descriptor says VID 256c
            d = p["data"]
            if p["xfer"] == 2 and p["resp"] and len(d) >= 18 and d[0] == 18 and d[1] == 1 and d[8:10] == b"\x6c\x25":
                addr = p["dev"]
    print(f"# device address {addr}; {len(pk)} packets")

    pending = {}
    last, rep = None, 0

    def flush():
        nonlocal rep
        if rep:
            print(f"{'':>10}   (repeated {rep} more times)")
            rep = 0

    for p in pk:
        if p["dev"] != addr:
            continue
        d = p["data"]
        if p["xfer"] == 2:
            if p["stage"] == 0 and not p["resp"]:
                pending[p["irp"]] = (p, d[:8], d[8:])
                continue
            req = pending.pop(p["irp"], None)
            if not req:
                continue
            rp, setup, out = req
            line = describe_setup(setup)
            if not a.all and line.startswith("GET_DESCRIPTOR") and "STRING" not in line and "HID_REPORT" not in line:
                continue
            flush()
            last = None
            extra = f" out={out.hex()}" if out else ""
            s = utf16(d) if "STRING" in line else None
            body = f" -> {d.hex()}" if d else ""
            if s is not None:
                body += f"  {s!r}"
            st = "" if p["status"] == 0 else f" STATUS={p['status']:#x}"
            print(f"{rp['t']:10.3f} {line}{extra}{body}{st}")
        elif d:
            key = (p["ep"], d)
            if key == last and not a.no_dedupe:
                rep += 1
                continue
            flush()
            last = key
            print(f"{p['t']:10.3f} {XFER[p['xfer']]} ep={p['ep']:#04x} {d.hex()}")
    flush()


if __name__ == "__main__":
    sys.exit(main())
