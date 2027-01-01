"""Exercise only the installed simulator, with a private home and no tool search path."""

import json
from pathlib import Path
import select
import socket
import subprocess
import tempfile
import unittest


BINARY = "target/release/model-railway-control"


class InstalledSimulator(unittest.TestCase):
    def setUp(self):
        home = tempfile.TemporaryDirectory()
        self.addCleanup(home.cleanup)
        self.env = dict(HOME=home.name, PATH="")

    def run_command(self, *args, data=None):
        return subprocess.check_output([BINARY, *args], input=data, env=self.env, timeout=30)

    def test_installed_scenarios_replay_byte_for_byte(self):
        for scenario in ("b00", "b01", "b02", "b03", "b04", "b05", "b06", "b07", "b09", "b11"):
            with self.subTest(scenario=scenario):
                report = self.run_command("simulate", f"tests/fixtures/{scenario}.json")
                self.assertTrue(report)
                self.assertEqual(self.run_command("replay", "-", data=report), report)
                print(f"Replayed {scenario} ({len(report)} bytes)")

    def test_generated_timetables_match_the_timed_reports(self):
        for trains in ("2", "4", "8", "16", "32", "64"):
            with self.subTest(trains=trains):
                scenario = self.run_command("benchmark-scenario", trains)
                report = self.run_command("simulate", "-", data=scenario)
                timed = self.run_command("benchmark-timetable", "-", data=scenario)
                self.assertEqual(json.loads(timed)["report"], json.loads(report))
                self.assertEqual(self.run_command("replay", "-", data=report), report)

    def test_missing_input_cannot_fall_back_to_a_fixture_elsewhere(self):
        result = subprocess.run([Path(BINARY).resolve(), "simulate", "tests/fixtures/b09.json"],
                                cwd=self.env["HOME"], env=self.env, timeout=5, capture_output=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(b"cannot open tests/fixtures/b09.json", result.stderr)
        self.assertEqual(result.stdout, b"")

    def test_b04_live_serves_the_installed_roster(self):
        args = [BINARY, "serve-withrottle", "tests/fixtures/b04_live.json", "127.0.0.1:0", "30000"]
        with subprocess.Popen(args, env=self.env, stderr=subprocess.PIPE) as server:
            try:
                self.assertTrue(select.select([server.stderr], [], [], 5)[0])
                line = server.stderr.readline().decode().strip()
                self.assertRegex(line, r"^WiThrottle listening on 127\.0\.0\.1:\d+$")
                with socket.create_connection(("127.0.0.1", int(line.split(":")[-1])), timeout=5) as client:
                    with client.makefile("rb") as replies:
                        self.assertEqual(replies.readline().strip(), b"VN2.0")
                        replies.readline()
                        roster = replies.readline()
                        self.assertIn(b"shunter", roster)
                        self.assertIn(b"main-train", roster)
            finally:
                server.kill()


if __name__ == "__main__":
    unittest.main()
