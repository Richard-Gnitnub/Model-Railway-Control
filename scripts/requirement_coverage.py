"""Private requirement traceability. Never send requirement data to GitHub."""

import json
import os
from pathlib import Path
import sys


REPOSITORY = "Richard-Gnitnub/Model-Railway-Control"
COUNTS = {"parents": 39, "children": 175}


def assess(specs, tickets, backlog):
    numbers = specs | tickets
    if not backlog.issues or not numbers <= backlog.issues.keys():
        return ("unverified", "GitHub could not confirm every referenced issue.",
                "Check the approved numbers and issue visibility, then retry.")
    if (numbers.intersection(backlog.failures) or numbers.intersection(backlog.unverified)
            or numbers & backlog.disputed_states
            or (backlog.failures and not tickets <= backlog.parents.keys())):
        return ("unverified", "GitHub evidence is incomplete or contradictory.",
                "Review the affected issue and sub-issue reads and retry.")
    if not specs or not tickets:
        missing = ("specification and implementation ticket" if not specs and not tickets
                   else "specification" if not specs else "implementation ticket")
        return ("unmapped", f"Missing {missing} link.",
                "Check the explicit links in the approved mapping for this requirement.")
    if specs & tickets or {backlog.parents.get(t) for t in tickets} != specs:
        return ("unverified", "Ticket membership does not match the approved specifications.",
                "Compare each native parent with the private mapping.")
    return "mapped", "", ""


def coverage(records, backlog):
    incomplete = bool(backlog.failures or backlog.unverified or backlog.disputed_states)
    report = {"scope": "Traceability only", "findings": [],
              "github_read": "incomplete" if incomplete else "complete"}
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
