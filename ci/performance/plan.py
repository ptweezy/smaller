#!/usr/bin/env python3
"""plan.py - decides what performance.yml does: which jobs run, and with which version they compare this one.

plan.py         prints lines for $GITHUB_OUTPUT: for each kind of job, a JSON list of its machines
plan.py --old   prints the commit to compare with

The settings are environment variables:
  ONLY    a regular expression that has to match a part of a job's name
  OLD     the version to compare with
  OTHERS  "true" to measure other libraries, too
  EVENT, BEFORE  what has started the workflow, and for a push, where the branch was before
"""
import json, os, re, subprocess, sys

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
sys.path.insert(0, os.path.join(ROOT, "ci"))
from nights import left_out  # noqa: E402

SINCE = "ci/performance/since"

JOBS = {
    # This version beside another one, on each kind of CPU. After a push, only the first and the last one run: see performance.yml.
    # Which CPU an x86 machine has is up to chance, so there are several of them.
    "compare": {
        "compare-x86_64": "ubuntu-24.04",  # also the size of the code on several platforms, memory, time to build, and instructions
        "compare-x86_64-2": "ubuntu-24.04",
        "compare-x86_64-3": "ubuntu-24.04",
        "compare-mac": "macos-15",
        "compare-aarch64": "ubuntu-24.04-arm",
    },
    # this version beside other libraries
    "others": {
        "others-x86_64": "ubuntu-24.04",
        "others-x86_64-new": "ubuntu-26.04",
        "others-aarch64": "ubuntu-24.04-arm",
        "others-mac": "macos-15",
        "others-mac-x86_64": "macos-15-intel",
        "others-windows": "windows-2025",
        "others-sizes-x86_64": "ubuntu-24.04",
        "others-sizes-aarch64": "ubuntu-24.04-arm",
    },
}


def git(*args):
    r = subprocess.run(["git", *args], cwd=ROOT, capture_output=True, text=True)
    return r.stdout.strip() if r.returncode == 0 else ""


def commit(name):
    find = lambda: git("rev-parse", "--verify", "--quiet", f"{name}^{{commit}}")
    # After a forced push, the version before it isn't part of any branch, but it can still be fetched.
    return find() or git("fetch", "-q", "origin", name) or find()


def old_version():
    if old := os.environ.get("OLD"):
        return commit(old) or commit(f"origin/{old}") or sys.exit(f"There is no version {old}.")
    event, before = os.environ.get("EVENT"), os.environ.get("BEFORE")
    if event == "pull_request":
        return commit("HEAD^1")  # GitHub has merged the branch into this one.
    if event == "push" and os.environ.get("GITHUB_REF_TYPE") != "tag":
        return commit(before) or commit("HEAD^") or sys.exit("There is no version before this one.")
    # Every night and before a release, so that many small steps are noticed, too: the last release, or the commit in the
    # file, if that is newer.
    with open(f"{ROOT}/{SINCE}") as f:
        name = next(line.split()[0] for line in f if line.strip() and line[0] != "#")
    since = commit(name) or sys.exit(f"The commit in {SINCE} doesn't exist any more. Write a newer one there.")
    tag = git("describe", "--tags", "--abbrev=0", "--match", "v*", "HEAD^")
    return commit(tag) if tag and git("merge-base", tag, since) == since else since


def main():
    if sys.argv[1:] == ["--old"]:
        return print(old_version())
    if sys.argv[1:]:
        sys.exit(__doc__)
    only = re.compile(os.environ.get("ONLY", ""))
    for kind, jobs in JOBS.items():
        wanted = kind != "others" or os.environ.get("OTHERS") == "true"
        names = [name for name in jobs if wanted and only.search(name) and not left_out(name)]
        print(kind, json.dumps([{"name": name, "machine": jobs[name]} for name in names]), sep="=")


if __name__ == "__main__":
    main()
