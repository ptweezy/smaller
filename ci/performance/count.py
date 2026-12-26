#!/usr/bin/env python3
"""count.py [-c REGEX] [-o DIR] OLD - counts the instructions that the library executes, beside another version of it (a commit,
or a folder with a checkout), and says in which functions the difference is. Writes count.md in DIR (target/performance).

The numbers are the same every time, so they show changes that are too small to be timed, but they aren't the time: README.md
has examples. This needs valgrind, and the test data and zlib in $BENCH_DATA. Valgrind doesn't know AVX-512, so on x86 it is
the code for AVX2. -c chooses cases by name, as in compare.py.
"""
import argparse, collections, concurrent.futures, os, re, shutil, subprocess, sys

import compare
from compare import ROOT, percent, sh

ENOUGH = 0.002  # Less than this isn't shown.
FUNCTIONS = {"c": ["compress"], "d": ["decompress"], "k": ["crc32", "adler32"]}


def functions(path):
    """{function: how many instructions of its own it has executed} from callgrind's file"""
    names, out, current, inside = {}, collections.Counter(), None, False
    with open(path) as f:
        for line in f:
            if m := re.match(r"(c?fn)=\((\d+)\)(?: (.*))?", line):
                if m[3]:
                    names[m[2]] = m[3]
                if m[1] == "fn":
                    current = names[m[2]]
            elif line.startswith("calls="):
                inside = True  # The next line has what the called function needed. That is counted there.
            elif re.match(r"[\d+*-]", line):
                if not inside:
                    out[current] += int(line.split()[1])
                inside = False
    return out


def count(run, function, version, to):
    """({function: instructions}, bytes) for all files of a run"""
    out = f"{to}/count.{run.name}.{function}.{version}"
    # Every byte is worth as much as the next one here, so a few are enough.
    size = int(re.search(r"-s (\d+)|$", run.options)[1] or 0)
    few = ["-B", str(max(size, min(65536, 32 * size)))] if size else []
    only = ["--collect-atstart=no", f"--toggle-collect=*_{function}"]
    command = [f"{to}/bench", "-r", "1", *run.options.split(), *few, "-R", f"{to}/{version}.0.{compare.SO}", "--", *run.files]
    text = sh(["valgrind", "-q", "--tool=callgrind", *only, f"--callgrind-out-file={out}", *command], stdout=subprocess.PIPE).stdout
    if "FAILED" in text:
        sys.exit(f"{version}: wrong output in {run.name}")
    kind = {"crc32": "0", "adler32": "1"}.get(function)
    lines = [line.split("\t") for line in text.splitlines()]
    counted = functions(out)
    if not counted:
        sys.exit(f"There is no function with a name like *_{function} in {version}.")
    return counted, sum(int(line[9]) for line in lines if kind in (None, line[4]))


def main():
    p = argparse.ArgumentParser(usage=__doc__)
    p.add_argument("old")
    p.add_argument("-c", dest="cases", default="")
    p.add_argument("-o", dest="to", default=f"{ROOT}/target/performance")
    options = p.parse_args()
    if not shutil.which("valgrind"):
        sys.exit("count.py needs valgrind.")
    compare.check_data()
    to = os.path.abspath(options.to)
    os.makedirs(to, exist_ok=True)
    versions = {"new": ROOT, "old": compare.prepare(options.old)}
    compare.build_both(versions, to)
    levels, modes, _ = compare.levels_and_modes(versions, to)
    todo = [run for run in compare.runs(levels, modes) if re.search(options.cases, run.name) and " -n " not in run.options]
    todo = [(run, f) for run in todo for f in FUNCTIONS[run.name[0]]]
    with concurrent.futures.ThreadPoolExecutor(os.cpu_count()) as pool:
        jobs = {(v, i): pool.submit(count, run, function, v, to) for v in versions for i, (run, function) in enumerate(todo)}
        got = {v: [jobs[v, i].result() for i in range(len(todo))] for v in versions}

    crate = re.compile("|".join(rf"\b{compare.name_of(source)}(_rs)?::" for source in versions.values()))
    lines = []
    for (run, function), (new, bytes), (old, _) in zip(todo, got["new"], got["old"]):
        total = sum(old.values())
        change = sum(new.values()) / total - 1
        if abs(change) < ENOUGH:
            continue
        parts = collections.Counter()
        for sign, counted in (1, new), (-1, old):
            for name, n in counted.items():
                parts[crate.sub("", name)] += sign * n / total
        top = [f"`{name}` {percent(part)}" for name, part in sorted(parts.items(), key=lambda x: -abs(x[1]))[:3] if abs(part) >= ENOUGH / 2]
        title = {"crc32": "CRC-32, ", "adler32": "Adler-32, "}.get(function, "") + run.title
        lines.append(f"| {title} | {total / bytes:.4g} | {sum(new.values()) / bytes:.4g} | {percent(change)} | {', '.join(top)} |")
    text = f"### Instructions beside {compare.short(options.old)}\n\n"
    if lines:
        text += "\n".join(["| | old, for a byte | new | | where |", "|---|---:|---:|---:|---|", *lines]) + "\n\n"
    text += f"{len(todo) - len(lines)} of {len(todo)} cases have changed by less than {ENOUGH:.1%}. This isn't the time: ci/performance/README.md says why.\n"
    print(text)
    with open(f"{to}/count.md", "w") as f:
        f.write(text)


if __name__ == "__main__":
    main()
