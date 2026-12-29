"""Check handbook links, milestones and the Maryport drawings in CI."""

from math import dist
from pathlib import Path
import re
import unittest
from urllib.parse import unquote, urlsplit
import xml.etree.ElementTree as ET

from test_automatic_drawing import at_fraction, points


ROOT = Path(__file__).resolve().parents[1]
CAMERA_STUDY = ROOT / "docs/maryport-r13-camera.svg"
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
    disc_labels = ("32 / 35 · faces", "33 / 36 · backs")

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
        faces = self.assert_signal("up-through-discs", self.disc_labels[0], ["#disc"] * 2, 7362)
        backs = self.assert_signal("up-siding-discs", self.disc_labels[1], ["#disc-rear"] * 2, 7368)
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
    disc_labels = ("Faces to cab", "Backs to cab")

    def assert_disc_routes(self):
        # Agreed model assignments in physical top-to-bottom order on each post.
        # The 34A pair is seen from behind. Its top disc still reads to the headshunt.
        heads = self.group("up-through-discs").findall(f"{SVG}use")
        heads += self.group("up-siding-discs").findall(f"{SVG}use")
        routes = self.group("disc-routes").findall(f"{SVG}g")
        self.assertIsNotNone(self.plan.find(f"{SVG}defs/{SVG}marker[@id='shunt-arrow']"))
        expected = [
            ("32", "Top", "34B", "Along the Up Main towards the station", "M249 579H363"),
            ("35", "Bottom", "34B", "Across to the Up siding", "M249 579H302L455 757H835"),
            ("36", "Top", "34A", "Straight into the headshunt", "M508 757H115"),
            ("33", "Bottom", "34A", "Across to the Up Main towards Workington", "M508 757H455L302 579H102"),
        ]
        self.assertEqual(len(heads), len(expected))
        self.assertEqual(len(routes), len(expected))
        for head, row, (number, level, point, destination, path) in zip(heads, routes, expected):
            self.assertEqual(head.get("aria-labelledby"), f"name-{number}")
            self.assertEqual(row.get("id"), f"route-{number}")
            self.assertEqual(row.get("aria-labelledby"), f"name-{number}")
            ring = row.find(f"{SVG}circle[@class='ring']")
            self.assertIsNotNone(ring)
            self.assertEqual((ring.get("cx"), ring.get("cy")), (head.get("x"), head.get("y")))
            self.assertEqual(row.findtext(f"{SVG}title[@id='name-{number}']"),
                             f"{number} · {level} disc at {point} · {destination}")
            labels = [(t.get("class"), t.text) for t in row.findall(f"{SVG}text")]
            self.assertEqual(labels, [("lever", number), ("number", number), ("level", level),
                                      ("destination", destination)])
            trace = row.find(f"{SVG}path[@class='trace']")
            self.assertIsNotNone(trace)
            self.assertEqual(trace.get("d"), path, number)
            self.assertEqual(trace.get("marker-end"), "url(#shunt-arrow)")

    def test_ground_semaphore_routes(self):
        self.assert_disc_routes()

    def test_rejects_missing_shunt(self):
        routes = self.group("disc-routes")
        routes.remove(routes.find(f"{SVG}g[@id='route-35']"))
        with self.assertRaises(AssertionError):
            self.assert_disc_routes()

    def test_rejects_swapped_siding_levers(self):
        top, bottom = self.group("up-siding-discs").findall(f"{SVG}use")
        top.set("aria-labelledby", "name-33")
        bottom.set("aria-labelledby", "name-36")
        with self.assertRaises(AssertionError):
            self.assert_disc_routes()

    def test_rejects_headshunt_label_on_main_line_exit(self):
        row = self.group("disc-routes").find(f"{SVG}g[@id='route-33']")
        row.find(f"{SVG}text[@class='destination']").text = "Straight into the headshunt"
        with self.assertRaises(AssertionError):
            self.assert_disc_routes()

    def test_rejects_straight_trace_for_siding_entry(self):
        row = self.group("disc-routes").find(f"{SVG}g[@id='route-35']")
        row.find(f"{SVG}path[@class='trace']").set("d", "M249 579H363")
        with self.assertRaises(AssertionError):
            self.assert_disc_routes()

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


class MaryportDrawings(unittest.TestCase):
    def test_readme_badge_and_self_contained_artwork(self):
        home = (ROOT / "README.md").read_text()
        repo = "Richard-Gnitnub/Model-Railway-Control"
        for name in ("Rust", "JavaScript", "CSS"):
            image = f"https://raw.githubusercontent.com/{repo}/coverage-badges/{name.lower()}.svg"
            report = f"https://github.com/{repo}/tree/coverage-badges"
            self.assertIn(f"[![{name} line coverage]({image})]({report})", home)
        for file in ("maryport-r13-camera.svg", "architecture/system.svg"):
            with self.subTest(file=file):
                root = ET.parse(ROOT / "docs" / file).getroot()
                self.assertTrue(root.get("viewBox"))
                ids = [node.get("id") for node in root.iter() if node.get("id")]
                self.assertEqual(len(set(ids)), len(ids))
                for ref in root.iter(SVG + "use"):
                    self.assertIn(ref.get(HREF), {"#" + key for key in ids})
                for key in root.get("aria-labelledby", "").split():
                    self.assertIn(key, ids)

    def element(self, root, tag, key):
        matches = root.findall(f".//{SVG}{tag}[@id='{key}']")
        self.assertEqual(len(matches), 1, key)
        return matches[0]

    def assert_architecture(self, drawing):
        # Retain the original README's control paths, including return paths.
        lanes = {
            "virtual": "cab-core plan-core core-sim sim-core core-tv core-log log-core",
            "bench": "core-station station-core power-station station-rail rail-monitor monitor-station",
            "proposed": "station-nodes nodes-gear gear-nodes",
        }
        for lane, links in lanes.items():
            self.element(drawing, "marker", "arrow-" + lane)
            for key in links.split():
                for endpoint in key.split("-"):
                    self.element(drawing, "g", endpoint)
                path = self.element(drawing, "path", key)
                self.assertTrue(path.get("d"), key)
                self.assertIn(lane, path.get("class", "").split(), key)
                self.assertEqual(path.get("marker-end"), f"url(#arrow-{lane})", key)

    def test_architecture_and_readme(self):
        self.assertIn("](docs/architecture/README.md)", (ROOT / "README.md").read_text())
        guide = (ROOT / "docs/architecture/README.md").read_text()
        self.assertRegex(guide, r"!\[[^\]]+\]\(system\.svg\)")
        self.assert_architecture(ET.parse(ROOT / "docs/architecture/system.svg").getroot())

    def test_rejects_missing_or_live_bench_feedback(self):
        drawing = ET.parse(ROOT / "docs/architecture/system.svg").getroot()
        feedback = self.element(drawing, "path", "monitor-station")
        feedback.set("class", "virtual")
        feedback.set("marker-end", "url(#arrow-virtual)")
        with self.assertRaises(AssertionError):
            self.assert_architecture(drawing)
        feedback.clear()
        with self.assertRaises(AssertionError):
            self.assert_architecture(drawing)

    def camera_map(self):
        drawing = ET.parse(CAMERA_STUDY).getroot()
        return self.element(drawing, "g", "map")

    def assert_coverage(self, plan):
        def rect(key):
            shape = self.element(plan, "rect", key)
            return tuple(float(shape.get(k)) for k in ("x", "y", "width", "height"))

        def position(key):
            mark = self.element(plan, "use", key)
            self.assertEqual(mark.get(HREF), "#lens" if key.startswith("camera-") else "#spot")
            return float(mark.get("x")), float(mark.get("y"))

        def in_field(key, camera, location):
            x, y, w, h = fields[camera]
            px, py = location
            self.assertTrue(x <= px <= x + w and y <= py <= y + h, (key, location))

        # Always compare against the cab drawing, never the overlay's own rails.
        cab = ET.parse(ROOT / "tools/tv-display/maryport-r13.svg").getroot()
        track = {}
        for tag in ("polyline", "polygon"):
            for shape in cab.iter(SVG + tag):
                key = shape.get("id")
                track[key] = points(shape)
                self.assertEqual(points(self.element(plan, tag, key)), track[key], key)

        fields = {"A": (0, 250, 1350, 1800), "B": (770, 0, 1800, 1350),
                  "C": (1990, 250, 1350, 1800), "D": (1540, 1400, 1800, 1350)}
        for camera, (x, y, w, h) in fields.items():
            self.assertEqual(rect("field-" + camera), fields[camera])
            self.assertEqual(position("camera-" + camera), (x + w / 2, y + h / 2))
        self.assertEqual(rect("blind-return"), (0, 2050, 1540, 700))

        # A1 is MS48 at 3200 mm along Down East. A4 is short of the headshunt end.
        ms48 = at_fraction(track["down-east"], 3200 / 4763)
        spots = {
            "A1": ms48, "A2": track["xo3-lead"][0], "A3": track["xo3-lead"][-1],
            "A4": (307, 1930.03), "A5": track["down-t1-xo1"][0], "A6": track["xo1-lead"][-1],
            "B1": track["down-platform"][0], "B2": track["down-platform"][-1],
            "B3": (2390.53, 445.97), "C1": track["down-t2-xo2"][0], "C2": track["xo2-lead"][-1],
            "C3": track["down-ne-liftout"][0], "D1": track["up-ne-liftout"][-1],
        }
        for key, expected in spots.items():
            actual = position(key)
            self.assertLessEqual(dist(expected, actual), 1, key)
            in_field(key, key[0], actual)

        for key, camera, block in (
            ("L1", "A", "goods-siding"), ("L2", "B", "goods-siding"), ("L3", "A", "headshunt"),
            ("L4", "B", "down-platform"), ("L5", "D", "down-ne-liftout"), ("L6", "D", "up-ne-liftout"),
        ):
            line = self.element(plan, "polyline", key)
            self.assertEqual(line.get("data-camera"), camera, key)
            section = points(line)
            self.assertGreaterEqual(len(section), 2, key)
            rail = track[block]
            self.assertTrue(any(rail[i:i + len(section)] in (section, section[::-1])
                                for i in range(len(rail))), key)
            for location in section:
                in_field(key, camera, location)

    def test_camera_coverage_on_r13(self):
        self.assert_coverage(self.camera_map())

    def test_rejects_missing_or_misplaced_ms48_spot(self):
        plan = self.camera_map()
        spot = self.element(plan, "use", "A1")
        spot.set("x", "235")  # Near the adjacent Up road, still inside camera A.
        with self.assertRaises(AssertionError):
            self.assert_coverage(plan)
        spot.clear()
        with self.assertRaises(AssertionError):
            self.assert_coverage(plan)

    def assert_t2(self, drawing):
        plan = self.element(drawing, "g", "map")
        cab = ET.parse(ROOT / "tools/tv-display/maryport-r13.svg").getroot()
        # Use the R13 model lengths. The 500 mm run starts at C1.
        for key, road, fraction in (
            ("t2-ms47", "down-platform-north", 135 / 525),
            ("t2-e", "down-t2-xo2", 1),
            ("t2-m", "down-north", (500 - 43) / 1302),
            ("t2-stop", "down-north", (1302 - 100) / 1302),
        ):
            rail = points(self.element(cab, "polyline", road))
            mark = self.element(plan, "use", key)
            self.assertNotIn("transform", mark.attrib, key)
            position = tuple(float(mark.get(axis)) for axis in "xy")
            self.assertLess(dist(position, at_fraction(rail, fraction)), 0.1, key)

        profile = self.element(drawing, "g", "t2-profile")
        self.assertNotIn(profile, plan.iter())
        # The straightened profile measures from the Down platform stop at B2.
        for key, mm in (("b2", 0), ("ms47", 135), ("c1", 525), ("e", 568),
                        ("m", 1025), ("stop", 1770), ("c3", 1870)):
            line = self.element(profile, "line", "axis-" + key)
            self.assertNotIn("transform", line.attrib, key)
            self.assertEqual((float(line.get("x1")), float(line.get("x2"))), (mm, mm), key)
        train = profile.find(f"{SVG}rect[@id='t2-set']")
        self.assertIsNotNone(train)
        self.assertNotIn("transform", train.attrib)
        self.assertEqual(float(train.get("x")), 568 + 28)
        self.assertEqual(float(train.get("width")), 1174)
        text = " ".join("".join(node.itertext()) for node in profile.iter(SVG + "text"))
        text = " ".join(text.split())
        for value in ("135", "43", "500", "28", "100", "1,174"):
            self.assertRegex(text, rf"(?<![\d,]){value} mm\b")
        for mm in (135, 525, 568, 596, 1025, 1770, 1870):
            self.assertIn(f"+{mm:,}", text)
        self.assertIn("beyond 1,742 mm", text)
        self.assertIn("Sectional release remains observation only", text)

    def test_t2_marks_clearance_and_stopping_margins(self):
        self.assert_t2(ET.parse(CAMERA_STUDY).getroot())

    def test_rejects_missing_boundary_or_boundary_at_turnout(self):
        drawing = ET.parse(CAMERA_STUDY).getroot()
        boundary = self.element(drawing, "use", "t2-e")
        turnout = self.element(drawing, "use", "C1")
        for axis in "xy":
            boundary.set(axis, turnout.get(axis))
        with self.assertRaises(AssertionError):
            self.assert_t2(drawing)
        boundary.clear()
        with self.assertRaises(AssertionError):
            self.assert_t2(drawing)

    def test_rejects_wrong_measurement_origin_or_tail_at_boundary(self):
        drawing = ET.parse(CAMERA_STUDY).getroot()
        mark = self.element(drawing, "line", "axis-m")
        for axis in ("x1", "x2"):
            mark.set(axis, str(568 + 500))  # Wrong origin E instead of C1.
        with self.assertRaises(AssertionError):
            self.assert_t2(drawing)
        drawing = ET.parse(CAMERA_STUDY).getroot()
        self.element(drawing, "rect", "t2-set").set("x", "568")
        with self.assertRaises(AssertionError):
            self.assert_t2(drawing)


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
        pages.extend([ROOT / "AGENTS.md", *ROOT.glob(".agents/skills/*/SKILL.md")])
        destinations = set()
        for page in pages:
            for line in prose(page):
                for link in re.findall(r"\]\(([^)\s]+)\)", line):
                    with self.subTest(source=page.relative_to(ROOT), link=link):
                        check_link(page, link)
                    if page == home:
                        destinations.add(link.partition("#")[0])
        for target in ("start.md", "ROADMAP.md", "PROGRESS.md", "architecture/README.md", CAB_STUDY.name,
                       CAB_STUDY_C.name, "accessories/README.md", "accessories/B08-BOM-R02.xlsx",
                       "maryport-r13-camera.svg", "camera-study.md"):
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
