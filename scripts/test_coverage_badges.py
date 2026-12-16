"""Independent controls for the measured badge bundle."""

import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
import xml.etree.ElementTree as ET

from coverage_badges import render


class CoverageBadges(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.output = Path(tmp.name) / "badges"
        self.env = {
            "GITHUB_REPOSITORY": "example/Maryport", "GITHUB_SHA": "ab" * 20,
            "GITHUB_RUN_ID": "4321", "GITHUB_RUN_ATTEMPT": "2",
            "RUST": '{"covered": 2, "total": 3}',
            "JAVASCRIPT": '{"covered": 7, "total": 12}',
            "CSS": '{"covered": 0, "total": 8}',
        }
        self.pr = {
            "number": 69, "sha": "cd" * 20, "run_id": 123, "run_attempt": 1,
            "lines": {
                "rust": {"covered": 3, "total": 4},
                "javascript": {"covered": 2, "total": 9},
                "css": {"covered": 9, "total": 9},
            },
        }

    def test_distinct_counts_and_run_provenance(self):
        markdown = render(self.env, self.output)
        self.assertEqual({p.name for p in self.output.iterdir()},
                         {"rust.svg", "javascript.svg", "css.svg", "README.md", "summary.json"})
        self.assertEqual(markdown, (self.output / "README.md").read_text())
        self.assertIn("https://github.com/example/Maryport/commit/" + "ab" * 20, markdown)
        self.assertIn("https://github.com/example/Maryport/actions/runs/4321/attempts/2", markdown)
        data = json.loads((self.output / "summary.json").read_text())
        self.assertEqual((data["sha"], data["run_id"], data["run_attempt"]), ("ab" * 20, 4321, 2))
        self.assertNotIn("pull_request", data)
        self.assertNotIn("post_merge_lines", data)
        for label, value in (("Rust", "66.7%"), ("JavaScript", "58.3%"), ("CSS", "0.0%")):
            lines = data["lines"][label.lower()]
            self.assertEqual(lines, json.loads(self.env[label.upper()]))
            self.assertIn(f"| {label} | {lines['covered']} | {lines['total']} | {value} |", markdown)
            root = ET.parse(self.output / f"{label.lower()}.svg").getroot()
            ns = "{http://www.w3.org/2000/svg}"
            self.assertEqual(root.findtext(ns + "title"), f"{label} line coverage {value}")
            self.assertEqual([node.text for node in root.iter(ns + "text")],
                             [f"{label} line coverage", value])

    def test_merged_badges_use_pr_lines_even_when_push_measurements_differ(self):
        markdown = render(self.env, self.output, self.pr)
        data = json.loads((self.output / "summary.json").read_text())
        self.assertEqual(data["lines"], self.pr["lines"])
        self.assertEqual(data["pull_request"], {
            "number": 69, "sha": "cd" * 20, "run_id": 123, "run_attempt": 1,
        })
        self.assertEqual((data["sha"], data["run_id"], data["run_attempt"]), ("ab" * 20, 4321, 2))
        for path in ("pull/69", "actions/runs/123/attempts/1", "commit/" + "ab" * 20,
                     "actions/runs/4321/attempts/2"):
            self.assertIn(f"(https://github.com/example/Maryport/{path})", markdown)
        for label, value in (("Rust", "75.0%"), ("JavaScript", "22.2%"), ("CSS", "100.0%")):
            key = label.lower()
            self.assertEqual(data["post_merge_lines"][key], json.loads(self.env[label.upper()]))
            lines = self.pr["lines"][key]
            self.assertIn(f"| {label} | {lines['covered']} | {lines['total']} | {value} |", markdown)
            badge = ET.parse(self.output / f"{key}.svg")
            self.assertEqual([t.text for t in badge.iter("{http://www.w3.org/2000/svg}text")],
                             [f"{label} line coverage", value])

    def test_invalid_pr_evidence_never_falls_back_to_push_counts(self):
        lines = self.pr["lines"]
        for broken in ([], {}, self.pr | {"title": "private"}, self.pr | {"number": True},
                       self.pr | {"sha": "AB" * 20}, self.pr | {"sha": None},
                       self.pr | {"run_id": "123"}, self.pr | {"run_attempt": 0},
                       self.pr | {"lines": {"rust": lines["rust"]}},
                       self.pr | {"lines": lines | {"extra": lines["rust"]}},
                       self.pr | {"lines": lines | {"css": {"covered": 10, "total": 9}}},
                       self.pr | {"lines": lines | {"rust": lines["rust"] | {"url": "private"}}}):
            with self.subTest(source=broken), self.assertRaises(ValueError):
                render(self.env, self.output, broken)
            self.assertFalse(self.output.exists())
        with self.assertRaises(ValueError):
            render(self.env | {"RUST": "{}"}, self.output, self.pr)
        self.assertFalse(self.output.exists())

    def test_missing_or_corrupt_inputs_never_publish_a_partial_set(self):
        for key in self.env:
            env = self.env.copy()
            del env[key]
            with self.subTest(missing=key), self.assertRaises(KeyError):
                render(env, self.output)
            self.assertFalse(self.output.exists())
        for bad in ("", "[]", '{"covered": 2}', '{"covered": true, "total": 1}',
                    '{"covered": 5, "total": 4}', '{"covered": 0, "total": 0}',
                    '{"covered": -1, "total": 8}', '{"covered": 2.5, "total": 8}'):
            with self.subTest(counts=bad), self.assertRaises(ValueError):
                render(self.env | {"CSS": bad}, self.output)
            self.assertFalse(self.output.exists())
        for key, value in (("GITHUB_RUN_ID", "4321\nurl"), ("GITHUB_RUN_ATTEMPT", "0"),
                           ("GITHUB_SHA", "ab" * 19), ("GITHUB_REPOSITORY", "owner/../other")):
            with self.subTest(field=key), self.assertRaises(ValueError):
                render(self.env | {key: value}, self.output)
            self.assertFalse(self.output.exists())


if __name__ == "__main__":
    unittest.main()
