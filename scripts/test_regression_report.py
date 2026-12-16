"""Small positive and negative controls for the Actions evidence collector."""

from pathlib import Path
import struct
from tempfile import TemporaryDirectory
import unittest
import zlib

from regression_report import browser_count, report, require_displays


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

    def test_duplicate_or_unidentified_cases_cannot_inflate_counts(self):
        with self.assertRaises(ValueError):
            report(LOG.replace("1 passed", "2 passed"), {SUITE})
        with self.assertRaises(ValueError):
            case = "test routine_conflict_properties ... ok"
            report(LOG.replace(case, case + "\n" + case).replace("1 passed", "2 passed"), {SUITE})

    def test_both_tv_sizes_are_required_for_every_hold(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            def chunk(name, body):
                return struct.pack(">I", len(body)) + name + body + struct.pack(">I", zlib.crc32(name + body))

            def image(width, height):
                header = struct.pack(">IIBBBBB", width, height, 1, 0, 0, 0, 0)
                rows = bytes((1 + width // 8) * height)
                return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header)
                        + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))

            hd, uhd = image(1920, 1080), image(3840, 2160)
            for stage in ("hold", "restart", "jam", "conflict", "loss", "braking-restart"):
                for size, pixels in (("1080p", hd), ("4k", uhd)):
                    path = root / f"r13-xo3-{stage}-{size}.png"
                    path.write_bytes(pixels)
            require_displays(root)
            for path in sorted(root.glob("*.png")):
                correct = path.read_bytes()
                swapped = hd if correct == uhd else uhd
                for damaged in (swapped, correct[:24], correct[:-12], correct[:-1] + b"\0"):
                    path.write_bytes(damaged)
                    with self.assertRaises(ValueError):
                        require_displays(root)
                path.unlink()
                with self.assertRaises(FileNotFoundError):
                    require_displays(root)
                path.write_bytes(correct)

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
        for body in ("", tv, tv + tv, tv + cab + tv, tv + cab.replace("weather", "sound")):
            with self.assertRaises(ValueError):
                browser_count(f"<testsuite>{body}</testsuite>", required)


if __name__ == "__main__":
    unittest.main()
