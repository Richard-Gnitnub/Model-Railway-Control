"""Build an advisory report from an approved breakdown and read-only GitHub data."""

from collections import defaultdict
from dataclasses import dataclass, field
import json
import os
import re
import subprocess
import sys


ISSUE_NUMBER = r"[1-9][0-9]{0,18}"


@dataclass
class Backlog:
    repository: str
    issues: dict[int, dict] = field(default_factory=dict)
    parents: dict[int, int] = field(default_factory=dict)
    failures: dict[int | None, str] = field(default_factory=dict)
    unverified: dict[int, str] = field(default_factory=dict)
    disputed_states: set[int] = field(default_factory=set)
    state_sources: dict[int, dict[str, dict]] = field(default_factory=lambda: defaultdict(dict))
    parent_sources: dict[int, dict[str, int | None]] = field(default_factory=lambda: defaultdict(dict))
    parent_disputes: set[int] = field(default_factory=set)
    standalone: set[int] = field(default_factory=set)

    def observe_parent(self, child, source, api, url):
        named = local_parent(api, url)
        claim = f"names {self.link(named)}" if named is not None else "gives an invalid reference"
        fact = f"{source} {claim} as the parent of {self.link(child)}."
        self.parent_sources[child][fact] = named
        return named

    def parent_evidence(self, child):
        return [f"  - {fact}" for fact in sorted(self.parent_sources.get(child, ()))]

    def observe_state(self, number, record, source):
        sources = self.state_sources[number]
        reference = self.issues.get(number) or next(iter(sources.values()), record)
        sources[source] = record
        if any(reference.get(key) != record.get(key) for key in ("state", "state_reason")):
            self.disputed_states.add(number)

    def confirmed_open(self, number):
        # A different reopening reason cannot overturn agreement on an open hold.
        return self.issues[number]["state"] == "open" and all(
            item["state"] == "open" for item in self.state_sources.get(number, {}).values()
        )

    def link(self, number):
        return f"[#{number}](https://github.com/{self.repository}/issues/{number})"


def read_issues(repository, path):
    """Read the entire collection or discard it. A partial list cannot prove absence."""
    api = f"repos/{repository}"
    response = subprocess.run(
        ["gh", "api", "--method", "GET", "--paginate", "--slurp", f"{api}/{path}"],
        check=True, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=60,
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
                if "/dependencies/" in path:
                    raise ValueError("Unexpected pull request in issue dependencies")
                continue
            number = item.get("number")
            if (type(number) is not int or number < 1 or number in result
                    or item.get("state") not in ("open", "closed")
                    or item.get("repository_url") != f"https://api.github.com/{api}"):
                raise ValueError("Ambiguous issue identity or state")
            result[number] = item
    return result


def local_parent(api, url):
    """Only link canonical issue URLs from this repository. Never echo API text."""
    if isinstance(url, str):
        match = re.fullmatch(re.escape(api) + rf"/({ISSUE_NUMBER})", url)
        if match:
            return int(match[1])
    return None


def describe_state(record):
    """Never copy arbitrary state reasons into a public summary."""
    state = record["state"]
    reason = record.get("state_reason")
    if reason is None:
        return state
    if reason not in ("completed", "not_planned", "duplicate", "reopened"):
        reason = "unknown reason"
    return f"{state} ({reason})"


def read_backlog(repository, parent=None):
    data = Backlog(repository)
    api = f"https://api.github.com/repos/{repository}/issues"
    try:
        data.issues = read_issues(repository, "issues?state=all&per_page=100")
    except (OSError, subprocess.SubprocessError):
        data.failures[parent] = "Could not read all issue pages. Check access and retry."
        return data
    except ValueError:
        data.failures[parent] = "Invalid issue data. Check the repository issue list and retry."
        return data

    if parent is not None and parent not in data.issues:
        # Other tickets can still have independently verifiable links.
        data.failures[parent] = "Specification unavailable. Check the approved number and access."

    # Collect claims before resolving them. A second parent must invalidate the
    # disputed link regardless of which page arrived first.
    claims = defaultdict(set)
    for number, item in data.issues.items():
        summary = item.get("sub_issues_summary")
        total = summary.get("total") if isinstance(summary, dict) else None
        if number != parent and type(total) is int and total == 0:
            continue
        try:
            children = read_issues(repository, f"issues/{number}/sub_issues?per_page=100")
        except (OSError, subprocess.SubprocessError):
            data.failures[number] = "Could not read sub-issues. Check access and retry."
            continue
        except ValueError:
            data.failures[number] = "Invalid sub-issue data. Check the child list and retry."
            continue

        for child, record in children.items():
            claims[child].add(number)
            source = f"Child list for {data.link(number)}"
            data.parent_sources[child][f"{source} includes {data.link(child)}."] = number
            data.observe_state(child, record, source)
            if "parent_issue_url" in record:
                named = data.observe_parent(child, f"Child record under {data.link(number)}",
                                            api, record["parent_issue_url"])
                if named is not None:
                    claims[child].add(named)
        parent_url = f"{api}/{number}"
        if total is not None and (type(total) is not int or total < 0):
            data.failures[number] = "Invalid child count. Check the child list and retry."
        elif total is not None and total != len(children):
            data.failures[number] = (f"GitHub reports {total} children but returned {len(children)}. "
                                     "Check the child list and retry.")
        elif not children.keys() <= data.issues.keys():
            data.failures[number] = "A child is absent from the issue list. Check access and retry."
        else:
            conflicts = [data.link(n) for n, child in sorted(children.items())
                         if child.get("parent_issue_url", parent_url) != parent_url]
            if conflicts:
                data.failures[number] = (f"Conflicting parent on {', '.join(conflicts)}. "
                                         "Reconcile the links and retry.")

    resolve_parents(data, claims, api)
    return data


def resolve_parents(data, claims, api):
    """A failed page can hide a link, but cannot disprove a verified one."""
    linked = set()
    for number in data.issues.keys() | claims.keys():
        candidates = claims.get(number, set())
        issue = data.issues.get(number, {})
        linked.update(candidates)
        named = None
        if "parent_issue_url" in issue:
            named = data.observe_parent(number, "Issue record", api, issue["parent_issue_url"])
        if named is not None:
            linked.add(named)
            if not candidates:
                # A reference alone cannot establish membership or a standalone role.
                data.unverified[number] = (f"Could not verify the link to {data.link(named)}. "
                                           "Check access and retry.")
                continue
            candidates = candidates | {named}
        if len(candidates) > 1:
            data.parent_disputes.add(number)
            links = ", ".join(data.link(n) for n in sorted(candidates))
            data.unverified[number] = f"GitHub lists conflicting parents {links}. Reconcile the links and retry."
        elif "parent_issue_url" in issue and named is None:
            data.unverified[number] = "Invalid parent reference. Check the issue and retry."
        elif candidates:
            (actual,) = candidates
            if actual in data.failures:
                data.unverified[number] = f"Child list for {data.link(actual)} is incomplete. Verify it and retry."
            else:
                data.parents[number] = actual

    if not data.failures:
        # Only a complete set of child lists can establish that an issue stands alone.
        data.standalone = data.issues.keys() - claims.keys() - linked - data.unverified.keys()


def blocker_discrepancy(data, number, records):
    if "issue_dependencies_summary" not in data.issues[number]:
        return None
    summary = data.issues[number]["issue_dependencies_summary"]
    counts = {"total_blocked_by": len(records),
              "blocked_by": sum(item["state"] == "open" for item in records.values())}
    if not isinstance(summary, dict) or any(type(summary.get(key)) is not int for key in counts):
        return "Invalid issue list counts. Compare the prerequisite list with the issue summary."
    if any(summary[key] != count for key, count in counts.items()):
        return (f"Inconsistent blocker counts. Issue list reports {summary['total_blocked_by']} "
                f"prerequisites for {data.link(number)} ({summary['blocked_by']} open), "
                f"blocker list returned {len(records)} ({counts['blocked_by']} open).")
    return None


def read_blockers(data, numbers):
    """Read each reachable issue once, including parents of prerequisites."""
    pending = set(numbers)
    api = f"https://api.github.com/repos/{data.repository}/issues"
    disputed = set()
    edges = {}
    failures = {}
    while pending:
        number = pending.pop()
        if number in edges or number in failures:
            continue
        if number not in data.issues:
            failures[number] = "Unknown issue."
            continue
        if number in data.parents:
            pending.add(data.parents[number])
        try:
            path = f"issues/{number}/dependencies/blocked_by?per_page=100"
            records = read_issues(data.repository, path)
        except (OSError, subprocess.SubprocessError, ValueError):
            failures[number] = "Incomplete blocker list."
            continue
        for other, record in records.items():
            if other not in data.issues:
                failures[other] = f"Unknown prerequisite {data.link(other)}."
            source = f"Blocker list for {data.link(number)}"
            data.observe_state(other, record, source)
            if "parent_issue_url" in record:
                named = data.observe_parent(other, source, api, record["parent_issue_url"])
                if named is None or named != data.parents.get(other):
                    disputed.add(other)
                    data.standalone.discard(named)
        problem = blocker_discrepancy(data, number, records)
        if problem:
            failures[number] = problem
        # Incomplete evidence cannot prove absence. Known links still carry holds.
        edges[number] = sorted(records)
        pending.update(edges[number])
    # Keep traversal independent of the order in which competing claims arrive.
    for child in disputed:
        data.parents.pop(child, None)
        data.standalone.discard(child)
        candidates = set(data.parent_sources[child].values())
        if len(candidates) == 1 and candidates <= data.failures.keys():
            # All sources point to the same parent, but its child list is unavailable.
            data.unverified.setdefault(child, "Parent list incomplete. Check access and retry.")
        else:
            data.parent_disputes.add(child)
            data.unverified.setdefault(child, "Conflicting parent in blocker data. Verify inherited blockers "
                                               "and reconcile the parent links.")
    return edges, failures


def compare_blockers(data, approved, edges, failures):
    """An inherited hold does not replace an approved direct link."""
    findings = defaultdict(list)
    for number, reason in failures.items():
        expected = ", ".join(data.link(n) for n in sorted(approved.get(number, set())))
        if expected:
            reason += f" Expected prerequisites include {expected}."
        findings[number].append(f"{reason} Check blocker access and retry.")
    for number, expected in approved.items():
        if number in failures or any(other not in data.issues for other in edges[number]):
            continue
        actual = set(edges[number])
        for blocker in sorted(expected - actual):
            pair = f"{data.link(number)} → {data.link(blocker)}"
            if blocker not in data.issues:
                findings[number].append(f"Unverified blocker {pair}. Check blocker access and retry.")
            elif blocker in failures:
                findings[number].append(f"Missing blocker {pair}. Check the reverse link before restoring it.")
            elif number in edges[blocker]:
                reverse = f"{data.link(blocker)} → {data.link(number)}"
                findings[number].append(f"Reversed blocker {reverse}. Change it to {pair}.")
            else:
                findings[number].append(f"Missing blocker {pair}. Restore the approved link.")
        for blocker in sorted(actual - expected):
            if number not in approved.get(blocker, set()):
                findings[number].append(f"Unexpected blocker {data.link(number)} → {data.link(blocker)}. "
                                        "Check the approved breakdown.")
    return findings


@dataclass(frozen=True)
class ReportEvidence:
    data: Backlog
    parent: int
    tickets: set[int]
    edges: dict[int, list[int]] = field(default_factory=dict)
    verified: set[int] = field(default_factory=set)
    findings: dict[int, list[str]] = field(default_factory=dict)
    unavailable: str = ""


def reconcile(repository, parent, tickets, blockers="", verified=""):
    """Finish every requested read before handing either section its evidence."""
    data = read_backlog(repository, parent)

    def unavailable(reason):
        return ReportEvidence(data, parent, tickets, unavailable=reason)

    if not data.issues:
        return unavailable("Issue list unavailable.")

    approved = {n: set() for n in tickets | {parent}}
    if blockers.strip() != "none":
        pairs = blockers.split()
        if not pairs:
            return unavailable("Unverified readiness. Supply the approved blockers or `none`.")
        for pair in pairs:
            if not re.fullmatch(rf"{ISSUE_NUMBER}={ISSUE_NUMBER}", pair):
                return unavailable("Unverified readiness. Supply issue=prerequisite pairs separated by spaces.")
            number, blocker = map(int, pair.split("="))
            if number not in approved or blocker in approved[number]:
                return unavailable("Unverified readiness. Check the scope and duplicates in the blocker list.")
            approved[number].add(blocker)
    if verified and not re.fullmatch(rf"{ISSUE_NUMBER}(,{ISSUE_NUMBER})*", verified):
        return unavailable("Unverified readiness. Check completion numbers.")
    checked = set(map(int, verified.split(","))) if verified else set()
    numbers = set(approved).union(*approved.values())
    edges, failures = read_blockers(data, numbers)
    findings = compare_blockers(data, approved, edges, failures)
    for ticket in tickets:
        if ticket not in data.unverified and data.parents.get(ticket) != parent:
            findings[ticket].append(f"Verify membership of {data.link(ticket)} under {data.link(parent)} "
                                    "before relying on inherited blockers.")
    return ReportEvidence(data, parent, tickets, edges, checked, dict(findings))


def readiness(evidence):
    """Parent links pass on holds without requiring the parent to close."""
    if evidence.unavailable:
        return evidence.unavailable
    data = evidence.data
    findings = evidence.findings

    def completed(number):
        issue = data.issues.get(number, {})
        return (number in evidence.verified and issue.get("state") == "closed"
                and issue.get("state_reason") == "completed")

    lines = []
    for number, reasons in sorted(findings.items()):
        lines.append(f"- Dependency evidence for {data.link(number)}")
        lines.extend(f"  - {reason}" for reason in reasons)
    for ticket in sorted(evidence.tickets):
        pending = [(ticket, data.link(ticket))]
        seen = set()
        active = set()
        holds = []
        doubts = []
        satisfied = set()
        while pending:
            number, path = pending.pop()
            if path is None:
                active.remove(number)
                continue
            if number in active:
                holds.append(f"Cycle {path}. Break the cycle against the approved breakdown.")
                continue
            if number in seen:
                continue
            seen.add(number)
            # Leave the active path only after exploring all its outgoing links.
            active.add(number)
            pending.append((number, None))
            if number in findings:
                doubts.append(f"{path}. See dependency evidence for {data.link(number)}.")
            if number in data.disputed_states:
                doubts.append(f"{path}. Conflicting issue state. See state evidence for {data.link(number)}.")
            if number in data.unverified:
                reason = "Conflicting parent" if number in data.parent_disputes else "Unverified parent"
                doubts.append(f"{path}. {reason}. See membership for {data.link(number)}.")
            elif data.failures and number not in data.parents:
                doubts.append(f"{path}. Check incomplete parent links for inherited blockers.")
            if number in data.parents:
                parent = data.parents[number]
                pending.append((parent, f"{path} via parent {data.link(parent)}"))
            for blocker in evidence.edges.get(number, []):
                chain = f"{path} → {data.link(blocker)}"
                pending.append((blocker, chain))
                if blocker not in data.issues:
                    continue
                if data.confirmed_open(blocker):
                    holds.append(f"{chain} is open. Complete the prerequisite first.")
                elif blocker in data.disputed_states:
                    continue
                elif not completed(blocker):
                    doubts.append(f"{chain} lacks confirmed completion. Verify the outcome and closure.")
                else:
                    satisfied.add(blocker)
        if (ticket not in data.disputed_states and data.issues.get(ticket, {}).get("state") == "closed"
                and not completed(ticket)):
            doubts.append(f"{data.link(ticket)} is closed. Verify the outcome and closure.")
        if holds or doubts:
            status = "Blocked" if holds else "Unverified"
            lines.append(f"- {status} {data.link(ticket)}")
            lines.extend(f"  - {reason}" for reason in holds + doubts)
        else:
            status = "Completed" if completed(ticket) else "Ready"
            links = ", ".join(data.link(n) for n in sorted(satisfied))
            reason = f"Verified prerequisites include {links}." if links else "No prerequisites."
            lines.append(f"- {status} {data.link(ticket)}. {reason}")
    return "\n".join(lines)


def report(repository, expectations, blockers="", verified=""):
    invalid = ("## Incomplete membership report\n\n"
               "Supply one approved parent and distinct ticket numbers, e.g. `86=147,148,149`.")
    spec, _, tickets = expectations.partition("=")
    numbers = tickets.split(",")
    if not all(re.fullmatch(ISSUE_NUMBER, value) for value in [spec, *numbers]):
        return invalid
    parent = int(spec)
    expected = set(map(int, numbers))
    if parent in expected or len(expected) != len(numbers):
        return invalid
    evidence = reconcile(repository, parent, expected, blockers, verified)
    if not evidence.data.issues:
        link = evidence.data.link
        tickets = ", ".join(link(n) for n in sorted(expected))
        return (f"## Incomplete membership report for {link(parent)}\n\n"
                f"{evidence.data.failures[parent]} Unverified tickets — {tickets}.")
    return f"{membership(evidence)}\n\n## Ticket readiness\n\n{readiness(evidence)}"


def membership(evidence):
    data, parent, expected = evidence.data, evidence.parent, evidence.tickets
    issues, parents, link = data.issues, data.parents, data.link
    confirmed = 0
    lines = []
    for number in sorted(expected):
        ticket = link(number)
        actual = parents.get(number)
        reason = data.unverified.get(number)
        if not reason and number in issues and actual is None and data.failures:
            reason = "An incomplete child list may contain this ticket. Resolve the reported issue and retry."
        if reason:
            lines.append(f"- Unverified parent for {ticket}, expected {link(parent)}. {reason}")
            lines.extend(data.parent_evidence(number))
        elif parent not in issues:
            # Report observations only. An unavailable specification cannot justify a repair.
            fact = f"is linked to {link(actual)}" if actual is not None else "is absent from the issue list"
            lines.append(f"- {ticket} {fact}. Verify {link(parent)} before changing links.")
        elif number not in issues:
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
            state = "state disputed" if number in data.disputed_states else issues[number]["state"]
            lines.append(f"- {ticket} ({state})")

    for number, actual in sorted(parents.items()):
        if actual == parent and number not in expected:
            lines.append(f"- Review unlisted child {link(number)}. Check the approved breakdown.")

    for number in sorted(data.failures):
        lines.append(f"- Incomplete for {link(number)}. {data.failures[number]}")
    for number in sorted(data.unverified.keys() - expected):
        lines.append(f"- Unverified parent for {link(number)}. {data.unverified[number]}")
        lines.extend(data.parent_evidence(number))

    for number in sorted(data.standalone - expected - {parent}):
        lines.append(f"- Review standalone issue {link(number)}. Confirm its role before linking it.")

    for number in sorted(data.disputed_states):
        issue = link(number)
        lines.append(f"- State evidence for {issue}. Completion unverified. Verify the outcome. "
                     "Check blocker access and retry.")
        if number in issues:
            lines.append(f"  - Issue list reports {issue} as {describe_state(issues[number])}.")
        else:
            lines.append(f"  - The issue list omits {issue}.")
        for source, record in sorted(data.state_sources[number].items()):
            lines.append(f"  - {source} reports {issue} as {describe_state(record)}.")

    incomplete = bool(data.failures or data.unverified)
    title = "Incomplete membership" if incomplete else "Membership"
    heading = f"## {title} for {link(parent)}"
    if confirmed or not incomplete:
        heading += f" — {confirmed} confirmed"
    return "\n".join([heading, "", *lines])


if __name__ == "__main__":
    if sys.argv[1:2] == ["--private-coverage"]:
        from requirement_coverage import run

        if len(sys.argv) != 3:
            raise SystemExit(2)
        raise SystemExit(run(sys.argv[2], read_backlog))
    print(report(os.environ["GITHUB_REPOSITORY"], os.environ["BREAKDOWN"],
                 os.environ.get("BLOCKERS", ""), os.environ.get("VERIFIED", "")))
