#!/usr/bin/env python3
"""unsafe.py [-m] [-j] [NAME=]CRATE_FOLDER... - counts the unsafe code in Rust crates.

It reads all modules that belong to the library, starting from src/lib.rs, without tests. Comments and strings don't
count, and a macro counts once, however often it is used.

  blocks     unsafe { ... }
  functions  unsafe fn, with a body
  traits     unsafe trait, unsafe impl
  lines      lines of code in unsafe blocks and unsafe functions
  code       lines of code altogether

-m shows every module, -j prints JSON.
"""
import json, os, re, sys

TOKEN = re.compile(
    r"""(?P<skip>\s+|//[^\n]*)
      | (?P<comment>/\*)
      | (?P<string>(?:[bc]?r(?P<hashes>\#*)".*?"(?P=hashes)) | [bc]?"(?:[^"\\]|\\.)*" | b?'(?:[^'\\\n]|\\(?:x..|u\{[^}]*\}|.))')
      | (?P<word>(?:r\#)?[^\W\d]\w* | '\w+ | \d\w*)
      | (?P<sign>.)""",
    re.X | re.S,
)
OPEN, CLOSE = "([{", ")]}"
KEYS = ["blocks", "functions", "traits", "lines", "code"]


def tokens(text):
    """The code as (text, first line, last line), without comments. A string or character is one of these, with its quotes."""
    at, line, out = 0, 1, []
    while at < len(text):
        m = TOKEN.match(text, at)
        end = m.end()
        if m["comment"]:  # they can be nested
            depth = 1
            while depth:
                m2 = re.compile(r"/\*|\*/").search(text, end)
                if not m2:
                    raise ValueError(f"line {line}: a comment without an end")
                depth += 1 if m2[0] == "/*" else -1
                end = m2.end()
        last = line + text.count("\n", at, end)
        if not m["skip"] and not m["comment"]:
            out.append((m[0], line, last))
        at, line = end, last
    return out


def closing(t, i):
    """The index of the bracket that closes the one at i"""
    depth = 0
    while True:
        if t[i][0] in OPEN:
            depth += 1
        elif t[i][0] in CLOSE:
            depth -= 1
            if not depth:
                return i
        i += 1


def body(t, i):
    """The index of the first { or ; at or after i that isn't inside of other brackets"""
    while t[i][0] not in "{;":
        i = closing(t, i) + 1 if t[i][0] in OPEN else i + 1
    return i


def without_tests(t):
    """Takes out every item that is only compiled for tests."""
    out, i = [], 0
    while i < len(t):
        if t[i][0] == "#" and i + 1 < len(t) and t[i + 1][0] == "[":
            end = closing(t, i + 1)
            words = [w for w, _, _ in t[i + 2 : end]]
            if words == ["test"] or (words[:1] == ["cfg"] and "test" in words and "not" not in words and "any" not in words):
                i = end + 1
                while t[i][0] == "#":  # its other attributes
                    i = closing(t, i + 1) + 1
                i = body(t, i)
                i = (closing(t, i) if t[i][0] == "{" else i) + 1
                continue
        out.append(t[i])
        i += 1
    return out


def count(t):
    n = dict.fromkeys(KEYS, 0)
    inside = set()

    def add(first, last):
        for w, a, b in t[first : last + 1]:
            inside.update(range(a, b + 1))

    for i, (word, _, _) in enumerate(t):
        if word != "unsafe" or i + 1 == len(t):
            continue
        k = i + 1
        if t[k][0] == "{":
            n["blocks"] += 1
            add(i, closing(t, k))
            continue
        if t[k][0] == "extern":
            k += 1 + (t[k + 1][0][0] == '"')
        if t[k][0] in ("impl", "trait"):
            n["traits"] += 1
        elif t[k][0] == "fn" and t[k + 1][0] != "(":  # fn( is only a type
            k = body(t, k)
            if t[k][0] == "{":
                n["functions"] += 1
                add(k, closing(t, k))
    n["lines"] = len(inside)
    n["code"] = len({line for _, a, b in t for line in range(a, b + 1)})
    return n


def modules(path, name="", folder=None):
    """Yields (module, its tokens) for a file and all modules below it. `folder` is where those are."""
    with open(path, encoding="utf-8") as f:
        t = without_tests(tokens(f.read()))
    yield name or "lib.rs", t
    folder = folder or os.path.dirname(path)
    places = {}  # inline modules that the current position is in, and where each ends
    named = None  # the file from the attribute #[path = "..."] of the next item
    for i, (word, _, _) in enumerate(t):
        places = {end: m for end, m in places.items() if end > i}
        if [w for w, _, _ in t[i : i + 3]] == ["[", "path", "="]:
            named = t[i + 3][0].strip('"')
        elif word in "{};":
            named = None
        if word != "mod" or i + 2 >= len(t):
            continue
        sub = t[i + 1][0]
        if t[i + 2][0] == "{":
            places[closing(t, i + 2)] = sub
        elif t[i + 2][0] == ";":
            base = os.path.join(os.path.dirname(path) if named and not places else folder, *places.values())
            files = [(named, os.path.dirname(named))] if named else [(sub + ".rs", sub), (os.path.join(sub, "mod.rs"), sub)]
            for file, below in files:
                if os.path.exists(os.path.join(base, file)):
                    full = "/".join(filter(None, [name, *places.values(), sub]))
                    yield from modules(os.path.join(base, file), full, os.path.join(base, below))
                    break
            else:
                print(f"unsafe.py: {path}: can't find module {sub}", file=sys.stderr)


def crate(folder):
    return {name: count(t) for name, t in modules(os.path.join(folder, "src/lib.rs"))}


def total(mods):
    return {k: sum(m[k] for m in mods.values()) for k in KEYS}


def main():
    args = sys.argv[1:]
    options = {a for a in args if a in ("-m", "-j")}
    args = [a for a in args if a not in options]
    if not args or args[0].startswith("-"):
        sys.exit(__doc__)
    crates = {}
    for a in args:
        name, _, folder = a.rpartition("=")
        crates[name or os.path.basename(os.path.abspath(folder))] = crate(folder)
    if "-j" in options:
        print(json.dumps(crates, indent=1))
        return
    print(f"{'':32}" + "".join(f"{k:>11}" for k in KEYS) + f"{'share':>9}")
    for name, mods in crates.items():
        rows = [(name, total(mods))]
        if "-m" in options:
            rows += [(f"  {m}", n) for m, n in mods.items()]
        for label, n in rows:
            print(f"{label:32}" + "".join(f"{n[k]:11}" for k in KEYS) + f"{100 * n['lines'] / max(n['code'], 1):8.1f}%")


if __name__ == "__main__":
    main()
