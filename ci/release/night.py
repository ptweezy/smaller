#!/usr/bin/env python3
"""Decides whether nightly.yml has something to do, and with which random numbers.

Everything runs if the main branch has changed since the last night that passed. Once a week it runs in any case, because
there are new random numbers each time, and GitHub's machines change, too.

After a night that failed, the next one takes the same random numbers, as long as there is no new commit. So what was only a
problem with a machine goes away by itself, but a mistake in the library stays visible until somebody has done something.
"""
import datetime, hashlib, os, re, sys

from github import api, report

WEEKLY = 6  # Sunday


def seed(run_number):
    """The same number for the same run, and far away from those of the runs before and after"""
    return int(hashlib.sha256(b"%d" % run_number).hexdigest()[:8], 16)


def decide(runs, commit, number, today):
    """(whether to run, seed, why). `runs` are the nights before, the newest first."""
    runs = [r for r in runs if r["status"] == "completed" and r["run_number"] < number]
    failed = []  # nights that have failed with this commit since the last one that passed
    for r in runs:
        if r["conclusion"] == "success" or r["head_sha"] != commit:
            break
        failed.append(r)
    if failed:
        nights = ", ".join(f"[{r['created_at'][:10]}]({r['html_url']})" for r in failed)
        return True, seed(failed[-1]["run_number"]), f"This commit has failed before ({nights}). Everything runs again with the same random numbers."
    if runs and runs[0]["head_sha"] == commit:
        last = f"[the last night]({runs[0]['html_url']}), which passed"
        if today.weekday() != WEEKLY:
            return False, 0, f"Nothing has changed since {last}. So there is nothing to do until the next commit, or Sunday."
        return True, seed(number), f"Nothing has changed since {last}. But it is Sunday, so everything runs with new random numbers."
    return True, seed(number), "There is something new, so everything runs."


def main():
    if os.environ.get("GITHUB_EVENT_NAME") != "schedule":
        run, start, why = True, os.environ.get("SEED") or seed(int(os.environ.get("GITHUB_RUN_NUMBER", "1"))), "Started by hand."
        if not re.fullmatch("[0-9]{1,18}", str(start)):
            sys.exit("night.py: a seed is a number")
    else:
        runs = api("actions/workflows/nightly.yml/runs?event=schedule&per_page=50")["workflow_runs"]
        today = datetime.datetime.now(datetime.timezone.utc).date()
        run, start, why = decide(runs, os.environ["GITHUB_SHA"], int(os.environ["GITHUB_RUN_NUMBER"]), today)
    report(why + (f" SEED={start}" if run else ""), run=str(run).lower(), seed=start)


if __name__ == "__main__":
    main()
