#!/usr/bin/env python3
"""The version of the library: in the manifests, the lock files, the C header and CHANGELOG.md.

version.py                  prints it, if all places agree. With --name, the name of the library instead
version.py --check [TAG]    checks that they do. With a tag such as v1.2.3, also that this is what can be released with it.
version.py --set 1.2.3      writes it everywhere, gives everything in CHANGELOG.md that is new to this version, and lists the
                            lines of other files that have the old one

Pre-releases are called 1.2.3-alpha.1, 1.2.3-beta.1 or 1.2.3-rc.1.
"""
import datetime, os, re, subprocess, sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
LOG = ROOT / "CHANGELOG.md"
NAME = re.search(r'^name = "([a-z]+)"$', (ROOT / "Cargo.toml").read_text("utf-8"), re.M)[1]  # of the library, and what all packages start with
VERSION = r"\d+\.\d+\.\d+(?:-(?:alpha|beta|rc)\.\d+)?"
NEVER = "0.0.0"  # the version of a crate that is only for this repository, such as the fuzzers


def files(name):
    """All files with this name, but none that a build has made"""
    for folder, folders, names in os.walk(ROOT):
        folders[:] = sorted(f for f in folders if f not in ("target", "build", "node_modules") and not f.startswith("."))
        if name in names:
            yield Path(folder, name)


def places():
    """(file, start, end) of every place that has the version"""
    crate = rf'name = "{NAME}[a-z-]*"\n(?:[a-z].*\n)*?version = "([^"\n]*)"'
    patterns = [
        ("Cargo.toml", r"\[package\]\n" + crate),
        ("Cargo.lock", r"\[\[package\]\]\n" + crate),
        ("package.json", rf'"name": "(?:@[a-z]+/)?{NAME}[a-z-]*",(?:\n.*)*?"version": "([^"\n]*)"'),
        (f"{NAME}.h", rf'#define {NAME.upper()}_VERSION "([^"\n]*)"'),
    ]
    for name, pattern in patterns:
        found = [(path, *m.span(1)) for path in files(name) for m in re.finditer(pattern, path.read_text("utf-8"))]
        if not found and name != "package.json":
            sys.exit(f"version.py: no {name} has the version. Has something been renamed?")
        yield from found


def read():
    """The version, if all places agree"""
    versions = {}
    for path, start, end in places():
        version = path.read_text("utf-8")[start:end]
        if version != NEVER:
            versions.setdefault(version, []).append(str(path.relative_to(ROOT)))
    if len(versions) != 1:
        lines = "".join(f"  {v} in {', '.join(names)}\n" for v, names in sorted(versions.items()))
        sys.exit(f"version.py: these places have different versions. Choose one with ci/release/version.py --set VERSION\n{lines}")
    version = next(iter(versions))
    if not re.fullmatch(VERSION, version):
        sys.exit(f"version.py: {version} isn't a version like 1.2.3 or 1.2.3-rc.1")
    return version


def changes(version=None):
    """(date, text) of what CHANGELOG.md says about a version, or about what isn't released yet. None if it says nothing."""
    log = LOG.read_text("utf-8")
    title = r"Unreleased()" if version is None else re.escape(version) + r" \((\d{4}-\d\d-\d\d)\)"
    section = re.search(rf"^## {title}\n(.*?)(?=^## |\Z)", log, re.M | re.S)
    return section and (section[1], section[2].strip())


def before(version):
    """The version that CHANGELOG.md has before this one, or None. Before 1.2.3, there is 1.2.2 and not 1.2.3-rc.1."""
    released = re.findall(rf"^## ({VERSION}) \(", LOG.read_text("utf-8"), re.M)
    older = released[released.index(version) + 1 :] if version in released else []
    return next((v for v in older if "-" in version or "-" not in v), None)


def check(tag):
    version = read()
    if changes() is None:
        sys.exit('version.py: CHANGELOG.md has no section "## Unreleased"')
    if not tag:
        return version
    if tag != f"v{version}":
        sys.exit(f"version.py: the tag is {tag}, but the version is {version}. The tag for it would be v{version}.")
    new = changes(version)
    if not new or not new[1]:
        sys.exit(f"version.py: CHANGELOG.md says nothing about {version}. ci/release/version.py --set {version} makes a section for it.")
    if changes()[1]:
        sys.exit(f'version.py: CHANGELOG.md still has something under "Unreleased". It is part of {version}, too, if this commit gets released.')
    return version


def write(version):
    if not re.fullmatch(VERSION, version):
        sys.exit(f"version.py: {version} isn't a version like 1.2.3 or 1.2.3-rc.1")
    if not (new := changes()):
        sys.exit('version.py: CHANGELOG.md has no section "## Unreleased"')
    if changes(version):
        sys.exit(f"version.py: CHANGELOG.md has a section for {version} already")
    old, changed = read(), set()
    for path, start, end in sorted(places(), reverse=True):  # from the end, so that the other places in a file don't move
        text = path.read_text("utf-8")
        if text[start:end] not in (NEVER, version):
            path.write_text(text[:start] + version + text[end:], "utf-8")
            changed.add(str(path.relative_to(ROOT)))
    today = datetime.datetime.now(datetime.timezone.utc).date()
    LOG.write_text(re.sub(r"^## Unreleased\n", f"## Unreleased\n\n## {version} ({today})\n", LOG.read_text("utf-8"), count=1, flags=re.M), "utf-8")
    print("Changed:", *sorted(changed), LOG.name)
    # The first release can have the version that is there already.
    if version != old and (others := subprocess.run(["git", "grep", "-nwF", old, "--", ":!CHANGELOG.md", ":!docs/releasing.md"], cwd=ROOT, capture_output=True, text=True).stdout):
        print(f"These lines still say {old}. Should they?\n{others}", end="")
    if not new[1]:
        print(f'There was nothing under "Unreleased" in it. Say there what {version} changes for its users.')


def main():
    args = sys.argv[1:]
    if not args:
        print(read())
    elif args == ["--name"]:
        print(NAME)
    elif args[0] == "--check" and len(args) <= 2:
        print(check(args[1] if len(args) == 2 else ""))
    elif args[0] == "--set" and len(args) == 2:
        write(args[1].removeprefix("v"))
    else:
        sys.exit(__doc__)


if __name__ == "__main__":
    main()
