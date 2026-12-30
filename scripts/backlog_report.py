"""Build an advisory report from an approved breakdown and read-only GitHub data."""

from dataclasses import dataclass, field
import json
import subprocess


@dataclass
class Backlog:
    issues: dict[int, dict] = field(default_factory=dict)
    parents: dict[int, int] = field(default_factory=dict)
    failures: list[str] = field(default_factory=list)


def pages(endpoint):
    response = subprocess.run(
        ["gh", "api", "--method", "GET", "--paginate", "--slurp", endpoint],
        check=True, capture_output=True, text=True, timeout=60,
    )
    return [item for page in json.loads(response.stdout) for item in page]


def read_backlog(repository, parent):
    api = f"repos/{repository}/issues"
    data = Backlog()
    try:
        issues = pages(f"{api}?state=all&per_page=100")
    except (OSError, subprocess.SubprocessError, ValueError):
        data.failures.append("repository issue pages")
        return data

    data.issues = {item["number"]: item for item in issues if "pull_request" not in item}
    for number, item in data.issues.items():
        if number != parent and not item["sub_issues_summary"]["total"]:
            continue
        try:
            children = pages(f"{api}/{number}/sub_issues?per_page=100")
        except (OSError, subprocess.SubprocessError, ValueError):
            data.failures.append(f"sub-issue links for #{number}")
            continue
        for child in children:
            data.parents[child["number"]] = number
    return data


def report(repository, expectations):
    parent, tickets = expectations.split("=")
    parent = int(parent)
    expected = set(map(int, tickets.split(",")))
    data = read_backlog(repository, parent)
    if data.failures:
        return ("## Incomplete membership report\n\nCould not verify " +
                ", ".join(data.failures) + ". Check access and retry.")
    issues, parents = data.issues, data.parents

    def link(number):
        return f"[#{number}](https://github.com/{repository}/issues/{number})"

    confirmed = 0
    lines = []
    for number in sorted(expected):
        ticket = link(number)
        actual = parents.get(number)
        if number not in issues:
            lines.append(f"- Missing ticket {ticket}, expected {link(parent)}. "
                         "Check the approved number and restore the missing work.")
        elif actual is None:
            lines.append(f"- Missing parent for {ticket}, expected {link(parent)}. "
                         "Attach the ticket to the specification.")
        elif actual != parent:
            lines.append(f"- Wrong parent for {ticket}, expected {link(parent)}, "
                         f"found {link(actual)}. Move the ticket to the approved parent.")
        else:
            confirmed += 1
            lines.append(f"- {ticket} ({issues[number]['state']})")

    for number in sorted(issues.keys() - expected - parents.keys() - set(parents.values()) - {parent}):
        lines.append(f"- Review standalone issue {link(number)}. Confirm its role before linking it.")

    return "\n".join([f"## {link(parent)} — {confirmed} confirmed", "", *lines])
