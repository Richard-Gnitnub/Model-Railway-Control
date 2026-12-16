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

    def test_distinct_counts_and_run_provenance(self):
        markdown = render(self.env, self.output)
        self.assertEqual({p.name for p in self.output.iterdir()},
                         {"rust.svg", "javascript.svg", "css.svg", "README.md", "summary.json"})
        self.assertEqual(markdown, (self.output / "README.md").read_text())
        self.assertIn("https://github.com/example/Maryport/commit/" + "ab" * 20, markdown)
        self.assertIn("https://github.com/example/Maryport/actions/runs/4321/attempts/2", markdown)
        data = json.loads((self.output / "summary.json").read_text())
        self.assertEqual((data["sha"], data["run_id"], data["run_attempt"]), ("ab" * 20, 4321, 2))
        for label, value in (("Rust", "66.7%"), ("JavaScript", "58.3%"), ("CSS", "0.0%")):
            lines = data["lines"][label.lower()]
            self.assertEqual(lines, json.loads(self.env[label.upper()]))
            self.assertIn(f"| {label} | {lines['covered']} | {lines['total']} | {value} |", markdown)
            root = ET.parse(self.output / f"{label.lower()}.svg").getroot()
            ns = "{http://www.w3.org/2000/svg}"
            self.assertEqual(root.findtext(ns + "title"), f"{label} line coverage {value}")
            self.assertEqual([node.text for node in root.iter(ns + "text")],
                             [f"{label} line coverage", value])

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
