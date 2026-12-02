#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
# Copyright (C) 2026 hoshimiyatenka
#
# This file is part of Tiangong Office. See LICENSE and
# LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.
"""Generates scripts/installer/tiangong-office.ico.

The icon is drawn procedurally so the repository carries no third-party art:
a rounded plate, a page with three text lines and a red seal. Each size is
supersampled four times and box-filtered, then stored as a PNG entry inside the
ICO container, which Windows Vista and later accept for every size.

Run from anywhere: python scripts/installer/make-icon.py
"""

import math
import struct
import zlib
from pathlib import Path

SIZES = (16, 32, 48, 64, 256)
SUPERSAMPLE = 4
PLATE = (22, 32, 58, 255)
PAGE = (247, 245, 239, 255)
LINE = (140, 147, 168, 255)
SEAL = (200, 55, 45, 255)


def rounded_rect(x, y, left, top, right, bottom, radius):
    if not (left <= x <= right and top <= y <= bottom):
        return False
    cx = min(max(x, left + radius), right - radius)
    cy = min(max(y, top + radius), bottom - radius)
    return (x - cx) ** 2 + (y - cy) ** 2 <= radius**2


def sample(u, v):
    """Returns the RGBA colour at unit coordinates (0..1)."""
    if not rounded_rect(u, v, 0.04, 0.04, 0.96, 0.96, 0.20):
        return (0, 0, 0, 0)
    if rounded_rect(u, v, 0.26, 0.16, 0.74, 0.84, 0.05):
        if (u - 0.62) ** 2 + (v - 0.70) ** 2 <= 0.075**2:
            return SEAL
        for top, right in ((0.32, 0.64), (0.42, 0.64), (0.52, 0.56)):
            if 0.34 <= u <= right and top <= v <= top + 0.045:
                return LINE
        return PAGE
    return PLATE


def render(size):
    scale = size * SUPERSAMPLE
    pixels = []
    for py in range(size):
        row = []
        for px in range(size):
            r = g = b = a = 0
            for sy in range(SUPERSAMPLE):
                for sx in range(SUPERSAMPLE):
                    u = (px * SUPERSAMPLE + sx + 0.5) / scale
                    v = (py * SUPERSAMPLE + sy + 0.5) / scale
                    cr, cg, cb, ca = sample(u, v)
                    r += cr * ca
                    g += cg * ca
                    b += cb * ca
                    a += ca
            count = SUPERSAMPLE * SUPERSAMPLE
            if a:
                row.append((round(r / a), round(g / a), round(b / a), round(a / count)))
            else:
                row.append((0, 0, 0, 0))
        pixels.append(row)
    return pixels


def png(pixels):
    size = len(pixels)
    raw = bytearray()
    for row in pixels:
        raw.append(0)
        for r, g, b, a in row:
            raw.extend((r, g, b, a))

    def chunk(tag, payload):
        body = tag + payload
        return (
            struct.pack(">I", len(payload))
            + body
            + struct.pack(">I", zlib.crc32(body) & 0xFFFFFFFF)
        )

    header = struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", header)
        + chunk(b"IDAT", zlib.compress(bytes(raw), 9))
        + chunk(b"IEND", b"")
    )


def main():
    images = [png(render(size)) for size in SIZES]
    directory = struct.pack("<HHH", 0, 1, len(images))
    offset = 6 + 16 * len(images)
    entries = b""
    payload = b""
    for size, image in zip(SIZES, images):
        entries += struct.pack(
            "<BBBBHHII",
            size % 256,
            size % 256,
            0,
            0,
            1,
            32,
            len(image),
            offset,
        )
        payload += image
        offset += len(image)
    target = Path(__file__).with_name("tiangong-office.ico")
    target.write_bytes(directory + entries + payload)
    print(f"wrote {target} ({target.stat().st_size} bytes, sizes {list(SIZES)})")


if __name__ == "__main__":
    main()
