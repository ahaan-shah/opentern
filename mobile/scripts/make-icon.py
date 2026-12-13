#!/usr/bin/env python3
"""Draws the launcher icon (no third-party modules: zlib + struct only)."""

import struct
import zlib
from pathlib import Path

SIZE = 192
BG = (11, 14, 20)
GRID = (30, 41, 59)
UP = (34, 197, 94)
DOWN = (239, 68, 68)

px = [[BG for _ in range(SIZE)] for _ in range(SIZE)]

# A faint grid, like the chart's.
for i in range(0, SIZE, 24):
    for x in range(SIZE):
        px[i][x] = GRID
    for y in range(SIZE):
        px[y][i] = GRID

# Candles: (x, open, close, high, low) in pixels.
candles = [
    (36, 128, 100, 92, 136),
    (66, 104, 118, 96, 126),
    (96, 118, 86, 78, 124),
    (126, 90, 70, 60, 98),
    (156, 74, 52, 44, 84),
]
for x, o, c, hi, lo in candles:
    color = UP if c < o else DOWN
    top, bottom = min(o, c), max(o, c)
    for y in range(hi, lo + 1):
        px[y][x] = color
    for y in range(top, bottom + 1):
        for dx in (-4, -3, -2, -1, 0, 1, 2, 3, 4):
            if 0 <= x + dx < SIZE:
                px[y][x + dx] = color


def chunk(kind: bytes, data: bytes) -> bytes:
    return (
        struct.pack(">I", len(data))
        + kind
        + data
        + struct.pack(">I", zlib.crc32(kind + data) & 0xFFFFFFFF)
    )


raw = b"".join(b"\x00" + bytes(v for p in row for v in p) for row in px)
png = (
    b"\x89PNG\r\n\x1a\n"
    + chunk(b"IHDR", struct.pack(">IIBBBBB", SIZE, SIZE, 8, 2, 0, 0, 0))
    + chunk(b"IDAT", zlib.compress(raw, 9))
    + chunk(b"IEND", b"")
)

out = Path(__file__).resolve().parent.parent / "res" / "mipmap-xxxhdpi" / "ic_launcher.png"
out.parent.mkdir(parents=True, exist_ok=True)
out.write_bytes(png)
print(f"wrote {out}")
