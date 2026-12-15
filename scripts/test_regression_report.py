"""Small positive and negative controls for the Actions evidence collector."""

import unittest

from regression_report import browser_count, report


LOG = """     Running tests/maryport_qualification.rs (target/test)
test qualification_generated_conflicts ... ignored, full release qualification
test qualification_eight_hour_endurance ... ignored, full release qualification
test routine_conflict_properties ... ok
test result: ok. 1 passed; 0 failed; 2 ignored; 0 measured; 0 filtered out
"""
SUITE = "tests/maryport_qualification.rs"


class RegressionReport(unittest.TestCase):
    def test_complete_run(self):
        self.assertEqual(report(LOG, {SUITE})["passed"], 1)

    def test_partial_or_unexpectedly_deferred_run(self):
        with self.assertRaises(ValueError):
            report(LOG, {SUITE, "tests/b02_cli.rs"})
        with self.assertRaises(ValueError):
            report(LOG.replace("1 passed", "0 passed"), {SUITE})
        with self.assertRaises(ValueError):
            report(LOG.replace("0 filtered", "1 filtered"), {SUITE})
        with self.assertRaises(ValueError):
            report(LOG.replace("qualification_generated_conflicts", "interlocking"), {SUITE})

    def test_browser_report_requires_executed_cases(self):
        required = {"tv | weather", "cab | weather"}
        tv = '<testcase classname="tv" name="weather"/>'
        cab = '<testcase classname="cab" name="weather"/>'
        suite = f"<testsuite>{tv}{cab}</testsuite>"
        self.assertEqual(browser_count(suite, required), 2)
        with self.assertRaises(ValueError):
            browser_count(suite, set())
        for tag in ("skipped", "failure", "error"):
            with self.assertRaises(ValueError):
                browser_count(suite.replace("/>", f"><{tag}/></testcase>", 1), required)
        # The count can stay the same while a feature loses its only check.
        for body in ("", tv, tv + tv, tv + cab.replace("weather", "sound")):
            with self.assertRaises(ValueError):
                browser_count(f"<testsuite>{body}</testsuite>", required)


if __name__ == "__main__":
    unittest.main()
