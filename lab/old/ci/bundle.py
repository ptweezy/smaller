#!/usr/bin/env python3
"""bundle.py TARGET FOLDER ARCHIVE - packs up a bundle, for the scripts bundle-*.sh

TARGET is what the bundle is for: xcframework, android or wasm. A .tgz gets the folder itself, .zip and .aar only what is in it.
The same files and the same commit always make the same archive. Beside it, a .json file says what is in it, with these fields:
  target, version, commit, rustc   what it is for, and what it was made from
  archive, files                   its name, and the names of the files in it
  checksum                         the SHA-256 of the archive. Package.swift needs this for an XCFramework.
  code                             the size of a WebAssembly module
"""
import hashlib, json, os, sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path[:0] = [HERE, os.path.join(HERE, "packages")]
import pack, targets


def main():
    if len(sys.argv) != 4:
        sys.exit(__doc__)
    target, folder, archive = sys.argv[1], os.path.abspath(sys.argv[2]), sys.argv[3]
    if not archive.endswith(".tgz"):
        folder += "/."
    os.makedirs(os.path.dirname(archive) or ".", exist_ok=True)
    pack.pack(folder, archive)
    paths = [os.path.join(where, f) for where, _, files in os.walk(folder) for f in files]
    with open(archive, "rb") as f:
        checksum = hashlib.sha256(f.read()).hexdigest()
    say = {
        "target": target, "version": targets.VERSION, "commit": pack.commit(), "rustc": pack.run("rustc", "--version"),
        "archive": os.path.basename(archive), "checksum": checksum,
        "files": sorted(os.path.relpath(path, os.path.dirname(folder)).replace(os.sep, "/") for path in paths),
    }
    if modules := [path for path in paths if path.endswith(".wasm")]:
        say["code"] = sum(map(os.path.getsize, modules))
    with open(os.path.splitext(archive)[0] + ".json", "w", encoding="utf-8", newline="\n") as f:
        json.dump(say, f, indent=1)
        f.write("\n")
    print(archive)


if __name__ == "__main__":
    main()
