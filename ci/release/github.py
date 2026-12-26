"""Asks GitHub, with its tool gh, which all of its machines have. For the other scripts in this folder."""
import json, os, re, subprocess, sys, time

REPOSITORY = os.environ.get("GITHUB_REPOSITORY", "ptweezy/zmash")


def api(path):
    """What GitHub's API says about something in this repository"""
    for pause in 5, 20, 60, None:
        done = subprocess.run(["gh", "api", f"repos/{REPOSITORY}/{path}"], capture_output=True, text=True)
        if done.returncode == 0:
            return json.loads(done.stdout)
        if pause is None or "HTTP 404" in done.stderr:
            sys.exit(f"GitHub doesn't answer: {done.stderr.strip()}")
        time.sleep(pause)


def api_list(path, key):
    """The same for a list that comes in several pages"""
    found, page = [], 0
    while len(found) == 100 * page:
        page += 1
        found += api(f"{path}{'&' if '?' in path else '?'}per_page=100&page={page}")[key]
    return found


def clean(text, most=80):
    """Text that somebody else could have written, without anything that Markdown, HTML or a workflow would treat in a special way"""
    text = re.sub(r"[^A-Za-z0-9 .,:;+()/@_%-]+|://|@(?=\w)", " ", str(text)).replace("::", ":")
    text = " ".join(text.split())
    return text if len(text) <= most else text[: most - 3].rstrip() + "..."


def report(text, **outputs):
    """Prints a text, also for the summary of a job, and sets the job's outputs"""
    print(text)
    for name, content in ("GITHUB_STEP_SUMMARY", text), ("GITHUB_OUTPUT", "\n".join(f"{k}={v}" for k, v in outputs.items())):
        if content and os.environ.get(name):
            with open(os.environ[name], "a", encoding="utf-8") as f:
                print(content, file=f)
