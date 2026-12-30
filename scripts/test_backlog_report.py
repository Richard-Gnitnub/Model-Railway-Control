"""Exercise the advisory report against fixed GitHub CLI responses."""

import json
from subprocess import CompletedProcess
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
        return CompletedProcess(args, 0, json.dumps(self.pages[args[-1]]))

    def run_report(self, expected="86=147,148,149"):
        with patch("subprocess.run", self.github):
            return report(REPO, expected)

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
