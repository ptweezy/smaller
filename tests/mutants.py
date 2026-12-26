#!/usr/bin/env python3
"""Tests the tests: puts one small mistake at a time into the library and sees whether a test fails.

mutants.py [--count N] [--seed S] [--jobs J] [--minutes M] [--only REGEX] [--where REGEX] [--skip TEST] [--list] [TREE]

TREE is a checkout of this repository (this one if it isn't given), or the C version with its sources in src/. The
mistakes go into copies of it, never into TREE. The tests are those of this checkout. They load each copy as a shared
library through the C interface, and for mistakes in that, capi.sh runs, too. If they all pass, the library's own unit
tests have a try. Tests that fail without a mistake, with as many of them side by side as later, are left out. --only picks
files, --where picks lines. Mistakes that don't compile, or that give the same machine code, don't count.

EXACT=1 also finds mistakes that only change the size of the output a bit, if UPDATE=1 has been used with this library before.
RUSTFLAGS=-Ctarget-cpu=generic also finds those on a Mac that are in code for ARM CPUs older than any Mac's.
"""
import argparse, hashlib, os, pathlib, queue, random, re, shutil, subprocess, sys, tempfile, threading, time

HERE = pathlib.Path(__file__).resolve().parent.parent
RUST = """
/// For the tests: what the crate has in `internals`
#[unsafe(no_mangle)]
pub extern "C" fn zmash_detect_cpu() -> u32 {
    zmash_rs::internals::cpu_features()
}
#[unsafe(no_mangle)]
pub extern "C" fn zmash_limit_cpu_features(mask: u32) {
    zmash_rs::internals::limit_cpu_features(mask)
}
"""

# Only with spaces around them: `<` without spaces starts a type.
SWAPS = {
    "<": "<=", "<=": "<", ">": ">=", ">=": ">", "==": "!=", "!=": "==", "&&": "||", "||": "&&", "+": "-", "-": "+",
    "<<": ">>", ">>": "<<", "&": "|", "|": "&", "^": "|", "+=": "-=", "-=": "+=", "|=": "&=", "&=": "|=", "*": "+",
    "=": None,
}
NAMES = {
    "BadData": "Truncated", "Truncated": "BadData", "NoSpace": "BadData", "min": "max", "max": "min",
    "wrapping_add": "wrapping_sub", "wrapping_sub": "wrapping_add", "true": "false", "false": "true",
    "saturating_sub": "wrapping_sub", "saturating_add": "wrapping_add",
    "ZMASH_BAD_DATA": "ZMASH_TRUNCATED", "ZMASH_TRUNCATED": "ZMASH_BAD_DATA", "ZMASH_NO_SPACE": "ZMASH_OK",
    "any": "all", "all": "any", "MIN": "MAX", "MAX": "MIN", "break": "continue", "continue": "break",
}
# Parts of the names of SIMD functions, for x86 and for ARM
SIMD = [
    ("_add", "_sub"), ("_min", "_max"), ("_and", "_or"), ("_xor", "_or"), ("_srl", "_sll"), ("_unpacklo", "_unpackhi"),
    ("_cmpeq", "_cmpgt"), ("_shuffle", "_add"), ("vadd", "vsub"), ("vmin", "vmax"), ("vand", "vorr"), ("veor", "vorr"),
    ("vshr", "vshl"), ("vzip1", "vzip2"), ("vceq", "vcgt"), ("vmull_", "vmull_high_"),
]
# Instructions
ASSEMBLY = {
    "add": "sub", "sub": "add", "and": "or", "or": "and", "xor": "or", "shl": "shr", "shr": "shl", "shlx": "shrx",
    "shrx": "shlx", "jb": "jbe", "jbe": "jb", "js": "jns", "jz": "jnz", "jnz": "jz", "movzx": "movsx", "movzbl": "movsbl",
    "bzhi": "shlx", "andn": "and", "cmp": "test", "test": "cmp",
}

# The line of a failure's report that says the most
REASON = (r"^(?!note|thread|\S+ failed, )"
          r"(.*(?:instead of|wrong|signal|disagree|has happened|something was|panicked|dumped).*)$")


def mask(text):
    """Blanks out comments, strings and attributes, so that only code is left at the same positions."""
    pattern = r'//[^\n]*|/\*.*?\*/|"(?:\\.|[^"\\])*"|#!?\[[^\n]*\]|^\s*#(?:include|pragma|error)[^\n]*'
    return re.sub(pattern, lambda m: re.sub(r"[^\n]", " ", m[0]), text, flags=re.S | re.M)


def end_of(code, start, stops=()):
    """Where the expression that starts there ends: at a parenthesis that closes, or at one of `stops`"""
    depth = 0
    for m in re.compile(r"&&|\|\||[][(){};,]").finditer(code, start):
        if depth == 0 and (m[0] in stops or m[0] in ")]}"):
            return m.start()
        depth += (m[0] in "([{") - (m[0] in ")]}")
    return len(code)


def in_assembly(line, start):
    """Mistakes in a line with a string that contains assembly"""
    found = []
    for m in re.finditer(r"(?<![\w.%$])(\$?)(0x[0-9a-f]+|\d+)(?![\w.])", line):
        n = int(m[2], 0)
        found += [(start + m.start(2), start + m.end(2), str(x)) for x in (n + 1, n - 1) if x >= 0]
    m = re.search(r'"(\w+)', line)
    if m[1] in ASSEMBLY:
        found.append((start + m.start(1), start + m.end(1), ASSEMBLY[m[1]]))
    whole = re.search(r'"[^"]*?(\\n)?"(?=,?\s*(//.*|/\*.*)?\\?$)', line)
    if whole and whole.start() == m.start():
        found.append((start + whole.start(), start + whole.end(), '""'))
    return found


def candidates(path):
    """All mistakes that this knows for a file: (start, end, new text)"""
    # Without the tests at the end of a file. "mod tests;" at its start only says where they are.
    text = re.split(r"^#\[cfg\(test\)\]\s*mod \w+ \{", path.read_text(), flags=re.M)[0]
    code = mask(text)
    found = []
    for m in re.finditer(r'^\s*"(?:%s|mov\w*|lea|push|pop|j\w+)\b[^\n]*' % "|".join(ASSEMBLY), text, re.M):
        found += in_assembly(m[0], m.start())
    lines = [(m.start(), m[0]) for m in re.finditer(r"[^\n]+", code)]
    for start, line in lines:
        if re.match(r"\s*(use|mod|pub use|extern|macro_rules|debug_assert|assert|static_assert|_Static_assert|//)\b", line):
            continue
        # Checks, counters and hints for the compiler
        if re.search(r"\b(debug_)?assert(_eq|_ne)?!|\b(prof|count)!|COUNT\(|expect\(|must_use|no_unrolling\(|cold_path\(", line):
            continue
        for m in re.finditer(r"(?<= )([-+*/&|^<>=!]+)(?= )", line):
            if SWAPS.get(m[1]):
                found.append((start + m.start(1), start + m.end(1), SWAPS[m[1]]))
        for m in re.finditer(r"(?<![\w.'])(0x[0-9a-fA-F_]+|\d[\d_]*)(?:u8|u16|u32|u64|usize|i32|i64)?(?![\w.])", line):
            n = int(m[1].replace("_", ""), 0)
            found += [(start + m.start(1), start + m.end(1), str(x)) for x in (n + 1, n - 1) if x >= 0]
        for m in re.finditer(r"\b\w+\b", line):
            if m[0] in NAMES:
                found.append((start + m.start(), start + m.end(), NAMES[m[0]]))
            for pair in SIMD if re.match(r"_mm|v\w+q?_", m[0]) else []:
                a, b = pair if pair[0] in m[0] else pair[::-1]
                if a in m[0]:
                    found.append((start + m.start(), start + m.end(), m[0].replace(a, b, 1)))
        # A limit that is missing, or a part of a condition
        for m in re.finditer(r"\.(?:min|max|clamp)\((?!\))", line):
            found.append((start + m.start(), end_of(code, start + m.end()) + 1, ""))
        for m in re.finditer(r" (?:&&|\|\|) ", line):
            found.append((start + m.start(), end_of(code, start + m.end(), ("&&", "||", "{", ";", ",")), " "))
        for m in re.finditer(r"\b(?:if|while|return) (?!let\b)| = |^\s*(?!let\b|if\b|while\b|return\b|\W)", line):
            first = start + m.end(), end_of(code, start + m.end(), ("&&", "||", "{", ";", ","))
            if code.startswith(("&& ", "|| "), first[1]) and first[1] < start + len(line):
                found.append((first[0], first[1] + 3, ""))
        condition = r"\bif (?!let\b)([^{]*?)(?= \{)" if path.suffix == ".rs" else r"\bif \((.*)\)(?=\s*(?:\{|\w|$))"
        for m in re.finditer(condition, line):
            whole = text[start + m.start(1) : start + m.end(1)]
            for fixed in ("false && ", "true || ") if path.suffix == ".rs" else ("0 && ", "1 || "):
                found.append((start + m.start(1), start + m.end(1), f"{fixed}({whole})"))
        # A statement that is missing, but not a declaration
        if re.fullmatch(r"\s*(?!let\b|return\b|const\b|static\b|break|continue|goto|\w+ \w+)[\w*(].*;\s*", line):
            if line.count("(") == line.count(")") and line.count("{") == line.count("}"):
                found.append((start, start + len(line), ""))
    return found


def describe(name, text, start, end, new):
    """The line with a mistake, before and after"""
    first = text.rfind("\n", 0, start) + 1
    whole = text[first : text.find("\n", start)]
    changed = whole[: start - first] + new + whole[end - first :]
    return f"{name}:{text.count(chr(10), 0, start) + 1}  {whole.strip()}  ->  {changed.strip() or '(nothing)'}"


# As an option, these are added to the settings in .cargo/config.toml. As a variable, they would replace them.
FLAGS = ["--config", f"build.rustflags={[*os.environ.pop('RUSTFLAGS', '').split(), '-Awarnings']}"]


def run(cmd, cwd, env=None, timeout=600):
    try:
        p = subprocess.run(cmd, cwd=cwd, env={**os.environ, **(env or {})}, timeout=timeout, text=True, errors="replace",
                           stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        return p.returncode, p.stdout
    except subprocess.TimeoutExpired as e:
        return 1, f"timeout\n{e.stdout or ''}"


class Copy:
    """A copy of the sources that can be changed and built"""

    def __init__(self, tree, folder):
        self.folder = folder
        shutil.copytree(tree, folder, ignore=shutil.ignore_patterns("target", ".git", "build", "bench", "lab", "fuzz", "docs"))
        self.rust = (folder / "Cargo.toml").exists()
        if self.rust:
            toml = folder / "Cargo.toml"
            toml.write_text(re.sub(r"\n\[\[example\]\]\n(.+\n)+", "\n", toml.read_text()))
            with open(folder / "capi/src/lib.rs", "a") as f:
                f.write(RUST)
            for name in ("capi.c", "portable.c", "capi.sh"):
                shutil.copy(HERE / "tests" / name, folder / "tests")
        self.env = {"CARGO_TARGET_DIR": str(self.folder / "target")}

    def build(self):
        """Returns the library's path, or None if it doesn't compile"""
        if self.rust:
            status, text = run(["cargo", "build", "-q", "--release", "-p", "zmash-capi", *FLAGS], self.folder, self.env)
            name = "libzmash.dylib" if sys.platform == "darwin" else "libzmash.so"
            library = self.folder / "target/release" / name
        else:
            library = self.folder / "libzmash.so"
            sources = [str(p.relative_to(self.folder)) for p in (self.folder / "src").glob("*.c")]
            cc = [os.environ.get("CC", "cc"), "-w", "-std=gnu11", "-O2", "-fPIC", "-shared", "-Iinclude"]
            status, text = run([*cc, *sources, "-o", str(library)], self.folder)
        self.errors = text
        return None if status else library

    def test_from_c(self):
        return run(["bash", "tests/capi.sh"], self.folder, self.env) if self.rust else (0, "")

    def unit_tests(self):
        """Those inside of the library. They can hang."""
        if not self.rust:
            return 0, ""
        status, text = run(["cargo", "test", "-q", "--release", "--lib", *FLAGS], self.folder, self.env, 200)
        return (0, "") if "could not compile" in text else (status, text)


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--count", type=int, default=50)
    p.add_argument("--seed", type=int, default=1)
    p.add_argument("--jobs", type=int, default=max(1, (os.cpu_count() or 1) // 4), help="how many mistakes at a time")
    p.add_argument("--only", default="", help="only files whose path matches this")
    p.add_argument("--where", default="", help="only lines that match this")
    p.add_argument("--missing", action="store_true", help="only what is missing: statements, limits, parts of conditions")
    p.add_argument("--minutes", type=float, default=1e9, help="starts no more tests after this time")
    p.add_argument("--skip", action="append", default=[], help="tests to leave out, such as `big::`, which take long")
    p.add_argument("--list", action="store_true", help="only shows some of the mistakes")
    p.add_argument("tree", nargs="?", type=pathlib.Path, default=HERE)
    a = p.parse_args()

    tree = a.tree.resolve()
    pool = []
    for path in sorted(p for f in ("src", "capi/src") for p in tree.glob(f"{f}/**/*") if p.suffix in (".rs", ".c", ".h")):
        name = str(path.relative_to(tree))
        if path.name in ("prof.rs", "tests.rs", "crc32_table.h"):  # not used, or only numbers
            continue
        text = path.read_text()
        for start, end, new in candidates(path):
            line = text[text.rfind("\n", 0, start) + 1 : text.find("\n", start)]
            if a.missing and new.strip(' "') and not text.startswith("saturating", start):
                continue
            if re.search(a.only, name) and re.search(a.where, line):
                pool.append((name, start, end, new))
    # One mistake in every line comes first, then another one in those that have more.
    r = random.Random(a.seed)
    by_line = {}
    for m in pool:
        text = (tree / m[0]).read_text()
        by_line.setdefault((m[0], text.count("\n", 0, m[1])), []).append(m)
    lines = sorted(by_line)
    r.shuffle(lines)
    todo = queue.Queue()
    for line in lines:
        r.shuffle(by_line[line])
    for turn in range(max(map(len, by_line.values()), default=0)):
        for line in lines:
            if turn < len(by_line[line]):
                todo.put(by_line[line][turn])
    print(f"{len(pool)} possible mistakes in {len(lines)} lines", flush=True)
    if a.list:
        for name, *mistake in [todo.get() for _ in pool][: a.count]:
            print(describe(name, (tree / name).read_text(), *mistake))
        return

    status, text = run(["cargo", "test", "-q", "--release", "--test", "all", "--no-run", "--message-format=json", *FLAGS], HERE)
    tests = re.findall(r'"executable":"([^"]*/all-[^"]+)"', text)
    if status or not tests:
        sys.exit(f"the tests don't compile:\n{text}")

    began, lock, done, missed, useless = time.time(), threading.Lock(), [], [], [0, 0]
    unclear, by_test, broken, left_out = [], {}, [], set()
    ready = threading.Barrier(a.jobs)
    folder = pathlib.Path(tempfile.mkdtemp(prefix="zmash-mutants-"))
    code = lambda library: hashlib.sha256(library.read_bytes()).hexdigest()
    skipped = lambda names: [x for name in names for x in ("--skip", name)]

    def work(k):
        copy = Copy(tree, folder / str(k))
        original = copy.build()
        same = original and code(original)
        env = {"PATIENCE": "10", "JOBS": str(max(1, (os.cpu_count() or 1) // a.jobs)), "RUST_BACKTRACE": "0"}
        # Without this, a test that always fails here would "catch" everything.
        ready.wait()
        t = time.time()
        status, output = 1, f"the library doesn't compile:\n{copy.errors}"
        if original:
            status, output = copy.test_from_c()
        if original and not status:
            status, output = run([tests[0], *skipped(a.skip)], HERE, {**env, "LIBRARY": str(original)}, 900)
        units = not copy.unit_tests()[0]
        with lock:
            if not units:
                print(f"copy {k}: LEFT OUT the unit tests, because they fail without a mistake", flush=True)
            print(f"copy {k} without a mistake: exit code {status} after {time.time() - t:.0f} s", flush=True)
            failed = re.findall(r"^test (\S+) \.\.\. FAILED", output, re.M)
            left_out.update(failed)
            if status and not failed:
                broken.append(output)
        ready.wait()
        if broken:
            return
        command = [tests[0], *skipped(a.skip + sorted(left_out))]
        if k == 0 and left_out:
            print("LEFT OUT, because they fail without a mistake:", *sorted(left_out), flush=True)
        env["FAIL_FAST"] = "1"
        while time.time() - began < a.minutes * 60:
            with lock:
                if len(done) + useless[1] >= a.count or todo.empty():
                    return
                name, start, end, new = todo.get()
                useless[1] += 1  # reserved until it turns out what it is
            path = copy.folder / name
            text = path.read_text()
            path.write_text(text[:start] + new + text[end:])
            library = copy.build()
            result = None
            if library and code(library) != same:
                t = time.time()
                status, output = copy.test_from_c() if name.startswith("capi") else (0, "")
                by = ["capi.sh"]
                if not status:
                    status, output = run(command, HERE, {**env, "LIBRARY": str(library)}, 900)
                    by = re.findall(r"\bin (\w+::\w+), case", output) or re.findall(r"(\w+::\w+) \.\.\. FAILED", output)
                if not status and units:
                    status, output = copy.unit_tests()
                    by = re.findall(r"^---- (\S+) stdout", output, re.M) or ["a unit test"]
                why = re.findall(REASON, output, re.M)
                result = (status, by[0] if by else "", (why or [""])[0][:120], time.time() - t)
            path.write_text(text)
            with lock:
                useless[1] -= 1
                if not result:
                    useless[0] += 1
                    continue
                done.append(result)
                # A failure that no test reports could be the machine's.
                word = "MISSED" if not result[0] else "caught" if result[1] else "UNCLEAR"
                print(word, describe(name, text, start, end, new), flush=True)
                print(f"       {result[3]:.0f} s" + (f", {result[1]}: {result[2]}" if result[0] else ""), flush=True)
                if word == "caught":
                    by_test[result[1]] = by_test.get(result[1], 0) + 1
                elif word == "MISSED":
                    missed.append(name)
                else:
                    unclear.append(name)
                    print(output[-1500:], flush=True)

    def safely(k):
        try:
            work(k)
        except BaseException:
            ready.abort()  # or the others would wait forever
            raise

    try:
        threads = [threading.Thread(target=safely, args=(k,)) for k in range(a.jobs)]
        [t.start() for t in threads]
        [t.join() for t in threads]
    finally:
        shutil.rmtree(folder, ignore_errors=True)
    if broken:
        sys.exit(f"the tests fail without a mistake, so this shows nothing:\n{broken[0][-6000:]}")
    print("caught by:", ", ".join(f"{t} {n}" for t, n in sorted(by_test.items(), key=lambda x: -x[1])))
    print(f"{len(done)} mistakes, {len(missed)} missed, {len(unclear)} unclear, in {time.time() - began:.0f} s; "
          f"{useless[0]} others didn't compile or changed nothing")


main()
