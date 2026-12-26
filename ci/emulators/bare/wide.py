#!/usr/bin/env python3
"""wide.py IN OUT - puts a program for 64-bit ARM with 32-bit pointers (ELF, or Apple's Mach-O) into an ELF file for 64-bit pointers

The instructions are the same, but no emulator loads such programs. This only works for those that need nothing from a system.
"""
import struct, sys

with open(sys.argv[1], "rb") as f:
    data = f.read()
order, parts, start = "<", [], 0  # each part: where it is in the file, its address, its size there, its size in memory
if data[:4] == b"\x7fELF":
    order = "<>"[data[5] - 1]
    start, headers = struct.unpack_from(order + "II", data, 24)
    for i in range(*struct.unpack_from(order + "H", data, 44)):
        kind, offset, address, _, size, memory = struct.unpack_from(order + "6I", data, headers + 32 * i)
        if kind == 1:
            parts.append((offset, address, size, memory))
else:
    at = 28
    for _ in range(*struct.unpack_from("I", data, 16)):
        kind, length = struct.unpack_from("II", data, at)
        if kind == 1:
            address, memory, offset, size, allowed = struct.unpack_from("5I", data, at + 24)
            if allowed:  # The first page isn't.
                parts.append((offset, address, size, memory))
        elif kind == 0x80000028:
            (start,) = struct.unpack_from("Q", data, at + 8)
        at += length
    start += next(address for offset, address, *_ in parts if not offset)

FRONT = 1 << 16  # The old file comes behind this, so that each part stays at the same place of a page.
head = struct.pack(order + "4sBBB9xHHIQQQIHHHHHH", b"\x7fELF", 2, "<>".index(order) + 1, 1, 2, 183, 1, start, 64, 0, 0, 64, 56, len(parts), 0, 0, 0)
for offset, address, size, memory in parts:
    head += struct.pack(order + "IIQQQQQQ", 1, 7, FRONT + offset, address, address, size, memory, FRONT)
with open(sys.argv[2], "wb") as f:
    f.write(head.ljust(FRONT, b"\0") + data)
