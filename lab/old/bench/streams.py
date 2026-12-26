#!/usr/bin/env python3
"""streams.py OUT_DIR LEVEL FILE... - copies files to OUT_DIR and puts the raw DEFLATE stream that zlib makes of each beside it (FILE.raw)."""
import os, shutil, sys, zlib
out, level = sys.argv[1], int(sys.argv[2])
os.makedirs(out, exist_ok=True)
for path in sys.argv[3:]:
    to = os.path.join(out, os.path.basename(path))
    shutil.copyfile(path, to)
    c = zlib.compressobj(level, zlib.DEFLATED, -15)
    with open(path, "rb") as f, open(to + ".raw", "wb") as g:
        g.write(c.compress(f.read()) + c.flush())
