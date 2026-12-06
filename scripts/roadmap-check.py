#!/usr/bin/env python3
"""ROADMAP sync check: fails when ROADMAP.md ticks don't match the GitHub issues.

The same file lives in job-search-tool, spicetify-pantry and
spicetify-gradient-bars. Change all copies together and bump VERSION.

Rules, for every checkbox line ("- [ ]" or "- [x]") that refers to an issue of
this repo, as "(#N)" or "[#N](https://github.com/<owner>/<repo>/issues/N)":
  - ticked: the issue must be closed, unless a commit on this branch that isn't
    on the default branch yet mentions #N (the tick lands before the merge
    closes the issue);
  - unticked: the issue must be open;
  - lines that are struck through (~~), "superseded by" or "moved to" are only
    checked for a valid issue number;
  - #N must be an issue, not a pull request.
Headings, tables, plain bullets and links to other repos are ignored.

Usage:
  scripts/roadmap-check.py              check ROADMAP.md (needs gh, signed in)
  scripts/roadmap-check.py --self-test  offline self-test
Both print JSON and exit 1 on a problem.
"""
import json
import os
import re
import subprocess
import sys

VERSION = "1.0.0"

CHECKBOX = re.compile(r"^\s*[-*+]\s+\[([ xX])\]\s")
EXCUSED = re.compile(r"~~|superseded by|moved to", re.IGNORECASE)


def ref_pattern(repo):
    url = re.escape(f"https://github.com/{repo}/issues/")
    return re.compile(rf"\(#(\d+)\)|\[#(\d+)\]\({url}(\d+)\)", re.IGNORECASE)


def parse(text, repo):
    """Checkbox lines with an issue of this repo: [{line, n, ticked, excused, text}]."""
    refs = ref_pattern(repo)
    items = []
    for no, raw in enumerate(text.splitlines(), 1):
        box = CHECKBOX.match(raw)
        if not box:
            continue
        ref = refs.search(raw)
        if not ref:
            continue
        n = int(ref.group(1) or ref.group(2))
        items.append({
            "line": no,
            "n": n,
            "ticked": box.group(1).lower() == "x",
            "excused": bool(EXCUSED.search(raw)),
            "text": raw.strip(),
        })
    return items


def check(items, issues, branch_refs):
    """issues: {n: {"state": "open"|"closed", "pr": bool}}. Returns (problems, pending)."""
    problems, pending = [], []
    for it in items:
        issue = issues.get(it["n"])
        where = {"line": it["line"], "issue": it["n"], "text": it["text"]}
        if issue is None:
            problems.append({**where, "problem": "no such issue"})
        elif issue["pr"]:
            problems.append({**where, "problem": "is a pull request, not an issue"})
        elif it["excused"]:
            continue
        elif it["ticked"] and issue["state"] == "open":
            if it["n"] in branch_refs:
                pending.append(where)
            else:
                problems.append({**where, "problem": "ticked, but the issue is open"})
        elif not it["ticked"] and issue["state"] == "closed":
            problems.append({**where, "problem": "issue closed, but not ticked or struck through"})
    return problems, pending


def run(*cmd):
    return subprocess.run(cmd, check=True, capture_output=True, text=True, encoding="utf-8").stdout


def repo_name():
    if os.environ.get("GITHUB_REPOSITORY"):
        return os.environ["GITHUB_REPOSITORY"]
    url = run("git", "remote", "get-url", "origin").strip()
    m = re.search(r"github\.com[:/](.+?)(?:\.git)?$", url)
    if not m:
        raise SystemExit(f"origin is not a GitHub remote: {url}")
    return m.group(1)


def fetch_issues(repo):
    out = run("gh", "api", f"repos/{repo}/issues?state=all&per_page=100", "--paginate",
              "--jq", '.[] | {number, state, pr: (.pull_request != null)}')
    issues = {}
    for line in out.splitlines():
        i = json.loads(line)
        issues[i["number"]] = {"state": i["state"], "pr": i["pr"]}
    return issues


def default_branch():
    for ref in ("origin/HEAD", "origin/main"):
        if subprocess.run(["git", "rev-parse", "-q", "--verify", ref],
                          capture_output=True).returncode == 0:
            return ref
    raise SystemExit("no origin/main to compare with (CI: checkout with fetch-depth: 0)")


def branch_refs():
    """Issue numbers mentioned by commits on HEAD that the default branch doesn't have."""
    log = run("git", "log", "--format=%B", f"{default_branch()}..HEAD")
    return {int(n) for n in re.findall(r"#(\d+)", log)}


def main():
    repo = repo_name()
    with open("ROADMAP.md", encoding="utf-8") as f:
        items = parse(f.read(), repo)
    problems, pending = check(items, fetch_issues(repo), branch_refs())
    ok = not problems
    print(json.dumps({"roadmap-check": repo, "version": VERSION, "ok": ok,
                      "items": len(items), "pending_merge": pending,
                      "problems": problems}, indent=1))
    return 0 if ok else 1


SELF_TEST_ROADMAP = """\
# Roadmap
## M1 (#9)
- [x] Done and closed (#1)
- [ ] Open and open (#2)
- [x] Ticked, issue open, this branch closes it (#3)
- [x] Ticked, issue open ([#4](https://github.com/me/repo/issues/4))
- [ ] Closed but not ticked (#5)
- [ ] ~~Dropped (#6)~~ superseded by #2
- [ ] Postponed (#7) ➜ moved to #2
- [x] Points at a pull request (#8)
- [x] No such issue (#99)
- [x] Other repo ([#5](https://github.com/me/other/issues/5)), no ref here
| #5 | table rows are ignored |
- plain bullet (#5)
"""

SELF_TEST_ISSUES = {
    1: {"state": "closed", "pr": False}, 2: {"state": "open", "pr": False},
    3: {"state": "open", "pr": False}, 4: {"state": "open", "pr": False},
    5: {"state": "closed", "pr": False}, 6: {"state": "closed", "pr": False},
    7: {"state": "open", "pr": False}, 8: {"state": "closed", "pr": True},
    9: {"state": "open", "pr": False},
}


def self_test():
    items = parse(SELF_TEST_ROADMAP, "me/repo")
    problems, pending = check(items, SELF_TEST_ISSUES, {3})
    found = {p["issue"]: p["problem"] for p in problems}
    checks = [
        ("finds the 9 checkbox lines with a ref", len(items) == 9),
        ("bracket link to this repo is read", any(i["n"] == 4 for i in items)),
        ("link to another repo is ignored", not any("Other repo" in i["text"] for i in items)),
        ("heading, table and plain bullet ignored", all(CHECKBOX.match(i["text"]) for i in items)),
        ("ticked + closed passes", 1 not in found),
        ("unticked + open passes", 2 not in found),
        ("ticked + open, mentioned on branch: pending", [p["issue"] for p in pending] == [3]),
        ("ticked + open fails", found.get(4) == "ticked, but the issue is open"),
        ("unticked + closed fails", found.get(5, "").startswith("issue closed")),
        ("struck through is excused", 6 not in found),
        ("moved to is excused", 7 not in found),
        ("pull request fails", found.get(8, "").startswith("is a pull request")),
        ("unknown number fails", found.get(99) == "no such issue"),
        ("nothing else fails", sorted(found) == [4, 5, 8, 99]),
    ]
    failed = [name for name, passed in checks if not passed]
    print(json.dumps({"roadmap-check": "self-test", "version": VERSION, "ok": not failed,
                      "passed": len(checks) - len(failed), "total": len(checks),
                      "failed": failed}))
    return 0 if not failed else 1


if __name__ == "__main__":
    sys.exit(self_test() if sys.argv[1:] == ["--self-test"] else main())
