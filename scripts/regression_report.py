"""Reject partial Rust or browser runs even when the selected tests pass."""

import json
import os
from pathlib import Path
import re
import struct
import sys
import zlib
from xml.etree import ElementTree


EXTENDED = {"qualification_generated_conflicts", "qualification_eight_hour_endurance"}


def report(log, required):
    suites = {}
    deferred = []
    passed = set()
    cases = set()
    current = None
    for line in log.splitlines():
        start = re.match(r"\s*Running (?:unittests )?(\S+\.rs) \(", line)
        if start:
            current = start[1]
            cases = set()
        case = re.fullmatch(r"test (\S+) \.\.\. ok", line)
        if current and case:
            cases.add(f"{current} | {case[1]}")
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
        if len(cases) != int(result[1]):
            raise ValueError(f"Missing or duplicate passing case in {current}")
        passed.update(cases)
        if current in suites:
            raise ValueError(f"Duplicate test target: {current}")
        suites[current] = {"passed": int(result[1]), "ignored": int(result[2])}
        current = None

    missing = sorted(name for name in required if not suites.get(name, {}).get("passed"))
    if missing:
        raise ValueError(f"Missing or empty test targets: {missing}")
    if sorted(deferred) != sorted(EXTENDED) or sum(s["ignored"] for s in suites.values()) != len(EXTENDED):
        raise ValueError(f"Unexpected test deferral: {deferred}")
    return {"suites": suites, "deferred": deferred, "cases": sorted(passed), "passed": len(passed)}


def browser_ids(xml, required):
    cases = ElementTree.fromstring(xml).findall(".//testcase")
    if not cases or any(case.find(tag) is not None for case in cases for tag in ("skipped", "failure", "error")):
        raise ValueError("Empty, skipped or failed browser tests")
    if not required:
        raise ValueError("Empty browser regression list")
    executed = {f"{case.get('classname')} | {case.get('name')}" for case in cases}
    if len(executed) != len(cases):
        raise ValueError("Duplicate browser test ID")
    missing = sorted(required - executed)
    if missing:
        raise ValueError(f"Missing browser tests: {missing}")
    return executed


def browser_count(xml, required):
    return len(browser_ids(xml, required))


def check_capture(path, expected):
    """Check the frame and chunk integrity of the Chromium screenshot."""
    image = path.read_bytes()
    if not image.startswith(b"\x89PNG\r\n\x1a\n"):
        raise ValueError(f"Not a PNG capture: {path}")
    pos = 8
    has_pixels = False
    while pos + 12 <= len(image):
        size, kind = struct.unpack_from(">I4s", image, pos)
        end = pos + 8 + size
        if end + 4 > len(image) or zlib.crc32(image[pos + 4:end]) != struct.unpack_from(">I", image, end)[0]:
            raise ValueError(f"Damaged PNG chunk in {path}")
        if pos == 8:
            if kind != b"IHDR" or size != 13 or struct.unpack_from(">II", image, pos + 8) != expected:
                raise ValueError(f"Wrong TV dimensions in {path}")
        pos = end + 4
        if kind == b"IDAT" and size:
            has_pixels = True
        if kind == b"IEND":
            if has_pixels and not size and pos == len(image):
                return
            break
    raise ValueError(f"Incomplete PNG capture: {path}")


def require_displays(directory):
    """Retain both TV sizes for each protected XO3 browser scenario."""
    for stage in ("hold", "restart", "jam", "conflict", "loss", "braking-restart"):
        for size, expected in (("1080p", (1920, 1080)), ("4k", (3840, 2160))):
            path = directory / f"r13-xo3-{stage}-{size}.png"
            check_capture(path, expected)


if __name__ == "__main__":
    path = Path(sys.argv[1])
    if path.suffix == ".xml":
        manifest = Path(__file__).with_name("required-browser-tests.txt")
        required = set(manifest.read_text(encoding="utf-8").splitlines())
        require_displays(path.parent / "displays")
        passed = browser_ids(path.read_bytes(), required)
        path.with_suffix(".json").write_text(json.dumps(sorted(passed)) + "\n")
        print(f"Browser tests passed: {len(passed)}")
        sys.exit(0)
    required = {"src/lib.rs", "src/main.rs", *(str(file) for file in Path("tests").glob("*.rs"))}
    results = report(path.read_text(), required)
    results["commit"] = os.environ["GITHUB_SHA"]
    path.with_suffix(".json").write_text(json.dumps(results, indent=2) + "\n")
    with open(os.environ["GITHUB_STEP_SUMMARY"], "a") as summary:
        print(f"Rust tests passed: {results['passed']} across {len(results['suites'])} targets.", file=summary)
        print("Extended profile runs both deferred qualification tests.", file=summary)
