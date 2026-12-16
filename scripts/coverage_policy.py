"""Compare two clean Actions checkouts instrumented with the same Rust toolchain."""

from difflib import SequenceMatcher
import json
import sys
from fractions import Fraction
from pathlib import Path

from regression_report import report


TARGET = Fraction(95, 100)
GROUPS = {
    "Interlocking": (
        "src/route_locking.rs", "src/passing_loop.rs",
        "src/handover/route_signals.rs", "src/handover/xo3.rs",
    ),
    "Recovery": (
        "src/handover/session_recovery.rs", "src/maryport_live/session_recovery.rs",
        "src/maryport_checkpoint.rs",
    ),
}
# These files also implement unrelated features. Track each separately so a
# gain in one module cannot hide a regression in another.
SHARED = (
    "src/handover.rs", "src/shunting.rs", "src/maryport_live.rs",
    "src/handover/brake_test.rs", "src/maryport_live/brake_test.rs", "src/accessory_node.rs",
)
LOCKS = "src/route_locking.rs"


def measurements(document, root):
    """Read counts, never the rounded percentages printed by llvm-cov."""
    if document["type"] != "llvm.coverage.json.export":
        raise ValueError("Expected an LLVM coverage export")
    if Path(document["cargo_llvm_cov"]["manifest_path"]) != root / "Cargo.toml":
        raise ValueError("Coverage belongs to another checkout")
    data, = document["data"]
    files = {}
    for item in data["files"]:
        name = str(Path(item["filename"]).relative_to(root))
        if name in files or ".." in Path(name).parts:
            raise ValueError(f"Invalid or duplicate coverage file {name}")
        files[name] = item["summary"]
    if not files:
        raise ValueError("Empty coverage report")
    for metric in ("branches", "lines"):
        for field in ("covered", "count"):
            if sum(entry[metric][field] for entry in files.values()) != data["totals"][metric][field]:
                raise ValueError(f"Inconsistent {metric} totals")
    files["Repository"] = data["totals"]
    return files


def count(files, name, metric):
    if name not in files:
        raise ValueError(f"Missing coverage for {name}")
    entry = files[name][metric]
    hit, total = entry["covered"], entry["count"]
    if type(hit) is not int or type(total) is not int or not 0 <= hit <= total:
        raise ValueError(f"Invalid {metric} counts for {name}")
    if not total and (name != LOCKS or metric != "branches"):
        raise ValueError(f"No {metric} measured for {name}")
    return hit, total


def check_badge(candidate, root):
    """Save the measured badge even when the checked-in copy needs updating."""
    hit, total = count(candidate, "Repository", "lines")
    value = f"{hit / total:.1%}"
    badge = f"""<svg xmlns="http://www.w3.org/2000/svg" width="208" height="26" viewBox="0 0 208 26" role="img" aria-labelledby="title">
  <title id="title">Rust line coverage {value}</title>
  <rect width="208" height="26" rx="5" fill="#112f40"/>
  <path d="M148 0H203Q208 0 208 5V21Q208 26 203 26H148Z" fill="#65dec1"/>
  <g font-family="DejaVu Sans,sans-serif" font-size="12" font-weight="bold" text-anchor="middle">
    <text x="74" y="17.5" fill="white">Rust line coverage</text>
    <text x="178" y="17.5" fill="#112f40">{value}</text>
  </g>
</svg>
"""
    (root / "rust-coverage.svg").write_text(badge, encoding="utf-8")
    source = root / "docs/rust-coverage.svg"
    if not source.is_file() or source.read_text(encoding="utf-8") != badge:
        raise ValueError(f"Rust line coverage is {value}. Copy rust-coverage.svg from the "
                         "coverage artifact to docs/rust-coverage.svg and commit it.")


def compare(base, candidate):
    failures = []
    print("| Scope | Metric | Base | Candidate | Covered / total |")
    print("| --- | --- | ---: | ---: | ---: |")

    def check(label, metric, names, floor=None):
        def score(files):
            values = [count(files, name, metric) for name in names]
            return sum(v[0] for v in values), sum(v[1] for v in values)

        previous, size = score(base)
        hit, total = score(candidate)
        if not size and not total:
            return  # The lock map currently has no conditional branches.
        if not total:
            raise ValueError(f"Lost all {metric} in {label}")
        old = Fraction(previous, size) if size else Fraction(0)
        new = Fraction(hit, total)
        print(f"| {label} | {metric} | {float(old):.3%} | {float(new):.3%} | {hit} / {total} |")
        if new < old:
            failures.append(f"{label} {metric} decreased")
        if floor and new < floor:
            failures.append(f"{label} {metric} below {float(floor):.0%}")

    for metric in ("lines", "branches"):
        check("Repository", metric, ["Repository"])
    for group, paths in GROUPS.items():
        check(group, "branches", paths, TARGET)
        for path in paths:
            check(path, "branches", [path], TARGET)
            check(path, "lines", [path])
    for path in SHARED:
        check(path, "branches", [path])
    if failures:
        raise ValueError("; ".join(failures))


def check_changed_branches(name, before, after, branches):
    """A changed condition can span several lines and appear in multiple binaries."""
    if before == after:
        return
    matcher = SequenceMatcher(None, before.splitlines(), after.splitlines(), autojunk=False)
    changed = {line for op, _, _, start, end in matcher.get_opcodes() if op != "equal"
               for line in range(start + 1, end + 1)}
    if not branches:
        raise ValueError(f"Missing branch locations for {name}")
    outcomes = {}
    for first, column, last, end_column, yes, no, *_ in branches:
        if changed.isdisjoint(range(first, last + 1)):
            continue
        for side, hits in enumerate((yes, no)):
            key = first, column, last, end_column, side
            outcomes[key] = outcomes.get(key, False) or hits > 0
    if outcomes:
        hit, total = sum(outcomes.values()), len(outcomes)
        print(f"| {name} (changed) | branches | — | {hit / total:.3%} | {hit} / {total} |")
        if Fraction(hit, total) < TARGET:
            raise ValueError(f"Changed branches below 95% in {name}")


def evidence(root):
    required = {"src/lib.rs", "src/main.rs", *(str(p.relative_to(root)) for p in (root / "tests").glob("*.rs"))}
    passed = report((root / "coverage-tests.log").read_text(), required)["cases"]
    browser = (root / "scripts/required-browser-tests.txt").read_text().splitlines()
    if not browser or len(browser) != len(set(browser)) or "" in browser:
        raise ValueError("Missing or duplicate browser IDs")
    registry = root / "scripts/behaviours.json"
    return set(passed), set(browser), json.loads(registry.read_text()) if registry.exists() else []


def protect_tests(old, current, changed):
    """The browser job separately checks the required IDs against Playwright XML."""
    old_rust, old_gui, history = old
    rust, gui, records = current
    removed = (old_rust - rust) | (old_gui - gui)
    if removed:
        raise ValueError(f"Lost regression IDs: {sorted(removed)}")
    if not records or records[:len(history)] != history:
        raise ValueError("Regression history must be nonempty and append-only")
    new_cases = (rust - old_rust) | (gui - old_gui)
    requirements = set()
    for index, record in enumerate(records):
        title = record["requirement"].strip()
        if not title or title in requirements:
            raise ValueError("Empty or duplicate regression requirement")
        requirements.add(title)
        cases = {record["accept"], record["reject"]}
        if len(cases) != 2 or not cases <= (rust | gui):
            raise ValueError(f"Missing distinct positive and negative tests for record {index + 1}")
        if record["replay"] not in rust:
            raise ValueError(f"Missing Rust replay for record {index + 1}")
        if index >= len(history):
            if not cases.intersection(new_cases):
                raise ValueError(f"Record {index + 1} needs its own new regression")
            new_cases.difference_update(cases)
    if changed and len(records) == len(history):
        raise ValueError("Runtime changes require a new positive/negative regression record")
    print(f"\nRetained {len(rust)} Rust cases, {len(gui)} browser cases and {len(records)} behaviour records.")


if __name__ == "__main__":
    base = Path(sys.argv[1]).resolve()
    head = Path.cwd()
    changed = Path(sys.argv[2]).read_bytes()
    baseline = measurements(json.loads((base / "coverage.json").read_text()), base)
    export = json.loads((head / "coverage-detail.json").read_text())
    candidate = measurements(export, head)
    compare(baseline, candidate)
    for item in export["data"][0]["files"]:
        path = Path(item["filename"])
        name = str(path.relative_to(head))
        if name in SHARED:
            check_changed_branches(name, (base / name).read_text(), path.read_text(), item["branches"])
    protect_tests(evidence(base), evidence(head), changed)
    check_badge(candidate, head)
