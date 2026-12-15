use std::io::Write;
use std::process::{Command, Output, Stdio};

use serde_json::{Value, json};

const BINARY: &str = env!("CARGO_BIN_EXE_model-railway-control");
const FIXTURE: &str = include_str!("fixtures/b02.json");

fn run(subcommand: &str, input: &[u8]) -> Output {
    let mut child = Command::new(BINARY)
        .args([subcommand, "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start model-railway-control");

    child
        .stdin
        .take()
        .expect("open stdin")
        .write_all(input)
        .expect("write JSON input");
    child.wait_with_output().expect("collect CLI output")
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

fn simulate_fixture() -> Vec<u8> {
    expect_success(run("simulate", FIXTURE.as_bytes()))
}

fn simulate_json(scenario: &Value) -> Value {
    let input = serde_json::to_vec(scenario).expect("encode B02 scenario");
    serde_json::from_slice(&expect_success(run("simulate", &input))).expect("read B02 report")
}

fn fixture() -> Value {
    serde_json::from_str(FIXTURE).expect("read the B02 fixture")
}

fn train(id: &str, block: &str, position: u32, speed: u32, route: Option<&str>) -> Value {
    json!({
        "id": id, "block": block, "position_mm": position,
        "speed_mm_per_tick": speed, "active_route": route
    })
}

fn locks(routes: &[(&str, &str, [&str; 3])]) -> Value {
    let mut held = serde_json::Map::new();
    for (locomotive, route, resources) in routes {
        for resource in resources {
            assert!(
                held.insert(
                    (*resource).into(),
                    json!({"locomotive": locomotive, "route": route}),
                )
                .is_none(),
                "the independent fixture must assign {resource} once"
            );
        }
    }
    Value::Object(held)
}

fn snapshot(
    tick: u64,
    locomotives: [Value; 2],
    [west, main, siding, east]: [Option<&str>; 4],
    locks: &Value,
    [west_point, east_point]: [&str; 2],
) -> Value {
    json!({
        "tick": tick,
        "locomotives": locomotives,
        "occupancy": {"west": west, "main": main, "siding": siding, "east": east},
        "locks": locks,
        "points": {"west-point": west_point, "east-point": east_point}
    })
}

fn decision(locomotive: &str, route: &str, result: &str) -> Value {
    json!({"locomotive": locomotive, "route": route, "result": result})
}

#[test]
fn b02_known_answer_excludes_conflicts_retains_holds_and_swaps_trains() {
    let report: Value = serde_json::from_slice(&simulate_fixture()).expect("read B02 report");
    assert_eq!(report["scenario"], fixture());

    let empty = locks(&[]);
    let west_main = (
        "A",
        "west-main",
        ["block:west", "block:main", "point:west-point"],
    );
    let east_siding = (
        "B",
        "east-siding",
        ["block:east", "block:siding", "point:east-point"],
    );
    let main_east = (
        "A",
        "main-east",
        ["block:main", "block:east", "point:east-point"],
    );
    let siding_west = (
        "B",
        "siding-west",
        ["block:siding", "block:west", "point:west-point"],
    );
    let first = locks(&[west_main]);
    let entry = locks(&[west_main, east_siding]);
    let exit = locks(&[main_east, siding_west]);
    let approaches = [Some("A"), None, None, Some("B")];
    let branches = [None, Some("A"), Some("B"), None];
    let tails_entering = [Some("A"), Some("A"), Some("B"), Some("B")];
    let tails_exiting = [Some("B"), Some("A"), Some("B"), Some("A")];
    let exchanged = [Some("B"), None, None, Some("A")];
    let normal = ["normal", "normal"];
    let entry_points = ["normal", "reverse"];
    let exit_points = ["reverse", "normal"];

    assert_eq!(
        report["initial"],
        snapshot(
            0,
            [
                train("A", "west", 1000, 0, None),
                train("B", "east", 1000, 0, None)
            ],
            approaches,
            &empty,
            normal,
        )
    );

    let expected_states = [
        snapshot(
            0,
            [
                train("A", "west", 1000, 0, Some("west-main")),
                train("B", "east", 1000, 0, None),
            ],
            approaches,
            &first,
            normal,
        ),
        snapshot(
            0,
            [
                train("A", "west", 1000, 0, Some("west-main")),
                train("B", "east", 1000, 0, Some("east-siding")),
            ],
            approaches,
            &entry,
            entry_points,
        ),
        snapshot(
            1,
            [
                train("A", "main", 400, 400, Some("west-main")),
                train("B", "siding", 400, 400, Some("east-siding")),
            ],
            tails_entering,
            &entry,
            entry_points,
        ),
        snapshot(
            2,
            [
                train("A", "main", 800, 400, Some("west-main")),
                train("B", "siding", 800, 400, Some("east-siding")),
            ],
            branches,
            &entry,
            entry_points,
        ),
        snapshot(
            3,
            [
                train("A", "main", 1000, 0, None),
                train("B", "siding", 1000, 0, None),
            ],
            branches,
            &empty,
            entry_points,
        ),
        snapshot(
            3,
            [
                train("A", "main", 1000, 0, Some("main-east")),
                train("B", "siding", 1000, 0, Some("siding-west")),
            ],
            branches,
            &exit,
            exit_points,
        ),
        snapshot(
            4,
            [
                train("A", "east", 400, 400, Some("main-east")),
                train("B", "west", 400, 400, Some("siding-west")),
            ],
            tails_exiting,
            &exit,
            exit_points,
        ),
        snapshot(
            5,
            [
                train("A", "east", 800, 400, Some("main-east")),
                train("B", "west", 800, 400, Some("siding-west")),
            ],
            exchanged,
            &exit,
            exit_points,
        ),
        snapshot(
            6,
            [
                train("A", "east", 1000, 0, None),
                train("B", "west", 1000, 0, None),
            ],
            exchanged,
            &empty,
            exit_points,
        ),
    ];

    let steps = report["steps"].as_array().expect("B02 steps");
    assert_eq!(steps.len(), expected_states.len());
    for (index, (actual, state)) in steps.iter().zip(expected_states).enumerate() {
        let sequence = index + 1;
        let (decisions, addressed): (Vec<_>, &[&str]) = match sequence {
            1 => (
                vec![
                    decision("A", "west-main", "granted"),
                    decision("B", "east-main", "route_conflict"),
                ],
                &["A"],
            ),
            2 => (vec![decision("B", "east-siding", "granted")], &["B"]),
            6 => (
                vec![
                    decision("A", "main-east", "granted"),
                    decision("B", "siding-west", "granted"),
                ],
                &["A", "B"],
            ),
            _ => (vec![], &[]),
        };
        let commands: Vec<_> = addressed
            .iter()
            .map(|id| json!({"locomotive": id, "speed_mm_per_tick": 400}))
            .collect();
        assert_eq!(
            actual,
            &json!({
                "sequence": sequence, "state": state,
                "commands": commands, "acknowledgements": commands, "decisions": decisions
            }),
            "event {sequence}"
        );
    }
}

#[test]
fn b02_arbitrates_competing_requests_in_recorded_order() {
    let mut scenario = fixture();
    let mut batch = scenario["events"][0].clone();
    batch["requests"]
        .as_array_mut()
        .expect("request list")
        .reverse();
    scenario["events"] = json!([batch]);
    let report = simulate_json(&scenario);
    let step = &report["steps"][0];

    assert_eq!(
        step["decisions"],
        json!([
            decision("B", "east-main", "granted"),
            decision("A", "west-main", "route_conflict")
        ])
    );
    assert_eq!(
        step["commands"],
        json!([{"locomotive": "B", "speed_mm_per_tick": 400}])
    );
    assert_eq!(
        step["state"]["locks"]["block:main"],
        json!({"locomotive": "B", "route": "east-main"})
    );
    assert!(step["state"]["locks"]["point:west-point"].is_null());
    assert_eq!(step["state"]["occupancy"], report["initial"]["occupancy"]);
}

#[test]
fn b02_conflicting_route_waits_for_release_after_tail_clearance() {
    let mut scenario = fixture();
    scenario["locomotives"][1]["start_block"] = json!("siding");
    let requests = json!({"type": "reserve_routes", "requests": [
        {"locomotive": "B", "route": "siding-west"}
    ]});
    scenario["events"] = json!([
        {"type": "reserve_routes", "requests": [{"locomotive": "A", "route": "west-main"}]},
        {"type": "tick"},
        {"type": "tick"},
        requests,
        {"type": "tick"},
        requests
    ]);
    let report = simulate_json(&scenario);
    let steps = report["steps"].as_array().expect("B02 steps");

    assert!(steps[2]["state"]["occupancy"]["west"].is_null());
    assert_eq!(
        steps[3]["decisions"],
        json!([decision("B", "siding-west", "route_conflict")])
    );
    assert_eq!(steps[3]["commands"], json!([]));
    assert_eq!(steps[3]["acknowledgements"], json!([]));
    assert_eq!(steps[3]["state"], steps[2]["state"]);
    assert_eq!(steps[3]["state"]["points"]["west-point"], "normal");
    assert_eq!(steps[4]["state"]["locks"], json!({}));
    assert_eq!(
        steps[5]["decisions"],
        json!([decision("B", "siding-west", "granted")])
    );
    assert_eq!(steps[5]["state"]["points"]["west-point"], "reverse");
    assert_eq!(
        steps[5]["state"]["locks"]["point:west-point"],
        json!({"locomotive": "B", "route": "siding-west"})
    );
}

#[test]
fn b02_busy_train_keeps_its_original_route_until_a_contained_stop() {
    let mut scenario = fixture();
    scenario["locomotives"][1]["start_block"] = json!("siding");
    let enter = json!({"locomotive": "A", "route": "west-main"});
    let onward = json!({"locomotive": "A", "route": "main-east"});
    scenario["events"] = json!([
        {"type": "reserve_routes", "requests": [enter]},
        {"type": "tick"},
        {"type": "tick"},
        {"type": "reserve_routes", "requests": [enter, onward]},
        {"type": "tick"},
        {"type": "reserve_routes", "requests": [onward]}
    ]);
    let report = simulate_json(&scenario);
    let steps = &report["steps"];
    // The tail has cleared West, but A is still moving on Main.
    let moving = &steps[2]["state"];
    assert!(moving["occupancy"]["west"].is_null());
    assert_eq!(moving["locomotives"][0]["speed_mm_per_tick"], 400);
    assert_eq!(
        steps[3]["decisions"],
        json!([
            decision("A", "west-main", "locomotive_busy"),
            decision("A", "main-east", "locomotive_busy")
        ])
    );
    assert_eq!(steps[3]["commands"], json!([]));
    assert_eq!(steps[3]["acknowledgements"], json!([]));
    assert_eq!(&steps[3]["state"], moving);
    assert_eq!(steps[3]["state"]["locks"], steps[0]["state"]["locks"]);
    assert_eq!(steps[4]["state"]["locks"], json!({}));
    assert_eq!(
        steps[5]["decisions"],
        json!([decision("A", "main-east", "granted")])
    );
    let replay = expect_success(run("replay", &serde_json::to_vec(&report).unwrap()));
    assert_eq!(serde_json::from_slice::<Value>(&replay).unwrap(), report);
}

#[test]
fn b02_rejects_occupied_destination_and_invalid_requests_without_effects() {
    let mut scenario = fixture();
    scenario["locomotives"][1]["start_block"] = json!("main");
    scenario["events"] = json!([{"type": "reserve_routes", "requests": [
        {"locomotive": "A", "route": "west-main"},
        {"locomotive": "A", "route": "siding-west"},
        {"locomotive": "missing", "route": "west-main"},
        {"locomotive": "A", "route": "missing"}
    ]}]);
    let report = simulate_json(&scenario);
    let step = &report["steps"][0];

    assert_eq!(
        step["decisions"],
        json!([
            decision("A", "west-main", "destination_occupied"),
            decision("A", "siding-west", "wrong_origin"),
            decision("missing", "west-main", "unknown_locomotive"),
            decision("A", "missing", "unknown_route"),
        ])
    );
    assert_eq!(step["state"], report["initial"]);
    assert_eq!(step["commands"], json!([]));
    assert_eq!(step["acknowledgements"], json!([]));
}

#[test]
fn b02_replay_repeats_the_full_recording_across_processes() {
    let original = simulate_fixture();
    assert_eq!(simulate_fixture(), original);
    assert_eq!(expect_success(run("replay", &original)), original);
}

#[test]
fn b02_replay_rejects_a_missing_point_lock() {
    let mut report: Value = serde_json::from_slice(&simulate_fixture()).expect("read B02 report");
    report["steps"][0]["state"]["locks"]
        .as_object_mut()
        .expect("recorded locks")
        .remove("point:west-point")
        .expect("original point hold");
    let tampered = serde_json::to_vec(&report).expect("encode tampered report");
    let output = run("replay", &tampered);

    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    let diagnostic = String::from_utf8_lossy(&output.stderr);
    assert!(
        diagnostic.contains("replay mismatch: step 1"),
        "{diagnostic}"
    );
}

#[test]
fn b02_rejects_unidentified_resources_and_ambiguous_point_connections() {
    let reject = |scenario: &Value, reason: &str| {
        let output = run("simulate", &serde_json::to_vec(scenario).unwrap());
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        let diagnostic = String::from_utf8_lossy(&output.stderr);
        assert!(diagnostic.contains(reason), "{diagnostic}");
    };
    for (field, kind) in [
        ("/passing_loop/blocks/0/id", "block"),
        ("/passing_loop/points/0/id", "point"),
        ("/passing_loop/routes/0/id", "route"),
        ("/locomotives/0/id", "locomotive"),
    ] {
        let mut scenario = fixture();
        *scenario.pointer_mut(field).unwrap() = json!("  ");
        reject(&scenario, &format!("blank or duplicate {kind} ID"));
    }
    let mut scenario = fixture();
    let points = scenario["passing_loop"]["points"].as_array_mut().unwrap();
    let mut duplicate = points[0].clone();
    duplicate["id"] = json!("other-west-point");
    points.push(duplicate);
    reject(
        &scenario,
        "route west-main must match exactly one point connection",
    );
}

#[test]
fn b02_rejects_invalid_topology_train_values_and_event_shapes() {
    let one_train = fixture()["locomotives"][0].clone();
    let cases = [
        ("/schema_version", json!(2)),
        ("/passing_loop/blocks/0/length_mm", json!(0)),
        ("/passing_loop/blocks/0/speed_limit_mm_per_tick", json!(0)),
        ("/passing_loop/blocks/0/id", json!("east")),
        ("/passing_loop/points/0/id", json!("east-point")),
        ("/passing_loop/points/0/reverse", json!("main")),
        ("/passing_loop/points/0/reverse", json!("missing")),
        ("/passing_loop/routes/0/id", json!("east-main")),
        ("/passing_loop/routes/0/to", json!("east")),
        ("/passing_loop/routes", json!([])),
        ("/locomotives", json!([one_train])),
        ("/locomotives/1/start_block", json!("west")),
        ("/locomotives/1/id", json!("A")),
        ("/locomotives/1/length_mm", json!(0)),
        ("/locomotives/1/length_mm", json!(1000)),
        ("/locomotives/1/cruise_speed_mm_per_tick", json!(0)),
        ("/locomotives/1/cruise_speed_mm_per_tick", json!(401)),
        ("/events/2", json!({"type": "tick", "millimetres": 1})),
        (
            "/events/2",
            json!({"type": "set_speed", "locomotive": "A", "speed_mm_per_tick": 400}),
        ),
    ];
    for (field, value) in cases {
        let mut scenario = fixture();
        *scenario.pointer_mut(field).expect("fixture property") = value;
        let input = serde_json::to_vec(&scenario).expect("encode invalid scenario");
        let output = run("simulate", &input);
        assert!(!output.status.success(), "accepted invalid {field}");
        assert!(output.stdout.is_empty(), "emitted report for {field}");
    }
}
