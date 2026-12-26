#!/usr/bin/env bash
# build-tests.sh TARGET... - compiles the tests in Rust for other systems, except for the last step. That one needs the system's
#   own libraries, so its compiler does it there: inside.sh links and runs them. They are in target/tests/TARGET.
# It needs no compiler or files of these systems, only rustup, which has Rust's standard library for some of them. For the
# others, it gets built, too, which needs the component rust-src.
set -euo pipefail
[ $# -ge 1 ] || { sed -n '2,5s/^# \{0,1\}//p' "$0"; exit 2; }
cd "$(dirname "$0")/../.."

# Instead of linking, this gathers what the compiler wants to have linked: the files, and "args" with what remains. Which linker
# is used is up to the other system's compiler.
linker=$PWD/target/tests/gather; mkdir -p target/tests
cat >"$linker" <<'END'
#!/usr/bin/env bash
set -euo pipefail
all=("$@"); for ((i = 0; i < $#; i++)); do if [ "${all[i]}" = -o ]; then out=${all[i + 1]}; fi; done
name=$(basename "$out"); name=${name%-*}; dir=$GATHER/$name; rm -rf "$dir"; mkdir -p "$dir"; n=0
for f; do case $f in /*.o) cp "$f" "$out"; break;; esac; done # The compiler wants to have a file that it can strip.
while [ $# -gt 0 ]; do
	case $1 in
	-o | -L) shift;;
	-L* | -B* | -fuse-ld=* | *--fix-cortex-a53-843419) ;; # Old linkers don't know the last one, which is for a CPU that isn't here.
	/*) n=$((n + 1)); f=$n-$(basename "$1"); f=${f/%.rlib/.a}; cp "$1" "$dir/$f"; echo "$f";;
	*) echo "$1";;
	esac
	shift
done >"$dir/args"
END
chmod +x "$linker"

for target; do
	rm -rf "target/tests/$target"; export GATHER=$PWD/target/tests/$target
	std=(-Z build-std=std,test)
	if rustup target list | cut -d' ' -f1 | grep -x "$target" >/dev/null; then std=(); rustup target add "$target"; fi
	flags=$(eval "$(ci/targets.py --about "$target")"; echo "$flags") # the package's, such as the marks that OpenBSD wants to see
	case $target in *-musl*) flags="$flags -Ctarget-feature=-crt-static";; esac # A static program with musl can't load zlib.
	config=(); [ -z "$flags" ] || config=(--config "build.rustflags=[$(printf "'%s', " $flags)]") # RUSTFLAGS would replace .cargo/config.toml.
	variable=CARGO_TARGET_$(tr 'a-z.-' 'A-Z__' <<<"$target")_LINKER
	# Tests need panics that unwind. Cargo knows that, but not for a standard library that it has to build.
	env "$variable=$linker" CARGO_PROFILE_RELEASE_PANIC=unwind RUSTC_BOOTSTRAP=1 \
		cargo test -q --release --lib --test all --no-run --target "$target" ${config[@]+"${config[@]}"} ${std[@]+"${std[@]}"}
	du -sh "target/tests/$target"
done
