"""Fail a partial Rust run even if the selected test targets exited successfully."""

import json
import os
from pathlib import Path
import re
import sys
from xml.etree import ElementTree


EXTENDED = {"qualification_generated_conflicts", "qualification_eight_hour_endurance"}


def report(log, required):
    suites = {}
    deferred = []
    current = None
    for line in log.splitlines():
        start = re.match(r"\s*Running (?:unittests )?(\S+\.rs) \(", line)
        if start:
            current = start[1]
        if line.startswith("test ") and " ... ignored" in line:
            deferred.append(line.split()[1])
        if not current or not line.startswith("test result:"):
            continue
        result = re.match(
            r"test result: ok\. (\d+) passed; 0 failed; (\d+) ignored; 0 measured; 0 filtered out",
            line,
        )
        if not result:
            raise ValueError(f"Partial or unsuccessful test target {current}: {line}")
        if current in suites:
            raise ValueError(f"Duplicate test target: {current}")
        suites[current] = {"passed": int(result[1]), "ignored": int(result[2])}
        current = None

    missing = sorted(name for name in required if not suites.get(name, {}).get("passed"))
    if missing:
        raise ValueError(f"Missing or empty test targets: {missing}")
    if sorted(deferred) != sorted(EXTENDED) or sum(s["ignored"] for s in suites.values()) != len(EXTENDED):
        raise ValueError(f"Unexpected test deferral: {deferred}")
    return {"suites": suites, "deferred": deferred, "passed": sum(s["passed"] for s in suites.values())}


def browser_count(xml):
    cases = ElementTree.fromstring(xml).findall(".//testcase")
    if not cases or any(case.find(tag) is not None for case in cases for tag in ("skipped", "failure", "error")):
        raise ValueError("Empty, skipped or failed browser tests")
    return len(cases)


if __name__ == "__main__":
    path = Path(sys.argv[1])
    if path.suffix == ".xml":
        print(f"Browser tests passed: {browser_count(path.read_bytes())}")
        sys.exit(0)
    required = {"src/lib.rs", "src/main.rs", *(str(file) for file in Path("tests").glob("*.rs"))}
    results = report(path.read_text(), required)
    results["commit"] = os.environ["GITHUB_SHA"]
    path.with_suffix(".json").write_text(json.dumps(results, indent=2) + "\n")
    with open(os.environ["GITHUB_STEP_SUMMARY"], "a") as summary:
        print(f"Rust tests passed: {results['passed']} across {len(results['suites'])} targets.", file=summary)
        print("Extended profile runs both deferred qualification tests.", file=summary)
