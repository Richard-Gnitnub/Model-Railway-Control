"""Summarise Actions job timings. This report never grants merge or release approval."""

from collections import Counter
from datetime import datetime
import json
import os
import re
import sys


def time(value):
    return datetime.fromisoformat(value.replace("Z", "+00:00")) if value else None


def outcome(job):
    result = job.get("conclusion") or "missing"
    if result == "timed_out":
        return "timeout"
    if result != "failure":
        return result
    step = next((s["name"] for s in job.get("steps", []) if s.get("conclusion") == "failure"), "")
    if step.startswith(("Set up job", "Run actions/", "Post ", "Install ", "Run taiki-e/")):
        return "setup failure"
    return "check failure" if step else "unclassified failure"


def duration(record):
    start, end = time(record.get("started_at")), time(record.get("completed_at"))
    if record.get("conclusion") != "skipped" and start and end and end >= start:
        return int((end - start).total_seconds())


# Compare the same verification jobs through browser completion, excluding finalisation.
BASELINES = {
    ("routine", "push"): (52787457621, 1026, 1877, 0),
    ("extended", "pull_request"): (52783641430, 1177, 1849, 0),
}


def report(pages, env):
    scope = env["SCOPE"]
    attempt = int(env["GITHUB_RUN_ATTEMPT"])
    url = f"https://github.com/{env['GITHUB_REPOSITORY']}/actions/runs/{env['GITHUB_RUN_ID']}"
    required = ["Preflight", "Rust and offline regression", "Dependency audit",
                "Instrumented Rust coverage", "Browser GUI checks"]
    if scope == "development":
        required = ["Development checks"]

    rows, starts, ends, feedback = [], [], [], []
    failures = Counter()
    focused = None
    if scope == "development":
        target = env.get("TARGET", "")
        focused = dict(target=target if re.fullmatch(r"[a-zA-Z0-9_]+", target) else "invalid",
                       result="missing", seconds=None)
    for page in pages:
        for job in page["jobs"]:
            name = job["name"]
            if name not in required:
                continue
            result = outcome(job)
            start, end = time(job.get("started_at")), time(job.get("completed_at"))
            seconds = duration(job)
            rows.append(dict(name=name, result=result, attempt=job["run_attempt"],
                             seconds=seconds, url=f"{url}/job/{job['id']}"))
            if job.get("conclusion") in ("failure", "timed_out"):
                failures[name] += 1
            if job["run_attempt"] != attempt or seconds is None:
                continue
            starts.append(start)
            ends.append(end)
            if name == "Preflight" and result in ("success", "check failure"):
                feedback.append(end)
            if name == "Development checks":
                for step in job.get("steps", []):
                    if (step["name"] == "Preflight" and step.get("conclusion") in ("success", "failure")
                            and duration(step) is not None):
                        feedback.append(time(step["completed_at"]))
                    if step["name"] == "Focused regression":
                        focused.update(result=step.get("conclusion") or "missing", seconds=duration(step))

    for name in required:
        if not any(row["name"] == name and row["attempt"] == attempt for row in rows):
            rows.append(dict(name=name, result="missing", attempt=attempt, seconds=None, url=url))
    rows.sort(key=lambda row: (row["attempt"], row["name"]))
    current = [row for row in rows if row["attempt"] == attempt]
    runner = sum(row["seconds"] or 0 for row in current) if starts else None
    elapsed = int((max(ends) - min(starts)).total_seconds()) if starts else None
    first = int((min(feedback) - min(starts)).total_seconds()) if feedback else None
    repeats = sum(count - 1 for count in failures.values())
    complete = len(current) == len(required) and all(
        row["result"] == "success" and row["seconds"] is not None for row in current)
    comparison = None
    reference = BASELINES.get((scope, env.get("GITHUB_EVENT_NAME")))
    retry_comparison = None
    if reference:
        run, wall, total, prior_repeats = reference
        retry_comparison = dict(run=run, delta=repeats - prior_repeats)
        if complete and attempt == 1:
            comparison = dict(run=run, elapsed_delta=elapsed - wall, runner_delta=runner - total)
    goals = {}
    if first is not None:
        goals["Preflight"] = dict(actual=first, limit=60)
    if complete and scope == "routine":
        goals["Routine"] = dict(actual=elapsed, limit=600)
    if focused and focused["result"] == "success" and focused["seconds"] is not None:
        goals["Focused"] = dict(actual=focused["seconds"], limit=180)
    return dict(scope=scope, url=url, attempt=attempt, head=env["HEAD_SHA"], commit=env["GITHUB_SHA"],
                tree=env["TREE"], package_sha256=env.get("PACKAGE_SHA256") or None, jobs=rows,
                feedback_seconds=first, elapsed_seconds=elapsed, runner_seconds=runner,
                repeated_failures=repeats, retry_comparison=retry_comparison, focused=focused,
                baseline=comparison, goals=goals)


def summary(data):
    lines = [f"## [Pipeline evidence]({data['url']}) · {data['scope']} · attempt {data['attempt']}",
             f"Source `{data['head']}` · tested `{data['commit']}` · tree `{data['tree']}`", ""]
    for key, label in (("feedback_seconds", "Preflight"), ("elapsed_seconds", "Elapsed"),
                       ("runner_seconds", "Runner time")):
        value = data[key]
        lines.append(f"- {label} in seconds — {value if value is not None else 'unavailable'}")
    lines.append(f"- Repeated job failures across attempts — {data['repeated_failures']}")
    if focus := data["focused"]:
        seconds = focus["seconds"] if focus["seconds"] is not None else "unavailable"
        lines.append(f"- Focused `{focus['target']}` — {focus['result']} · seconds {seconds}")
    for name, values in data["goals"].items():
        status = "met" if values["actual"] < values["limit"] else "missed"
        lines.append(f"- {name} {status} the target of under {values['limit']} seconds")
    if retries := data["retry_comparison"]:
        link = data["url"].rsplit("/", 1)[0] + "/" + str(retries["run"])
        lines.append(f"- Against [baseline]({link}) — repeat failures {retries['delta']:+d}")
    if base := data["baseline"]:
        lines.append(f"- Elapsed {base['elapsed_delta']:+d} s, runner {base['runner_delta']:+d} s vs baseline")
    else:
        lines.append("- No comparable complete first attempt for timing")
    if data["package_sha256"]:
        lines.append(f"- Built maryport.tar SHA-256 — `{data['package_sha256']}`")
    lines += ["", "| Check | Attempt | Result | Seconds |", "| --- | --- | --- | --- |"]
    for job in data["jobs"]:
        seconds = job["seconds"] if job["seconds"] is not None else "—"
        lines.append(f"| [{job['name']}]({job['url']}) | {job['attempt']} | {job['result']} | {seconds} |")
    return "\n".join(lines)


if __name__ == "__main__":
    result = report(json.load(sys.stdin), os.environ)
    with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as output:
        print(summary(result), file=output)
    print(json.dumps(result, indent=2))
