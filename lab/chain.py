#!/usr/bin/env python3
"""chain.py "VERSIONS" ORDERS SECONDS "LEVELS" - times several versions of the library (folders in lab/) in the same processes, compression.
The first one is what the others are compared with. Each process has another random order of all functions, like ci/performance/compare.py."""
import concurrent.futures, collections, math, os, random, re, statistics, subprocess, sys
ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, f"{ROOT}/ci/performance")
import compare as c

names, orders, seconds, levels = sys.argv[1].split(), int(sys.argv[2]), float(sys.argv[3]), sys.argv[4]
to = f"{ROOT}/target/chain"
os.makedirs(to, exist_ok=True)
print("CPU:", c.cpu()[0], flush=True)
sources = {n: f"{ROOT}/lab/{n}" for n in names}
with concurrent.futures.ThreadPoolExecutor(3) as pool:
    list(pool.map(lambda n: c.build(n, sources[n], to), names))
with concurrent.futures.ThreadPoolExecutor(4) as pool:
    list(pool.map(lambda j: c.link(j[0], j[0], sources[j[0]], to, j[1]), [(n, o) for n in names for o in range(1, orders + 1)]))
c.sh(["cc", "-std=gnu11", "-O2", f"{ROOT}/bench/bench.c", "-o", f"{to}/bench", "-ldl"])
print("built", flush=True)
cases = {"256 KB": f"-m c -s 262144 -B 1048576", "64 KB pieces": "-m cs -k 65536,65536", "16 KB": "-m c -s 16384 -B 262144"}
if len(sys.argv) > 5:
    cases = {k: v for k, v in cases.items() if re.search(sys.argv[5], k)}
files = c.corpus("s1/*")
result = collections.defaultdict(list)  # (case, level, file, name): one value for each process
size = {}
for order in range(1, orders + 1):
    turn = names[:]
    random.Random(order).shuffle(turn)
    for case, options in cases.items():
        few = "1" if "pieces" in case else levels
        libs = ",".join(f"{to}/{n}.{order}.{c.SO}" for n in turn)
        args = [*([] if c.MAC else ["taskset", "-c", "2"]), f"{to}/bench", "-a", "-r", "100", "-T", str(seconds), *options.split()]
        for n in names:
            args += ["-L", f"{n}={few}"]
        out = subprocess.run([*args, "-R", libs, "--", *files], stdout=subprocess.PIPE, text=True)
        if out.returncode:
            sys.exit(f"bench: exit code {out.returncode}")
        times = {}
        for line in out.stdout.splitlines():
            _, _, _, version, level, _, file, _, _, bytes, packed, best, _, _, *rest = line.split("\t")
            if best == "FAILED":
                sys.exit(f"wrong output: {line}")
            times[level, file, version] = [float(t) for t in rest[0].split(",")]
            size[case, level, file, version] = int(packed), int(bytes)
        for (level, file, version), t in times.items():
            first = times[level, file, names[0]]
            result[case, level, file, version].append(statistics.median(math.log(a / b) for a, b in zip(t, first)))
    print(f"process {order} is through", flush=True)

def middle(values):
    values = sorted(values)
    cut = len(values) // 4
    return statistics.mean(values[cut:len(values) - cut])

keys = sorted({(case, level) for case, level, _, _ in result})
print("\nMore time than", names[0], "in percent, mean of all files, +- one standard error, and output size in percent")
for case, level in keys:
    print(f"\n{case}, level {level}")
    of = sorted({f for a, b, f, _ in result if (a, b) == (case, level)})
    last = None
    for n in names:
        each = [statistics.mean(result[case, level, f, n][i] for f in of) for i in range(orders)]
        m, e = middle(each), statistics.stdev(each) / math.sqrt(len(each)) if len(each) > 1 else 0
        grown = sum(size[case, level, f, n][0] for f in of) / sum(size[case, level, f, names[0]][0] for f in of) - 1
        single = " ".join(f"{100 * (math.exp(middle(result[case, level, f, n])) - 1):+5.1f}" for f in of)
        step = "" if last is None else f"{100 * (math.exp(m - last) - 1):+5.1f}"
        print(f"{n:6} {100 * (math.exp(m) - 1):+6.1f} +-{100 * e:.1f}  step {step:>5}  size {100 * grown:+6.2f} | {single}")
        last = m
    print(" " * 45 + "| " + " ".join(f"{os.path.basename(f)[:5]:>5}" for f in of))
