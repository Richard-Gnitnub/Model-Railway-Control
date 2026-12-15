"""Compare two clean Actions checkouts instrumented with the same Rust toolchain."""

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
    for index, record in enumerate(records):
        cases = {record["accept"], record["reject"]}
        if not record["requirement"].strip() or len(cases) != 2 or not cases <= (rust | gui):
            raise ValueError(f"Missing distinct positive and negative tests for record {index + 1}")
        if record["replay"] not in rust:
            raise ValueError(f"Missing Rust replay for record {index + 1}")
        if index >= len(history) and not cases.intersection(new_cases):
            raise ValueError(f"Record {index + 1} needs a new regression")
    if changed and len(records) == len(history):
        raise ValueError("Runtime changes require a new positive/negative regression record")
    print(f"\nRetained {len(rust)} Rust cases, {len(gui)} browser cases and {len(records)} behaviour records.")


if __name__ == "__main__":
    base = Path(sys.argv[1]).resolve()
    head = Path.cwd()
    changed = Path(sys.argv[2]).read_bytes()
    compare(*(measurements(json.loads((root / "coverage.json").read_text()), root) for root in (base, head)))
    protect_tests(evidence(base), evidence(head), changed)
