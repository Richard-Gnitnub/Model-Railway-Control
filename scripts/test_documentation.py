"""Check handbook links, the milestone index and the R13 signal plan in CI."""

from pathlib import Path
import re
import unittest
from urllib.parse import unquote, urlsplit
import xml.etree.ElementTree as ET


ROOT = Path(__file__).resolve().parents[1]
SIGNAL_PLAN = ROOT / "docs/maryport-r13-signals.svg"
SVG = "{http://www.w3.org/2000/svg}"
HREF = "{http://www.w3.org/1999/xlink}href"


def prose(path):
    fenced = False
    for line in path.read_text(encoding="utf-8").splitlines():
        if line.lstrip().startswith("```"):
            fenced = not fenced
        elif not fenced:
            yield line


def headings(path):
    for line in prose(path):
        if match := re.match(r"^#+ (.+)", line):
            yield re.sub(r"[^\w -]", "", match[1].lower()).replace(" ", "-")


def check_link(source, destination):
    url = urlsplit(destination)
    if url.scheme in ("https", "http", "mailto"):
        return
    target = (source.parent / unquote(url.path)).resolve() if url.path else source
    if not target.is_relative_to(ROOT) or not target.exists():
        raise ValueError(f"missing or external path {destination}")
    if url.fragment and target.suffix == ".md" and unquote(url.fragment) not in headings(target):
        raise ValueError(f"missing heading {destination}")


class Handbook(unittest.TestCase):
    def assert_signal_plan(self, plan):
        # The Up and Down trial at 8553051, with all seven signals at Stop.
        for symbol in ("stop", "ground-stop"):
            self.assertIsNotNone(plan.find(f".//*[@id='{symbol}']"))
        entries = []
        for group in plan.iter(f"{SVG}g"):
            if "signal" not in group.get("class", "").split():
                continue
            name = group.findtext(f"{SVG}title")
            self.assertEqual(group.findtext(f".//{SVG}text[@class='name']"), name)
            heads = group.findall(f".//{SVG}use[@class='head']")
            self.assertEqual(len(heads), 1, name)
            entries.append((group.get("id"), name, group.get("data-approach"),
                            group.get("data-protected"), heads[0].get(HREF)))
        self.assertCountEqual(entries, [
            ("platform-up", "Up platform starter", "down-platform", "down-platform-south", "#stop"),
            ("up-lift-out", "Up lift-out entry", "up-east", "up-ne-liftout", "#stop"),
            ("down-circuit", "Down main starter", "down-west", "down-t2-xo2", "#stop"),
            ("down-lift-out", "Down lift-out entry", "down-north", "down-ne-liftout", "#stop"),
            ("workington-shunt", "Workington shunt", "up-east", "xo3-lead", "#stop"),
            ("goods-entry", "Goods siding entry", "headshunt", "goods-siding", "#stop"),
            ("goods-exit", "Headshunt ground signal", "goods-siding", "headshunt", "#ground-stop"),
        ])

    def test_r13_signal_plan(self):
        self.assert_signal_plan(ET.parse(SIGNAL_PLAN).getroot())

    def test_r13_rejects_missing_or_reversed_down_entry(self):
        plan = ET.parse(SIGNAL_PLAN).getroot()
        down = plan.find(".//*[@id='down-lift-out']")
        down.set("data-approach", "down-east")
        with self.assertRaises(AssertionError):
            self.assert_signal_plan(plan)
        down.clear()
        with self.assertRaises(AssertionError):
            self.assert_signal_plan(plan)

    def test_r13_rejects_colour_light_in_place_of_ground_signal(self):
        plan = ET.parse(SIGNAL_PLAN).getroot()
        exit_head = plan.find(f".//*[@id='goods-exit']//{SVG}use[@class='head']")
        exit_head.set(HREF, "#stop")
        with self.assertRaises(AssertionError):
            self.assert_signal_plan(plan)

    def test_local_links_and_navigation(self):
        home = ROOT / "README.md"
        pages = [home, ROOT / "CONTRIBUTING.md", *ROOT.glob("docs/**/*.md")]
        destinations = set()
        for page in pages:
            for line in prose(page):
                for link in re.findall(r"\]\(([^)\s]+)\)", line):
                    with self.subTest(source=page.relative_to(ROOT), link=link):
                        check_link(page, link)
                    if page == home:
                        destinations.add(link.partition("#")[0])
        for target in ("start.md", "ROADMAP.md", "PROGRESS.md", "architecture/README.md",
                       "accessories/README.md", "accessories/B08-BOM-R02.xlsx"):
            self.assertIn("docs/" + target, destinations)

    def test_broken_link_and_moved_heading_are_detected(self):
        home = ROOT / "README.md"
        check_link(home, "docs/bench.md#b08-dcc-ex-adapter")
        for link in ("docs/missing-guide.md", "docs/bench.md#unknown-heading"):
            with self.assertRaises(ValueError):
                check_link(home, link)

    def test_milestones_are_present_once_with_evidence(self):
        rows = list(prose(ROOT / "docs/PROGRESS.md"))
        for stage in [f"B{i:02}" for i in range(12)] + ["P11"]:
            with self.subTest(stage=stage):
                entries = [row for row in rows if row.startswith(f"| {stage} |")]
                self.assertEqual(len(entries), 1)
                self.assertIn("](", entries[0])


if __name__ == "__main__":
    unittest.main()
