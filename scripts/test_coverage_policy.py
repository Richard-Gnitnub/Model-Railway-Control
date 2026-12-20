"""Independent controls for the required Actions coverage gate."""

from contextlib import redirect_stdout
from fractions import Fraction
from io import StringIO
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

from coverage_policy import (
    GROUPS, LOCKS, SHARED, TARGET, check_changed_branches, compare,
    export_rust_lines, measurements, protect_tests,
)

STUDY_D = ("src/shunting/approach.rs", "src/handover/running.rs")


def summary(covered=95, count=100):
    return {"branches": {"covered": covered, "count": count}, "lines": {"covered": 100, "count": 100}}


def results():
    names = [name for group in GROUPS.values() for name in group]
    files = {name: summary() for name in [*names, *SHARED, "Repository"]}
    files[LOCKS] = summary(0, 0)
    return files


class CoveragePolicy(unittest.TestCase):
    def setUp(self):
        output = redirect_stdout(StringIO())
        output.__enter__()
        self.addCleanup(output.__exit__, None, None, None)

    def test_approved_scope_and_target_cannot_disappear(self):
        self.assertGreaterEqual(TARGET, Fraction(95, 100))
        self.assertTrue({
            "src/route_locking.rs", "src/passing_loop.rs",
            "src/handover/route_signals.rs", "src/handover/xo3.rs",
            *STUDY_D,
        }.issubset(GROUPS["Interlocking"]))
        self.assertTrue({
            "src/handover/session_recovery.rs", "src/maryport_live/session_recovery.rs",
            "src/maryport_checkpoint.rs",
        }.issubset(GROUPS["Recovery"]))
        self.assertTrue({
            "src/handover.rs", "src/shunting.rs", "src/maryport_live.rs",
            "src/accessory_node.rs", "src/handover/brake_test.rs", "src/maryport_live/brake_test.rs",
        }.issubset(SHARED))

    def test_exact_threshold_and_improvements_pass(self):
        before = results()
        before["src/handover/xo3.rs"] = summary(76)
        compare(before, results())

    def test_new_interlocking_files_require_full_measurements_and_branch_floor(self):
        before = {k: v for k, v in results().items() if k not in STUDY_D}
        with TemporaryDirectory() as directory:
            root = Path(directory)
            with self.assertRaisesRegex(ValueError, "Missing base checkout"):
                compare(before, results(), root)
            (root / "Cargo.toml").touch()
            compare(before, results(), root)  # Both measured at exactly 95%.
            legacy_missing = before.copy()
            del legacy_missing["src/handover/route_signals.rs"]
            with self.assertRaisesRegex(ValueError, "Missing coverage for src/handover/route_signals.rs"):
                compare(legacy_missing, results(), root)
            for name in STUDY_D:
                with self.subTest(name=name):
                    missing = results()
                    del missing[name]
                    with self.assertRaisesRegex(ValueError, f"Missing coverage for {name}"):
                        compare(before, missing, root)
                    for metric in ("lines", "branches"):
                        empty = results()
                        empty[name][metric] = dict(covered=0, count=0)
                        with self.assertRaisesRegex(ValueError, f"No {metric} measured for {name}"):
                            compare(before, empty, root)
                    low = results()
                    low[name] = summary(94999, 100000)
                    low["src/passing_loop.rs"] = summary(100)
                    with self.assertRaisesRegex(ValueError, f"{name} branches below 95%"):
                        compare(before, low, root)

    def test_existing_interlocking_source_requires_baseline_and_non_decrease(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "Cargo.toml").touch()
            for name in STUDY_D:
                (root / name).parent.mkdir(parents=True, exist_ok=True)
                (root / name).touch()
            for name in STUDY_D:
                before = results()
                del before[name]
                with self.assertRaisesRegex(ValueError, f"Missing coverage for {name}"):
                    compare(before, results(), root)
                for metric in ("lines", "branches"):
                    before, after = results(), results()
                    before[name][metric] = dict(covered=99, count=100)
                    after[name][metric] = dict(covered=98, count=100)
                    after["src/passing_loop.rs"] = summary(100)
                    with self.assertRaisesRegex(ValueError, f"{name} {metric} decreased"):
                        compare(before, after, root)

    def test_both_original_and_expanded_interlocking_groups_must_hold(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "Cargo.toml").touch()
            before = {k: v for k, v in results().items() if k not in STUDY_D}
            before["src/passing_loop.rs"] = summary(100)
            after = results()
            after["src/passing_loop.rs"] = summary(100)
            with self.assertRaisesRegex(ValueError, "Interlocking branches decreased"):
                compare(before, after, root)
            # The 100% file shrinks. New branches mask a drop across the old
            # group even though each individual file maintained its percentage.
            after["src/passing_loop.rs"] = summary(1, 1)
            for name in STUDY_D:
                after[name] = summary(100)
            with self.assertRaisesRegex(ValueError, r"Interlocking \(existing\) branches decreased"):
                compare(before, after, root)

    def test_readme_badge_uses_candidate_lines_and_rejects_missing_or_stale_copies(self):
        candidate = results()
        candidate["Repository"]["lines"] = dict(covered=2, count=3)
        with TemporaryDirectory() as directory:
            output = Path(directory) / "step-output"
            output.write_text("other=preserved\n")
            export_rust_lines(candidate, output)
            other, line = output.read_text().splitlines()
            self.assertEqual(other, "other=preserved")
            self.assertTrue(line.startswith("rust="))
            self.assertEqual(json.loads(line[5:]), {"covered": 2, "total": 3})
            # Missing or corrupt measurements cannot fall back to a previous SVG.
            (Path(directory) / "rust-coverage.svg").write_text("<svg>99.9%</svg>")
            for broken in ({}, {"Repository": summary() | {"lines": dict(covered=4, count=3)}}):
                with self.assertRaises(ValueError):
                    export_rust_lines(broken, output)
            self.assertEqual(output.read_text().splitlines(), [other, line])

    def test_neither_group_can_mask_an_individual_failure(self):
        for names in GROUPS.values():
            for name in names:
                with self.subTest(name=name):
                    old = results()
                    old[name] = summary(92)
                    new = results()
                    new[name] = summary(94999, 100000)
                    new[names[-1] if name != names[-1] else names[0]] = summary(100)
                    with self.assertRaisesRegex(ValueError, "below 95%"):
                        compare(old, new)

    def test_reject_loss_even_above_floor_or_hidden_by_rounding(self):
        for name in ("Repository", "src/handover/xo3.rs", "src/shunting.rs"):
            metrics = ("branches", "lines") if name == "Repository" else ("branches",)
            for metric in metrics:
                old, new = results(), results()
                old[name][metric] = dict(covered=99999, count=100000)
                new[name][metric] = dict(covered=99998, count=100000)
                with self.assertRaisesRegex(ValueError, "decreased"):
                    compare(old, new)

    def test_new_shared_guard_requires_both_outcomes_even_on_a_continuation_line(self):
        before = "if online\n    && stopped"
        after = "if online\n    && proved"
        positive = [1, 4, 2, 14, 4, 0]
        negative = [1, 4, 2, 14, 0, 1]
        check_changed_branches("live", before, after, [positive, negative])
        check_changed_branches("live", before, before, [positive])
        for incomplete in ([], [positive], [negative], [positive, positive]):
            with self.assertRaises(ValueError):
                check_changed_branches("live", before, after, incomplete)

    def test_missing_empty_and_corrupt_files_fail(self):
        for replacement in (None, summary(0, 0), summary(101), summary(-1), summary(True)):
            new = results()
            name = "src/maryport_checkpoint.rs"
            if replacement is None:
                del new[name]
            else:
                new[name] = replacement
            with self.assertRaises(ValueError):
                compare(results(), new)

    def test_reject_wrong_checkout_duplicate_and_inconsistent_report(self):
        root = Path("/runner")
        file = {"filename": "/runner/src/lib.rs", "summary": summary()}
        data = {"files": [file], "totals": summary()}
        doc = {"type": "llvm.coverage.json.export", "data": [data],
               "cargo_llvm_cov": {"manifest_path": "/runner/Cargo.toml"}}
        self.assertIn("src/lib.rs", measurements(doc, root))
        with self.assertRaises(ValueError):
            measurements(doc, Path("/other"))
        data["files"].append(file)
        with self.assertRaises(ValueError):
            measurements(doc, root)
        data["files"].pop()
        data["totals"] = summary(99)
        with self.assertRaises(ValueError):
            measurements(doc, root)

    def test_reject_missing_positive_negative_or_replay_and_deleted_history(self):
        old = ({"replay", "accepted"}, {"4K"}, [])
        pair = dict(requirement="Stale proof", accept="accepted", reject="rejected", replay="replay")
        new = (old[0] | {"rejected"}, old[1], [pair])
        protect_tests(old, new, True)
        protect_tests(new, new, False)
        with self.assertRaises(ValueError):
            protect_tests(new, new, True)
        for damage in (dict(accept="absent"), dict(reject="accepted"), dict(replay="absent")):
            with self.assertRaises(ValueError):
                protect_tests(old, (new[0], new[1], [pair | damage]), True)
        for broken in ((new[0], {"HD"}, [pair]), (new[0], new[1], []),
                       ({"other", "accepted", "rejected"}, new[1], [pair])):
            with self.assertRaises(ValueError):
                protect_tests(new, broken, False)
        for duplicate in (pair, pair | dict(requirement="Unrelated change")):
            with self.assertRaises(ValueError):
                protect_tests(old, (new[0], new[1], [pair, duplicate]), True)


if __name__ == "__main__":
    unittest.main()
