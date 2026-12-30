"""Private requirement traceability. Never send requirement data to GitHub."""

import json
import os
from pathlib import Path
import sys


REPOSITORY = "Richard-Gnitnub/Model-Railway-Control"
COUNTS = {"parents": 39, "children": 175}


def assess(specs, tickets, backlog):
    if not specs or not tickets:
        missing = ("specification and implementation ticket" if not specs and not tickets
                   else "specification" if not specs else "implementation ticket")
        return ("unmapped", f"Missing {missing} link.",
                "Check the explicit links in the approved mapping for this requirement.")
    if (specs | tickets <= backlog.issues.keys()
            and {backlog.parents.get(t) for t in tickets} == specs):
        return "mapped", "", ""
    return ("unverified", "Cannot verify the linked issues.",
            "Check access and native ticket membership, then retry.")


def coverage(records, backlog):
    report = {"scope": "Traceability only", "findings": []}
    for group, count in COUNTS.items():
        totals = report[group] = {"mapped": 0, "unmapped": 0, "unverified": count}
        rows = records.get(group)
        if not isinstance(rows, dict) or len(rows) != count:
            continue
        for identifier, links in rows.items():
            specs = set(links["specifications"])
            tickets = set(links["tickets"])
            status, reason, check = assess(specs, tickets, backlog)
            totals["unverified"] -= 1
            totals[status] += 1
            if status != "mapped":
                report["findings"].append({
                    "group": group, "id": identifier, "status": status,
                    "links": [f"https://github.com/{REPOSITORY}/issues/{n}"
                              for n in sorted(specs | tickets)],
                    "reason": reason, "next_check": check,
                })
    return report


def run(destination, read_backlog):
    """Only a private owner session can request a report. Never overwrite a file."""
    if any(key in os.environ for key in ("CI", "GITHUB_ACTIONS", "GITHUB_STEP_SUMMARY")):
        return 2
    try:
        path = Path(destination)
        folder = path.parent.resolve(strict=True)
        if (folder.is_relative_to(Path(__file__).resolve().parents[1])
                or any((p / ".git").exists() for p in (folder, *folder.parents))):
            return 2
        records = json.load(sys.stdin)
        result = coverage(records, read_backlog(REPOSITORY))
        fd = os.open(folder / path.name, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
        with os.fdopen(fd, "w", encoding="utf-8") as output:
            json.dump(result, output, indent=2)
            output.write("\n")
    except (OSError, ValueError, TypeError, KeyError, RecursionError):
        return 2
    return 0
