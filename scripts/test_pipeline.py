"""Check the verification entry point without compiling a second copy of the railway."""

import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest


class Profiles(unittest.TestCase):
    def verify(self, *args, result=""):
        with tempfile.TemporaryDirectory() as directory:
            cargo = Path(directory) / "cargo"
            cargo.write_text("""#!/bin/sh
echo "cargo $*"
case "$1" in
    fmt) exit 0 ;;
    test) echo "$TEST_RESULT" ;;
    *) exit 77 ;;
esac
""")
            cargo.chmod(0o755)
            env = dict(os.environ, PATH=directory + os.pathsep + os.environ["PATH"], TEST_RESULT=result)
            return subprocess.run(["./scripts/verify.sh", *args], env=env, text=True,
                                  stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=60)

    def test_quick_checks_sources_and_stops_before_build(self):
        run = self.verify("quick")
        self.assertIn("test_closed_child_and_all_pages_count_once_on_repeat", run.stdout)
        self.assertIn("cargo fmt --all -- --check", run.stdout)
        self.assertEqual(run.returncode, 0, run.stdout)

    def test_focused_selects_one_complete_target(self):
        result = "test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out"
        run = self.verify("focused", "b02_cli", result=result)
        self.assertIn("cargo test --locked --test b02_cli", run.stdout)
        self.assertEqual(run.returncode, 0, run.stdout)
        for bad in ("", result.replace("2 passed", "0 passed"), result.replace("0 ignored", "1 ignored"),
                    result.replace("0 filtered", "1 filtered")):
            with self.subTest(result=bad):
                self.assertNotEqual(self.verify("focused", "b02_cli", result=bad).returncode, 0)

    def test_invalid_profile_or_target_cannot_start_cargo(self):
        for args in (("unknown",), ("quick", "extra"), ("focused",), ("focused", "../b02_cli"),
                     ("focused", "--help"), ("focused", "absent_target")):
            with self.subTest(args=args):
                run = self.verify(*args)
                self.assertNotEqual(run.returncode, 0)
                self.assertNotIn("cargo ", run.stdout)


class VerificationWorkflow(unittest.TestCase):
    @staticmethod
    def workflow(filename):
        # Read the actual job graph using the hosted runner's standard Ruby YAML library.
        return json.loads(subprocess.check_output([
            "ruby", "-ryaml", "-rjson", "-e", 'puts YAML.safe_load_file(ARGV[0]).fetch("jobs").to_json',
            f".github/workflows/{filename}.yml",
        ], text=True))

    @classmethod
    def setUpClass(cls):
        cls.jobs = cls.workflow("bootstrap")

    def test_preflight_precedes_expensive_work(self):
        for name in ("simulation", "audit", "coverage"):
            with self.subTest(name=name):
                self.assertEqual(self.jobs[name].get("needs"), "preflight")
                self.assertNotIn("if", self.jobs[name])
        self.assertEqual(self.jobs["browser-guis"]["needs"], "simulation")
        self.assertNotIn("if", self.jobs["browser-guis"])
        commands = self.jobs["preflight"]["steps"][-1]["run"]
        self.assertIn("./scripts/verify.sh quick", commands.splitlines())
        development = self.workflow("development")["development"]
        self.assertEqual(commands, next(s["run"] for s in development["steps"] if s.get("name") == "Preflight"))

    def test_protected_check_refuses_every_incomplete_result(self):
        gate = self.jobs["bootstrap"]
        self.assertEqual(gate["name"], "Bootstrap checks")
        self.assertEqual(gate["if"], "always()")
        required = {"preflight", "simulation", "browser-guis", "audit", "coverage", "evidence"}
        self.assertEqual(set(gate["needs"]), required)
        check = next(s for s in gate["steps"] if s.get("name") == "Require every applicable check")
        bindings = {key: value.split(".")[1] for key, value in check["env"].items()}
        self.assertEqual(set(bindings.values()), required)
        success = dict.fromkeys(bindings, "success")
        subprocess.run(["bash", "-eu", "-c", check["run"]], env=success, check=True)
        for key in bindings:
            for state in ("failure", "cancelled", "skipped", ""):
                with self.subTest(job=key, result=state):
                    result = subprocess.run(["bash", "-eu", "-c", check["run"]], env={**success, key: state})
                    self.assertNotEqual(result.returncode, 0)

    def test_evidence_finishes_before_the_protected_gate_and_badges_publish_last(self):
        self.assertIn("evidence", self.jobs["bootstrap"]["needs"])
        self.assertIn("delivery", self.jobs["publish-badges"]["needs"])
        self.assertNotIn("bootstrap", self.jobs["evidence"]["needs"])

    def test_setup_is_separate_from_browser_assertions(self):
        for job in ("browser-guis", "coverage"):
            for step in self.jobs[job]["steps"]:
                if "node --test" in step.get("run", ""):
                    self.assertNotIn("install", step["name"].lower())
                if "rustup toolchain install" in step.get("run", ""):
                    self.assertTrue(step["name"].startswith("Install "))

    def test_development_evidence_identifies_target_and_excludes_skipped_time(self):
        from pipeline_report import report, summary

        start = "2026-12-30T12:00:00Z"
        end = "2026-12-30T12:00:07Z"
        env = dict(GITHUB_RUN_ID="123", GITHUB_RUN_ATTEMPT="1", GITHUB_SHA="a" * 40,
                   GITHUB_REPOSITORY="example/railway", SCOPE="development",
                   HEAD_SHA="a" * 40, TREE="f" * 40, TARGET="b02_cli")
        preflight = dict(name="Preflight", conclusion="skipped", started_at=end, completed_at=end)
        focused = dict(preflight, name="Focused regression")
        job = dict(id=17, name="Development checks", run_attempt=1, conclusion="failure",
                   started_at=start, completed_at=end, steps=[
                       dict(name="Set up job", conclusion="failure"), preflight, focused])
        failed = report([{"jobs": [job]}], env)
        self.assertIsNone(failed["feedback_seconds"])
        self.assertEqual(failed["tree"], env["TREE"])
        preflight.update(conclusion="cancelled", started_at=start)
        self.assertIsNone(report([{"jobs": [job]}], env)["feedback_seconds"])
        self.assertEqual(failed["focused"]["result"], "skipped")
        self.assertIsNone(failed["focused"]["seconds"])
        focused.update(started_at=start, conclusion="success")
        job.update(conclusion="success", steps=[focused])
        data = report([{"jobs": [job]}], env)
        self.assertEqual(data["focused"], dict(target="b02_cli", seconds=7, result="success"))
        self.assertIn("b02_cli", summary(data))

    def test_only_trusted_main_can_offer_the_browser_tested_package(self):
        delivery = self.jobs.get("delivery")
        self.assertIsNotNone(delivery, "The upload precedes browser checks and needs verified delivery")
        self.assertIn("bootstrap", delivery["needs"])
        steps = [s.get("name") for s in delivery["steps"]]
        self.assertLess(steps.index("Upload delivery record"), steps.index("Offer the reviewed package"))
        for condition in ("github.event_name == 'push'", "github.ref == 'refs/heads/main'",
                          "github.repository == 'Richard-Gnitnub/Model-Railway-Control'"):
            self.assertIn(condition, delivery["if"])
        self.assertNotIn("always()", delivery["if"])

        step = next(s for s in delivery["steps"] if s.get("name") == "Check the tested package")
        with tempfile.TemporaryDirectory() as directory:
            package = Path(directory) / "maryport.tar"
            package.write_bytes(b"independent simulator and TV fixture")
            digest = hashlib.sha256(package.read_bytes()).hexdigest()
            sha = "b" * 40
            env = dict(PATH=os.environ["PATH"], GITHUB_SHA=sha, MAIN_SHA=sha,
                       GITHUB_RUN_ID="123", GITHUB_RUN_ATTEMPT="2", BUILT_BY="123/2",
                       BUILT_SHA256=digest, TESTED_SHA256=digest)

            def check(**changes):
                return subprocess.run(["bash", "-euo", "pipefail", "-c", step["run"]],
                                      cwd=directory, env={**env, **changes}, capture_output=True)

            self.assertEqual(check().returncode, 0)
            for change in (dict(MAIN_SHA="c" * 40), dict(BUILT_BY="123/1"), dict(BUILT_BY="124/2"),
                           dict(TESTED_SHA256=""), dict(BUILT_SHA256="f" * 64)):
                with self.subTest(change=change):
                    self.assertNotEqual(check(**change).returncode, 0)
            package.write_bytes(b"another build")
            self.assertNotEqual(check().returncode, 0)
            package.unlink()
            self.assertNotEqual(check().returncode, 0)

    def test_compare_only_complete_first_attempts_with_matching_baseline(self):
        from pipeline_report import report, summary

        env = dict(GITHUB_RUN_ID="123", GITHUB_RUN_ATTEMPT="1", GITHUB_SHA="a" * 40,
                   GITHUB_REPOSITORY="example/railway", SCOPE="routine", GITHUB_EVENT_NAME="push",
                   HEAD_SHA="a" * 40, TREE="c" * 40, GITHUB_REF="refs/heads/main")
        jobs = [
            dict(name=name, started_at="2026-12-30T12:00:00Z",
                 completed_at=f"2026-12-30T12:{minutes:02d}:00Z", conclusion="success",
                 run_attempt=1, id=minutes)
            for name, minutes in [("Preflight", 2), ("Rust and offline regression", 5),
                                  ("Dependency audit", 3), ("Instrumented Rust coverage", 9),
                                  ("Browser GUI checks", 12)]
        ]
        result = report([{"jobs": jobs}], env)
        self.assertEqual(result["baseline"]["run"], 52787457621)
        self.assertEqual(result["baseline"]["elapsed_delta"], 720 - 1026)
        self.assertEqual(result["baseline"]["runner_delta"], 1860 - 1877)
        self.assertIn("Preflight missed", summary(result))
        self.assertIn("Routine missed", summary(result))
        jobs[0]["conclusion"] = "cancelled"
        self.assertNotIn("Preflight", report([{"jobs": jobs}], env)["goals"])
        jobs[0]["conclusion"] = "failure"
        self.assertIsNone(report([{"jobs": jobs}], env)["baseline"])
        jobs[0]["conclusion"] = "success"
        self.assertIsNone(report([{"jobs": jobs[:-1]}], env)["baseline"])

    def test_evidence_counts_parallel_jobs_and_preserves_failed_attempts(self):
        self.assertIn("evidence", self.jobs, "Keep measurements when verification fails")
        self.assertEqual(self.jobs["evidence"]["if"], "always()")

        def job(name, start, end, result, attempt=2, step=""):
            return dict(name=name, started_at=f"2026-12-30T12:00:{start:02d}Z",
                        completed_at=f"2026-12-30T12:00:{end:02d}Z", conclusion=result,
                        run_attempt=attempt, id=start + attempt * 100,
                        steps=[dict(name=step, conclusion=result)])

        jobs = [
            job("Preflight", 0, 4, "success"),
            job("Dependency audit", 5, 18, "failure", 1, "Set up job"),
            job("Dependency audit", 7, 13, "failure", step="Run cargo audit"),
            job("Rust and offline regression", 6, 24, "cancelled"),
            job("Instrumented Rust coverage", 9, 9, "skipped"),
            # Browser results deliberately absent.
        ]
        with tempfile.TemporaryDirectory() as directory:
            summary = Path(directory) / "summary.md"
            env = dict(os.environ, GITHUB_RUN_ID="123", GITHUB_RUN_ATTEMPT="2", GITHUB_SHA="a" * 40,
                       GITHUB_REPOSITORY="example/railway", GITHUB_STEP_SUMMARY=str(summary),
                       SCOPE="extended", GITHUB_EVENT_NAME="pull_request", HEAD_SHA="b" * 40, TREE="c" * 40)
            result = subprocess.run(["python3", "scripts/pipeline_report.py"], text=True, env=env,
                                    input=json.dumps([{"jobs": jobs}]), capture_output=True, check=True)
            report = json.loads(result.stdout)
            self.assertEqual(report["elapsed_seconds"], 24)
            self.assertEqual(report["runner_seconds"], 28)
            self.assertEqual(report["feedback_seconds"], 4)
            self.assertEqual(report["repeated_failures"], 1)
            self.assertIn("repeat failures +1", summary.read_text())
            self.assertIsNone(report["baseline"])
            self.assertEqual(report["commit"], "a" * 40)
            self.assertEqual(report["head"], "b" * 40)
            self.assertEqual([row["result"] for row in report["jobs"] if row["name"] == "Dependency audit"],
                             ["setup failure", "check failure"])
            for status in ("setup failure", "check failure", "cancelled", "skipped", "missing"):
                self.assertIn(status, summary.read_text())
            self.assertIn("https://github.com/example/railway/actions/runs/123", summary.read_text())


if __name__ == "__main__":
    unittest.main()
