"""Keep the automatic plan aligned with R13, Study D and the Study C ground discs."""

from copy import deepcopy
from math import dist
from pathlib import Path
import re
import unittest
import xml.etree.ElementTree as ET


ROOT = Path(__file__).resolve().parents[1]
DRAWING = "docs/maryport-r13-automatic.svg"
SVG = "{http://www.w3.org/2000/svg}"
HREF = "{http://www.w3.org/1999/xlink}href"

# Chainage fractions on the approved A-to-B rails, independent of the renderer.
# MS31 is 135 mm into the south approach towards A, MS47 towards B in the north.
POSTS = {
    "ms14": ("up-north", 0, ["MS14", "Up home"]),
    "ms18": ("up-west", 0, ["MS18", "Up Through"]),
    "platform-up": ("down-platform-south", 390 / 525, ["MS31", "Up starter"]),
    "down-circuit": ("down-west", 1, ["MS45", "Down Through"]),
    "ms47": ("down-platform-north", 135 / 525, ["MS47", "Down starter"]),
    "ms48": ("down-east", 3200 / 4763, ["MS48", "Down home"]),
    "up-lift-out": ("up-east", 0, ["Up entry", "from East"]),
    "down-lift-out": ("down-north", 1, ["Down entry", "from North"]),
    "post-34A": ("goods-siding", 1, ["34A", "36", "33"]),
    "post-34B": ("up-east", 1, ["34B", "32", "35"]),
}

# Rail, A-to-B fraction, margin to signal in mm. No stop on the deck at MS14.
STOPS = {
    "platform-up": ("down-platform", 0, 135),
    "ms47": ("down-platform", 1, 135),
    "ms48": ("down-east", 3065 / 4763, 135),
    "up-lift-out": ("up-east", 135 / 3486, 135),
    "down-lift-out": ("down-north", 1202 / 1302, 100),
}

# Study D equipment, independent of which routes the timed session books.
TWO = {"platform-up", "ms47"}
THREE = {"ms14", "ms48", "ms18", "down-circuit", "up-lift-out", "down-lift-out"}
FEATHERS = {"ms14": "the platform", "ms48": "Down Through"}


def points(rail):
    return [tuple(map(float, pair.split(","))) for pair in rail.get("points").split()]


def at_fraction(rail, fraction):
    """Follow the centreline, including curves, from end A."""
    if fraction == 0:
        return rail[0]
    if fraction == 1:
        return rail[-1]
    segments = list(zip(rail, rail[1:]))
    remaining = sum(dist(a, b) for a, b in segments) * fraction
    for a, b in segments:
        length = dist(a, b)
        if remaining <= length:
            return tuple(x + (y - x) * remaining / length for x, y in zip(a, b))
        remaining -= length
    raise AssertionError("Location beyond rail")


def labels(group):
    return [node.text for node in group.findall(SVG + "text")]


class AutomaticDrawing(unittest.TestCase):
    def setUp(self):
        self.plan = ET.parse(ROOT / DRAWING).getroot()
        self.cab = ET.parse(ROOT / "tools/tv-display/maryport-r13.svg").getroot()
        self.rails = {node.get("id"): points(node) for node in self.cab.iter(SVG + "polyline")}

    def element(self, key):
        matches = self.plan.findall(f".//*[@id='{key}']")
        self.assertEqual(len(matches), 1, key)
        return matches[0]

    def assert_readme(self, home):
        self.assertRegex(home, r"!\[[^\]]+\]\(" + re.escape(DRAWING) + r"\)")
        self.assertIn("[Study D](docs/r13-automatic.md)", home)
        self.assertIn("the platform at MS14 and Down Through at MS48", " ".join(home.split()))
        self.assertIn("135 mm before the signals, except at the Down lift-out entry "
                      "where the margin is 100 mm", " ".join(home.split()))
        rows = re.findall(r"^\| (?:Up|Down) \|.*$", home, re.MULTILINE)
        self.assertCountEqual(rows, ["| Up | MS14 | MS31 | Workington | East |",
                                     "| Down | MS48 | MS47 | Carlisle | North |"])
        commands = [line.split() for line in home.replace("\\\n", " ").splitlines()
                    if "serve-maryport" in line.split()]
        self.assertEqual(len(commands), 1)
        launch, = commands
        self.assertEqual(launch[1:3], ["serve-maryport", "target/tv-display/index.html"])
        self.assertEqual(launch[4], "3000")
        self.assertEqual(launch[5:], ["--r13-automatic"])
        archived = r"r13-(?:up-down|platform-loop|study-c)|maryport-r13|signalled-timetable|operating-session"
        self.assertNotRegex(home, rf"--(?:{archived})\b")

    def test_readme_embeds_the_current_plan(self):
        self.assert_readme((ROOT / "README.md").read_text(encoding="utf-8"))

    def test_rejects_stale_readme(self):
        home = (ROOT / "README.md").read_text(encoding="utf-8")
        for current, stale in ((DRAWING, "docs/maryport-r13-signals.svg"),
                               ("Down Through at MS48", "the platform at MS48"),
                               ("3000", "550"), ("135 mm", "200 mm"), ("100 mm", "135 mm"),
                               ("MS47", "MS45"), ("--r13-automatic", "--r13-platform-loop")):
            with self.subTest(stale=stale), self.assertRaises(AssertionError):
                self.assert_readme(home.replace(current, stale))

    def test_standalone_accessible_drawing(self):
        ids = [node.get("id") for node in self.plan.iter() if node.get("id")]
        self.assertEqual(len(ids), len(set(ids)))
        self.assertEqual(self.plan.get("role"), "img")
        names = self.plan.get("aria-labelledby", "").split()
        self.assertEqual([self.element(key).tag for key in names], [SVG + "title", SVG + "desc"])
        for key in names:
            self.assertTrue(self.element(key).text.strip())
        for node in self.plan.iter():
            self.assertNotIn(node.tag, [SVG + "script", SVG + "image", SVG + "foreignObject"])
            if node.tag == SVG + "use":
                self.assertIn(node.get(HREF), {"#post", "#disc", "#two-aspect", "#three-aspect",
                                               "#position-4", "#stop-marker"})
                self.element(node.get(HREF)[1:])

    def assert_geometry(self):
        for tag in ("polygon", "polyline"):
            expected = {e.get("id"): points(e) for e in self.cab.iter(SVG + tag)}
            actual = {e.get("id"): points(e) for e in self.plan.iter(SVG + tag)}
            self.assertEqual(actual, expected, tag)
        overrun = self.cab.find(f".//{SVG}line[@id='overrun']")
        self.assertEqual(self.element("overrun").attrib, overrun.attrib)
        for node in self.plan.iter():
            if node.tag in (SVG + "g", SVG + "polyline", SVG + "polygon", SVG + "use"):
                self.assertNotIn("transform", node.attrib, node.get("id"))

    def assert_posts(self):
        signals = self.element("signals")
        self.assertCountEqual([node.get("id") for node in signals.findall(SVG + "g")], POSTS)
        # One location per post, four discs, eight heads, two dark feathers and a lit key.
        # The five stop markers also have a key.
        self.assertEqual(len(list(self.plan.iter(SVG + "use"))), len(POSTS) + 4 + 8 + 2 + 1 + len(STOPS) + 1)
        for key, (road, fraction, expected) in POSTS.items():
            group = self.element(key)
            self.assertEqual(labels(group), expected, key)
            name = expected[0].replace(" entry", " lift-out entry")
            self.assertIn(name, group.findtext(SVG + "title", ""), key)
            mark, *symbols = group.findall(SVG + "use")
            self.assertEqual(mark.get(HREF), "#post", key)
            position = at_fraction(self.rails[road], fraction)
            stem = group.find(SVG + "line")
            for node, suffix in ((mark, ""), (stem, "1")):
                drawn = tuple(float(node.get(axis + suffix)) for axis in "xy")
                self.assertLess(dist(drawn, position), 0.1, key)
            if key.startswith("post-"):
                discs = symbols
                self.assertEqual([d.get(HREF) for d in discs], ["#disc", "#disc"], key)
                numbers = group.findall(f"{SVG}text[@class='number']")
                self.assertEqual([n.text for n in numbers], expected[1:], key)
                self.assertLess(float(discs[0].get("y")), float(discs[1].get("y")), key)
                for disc, number in zip(discs, numbers):
                    self.assertEqual(disc.get("x"), number.get("x"), key)
                    self.assertLess(abs(float(disc.get("y")) - float(number.get("y"))), 24, key)
            else:
                self.assertIn(key, TWO | THREE)
                count = "two" if key in TWO else "three"
                expected = [("head", f"#{count}-aspect")]
                title = group.findtext(SVG + "title")
                self.assertIn(count.capitalize() + " aspects", title, key)
                if key in FEATHERS:
                    expected.insert(0, ("feather", "#position-4"))
                    self.assertIn("Feather for " + FEATHERS[key], title, key)
                self.assertEqual([(s.get("class"), s.get(HREF)) for s in symbols], expected, key)
                for symbol in symbols:
                    for axis in "xy":
                        self.assertEqual(symbol.get(axis), stem.get(axis + "2"), key)

    def assert_stops(self):
        symbol = self.element("stop-marker")
        self.assertEqual(labels(symbol), ["S"])
        square = symbol.find(SVG + "rect")
        self.assertIsNotNone(square)
        size = float(square.get("width"))
        self.assertGreater(size, 0)
        self.assertEqual(float(square.get("height")), size)
        for axis in "xy":
            self.assertEqual(float(square.get(axis)), -size / 2)
        key = self.element("stop-key")
        self.assertEqual(key.find(SVG + "use").get(HREF), "#stop-marker")
        self.assertEqual(labels(key), ["Stop markers · 135 mm, except Down entry 100 mm"])
        groups = self.element("stops").findall(SVG + "g")
        self.assertCountEqual([g.get("id") for g in groups], ["stop-" + name for name in STOPS])
        for name, (road, fraction, margin) in STOPS.items():
            group = self.element("stop-" + name)
            title = group.findtext(SVG + "title", "")
            self.assertIn(POSTS[name][2][0], title, name)
            self.assertIn(f"{margin} mm before signal", title, name)
            mark = group.find(SVG + "use")
            self.assertIsNotNone(mark, name)
            self.assertEqual(mark.get(HREF), "#stop-marker", name)
            drawn = tuple(float(mark.get(axis)) for axis in "xy")
            self.assertLess(dist(drawn, at_fraction(self.rails[road], fraction)), 0.1, name)

    def assert_heads(self):
        for head, lenses in (("two-aspect", ["green", "red"]),
                             ("three-aspect", ["green", "yellow", "red"])):
            lamps = self.element(head).findall(SVG + "circle")
            self.assertEqual([lamp.get("class") for lamp in lamps], lenses, head)
            heights = [float(lamp.get("cy")) for lamp in lamps]
            self.assertEqual(heights, sorted(set(heights)), head)
        # Position 4 rises to the right as seen by the approaching driver.
        lights = self.element("position-4").findall(SVG + "circle")
        self.assertEqual(len(lights), 5)
        points = [(float(lamp.get("cx", "0")), float(lamp.get("cy"))) for lamp in lights]
        for (x, y), (next_x, next_y) in zip(points, points[1:]):
            self.assertGreater(next_x, x)
            self.assertEqual(next_x - x, y - next_y)
        key = self.element("feather-routes")
        self.assertEqual(key.find(SVG + "use").get(HREF), "#position-4")
        self.assertEqual(labels(key), ["Feather lit", "MS14 · Platform", "MS48 · Down Through"])

    def assert_running_routes(self):
        for direction, home, starter, onward, shape, angle in (
            ("Up", "MS14", "MS31", "Workington", "M-74 0L6 -37V-14H74V14H6V37Z", "-3.5"),
            ("Down", "MS48", "MS47", "Carlisle", "M74 0L-6 -37V-14H-74V14H-6V37Z", "3.5"),
        ):
            departure = f"{starter} to {onward}"
            self.assertEqual(labels(self.element(direction.lower() + "-route")),
                             [direction, f"{home} to the platform · {departure}"])
            arrow = self.element(direction.lower() + "-passenger")
            self.assertEqual(arrow.get("d"), shape, direction)
            at = re.fullmatch(r"translate\(([\d.]+) ([\d.]+)\) rotate\(([-\d.]+)\)", arrow.get("transform"))
            self.assertIsNotNone(at, direction)
            self.assertEqual(at[3], angle, direction)
            self.assertIn((float(at[1]), float(at[2])), self.rails["down-platform"])
        self.assertEqual(labels(self.element("through-roads")),
                         ["Freight only", "MS18 · Up Through", "MS45 · Down Through"])

    def assert_shunting_routes(self):
        study = ET.parse(ROOT / "docs/maryport-cab-view-c.svg").getroot()
        for key, number, destination in (
            ("goods-exit", "36", ["Top · Headshunt"]),
            ("disc-33", "33", ["Bottom · Up Main", "towards Workington"]),
            ("disc-32", "32", ["Top · Up Main to station"]),
            ("workington-shunt", "35", ["Bottom · Up siding"]),
        ):
            route = self.element(key)
            approved = study.findtext(f".//{SVG}title[@id='name-{number}']")
            self.assertEqual(route.findtext(SVG + "title"), approved, key)
            self.assertEqual(labels(route), [number, *destination], key)
        self.assertEqual(labels(self.element("goods-entry")), [
            "Restricted pickup", "Headshunt to wagon in siding", "Protected separately from disc 33",
        ])

    def test_current_automatic_plan(self):
        self.assert_geometry()
        self.assert_posts()
        self.assert_stops()
        self.assert_heads()
        self.assert_running_routes()
        self.assert_shunting_routes()

    def test_rejects_starter_at_platform_stop(self):
        for name in ("platform-up", "ms47"):
            with self.subTest(starter=name):
                post = self.element(name)
                original = deepcopy(post)
                marker = self.element("stop-" + name).find(SVG + "use")
                for axis in "xy":
                    post.find(SVG + "use").set(axis, marker.get(axis))
                    post.find(SVG + "line").set(axis + "1", marker.get(axis))
                with self.assertRaises(AssertionError):
                    self.assert_posts()
                self.element("signals").remove(post)
                self.element("signals").append(original)

    def test_rejects_missing_stop_marker(self):
        self.element("stops").remove(self.element("stop-up-lift-out"))
        with self.assertRaises(AssertionError):
            self.assert_stops()

    def test_rejects_old_down_home_stop_and_oversized_down_entry_margin(self):
        for name, fraction in (("ms48", 3000 / 4763), ("down-lift-out", (1302 - 135) / 1302)):
            with self.subTest(stop=name):
                marker = self.element("stop-" + name).find(SVG + "use")
                old = marker.attrib.copy()
                x, y = at_fraction(self.rails[STOPS[name][0]], fraction)
                marker.attrib.update(x=str(x), y=str(y))
                with self.assertRaises(AssertionError):
                    self.assert_stops()
                marker.attrib.update(old)

    def test_rejects_swapped_up_starter_and_entry(self):
        starter = self.element("platform-up").find(f"{SVG}use[@class='head']")
        entry = self.element("up-lift-out").find(f"{SVG}use[@class='head']")
        starter.set(HREF, "#three-aspect")
        entry.set(HREF, "#two-aspect")
        with self.assertRaises(AssertionError):
            self.assert_posts()

    def test_rejects_missing_yellow_lens(self):
        head = self.element("three-aspect")
        head.remove(head.find(f"{SVG}circle[@class='yellow']"))
        with self.assertRaises(AssertionError):
            self.assert_heads()

    def test_rejects_missing_or_misassigned_feather(self):
        group = self.element("ms14")
        group.remove(group.find(f"{SVG}use[@class='feather']"))
        with self.assertRaises(AssertionError):
            self.assert_posts()
        self.element("feather-routes").findall(SVG + "text")[1].text = "MS14 · Up Through"
        with self.assertRaises(AssertionError):
            self.assert_heads()

    def test_rejects_left_hand_feather(self):
        for light in self.element("position-4").findall(SVG + "circle"):
            light.set("cx", str(-float(light.get("cx", "0"))))
        with self.assertRaises(AssertionError):
            self.assert_heads()

    def test_rejects_missing_platform_connection(self):
        for group in self.plan.findall(SVG + "g"):
            for rail in group.findall(f"{SVG}polyline[@id='down-platform-north']"):
                group.remove(rail)
        with self.assertRaises(AssertionError):
            self.assert_geometry()

    def test_rejects_old_home_at_xo1(self):
        post = self.element("ms48")
        x, y = self.rails["down-east"][-1]
        post.find(SVG + "use").attrib.update(x=str(x), y=str(y))
        post.find(SVG + "line").attrib.update(x1=str(x), y1=str(y))
        with self.assertRaises(AssertionError):
            self.assert_posts()

    def test_rejects_lift_out_exit(self):
        extra = deepcopy(self.element("up-lift-out"))
        extra.set("id", "up-exit")
        self.element("signals").append(extra)
        with self.assertRaises(AssertionError):
            self.assert_posts()

    def test_rejects_reversed_up_train(self):
        self.element("up-passenger").set("d", self.element("down-passenger").get("d"))
        with self.assertRaises(AssertionError):
            self.assert_running_routes()

    def test_rejects_swapped_siding_discs(self):
        top, bottom = self.element("post-34A").findall(f"{SVG}text[@class='number']")
        top.text, bottom.text = bottom.text, top.text
        with self.assertRaises(AssertionError):
            self.assert_posts()

    def test_rejects_pickup_under_disc_33(self):
        self.element("goods-entry").find(SVG + "text").text = "Disc 33"
        with self.assertRaises(AssertionError):
            self.assert_shunting_routes()


if __name__ == "__main__":
    unittest.main()
