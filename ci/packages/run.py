#!/usr/bin/env python3
"""Builds the packages of many platforms, several at a time, and checks them. For packages.yml, and for your own computer.

run.py [REGEX]                all platforms whose names match, except for Apple's and Windows, which need other machines
run.py --part 2/4 [REGEX]     a part of them, for one of several machines
run.py --same FOLDER [REGEX]  builds some of them again, and fails if one isn't the same as in the folder, byte for byte
run.py --summary FOLDER       a table of all packages in a folder

It goes on when a platform fails, and tells at the end which ones did and why. It also tries those that targets.py leaves out,
because a new version of Rust can bring them back. The packages go to $OUT (target/packages).
"""
import concurrent.futures, glob, json, os, re, shutil, statistics, subprocess, sys, tarfile, tempfile, time

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
sys.path.insert(0, os.path.join(ROOT, "ci"))
import targets

# For --same: at least one for every way in which package.sh makes a library
SOME = "|".join([
    "x86_64-unknown-linux-gnu", "i686-unknown-linux-musl", "aarch64-linux-android", "arm-unknown-linux-gnueabi",
    "mipsisa32r6el-unknown-linux-gnu", "powerpc64-unknown-linux-gnu", "sparc-unknown-linux-gnu", "x86_64-unknown-openbsd",
    "thumbv6m-none-eabi", "wasm32-unknown-unknown", ".*-uefi",
])


def wanted(pattern):
    """{name: why targets.py leaves it out, or None}"""
    return {
        name: targets.first(targets.CANNOT, name) for name, spec in sorted(targets.specs().items())
        if re.search(pattern, name) and targets.about(name, spec)["format"] not in ("apple", "windows")
    }


def linker_is_here(name):
    """False for the few platforms that need a linker of GNU's, if this computer doesn't have it. Ubuntu for ARM has none of them."""
    linker = targets.about(name, targets.specs()[name])["linker"].split()
    return not linker or linker[0] == "rust-lld" or shutil.which(linker[0])


def remove(archive):
    os.remove(archive)
    os.remove(re.sub(r"\.(tar\.gz|zip)$", ".json", archive))


def build(name, out):
    """(name, seconds, the archive or None, the end of the log)"""
    start, log, archive = time.time(), [], None
    for command in ["ci/package.sh", name, out], ["ci/packages/check.py", None]:
        command = [c or archive for c in command]
        try:
            done = subprocess.run(command, cwd=ROOT, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=900)
            log += done.stdout.splitlines()
            failed = done.returncode != 0
        except subprocess.TimeoutExpired:
            log.append(f"{' '.join(command)} was stopped after 15 minutes")
            failed = True
        if failed:
            if archive:
                remove(archive)  # Nobody should use a package with mistakes.
            return name, time.time() - start, None, "\n".join(log[:10] + ["[...]"] * (len(log) > 30) + log[10:][-20:])
        archive = archive or log[-1]
    return name, time.time() - start, archive, "\n".join(log[-20:])


def build_all(names, out):
    os.makedirs(out, exist_ok=True)
    with concurrent.futures.ThreadPoolExecutor(int(os.environ.get("AT_ONCE", os.cpu_count()))) as pool:
        yield from pool.map(lambda name: build(name, out), names)


def error(title, text):
    """Shows this in the log, and on GitHub also at the top of the run's page"""
    print(f"{title}\n{text}", flush=True)
    if "GITHUB_ACTIONS" in os.environ:
        print("::error title={}::{}".format(title, text.replace("%", "%25").replace("\n", "%0A")), flush=True)


def summary(text):
    print(text)
    if path := os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(path, "a") as f:
            f.write(text + "\n")


def run(pattern, part, parts):
    todo, out = wanted(pattern), os.path.abspath(os.environ.get("OUT", f"{ROOT}/target/packages"))
    failed, works, built = [], [], 0
    for name, seconds, archive, log in build_all(list(todo)[part - 1 :: parts], out):
        print(f"{'ok    ' if archive else 'FAILED'} {name}, {seconds:.0f} s", flush=True)
        if todo[name]:
            if archive:  # Nobody has looked at it yet, so it isn't released.
                works.append(name)
                remove(archive)
            else:  # as expected, but the reason can be a new one
                print("       " + next((line for line in log.splitlines() if re.search("error|panicked", line, re.I)), log[-300:]))
        elif archive:
            built += 1
        else:
            failed.append(name)
            error(f"{name} failed", log)
    if path := os.environ.get("GITHUB_OUTPUT"):
        with open(path, "a") as f:
            f.write(f"packages={built}\n")
    lines = [f"{built} packages built and checked."]
    if works:
        lines.append("Not released, because ci/targets.py has them in the list `CANNOT`, but they can be built. If the reason there "
                     f"isn't true any more, take them out: {', '.join(f'{name} ({todo[name]})' for name in works)}.")
    if failed:
        lines.append(f"**{len(failed)} failed: {', '.join(failed)}.** To repeat it: `ci/packages/run.py '^{failed[0]}$'`")
    summary("\n\n".join(lines))
    return bool(failed)


def same(folder, pattern):
    names, bad = [name for name, why_not in wanted(pattern).items() if not why_not and linker_is_here(name)], []
    if not names:
        return summary("No package was chosen that can be built here, so nothing was compared.")
    there = {name: f"{folder}/{targets.NAME}-{targets.VERSION}-{name}.tar.gz" for name in names}
    there = {name: archive for name, archive in there.items() if os.path.exists(archive)}
    there = {name: archive for name, archive in there.items() if re.fullmatch(SOME, name)} or dict(list(there.items())[:4])
    if not there:
        sys.exit(f"run.py: {folder} has none of the packages, so nothing was compared.")

    def files(archive):
        with tarfile.open(archive) as t:
            return {m.name: (m.mode, m.mtime, m.linkname, m.isfile() and t.extractfile(m).read()) for m in t}

    with tempfile.TemporaryDirectory() as out:
        for name, seconds, archive, log in build_all(there, out):
            if not archive:
                bad.append(name)
                error(f"{name} failed", log)
            elif open(archive, "rb").read() != open(there[name], "rb").read():
                bad.append(name)
                old, new = files(there[name]), files(archive)
                differ = sorted(f for f in old.keys() | new.keys() if old.get(f) != new.get(f))
                error(f"{name} is different when it is built again", "These files are different: " + (" ".join(differ) or "none, only the archive"))
            else:
                print(f"same  {name}, {seconds:.0f} s", flush=True)
    summary(f"{len(there) - len(bad)} of {len(there)} packages were built again and are the same: {', '.join(n for n in there if n not in bad)}." + (
        f"\n\n**{len(bad)} aren't: {', '.join(bad)}.**" if bad else ""))
    return bool(bad)


def table(folder):
    packages = []
    for path in sorted(glob.glob(f"{folder}/*.json")):
        with open(path, encoding="utf-8") as f:
            packages.append(json.load(f))
    if not packages:
        return summary("There are no packages.")
    usual = statistics.median(p["code"] for p in packages)
    lines = [
        f"{len(packages)} packages, {sum(p['shared'] is not None for p in packages)} of them with a shared library. "
        f"Half of the static libraries have less than {usual:,.0f} bytes of code and constants.",
        "", "| Platform | Code | Shared library | About it |", "|---|--:|---|---|",
    ]
    for p in packages:
        size = f"{p['code']:,}" + (f" (**{p['code'] / usual:.1f} times the usual**)" if p["code"] > 1.5 * usual else "")
        lines.append(f"| {p['target']} | {size} | {'yes' if p['shared'] else ''} | {p['about']} |")
    summary("\n".join(lines))


def main():
    args = sys.argv[1:]
    part = parts = 1
    if args[:1] == ["--summary"] and len(args) == 2:
        return table(args[1])
    if args[:1] == ["--same"] and len(args) in (2, 3):
        sys.exit(same(args[1], (args[2:] or [""])[0]))
    if args[:1] == ["--part"] and len(args) >= 2:
        part, parts = map(int, args[1].split("/"))
        args = args[2:]
    if len(args) > 1 or args and args[0].startswith("-"):
        sys.exit(__doc__)
    sys.exit(run((args or [""])[0], part, parts))


if __name__ == "__main__":
    main()
