"""Check handbook links, milestones and the Maryport signal drawings in CI."""

from pathlib import Path
import re
import unittest
from urllib.parse import unquote, urlsplit
import xml.etree.ElementTree as ET


ROOT = Path(__file__).resolve().parents[1]
SIGNAL_PLAN = ROOT / "docs/maryport-r13-signals.svg"
CAB_STUDY = ROOT / "docs/maryport-cab-view-b.svg"
CAB_STUDY_C = ROOT / "docs/maryport-cab-view-c.svg"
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


class MaryportCabStudy(unittest.TestCase):
    study = CAB_STUDY

    def setUp(self):
        self.plan = ET.parse(self.study).getroot()

    def group(self, key):
        groups = self.plan.findall(f"{SVG}g[@id='{key}']")
        self.assertEqual(len(groups), 1, key)
        return groups[0]

    def assert_signal(self, key, name, symbols, seconds):
        group = self.group(key)
        names = [t.text for t in group.findall(f"{SVG}text") if "name" in t.get("class", "").split()]
        self.assertEqual(names, [name], key)
        heads = group.findall(f"{SVG}use")
        self.assertEqual([h.get(HREF) for h in heads], symbols, key)
        for symbol in symbols:
            self.assertIsNotNone(self.plan.find(f"{SVG}defs/{SVG}g[@id='{symbol[1:]}']"))
        link = group.find(f"{SVG}a")
        self.assertIsNotNone(link, key)
        self.assertEqual(link.get(HREF), f"https://www.youtube.com/watch?v=eGzymMjiMzs&t={seconds}s")
        minutes, seconds = divmod(seconds, 60)
        hours, minutes = divmod(minutes, 60)
        self.assertEqual(link.findtext(f"{SVG}text"), f"{hours}:{minutes:02}:{seconds:02}")
        return heads

    def test_carlisle_bound_running_signals(self):
        # Station diagram and the six corresponding views in the cab recording.
        for key, name, symbol, seconds in (
            ("approach", "MS48 · Down home", "#front-junction", 7336),
            ("up-main-back", "MS18 · back", "#reverse", 7379),
            ("ms31", "MS31 · back", "#reverse", 7404),
            ("ms47", "MS47 · face", "#black", 7505),
            ("ms45", "MS45 · face", "#black", 7506),
            ("up-approach", "MS14 · back", "#back-junction", 7534),
        ):
            with self.subTest(signal=key):
                self.assert_signal(key, name, [symbol], seconds)
        # The platform stays red while the through road clears.
        for key, colour in (("ms47", "#ff554b"), ("ms45", "#4af795")):
            self.assertEqual([c.get("fill") for c in self.group(key).findall(f"{SVG}circle")], [colour])

    def assert_disc_pairs(self):
        # Lever pairs from the 1992 diagram. No individual upper/lower assignment.
        faces = self.assert_signal("up-through-discs", "32 / 35 · faces", ["#disc"] * 2, 7362)
        backs = self.assert_signal("up-siding-discs", "33 / 36 · backs", ["#disc-rear"] * 2, 7368)
        for upper, lower in (faces, backs):
            self.assertEqual(upper.get("x"), lower.get("x"))
            self.assertLess(float(upper.get("y")), float(lower.get("y")))

        # Labels are centred on the turnouts. Check approach sides independently of spacing.
        labels = self.group("siding-connection").findall(f"{SVG}text")
        points = {t.text: float(t.get("x")) for t in labels if t.text in ("34A", "34B")}
        self.assertEqual(set(points), {"34A", "34B"})
        self.assertLess(float(faces[0].get("x")), points["34B"])
        self.assertLess(points["34B"], points["34A"])
        self.assertLess(points["34A"], float(backs[0].get("x")))

    def test_disc_pairs_on_opposing_approaches(self):
        self.assert_disc_pairs()

    def test_rejects_missing_disc(self):
        group = self.group("up-through-discs")
        group.remove(group.find(f"{SVG}use"))
        with self.assertRaises(AssertionError):
            self.assert_disc_pairs()

    def test_rejects_reversed_siding_discs(self):
        for disc in self.group("up-siding-discs").findall(f"{SVG}use"):
            disc.set(HREF, "#disc")
        with self.assertRaises(AssertionError):
            self.assert_disc_pairs()

    def test_rejects_siding_discs_beyond_turnout(self):
        for disc in self.group("up-siding-discs").findall(f"{SVG}use"):
            disc.set("x", "400")
        with self.assertRaises(AssertionError):
            self.assert_disc_pairs()


class MaryportCabStudyC(MaryportCabStudy):
    study = CAB_STUDY_C

    def assert_siting(self):
        # Owner-approved study C coordinates in SVG units. No surveyed distances.
        track = self.group("siding-connection").find(f"{SVG}path[@class='route']")
        self.assertIsNotNone(track)
        self.assertEqual(track.get("d"), "M61 757H903M302 579L455 757")
        for key, turnout, post, centres in (
            ("up-through-discs", "34B", "M249 582V645", [(249, 611), (249, 639)]),
            ("up-siding-discs", "34A", "M508 695V754", [(508, 696), (508, 724)]),
        ):
            group = self.group(key)
            self.assertIn(turnout, group.findtext(f"{SVG}title", ""))
            posts = group.findall(f"{SVG}path[@class='post']")
            self.assertEqual([p.get("d") for p in posts], [post], key)
            discs = group.findall(f"{SVG}use")
            self.assertEqual([(float(d.get("x")), float(d.get("y"))) for d in discs], centres, key)

    def test_posts_and_discs_close_to_points_34(self):
        self.assert_siting()

    def test_rejects_missing_post(self):
        group = self.group("up-through-discs")
        group.remove(group.find(f"{SVG}path[@class='post']"))
        with self.assertRaises(AssertionError):
            self.assert_siting()

    def test_rejects_previous_spacing_on_either_approach(self):
        # A complete post can drift back to B while still facing the right way.
        for key, x, post in (
            ("up-through-discs", "93", "M93 582V645"),
            ("up-siding-discs", "796", "M796 695V754"),
        ):
            with self.subTest(approach=key):
                self.plan = ET.parse(self.study).getroot()
                group = self.group(key)
                group.find(f"{SVG}path[@class='post']").set("d", post)
                for disc in group.findall(f"{SVG}use"):
                    disc.set("x", x)
                self.assert_disc_pairs()
                with self.assertRaises(AssertionError):
                    self.assert_siting()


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
        for target in ("start.md", "ROADMAP.md", "PROGRESS.md", "architecture/README.md", CAB_STUDY.name,
                       CAB_STUDY_C.name, "accessories/README.md", "accessories/B08-BOM-R02.xlsx"):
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
