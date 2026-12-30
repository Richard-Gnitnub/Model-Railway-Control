"""Check the verification entry point without compiling a second copy of the railway."""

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


if __name__ == "__main__":
    unittest.main()
