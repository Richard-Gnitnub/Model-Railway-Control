"""Render measured coverage badges and record the runs behind them."""

import json
import os
from pathlib import Path
import re


# Display name, label width and fill. Colours distinguish languages, not thresholds.
LANGUAGES = {
    "rust": ("Rust", 148, "#65dec1"),
    "javascript": ("JavaScript", 190, "#ffcd70"),
    "css": ("CSS", 140, "#9bc8ff"),
}


def line_counts(data):
    if not isinstance(data, dict) or data.keys() != {"covered", "total"}:
        raise ValueError("Expected covered and total line counts")
    hit, total = data["covered"], data["total"]
    if type(hit) is not int or type(total) is not int or total <= 0 or not 0 <= hit <= total:
        raise ValueError("Invalid line counts")
    return data


def pull_request_counts(source):
    ids = ("number", "run_id", "run_attempt")
    if (not isinstance(source, dict) or source.keys() != {*ids, "sha", "lines"}
            or not isinstance(source["sha"], str)
            or not re.fullmatch(r"[0-9a-f]{40}", source["sha"])
            or any(type(source[key]) is not int or source[key] <= 0 for key in ids)):
        raise ValueError("Invalid pull request provenance")
    lines = source["lines"]
    if not isinstance(lines, dict) or lines.keys() != LANGUAGES.keys():
        raise ValueError("Expected one count for each language")
    return {key: line_counts(lines[key]) for key in LANGUAGES}


def svg(label, width, fill, value):
    return f"""<svg xmlns="http://www.w3.org/2000/svg" width="{width+60}" height="26" viewBox="0 0 {width+60} 26" role="img" aria-labelledby="title">
  <title id="title">{label} line coverage {value}</title>
  <rect width="{width+60}" height="26" rx="5" fill="#112f40"/>
  <path d="M{width} 0h55q5 0 5 5v16q0 5 -5 5h-55Z" fill="{fill}"/>
  <g font-family="DejaVu Sans,sans-serif" font-size="12" font-weight="bold" text-anchor="middle">
    <text x="{width//2}" y="17.5" fill="white">{label} line coverage</text>
    <text x="{width+30}" y="17.5" fill="#112f40">{value}</text>
  </g>
</svg>
"""


def render(env, directory, source=None):
    """Validate all inputs before creating any publishable files."""
    repo, sha = env["GITHUB_REPOSITORY"], env["GITHUB_SHA"]
    run, attempt = env["GITHUB_RUN_ID"], env["GITHUB_RUN_ATTEMPT"]
    if not (re.fullmatch(r"[\w-]+/[\w-][\w.-]*", repo, re.ASCII)
            and re.fullmatch(r"[0-9a-f]{40}", sha)
            and all(re.fullmatch(r"[1-9][0-9]*", n) for n in (run, attempt))):
        raise ValueError("Invalid Actions provenance")
    counts = {key: line_counts(json.loads(env[key.upper()])) for key in LANGUAGES}
    summary = {"repository": repo, "sha": sha, "run_id": int(run),
               "run_attempt": int(attempt)}
    url = f"https://github.com/{repo}"
    readme = ["# Maryport line coverage", ""]
    verification = (f"[Commit `{sha}`]({url}/commit/{sha}) · "
                    f"[Run {run}, attempt {attempt}]({url}/actions/runs/{run}/attempts/{attempt})")
    if source is not None:
        summary["post_merge_lines"] = counts
        counts = pull_request_counts(source)
        summary["pull_request"] = {k: source[k] for k in ("number", "sha", "run_id", "run_attempt")}
        number, pr_run, pr_attempt = source["number"], source["run_id"], source["run_attempt"]
        readme.extend([
            f"Measured for [PR #{number}]({url}/pull/{number}) at `{source['sha']}` · "
            f"[Run {pr_run}, attempt {pr_attempt}]({url}/actions/runs/{pr_run}/attempts/{pr_attempt})", "",
            f"Verified on `main` · {verification}", "",
        ])
    else:
        readme.extend([verification, ""])
    summary["lines"] = counts
    readme.extend([
        "| Language | Covered lines | Total lines | Coverage |",
        "| --- | ---: | ---: | ---: |",
    ])
    directory.mkdir(parents=True)
    for key, (label, width, fill) in LANGUAGES.items():
        hit, total = counts[key]["covered"], counts[key]["total"]
        value = f"{hit / total:.1%}"
        (directory / f"{key}.svg").write_text(svg(label, width, fill, value), encoding="utf-8")
        readme.append(f"| {label} | {hit:,} | {total:,} | {value} |")
    if source is not None:
        readme.extend(["", "The table and badges show the PR results. "
                       "See `post_merge_lines` in `summary.json` for the separate main measurements."])
    readme.extend(["", "LLVM measures Rust lines exercised by tests. Monocart reports JavaScript "
                   "execution and CSS rule usage in Chromium. A used rule can still render incorrectly.", ""])
    markdown = "\n".join(readme)
    (directory / "README.md").write_text(markdown, encoding="utf-8")
    (directory / "summary.json").write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
    return markdown


if __name__ == "__main__":
    print(render(os.environ, Path("target/badges")), end="")
