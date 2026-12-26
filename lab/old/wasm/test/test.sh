#!/usr/bin/env bash
# test.sh [NAME...] - tests the package for JavaScript in target/packages with random data, beside the zlib that every browser
#   has: in all versions of Node.js that are here and the oldest one that README.md promises, in Deno and Bun, and in Chrome and
#   Firefox. On a Mac, it only does this in Safari. Then npm installs the package, and TypeScript checks a program that uses it.
# It is for GitHub's machines, and downloads Deno, Bun and the old Node.js.
set -euo pipefail
cd "$(dirname "$0")/../.."
. ci/bundles/functions.sh
[ -z "${*#wasm}" ] || { echo "This only tests wasm, not $*"; exit 1; }
archive=$(archive wasm) work=$PWD/target/test-wasm seed=${GITHUB_RUN_NUMBER:-1}
rm -rf "$work"; mkdir -p "$work"
tar -C "$work" -xzf "$archive"
folder=$(echo "$work"/*-js)
case $(uname) in
Darwin) system="macOS $(sw_vers -productVersion), $(sysctl -n machdep.cpu.brand_string)";;
*) system="Linux, $(sed -n 's/^model name[^:]*: *//p' /proc/cpuinfo | head -1)";;
esac
random() { # COMMAND...
	"$@" test.mjs "$folder" 500 "$seed" | tee "$work/log"
	ci/tested.sh wasm native "random data" "$(head -1 "$work/log"), $system" "$archive"
}
if [ "$(uname)" = Darwin ]; then
	try "Safari" random node wasm/test/run.mjs safari
	finish "The package for JavaScript"
	exit
fi

tools() {
	cd "$work"
	download https://github.com/denoland/deno/releases/download/v2.9.10/deno-x86_64-unknown-linux-gnu.zip \
		8ce63c0f2940d01c56d01c24669876398f2308ace98791f0648e882e09cb2b63 deno.zip
	download https://github.com/oven-sh/bun/releases/download/bun-v1.5.0/bun-linux-x64.zip \
		a88270d43012c3dd0bf41f1977af753851c383b179c889ae1dba822c43533b8e bun.zip
	download https://nodejs.org/dist/v20.16.0/node-v20.16.0-linux-x64.tar.xz \
		c30af7dfea46de7d8b9b370fa33b8b15440bc93f0a686af8601bbb48b82f16c0 node.tar.xz
	unzip -q deno.zip; unzip -q bun.zip; tar -xJf node.tar.xz
}
try "Deno, Bun and Node.js 20 can be downloaded" tools
for node in "$work"/node-*/bin/node /opt/hostedtoolcache/node/*/x64/bin/node; do try "Node.js $("$node" --version)" random "$node" wasm/test/run.mjs here; done
try "Deno" random "$work/deno" run --allow-read wasm/test/run.mjs here
try "Bun" random "$work/bun-linux-x64/bun" wasm/test/run.mjs here
export PATH=$PATH:${CHROMEWEBDRIVER:-}:${GECKOWEBDRIVER:-}
for browser in chrome firefox; do try "$browser" random node wasm/test/run.mjs $browser; done

types() { # WHERE IT IS FROM
	mkdir "$work/$1"
	sed "s|'zmash'|'$2'|" wasm/test/types.ts >"$work/$1/types.ts"
	cd "$work/$1"; echo '{"type": "module"}' >package.json
	[ "$1" != npm ] || npm install --offline --no-audit --no-fund "$archive"
	"$work/deno" run --check --allow-read types.ts
}
try "types, for a package that npm has installed" types npm "zmash"
try "types, for a file" types file "$folder/zmash.js"

sizes() { # FILE...
	local f
	for f; do echo "\`$(basename "$f")\` has $(stat -c %s "$f") bytes, $(gzip -9 -n <"$f" | wc -c) with gzip, and $(brotli -q 11 <"$f" | wc -c) with Brotli."; done
}
finish "The package for JavaScript on $system. $(sizes "$folder/zmash.wasm" "$folder/zmash.js" | tr '\n' ' ')"
