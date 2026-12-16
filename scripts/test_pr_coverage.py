"""Controls for publication using a small, independent GitHub response fixture."""

import hashlib
from io import BytesIO
import json
import unittest
from zipfile import ZipFile

from pr_coverage import measured_pr


class PullRequestMeasurements(unittest.TestCase):
    def setUp(self):
        self.head, self.base, self.tested, self.merge, self.tree = [c * 40 for c in "abcde"]
        self.repository = "example/Maryport"
        self.pr = {"merged_at": "2026-12-16T09:00:00Z", "merge_commit_sha": self.merge, "number": 7,
                   "base": {"ref": "main", "sha": self.base}, "head": {"sha": self.head}}
        self.run = {"id": 8, "run_attempt": 1, "updated_at": "2026-12-16T08:59:00Z",
                    "head_sha": self.head, "event": "pull_request", "conclusion": "success"}
        self.commit = {"tree": {"sha": self.tree}, "parents": [{"sha": self.base}, {"sha": self.head}]}
        self.artifact = {"id": 9, "expired": False, "name": "badges-" + self.tested}
        self.summary = {"repository": self.repository, "run_id": 8, "run_attempt": 1, "sha": self.tested,
                        "lines": {k: {"covered": 2, "total": 3} for k in ("rust", "javascript", "css")}}
        self.pack()

    def pack(self):
        buffer = BytesIO()
        with ZipFile(buffer, "w") as archive:
            archive.writestr("summary.json", json.dumps(self.summary))
            archive.writestr("rust.svg", "Ignore supplied markup")
        self.zip = buffer.getvalue()
        self.artifact.update(size_in_bytes=len(self.zip), digest="sha256:" + hashlib.sha256(self.zip).hexdigest())

    def fetch(self, path):
        if path == "actions/artifacts/9/zip":
            return self.zip
        return json.dumps({
            "commits/" + self.merge + "/pulls": [self.pr],
            "actions/workflows/bootstrap.yml/runs?event=pull_request&head_sha=" + self.head
            + "&status=success": {"workflow_runs": [self.run]},
            "actions/runs/8/artifacts": {"artifacts": [self.artifact]},
            "git/commits/" + self.tested: self.commit,
        }[path])

    def measure(self):
        return measured_pr(self.repository, self.merge, self.tree, self.fetch)

    def test_matching_tree_keeps_pr_counts_even_when_commit_ids_differ(self):
        self.assertEqual(self.measure(), {"number": 7, "run_id": 8, "run_attempt": 1,
                                         "sha": self.tested, "lines": self.summary["lines"]})

    def test_no_fallback_for_missing_or_unrelated_measurements(self):
        for obj, key, bad in (
            (self.pr, "merge_commit_sha", self.head), (self.pr, "merged_at", None),
            (self.run, "event", "workflow_dispatch"), (self.run, "conclusion", "failure"),
            (self.run, "updated_at", "2026-12-16T10:00:00Z"), (self.artifact, "expired", True),
            (self.artifact, "name", "browser-" + self.tested), (self.artifact, "digest", "sha256:bad"),
            (self.commit, "parents", [{"sha": self.head}]), (self.commit, "tree", {"sha": "f" * 40}),
        ):
            previous = obj[key]
            obj[key] = bad
            with self.subTest(key=key), self.assertRaises(ValueError):
                self.measure()
            obj[key] = previous
        self.summary["run_id"] = 6
        self.pack()
        with self.assertRaisesRegex(ValueError, "different run"):
            self.measure()


if __name__ == "__main__":
    unittest.main()
