"""Check the verification entry point without compiling a second copy of the railway."""

import hashlib
import io
import json
import os
from pathlib import Path
import subprocess
import tarfile
import tempfile
import tomllib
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

    def setUp(self):
        self.env = dict(GITHUB_RUN_ID="123", GITHUB_RUN_ATTEMPT="1", GITHUB_SHA="a" * 40,
                        GITHUB_REPOSITORY="example/railway", SCOPE="routine", GITHUB_EVENT_NAME="push",
                        HEAD_SHA="a" * 40, TREE="c" * 40, PACKAGE_SHA256="d" * 64)
        self.checks = [
            dict(name=name, started_at="2026-12-30T12:00:00Z",
                 completed_at=f"2026-12-30T12:{minutes:02d}:00Z", conclusion="success",
                 run_id=123, head_sha="a" * 40, run_attempt=1, id=minutes)
            for name, minutes in [("Preflight", 2), ("Rust and offline regression", 5),
                                  ("Dependency audit", 3), ("Instrumented Rust coverage", 9),
                                  ("Browser GUI checks", 12)]
        ]

    def test_preflight_precedes_expensive_work(self):
        for name in ("simulation", "audit", "coverage"):
            with self.subTest(name=name):
                self.assertEqual(self.jobs[name].get("needs"), "preflight")
                self.assertNotIn("if", self.jobs[name])
        self.assertEqual(self.jobs["browser-guis"]["needs"], "simulation")
        self.assertNotIn("if", self.jobs["browser-guis"])

    def test_both_workflows_share_the_complete_preflight(self):
        for job in (self.jobs["preflight"], self.workflow("development")["development"]):
            commands = [s["run"] for s in job["steps"] if s.get("name") == "Preflight"]
            self.assertEqual(commands, ["sh scripts/preflight.sh"])
        recipe = Path("scripts/preflight.sh").read_text().splitlines()
        self.assertIn("set -eu", recipe)
        self.assertIn("git log -1 --format='Tested commit %H tree %T'", recipe)
        self.assertLess(recipe.index("./scripts/verify.sh quick"), recipe.index("python3 scripts/test_pipeline.py -v"))

    def test_executed_target_is_the_reported_target(self):
        jobs = self.workflow("development")
        job = jobs["development"]
        self.assertEqual(job["env"]["TARGET"], "${{ github.event_name == 'push' && 'b02_cli' || inputs.target }}")
        step = next(s for s in job["steps"] if s.get("name") == "Focused regression")
        self.assertNotIn("TARGET", step.get("env", {}))
        self.assertIn('focused "$TARGET"', step["run"])
        self.assertEqual(job["outputs"]["target"], "${{ env.TARGET }}")
        self.assertEqual(jobs["evidence"]["with"]["target"], "${{ needs.development.outputs.target }}")

    def test_rust_setup_failures_cannot_meet_preflight_target(self):
        from pipeline_report import report

        for job in (self.jobs["preflight"], self.workflow("development")["development"]):
            steps = [s for s in job["steps"] if "run" in s]
            install = next(s for s in steps if "cargo fmt --version" in s["run"])
            self.assertLess(steps.index(install), next(i for i, s in enumerate(steps) if s["name"] == "Preflight"))
            row = dict(self.checks[0], name=job["name"], conclusion="failure",
                       steps=[dict(name=install["name"], conclusion="failure")])
            scope = "routine" if job["name"] == "Preflight" else "development"
            result = report([{"jobs": [row]}], dict(self.env, SCOPE=scope))
            self.assertEqual(next(r for r in result["jobs"] if r["name"] == row["name"])["result"], "setup failure")
            self.assertIsNone(result["feedback_seconds"])
            self.assertNotIn("Preflight", result["goals"])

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

    def test_development_retry_keeps_focused_result_without_charging_time(self):
        from pipeline_report import report, summary

        env = dict(self.env, SCOPE="development", TARGET="b02_cli", GITHUB_RUN_ATTEMPT="2")
        preflight = self.checks[0]
        focus = dict(self.checks[1], name="Focused regression", started_at=preflight["completed_at"])
        job = dict(self.checks[1], name="Development checks", steps=[preflight, focus])
        copy = dict(job, run_attempt=2, id=51)
        data = report([{"jobs": [copy, job]}], env)
        self.assertTrue(data["complete"])
        self.assertEqual(data["focused"], dict(target="b02_cli", result="success", seconds=None))
        self.assertIn("Focused `b02_cli` — success", summary(data))
        self.assertIsNone(data["feedback_seconds"])
        self.assertIsNone(data["elapsed_seconds"])
        self.assertIsNone(data["runner_seconds"])
        self.assertFalse(data["goals"])
        missing = dict(job, steps=[preflight])
        self.assertFalse(report([{"jobs": [missing]}], dict(env, GITHUB_RUN_ATTEMPT="1"))["complete"])

    def test_dependency_downloads_precede_rust_checks(self):
        from pipeline_report import outcome

        development = self.workflow("development")["development"]
        for job, check in [(development, "Focused regression"),
                           (self.jobs["simulation"], "Verify committed source, replay, loopback and firmware logic"),
                           (self.jobs["coverage"], "Check policy and measure the candidate")]:
            steps = job["steps"]
            index = next(i for i, step in enumerate(steps) if step.get("name") == check)
            install = steps[index - 1]
            self.assertIn("cargo fetch --locked", install["run"])
            if job == self.jobs["coverage"]:
                self.assertIn("$RUNNER_TEMP/base", install["run"])
            failure = dict(name=install["name"], conclusion="failure")
            self.assertEqual(outcome(dict(conclusion="failure", steps=[failure])), "setup failure")
        audit = self.jobs["audit"]["steps"]
        before = audit[:next(i for i, step in enumerate(audit) if "cargo audit" in step.get("run", ""))]
        self.assertTrue(any(s.get("name", "").startswith("Install ") and "cargo fmt --version" in s.get("run", "")
                            for s in before))

    def test_rustsec_database_failures_and_findings_both_block_the_audit(self):
        from pipeline_report import outcome

        steps = self.jobs["audit"]["steps"]
        audit = next(s for s in steps if "cargo audit" in s.get("run", ""))
        self.assertNotIn("continue-on-error", audit)
        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory, "output")
            for status, diagnostic, expected in [
                (1, "error: couldn't fetch advisory database: network unavailable", "setup failure"),
                (1, "error: error loading advisory database: unreadable", "setup failure"),
                (1, "error: 1 vulnerability found!", "check failure"),
                (2, "error: invalid lockfile", "check failure"),
                (0, "Scanning Cargo.lock", "success"),
            ]:
                with self.subTest(diagnostic=diagnostic):
                    output.write_text("")
                    env = dict(os.environ, RUNNER_TEMP=directory, GITHUB_OUTPUT=str(output),
                               DIAGNOSTIC=diagnostic, STATUS=str(status))
                    stub = 'cargo() { echo "$*"; echo "$DIAGNOSTIC" >&2; return "$STATUS"; }\n'
                    result = subprocess.run(["bash", "-eo", "pipefail", "-c", stub + audit["run"]],
                                            env=env, text=True, capture_output=True)
                    self.assertEqual(result.returncode, status)
                    self.assertIn(diagnostic, result.stderr)
                    marked = output.read_text().strip() == "database_error=true"
                    self.assertEqual(marked, expected == "setup failure")
                    self.assertEqual(result.stdout.strip(), "audit --color never")
                    marker = steps[steps.index(audit) + 1]
                    self.assertEqual(marker["if"], f"failure() && steps.{audit['id']}.outputs.database_error == 'true'")
                    conclusion = "failure" if status else "success"
                    observed = [dict(name=audit["name"], conclusion=conclusion),
                                dict(name=marker["name"], conclusion="success" if marked else "skipped")]
                    self.assertEqual(outcome(dict(conclusion=conclusion, steps=observed)), expected)

    def test_failed_evidence_read_and_render_survive_a_successful_retry(self):
        from pipeline_report import report, summary

        job = self.workflow("evidence")["report"]
        for command in ("gh api", "scripts/pipeline_report.py"):
            step = next(s for s in job["steps"] if command in s.get("run", ""))
            with self.subTest(step=step["name"]):
                failed = dict(self.checks[0], id=71, name="evidence / " + job["name"], conclusion="failure",
                              steps=[dict(name=step["name"], conclusion="failure")])
                retry = [dict(j, run_attempt=2, id=j["id"] + 100) for j in self.checks]
                data = report([{"jobs": self.checks + [failed] + retry}], dict(self.env, GITHUB_RUN_ATTEMPT="2"))
                self.assertTrue(data["complete"])
                row = next(r for r in data["jobs"] if r["name"] == failed["name"])
                self.assertEqual((row["attempt"], row["result"]), (1, "evidence failure"))
                self.assertIn("evidence failure", summary(data))

    def build_package(self, root):
        step = next(s for s in self.jobs["simulation"]["steps"] if s.get("id") == "package")
        (root / "target/evidence").mkdir(parents=True)
        for path in ("target/release/model-railway-control", "target/tv-display/index.html"):
            (root / path).parent.mkdir()
            (root / path).write_bytes(b"test build of " + path.encode())
        env = dict(os.environ, GITHUB_WORKSPACE=str(Path.cwd()), GITHUB_OUTPUT=str(root / "outputs"))
        subprocess.run(["bash", "-euo", "pipefail", "-c", step["run"]], cwd=root, env=env, check=True)
        return env

    def test_standalone_archive_includes_every_operator_input(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            env = self.build_package(root)
            with tarfile.open(root / "target/maryport.tar") as package:
                examples = {"b00", "b01", "b02", "b03", "b04", "b05", "b06", "b07",
                            "b09", "b11", "b04_live", "maryport-braking-profile"}
                expected = {f"tests/fixtures/{name}.json" for name in examples}
                self.assertEqual(expected - set(package.getnames()), set(), "Missing standalone inputs")
                for name in expected:
                    self.assertEqual(package.extractfile(name).read(), Path(name).read_bytes(), name)
                expected.update({
                    "target/release/model-railway-control", "target/tv-display/index.html",
                    "target/evidence/BUILD.json", "target/evidence/SHA256SUMS",
                    "README.md", "THIRD_PARTY_NOTICES.md", "LICENSE",
                    "docs/start.md", "docs/reference.md", "docs/operations.md", "docs/bench.md",
                    "docs/effects.md", "docs/goods.md", "docs/protection.md", "docs/accessory-drill.md",
                    "docs/r13-automatic.md", "docs/r13-archive.md", "docs/maryport-r13-automatic.svg",
                    "docs/maryport-r13-signals.svg", "docs/maryport-cab-view-b.svg", "docs/maryport-cab-view-c.svg",
                })
                self.assertCountEqual(package.getnames(), expected)
                build = json.load(package.extractfile("target/evidence/BUILD.json"))
                commit, tree = subprocess.check_output(["git", "log", "-1", "--format=%H %T"], text=True).split()
                self.assertEqual(build, dict(
                    version=tomllib.loads(Path("Cargo.toml").read_text())["package"]["version"],
                    target="linux-x86_64", repository=env["GITHUB_REPOSITORY"], commit=commit, tree=tree,
                    run=env["GITHUB_RUN_ID"], attempt=env["GITHUB_RUN_ATTEMPT"],
                ))
                self.assertNotIn(b"matching source checkout", package.extractfile("docs/start.md").read())
                readme = package.extractfile("README.md").read().decode()
                self.assertIn("(docs/start.md#run-the-headless-simulation)", readme)
                self.assertIn("(docs/maryport-r13-automatic.svg)", readme)
                self.assertIn(f"(https://github.com/{env['GITHUB_REPOSITORY']}/blob/{commit}/docs/architecture/README.md)", readme)

    def test_browser_rejects_a_substitution_even_with_matching_package_checksums(self):
        step = next(s for s in self.jobs["browser-guis"]["steps"] if s.get("id") == "integrity")
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            env = self.build_package(root)
            binary = "target/release/model-railway-control"
            display = "target/tv-display/index.html"
            sums = "target/evidence/SHA256SUMS"
            with tarfile.open(root / "target/maryport.tar") as original:
                files = {name: original.extractfile(name).read() for name in original.getnames() if name != sums}
            env.update(BINARY_SHA256=hashlib.sha256((root / binary).read_bytes()).hexdigest(),
                       DISPLAY_SHA256=hashlib.sha256((root / display).read_bytes()).hexdigest())

            for changed, data in [(None, None), ("tests/fixtures/b09.json", None),
                                  ("tests/fixtures/maryport-braking-profile.json", b"{}"),
                                  (binary, b"another controller"), (display, b"another display"),
                                  ("target/evidence/BUILD.json", b"{}"), ("private.json", b"extra")]:
                with self.subTest(changed=changed), tempfile.TemporaryDirectory() as work:
                    candidate = files.copy()
                    if changed and data is None:
                        del candidate[changed]
                    elif changed:
                        candidate[changed] = data
                    candidate[sums] = "".join(f"{hashlib.sha256(value).hexdigest()}  {name}\n"
                                              for name, value in candidate.items()).encode()
                    path = Path(work, "maryport.tar")
                    with tarfile.open(path, "w") as archive:
                        for name, value in candidate.items():
                            entry = tarfile.TarInfo(name)
                            entry.size = len(value)
                            entry.mode = 0o755 if name == binary else 0o644
                            archive.addfile(entry, io.BytesIO(value))
                    env.update(EXPECTED=hashlib.sha256(path.read_bytes()).hexdigest(), RUNNER_TEMP=work)
                    result = subprocess.run(["bash", "-euo", "pipefail", "-c", step["run"]],
                                            cwd=work, env=env, text=True, capture_output=True)
                    if changed:
                        self.assertNotEqual(result.returncode, 0, f"Accepted substitution: {changed}")
                        self.assertIn(changed, result.stderr)
                        self.assertFalse(Path(work, "maryport").exists(), "Rejected archive was extracted")
                    else:
                        self.assertEqual(result.returncode, 0, result.stderr)

    def recheck_installation(self, root, installed, env):
        step = next(s for s in self.jobs["browser-guis"]["steps"] if s.get("id") == "reuse")
        return subprocess.run(["bash", "-euo", "pipefail", "-c", step["run"]],
                              cwd=root / "target", env=dict(env, MARYPORT_GUI_ROOT=str(installed)),
                              capture_output=True, text=True)

    def test_reuse_rejects_a_hard_link_to_an_unchanged_fixture(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            env = self.build_package(root)
            installed = root / "maryport"
            with tarfile.open(root / "target/maryport.tar") as archive:
                archive.extractall(installed, filter="data")
            fixture = installed / "tests/fixtures/b09.json"
            external = root / "external"
            external.hardlink_to(fixture)
            self.assertEqual(fixture.stat().st_nlink, 2)
            self.assertNotEqual(self.recheck_installation(root, installed, env).returncode, 0)
            self.assertTrue(fixture.samefile(external))
            external.unlink()
            result = self.recheck_installation(root, installed, env)
            self.assertEqual(result.returncode, 0, result.stderr)

    def test_reuse_rejects_links_to_identical_development_files(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            env = self.build_package(root)
            for name in (None, "tests/fixtures/b09.json", "tests/fixtures", "target/release/model-railway-control"):
                with self.subTest(link=name), tempfile.TemporaryDirectory() as work:
                    installed = Path(work, "maryport")
                    with tarfile.open(root / "target/maryport.tar") as archive:
                        archive.extractall(installed, filter="data")
                    if name:
                        path = installed / name
                        original = path.rename(Path(work, "external"))
                        path.symlink_to(original)
                    result = self.recheck_installation(root, installed, env)
                    if name:
                        self.assertNotEqual(result.returncode, 0, f"Accepted linked {name}")
                        self.assertTrue(path.is_symlink())
                    else:
                        self.assertEqual(result.returncode, 0, result.stderr)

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

        jobs, env = self.checks, self.env
        result = report([{"jobs": jobs}], env)
        self.assertEqual(result["baseline"]["run"], 52787457621)
        self.assertEqual(result["baseline"]["elapsed_delta"], 720 - 1026)
        self.assertEqual(result["baseline"]["runner_delta"], 1860 - 1877)
        self.assertEqual(result["baseline"]["feedback_delta"], 120 - 22)
        self.assertIn("First result +98 s", summary(result))
        extended = report([{"jobs": jobs}], dict(env, SCOPE="extended", GITHUB_EVENT_NAME="pull_request"))
        self.assertEqual(extended["baseline"]["feedback_delta"], 120 - 21)
        self.assertIn("Preflight missed", summary(result))
        self.assertIn("Routine missed", summary(result))
        jobs[0]["conclusion"] = "cancelled"
        self.assertNotIn("Preflight", report([{"jobs": jobs}], env)["goals"])
        jobs[0]["conclusion"] = "failure"
        self.assertIsNone(report([{"jobs": jobs}], env)["baseline"])
        jobs[0]["conclusion"] = "success"
        self.assertIsNone(report([{"jobs": jobs[:-1]}], env)["baseline"])

    def test_upload_diagnostics_then_refuse_incomplete_evidence(self):
        from pipeline_report import report

        steps = self.workflow("evidence")["report"]["steps"]
        self.assertEqual(steps[-2]["with"]["path"], "pipeline.json")
        gate = steps[-1]
        self.assertNotIn("if", gate)
        self.assertNotIn("continue-on-error", gate)

        def accepts(jobs, **changes):
            data = report([{"jobs": jobs}], dict(self.env, **changes))
            with tempfile.TemporaryDirectory() as directory:
                Path(directory, "pipeline.json").write_text(json.dumps(data))
                return subprocess.run(["bash", "-eu", "-c", gate["run"]], cwd=directory,
                                      capture_output=True).returncode == 0

        self.assertTrue(accepts(self.checks))
        self.assertFalse(accepts(self.checks, PACKAGE_SHA256=""))
        self.assertFalse(accepts(self.checks[:-1]))
        self.assertFalse(accepts(self.checks + self.checks[:1]))
        for changes in (dict(run_id=124), dict(head_sha="b" * 40), dict(run_attempt=2),
                        dict(completed_at=None), dict(conclusion="failure"), dict(conclusion="skipped")):
            with self.subTest(changes=changes):
                self.assertFalse(accepts(self.checks[:-1] + [dict(self.checks[-1], **changes)]))

    def test_partial_retry_counts_only_executed_jobs_and_keeps_gate_failures(self):
        from pipeline_report import report, summary

        # Run 52794498532 retried only the browser. GitHub copied earlier times under new IDs.
        previous = self.checks[:-1] + [dict(self.checks[-1], conclusion="cancelled")]
        for name, step in [("Bootstrap checks", "Require every applicable check"),
                           ("evidence / Record pipeline evidence", "Run actions/upload-artifact@abc")]:
            previous.append(dict(self.checks[0], name=name, id=len(previous) + 100, conclusion="failure",
                                 steps=[dict(name=step, conclusion="failure")]))
        retry = [dict(j, id=j["id"] + 200, run_attempt=2) for j in self.checks[:-1]]
        retry.append(dict(self.checks[-1], run_attempt=2, id=300,
                          started_at="2026-12-30T12:26:00Z", completed_at="2026-12-30T12:35:44Z"))
        env = dict(self.env, GITHUB_RUN_ATTEMPT="2")
        data = report([{"jobs": retry}, {"jobs": previous}], env)
        self.assertTrue(data["complete"])
        self.assertEqual(data["elapsed_seconds"], 584)
        self.assertEqual(data["runner_seconds"], 584)
        self.assertIsNone(data["feedback_seconds"])
        self.assertFalse(data["goals"])
        self.assertIsNone(data["baseline"])
        self.assertEqual(sum(r.get("carried", False) for r in data["jobs"]), 4)
        for label in ("cancelled", "carried", "Bootstrap checks", "evidence failure"):
            self.assertIn(label, summary(data))
        # A second real upload failure counts. A copied Bootstrap failure does not.
        retry.extend([dict(previous[-2], run_attempt=2, id=301),
                      dict(previous[-1], run_attempt=2, id=302, completed_at="2026-12-30T12:37:00Z")])
        data = report([{"jobs": previous + retry}], dict(env, GITHUB_RUN_ATTEMPT="3"))
        self.assertEqual(data["repeated_failures"], 1)
        self.assertIsNone(data["runner_seconds"])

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
