"""Compare two clean Actions checkouts instrumented with the same Rust toolchain."""

from difflib import SequenceMatcher
import json
import os
import sys
from fractions import Fraction
from pathlib import Path

from regression_report import report


TARGET = Fraction(95, 100)
STUDY_D_INTERLOCKING = ("src/shunting/approach.rs", "src/handover/running.rs")
GROUPS = {
    "Interlocking": (
        "src/route_locking.rs", "src/passing_loop.rs",
        "src/handover/route_signals.rs", "src/handover/xo3.rs",
        *STUDY_D_INTERLOCKING,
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


def export_rust_lines(candidate, output):
    """Pass exact candidate counts to the common badge renderer."""
    hit, total = count(candidate, "Repository", "lines")
    with output.open("a", encoding="utf-8") as stream:
        print("rust=" + json.dumps({"covered": hit, "total": total}), file=stream)


def compare(base, candidate, base_root=None):
    # A missing measurement alone never establishes that a file is new.
    # Check the independently archived base, including on the first main push.
    introduced = set()
    if base_root is not None:
        if not (base_root / "Cargo.toml").is_file():
            raise ValueError("Missing base checkout")
        for name in STUDY_D_INTERLOCKING:
            if name not in base:
                try:
                    (base_root / name).lstat()
                except FileNotFoundError:
                    introduced.add(name)

    failures = []
    print("| Scope | Metric | Base | Candidate | Covered / total |")
    print("| --- | --- | ---: | ---: | ---: |")

    def check(label, metric, names, floor=None):
        def score(files, paths):
            values = [count(files, name, metric) for name in paths]
            return sum(v[0] for v in values), sum(v[1] for v in values)

        previous, size = score(base, (name for name in names if name not in introduced))
        hit, total = score(candidate, names)
        if not size and not total:
            return  # The lock map currently has no conditional branches.
        if not total:
            raise ValueError(f"Lost all {metric} in {label}")
        old = Fraction(previous, size) if size else Fraction(0)
        new = Fraction(hit, total)
        prior = f"{float(old):.3%}" if size else "—"
        print(f"| {label} | {metric} | {prior} | {float(new):.3%} | {hit} / {total} |")
        if new < old:
            failures.append(f"{label} {metric} decreased")
        if floor and new < floor:
            failures.append(f"{label} {metric} below {float(floor):.0%}")

    for metric in ("lines", "branches"):
        check("Repository", metric, ["Repository"])
    for group, paths in GROUPS.items():
        # Strong new files must not conceal a loss across the original group.
        if introduced.intersection(paths):
            existing = [path for path in paths if path not in introduced]
            check(group + " (existing)", "branches", existing, TARGET)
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
    compare(baseline, candidate, base)
    for item in export["data"][0]["files"]:
        path = Path(item["filename"])
        name = str(path.relative_to(head))
        if name in SHARED:
            check_changed_branches(name, (base / name).read_text(), path.read_text(), item["branches"])
    protect_tests(evidence(base), evidence(head), changed)
    export_rust_lines(candidate, Path(os.environ["GITHUB_OUTPUT"]))
