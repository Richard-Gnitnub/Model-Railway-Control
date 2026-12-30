"""Summarise Actions job timings. This report never grants merge or release approval."""

from collections import Counter
from datetime import datetime
import json
import os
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


def report(pages, env):
    scope = env["SCOPE"]
    attempt = int(env["GITHUB_RUN_ATTEMPT"])
    url = f"https://github.com/{env['GITHUB_REPOSITORY']}/actions/runs/{env['GITHUB_RUN_ID']}"
    required = ["Preflight", "Rust and offline regression", "Dependency audit",
                "Instrumented Rust coverage", "Browser GUI checks", "Bootstrap checks"]
    if scope == "development":
        required = ["Development checks"]
    elif env.get("GITHUB_EVENT_NAME") == "push" and env.get("GITHUB_REF") == "refs/heads/main":
        required += ["Publish coverage badges", "Verified simulator for review"]

    rows, starts, ends, feedback = [], [], [], []
    failures = Counter()
    for page in pages:
        for job in page["jobs"]:
            name = job["name"]
            if name not in required:
                continue
            result = outcome(job)
            start, end = time(job.get("started_at")), time(job.get("completed_at"))
            duration = int((end - start).total_seconds()) if start and end else None
            rows.append(dict(name=name, result=result, attempt=job["run_attempt"],
                             seconds=duration, url=f"{url}/job/{job['id']}"))
            if job.get("conclusion") in ("failure", "timed_out"):
                failures[name] += 1
            if job["run_attempt"] != attempt or duration is None or result == "skipped":
                continue
            starts.append(start)
            ends.append(end)
            if name == "Preflight":
                feedback.append(end)
            if name == "Development checks":
                for step in job["steps"]:
                    if step["name"] == "Preflight" and step.get("completed_at"):
                        feedback.append(time(step["completed_at"]))

    for name in required:
        if not any(row["name"] == name for row in rows):
            rows.append(dict(name=name, result="missing", attempt=attempt, seconds=None, url=url))
    rows.sort(key=lambda row: (row["attempt"], row["name"]))
    runner = sum(row["seconds"] for row in rows if row["attempt"] == attempt
                 and row["seconds"] is not None and row["result"] != "skipped")
    return dict(scope=scope, url=url, attempt=attempt, head=env["HEAD_SHA"], commit=env["GITHUB_SHA"],
                package_sha256=env.get("PACKAGE_SHA256") or None, jobs=rows,
                feedback_seconds=int((min(feedback) - min(starts)).total_seconds()) if feedback else None,
                elapsed_seconds=int((max(ends) - min(starts)).total_seconds()) if starts else None,
                runner_seconds=runner if starts else None,
                repeated_failures=sum(count - 1 for count in failures.values()))


def summary(data):
    lines = [f"## [Pipeline evidence]({data['url']}) · {data['scope']} · attempt {data['attempt']}",
             f"Source `{data['head']}` · tested `{data['commit']}`", ""]
    for key, label in (("feedback_seconds", "Preflight"), ("elapsed_seconds", "Elapsed"),
                       ("runner_seconds", "Runner time")):
        value = data[key]
        lines.append(f"- {label} in seconds — {value if value is not None else 'unavailable'}")
    lines.append(f"- Repeated job failures across attempts — {data['repeated_failures']}")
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
