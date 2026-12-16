"""Project verified Rust simulation reports onto original TV track schematics."""

import argparse
import base64
import hashlib
import io
import json
import math
import subprocess
import wave
import xml.etree.ElementTree as ET
from pathlib import Path

RADIO_SLOTS = ("signal_at_danger", "brake_test")
TIMED_CALLS = ("brake_test", "train_separation", "wagon_pickup")
RADIO_CALLS = ("signal_at_danger", "wagon_set_out", *TIMED_CALLS)
MAX_RADIO_CLIP_BYTES = 4 * 1024 * 1024


def timetable_ring():
    """Draw four clockwise stations and their connecting links."""
    placements = {
        "ridge": (105, 133, 1),
        "vale": (535, 133, 1),
        "heath": (895, 367, -1),
        "brook": (465, 367, -1),
    }
    track = {}
    points = {}
    for sector, (start, level, direction) in placements.items():
        station = sector.title()

        for section, role, offset in (("west", "In", 0), ("east", "Out", 241)):
            for lane, rise in (("a", -44), ("b", 44)):
                path = [
                    (start + direction * (offset + index), level + height)
                    for index, height in ((0, 0), (28, rise), (91, rise), (119, 0))
                ]
                track[f"{sector}-{section}-{lane}"] = (
                    f"{station} {role} {lane.upper()}",
                    path,
                    (start + direction * (offset + 60), level + rise * 2.12),
                )
        track[f"{sector}-main"] = (
            f"{station} Main",
            [(start + direction * offset, level) for offset in (119, 241)],
            (start + direction * 180, level - 25),
        )
        points.update({
            f"{sector}-arrival": f"{station} Arrival",
            f"{sector}-west-throat": f"{station} In Points",
            f"{sector}-east-throat": f"{station} Out Points",
            f"{sector}-departure": f"{station} Departure",
        })
    track.update({
        "ridge-vale-link": ("North Link", [(465, 133), (535, 133)], (500, 104)),
        "vale-heath-link": (
            "East Link",
            [(895, 133), (935, 133), (970, 170), (970, 330), (935, 367), (895, 367)],
            (918, 250),
        ),
        "heath-brook-link": ("South Link", [(535, 367), (465, 367)], (500, 338)),
        "brook-ridge-link": (
            "West Link",
            [(105, 367), (65, 367), (30, 330), (30, 170), (65, 133), (105, 133)],
            (82, 250),
        ),
    })
    return (
        "Eight-train timetable",
        "Eight trains share four stations on a ring, with scheduled onward services between stations.",
        track,
        points,
        {train: f"Train {train}" for train in "ABCDEFGH"},
    )


def curve(start, control1, control2, end):
    """Sample the same cubic for the rail, signal bearings and moving footprints."""
    path = [start]
    for step in range(1, 32):
        t = step / 32
        u = 1 - t
        path.append(tuple(
            round(a * u**3 + 3 * b * u**2 * t + 3 * c * u * t**2 + d * t**3, 3)
            for a, b, c, d in zip(start, control1, control2, end)
        ))
    return [*path, end]


def maryport_r12():
    """Maryport turned clockwise so north is to the right."""
    # The platform bows out of the Down line. XO1 and XO2 follow the shoulder
    # of each bend. Open up the track spacing for signal and occupancy marks.
    t1, t2 = (164, 106), (836, 106)
    platform_south, platform_north = (330, 43), (670, 43)
    xo1_down, xo1_up = (102, 121), (75, 225)
    xo2_down, xo2_up = (898, 121), (925, 225)
    # Historical B11 replays approach from the opposite end.
    xo3_main, xo3_yard = (75, 252), (123, 316)
    lead = curve(xo3_main, (75, 283), (123, 285), xo3_yard)
    throat = curve((219, 225), (162, 227), (123, 257), xo3_yard)
    headshunt = curve(xo3_yard, (123, 341), (132, 358), (158, 369))
    # The east joint cuts through both concentric bends of the lift-out.
    up_bend = curve((925, 312), (925, 364), (881, 406), (826, 406))
    down_bend = curve((966, 312), (966, 395), (903, 462), (826, 462))
    return (
        "Maryport R12",
        "Watch passenger traffic cross the lift-out while the shunter reverses into the goods siding.",
        {
            "up-west": (
                "Up west", [*curve(xo1_up, (75, 185), (115, 164), (170, 164)),
                            *curve((830, 164), (885, 164), (925, 185), xo2_up)], (500, 191),
            ),
            "up-north": ("Up north", [xo2_up, (925, 282)], (851, 248)),
            "up-ne-liftout": ("Up deck", [(925, 282), *up_bend[:17]], (816, 348)),
            "up-east": (
                "Up east", [*up_bend[16:], *curve((174, 406), (119, 406), (75, 364), (75, 312)),
                            xo3_main], (500, 374),
            ),
            "up-xo1-xo3": ("Up throat", [xo1_up, xo3_main], (295, 193)),
            "down-west": ("Down west", [t1, t2], (500, 133)),
            "down-platform-south": (
                "S approach", curve(t1, (235, 106), (241, 43), platform_south), (272, 21),
            ),
            "down-platform": (
                "Platform", curve(platform_south, (432, 35), (568, 35), platform_north), (500, 5),
            ),
            "down-platform-north": (
                "N approach", curve(platform_north, (759, 43), (765, 106), t2), (728, 21),
            ),
            "down-t1-xo1": (
                "Down S", curve(t1, (140, 106), (120, 111), xo1_down), (175, 69),
            ),
            "down-t2-xo2": (
                "Down N", curve(t2, (860, 106), (880, 111), xo2_down), (825, 69),
            ),
            "down-north": (
                "Down north", [*curve(xo2_down, (940, 144), (966, 190), (966, 246)),
                               (966, 282)], (966, 121),
            ),
            "down-ne-liftout": ("Down deck", [(966, 282), *down_bend[:17]], (927, 459)),
            "down-east": (
                "Down east", [*down_bend[16:], *curve((174, 462), (97, 462), (34, 395), (34, 312)),
                              *curve((34, 246), (34, 190), (60, 144), xo1_down)], (500, 492),
            ),
            "xo1-lead": ("XO1", curve(xo1_down, (74, 137), (75, 185), xo1_up), (160, 195)),
            "xo2-lead": ("XO2", curve(xo2_down, (926, 137), (925, 185), xo2_up), (968, 99)),
            "xo3-lead": ("XO3 lead", lead, (238, 306)),
            "goods-siding": (
                "Goods siding", [*curve((744, 234), (595, 216), (383, 221), (219, 225)),
                                 *throat[1:]], (490, 259),
            ),
            "headshunt": ("Headshunt", headshunt, (252, 359)),
        },
        {
            "t1": "T1", "t2": "T2",
            "xo1-up": "XO1 Up", "xo1-down": "XO1 Down",
            "xo2-up": "XO2 Up", "xo2-down": "XO2 Down",
            "xo3-main": "XO3 main", "xo3-yard": "XO3 yard",
        },
        {"passenger": "Passenger", "shunter": "Shunter"},
    )


MARYPORT_POINT_LABELS = {
    "t1": (187, 139), "t2": (813, 139),
    "xo1-up": (175, 192), "xo1-down": (71, 73),
    "xo2-up": (754, 193), "xo2-down": (929, 73),
    "xo3-main": (262, 263), "xo3-yard": (253, 308),
}
R13_POINT_LABELS = {
    "t1": (580, 170), "t2": (2760, 170),
    "xo1-down": (45, 520), "xo2-down": (3295, 520),
    "xo1-up": (-125, 1030), "xo2-up": (3465, 1030),
    "xo3-main": (-125, 1450), "xo3-yard": (850, 1030),
}


def read_r13_plan():
    """Read the display SVG once. Each polyline is a directed controller block."""
    root = ET.parse(Path(__file__).with_name("maryport-r13.svg")).getroot()
    x, y, width, height = map(int, root.attrib["viewBox"].split())
    assert (x, y) == (0, 0)

    def paths(tag):
        return {
            node.attrib["id"]: [
                tuple(map(float, xy.split(","))) for xy in node.attrib["points"].split()
            ]
            for node in root.iter("{http://www.w3.org/2000/svg}" + tag)
        }

    tracks = paths("polyline")
    overrun = root.find(".//{http://www.w3.org/2000/svg}line[@id='overrun']")
    start, buffer = [tuple(float(overrun.attrib[axis + i]) for axis in "xy") for i in "12"]
    assert start == tracks["headshunt"][-1]
    return tracks, {
        "width": width, "height": height,
        "features": paths("polygon"), "headshuntBuffer": buffer,
    }


def maryport_r13(paths):
    # Caption anchors in the SVG frame. No controller distance comes from the display.
    labels = {
        "down-platform-south": ("S approach", (865, 30)),
        "down-platform": ("Platform", (1670, -12)),
        "down-platform-north": ("N approach", (2475, 30)),
        "down-t1-xo1": ("Down S", (80, 300)),
        "down-west": ("Down west", (1030, 605)),
        "down-t2-xo2": ("Down N", (3260, 300)),
        "down-north": ("Down north", (3510, 1340)),
        "down-ne-liftout": ("Down deck", (3460, 1970)),
        "down-east": ("Down east", (1670, 2740)),
        "up-west": ("Up west", (2270, 605)),
        "up-north": ("Up north", (2690, 1340)),
        "up-ne-liftout": ("Up deck", (2470, 1650)),
        "up-east": ("Up east", (1670, 2320)),
        "up-xo1-xo3": ("Up throat", (-150, 1230)),
        "xo1-lead": ("XO1", (845, 815)),
        "xo2-lead": ("XO2", (2495, 815)),
        "xo3-lead": ("XO3 lead", (810, 1260)),
        "goods-siding": ("Goods siding", (1670, 605)),
        "headshunt": ("Headshunt", (845, 1790)),
    }
    return (
        "Maryport R13",
        "The shunter takes XO3 into the goods siding and reverses into the headshunt.",
        {key: (labels[key][0], path, labels[key][1]) for key, path in paths.items()},
        {
            "t1": "T1", "t2": "T2",
            "xo1-up": "XO1 Up", "xo1-down": "XO1 Down",
            "xo2-up": "XO2 Up", "xo2-down": "XO2 Down",
            "xo3-main": "XO3 Up", "xo3-yard": "XO3 yard",
        },
        {"passenger": "Passenger", "shunter": "Shunter"},
    )


# Every path runs from the fixture's end A to end B.
R13_TRACKS, R13_PLAN = read_r13_plan()
SCHEMATICS = {
    "r13": maryport_r13(R13_TRACKS),
    "b11": maryport_r12(),
    "b09": timetable_ring(),
    "b06": (
        "Double-track crossover",
        "Two trains share a junction. Watch the route locks release as the first train clears.",
        {
            "upper-west": ("Upper West", [(75, 175), (285, 175)], (175, 132)),
            "upper-middle": ("Upper Main", [(285, 175), (735, 175)], (510, 132)),
            "upper-east": ("Upper East", [(735, 175), (925, 175)], (836, 132)),
            "lower-west": ("Lower West", [(75, 325), (425, 325)], (242, 374)),
            "lower-middle": ("Lower Main", [(425, 325), (595, 325)], (510, 374)),
            "lower-east": ("Lower East", [(595, 325), (925, 325)], (756, 374)),
            "west-diagonal": ("West Crossover", [(285, 175), (425, 325)], (253, 257)),
            "east-diagonal": ("East Crossover", [(595, 325), (735, 175)], (767, 257)),
        },
        {
            "west-upper": "W upper",
            "west-lower": "W lower",
            "east-lower": "E lower",
            "east-upper": "E upper",
        },
        {"A": "Train A", "B": "Train B"},
    ),
    "b05": (
        "Four-train timetable",
        "Four trains run scheduled services while the main line shares a single trunk.",
        {
            "west-a": ("West A", [(75, 95), (229, 95), (310, 142)], (157, 59)),
            "west-b": ("West B", [(75, 206), (229, 206), (310, 142)], (157, 246)),
            "trunk": ("Main Trunk", [(310, 142), (493, 142)], (401, 103)),
            "platform-a": ("Platform A", [(493, 142), (570, 95), (721, 95)], (614, 57)),
            "platform-b": ("Platform B", [(493, 142), (598, 206), (929, 206)], (752, 247)),
            "east-a": ("East A", [(721, 95), (929, 95)], (833, 125)),
            "spare-a": ("Spare", [(721, 95), (780, 38), (929, 38)], (848, 12)),
            "c-in": ("C Inbound", [(75, 353), (261, 353)], (160, 315)),
            "c-out": ("C Outbound", [(261, 353), (438, 353)], (360, 315)),
            "c-spare": ("C Spare", [(261, 353), (310, 427), (438, 427)], (367, 462)),
            "d-in": ("D Inbound", [(562, 353), (742, 353)], (646, 315)),
            "d-out": ("D Outbound", [(742, 353), (925, 353)], (850, 315)),
            "d-spare": ("D Spare", [(742, 353), (792, 427), (925, 427)], (848, 462)),
        },
        {
            "west-throat": "West throat",
            "east-throat": "East throat",
            "a-exit": "A exit",
            "c-point": "C point",
            "d-point": "D point",
        },
        {"A": "Train A", "B": "Train B", "C": "Train C", "D": "Train D"},
    ),
    "b03": (
        "Maryport goods shunt",
        "A shunter clears the headshunt, reverses into the goods siding and releases the main line.",
        {
            "up-station": ("Up Station", [(75, 150), (415, 150)], (218, 108)),
            "up-workington": ("Up Workington", [(415, 150), (925, 150)], (665, 108)),
            "xo3-lead": ("XO3 Lead", [(415, 150), (578, 345)], (550, 243)),
            "headshunt": ("Headshunt", [(578, 345), (925, 345)], (748, 392)),
            "goods-siding": ("Goods Siding", [(75, 345), (578, 345)], (307, 392)),
        },
        {"xo3-main": "XO3 main", "xo3-yard": "XO3 yard"},
        {"shunter": "Shunter", "main-train": "Main train"},
    ),
}

DECISION_TEXT = {
    "granted": "route granted",
    "reversed": "reversed",
    "locomotive_busy": "request blocked while locomotive busy",
    "route_conflict": "conflicting route held",
    "block_occupied": "blocked by occupancy",
    "wrong_direction": "route requires reversal",
}


def label(identifier):
    return identifier.replace("-", " ").replace("_", " ").title()


def point_at(path, fraction):
    lengths = [math.dist(a, b) for a, b in zip(path, path[1:])]
    remaining = fraction * sum(lengths)
    for index, (a, b) in enumerate(zip(path, path[1:])):
        length = lengths[index]
        if remaining <= length or index == len(lengths) - 1:
            proportion = remaining / length
            return [a[0] + (b[0] - a[0]) * proportion, a[1] + (b[1] - a[1]) * proportion]
        remaining -= length
    raise ValueError("empty path")


def clipped_path(path, start, end):
    total = sum(math.dist(a, b) for a, b in zip(path, path[1:]))
    points = [point_at(path, start)]
    covered = 0
    for a, b in zip(path, path[1:]):
        covered += math.dist(a, b)
        if start < covered / total < end:
            points.append(b)
    points.append(point_at(path, end))
    return points


def route_facing(blocks, track):
    def opposite(end):
        return {"a": "b", "b": "a"}[end]

    links = [
        (point["approach"], point[branch])
        for point in track["points"]
        for branch in ("normal", "reverse")
    ]
    links.extend(join["ends"] for join in track.get("joins", []))
    directions = []
    previous_entry = None
    for left, right in zip(blocks, blocks[1:]):
        connections = [
            (start["end"], end["end"])
            for first, second in links
            for start, end in ((first, second), (second, first))
            if (start["block"], end["block"]) == (left, right)
        ]
        ((exit_end, next_entry),) = connections
        assert exit_end != previous_entry
        directions.append(exit_end)
        previous_entry = next_entry
    directions.append(opposite(previous_entry))
    return directions


def train_geometry(locomotive, length, blocks, route_blocks, route_directions, occupied):
    head_block, head_offset, facing = (
        locomotive["block"], locomotive["position_mm"], locomotive["facing"]
    )
    head_index = route_blocks.index(head_block)
    assert route_directions[head_index] == facing
    lengths = [blocks[block]["lengthMm"] for block in route_blocks]
    distance = head_offset if facing == "b" else lengths[head_index] - head_offset
    head_distance = sum(lengths[:head_index]) + distance
    absolute_tail = head_distance - length
    assert 0 <= absolute_tail < head_distance <= sum(lengths)
    body = []
    tail = None
    expected_occupied = []
    cursor = 0
    for block_id, block_facing, block_length in zip(route_blocks, route_directions, lengths):
        block = blocks[block_id]
        end = cursor + block_length
        # The replay uses an inclusive trailing boundary for occupied blocks.
        if head_distance > cursor and absolute_tail <= end:
            expected_occupied.append(block_id)
            start_fraction = (max(absolute_tail, cursor) - cursor) / block_length
            end_fraction = (min(head_distance, end) - cursor) / block_length
            path = block["path"] if block_facing == "b" else block["path"][::-1]
            fragment = clipped_path(path, start_fraction, end_fraction)
            if tail is None:
                distance_from_entry = max(absolute_tail, cursor) - cursor
                tail_offset = distance_from_entry if block_facing == "b" else block_length - distance_from_entry
                tail = {
                    "block": block_id,
                    "offsetMm": tail_offset,
                    "x": round(fragment[0][0], 4),
                    "y": round(fragment[0][1], 4),
                }
            for xy in fragment:
                if not body or math.dist(body[-1], xy) > 0.0001:
                    body.append(xy)
        cursor = end
    assert set(expected_occupied) == set(occupied), (locomotive, expected_occupied, occupied)
    assert tail is not None and len(body) >= 2
    midpoint = point_at(body, 0.5)
    head = point_at(blocks[head_block]["path"], head_offset / lengths[head_index])
    assert math.dist(head, body[-1]) < 0.0001
    a, b = body[-2:]
    angle = math.degrees(math.atan2(b[1] - a[1], b[0] - a[0]))
    return {
        "x": round(head[0], 4),
        "y": round(head[1], 4),
        "angle": round(angle, 4),
        "tail": tail,
        "labelAt": {"x": round(midpoint[0], 4), "y": round(midpoint[1], 4)},
        "body": [[round(x, 4), round(y, 4)] for x, y in body],
    }


def make_frame(report, step, previous, blocks, points, routes, train_metadata):
    raw_state = step["state"] if step else report["initial"]
    railway = raw_state.get("railway", raw_state)
    occupancy, locks = railway["occupancy"], railway["locks"]
    assert set(occupancy) == set(blocks)
    block_state = {
        block: {
            "occupants": [occupancy[block]] if occupancy[block] else [],
            "lock": locks.get(f"block:{block}"),
        }
        for block in blocks
    }
    point_state = {
        identifier: {"position": railway["points"][identifier], "lock": locks.get(f"point:{identifier}")}
        for identifier in points
    }
    train_state = {}
    for locomotive in railway["locomotives"]:
        name = locomotive["id"]
        occupied = [block for block, train in occupancy.items() if train == name]
        active_route = locomotive["active_route"]
        route_blocks, directions = routes[active_route] if active_route else (
            [locomotive["block"]], [locomotive["facing"]]
        )
        train_state[name] = {
            "block": locomotive["block"],
            "offsetMm": locomotive["position_mm"],
            "facing": locomotive["facing"],
            "direction": locomotive["direction"],
            "speed": locomotive["speed_mm_per_tick"],
            "activeRoute": active_route,
            "routeLabel": label(active_route) if active_route else None,
            "occupied": occupied,
        } | train_geometry(locomotive, train_metadata[name]["lengthMm"], blocks, route_blocks, directions, occupied)

    activity = []
    if step:
        for decision in step.get("dispatches", step.get("decisions", [])):
            result = decision["result"]
            name = train_metadata[decision["locomotive"]]["label"]
            text = DECISION_TEXT.get(result, result.replace("_", " "))
            activity.append(f"{name} · {text}")
        if raw_state.get("movements"):
            prior = previous["movements"] if previous else {}
            for movement, movement_state in raw_state["movements"].items():
                if movement_state["arrived_tick"] is not None and prior.get(movement, {}).get("arrived_tick") is None:
                    activity.append(f"Service {movement} arrived")
        elif previous:
            previous_routes = {train["id"]: train["active_route"] for train in previous["locomotives"]}
            for locomotive in railway["locomotives"]:
                name = locomotive["id"]
                if previous_routes[name] and not locomotive["active_route"]:
                    activity.append(f"{train_metadata[name]['label']} · movement complete")

    return {
        "sequence": step["sequence"] if step else 0,
        "tick": railway["tick"],
        "event": activity[0] if activity else ("Ready at the start of the recording" if not step else "Railway tick"),
        "activity": activity,
        "blocks": block_state,
        "points": point_state,
        "trains": train_state,
        "movements": raw_state.get("movements", {}),
    }


def make_scenario(identifier, binary, fixtures, live_maryport):
    title, description, track, point_labels, train_labels = SCHEMATICS[identifier]
    fixture = fixtures / ("maryport-r13.json" if identifier == "r13" else f"{identifier}.json")
    raw = subprocess.check_output([str(binary), "simulate", str(fixture)])
    replay = subprocess.check_output([str(binary), "replay", "-"], input=raw)
    assert replay == raw, f"{identifier} failed exact replay"
    report = json.loads(raw)
    fixture_track = report["scenario"].get("track", report["scenario"].get("shunting"))
    blocks = {
        block["id"]: {
            "id": block["id"],
            "lengthMm": block["length_mm"],
            "label": track[block["id"]][0],
            "path": track[block["id"]][1],
            "labelAt": track[block["id"]][2],
        }
        for block in fixture_track["blocks"]
    }
    assert set(blocks) == set(track)
    for block in blocks.values():
        path = block["path"]
        assert len(path) > 1 and all(a != b for a, b in zip(path, path[1:])), block["id"]
    if identifier == "b09":
        for block in blocks.values():
            lane = block["id"].rsplit("-", 1)[-1]
            if lane in ("a", "b"):
                block["trainLabelSide"] = "above" if lane == "a" else "below"
    def end_at(endpoint):
        path = blocks[endpoint["block"]]["path"]
        return path[0 if endpoint["end"] == "a" else -1]

    points = {}
    for point in fixture_track["points"]:
        ends = [end_at(point[port]) for port in ("approach", "normal", "reverse")]
        assert ends[0] == ends[1] == ends[2], (point, ends)
        points[point["id"]] = {"id": point["id"], "label": point_labels[point["id"]], "at": ends[0]}
        if identifier in ("r13", "b11"):
            labels = R13_POINT_LABELS if identifier == "r13" else MARYPORT_POINT_LABELS
            points[point["id"]]["labelAt"] = labels[point["id"]]
    joins = []
    for join in fixture_track.get("joins", []):
        first, second = join["ends"]
        at = end_at(first)
        assert at == end_at(second), join
        path = blocks[first["block"]]["path"]
        joins.append({"at": at, "toward": path[1 if first["end"] == "a" else -2]})
    routes = {
        route["id"]: (route["blocks"], route_facing(route["blocks"], fixture_track))
        for route in fixture_track["routes"]
    }
    train_metadata = {
        train["id"]: {"id": train["id"], "label": train_labels[train["id"]], "lengthMm": train["length_mm"]}
        for train in report["scenario"]["locomotives"]
    }
    frames = []
    previous = None
    for step in [None, *report["steps"]]:
        frame = make_frame(report, step, previous, blocks, points, routes, train_metadata)
        assert frame["sequence"] == len(frames)
        frames.append(frame)
        previous = report["initial"] if step is None else step["state"]
    display = {
        "id": identifier.upper(),
        "title": title,
        "description": description,
        "source": f"tests/fixtures/{fixture.name}",
        "reportSha256": hashlib.sha256(raw).hexdigest(),
        "blocks": list(blocks.values()),
        "points": list(points.values()),
        "trains": list(train_metadata.values()),
        "frames": frames,
        "timetable": report["scenario"].get("timetable", {}).get("movements", []),
    }
    if joins:
        display["joins"] = joins
    if identifier in ("r13", "b11"):
        metadata = live_maryport[display["id"]] = {}
        metadata["routes"] = {
            route_id: {"blocks": route_blocks, "directions": directions}
            for route_id, (route_blocks, directions) in routes.items()
        }
        if identifier == "b11":
            # Only the historical live drills add a route outside their replay.
            withdrawal = list(reversed(routes["shunt-to-siding"][0]))
            metadata["routes"]["siding-to-headshunt"] = {
                "blocks": withdrawal, "directions": route_facing(withdrawal, fixture_track),
            }
        metadata["cruiseSpeeds"] = {
            train["id"]: train["cruise_speed_mm_per_tick"]
            for train in report["scenario"]["locomotives"]
        }
        if identifier == "r13":
            # The opposing timetable and the simulator use the same Down path.
            # Retain the original route and frame geometry for older sessions.
            down = json.loads((fixtures / "maryport-r13-down.json").read_text(encoding="utf-8"))
            metadata["upDownRoutes"] = {
                **metadata["routes"],
                down["id"]: {"blocks": down["blocks"], "directions": route_facing(down["blocks"], fixture_track)},
            }
            # Each platform circuit has separate departing and returning routes.
            # Keep the old route shapes for sessions using Down West.
            loop = json.loads((fixtures / "maryport-r13-platform.json").read_text(encoding="utf-8"))
            metadata["platformLoopRoutes"] = metadata["routes"] | {
                route["id"]: {"blocks": route["blocks"], "directions": route_facing(route["blocks"], fixture_track)}
                for route in loop
            }
            display["plan"] = R13_PLAN
            display["landmarks"] = [
                {"label": "Workington", "at": (205, 30)},
                {"label": "Carlisle", "at": (3135, 30)},
                {"label": "NE lift-out", "at": (2470, 1950)},
            ]
        else:
            display["landmarks"] = [
                {"label": "Workington", "at": (107, 34)},
                {"label": "Carlisle", "at": (893, 34)},
                {"label": "NE lift-out", "at": (790, 308)},
            ]
    return display


def starts_with_mp3_frame(data):
    offset = 0
    if data[:3] == b"ID3":
        if len(data) < 10 or not all(byte < 128 for byte in data[6:10]):
            return False
        offset = 10
        for index, byte in enumerate(data[6:10]):
            offset += byte << (7 * (3 - index))
        if data[3] == 4 and data[5] & 0x10:
            offset += 10
    header = data[offset:offset + 4]
    return (
        len(data) - offset >= 24  # Smallest possible Layer III frame.
        and header[0] == 0xFF
        and header[1] & 0xE0 == 0xE0
        and header[1] & 0x18 != 0x08
        and header[1] & 0x06 == 0x02
        and 0 < header[2] >> 4 < 15
        and header[2] & 0x0C != 0x0C
    )


def read_radio_clip(path):
    with path.open("rb") as clip:
        data = clip.read(MAX_RADIO_CLIP_BYTES + 1)
    if len(data) > MAX_RADIO_CLIP_BYTES:
        raise ValueError(f"{path.name} exceeds the 4 MiB radio clip limit")
    if path.suffix == ".wav":
        try:
            with wave.open(io.BytesIO(data), "rb") as pcm:
                frames = pcm.getnframes()
                expected_bytes = frames * pcm.getnchannels() * pcm.getsampwidth()
                if frames and len(pcm.readframes(frames)) == expected_bytes:
                    return data
        except (wave.Error, EOFError):
            pass
        raise ValueError(f"{path.name} must be a complete PCM WAV file with audio")
    if not starts_with_mp3_frame(data):
        raise ValueError(f"{path.name} must start with an MP3 frame after any ID3 tag")
    return data


def layout_audio_script(radio_voices=None):
    directory = Path(__file__).parent
    script = (directory / "layout-audio.js").read_text(encoding="utf-8")
    marker = "/*__RADIO_CLIPS__*/ {}"
    timings = "/*__RADIO_REPLIES__*/ {}"
    if script.count(marker) != 1 or script.count(timings) != 1:
        raise ValueError("Expected one marker each for voice clips and reply timings in layout-audio.js")
    clips = {}
    replies = {}
    imported = False
    for cue in RADIO_CALLS:
        sources = [directory / "sound" / f"{cue}.wav"] if cue in RADIO_SLOTS else []
        if radio_voices is not None:
            candidates = [radio_voices / f"{cue}{extension}" for extension in (".wav", ".mp3")]
            supplied = [candidate for candidate in candidates if candidate.exists()]
            if len(supplied) > 1:
                raise ValueError(f"Supply only one WAV or MP3 voice clip for {cue}")
            if supplied:
                sources.insert(0, supplied[0])
                imported = True
                # Store the reply offset alongside its take. Different crews and takes vary.
                timing = radio_voices / f"{cue}.reply_ms"
                if cue in TIMED_CALLS and timing.exists():
                    value = timing.read_text(encoding="ascii").strip()
                    if not value.isdecimal() or len(value) > 9 or int(value) <= 0:
                        raise ValueError(f"{timing.name} must contain a positive whole number of milliseconds")
                    replies[cue] = int(value)
        if sources:
            clips[cue] = [base64.b64encode(read_radio_clip(source)).decode("ascii") for source in sources]
    if radio_voices is not None and not imported:
        raise ValueError(f"Supply a WAV or MP3 for one or more of {', '.join(RADIO_CALLS)}")
    script = script.replace(timings, json.dumps(replies))
    return script.replace(marker, json.dumps(clips, separators=(",", ":")))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path, help="Built model-railway-control release binary")
    parser.add_argument("fixtures", type=Path, help="Directory with the B03, B05, B06, B09, B11 and Maryport R13 fixtures")
    parser.add_argument("--output", type=Path, help="Write the JSON data separately")
    parser.add_argument("--html", type=Path, help="Write a standalone HTML replay display")
    parser.add_argument("--radio-voices", type=Path, metavar="DIR",
                        help=f"Embed local WAV or MP3 exports for {', '.join(RADIO_CALLS)} in the HTML")
    options = parser.parse_args()
    if options.radio_voices is not None and not options.html:
        parser.error("--radio-voices requires --html")
    if options.html:
        try:
            audio = layout_audio_script(options.radio_voices)
        except (OSError, ValueError) as error:
            parser.error(str(error))
    live_maryport = {}
    scenarios = [
        make_scenario(identifier, options.binary.resolve(), options.fixtures.resolve(), live_maryport)
        for identifier in SCHEMATICS
    ]
    result = {"viewBox": [0, 0, 1000, 500], "scenarios": scenarios, "liveMaryport": live_maryport}
    data = json.dumps(result, ensure_ascii=False, separators=(",", ":"))
    if options.output or not options.html:
        output = options.output or Path(__file__).with_name("data.json")
        output.write_text(data + "\n", encoding="utf-8")
    if options.html:
        marker = "__SIMULATION_DATA__"
        audio_marker = "/*__LAYOUT_AUDIO__*/"
        template = Path(__file__).with_name("monitor.html").read_text(encoding="utf-8")
        if template.count(marker) != 1:
            raise ValueError("Expected one replay data marker in monitor.html")
        if template.count(audio_marker) != 1:
            raise ValueError("Expected one layout audio marker in monitor.html")
        options.html.parent.mkdir(parents=True, exist_ok=True)
        bundled = template.replace(marker, data.replace("<", "\\u003c"))
        options.html.write_text(bundled.replace(audio_marker, audio), encoding="utf-8")
    for scenario in scenarios:
        print(f"{scenario['id']} {len(scenario['frames'])} verified frames · {scenario['reportSha256']}")


if __name__ == "__main__":
    main()
