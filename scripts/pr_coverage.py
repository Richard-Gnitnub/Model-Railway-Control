"""Use only measured line counts from the verified PR that produced this tree."""

import hashlib
from io import BytesIO
import json
import os
from pathlib import Path
import re
import subprocess
from zipfile import ZipFile

from coverage_badges import render


def github(path):
    # Keep binary artifacts off the terminal and never extract their contents.
    command = ["gh", "api", f"repos/{os.environ['GITHUB_REPOSITORY']}/{path}"]
    if path.endswith("/zip") and "--allow-escape-sequences" in subprocess.check_output(
            ["gh", "api", "--help"], text=True):
        command.append("--allow-escape-sequences")
    return subprocess.check_output(command)


def measured_pr(repository, sha, tree, fetch=github):
    def get(path):
        return json.loads(fetch(path))

    pulls = [p for p in get(f"commits/{sha}/pulls") if p["merged_at"]
             and p["merge_commit_sha"] == sha and p["base"]["ref"] == "main"]
    if len(pulls) != 1:
        raise ValueError("Expected one merged PR for the current main commit")
    pr = pulls[0]
    base, head = pr["base"]["sha"], pr["head"]["sha"]
    query = f"event=pull_request&head_sha={head}&status=success"
    runs = get("actions/workflows/bootstrap.yml/runs?" + query)["workflow_runs"]
    for run in sorted(runs, key=lambda r: r["id"], reverse=True):
        if (run["event"] != "pull_request" or run["head_sha"] != head
                or run["conclusion"] != "success" or run["updated_at"] > pr["merged_at"]):
            continue
        run_id = run["id"]
        artifacts = get(f"actions/runs/{run_id}/artifacts")["artifacts"]
        for artifact in artifacts:
            match = re.fullmatch(r"badges-([0-9a-f]{40})", artifact["name"])
            if not match or artifact["expired"]:
                continue
            # GitHub creates different commits for PR checks and the final merge.
            # Match the source tree and both tested parents before using any counts.
            tested = match.group(1)
            commit = get(f"git/commits/{tested}")
            if (commit["tree"]["sha"] != tree
                    or [p["sha"] for p in commit["parents"]] != [base, head]):
                continue
            if not 0 < artifact["size_in_bytes"] <= 65536:
                raise ValueError("Invalid PR badge artifact size")
            data = fetch(f"actions/artifacts/{artifact['id']}/zip")
            if "sha256:" + hashlib.sha256(data).hexdigest() != artifact["digest"]:
                raise ValueError("PR badge artifact digest mismatch")
            with ZipFile(BytesIO(data)) as archive:
                if archive.getinfo("summary.json").file_size > 4096:
                    raise ValueError("Oversized PR measurements")
                result = json.loads(archive.read("summary.json"))
            if (result["sha"] != tested or result["repository"] != repository
                    or result["run_id"] != run_id or result["run_attempt"] != run["run_attempt"]):
                raise ValueError("PR measurements belong to a different run")
            return {"number": pr["number"], "sha": tested, "run_id": run_id,
                    "run_attempt": run["run_attempt"], "lines": result["lines"]}
    raise ValueError("No successful PR badge measurement matches this merge tree")


if __name__ == "__main__":
    tree = subprocess.check_output(["git", "rev-parse", "HEAD^{tree}"], text=True).strip()
    source = measured_pr(os.environ["GITHUB_REPOSITORY"], os.environ["GITHUB_SHA"], tree)
    print(render(os.environ, Path("target/badges"), source), end="")
