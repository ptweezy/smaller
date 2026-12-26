#!/usr/bin/env python3
"""promises.py [CHECK...] - looks whether what the documentation says is true. Without an argument, it does all checks:

documentation   cargo doc has nothing to complain about, and the examples in the README and in the documentation of the crate run
c               examples in C in the README, in docs/ and in the comments of zmash.h compile, and those with a main() run
links           links from one file to another in all Markdown files lead somewhere
functions       the header for C, the shared library and the static one have the same functions
unsafe          only the modules that src/lib.rs names have unsafe code
"""
import json, os, pathlib, re, subprocess, sys

ROOT = pathlib.Path(__file__).resolve().parents[2]
CHECKS = {}
problems = []


def check(f):
    CHECKS[f.__name__.strip("_")] = f


def run(*command, env=None, text=None):
    """(whether it worked, what it has printed)"""
    p = subprocess.run([str(c) for c in command], cwd=ROOT, env={**os.environ, **(env or {})}, input=text, text=True,
                       stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    return p.returncode == 0, p.stdout


def output(*command):
    p = subprocess.run([str(c) for c in command], cwd=ROOT, text=True, stdout=subprocess.PIPE)
    if p.returncode:
        sys.exit(f"{' '.join(map(str, command))} failed.")
    return p.stdout


def markdown():
    return [ROOT / f for f in output("git", "ls-files", "*.md").splitlines()]


@check
def documentation():
    for private in ([], ["--document-private-items"]):
        fine, text = run("cargo", "doc", "--no-deps", *private, env={"RUSTDOCFLAGS": "-D warnings"})
        if not fine:
            problems.append(f"cargo doc {' '.join(private)}\n{text}")
    fine, text = run("cargo", "test", "--doc")
    count = sum(int(n) for n in re.findall(r"^test result: ok. (\d+) passed", text, re.M))
    if not fine or not count:
        problems.append(f"The examples in Rust don't work:\n{text}")
    return f"{count} examples in Rust"


@check
def c():
    output("cargo", "build", "-q", "--release", "-p", "zmash-capi")
    count, folder, header = 0, ROOT / "target/promises", ROOT / "capi/include/zmash.h"
    folder.mkdir(parents=True, exist_ok=True)
    examples = [(path, code) for path in markdown() for code in re.findall(r"^```c\n(.*?)^```", path.read_text(), re.M | re.S)]
    # In the header, they are the lines of comments that begin with a tab. They use the arguments of the functions around them.
    examples += [(header, re.sub(r"^ \*", "", code, flags=re.M)) for code in re.findall(r"(?:^ \*\t.*\n)+", header.read_text(), re.M)]
    for path, code in examples:
        count += 1
        source, program = folder / f"{count}.c", folder / str(count)
        whole = re.search(r"\bmain\s*\(", code)
        if path == header:
            arguments = "zmash_stream_compressor *c, zmash_stream_decompressor *d, const void *in, size_t in_size, zmash_flush flush, FILE *file"
            code = f"static void example({arguments})\n{{\n\tzmash_status status;\n\tconst void *out;\n\tsize_t out_size;\n{code}\t(void)status;\n}}\n"
            code += f"void call({arguments});\nvoid call({arguments}) {{ example(c, d, in, in_size, flush, file); }}\n"
            source.write_text(f'#include "zmash.h"\n#include <stdio.h>\n{code}')
        else:
            source.write_text(code if whole else f'#include "zmash.h"\n#include <stdlib.h>\nvoid example(void);\nvoid example(void)\n{{\n{code}}}\n')
        link = ["target/release/libzmash.a", "-o", program] if whole else ["-c", "-o", program]
        fine, text = run(os.environ.get("CC", "cc"), "-std=c99", "-Wall", "-Werror", "-Icapi/include", source, *link)
        if fine and whole:
            fine, text = run(program)
            text += "It doesn't return 0."
        if not fine:
            problems.append(f"{path.relative_to(ROOT)}: this example doesn't work:\n{code}\n{text}")
    if not count:
        problems.append("There are no examples in C.")
    return f"{count} examples in C"


@check
def links():
    count = 0
    for path in markdown():
        text = re.sub(r"^```.*?^```", "", path.read_text(), flags=re.M | re.S)
        titles = {re.sub(r"[^\w\- ]", "", t.lower()).strip().replace(" ", "-") for t in re.findall(r"^#+ (.*)$", text, re.M)}
        for target in re.findall(r"\]\(([^)\s]+)\)", text):
            if re.match(r"[a-z]+:", target):
                continue  # on the Internet
            count += 1
            file, _, title = target.partition("#")
            if file and not (path.parent / file).exists() or not file and title not in titles:
                problems.append(f"{path.relative_to(ROOT)}: {target} doesn't exist")
    return f"{count} links between files"


@check
def functions():
    output("cargo", "build", "-q", "--release", "-p", "zmash-capi")
    header = re.sub(r"/\*.*?\*/", "", (ROOT / "capi/include/zmash.h").read_text(), flags=re.S)
    declared = {name for name in re.findall(r"ZMASH_API\s[^;]*?(\w+)\(", header) if name.startswith("zmash_")}
    symbols = lambda *options: {line.split()[-1] for line in output("nm", *options).splitlines() if re.search(r" [TtDB] \w+$", line)}
    shared = symbols("-D", "--defined-only", "target/release/libzmash.so")
    static = {s for s in symbols("-g", "--defined-only", "target/release/libzmash.a") if s.startswith("zmash_")}
    if not declared or shared != declared or static != declared:
        problems.append(f"These functions aren't in the header, in libzmash.so and in libzmash.a: {sorted((declared | shared | static) - (declared & shared & static))}")
    return f"{len(declared)} functions"


@check
def unsafe_():
    code = (ROOT / "src/lib.rs").read_text()
    # The modules that have an attribute, and those that the text about unsafe code mentions
    allowed = set(re.findall(r"#\[allow\(unsafe_code\)\][^\n]*\n(?:#\[[^\n]*\n)*(?:pub(?:\(crate\))? )?mod (\w+);", code))
    text = re.search(r"^//! # Unsafe code\n((?://!.*\n)+)", code, re.M)
    allowed |= {name.replace("::", "/") for name in re.findall(r"`([\w:]+)`", text[1] if text else "")}
    (modules,) = json.loads(output(sys.executable, "bench/unsafe.py", "-j", ".")).values()
    has = {name for name, n in modules.items() if n["blocks"] + n["functions"] + n["traits"]}
    if not has or not has <= allowed:
        problems.append(f"src/lib.rs only says that there is unsafe code in {', '.join(sorted(allowed))}. It should name all modules "
                        f"that have some: {', '.join(sorted(has))}")
    return f"unsafe code only in {', '.join(sorted(has))}"


def main():
    chosen = sys.argv[1:] or list(CHECKS)
    if set(chosen) - set(CHECKS):
        sys.exit(__doc__)
    did = [CHECKS[name]() for name in chosen]
    print("Did:", ", ".join(did))
    if problems:
        sys.exit("\n\n".join(problems))


if __name__ == "__main__":
    main()
