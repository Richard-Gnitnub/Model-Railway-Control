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

from backlog_report import membership, readiness, reconcile, report


REPO = "example/railway"
API = f"repos/{REPO}/issues"
ISSUES = f"{API}?state=all&per_page=100"
CHILDREN = f"{API}/86/sub_issues?per_page=100"
OTHER_CHILDREN = f"{API}/42/sub_issues?per_page=100"
BLOCKERS = "86=90 147=90 148=147 149=147"
SPEC = "[#86](https://github.com/example/railway/issues/86)"
OTHER = "[#42](https://github.com/example/railway/issues/42)"


def ticket(number):
    return f"[#{number}](https://github.com/example/railway/issues/{number})"


def blockers(number):
    return f"{API}/{number}/dependencies/blocked_by?per_page=100"


def issue(number, state="open", children=0):
    return {
        "number": number,
        "state": state,
        "repository_url": f"https://api.github.com/repos/{REPO}",
        "sub_issues_summary": {"total": children},
    }


class BacklogReport(unittest.TestCase):
    def setUp(self):
        self.reads = []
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
        self.reads.append(args[-1])
        if self.pages[args[-1]] is None:
            raise CalledProcessError(1, args, stderr="private diagnostic")
        return CompletedProcess(args, 0, json.dumps(self.pages[args[-1]]))

    def run_report(self, expected="86=147,148,149"):
        with patch("subprocess.run", self.github):
            return report(REPO, expected)

    def maryport(self):
        self.pages = {
            ISSUES: [[issue(86, children=3), issue(90), issue(147), issue(148), issue(149)]],
            CHILDREN: [[issue(147), issue(148), issue(149)]],
            blockers(86): [[issue(90)]],
            blockers(90): [[]],
            blockers(147): [[issue(90)]],
            blockers(148): [[issue(147)]],
            blockers(149): [[issue(147)]],
        }

    def readiness(self, expected=BLOCKERS, verified=""):
        return self.workflow(BLOCKERS=expected, VERIFIED=verified)

    def workflow(self, **inputs):
        self.reads.clear()
        output = StringIO()
        env = {"GITHUB_REPOSITORY": REPO, "BREAKDOWN": "86=147,148,149", **inputs}
        with patch.dict(os.environ, env), patch("subprocess.run", self.github), redirect_stdout(output):
            runpy.run_path(str(Path(__file__).with_name("backlog_report.py")), run_name="__main__")
        return output.getvalue()

    def test_open_prerequisite_holds_all_three_despite_valid_membership(self):
        self.maryport()
        summary = self.readiness()
        self.assertIn("3 confirmed", summary)
        for number in (147, 148, 149):
            self.assertIn(f"- Blocked {ticket(number)}", summary)
        self.assertIn(f"{ticket(147)} via parent {SPEC} → {ticket(90)}", summary)
        self.assertIn(f"{ticket(148)} → {ticket(147)} → {ticket(90)}", summary)
        self.assertIn(f"{ticket(149)} → {ticket(147)} → {ticket(90)}", summary)
        self.assertIn("open", summary)
        self.assertNotIn("- Ready", summary)
        self.assertEqual(summary, self.readiness())

    def close_issue(self, number, reason="completed"):
        for pages in self.pages.values():
            for page in pages:
                for record in page:
                    if record["number"] == number:
                        record.update(state="closed", state_reason=reason)

    def test_only_verified_completion_releases_the_parallel_pair(self):
        self.maryport()
        self.assertNotIn("- Ready", self.readiness(verified="90,147"))
        self.close_issue(90)
        unknown = self.readiness()
        self.assertIn(f"- Unverified {ticket(147)}", unknown)
        self.assertIn(f"{ticket(147)} → {ticket(90)}", unknown)
        self.assertIn("Verify the outcome", unknown)
        first = self.readiness(verified="90")
        self.assertIn(f"- Ready {ticket(147)}", first)
        for number in (148, 149):
            self.assertIn(f"- Blocked {ticket(number)}", first)
        self.close_issue(147, "not_planned")
        self.assertNotIn("- Ready", self.readiness(verified="90,147"))
        self.close_issue(147)
        self.assertNotIn("- Ready", self.readiness(verified="90"))
        released = self.readiness(verified="90,147")
        self.assertIn(f"- Completed {ticket(147)}", released)
        self.assertIn(f"- Ready {ticket(148)}", released)
        self.assertIn(f"- Ready {ticket(149)}", released)
        self.assertNotIn("- Blocked", released)
        self.assertNotIn("- Unverified", released)

    def test_expected_direction_is_checked_separately_from_inheritance(self):
        self.maryport()
        self.pages[blockers(147)] = [[]]
        expected = f"{ticket(147)} → {ticket(90)}"
        missing = self.readiness()
        self.assertIn(f"Missing blocker {expected}. Restore the approved link.", missing)
        self.assertIn(f"- Blocked {ticket(147)}", missing)
        self.assertIn(f"{ticket(147)} via parent {SPEC} → {ticket(90)}", missing)
        self.close_issue(90)
        self.assertIn(f"- Unverified {ticket(147)}", self.readiness(verified="90"))
        self.pages[blockers(90)] = [[issue(147)]]
        reversed_link = self.readiness(verified="90")
        self.assertIn(f"Reversed blocker {ticket(90)} → {ticket(147)}. "
                      f"Change it to {expected}.", reversed_link)
        self.assertNotIn("- Ready", reversed_link)
        self.maryport()
        self.close_issue(90)
        self.close_issue(147)
        self.assertIn("Unexpected blocker", self.readiness("none", "90,147"))
        for invalid in ("", "garbage", "86=90 147=90 extra", "42=147"):
            with self.subTest(invalid=invalid):
                result = self.readiness(invalid, "90,147")
                self.assertIn("Unverified readiness", result)
                self.assertNotIn("- Ready", result)

    def test_cycle_is_traced_even_through_verified_closed_work(self):
        self.maryport()
        self.pages[blockers(90)] = [[issue(147)]]
        self.close_issue(90)
        self.close_issue(147)
        summary = self.readiness(verified="90,147")
        for number in (147, 148, 149):
            with self.subTest(number=number):
                self.assertIn(f"- Blocked {ticket(number)}", summary)
        for number in (148, 149):
            self.assertIn(f"Cycle {ticket(number)} → {ticket(147)} → {ticket(90)} → "
                          f"{ticket(147)}. Break the cycle", summary)
        self.assertNotIn("- Ready", summary)
        self.assertEqual(summary, self.readiness(verified="90,147"))

    def test_unknown_prerequisite_cannot_hide_a_separate_count_conflict(self):
        self.maryport()
        self.close_issue(90)
        self.close_issue(147)
        self.pages[blockers(148)] = [[issue(400)]]
        self.pages[ISSUES][0][3]["issue_dependencies_summary"] = {"total_blocked_by": 2, "blocked_by": 0}
        summary = self.readiness(verified="90,147")
        self.assertEqual(summary.count(f"Unknown prerequisite {ticket(400)}"), 1)
        self.assertEqual(summary.count("Inconsistent blocker counts"), 1)
        self.assertIn(f"Issue list reports 2 prerequisites for {ticket(148)} (0 open)", summary)
        self.assertIn("blocker list returned 1 (1 open)", summary)
        self.assertIn(f"- Unverified {ticket(148)}", summary)
        self.assertIn(f"- Ready {ticket(149)}", summary)
        self.assertNotIn("Missing blocker", summary)

    def test_unlisted_prerequisite_keeps_conflicting_sources_and_paths(self):
        self.maryport()
        self.close_issue(90)
        self.close_issue(147)
        self.pages[blockers(148)][0].append(dict(issue(400), state_reason="private diagnostic"))
        self.pages[blockers(149)][0].append(dict(issue(400, "closed"), state_reason="completed"))

        summary = self.readiness(verified="90,147")
        self.assertEqual(summary.count(f"Unknown prerequisite {ticket(400)}"), 1)
        self.assertEqual(summary.count(f"State evidence for {ticket(400)}"), 1)
        self.assertIn(f"Blocker list for {ticket(148)} reports {ticket(400)} as open (unknown reason).", summary)
        self.assertIn(f"Blocker list for {ticket(149)} reports {ticket(400)} as closed (completed).", summary)
        for number in (148, 149):
            self.assertIn(f"- Unverified {ticket(number)}", summary)
            self.assertIn(f"{ticket(number)} → {ticket(400)}. Conflicting issue state", summary)
        self.assertNotIn("private diagnostic", summary)
        self.assertNotIn("Missing blocker", summary)
        self.assertNotIn(blockers(400), self.reads)

    def test_shared_count_conflict_is_explained_once_across_transitive_paths(self):
        self.maryport()
        self.close_issue(90)
        self.close_issue(147)
        self.pages[ISSUES][0][2]["issue_dependencies_summary"] = {"total_blocked_by": 2, "blocked_by": 0}
        summary = self.readiness(verified="90,147")
        self.assertEqual(summary.count("Inconsistent blocker counts"), 1)
        self.assertIn(f"Issue list reports 2 prerequisites for {ticket(147)}", summary)
        self.assertIn("blocker list returned 1", summary)
        for number in (147, 148, 149):
            self.assertIn(f"- Unverified {ticket(number)}", summary)
        for number in (148, 149):
            self.assertIn(f"{ticket(number)} → {ticket(147)}. See dependency evidence", summary)
        self.assertNotIn("Missing blocker", summary)

    def test_incomplete_dependency_reads_do_not_invent_defects_or_readiness(self):
        self.maryport()
        self.close_issue(90)
        self.close_issue(147)
        self.pages[ISSUES][0][3]["issue_dependencies_summary"] = {"total_blocked_by": 1, "blocked_by": 0}
        for pages in ([[]], [[issue(147, "closed")], None], None,
                      [[dict(issue(80), pull_request={})]], [[issue(400)]], []):
            with self.subTest(pages=pages), patch.dict(self.pages, {blockers(148): pages}):
                result = self.readiness(verified="90,147")
                self.assertIn(f"- Unverified {ticket(148)}", result)
                self.assertIn("Check blocker access and retry", result)
                self.assertNotIn("Missing blocker", result)
                self.assertNotIn("private diagnostic", result)
                self.assertIn(f"- Ready {ticket(149)}", result)

        self.pages[blockers(90)] = None
        result = self.readiness(verified="90,147")
        self.assertIn(f"{ticket(148)} → {ticket(147)} → {ticket(90)}", result)
        self.assertNotIn("- Ready", result)

    def test_open_hold_survives_a_disputed_state_reason(self):
        self.maryport()
        self.close_issue(147)
        self.pages[blockers(147)][0][0]["state_reason"] = "reopened"
        summary = self.readiness(verified="147")
        for number in (147, 148, 149):
            self.assertIn(f"- Blocked {ticket(number)}", summary)
        self.assertIn(f"{ticket(148)} → {ticket(147)} → {ticket(90)} is open", summary)
        self.assertIn(f"{ticket(147)} → {ticket(90)}. Conflicting issue state", summary)
        self.assertEqual(summary.count(f"reports {ticket(90)} as open (reopened)."), 1)
        self.assertNotIn("- Ready", summary)

    def test_shared_state_conflict_preserves_a_separate_open_blocker(self):
        self.maryport()
        self.close_issue(90)
        self.close_issue(147)
        self.pages[ISSUES][0].append(issue(77))
        self.pages[blockers(77)] = [[]]
        self.pages[blockers(148)] = [[issue(147)], [issue(77)]]
        expected = BLOCKERS + " 148=77"

        summary = self.readiness(expected, "90,147")
        self.assertIn(f"- Blocked {ticket(148)}", summary)
        self.assertIn(f"{ticket(148)} → {ticket(77)} is open", summary)
        self.assertIn(f"- Unverified {ticket(149)}", summary)
        for number in (148, 149):
            self.assertIn(f"{ticket(number)} → {ticket(147)}. Conflicting issue state", summary)
        self.assertEqual(summary.count(f"Issue list reports {ticket(147)} as closed (completed)."), 1)
        self.assertEqual(summary.count(f"Blocker list for {ticket(148)} reports {ticket(147)} as open."), 1)
        self.assertNotIn("Missing blocker", summary)
        self.assertNotIn("- Ready", summary)
        self.pages[blockers(148)].reverse()
        self.assertEqual(self.readiness(expected, "90,147"), summary)

    def test_conflicting_blocker_state_affects_every_dependant(self):
        self.maryport()
        self.close_issue(90)
        self.close_issue(147)
        self.pages[ISSUES][0][3]["issue_dependencies_summary"] = {"total_blocked_by": 1, "blocked_by": 0}
        self.pages[blockers(148)] = [[issue(147)]]
        summary = self.readiness(verified="90,147")
        for number in (147, 148, 149):
            self.assertIn(f"- Unverified {ticket(number)}", summary)
        self.assertIn(f"{ticket(149)} → {ticket(147)}. Conflicting issue state", summary)
        self.assertIn("Check blocker access and retry", summary)
        self.assertNotIn("Missing blocker", summary)
        self.assertNotIn("private diagnostic", summary)
        self.assertNotIn("- Ready", summary)
        self.assertNotIn("- Completed", summary)

        unverified = self.readiness(verified="90")
        self.assertIn(f"{ticket(147)} (state disputed)", unverified)
        self.assertIn(f"- Unverified {ticket(147)}", unverified)
        self.assertNotIn(f"{ticket(147)} is closed", unverified)

    def test_missing_and_disputed_membership_cannot_clear_inherited_holds(self):
        self.maryport()
        self.close_issue(90)
        self.close_issue(147)
        self.pages[ISSUES][0][0] = issue(86, children=2)
        self.pages[CHILDREN][0].pop(1)
        detached = self.readiness(verified="90,147")
        self.assertIn(f"- Unverified {ticket(148)}", detached)
        self.assertIn(f"Verify membership of {ticket(148)} under {SPEC}", detached)
        self.assertIn(f"- Ready {ticket(149)}", detached)
        self.pages[ISSUES][0].pop(3)
        absent = self.readiness(verified="90,147")
        self.assertIn(f"Missing ticket {ticket(148)}", absent)
        self.assertIn(f"- Unverified {ticket(148)}", absent)
        self.assertIn(f"- Ready {ticket(149)}", absent)
        self.pages[ISSUES][0][1]["parent_issue_url"] = "invalid"
        disputed = self.readiness(verified="90,147")
        self.assertIn(f"- Unverified {ticket(149)}", disputed)
        self.assertIn(f"{ticket(149)} → {ticket(147)} → {ticket(90)}", disputed)
        self.assertNotIn("- Ready", disputed)
        self.pages[CHILDREN] = None
        self.assertNotIn("- Ready", self.readiness(verified="90,147"))

    def test_ready_explains_verified_chain_and_all_dependency_pages(self):
        self.maryport()
        self.close_issue(90)
        self.close_issue(147)
        self.pages[ISSUES][0].append(issue(77))
        self.pages[blockers(77)] = [[]]
        self.pages[blockers(148)].append([issue(77)])
        expected = BLOCKERS + " 148=77"
        pending = self.readiness(expected, "90,147")
        self.assertIn(f"{ticket(148)} → {ticket(77)} is open", pending)
        self.assertIn(f"- Ready {ticket(149)}", pending)
        self.close_issue(77)
        done = self.readiness(expected, "77,90,147")
        self.assertIn(f"- Ready {ticket(148)}. Verified prerequisites include "
                      f"{ticket(77)}, {ticket(90)}, {ticket(147)}.", done)
        self.assertIn(f"- Ready {ticket(149)}. Verified prerequisites include "
                      f"{ticket(90)}, {ticket(147)}.", done)
        for number in (86, 147, 148, 149):
            self.pages[blockers(number)] = [[]]
        self.assertIn(f"- Ready {ticket(149)}. No prerequisites.", self.readiness("none"))

    def test_disputed_child_state_prevents_reliance_on_completion(self):
        self.maryport()
        self.close_issue(90)
        self.close_issue(147)
        for conflicting in (issue(147), dict(issue(147, "closed"), state_reason="not_planned")):
            with self.subTest(conflicting=conflicting):
                self.pages[CHILDREN][0][0] = conflicting
                result = self.readiness(verified="90,147")
                self.assertIn("3 confirmed", result)
                self.assertIn(f"- Unverified {ticket(147)}", result)
                for number in (148, 149):
                    self.assertIn(f"- Unverified {ticket(number)}", result)
                    self.assertIn(f"{ticket(number)} → {ticket(147)}. Conflicting issue state", result)
                self.assertNotIn("- Ready", result)
                self.assertNotIn("- Completed", result)

    def test_orphaned_spec_still_reports_its_own_blocker_corrections(self):
        self.maryport()
        self.pages[ISSUES][0][0] = issue(86)
        self.pages[CHILDREN] = [[]]
        self.pages[blockers(86)] = [[]]
        missing = self.readiness()
        pair = f"{SPEC} → {ticket(90)}"
        self.assertIn(f"Missing blocker {pair}. Restore the approved link.", missing)
        self.pages[blockers(90)] = [[issue(86)]]
        reversed_link = self.readiness()
        self.assertIn(f"Reversed blocker {ticket(90)} → {SPEC}. Change it to {pair}.", reversed_link)
        self.assertNotIn("- Ready", reversed_link)
        self.assertNotIn("via parent", reversed_link)

    def test_missing_link_is_proven_even_if_reverse_lookup_fails(self):
        self.maryport()
        self.pages[blockers(147)] = [[]]
        self.pages[blockers(90)] = None
        summary = self.readiness()
        self.assertIn(f"- Blocked {ticket(147)}", summary)
        self.assertIn(f"{ticket(147)} via parent {SPEC} → {ticket(90)} is open", summary)
        self.assertIn(f"Missing blocker {ticket(147)} → {ticket(90)}. "
                      "Check the reverse link before restoring it.", summary)
        self.assertIn("Incomplete blocker list", summary)
        self.assertNotIn("Reversed blocker", summary)
        self.assertNotIn("- Ready", summary)

    def test_new_parent_claim_on_a_prerequisite_cannot_clear_inherited_work(self):
        self.maryport()
        self.close_issue(90)
        self.close_issue(147)
        for url in (f"https://api.github.com/{API}/42", "foreign diagnostic", None):
            with self.subTest(url=url):
                self.pages[blockers(147)][0][0]["parent_issue_url"] = url
                result = self.readiness(verified="90,147")
                self.assertIn(f"{ticket(147)} → {ticket(90)}. Conflicting parent", result)
                self.assertIn("Verify inherited blockers", result)
                self.assertNotIn("foreign diagnostic", result)
                self.assertNotIn("- Ready", result)
                self.assertNotIn("- Completed", result)

    def maryport_parent_conflict(self):
        self.maryport()
        self.close_issue(147)
        self.pages[blockers(148)][0][0]["parent_issue_url"] = f"https://api.github.com/{API}/42"

    def test_shared_parent_conflict_explains_both_sources_once(self):
        self.maryport_parent_conflict()
        self.close_issue(90)

        summary = self.readiness(verified="90,147")
        self.assertIn(f"{SPEC} — 2 confirmed", summary)
        child = f"Child list for {SPEC} includes {ticket(147)}."
        claim = f"Blocker list for {ticket(148)} names {OTHER} as the parent of {ticket(147)}."
        self.assertEqual(summary.count(child), 1, summary)
        self.assertEqual(summary.count(claim), 1)
        self.assertEqual(summary.count("Verify inherited blockers"), 1)
        for number in (147, 148, 149):
            self.assertIn(f"- Unverified {ticket(number)}", summary)
        for number in (148, 149):
            self.assertIn(f"{ticket(number)} → {ticket(147)}. Conflicting parent", summary)
        self.assertNotIn(f"{ticket(147)} via parent", summary)
        self.assertNotIn("- Ready", summary)
        self.assertNotIn("- Completed", summary)

    def test_blocker_parent_claim_keeps_the_confirmed_direct_hold(self):
        self.maryport_parent_conflict()
        summary = self.readiness(verified="147")
        for number in (147, 148, 149):
            self.assertIn(f"- Blocked {ticket(number)}", summary)
        for number in (148, 149):
            self.assertIn(f"{ticket(number)} → {ticket(147)} → {ticket(90)} is open", summary)
            self.assertIn(f"{ticket(number)} → {ticket(147)}. Conflicting parent", summary)
        self.assertEqual(summary.count(f"Blocker list for {ticket(148)} names {OTHER}"), 1)
        self.assertNotIn(f"{ticket(147)} via parent", summary)
        self.assertNotIn("- Ready", summary)
        self.assertNotIn("- Completed", summary)

    def test_unavailable_child_list_does_not_make_agreeing_sources_conflict(self):
        self.maryport()
        self.close_issue(90)
        self.close_issue(147)
        self.pages[CHILDREN] = None
        self.pages[blockers(148)][0][0]["parent_issue_url"] = f"https://api.github.com/{API}/86"
        for issue_parent in (None, 86, 42):
            with self.subTest(issue_parent=issue_parent):
                if issue_parent:
                    self.pages[ISSUES][0][2]["parent_issue_url"] = f"https://api.github.com/{API}/{issue_parent}"
                summary = self.readiness(verified="90,147")
                self.assertIn(f"Incomplete for {SPEC}. Could not read sub-issues", summary)
                self.assertIn(f"- Unverified {ticket(148)}", summary)
                self.assertNotIn("Missing parent", summary)
                self.assertNotIn("- Ready", summary)
                if issue_parent == 42:
                    self.assertIn(f"{ticket(148)} → {ticket(147)}. Conflicting parent", summary)
                else:
                    self.assertIn(f"{ticket(148)} → {ticket(147)}. Unverified parent", summary)
                    self.assertNotIn("Conflicting parent", summary)

    def test_multiple_parent_claims_keep_the_direct_hold_and_all_sources(self):
        self.maryport()
        self.close_issue(147)
        self.pages[ISSUES][0][2]["parent_issue_url"] = f"https://api.github.com/{API}/42"
        self.pages[blockers(148)][0][0]["parent_issue_url"] = f"https://api.github.com/{API}/73"
        self.pages[blockers(149)][0][0]["parent_issue_url"] = "foreign diagnostic"

        summary = self.readiness(verified="147")
        self.assertIn("2 confirmed", summary)
        for number in (147, 148, 149):
            self.assertIn(f"- Blocked {ticket(number)}", summary)
        for number in (148, 149):
            self.assertIn(f"{ticket(number)} → {ticket(147)} → {ticket(90)} is open", summary)
        self.assertNotIn(f"{ticket(147)} via parent", summary)
        self.assertEqual(summary.count(f"Child list for {SPEC} includes {ticket(147)}."), 1)
        self.assertEqual(summary.count(f"Issue record names {OTHER} as the parent of {ticket(147)}."), 1)
        self.assertEqual(summary.count(f"Blocker list for {ticket(148)} names {ticket(73)}"), 1)
        self.assertIn(f"Blocker list for {ticket(149)} gives an invalid reference", summary)
        self.assertNotIn("foreign diagnostic", summary)
        self.pages[ISSUES][0].reverse()
        self.pages[CHILDREN][0].reverse()
        self.assertEqual(self.readiness("149=147 148=147 147=90 86=90", "147"), summary)

    def test_parent_dispute_in_blocker_read_precedes_membership_advice(self):
        self.maryport()
        record = self.pages[blockers(148)][0][0]
        record["parent_issue_url"] = f"https://api.github.com/{API}/42"
        disputed = self.readiness()
        self.assertIn(f"Unverified parent for {ticket(147)}", disputed)
        self.assertIn("2 confirmed", disputed)
        self.assertNotIn("3 confirmed", disputed)
        self.assertNotIn(f"{ticket(147)} via parent", disputed)
        self.pages[ISSUES][0][0] = issue(86, children=2)
        self.pages[CHILDREN][0].pop(0)
        record["parent_issue_url"] = f"https://api.github.com/{API}/86"
        uncertain = self.readiness()
        self.assertIn(f"Unverified parent for {ticket(147)}", uncertain)
        self.assertNotIn("Attach the ticket", uncertain)
        self.assertNotIn("Missing parent", uncertain)
        self.assertNotIn("- Ready", uncertain)

    def test_sections_agree_in_either_order_without_further_reads(self):
        self.maryport_parent_conflict()
        self.close_issue(90)
        summary = self.readiness(verified="90,147")
        self.assertIn(f"{SPEC} — 2 confirmed", summary)
        self.assertIn(f"- Unverified {ticket(149)}", summary)

        for order in ((membership, readiness), (readiness, membership)):
            with self.subTest(first=order[0].__name__), patch("subprocess.run", self.github):
                self.reads.clear()
                evidence = reconcile(REPO, 86, {147, 148, 149}, BLOCKERS, "90,147")
                self.assertCountEqual(self.reads, self.pages.keys())
                sections = {render: render(evidence) for render in order}
                self.assertEqual(f"{sections[membership]}\n\n## Ticket readiness\n\n{sections[readiness]}\n",
                                 summary)
                for render in reversed(order):
                    self.assertEqual(render(evidence), sections[render])
                self.assertCountEqual(self.reads, self.pages.keys())

    def test_failed_blocker_read_is_local_and_never_retried(self):
        self.maryport()
        self.close_issue(90)
        self.close_issue(147)
        self.pages[blockers(148)] = None
        membership_only = self.workflow(BLOCKERS="")
        self.assertIn(f"{SPEC} — 3 confirmed", membership_only)
        self.assertCountEqual(self.reads, [ISSUES, CHILDREN])
        summary = self.readiness(verified="90,147")
        self.assertCountEqual(self.reads, self.pages.keys())
        self.assertIn(f"{SPEC} — 3 confirmed", summary)
        self.assertIn(f"- Unverified {ticket(148)}", summary)
        self.assertIn(f"- Ready {ticket(149)}", summary)
        self.assertIn("Incomplete blocker list", summary)
        self.assertNotIn("Missing blocker", summary)
        self.assertNotIn("private diagnostic", summary)

    def test_workflow_entry_point_emits_the_summary(self):
        output = self.workflow()
        self.assertIn("3 confirmed", output)
        self.assertIn("https://github.com/example/railway/issues/148", output)

    def assert_children_once(self, result):
        for child in (147, 148, 149):
            self.assertEqual(result.count(f"[#{child}]"), 1)
            self.assertIn(ticket(child), result)

    def assert_conflict(self, result, number):
        self.assertIn(f"- Unverified parent for {ticket(number)}, expected {SPEC}. "
                      f"GitHub lists conflicting parents {OTHER}, {SPEC}. "
                      "Reconcile the links and retry.", result.splitlines())
        self.assertNotIn(f"standalone issue {OTHER}", result)

    def assert_missing(self, report, number):
        self.assertIn(f"- Missing ticket {ticket(number)}, expected {SPEC}. "
                      "Check the approved number and restore the missing work.", report.splitlines())

    def assert_detached(self, report, number):
        self.assertIn(f"- Missing parent for {ticket(number)}, expected {SPEC}. "
                      "Attach the ticket to the specification.", report.splitlines())

    def assert_misplaced(self, report, number):
        self.assertIn(f"- Wrong parent for {ticket(number)}, expected {SPEC}, found {OTHER}. "
                      "Move the ticket to the approved parent.", report.splitlines())

    def test_each_omission_can_be_reproduced_independently(self):
        self.pages[ISSUES][0][0] = issue(86, children=2)
        self.pages[CHILDREN] = [[issue(147), issue(148)]]
        self.assert_detached(self.run_report(), 149)
        with patch.dict(self.pages, {ISSUES: [self.pages[ISSUES][0], [issue(148)]]}):
            self.assert_missing(self.run_report(), 149)
        self.pages[ISSUES][1].append(issue(42, children=1))
        self.pages[OTHER_CHILDREN] = [[issue(149)]]
        self.assert_misplaced(self.run_report(), 149)

    def test_unrelated_read_failure_keeps_verified_membership(self):
        self.pages[ISSUES][0].append(issue(42, children=1))
        self.pages[OTHER_CHILDREN] = None
        result = self.run_report()
        self.assertIn(f"{SPEC} — 3 confirmed", result)
        self.assertIn(f"Incomplete for {OTHER}. Could not read sub-issues. Check access and retry.", result)
        self.assertNotIn(f"standalone issue {OTHER}", result)
        self.assertNotIn("private diagnostic", result)
        self.assert_children_once(result)

    def test_inaccessible_possible_parent_does_not_prove_detachment(self):
        self.pages[ISSUES] = [[issue(86, children=1), issue(147), issue(148), issue(42, children=1)]]
        self.pages[CHILDREN] = [[issue(147)]]
        self.pages[OTHER_CHILDREN] = None
        result = self.run_report()
        self.assertIn("1 confirmed", result)
        self.assertIn("Unverified parent for [#148]", result)
        self.assertNotIn("Missing parent", result)
        self.assert_missing(result, 149)

    def test_disputed_ticket_cannot_change_with_page_order(self):
        self.pages[ISSUES][0].append(issue(42, children=1))
        self.pages[OTHER_CHILDREN] = [[issue(149)]]
        result = self.run_report()
        self.assertIn("2 confirmed", result)
        self.assert_conflict(result, 149)
        self.assertNotIn("Wrong parent", result)
        self.pages[ISSUES][0].reverse()
        self.assertEqual(self.run_report(), result)

    def test_unlisted_child_needs_review_until_its_parent_is_disputed(self):
        result = self.run_report("86=147,148")
        self.assertIn("2 confirmed", result)
        review = f"- Review unlisted child {ticket(149)}. Check the approved breakdown."
        self.assertEqual(result.splitlines().count(review), 1)
        self.assertNotIn("Attach the ticket", result)

        self.pages[ISSUES][0].append(issue(42))
        self.pages[ISSUES][1][1]["parent_issue_url"] = f"https://api.github.com/{API}/42"
        disputed = self.run_report("86=147,148")
        self.assertIn("Incomplete", disputed)
        self.assertNotIn("Review unlisted child", disputed)
        self.assertIn(f"- Unverified parent for {ticket(149)}. "
                      f"GitHub lists conflicting parents {OTHER}, {SPEC}. "
                      "Reconcile the links and retry.", disputed.splitlines())

    def test_count_mismatch_has_its_own_reason_and_correction(self):
        self.pages[CHILDREN] = [[issue(147)]]
        result = self.run_report()
        self.assertIn(f"- Incomplete for {SPEC}. GitHub reports 3 children but returned 1. "
                      "Check the child list and retry.", result.splitlines())
        self.assertNotIn("Check access", result)
        self.assertNotIn("Missing", result)

    def test_child_listing_cannot_contradict_its_own_parent(self):
        self.pages[CHILDREN][1][1]["parent_issue_url"] = f"https://api.github.com/{API}/42"
        result = self.run_report()
        self.assertIn("Incomplete", result)
        self.assertIn(f"Incomplete for {SPEC}. Conflicting parent on {ticket(149)}.", result)
        self.assert_conflict(result, 149)
        self.assertNotIn("confirmed", result)

    def test_inconsistent_or_inaccessible_membership_is_incomplete(self):
        other = dict(issue(149), repository_url="https://api.github.com/repos/other/repo")
        for pages in ([[issue(147)]], [[issue(147), issue(148), other]], [], [None]):
            with self.subTest(pages=pages), patch.dict(self.pages, {CHILDREN: pages}):
                self.assertIn("Incomplete", self.run_report())
        with patch.dict(self.pages[ISSUES][0][0], {"sub_issues_summary": {"total": "three"}}):
            self.assertIn("Invalid child count", self.run_report())

    def test_issue_record_disputes_the_listed_parent(self):
        self.pages[ISSUES][0].append(issue(42))
        self.pages[ISSUES][0][1]["parent_issue_url"] = f"https://api.github.com/{API}/42"
        result = self.run_report()
        self.assertIn("Incomplete", result)
        self.assertIn("2 confirmed", result)
        self.assert_conflict(result, 147)

    def test_parent_named_only_in_issue_record_is_unverified(self):
        self.pages[ISSUES][0][0] = issue(86, children=2)
        self.pages[ISSUES][0].append(issue(42))
        self.pages[ISSUES][0][1]["parent_issue_url"] = f"https://api.github.com/{API}/42"
        self.pages[CHILDREN] = [[issue(148), issue(149)]]
        result = self.run_report()
        self.assertIn(f"Unverified parent for {ticket(147)}, expected {SPEC}. "
                      f"Could not verify the link to {OTHER}. Check access and retry.", result)
        self.assertNotIn(f"standalone issue {OTHER}", result)
        self.assertNotIn("Wrong parent", result)

    def test_foreign_or_malformed_parent_urls_are_never_rendered(self):
        for url in ("https://api.github.com/repos/other/repo/issues/42",
                    f"https://api.github.com/{API}/42?private"):
            with self.subTest(url=url):
                self.pages[ISSUES][0][1]["parent_issue_url"] = url
                result = self.run_report()
                self.assertIn(f"Unverified parent for {ticket(147)}", result)
                self.assertNotIn(url, result)
                self.assertNotIn(OTHER, result)

    def test_absent_specification_keeps_an_independently_verified_parent(self):
        self.pages[ISSUES] = [[issue(147), issue(149), issue(42, children=1)]]
        self.pages[OTHER_CHILDREN] = [[issue(149)]]
        result = self.run_report()
        self.assertIn(f"Incomplete for {SPEC}. Specification unavailable.", result)
        self.assertIn(f"- {ticket(149)} is linked to {OTHER}. "
                      f"Verify {SPEC} before changing links.", result.splitlines())
        self.assertIn(f"Unverified parent for {ticket(147)}, expected {SPEC}", result)
        self.assertIn(f"{ticket(148)} is absent from the issue list.", result)
        self.assertNotIn("Move the ticket", result)
        self.assertNotIn("Attach the ticket", result)
        self.assertNotIn("confirmed", result)

    def test_falsey_parent_values_never_confirm_or_detach_a_ticket(self):
        for value in ("", False, 0, None, [], {}):
            for listed in (True, False):
                with self.subTest(value=value, listed=listed):
                    self.pages[ISSUES] = [[issue(86, children=int(listed)),
                                           dict(issue(147), parent_issue_url=value)]]
                    self.pages[CHILDREN] = [[issue(147)]] if listed else [[]]
                    result = self.run_report("86=147")
                    self.assertIn("Incomplete", result)
                    self.assertIn(f"Unverified parent for {ticket(147)}, expected {SPEC}. "
                                  "Invalid parent reference. Check the issue and retry.", result)
                    self.assertNotIn("confirmed", result)
                    self.assertNotIn("Missing parent", result)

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
        self.pages[OTHER_CHILDREN] = [[issue(149)]]
        result = self.run_report()
        self.assert_missing(result, 147)
        self.assert_detached(result, 148)
        self.assert_misplaced(result, 149)

    def test_closed_child_and_all_pages_count_once_on_repeat(self):
        result = self.run_report()
        self.assertIn("3 confirmed", result)
        self.assert_children_once(result)
        self.assertIn("closed", result)
        self.assertNotIn("#80", result)
        self.assertEqual(self.run_report(), result)


if __name__ == "__main__":
    unittest.main()
