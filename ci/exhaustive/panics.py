#!/usr/bin/env python3
"""panics.py [LIBRARY] - where the release build of the C library can still panic, as far as the compiler knows

A check that the compiler can prove to be unnecessary isn't in the machine code any more. Each of the others ends in a call of
one of Rust's panic functions, which would end the program. This finds these calls, and lists the functions that they were
written in, with the lines, and which function of the C interface gets there. panics.txt says why no input does.

It works on Linux, with objdump and addr2line, also those of LLVM. LIBRARY has to be built with line numbers, which don't change the code
(CARGO_PROFILE_RELEASE_DEBUG=1), and with the feature "places" of zmash. Without that, all checks of a function that go through
src/common.rs share one call, which doesn't say where they are. Without LIBRARY, this builds one.
"""
import collections, os, pathlib, re, subprocess, sys

ROOT = pathlib.Path(__file__).resolve().parents[2]
KINDS = {  # Rust's functions, and what has gone wrong when they are called
    "panic_bounds_check": "index", "slice_index_fail": "range", "str_index": "range", "RangeError": "range", "unwrap_failed": "unwrap", "expect_failed": "expect",
    "handle_alloc_error": "no memory", "capacity_overflow": "too large", "panic_const": "arithmetic", "panic": "panic",
}
PANIC = re.compile(r"^<?(?:core|alloc|std)::.*(?:panic|fail|overflow|handle_alloc_error|handle_error)")


def output(*command, **more):
    return subprocess.run([str(c) for c in command], cwd=ROOT, check=True, stdout=subprocess.PIPE, text=True, **more).stdout


def short(name):
    """<zmash::deflate::header::Header>::new::{closure#0} -> deflate::header::Header::new"""
    name = re.sub(r"::\{closure#\d+\}|::<.*>$|zmash::|zmash_rs::", "", name)
    return re.sub(r"^<([^<> ]+)>", r"\1", name)


def calls(library):
    """All calls: the address of the instruction, the function that is called, and the one that it is in"""
    inside, found = "", []
    for line in output("objdump", "-d", "-C", "--no-show-raw-insn", library).splitlines():
        if m := re.match(r"[0-9a-f]+ <(.*)>:$", line):
            inside = m[1]
        elif m := re.match(r"\s*([0-9a-f]+):\s+(?:call|jmp|bl|b)\s+(?:0x)?[0-9a-f]+ <(.*?)(?:\+0x[0-9a-f]+)?>$", line):
            found.append((m[1], m[2], inside))
    return found


def written_in(library, addresses):
    """For each address, the innermost function of our own that this code comes from: (function, file, line), or None. Those in
    src/common.rs only stand for whoever calls them."""
    text = output("addr2line", "-e", library, "-a", "-f", "-i", "-C", *addresses)
    for part in re.split(r"^0x[0-9a-f]+\n", text, flags=re.M)[1:]:
        lines = part.splitlines()
        for function, place in zip(lines[::2], lines[1::2]):
            file, _, line = place.split(" ")[0].rpartition(":")
            file = file.removeprefix(f"{ROOT}/")
            # For a few instructions, the compiler doesn't know the line, and calls the file "zmash.21f6b4e0df57e02c-cgu.0".
            unknown = not file.endswith(".rs")
            if "zmash::common::" in function or file == "src/common.rs":
                continue
            if file.startswith(("src/", "capi/src/")) or unknown and re.match(r"<?(?:\(\) as )?zmash", function):
                yield short(function), "?" if unknown else file, "?" if unknown or line == "0" else line
                break
        else:
            yield None


def places(library, found):
    """The calls that panic, and where they were written. If that is in one of Rust's own functions, such as copy_within, whoever
    calls it is meant."""
    fails, all_places = {target for _, target, _ in found if PANIC.match(target)}, {}
    while True:
        those = [c for c in found if c[1] in fails and c[2] not in fails and c[2] != c[1]]
        new = [c for c in those if c not in all_places]
        all_places |= dict(zip(new, written_in(library, [address for address, _, _ in new])))
        more = {inside for c in new if not all_places[c] for inside in [c[2]] if not inside.startswith("zmash_")}
        if not more:
            return {c: all_places[c] for c in those}
        fails |= more


def entrances(found):
    """For each function, those of the C interface that can get there"""
    by, graph = collections.defaultdict(set), collections.defaultdict(set)
    for _, target, inside in found:
        graph[inside].add(target)
    for start in [f for f in graph if f.startswith("zmash_")]:
        todo = [start]
        while todo:
            f = todo.pop()
            if start not in by[f]:
                by[f].add(start)
                todo += graph.get(f, ())
    return by


def reasons():
    """panics.txt: a function, and behind a colon and a space, why it doesn't panic"""
    lines = (pathlib.Path(__file__).parent / "panics.txt").read_text().splitlines()
    return dict(line.split(": ", 1) for line in lines if line.strip() and not line.startswith("#"))


def main():
    if len(sys.argv) > 1 and sys.argv[1].startswith("-"):
        sys.exit(__doc__)
    library = pathlib.Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else ROOT / "target/panics/release/libzmash.so"
    if len(sys.argv) == 1:
        subprocess.run(["cargo", "build", "-q", "--release", "-p", "zmash-capi", "--features", "zmash_rs/places", "--target-dir",
                        "target/panics"], cwd=ROOT, check=True, env={**os.environ, "CARGO_PROFILE_RELEASE_DEBUG": "1"})
    found = calls(library)
    panics, by, known = places(library, found), entrances(found), reasons()
    functions = {}
    for (address, target, inside), place in panics.items():
        function, file, line = place or (short(inside), "?", "?")
        f = functions.setdefault(function, {"file": "?", "lines": set(), "kinds": collections.Counter(), "by": set()})
        f["file"] = file if f["file"] == "?" else f["file"]
        f["lines"].add(line)
        f["kinds"][next((v for k, v in KINDS.items() if k in target), short(target).split("::")[-1])] += 1
        f["by"] |= by[inside]
    print("| Function | Lines | Checks that are left | Called by | Why no input gets there |\n|---|---|---|---|---|")
    for name, f in sorted(functions.items(), key=lambda x: (x[1]["file"], x[0])):
        lines = ", ".join(sorted(f["lines"] - {"?"}, key=int)) or "?"
        kinds = ", ".join(f"{n}x {k}" for k, n in f["kinds"].items())
        by_whom = ", ".join(sorted(x.removeprefix("zmash_") for x in f["by"]))
        print(f"| `{name}` | {f['file']}: {lines} | {kinds} | {by_whom} | {known.get(name, '**nobody has said it yet**')} |")
    unknown, gone = functions.keys() - known.keys(), known.keys() - functions.keys()
    if gone:
        print(f"\nThese functions of panics.txt have no checks left, or not on this kind of CPU: {', '.join(sorted(gone))}")
    print(f"\nDid: {len(panics)} checks in {len(functions)} functions could panic; for {len(unknown)} of these functions, nobody has said yet why no input gets there")


main()
