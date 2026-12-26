#!/usr/bin/env python3
"""others.py NAME DIR [TEST...] - times the library beside the best other ones at their newest versions, on this machine

NAME is what the results are called: they go to DIR/NAME, where bench/results.py finds them. This gets the newest version of
every library that bench/setup.sh knows, builds them for this CPU, and runs the tests of bench/run.py, with a third of their
usual time. The file `others` in this folder says which libraries and levels take part, because timing all of them takes
hours. If NAME begins with "sizes", it is about binary sizes instead. BENCH_DATA is the folder for test data, sources and
builds (~/bench-data).

others.py --table DIR TO makes tables of all results in DIR, with a column for each CPU: TO/others.md is short, for the notes
of a release, and TO/others.markdown is the complete page, whose pictures are in TO/docs.

others.py --choose CPU=DIR... writes the file `others`, from the results of bench/run_baseline.sh in DIR, for example
x86_64=results/a x86_64=results/b aarch64=results/c
"""
import collections, glob, os, platform, re, shutil, subprocess, sys, tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
WINDOWS = os.name == "nt"
if WINDOWS:
    import ctypes
    # C:/Users/... instead of ~: what isn't a program of Git's bash doesn't understand its /c/Users/...
    os.environ.setdefault("BENCH_DATA", os.path.expanduser("~/bench-data").replace("\\", "/"))
sys.path.insert(0, f"{ROOT}/bench")
import results, run

OURS = "zmash"  # what the results call this library
CHOICE = f"{ROOT}/ci/performance/others"
# They take the longest and say little that the others don't, or need builds for all CPUs. For "sizes", there is a job of its own.
LEFT_OUT = ["c-full", "c-max-kinds", "sizes", "d-plain", "c-plain", "kplain"]
LEFT_OUT += ["d-made", "d-one-block"] * WINDOWS  # Their streams come from all libraries, and some can't be built there.


def choose(baselines):
    """Writes down who is worth timing in each test: everything that was among the best on one of these machines"""
    libs = collections.defaultdict(lambda: collections.defaultdict(set))
    for word in baselines:
        cpu, folder = word.split("=")
        baseline, machine = os.path.split(folder.rstrip("/"))
        for name, test in run.tests().items():
            if name not in run.UNTIMED:
                for lib, levels in run.libraries(machine, name, test, baseline).items():
                    libs[cpu, name][lib] |= set(levels)
    with open(CHOICE, "w") as f:
        f.write("# Which libraries and levels others.py times in each test, by the kind of CPU. `others.py --choose` writes this.\n")
        for (cpu, name), chosen in libs.items():
            print(cpu, name, *(lib + "=" * bool(levels) + ",".join(map(str, sorted(levels))) for lib, levels in sorted(chosen.items())), file=f)


def chosen(cpu):
    """{test: {library: levels}}"""
    out = {}
    with open(CHOICE) as f:
        for line in f:
            if line.startswith(f"{cpu} "):
                _, name, *libs = line.split()
                out[name] = {lib: [int(n) for n in levels.split(",") if n] for lib, _, levels in (x.partition("=") for x in libs)}
    for name, test in run.tests().items():  # A test that is newer than the file has those of the test that it is like.
        if name not in out and test.like in out:
            out[name] = out[test.like]
    return out


def read(path):
    with open(path) as f:
        return f.read()


def table(folder, to):
    machines = {}  # {what it is: folder}
    for path in sorted(glob.glob(f"{folder}/*/machine.txt"), key=os.path.dirname):
        name, text = os.path.basename(os.path.dirname(path)), read(path)
        if not name.startswith("sizes"):
            cpu = re.sub(" *, .* CPUs, .*", "", results.machine_info(os.path.dirname(path))[0])
            cpu += " with AVX-512" * ("avx512bw" in text) + " (Windows)" * (", AMD64" in text)
            # GitHub hands out CPUs by chance. Numbers of different ones never get mixed, and a second machine of the same kind is left out.
            machines.setdefault(cpu, name)
    if not machines:
        sys.exit(f"No machine has left any results in {folder}.")
    chosen = f"{to}/{os.environ.get('GITHUB_SHA', 'unknown')[:12]}"  # The page says that this is the version.
    shutil.rmtree(chosen, ignore_errors=True)
    results.MACHINES.clear()
    for cpu, name in machines.items():
        shutil.copytree(f"{folder}/{name}", f"{chosen}/{name}")
        results.MACHINES[name] = cpu
    # The sizes are from other jobs. They go to some machine with the same kind of CPU, which is where results.py expects them.
    x86 = lambda path: "x86_64" in read(path)
    for path in sorted(glob.glob(f"{folder}/sizes*/machine.txt")):
        if same := [m for m in machines.values() if x86(f"{folder}/{m}/machine.txt") == x86(path)]:
            shutil.copy(f"{os.path.dirname(path)}/sizes.1.tsv", f"{chosen}/{same[0]}")
    page, pictures = results.document(OURS, chosen, os.path.expanduser(f"{run.DATA}/libraries/src"))
    shutil.rmtree(chosen)
    where = "Timed on GitHub's machines, which are virtual and shared with others, beside the newest version of each library."
    page = page.replace("## Summary\n", f"## Summary\n\n{where}\n", 1)
    short = page[page.index("## Summary") : page.index("## Decompression")]
    short = short.replace("## Summary", "### Beside other libraries").replace("\n## ", "\n#### ")
    for name, content in {"others.markdown": page, "others.md": short, **pictures}.items():
        os.makedirs(os.path.dirname(f"{to}/{name}"), exist_ok=True)
        with open(f"{to}/{name}", "w") as f:
            f.write(content)


def prepare_windows(data):
    """Git's bash and gcc (MinGW) can run the same scripts as Linux, with a few settings. Returns bash."""
    os.makedirs(f"{data}/windows", exist_ok=True)
    subprocess.run(["ar", "rc", f"{data}/windows/libdl.a"], check=True)  # an empty one for -ldl
    os.environ.update(CPATH=f"{ROOT}/ci/performance/windows", LIBRARY_PATH=f"{data}/windows", CMAKE_GENERATOR="Ninja")
    os.environ.update(GIT_CONFIG_COUNT="1", GIT_CONFIG_KEY_0="core.autocrlf", GIT_CONFIG_VALUE_0="false")
    os.environ["MAKEFLAGS"] = "arch=mingw AR=ar"  # for ISA-L
    os.environ["MSYS2_ARG_CONV_EXCL"] = "target/;C:/;D:/"  # Bash would take a.so,C:/b.so for a list of paths and change it.
    bash = shutil.which("bash")  # Windows itself would first find the one of its subsystem for Linux.
    run.SHELL += "G=gccn C=gccn PIN=\n"
    run.run = lambda host, what, script, **_: (subprocess.run([bash, "-c", run.SHELL + script], cwd=ROOT).returncode == 0, ROOT)
    return bash


def run_py(*arguments):
    """Runs bench/run.py, and returns whether every part of the tests has worked."""
    sys.argv = ["run.py", "-q", *arguments]
    try:
        run.main()
    except SystemExit as e:
        if isinstance(e.code, str):  # It couldn't even begin.
            raise
        return not e.code
    return True


def measure(name, to, tests):
    """Runs the tests, and returns what is wrong with zmash, or nothing."""
    folder = f"{to}/{name}"
    with tempfile.TemporaryDirectory() as other:
        if not run_py("-o", to, "-b", to, name, *tests):
            # All libraries of a test are in one process. If one crashes, that part has no results, and nobody knows who it was.
            # So these parts run again without the other libraries, and in another folder: they don't belong in a table.
            print("Once more, without the other libraries:", flush=True)
            run.libraries = lambda *_: {}
            again = shutil.copytree(folder, f"{other}/{name}")
            if not run_py("-k", "-o", other, "-b", other, name, *tests):
                return "Something fails without the other libraries, too. The lines with 'has failed' above say what."
            missing = sorted(set(os.listdir(again)) - set(os.listdir(folder)))
            print("::warning::Another library has crashed, so this is missing in the tables:", *(f.removesuffix(".tsv") for f in missing))
            folder = again
        wrong = []
        for path in glob.glob(f"{folder}/[cdk]*.tsv"):
            with open(path) as f:
                wrong += [line for line in f if f"\t{OURS}\t" in line and "\tFAILED\t" in line]
    return wrong and f"{OURS} was wrong {len(wrong)} times:\n{''.join(wrong)}"


def not_built(data, tags):
    """The libraries without which the table would say nothing. Any of the others may be missing."""
    return [lib for lib in run.MAIN for tag in tags if not glob.glob(f"{data}/libraries/out/{tag}/{run.FILES.get(lib, lib)}.*")]


def main():
    if sys.argv[1:2] == ["--choose"]:
        return choose(sys.argv[2:])
    if sys.argv[1:2] == ["--table"] and len(sys.argv) == 4:
        return table(*sys.argv[2:])
    if len(sys.argv) < 3:
        sys.exit(__doc__)
    name, to = sys.argv[1], os.path.abspath(sys.argv[2])
    tests = sys.argv[3:] or (["sizes"] if name.startswith("sizes") else [t for t in run.tests() if t not in LEFT_OUT])
    os.makedirs(f"{to}/{name}", exist_ok=True)

    data = os.path.expanduser(run.DATA)
    bash = prepare_windows(data) if WINDOWS else "bash"
    tags = "" if tests == ["sizes"] else "clangn" if sys.platform == "darwin" else "gccn" if WINDOWS else "gccn clangn"
    subprocess.run([bash, "bench/setup.sh", data, "all"], cwd=ROOT, env={**os.environ, "NEWEST": "1", "TAGS": tags}, check=True)
    if missing := not_built(data, tags.split()):
        sys.exit(f"The table would say nothing without {' and '.join(missing)}. The lines with FAIL above say why it isn't there.")

    # run.py would choose who takes part from what this machine has done before.
    choice, usual = chosen({"arm64": "aarch64", "AMD64": "x86_64"}.get(platform.machine(), platform.machine())), run.libraries
    run.libraries = lambda machine, test, *more: choice.get(test) or usual(machine, test, *more)
    problem = measure(name, to, tests)
    if WINDOWS and ctypes.windll.kernel32.IsProcessorFeaturePresent(41):  # PF_AVX512F_INSTRUCTIONS_AVAILABLE
        with open(f"{to}/{name}/machine.txt", "a") as f:
            f.write("Features: avx512bw\n")
    sys.exit(problem or 0)


if __name__ == "__main__":
    main()
