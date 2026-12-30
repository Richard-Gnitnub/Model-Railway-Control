"""Private requirement traceability. Never send requirement data to GitHub."""

import json
import os
from pathlib import Path
import sys


REPOSITORY = "Richard-Gnitnub/Model-Railway-Control"
COUNTS = {"parents": 39, "children": 175}


def unique_keys(pairs):
    """A repeated field is ambiguous. Retain independent fields and records."""
    result = {}
    for name, value in pairs:
        result[name] = None if name in result else value
    return result


def issue_numbers(values):
    if not isinstance(values, list):
        return set(), False
    valid = [n for n in values if type(n) is int and 0 < n < 10**19]
    return set(valid), len(valid) == len(values)


def mapping(identifier, links, backlog):
    if not isinstance(links, dict):
        links = {}
    specs, specs_ok = issue_numbers(links.get("specifications"))
    tickets, tickets_ok = issue_numbers(links.get("tickets"))
    if (not identifier.strip() or identifier.strip() != identifier
            or links.keys() != {"specifications", "tickets"} or not (specs_ok and tickets_ok)):
        verdict = ("unverified", "Private mapping is missing or ambiguous.",
                   "Check the requirement ID, duplicate keys and both lists of issue numbers.")
    else:
        verdict = assess(specs, tickets, backlog)
    return specs | tickets, verdict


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


def read_records():
    """An unreadable source cannot establish the absence of any links."""
    try:
        source = json.load(sys.stdin, object_pairs_hook=unique_keys)
    except (OSError, ValueError, RecursionError):
        return {}
    if not isinstance(source, dict) or source.keys() - COUNTS.keys():
        return {}
    return {group: rows for group, rows in source.items()
            if isinstance(rows, dict) and len(rows) <= COUNTS[group]}


def coverage(records, backlog):
    report = {"scope": "Traceability only", "findings": [], "github_read": "not attempted"}
    if backlog is not None:
        incomplete = backlog.failures or backlog.unverified or backlog.disputed_states
        report["github_read"] = "incomplete" if incomplete else "complete"

    shared = records.get("parents", {}).keys() & records.get("children", {}).keys()
    for group, count in COUNTS.items():
        rows = records.get(group, {})
        missing = count - len(rows)
        totals = report[group] = {"mapped": 0, "unmapped": 0, "unverified": missing}
        if missing:
            report["findings"].append({
                "group": group, "id": None, "status": "unverified", "links": [],
                "reason": f"Cannot identify {missing} approved records.",
                "next_check": f"Check the private input and supply {count} distinct {group}.",
            })
        for identifier, links in rows.items():
            numbers, (status, reason, check) = mapping(identifier, links, backlog)
            if identifier in shared:
                status = "unverified"
                reason = "The same ID occurs in both requirement groups."
                check = "Confirm the approved ID and group for each record."
            totals[status] += 1
            if status != "mapped":
                report["findings"].append({
                    "group": group, "id": identifier, "status": status,
                    "links": [f"https://github.com/{REPOSITORY}/issues/{n}"
                              for n in sorted(numbers)],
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
        records = read_records()
        backlog = read_backlog(REPOSITORY) if any(records.values()) else None
        result = coverage(records, backlog)
        fd = os.open(folder / path.name, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
        with os.fdopen(fd, "w", encoding="utf-8") as output:
            json.dump(result, output, indent=2)
            output.write("\n")
    except (OSError, ValueError, TypeError, KeyError, RecursionError):
        return 2
    return 0
