"""Exercise the advisory report against fixed GitHub CLI responses."""

from contextlib import redirect_stdout
from io import StringIO
import json
import os
from pathlib import Path
import runpy
from subprocess import CalledProcessError, CompletedProcess
import unittest
from unittest.mock import patch

from backlog_report import report


REPO = "example/railway"
API = f"repos/{REPO}/issues"
ISSUES = f"{API}?state=all&per_page=100"
CHILDREN = f"{API}/86/sub_issues?per_page=100"


def issue(number, state="open", children=0):
    return {
        "number": number,
        "state": state,
        "repository_url": f"https://api.github.com/repos/{REPO}",
        "sub_issues_summary": {"total": children},
    }


class BacklogReport(unittest.TestCase):
    def setUp(self):
        self.pages = {
            ISSUES: [
                [issue(86, children=3), issue(147), {"number": 80, "pull_request": {}}],
                [issue(148, "closed"), issue(149)],
            ],
            CHILDREN: [[issue(147)], [issue(148, "closed"), issue(149)]],
        }

    def github(self, args, **kwargs):
        # No writes, credentials, network or dependence on today's backlog.
        self.assertEqual(args[:-1], ["gh", "api", "--method", "GET", "--paginate", "--slurp"])
        if self.pages[args[-1]] is None:
            raise CalledProcessError(1, args, stderr="private diagnostic")
        return CompletedProcess(args, 0, json.dumps(self.pages[args[-1]]))

    def run_report(self, expected="86=147,148,149"):
        with patch("subprocess.run", self.github):
            return report(REPO, expected)

    def test_workflow_entry_point_emits_the_summary(self):
        output = StringIO()
        env = {"GITHUB_REPOSITORY": REPO, "BREAKDOWN": "86=147,148,149"}
        with patch.dict(os.environ, env), patch("subprocess.run", self.github), redirect_stdout(output):
            runpy.run_path(str(Path(__file__).with_name("backlog_report.py")), run_name="__main__")
        self.assertIn("3 confirmed", output.getvalue())
        self.assertIn("https://github.com/example/railway/issues/148", output.getvalue())

    def test_each_omission_can_be_reproduced_independently(self):
        self.pages[ISSUES][0][0] = issue(86, children=2)
        self.pages[CHILDREN] = [[issue(147), issue(148)]]
        self.assertIn("Missing parent for [#149]", self.run_report())
        with patch.dict(self.pages, {ISSUES: [self.pages[ISSUES][0], [issue(148)]]}):
            self.assertIn("Missing ticket [#149]", self.run_report())
        self.pages[ISSUES][1].append(issue(42, children=1))
        self.pages[f"{API}/42/sub_issues?per_page=100"] = [[issue(149)]]
        self.assertIn("Wrong parent for [#149]", self.run_report())

    def test_child_listing_cannot_contradict_its_own_parent(self):
        self.pages[CHILDREN][1][1]["parent_issue_url"] = f"https://api.github.com/{API}/42"
        result = self.run_report()
        self.assertIn("Incomplete", result)
        self.assertIn("#86", result)
        self.assertNotIn("confirmed", result)

    def test_inconsistent_or_inaccessible_membership_is_incomplete(self):
        other = dict(issue(149), repository_url="https://api.github.com/repos/other/repo")
        for pages in ([[issue(147)]], [[issue(147), issue(148), other]], [], [None]):
            with self.subTest(pages=pages), patch.dict(self.pages, {CHILDREN: pages}):
                self.assertIn("Incomplete", self.run_report())
        self.pages[ISSUES][0][1]["parent_issue_url"] = f"https://api.github.com/{API}/42"
        self.assertIn("Incomplete", self.run_report())

    def test_unusable_breakdown_cannot_claim_a_result(self):
        for value in ("", "86=", "86=0", "86=86", "86=147,147", "88=147", "86=147;echo"):
            with self.subTest(value=value):
                self.assertIn("Incomplete", self.run_report(value))

    def test_partial_reads_never_assert_broken_links_or_success(self):
        for endpoint in (ISSUES, CHILDREN):
            with self.subTest(endpoint=endpoint):
                with patch.dict(self.pages, {endpoint: None}):
                    result = self.run_report()
                self.assertIn("Incomplete", result)
                self.assertNotIn("confirmed", result)
                self.assertNotIn("Missing", result)
                self.assertNotIn("private diagnostic", result)

    def test_standalone_needs_review_regardless_of_title(self):
        self.pages[ISSUES][0].append(dict(issue(17), title="Implement ticket for #86"))
        result = self.run_report()
        self.assertIn("Review standalone issue [#17]", result)
        self.assertNotIn("Missing parent", result)

    def test_identify_the_broken_link_against_the_approved_parent(self):
        # Delete #147, leave #148 detached and move #149 to another specification.
        self.pages[ISSUES] = [[issue(86), issue(148), issue(149), issue(42, children=1)]]
        self.pages[CHILDREN] = [[]]
        self.pages[f"{API}/42/sub_issues?per_page=100"] = [[issue(149)]]
        result = self.run_report()
        self.assertIn("Missing ticket [#147]", result)
        self.assertIn("Missing parent for [#148]", result)
        self.assertIn("Wrong parent for [#149]", result)
        self.assertIn("found [#42]", result)
        self.assertIn("expected [#86]", result)

    def test_closed_child_and_all_pages_count_once_on_repeat(self):
        result = self.run_report()
        self.assertIn("3 confirmed", result)
        for child in (147, 148, 149):
            self.assertEqual(result.count(f"[#{child}]"), 1)
        self.assertIn("closed", result)
        self.assertNotIn("#80", result)
        self.assertEqual(self.run_report(), result)


if __name__ == "__main__":
    unittest.main()
