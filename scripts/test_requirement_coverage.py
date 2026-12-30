"""Exercise private traceability through the command with synthetic data only."""

from contextlib import redirect_stderr, redirect_stdout
from io import StringIO
import json
import os
from pathlib import Path
import runpy
from subprocess import CalledProcessError, CompletedProcess
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch


COMMAND = Path(__file__).with_name("backlog_report.py")
REPOSITORY = "Richard-Gnitnub/Model-Railway-Control"
ISSUES = f"repos/{REPOSITORY}/issues"
ALL = f"{ISSUES}?state=all&per_page=100"
CHILDREN = f"{ISSUES}/7001/sub_issues?per_page=100"


def issue(number, children=0):
    return {
        "repository_url": f"https://api.github.com/repos/{REPOSITORY}",
        "number": number, "state": "open", "sub_issues_summary": {"total": children},
    }


class PrivateCoverage(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.output = Path(temp.name) / "report.json"
        self.pages = {
            ALL: [[issue(7001, 1)], [issue(7002)]],
            CHILDREN: [[issue(7002)]],
        }
        self.records = {
            group: {f"{prefix}{i}": {"specifications": [7001], "tickets": [7002]}
                    for i in range(count)}
            for group, prefix, count in (("parents", "P", 39), ("children", "C", 175))
        }

    def github(self, args, **kwargs):
        self.assertEqual(args[:-1], ["gh", "api", "--method", "GET", "--paginate", "--slurp"])
        pages = self.pages[args[-1]]
        if pages is None:
            raise CalledProcessError(1, args, stderr="synthetic diagnostic")
        return CompletedProcess(args, 0, json.dumps(pages))

    def invoke(self, source, *, actions=False):
        env = {"GITHUB_REPOSITORY": REPOSITORY, "BREAKDOWN": "7001=7002"}
        if actions:
            env["GITHUB_ACTIONS"] = "true"
        console = StringIO()
        args = [str(COMMAND), "--private-coverage", str(self.output)]
        with (patch.dict(os.environ, env, clear=True), patch("sys.argv", args),
              patch("sys.stdin", source), patch("subprocess.run", self.github),
              redirect_stdout(console), redirect_stderr(console)):
            try:
                runpy.run_path(str(COMMAND), run_name="__main__")
            except SystemExit as stop:
                code = stop.code
            else:
                code = 0
        self.assertFalse(console.getvalue(), "Private command wrote to the console")
        return code

    def report(self):
        self.assertEqual(self.invoke(StringIO(json.dumps(self.records))), 0)
        self.assertEqual(self.output.stat().st_mode & 0o777, 0o600)
        return json.loads(self.output.read_text(encoding="utf-8"))

    def test_private_totals_count_requirements_once(self):
        self.records["children"]["C0"]["tickets"].append(7002)
        result = self.report()
        self.assertEqual(result["scope"], "Traceability only")
        self.assertEqual(result["parents"], {"mapped": 39, "unmapped": 0, "unverified": 0})
        self.assertEqual(result["children"], {"mapped": 175, "unmapped": 0, "unverified": 0})
        self.assertEqual(result["findings"], [])


if __name__ == "__main__":
    unittest.main()
