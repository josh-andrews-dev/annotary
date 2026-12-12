"""Creates and checks the repo's Actions policy that lets `pull_request_target` workflows run.

Since 2026-12-02 GitHub blocks `pull_request_target` in public repos unless an Actions policy
allows it: without one, `private-check-fork` ends in `startup_failure` with no jobs, never reports,
and the ruleset that requires it blocks every merge. `check` exits 0 when an active policy allows
the event for every workflow here that uses it, 1 when not, 2 when it cannot run. `apply` creates
the policy, or widens this script's own policy to the missing workflows. Needs a `gh` login with
admin rights on the repo.
"""
import fnmatch
import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
EVENT = "pull_request_target"
POLICY_NAME = "Allow pull_request_target for base-branch checks"
# The event as a trigger: bare or quoted, as a string, list item or mapping key.
TRIGGER = re.compile(r"""(^|[\s\[,{])["']?%s["']?(?=\s*[:\],}]|\s*$)""" % EVENT)
ON_KEY = re.compile(r"""^["']?(on|true)["']?\s*:(.*)$""")
# GitHub reads an empty include list, or ~ALL, as every workflow.
ALL = "~ALL"


class CannotRun(Exception):
    pass


def triggers(text):
    """The lines of a workflow's top-level `on:` value, comments removed. YAML 1.1 reads a bare
    `on` key as true, so a parser may name it either way."""
    lines, inside = [], False
    for line in text.splitlines():
        line = line.split("#", 1)[0].rstrip()
        if not line:
            continue
        top = not line[0].isspace()
        match = ON_KEY.match(line) if top else None
        if match:
            inside = True
            lines.append(match.group(2))
        elif top:
            inside = False
        elif inside:
            lines.append(line)
    return lines


def workflows(root=ROOT):
    """Workflow paths whose triggers name the event."""
    found = []
    folder = root / ".github" / "workflows"
    for path in sorted(folder.glob("*.y*ml")) if folder.is_dir() else []:
        if any(TRIGGER.search(line) for line in triggers(path.read_text(encoding="utf-8"))):
            found.append(path.relative_to(root).as_posix())
    return found


def gh(*args, payload=None):
    command = ["gh", "api", *args]
    if payload is not None:
        command += ["--input", "-"]
    try:
        result = subprocess.run(command, capture_output=True, text=True,
                                input=None if payload is None else json.dumps(payload))
    except OSError:
        raise CannotRun("gh is not installed")
    if result.returncode != 0:
        raise CannotRun("gh api %s failed: %s" % (" ".join(args), (result.stderr or result.stdout).strip()))
    return json.loads(result.stdout) if result.stdout.strip() else None


def repo_slug():
    remote = subprocess.run(["git", "remote", "get-url", "origin"], cwd=ROOT, capture_output=True, text=True)
    match = re.search(r"github\.com[:/]([^/]+/[^/]+?)(?:\.git)?\s*$", remote.stdout)
    if not match:
        raise CannotRun("origin is not a GitHub repo; pass --repo OWNER/NAME")
    return match.group(1)


def own_source(policy):
    return policy.get("source_type", "Repository") == "Repository"


def policies(repo):
    """Every policy that applies here. A repository's own is read in full; an organization's or
    enterprise's is taken as listed, since the repository endpoint does not serve it."""
    listed, page = [], 1
    while True:
        listing = gh("repos/%s/actions/policies?per_page=100&page=%d" % (repo, page)) or {}
        batch = listing.get("policies", [])
        listed += batch
        if not batch or len(listed) >= listing.get("total_count", 0):
            break
        page += 1
    return [gh("repos/%s/actions/policies/%d" % (repo, p["id"])) if own_source(p) else p for p in listed]


def allows_event(policy):
    return policy.get("enforcement") == "active" and any(
        rule.get("type") == "restrict_action_events" and EVENT in rule.get("parameters", {}).get("allowed_events", [])
        for rule in policy.get("rules", []))


def includes(policy):
    return policy.get("conditions", {}).get("workflow_path", {}).get("include", [])


def excludes(policy):
    return policy.get("conditions", {}).get("workflow_path", {}).get("exclude", [])


def matches(path, patterns):
    return any(fnmatch.fnmatchcase(path, p) for p in patterns)


def includes_all(policy):
    return includes(policy) in ([], [ALL])


def covered(policy, path):
    return (allows_event(policy) and (includes_all(policy) or matches(path, includes(policy)))
            and not matches(path, excludes(policy)))


def missing(repo, paths):
    found = policies(repo)
    return [p for p in paths if not any(covered(policy, p) for policy in found)], found


EVENT_RULE = {"type": "restrict_action_events", "parameters": {"allowed_events": [EVENT]}}


def body(include, exclude=(), rules=(EVENT_RULE,)):
    return {
        "name": POLICY_NAME,
        "target": "actions",
        "enforcement": "active",
        "conditions": {"workflow_path": {"include": list(include), "exclude": list(exclude)}},
        "rules": list(rules),
    }


def widened(own, gaps):
    """The update for this script's own policy: the owner's excludes and other rules stay, the
    event joins its event rule, and the gaps join its include list unless that already means all."""
    blocked = [g for g in gaps if matches(g, excludes(own))]
    if blocked:
        raise CannotRun("%s excludes %s; this command never removes an exclude. Remove it in the "
                        "repo's Actions policy settings if you mean to allow it." % (POLICY_NAME, ", ".join(blocked)))
    rules, has_rule = [], False
    for rule in own.get("rules", []):
        if rule.get("type") == "restrict_action_events" and not has_rule:
            has_rule = True
            allowed = list(rule.get("parameters", {}).get("allowed_events", []))
            rule = dict(rule, parameters=dict(rule.get("parameters", {}),
                                              allowed_events=allowed + [EVENT] * (EVENT not in allowed)))
        rules.append(rule)
    if not has_rule:
        rules.append(EVENT_RULE)
    include = includes(own) if includes_all(own) else sorted(set(includes(own)) | set(gaps))
    return body(include, excludes(own), rules)


def main(argv):
    args = argv[1:]
    mode = args[0] if args else ""
    try:
        if mode not in ("check", "apply") or len(args) not in (1, 3) or (len(args) == 3 and args[1] != "--repo"):
            raise CannotRun("usage: actions_policy.py check|apply [--repo OWNER/NAME]")
        paths = workflows()
        if not paths:
            print("actions-policy: no workflows use %s; nothing to allow." % EVENT)
            return 0
        repo = args[2] if len(args) == 3 else repo_slug()
        gaps, found = missing(repo, paths)
        if not gaps:
            print("actions-policy: %s is allowed to run %s." % (repo, ", ".join(paths)))
            return 0
        if mode == "check":
            print("actions-policy: no active Actions policy in %s allows %s for: %s. Without one, GitHub "
                  "ends these runs with startup_failure. Fix: make actions-policy" % (repo, EVENT, ", ".join(gaps)),
                  file=sys.stderr)
            return 1
        own = next((p for p in found if p.get("name") == POLICY_NAME and own_source(p)), None)
        if own is None:
            gh("-X", "POST", "repos/%s/actions/policies" % repo, payload=body(sorted(paths)))
        else:
            gh("-X", "PUT", "repos/%s/actions/policies/%d" % (repo, own["id"]), payload=widened(own, gaps))
        gaps, _ = missing(repo, paths)
        if gaps:
            raise CannotRun("the policy was written but still does not cover: %s" % ", ".join(gaps))
        print("actions-policy: %s \"%s\"; %s is now allowed to run %s." % (
            "created" if own is None else "updated", POLICY_NAME, repo, ", ".join(paths)))
        return 0
    except CannotRun as err:
        print("actions-policy: %s" % err, file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv))
