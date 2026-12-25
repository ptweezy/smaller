#!/usr/bin/env bash
# package.sh TARGET [OUTDIR] - builds the C library for one of Rust's platforms (see targets.py) and packs it up.
#   It makes zmash-VERSION-TARGET.tar.gz (.zip for Windows) in OUTDIR (target/packages), and a .json file with the same
#   name that says what is in it. README.md describes both. All platforms need rustup's component rust-src.
#   With REUSE=1, it keeps a package that is there already.
set -euo pipefail
[ $# -ge 1 ] || { sed -n '2,5s/^# \{0,1\}//p' "$0"; exit 2; }
cd "$(dirname "$0")/.."
target=$1 out=${2:-target/packages}
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
name=zmash-$version-$target dir=target/package/zmash-$version-$target
for archive in "$out/$name".{zip,tar.gz}; do
	if [ -n "${REUSE:-}" ] && [ -f "$archive" ]; then echo "$archive"; exit; fi
done
rm -rf "$dir"; mkdir -p "$dir/include" "$dir/lib" "$out"

# The compiler is the stable one. This only allows it to build Rust's core and alloc from their source, which makes the
# library several times smaller: only what it uses is in it, compiled with its own settings.
RUSTC_BOOTSTRAP=1 cargo rustc -q --release -p zmash-capi --target "$target" --crate-type staticlib -Z build-std=core,alloc
built=target/$target/release
if [ -f "$built/zmash.lib" ]; then cp "$built/zmash.lib" "$dir/lib/"; else cp "$built/libzmash.a" "$dir/lib/"; fi
cp capi/include/zmash.h "$dir/include/"
cp LICENSE-MIT LICENSE-APACHE README.md "$dir/"

files=$(cd "$dir" && find . -type f | sed 's/^\.\///' | sort)
case $target in
*-windows-*) archive=$name.zip; rm -f "$out/$archive"
	(cd target/package && if command -v zip >/dev/null; then zip -qr - "$name"; else 7z a -bso0 -tzip -so x "$name"; fi) >"$out/$archive";;
*) archive=$name.tar.gz; tar -C target/package --owner=0 --group=0 --numeric-owner -czf "$out/$archive" "$name";;
esac
python3 - "$target" "$version" "$archive" $files >"$out/$name.json" <<'END'
import json, subprocess, sys
target, version, archive, *files = sys.argv[1:]
rustc = subprocess.run(["rustc", "--version"], capture_output=True, text=True).stdout.strip()
print(json.dumps({"target": target, "version": version, "archive": archive, "rustc": rustc, "files": files}, indent=1))
END
echo "$out/$archive"
