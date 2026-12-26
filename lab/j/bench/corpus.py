#!/usr/bin/env python3
"""corpus.py DIR - makes the test data for the benchmark:

DIR/silesia  the Silesia corpus, downloaded and checked
DIR/s1       1 MiB of each of its files, from the middle on
DIR/g1       1 MiB each of other kinds of data. They are generated, some from what Python brings along, so they are the same
             wherever the version of Python is.
"""
import base64, csv, hashlib, io, json, pathlib, pkgutil, pydoc, random, re, sys, sysconfig, unicodedata, urllib.request, zipfile

URLS = ["https://sun.aei.polsl.pl/~sdeor/corpus/silesia.zip", "https://mattmahoney.net/dc/silesia.zip"]
SHA256 = {
    "dickens": "b24c37886142e11d0ee687db6ab06f936207aa7f2ea1fd1d9a36763c7a507e6a",
    "mozilla": "657fc3764b0c75ac9de9623125705831ebbfbe08fed248df73bc2dc66e2a963b",
    "mr": "68637ed52e3e4860174ed2dc0840ac77d5f1a60abbcb13770d5754e3774d53e6",
    "nci": "fc63a31770947b8c2062d3b19ca94c00485a232bb91b502021948fee983e1635",
    "ooffice": "e7ee013880d34dd5208283d0d3d91b07f442e067454276095ded14f322a656eb",
    "osdb": "60f027179302ca3ad87c58ac90b6be72ec23588aaa7a3b7fe8ecc0f11def3fa3",
    "reymont": "0eac0114a3dfe6e2ee1f345a0f79d653cb26c3bc9f0ed79238af4933422b7578",
    "samba": "93ba07bc44d8267789c1d911992f40b089ffa2140b4a160fac11ccae9a40e7b2",
    "sao": "c2d0ea2cc59d4c21b7fe43a71499342a00cbe530a1d5548770e91ecd6214adcc",
    "webster": "6a68f69b26daf09f9dd84f7470368553194a0b294fcfa80f1604efb11143a383",
    "xml": "0e82e54e695c1938e4193448022543845b33020c8be6bf3bf3ead2224903e08c",
    "x-ray": "7de9fce1405dc44ae5e6813ed21cd5751e761bd4265655a005d39b9685d1c9ad",
}
SIZE = 1 << 20


def silesia(folder):
    if all((folder / name).exists() for name in SHA256):
        return
    for url in URLS:
        try:
            data = urllib.request.urlopen(url, timeout=120).read()
            files = zipfile.ZipFile(io.BytesIO(data))
            break
        except (OSError, zipfile.BadZipFile) as e:
            print(f"{url}: {e}", file=sys.stderr)
    else:
        sys.exit("The Silesia corpus can't be downloaded.")
    folder.mkdir(parents=True, exist_ok=True)
    for name, sha in SHA256.items():
        content = files.read(name)
        if hashlib.sha256(content).hexdigest() != sha:
            sys.exit(f"{name} isn't what it should be.")
        (folder / name).write_bytes(content)


def text(lines):
    """Joins as many lines as are needed."""
    out, size = [], 0
    for line in lines:
        out.append(line)
        size += len(line)
        if size >= SIZE:
            break
    return "".join(out).encode()


def characters():
    for c in map(chr, range(0x20, 0x30000)):
        name = unicodedata.name(c, "")
        if name:
            yield {"code": f"{ord(c):04X}", "name": name, "category": unicodedata.category(c), "width": unicodedata.east_asian_width(c), "decomposition": unicodedata.decomposition(c)}


def modules():
    skip = ("test", "idlelib", "antigravity", "this", "turtle", "tkinter", "lib2to3")
    for m in sorted(pkgutil.iter_modules([sysconfig.get_path("stdlib")]), key=lambda m: m.name):
        if not m.name.startswith(skip) and not m.name.startswith("_"):
            yield m.name


def docs(render):
    for name in modules():
        try:
            yield render(pydoc.importlib.import_module(name))
        except Exception:
            pass


def sources():
    root = pathlib.Path(sysconfig.get_path("stdlib"))
    for path in sorted([*root.glob("*.py"), *root.glob("[a-z]*/*.py")]):
        if "test" not in path.parts:
            yield path.read_text(encoding="utf-8", errors="replace")


def table():
    out = io.StringIO()
    w = csv.DictWriter(out, ["code", "name", "category", "width", "decomposition"])
    w.writeheader()
    w.writerows(characters())
    return out.getvalue()


def generated():
    r = random.Random(1)
    colors, sizes, words = ["red", "green", "blue", "black", "white"], ["s", "m", "l", "xl"], ["alpha", "beta", "gamma", "delta", "epsilon"]
    levels, bools = ["DEBUG", "INFO", "INFO", "INFO", "WARN", "ERROR"], ["false", "true"]
    yield "zeros", lambda: bytes(SIZE)
    for n in 7, 256, 1000:
        yield f"period{n}", lambda n=n: r.randbytes(n) * (SIZE // n + 1)
    yield "base64", lambda: base64.encodebytes(r.randbytes(SIZE))
    yield "hex", lambda: text(r.randbytes(32).hex() + "\n" for _ in range(SIZE))
    yield "dna", lambda: text("".join(r.choices("ACGT", k=70)) + "\n" for _ in range(SIZE))
    yield "jsonrec", lambda: text(
        f'{{"id": {i}, "name": "item-{r.randrange(100000)}", "tags": ["{r.choice(colors)}", "{r.choice(sizes)}"], "price": {r.random() * 100:.2f}, '
        f'"stock": {r.randrange(1000)}, "active": {r.choice(bools)}}},\n'
        for i in range(SIZE)
    )
    yield "csv", lambda: text(
        f"{i},{r.choice(words)},{r.random() * 1000:.2f},{r.randrange(100)},2026-{r.randrange(1, 13):02}-{r.randrange(1, 29):02}\n" for i in range(SIZE)
    )

    def log():
        t = 1700000000.0
        for _ in range(SIZE):
            t += r.random() / 5
            what = r.choice(
                [
                    f"GET /api/v1/items/{r.randrange(10**6)}?page={r.randrange(10**6)} 200",
                    f"cache miss for key k{r.getrandbits(32):08x}",
                    f"retry {r.randrange(10**6)} of job {r.randrange(10**6)}",
                    f"connection from 10.{r.randrange(256)}.{r.randrange(256)}.{r.randrange(256)}:{r.randrange(1024, 65536)}",
                ]
            )
            yield f"{t:.3f} [{r.choice(levels)}] worker-{r.randrange(16)}: {what}\n"

    yield "log", lambda: text(log())
    yield "words", lambda: text(w + "\n" for w in sorted(set(re.findall(r"[A-Za-z_]{2,}", "".join(sources())))))
    yield "python", lambda: text(sources())
    yield "html", lambda: text(docs(pydoc.HTMLDoc().docmodule))
    yield "manual", lambda: text(docs(lambda m: pydoc.plain(pydoc.TextDoc().docmodule(m))))
    yield "table.csv", lambda: table().encode()
    yield "table.json", lambda: text(json.dumps(c, indent=1) + ",\n" for c in characters())
    yield "table.xml", lambda: text(
        "  <char>\n" + "".join(f"    <{k}>{v}</{k}>\n" for k, v in c.items()) + "  </char>\n" for c in characters()
    )
    yield "program", lambda: pathlib.Path(sys.executable).resolve().read_bytes()


def middle(data):
    return data[len(data) // 2 :][:SIZE]


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    root = pathlib.Path(sys.argv[1])
    silesia(root / "silesia")
    for folder in "s1", "g1":
        (root / folder).mkdir(parents=True, exist_ok=True)
    for name in SHA256:
        (root / "s1" / name).write_bytes(middle((root / "silesia" / name).read_bytes()))
    for name, make in generated():
        data = make()
        (root / "g1" / name).write_bytes(middle(data) if name == "program" else data[:SIZE])


main()
