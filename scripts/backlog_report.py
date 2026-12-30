"""Build an advisory report from an approved breakdown and read-only GitHub data."""

from dataclasses import dataclass, field
import json
import os
import re
import subprocess


@dataclass
class Backlog:
    issues: dict[int, dict] = field(default_factory=dict)
    parents: dict[int, int] = field(default_factory=dict)
    failures: list[str] = field(default_factory=list)


def read_issues(repository, path):
    """Read the entire collection or discard it. A partial list cannot prove absence."""
    api = f"repos/{repository}"
    response = subprocess.run(
        ["gh", "api", "--method", "GET", "--paginate", "--slurp", f"{api}/{path}"],
        check=True, capture_output=True, text=True, timeout=60,
    )
    pages = json.loads(response.stdout)
    if not isinstance(pages, list) or not pages:
        raise ValueError("No page returned")
    result = {}
    for page in pages:
        if not isinstance(page, list):
            raise ValueError("Invalid page")
        for item in page:
            if not isinstance(item, dict):
                raise ValueError("Invalid issue")
            if "pull_request" in item:
                continue
            number = item.get("number")
            if (type(number) is not int or number < 1 or number in result
                    or item.get("state") not in ("open", "closed")
                    or item.get("repository_url") != f"https://api.github.com/{api}"):
                raise ValueError("Ambiguous issue identity or state")
            result[number] = item
    return result


def read_backlog(repository, parent):
    data = Backlog()
    api = f"https://api.github.com/repos/{repository}/issues"
    try:
        data.issues = read_issues(repository, "issues?state=all&per_page=100")
    except (OSError, subprocess.SubprocessError, ValueError):
        data.failures.append("repository issue pages")
        return data

    if parent not in data.issues:
        data.failures.append(f"approved specification #{parent}")
    for number, item in data.issues.items():
        summary = item.get("sub_issues_summary")
        total = summary.get("total") if isinstance(summary, dict) else None
        if number != parent and total == 0:
            continue
        try:
            children = read_issues(repository, f"issues/{number}/sub_issues?per_page=100")
            if total is not None and total != len(children):
                raise ValueError("GitHub child count disagrees with links")
            parent_url = f"{api}/{number}"
            if any(child.get("parent_issue_url", parent_url) != parent_url
                   for child in children.values()):
                raise ValueError("Child reports a different parent")
            if not children.keys() <= data.issues.keys() or children.keys() & data.parents.keys():
                raise ValueError("Unknown child or conflicting parents")
        except (OSError, subprocess.SubprocessError, ValueError):
            data.failures.append(f"sub-issue links for #{number}")
            continue
        data.parents.update(dict.fromkeys(children, number))

    # The issue listing can expose a relationship hidden from the child listing.
    for number, item in data.issues.items():
        url = item.get("parent_issue_url")
        if url and url != f"{api}/{data.parents.get(number)}":
            data.failures.append(f"parent of #{number}")
    return data


def report(repository, expectations):
    invalid = ("## Incomplete membership report\n\n"
               "Supply one approved parent and distinct ticket numbers, e.g. `86=147,148,149`.")
    spec, _, tickets = expectations.partition("=")
    numbers = tickets.split(",")
    if not all(re.fullmatch(r"[1-9][0-9]{0,18}", value) for value in [spec, *numbers]):
        return invalid
    parent = int(spec)
    expected = set(map(int, numbers))
    if parent in expected or len(expected) != len(numbers):
        return invalid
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

    for number, actual in sorted(parents.items()):
        if actual == parent and number not in expected:
            lines.append(f"- Review unlisted child {link(number)}. Check the approved breakdown.")
    standalone = issues.keys() - expected - parents.keys() - set(parents.values()) - {parent}
    for number in sorted(standalone):
        lines.append(f"- Review standalone issue {link(number)}. Confirm its role before linking it.")

    return "\n".join([f"## Membership for {link(parent)} — {confirmed} confirmed", "", *lines])


if __name__ == "__main__":
    print(report(os.environ["GITHUB_REPOSITORY"], os.environ["BREAKDOWN"]))
