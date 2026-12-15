"""Check the handbook's local links and the stable milestone index in CI."""

from pathlib import Path
import re
import unittest
from urllib.parse import unquote, urlsplit


ROOT = Path(__file__).resolve().parents[1]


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
