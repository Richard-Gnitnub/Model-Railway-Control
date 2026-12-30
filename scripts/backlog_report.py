"""Build an advisory report from an approved breakdown and read-only GitHub data."""

import json
import subprocess


def pages(endpoint):
    response = subprocess.run(
        ["gh", "api", "--method", "GET", "--paginate", "--slurp", endpoint],
        check=True, capture_output=True, text=True, timeout=60,
    )
    return [item for page in json.loads(response.stdout) for item in page]


def report(repository, expectations):
    parent, tickets = expectations.split("=")
    parent = int(parent)
    expected = set(map(int, tickets.split(",")))
    api = f"repos/{repository}/issues"
    issues = {item["number"]: item for item in pages(f"{api}?state=all&per_page=100")
              if "pull_request" not in item}
    children = {item["number"] for item in pages(f"{api}/{parent}/sub_issues?per_page=100")}
    confirmed = expected & children & issues.keys()

    def link(number):
        return f"[#{number}](https://github.com/{repository}/issues/{number})"

    lines = [f"## {link(parent)} — {len(confirmed)} confirmed"]
    for number in sorted(confirmed):
        lines.append(f"- {link(number)} ({issues[number]['state']})")
    return "\n".join(lines)
