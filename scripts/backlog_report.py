"""Build an advisory report from an approved breakdown and read-only GitHub data."""

import json
import subprocess


def pages(endpoint):
    response = subprocess.run(
        ["gh", "api", "--method", "GET", "--paginate", "--slurp", endpoint],
        check=True, capture_output=True, text=True, timeout=60,
    )
    return [item for page in json.loads(response.stdout) for item in page]


def read_backlog(repository, parent):
    api = f"repos/{repository}/issues"
    issues = {item["number"]: item for item in pages(f"{api}?state=all&per_page=100")
              if "pull_request" not in item}
    parents = {}
    for number, item in issues.items():
        if number == parent or item["sub_issues_summary"]["total"]:
            for child in pages(f"{api}/{number}/sub_issues?per_page=100"):
                parents[child["number"]] = number
    return issues, parents


def report(repository, expectations):
    parent, tickets = expectations.split("=")
    parent = int(parent)
    expected = set(map(int, tickets.split(",")))
    issues, parents = read_backlog(repository, parent)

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
