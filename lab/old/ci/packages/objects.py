#!/usr/bin/env python3
"""objects.py ARCHIVE FOLDER - takes what the library needs out of the static library that Cargo has made

Cargo's archive has our library in one object, and beside it all functions of the compiler: divisions for small CPUs, memcpy() and
hundreds more. Every library made with Rust brings the same ones. If two of them get into one program, the linker finds names
twice. So this makes
  - NAME.o, our library. It takes memcpy(), memmove(), memset() and memcmp() from the program's C library.
  - internal.o, with those functions of the compiler that our library needs, and nothing else. It isn't there if the CPU can do
    everything itself, and sometimes there are several (internal1.o and so on). All names in them begin with NAME_internal_, so
    that nothing but our own names can be seen from outside.
"""
import functools, os, re, shutil, subprocess, sys

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
from targets import NAME

# ARM's compilers have their own names for two of these, and LLVM has another one for a memcmp() that only looks for equality.
C_LIBRARY = {name: name for name in ("memcpy", "memmove", "memset", "memcmp")} | {"bcmp": "memcmp"}
C_LIBRARY |= {f"__aeabi_{name}{aligned}": name for name in ("memcpy", "memmove") for aligned in ("", "4", "8")}


def run(*args):
    return subprocess.run(args, check=True, stdout=subprocess.PIPE, text=True).stdout


@functools.cache
def sections(file):
    """{section: (the names in it, the names that it refers to)} of an object file. Sections with the same name count as one."""
    found, names, refers = {}, set(), set()
    for line in run("llvm-readobj", "--sections", "--section-symbols", "--section-relocations", file).splitlines():
        if m := re.match(r"    Name: (\S+)", line):
            section = re.sub(r"^\.rela?\.", ".", m[1])  # .rela.text says what .text refers to.
            names, refers = found.setdefault(section, ({section}, set()))
        elif m := re.match(r"        Name: (\S+)", line):
            names.add(m[1])
            if weak := re.match(r"\.weak\.(.+?)\.default(\.|$)", m[1]):  # how COFF files say where a weak function is
                names.add(weak[1])
        elif m := re.match(r"      0x\w+ \S+ (\S+)", line):
            refers.add(m[1])
    return found


def needed(names, where):
    """{file: its sections that have these names, and those that they refer to}. where: {name: the file that it can be seen from}"""
    keep, todo = {}, [(where[name], name) for name in names]
    while todo:
        file, name = todo.pop()
        section = next((s for s, (names, _) in sections(file).items() if name in names), None)
        if section and section not in keep.setdefault(file, set()):
            keep[file].add(section)
            todo += [(file, name) for name in sections(file)[section][1]]
        elif not section and where.get(name, file) != file:
            todo.append((where[name], name))
    return keep


def main():
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    archive, folder = map(os.path.abspath, sys.argv[1:])
    os.makedirs(folder)
    os.chdir(folder)
    run("llvm-ar", "x", archive)
    files = sorted(os.listdir())
    names = [re.match(r"(.*?): (\S+) (\S)", line).groups() for line in run("llvm-nm", "-A", "-g", "-P", *files).splitlines()]
    has = {(file, name) for file, name, kind in names if kind not in "Uvw"}
    # 32-bit COFF files have an underscore in front of every name.
    ours, _ = next((file, name[: -len(f"{NAME}_crc32")]) for file, name in has if name in (f"{NAME}_crc32", f"_{NAME}_crc32"))
    where = {name: file for file, name in has if file != ours}
    needs = {name for file, name, kind in names if file == ours and kind in "Uvw"}

    c_library = {name: _ + C_LIBRARY[name.removeprefix(_)] for name in needs if name.removeprefix(_) in C_LIBRARY}
    keep = needed([name for name in needs if name in where and name not in c_library], where)
    internal = {name: f"{_}{NAME}_internal_{name}" for name, file in where.items() if file in keep}

    def rename(names):
        return [f"--redefine-sym={old}={new}" for old, new in sorted(names.items()) if old != new]

    with open(ours, "rb") as f:
        magic = f.read(4)
    if magic == b"\0asm":  # llvm-objcopy can't change names in WebAssembly files. If LLVM knows that there is a bcmp(), it can stay.
        c_library = {}
    if magic[:2] == b"\x01\xf7" and not keep:  # llvm-objcopy can't change files for AIX. But this one is fine as it is.
        shutil.copyfile(ours, f"{NAME}.o")
    else:
        # In .drectve, COFF files have options for the linker with the old names, such as /INCLUDE:_fltused. Nothing needs them.
        run("llvm-objcopy", "--strip-debug", "--remove-section=.drectve",
            *rename({name: new for name, new in internal.items() if name in needs} | c_library), ours, f"{NAME}.o")
    for i, file in enumerate(sorted(keep)):
        # Everything else in there goes away, except for what describes the file, such as .ARM.attributes. Some CPUs have sections
        # with the addresses that all functions together need: .got2, .toc, .opd and .literal. (.pdr is a table of all functions,
        # for debuggers on MIPS.)
        drop = {s for s in sections(file) if re.match(r"\.(text|s?rodata|s?data|s?bss|rdata|eh_frame|ARM\.ex|got2|toc|opd|literal|llvm|pdr|drectve)", s)} - keep[file]
        # The names that only those parts needed have to go, too. In COFF files, the usual option would also strip the names of weak
        # functions.
        refers = set().union(*(sections(file)[s][1] for s in keep[file]))
        unneeded = {name for f, name, kind in names if f == file and kind == "U"} - refers
        strip = ["--strip-unneeded"] if magic == b"\x7fELF" else ["--strip-debug", *(f"--strip-symbol={internal.get(name, name)}" for name in sorted(unneeded))]
        run("llvm-objcopy", *strip, *(f"--remove-section={s}" for s in sorted(drop)), *rename(internal), file, f"internal{i or ''}.o")
    for file in files:
        os.remove(file)


if __name__ == "__main__":
    main()
