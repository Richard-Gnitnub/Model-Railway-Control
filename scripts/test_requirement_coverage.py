"""Exercise private traceability through the command with synthetic data only."""

from contextlib import redirect_stderr, redirect_stdout
from io import StringIO
import json
import os
from pathlib import Path
import runpy
from subprocess import CalledProcessError, CompletedProcess, DEVNULL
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
        self.assertEqual(kwargs["stdin"], DEVNULL)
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
        self.assertEqual(len(console.getvalue()), 0, "Private command wrote to the console")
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

    def test_each_group_needs_its_own_links_and_each_missing_role_has_a_next_check(self):
        self.records["parents"]["P0"]["tickets"] = []
        self.records["children"]["C1"]["specifications"] = []
        self.records["children"]["C2"] = {"specifications": [], "tickets": []}
        self.pages[ALL][0][0]["title"] = "C2"
        result = self.report()
        self.assertEqual(result["parents"], {"mapped": 38, "unmapped": 1, "unverified": 0})
        self.assertEqual(result["children"], {"mapped": 173, "unmapped": 2, "unverified": 0})
        gaps = {(item["group"], item["id"]): item for item in result["findings"]}
        self.assertEqual(len(result["findings"]), 3)
        parent = gaps["parents", "P0"]
        child = gaps["children", "C1"]
        self.assertEqual(parent["links"], ["https://github.com/Richard-Gnitnub/Model-Railway-Control/issues/7001"])
        self.assertEqual(child["links"], ["https://github.com/Richard-Gnitnub/Model-Railway-Control/issues/7002"])
        self.assertIn("implementation ticket", parent["reason"])
        self.assertIn("specification", child["reason"])
        self.assertEqual(gaps["children", "C2"]["links"], [])
        for gap in result["findings"]:
            self.assertEqual(gap["status"], "unmapped")
            self.assertTrue(gap["next_check"])

    def test_disputed_and_inaccessible_links_leave_independent_evidence_intact(self):
        self.pages[ALL][0].extend([issue(7101, 1), issue(7102)])
        self.pages[f"{ISSUES}/7101/sub_issues?per_page=100"] = None
        self.records["parents"]["P0"] = {"specifications": [7101], "tickets": [7102]}
        self.records["children"]["C0"] = {"specifications": [7101], "tickets": []}
        self.records["children"]["C1"]["tickets"] = [7999]
        self.records["children"]["C2"]["tickets"] = [7002, 7102]
        result = self.report()
        self.assertEqual(result["parents"], {"mapped": 38, "unmapped": 0, "unverified": 1})
        self.assertEqual(result["children"], {"mapped": 172, "unmapped": 0, "unverified": 3})
        self.assertEqual(result["github_read"], "incomplete")
        self.assertEqual({gap["id"] for gap in result["findings"]}, {"P0", "C0", "C1", "C2"})
        child = next(g for g in result["findings"] if g["id"] == "C0")
        self.assertIn("implementation ticket", child["reason"])
        for gap in result["findings"]:
            self.assertEqual(gap["status"], "unverified")
            self.assertTrue(gap["reason"] and gap["next_check"] and gap["links"])

    def test_ambiguous_records_leave_other_requirements_verifiable(self):
        self.records["parents"]["P0"] = {"tickets": [7002]}
        self.records["parents"]["P1"]["tickets"] = [7002.0]
        self.records["parents"]["P2"]["tickets"] = [True]
        self.records["children"]["C0"] = None
        self.records["children"]["C1"]["tickets"] = "7002"
        self.records["children"]["C2"]["tickets"] = [7001]
        self.records["children"]["C3"]["tickets"] = [7002, None]
        # Never silently accept the last value for a duplicate identifier.
        source = json.dumps(self.records).replace('"C4":', '"C4": {}, "C4":')
        self.assertEqual(self.invoke(StringIO(source)), 0)
        result = json.loads(self.output.read_text(encoding="utf-8"))
        self.assertEqual(result["parents"], {"mapped": 36, "unmapped": 0, "unverified": 3})
        self.assertEqual(result["children"], {"mapped": 170, "unmapped": 0, "unverified": 5})
        gaps = {item["id"]: item for item in result["findings"]}
        self.assertEqual(set(gaps), {"P0", "P1", "P2", "C0", "C1", "C2", "C3", "C4"})
        self.assertEqual(len(gaps["P0"]["links"]), 1)
        self.assertEqual(len(gaps["C3"]["links"]), 2)
        self.assertEqual(len(gaps["C4"]["links"]), 2)

    def test_missing_or_unreadable_source_reports_unknown_totals_privately(self):
        unreadable = StringIO("synthetic private diagnostic")
        unreadable.close()
        for source in (None, StringIO(""), unreadable, StringIO('{"synthetic marker":'),
                       StringIO("null"), StringIO("{}")):
            with self.subTest(source=type(source).__name__):
                self.assertEqual(self.invoke(source), 0)
                result = json.loads(self.output.read_text(encoding="utf-8"))
                self.assertEqual(result["github_read"], "not attempted")
                self.assertEqual(result["parents"], {"mapped": 0, "unmapped": 0, "unverified": 39})
                self.assertEqual(result["children"], {"mapped": 0, "unmapped": 0, "unverified": 175})
                self.assertEqual({g["group"] for g in result["findings"]}, {"parents", "children"})
                self.output.unlink()

    def test_same_identifier_in_both_groups_cannot_count_as_two_mappings(self):
        self.records["children"]["P0"] = self.records["children"].pop("C0")
        result = self.report()
        self.assertEqual(result["parents"], {"mapped": 38, "unmapped": 0, "unverified": 1})
        self.assertEqual(result["children"], {"mapped": 174, "unmapped": 0, "unverified": 1})
        self.assertEqual([gap["id"] for gap in result["findings"]], ["P0", "P0"])

    def test_private_data_never_enters_actions_or_replaces_a_record(self):
        marker = "synthetic-private-canary"
        self.records["parents"][marker] = self.records["parents"].pop("P0")
        self.records["parents"][marker]["tickets"] = []
        payload = json.dumps(self.records)
        blocked = StringIO(payload)
        self.assertEqual(self.invoke(blocked, actions=True), 2)
        self.assertEqual(blocked.tell(), 0)
        self.assertFalse(self.output.exists())

        destination = self.output
        self.output = COMMAND.parent / "private-canary.json"
        self.assertEqual(self.invoke(StringIO(payload)), 2)
        self.assertFalse(self.output.exists())

        self.output = destination
        self.assertEqual(self.invoke(StringIO(payload)), 0)
        original = self.output.read_bytes()
        self.assertTrue(marker.encode() in original)
        self.assertEqual(self.invoke(StringIO("{}")), 2)
        self.assertTrue(self.output.read_bytes() == original)
        self.output = destination.with_suffix(".link")
        self.output.symlink_to(destination)
        self.assertEqual(self.invoke(StringIO(payload)), 2)
        self.assertTrue(destination.read_bytes() == original)

    def test_failed_issue_read_cannot_prove_gaps_or_publish_raw_diagnostics(self):
        self.pages[ALL] = None
        self.records["children"]["C0"] = {"specifications": [], "tickets": []}
        result = self.report()
        self.assertEqual(result["github_read"], "incomplete")
        self.assertEqual(result["parents"]["unverified"], 39)
        self.assertEqual(result["children"]["unverified"], 175)
        self.assertEqual(len(result["findings"]), 214)
        self.assertNotIn("synthetic diagnostic", json.dumps(result))

    def test_contradictory_ticket_state_on_another_page_invalidates_its_links(self):
        self.pages[CHILDREN][0][0]["state"] = "closed"
        result = self.report()
        self.assertEqual(result["github_read"], "incomplete")
        self.assertEqual(result["parents"]["unverified"], 39)
        self.assertEqual(result["children"]["unverified"], 175)

    def test_partial_group_holds_only_the_unidentified_records(self):
        del self.records["children"]["C1"]
        result = self.report()
        self.assertEqual(result["parents"]["mapped"], 39)
        self.assertEqual(result["children"], {"mapped": 174, "unmapped": 0, "unverified": 1})
        self.assertIsNone(result["findings"][0]["id"])

    def test_oversized_group_still_disputes_an_identifier_in_the_other_group(self):
        self.records["children"]["P0"] = self.records["parents"]["P0"]
        result = self.report()
        self.assertEqual(result["parents"], {"mapped": 38, "unmapped": 0, "unverified": 1})
        self.assertEqual(result["children"], {"mapped": 0, "unmapped": 0, "unverified": 175})
        self.assertEqual({gap["id"] for gap in result["findings"]}, {"P0", None})

    def test_wrong_parent_shows_both_the_declared_and_observed_links(self):
        self.pages[ALL][0].extend([issue(7101, 1), issue(7102)])
        self.pages[f"{ISSUES}/7101/sub_issues?per_page=100"] = [[issue(7102)]]
        self.records["parents"]["P0"]["tickets"] = [7102]
        result = self.report()
        self.assertEqual(result["parents"]["unverified"], 1)
        links = result["findings"][0]["links"]
        self.assertEqual({url.rsplit("/", 1)[1] for url in links}, {"7001", "7101", "7102"})

    def test_looping_destination_is_refused_before_reading_the_input(self):
        loop = self.output.parent / "loop"
        loop.symlink_to(loop)
        self.output = loop / "report.json"
        source = StringIO(json.dumps(self.records))
        self.assertEqual(self.invoke(source), 2)
        self.assertEqual(source.tell(), 0)


if __name__ == "__main__":
    unittest.main()
