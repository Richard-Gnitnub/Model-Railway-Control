use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use serde_json::{Value, json};

const BINARY: &str = env!("CARGO_BIN_EXE_model-railway-control");
const FIXTURE: &str = include_str!("fixtures/b05.json");

fn run_cli(operation: &str, input: &[u8]) -> Output {
    let mut child = Command::new(BINARY)
        .args([operation, "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start model-railway-control");
    child
        .stdin
        .take()
        .expect("open input pipe")
        .write_all(input)
        .expect("send B05 input");
    child.wait_with_output().expect("collect B05 output")
}

fn expect_success(output: Output) -> Vec<u8> {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty());
    output.stdout
}

fn fixture() -> Value {
    serde_json::from_str(FIXTURE).expect("read B05 fixture")
}

fn simulate_fixture() -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/b05.json");
    let output = Command::new(BINARY)
        .arg("simulate")
        .arg(path)
        .output()
        .expect("run B05 fixture");
    expect_success(output)
}

fn simulate(scenario: &Value) -> Value {
    let input = serde_json::to_vec(scenario).expect("encode B05 input");
    let output = expect_success(run_cli("simulate", &input));
    serde_json::from_slice(&output).expect("read B05 report")
}

fn expect_rejection(operation: &str, scenario: &Value, message: &str) {
    let input = serde_json::to_vec(scenario).expect("encode invalid B05 input");
    let output = run_cli(operation, &input);
    assert!(!output.status.success(), "unexpected success");
    assert!(output.stdout.is_empty(), "invalid input emitted a report");
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        error.contains(message),
        "{error:?} does not contain {message:?}"
    );
}

fn step(report: &Value, tick: usize) -> &Value {
    let step = &report["steps"][tick - 1];
    assert_eq!(step["sequence"], tick);
    assert_eq!(step["state"]["railway"]["tick"], tick);
    step
}

fn assert_dispatch(step: &Value, decisions: &[(&str, &str, &str, &str)], commanded: &[&str]) {
    let decisions: Vec<_> = decisions
        .iter()
        .map(|(movement, locomotive, route, result)| {
            json!({
                "movement": movement,
                "locomotive": locomotive,
                "route": route,
                "result": result
            })
        })
        .collect();
    let commands: Vec<_> = commanded
        .iter()
        .map(|locomotive| {
            json!({"type": "set_speed", "locomotive": locomotive, "speed_mm_per_tick": 500})
        })
        .collect();
    assert_eq!(
        step["dispatches"],
        json!(decisions),
        "tick {}",
        step["sequence"]
    );
    assert_eq!(
        step["commands"],
        json!(commands),
        "tick {}",
        step["sequence"]
    );
    assert_eq!(
        step["acknowledgements"],
        json!(commands),
        "tick {}",
        step["sequence"]
    );
}

fn movement(
    status: &str,
    attempts: usize,
    departed_tick: Option<usize>,
    arrived_tick: Option<usize>,
    last_result: Option<&str>,
) -> Value {
    json!({
        "status": status,
        "attempts": attempts,
        "departed_tick": departed_tick,
        "arrived_tick": arrived_tick,
        "last_result": last_result
    })
}

fn assert_motion(railway: &Value, id: &str, block: &str, position_mm: u32, speed: u32) {
    let train = railway["locomotives"]
        .as_array()
        .expect("railway locomotives")
        .iter()
        .find(|train| train["id"] == id)
        .expect("configured locomotive");
    assert_eq!(train["block"], block, "{id}, tick {}", railway["tick"]);
    assert_eq!(
        train["position_mm"], position_mm,
        "{id}, tick {}",
        railway["tick"]
    );
    assert_eq!(
        train["speed_mm_per_tick"], speed,
        "{id}, tick {}",
        railway["tick"]
    );
}

#[test]
fn b05_four_trains_complete_known_timetable_with_exclusive_routes() {
    let report: Value = serde_json::from_slice(&simulate_fixture()).expect("B05 simulation report");
    let ticks = report["steps"].as_array().expect("timetable steps");
    assert_eq!(ticks.len(), 11);

    let initial = &report["initial"];
    assert_eq!(initial["railway"]["tick"], 0);
    assert_eq!(initial["railway"]["locks"], json!({}));
    for (id, block) in [
        ("A", "west-a"),
        ("B", "west-b"),
        ("C", "c-in"),
        ("D", "d-in"),
    ] {
        assert_motion(&initial["railway"], id, block, 1000, 0);
    }
    for id in ["A0", "A1", "B0", "C0", "D0"] {
        assert_eq!(
            initial["movements"][id],
            movement("scheduled", 0, None, None, None)
        );
    }

    assert_dispatch(
        step(&report, 1),
        &[
            ("A0", "A", "a-to-platform", "granted"),
            ("B0", "B", "b-to-platform", "route_conflict"),
            ("C0", "C", "c-local", "granted"),
        ],
        &["A", "C"],
    );
    assert_dispatch(
        step(&report, 2),
        &[
            ("B0", "B", "b-to-platform", "route_conflict"),
            ("D0", "D", "d-local", "granted"),
        ],
        &["D"],
    );
    for tick in [3, 4] {
        assert_dispatch(
            step(&report, tick),
            &[("B0", "B", "b-to-platform", "route_conflict")],
            &[],
        );
    }
    assert_dispatch(
        step(&report, 5),
        &[
            ("B0", "B", "b-to-platform", "granted"),
            ("A1", "A", "a-onward", "granted"),
        ],
        &["B", "A"],
    );
    for tick in 6..=11 {
        assert_dispatch(step(&report, tick), &[], &[]);
    }

    let tick_one = &step(&report, 1)["state"];
    assert_eq!(
        tick_one["railway"]["locks"],
        json!({
            "block:west-a": {"locomotive": "A", "route": "a-to-platform"},
            "block:trunk": {"locomotive": "A", "route": "a-to-platform"},
            "block:platform-a": {"locomotive": "A", "route": "a-to-platform"},
            "point:west-throat": {"locomotive": "A", "route": "a-to-platform"},
            "point:east-throat": {"locomotive": "A", "route": "a-to-platform"},
            "block:c-in": {"locomotive": "C", "route": "c-local"},
            "block:c-out": {"locomotive": "C", "route": "c-local"},
            "point:c-point": {"locomotive": "C", "route": "c-local"}
        })
    );
    for (id, block) in [
        ("A", "west-a"),
        ("B", "west-b"),
        ("C", "c-in"),
        ("D", "d-in"),
    ] {
        assert_motion(&tick_one["railway"], id, block, 1000, 0);
    }
    assert_eq!(
        tick_one["movements"]["B0"],
        movement("waiting", 1, None, None, Some("route_conflict"))
    );
    assert_eq!(
        tick_one["movements"]["D0"],
        movement("scheduled", 0, None, None, None)
    );

    let tick_two = &step(&report, 2)["state"];
    assert_motion(&tick_two["railway"], "A", "trunk", 500, 500);
    assert_motion(&tick_two["railway"], "C", "c-out", 500, 500);
    assert_motion(&tick_two["railway"], "D", "d-in", 1000, 0);
    assert!(tick_two["railway"]["occupancy"]["west-a"].is_null());
    assert_eq!(
        tick_two["railway"]["locks"]["block:west-a"],
        json!({"locomotive": "A", "route": "a-to-platform"})
    );

    let tick_four = &step(&report, 4)["state"];
    assert_motion(&tick_four["railway"], "A", "platform-a", 500, 500);
    assert_motion(&tick_four["railway"], "B", "west-b", 1000, 0);
    assert_motion(&tick_four["railway"], "C", "c-out", 1000, 0);
    assert_motion(&tick_four["railway"], "D", "d-out", 1000, 0);
    assert_eq!(
        tick_four["movements"]["B0"],
        movement("waiting", 4, None, None, Some("route_conflict"))
    );
    assert_eq!(
        tick_four["movements"]["A1"],
        movement("scheduled", 0, None, None, None)
    );

    let tick_five = &step(&report, 5)["state"];
    assert_eq!(
        tick_five["movements"]["A0"],
        movement("completed", 1, Some(1), Some(5), Some("granted"))
    );
    assert_eq!(
        tick_five["movements"]["A1"],
        movement("running", 1, Some(5), None, Some("granted"))
    );
    assert_eq!(
        tick_five["movements"]["B0"],
        movement("running", 5, Some(5), None, Some("granted"))
    );
    assert_eq!(
        tick_five["railway"]["locks"],
        json!({
            "block:west-b": {"locomotive": "B", "route": "b-to-platform"},
            "block:trunk": {"locomotive": "B", "route": "b-to-platform"},
            "block:platform-b": {"locomotive": "B", "route": "b-to-platform"},
            "point:west-throat": {"locomotive": "B", "route": "b-to-platform"},
            "point:east-throat": {"locomotive": "B", "route": "b-to-platform"},
            "block:platform-a": {"locomotive": "A", "route": "a-onward"},
            "block:east-a": {"locomotive": "A", "route": "a-onward"},
            "point:a-exit": {"locomotive": "A", "route": "a-onward"}
        })
    );

    let tick_six = &step(&report, 6)["state"];
    assert_motion(&tick_six["railway"], "A", "east-a", 500, 500);
    assert_motion(&tick_six["railway"], "B", "trunk", 500, 500);

    let complete = &step(&report, 9)["state"];
    for (id, block) in [
        ("A", "east-a"),
        ("B", "platform-b"),
        ("C", "c-out"),
        ("D", "d-out"),
    ] {
        assert_motion(&complete["railway"], id, block, 1000, 0);
    }
    assert_eq!(complete["railway"]["locks"], json!({}));
    for (id, attempts, departed_tick, arrived_tick) in [
        ("A0", 1, 1, 5),
        ("A1", 1, 5, 7),
        ("B0", 5, 5, 9),
        ("C0", 1, 1, 3),
        ("D0", 1, 2, 4),
    ] {
        assert_eq!(
            complete["movements"][id],
            movement(
                "completed",
                attempts,
                Some(departed_tick),
                Some(arrived_tick),
                Some("granted")
            )
        );
    }
    assert_eq!(
        complete["movements"],
        step(&report, 11)["state"]["movements"]
    );
}

#[test]
fn b05_equal_departures_follow_timetable_order_without_reordering_train_legs() {
    let mut scenario = fixture();
    scenario["timetable"]["movements"]
        .as_array_mut()
        .expect("timetable rows")
        .swap(0, 2);
    let report = simulate(&scenario);
    assert_dispatch(
        step(&report, 1),
        &[
            ("B0", "B", "b-to-platform", "granted"),
            ("A0", "A", "a-to-platform", "route_conflict"),
            ("C0", "C", "c-local", "granted"),
        ],
        &["B", "C"],
    );
    assert_eq!(
        step(&report, 5)["state"]["movements"]["A1"],
        movement("scheduled", 0, None, None, None)
    );
    assert_dispatch(
        step(&report, 5),
        &[("A0", "A", "a-to-platform", "granted")],
        &["A"],
    );
    assert_dispatch(
        step(&report, 9),
        &[("A1", "A", "a-onward", "granted")],
        &["A"],
    );
    assert_eq!(
        step(&report, 11)["state"]["movements"]["A1"],
        movement("completed", 1, Some(9), Some(11), Some("granted"))
    );
}

#[test]
fn b05_occupied_platform_delays_a_movement_until_containment_and_release() {
    let mut scenario = fixture();
    scenario["locomotives"][2]["start_block"] = json!("platform-b");
    scenario["locomotives"][2]["start_facing"] = json!("a");
    scenario["track"]["routes"]
        .as_array_mut()
        .expect("configured routes")
        .push(json!({"id": "c-return", "blocks": ["platform-b", "trunk", "west-a"]}));
    scenario["timetable"]["movements"][4]["route"] = json!("c-return");
    scenario["timetable"]["movements"][4]["departure_tick"] = json!(7);
    scenario["events"]
        .as_array_mut()
        .expect("simulation clock events")
        .extend((0..4).map(|_| json!({"type": "tick"})));

    let report = simulate(&scenario);
    assert_dispatch(
        step(&report, 5),
        &[
            ("B0", "B", "b-to-platform", "block_occupied"),
            ("A1", "A", "a-onward", "granted"),
        ],
        &["A"],
    );
    assert_eq!(
        step(&report, 5)["state"]["railway"]["occupancy"]["platform-b"],
        "C"
    );
    assert!(step(&report, 5)["state"]["railway"]["locks"]["block:platform-b"].is_null());
    assert_dispatch(
        step(&report, 7),
        &[
            ("B0", "B", "b-to-platform", "block_occupied"),
            ("C0", "C", "c-return", "granted"),
        ],
        &["C"],
    );
    assert!(step(&report, 8)["state"]["railway"]["occupancy"]["platform-b"].is_null());
    assert_dispatch(
        step(&report, 8),
        &[("B0", "B", "b-to-platform", "route_conflict")],
        &[],
    );
    assert_dispatch(
        step(&report, 11),
        &[("B0", "B", "b-to-platform", "granted")],
        &["B"],
    );
    assert_eq!(
        step(&report, 15)["state"]["movements"]["B0"],
        movement("completed", 11, Some(11), Some(15), Some("granted"))
    );
}

#[test]
fn b05_failed_predecessor_blocks_only_its_own_onward_movement() {
    let mut scenario = fixture();
    scenario["locomotives"][0]["start_facing"] = json!("a");
    let report = simulate(&scenario);
    assert_dispatch(
        step(&report, 1),
        &[
            ("A0", "A", "a-to-platform", "wrong_direction"),
            ("B0", "B", "b-to-platform", "granted"),
            ("C0", "C", "c-local", "granted"),
        ],
        &["B", "C"],
    );
    assert_eq!(
        step(&report, 4)["state"]["movements"]["A0"],
        movement("failed", 1, None, None, Some("wrong_direction"))
    );
    assert_eq!(
        step(&report, 4)["state"]["movements"]["A1"],
        movement("blocked", 0, None, None, None)
    );
    let complete = &step(&report, 11)["state"];
    assert_eq!(
        complete["movements"]["A1"],
        movement("blocked", 0, None, None, None)
    );
    assert_eq!(
        complete["movements"]["B0"],
        movement("completed", 1, Some(1), Some(5), Some("granted"))
    );
    assert_eq!(
        complete["movements"]["C0"],
        movement("completed", 1, Some(1), Some(3), Some("granted"))
    );
    assert_eq!(
        complete["movements"]["D0"],
        movement("completed", 1, Some(2), Some(4), Some("granted"))
    );
}

#[test]
fn b05_replay_repeats_the_timetable_byte_for_byte() {
    let original = simulate_fixture();
    assert_eq!(simulate_fixture(), original);
    assert_eq!(expect_success(run_cli("replay", &original)), original);
}

#[test]
fn b05_replay_rejects_a_forged_arrival_or_missing_point_lock() {
    let original: Value = serde_json::from_slice(&simulate_fixture()).expect("B05 report");

    let mut changed = original.clone();
    changed["steps"][4]["state"]["movements"]["A0"]["arrived_tick"] = json!(4);
    expect_rejection("replay", &changed, "replay mismatch");

    let mut changed = original;
    changed["steps"][0]["state"]["railway"]["locks"]
        .as_object_mut()
        .expect("route holds")
        .remove("point:east-throat")
        .expect("first departure holds the east throat");
    expect_rejection("replay", &changed, "replay mismatch");
}

#[test]
fn b05_rejects_invalid_timetable_rows_and_unexpected_events() {
    for (pointer, value) in [
        ("/timetable/movements/0/id", json!("")),
        ("/timetable/movements/0/id", json!("A1")),
        ("/timetable/movements/0/locomotive", json!("unknown")),
        ("/timetable/movements/0/route", json!("unknown")),
        ("/timetable/movements/0/route", json!("a-onward")),
        ("/timetable/movements/0/departure_tick", json!(0)),
        ("/timetable/movements/1/route", json!("b-to-platform")),
        (
            "/events/0",
            json!({"type": "reserve_routes", "requests": []}),
        ),
        ("/events/0", json!({"type": "tick", "timestamp": 1})),
    ] {
        let mut scenario = fixture();
        *scenario
            .pointer_mut(pointer)
            .expect("fixture field to change") = value;
        expect_rejection("simulate", &scenario, "error:");
    }
}
