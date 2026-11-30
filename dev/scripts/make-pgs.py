#!/usr/bin/env python3
"""Write a minimal PGS (Blu-ray .sup) subtitle stream for test media.

ffmpeg can't encode image subtitles from text, so this builds one by hand: a white box
with a black border near the bottom of the frame, shown for 1.8 s every 2 s from t=1 s until
DURATION (short captions, like real ones, so seeking anywhere lands near one).

    make-pgs.py OUT.sup WIDTH HEIGHT DURATION
"""

import struct
import sys


def segment(pts: float, kind: int, data: bytes) -> bytes:
    ticks = int(pts * 90_000)
    return b"PG" + struct.pack(">IIBH", ticks, ticks, kind, len(data)) + data


def rle(rows):
    out = bytearray()
    for row in rows:
        i = 0
        while i < len(row):
            color = row[i]
            run = 1
            while i + run < len(row) and row[i + run] == color and run < 16383:
                run += 1
            if color != 0 and run < 3:
                out += bytes([color]) * run
            elif color == 0:
                out += bytes([0, run]) if run < 64 else bytes([0, 0x40 | (run >> 8), run & 0xFF])
            elif run < 64:
                out += bytes([0, 0x80 | run, color])
            else:
                out += bytes([0, 0xC0 | (run >> 8), run & 0xFF, color])
            i += run
        out += b"\x00\x00"
    return bytes(out)


def display_set(pts, width, height, number, obj=None):
    count = 1 if obj else 0
    pcs = struct.pack(">HHBHBBBB", width, height, 0x10, number, 0x80 if obj else 0x00, 0, 0, count)
    if obj:
        x, y, w, h, _ = obj
        pcs += struct.pack(">HBBHH", 0, 0, 0, x, y)
    out = segment(pts, 0x16, pcs)
    if obj:
        x, y, w, h, data = obj
        out += segment(pts, 0x17, struct.pack(">BBHHHH", 1, 0, x, y, w, h))
        # Palette: 1 = opaque white, 2 = opaque black (Y, Cr, Cb, alpha; BT.709 limited).
        pds = struct.pack(">BB", 0, 0) + bytes([1, 235, 128, 128, 255, 2, 16, 128, 128, 255])
        out += segment(pts, 0x14, pds)
        body = struct.pack(">HH", w, h) + data
        length = len(body)
        ods = struct.pack(">HBB", 0, 0, 0xC0) + length.to_bytes(3, "big") + body
        out += segment(pts, 0x15, ods)
    else:
        out += segment(pts, 0x17, struct.pack(">BBHHHH", 1, 0, 0, 0, 0, 0))
    return out + segment(pts, 0x80, b"")


def main():
    out = sys.argv[1]
    width, height = int(sys.argv[2]), int(sys.argv[3])
    duration = float(sys.argv[4])
    w, h = width // 2, height // 10
    rows = [[2] * w if r < 4 or r >= h - 4 else [2] * 4 + [1] * (w - 8) + [2] * 4 for r in range(h)]
    obj = ((width - w) // 2, height - h - height // 12, w, h, rle(rows))
    with open(out, "wb") as f:
        number, t = 0, 1.0
        while t + 1.8 <= duration:
            f.write(display_set(t, width, height, number, obj))
            f.write(display_set(t + 1.8, width, height, number + 1))
            number, t = number + 2, t + 2.0


if __name__ == "__main__":
    main()