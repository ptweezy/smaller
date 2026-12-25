#!/usr/bin/env python3
"""Prints src/crc32_table.h: tables for reading 8 bytes at a time."""
t = [[0] * 256 for _ in range(8)]
for i in range(256):
    c = i
    for _ in range(8):
        c = c >> 1 ^ (0xEDB88320 if c & 1 else 0)
    t[0][i] = c
for k in range(1, 8):
    for i in range(256):
        t[k][i] = t[k - 1][i] >> 8 ^ t[0][t[k - 1][i] & 255]
print("/* Made by tools/crc32_table.py. crc32_table[k][b] is the CRC-32 of byte b followed by k zero bytes. */")
print("static const u32 crc32_table[8][256] = {")
for row in t:
    print("\t{")
    for i in range(0, 256, 8):
        print("\t\t" + " ".join(f"0x{x:08x}," for x in row[i:i + 8]))
    print("\t},")
print("};")
