use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use serde_json::{Value, json};

const BINARY: &str = env!("CARGO_BIN_EXE_model-railway-control");
const FIXTURE: &str = include_str!("fixtures/b03.json");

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
        .expect("write B03 input");
    child.wait_with_output().expect("collect B03 output")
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
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/b03.json");
    let output = Command::new(BINARY)
        .arg("simulate")
        .arg(file)
        .output()
        .expect("run the B03 fixture");
    expect_success(output)
}

fn simulate_scenario(scenario: &Value) -> Value {
    let input = serde_json::to_vec(scenario).expect("encode B03 scenario");
    serde_json::from_slice(&expect_success(run("simulate", &input))).expect("read B03 report")
}

fn fixture() -> Value {
    serde_json::from_str(FIXTURE).expect("read the B03 fixture")
}

#[test]
fn b03_replay_repeats_the_full_recording_across_processes() {
    let recorded = simulate_fixture();
    assert_eq!(simulate_fixture(), recorded);
    assert_eq!(expect_success(run("replay", &recorded)), recorded);
}

const SHUNTER: &str = "shunter";
const MAIN_TRAIN: &str = "main-train";
const TO_HEADSHUNT: &str = "to-headshunt";
const TO_GOODS: &str = "to-goods";
const MAIN_ROUTE: &str = "workington-to-station";

fn train(
    id: &str,
    block: &str,
    position: u32,
    speed: u32,
    route: Option<&str>,
    direction: &str,
    facing: &str,
) -> Value {
    json!({
        "id": id, "block": block, "position_mm": position,
        "speed_mm_per_tick": speed, "active_route": route,
        "direction": direction, "facing": facing
    })
}

fn decision(locomotive: &str, route: Option<&str>, result: &str) -> Value {
    json!({"locomotive": locomotive, "route": route, "result": result})
}

fn speed_command(locomotive: &str) -> Value {
    json!({"type": "set_speed", "locomotive": locomotive, "speed_mm_per_tick": 250})
}

fn holds(routes: &[(&str, &str, &[&str])]) -> Value {
    let mut locks = serde_json::Map::new();
    for (locomotive, route, resources) in routes {
        for resource in *resources {
            assert!(
                locks
                    .insert(
                        (*resource).into(),
                        json!({"locomotive": locomotive, "route": route}),
                    )
                    .is_none(),
                "the hand-checked fixture assigns {resource} once",
            );
        }
    }
    Value::Object(locks)
}

fn snapshot(
    tick: usize,
    locomotives: [Value; 2],
    [station, workington, lead, headshunt, goods]: [Option<&str>; 5],
    locks: &Value,
    point: &str,
) -> Value {
    json!({
        "tick": tick,
        "locomotives": locomotives,
        "occupancy": {
            "up-station": station, "up-workington": workington, "xo3-lead": lead,
            "headshunt": headshunt, "goods-siding": goods
        },
        "locks": locks,
        "points": {"xo3-main": point, "xo3-yard": point}
    })
}

#[test]
fn b03_maryport_shunt_keeps_the_footprint_and_locks_through_reversal() {
    let report: Value = serde_json::from_slice(&simulate_fixture()).expect("read B03 report");
    let steps = report["steps"].as_array().expect("reported events");
    assert_eq!(report["scenario"], fixture());

    let entry_route = (
        SHUNTER,
        TO_HEADSHUNT,
        &[
            "block:up-station",
            "block:xo3-lead",
            "block:headshunt",
            "point:xo3-main",
            "point:xo3-yard",
        ][..],
    );
    let goods_route = (
        SHUNTER,
        TO_GOODS,
        &["block:headshunt", "block:goods-siding", "point:xo3-yard"][..],
    );
    let main_route = (
        MAIN_TRAIN,
        MAIN_ROUTE,
        &["block:up-workington", "block:up-station", "point:xo3-main"][..],
    );
    let entry = holds(&[entry_route]);
    let both = holds(&[goods_route, main_route]);
    let goods = holds(&[goods_route]);
    let empty = holds(&[]);

    let staged = [Some(SHUNTER), Some(MAIN_TRAIN), None, None, None];
    let crossing_from_up = [
        Some(SHUNTER),
        Some(MAIN_TRAIN),
        Some(SHUNTER),
        Some(SHUNTER),
        None,
    ];
    let clearing_lead = [None, Some(MAIN_TRAIN), Some(SHUNTER), Some(SHUNTER), None];
    let in_headshunt = [None, Some(MAIN_TRAIN), None, Some(SHUNTER), None];
    let both_crossing = [
        Some(MAIN_TRAIN),
        Some(MAIN_TRAIN),
        None,
        Some(SHUNTER),
        None,
    ];
    let main_clear = [Some(MAIN_TRAIN), None, None, Some(SHUNTER), None];
    let crossing_from_yard = [Some(MAIN_TRAIN), None, None, Some(SHUNTER), Some(SHUNTER)];
    let exchanged = [Some(MAIN_TRAIN), None, None, None, Some(SHUNTER)];

    let main_waits = train(MAIN_TRAIN, "up-workington", 0, 0, None, "forward", "a");
    let main_staged = train(
        MAIN_TRAIN,
        "up-workington",
        0,
        0,
        Some(MAIN_ROUTE),
        "forward",
        "a",
    );
    let main_moving = |position| {
        train(
            MAIN_TRAIN,
            "up-station",
            position,
            250,
            Some(MAIN_ROUTE),
            "forward",
            "a",
        )
    };
    let main_stops = train(MAIN_TRAIN, "up-station", 0, 0, None, "forward", "a");
    let forward = |block, position, speed, route| {
        train(SHUNTER, block, position, speed, route, "forward", "b")
    };
    let reverse = |block, position, speed, route| {
        train(SHUNTER, block, position, speed, route, "reverse", "a")
    };
    assert_eq!(
        report["initial"],
        snapshot(
            0,
            [forward("up-station", 1000, 0, None), main_waits.clone()],
            staged,
            &empty,
            "normal"
        )
    );

    // Hand-calculated step snapshots assert both heads, the tail footprint,
    // the held route resources and the point settings at every checkpoint.
    let expected_states = [
        snapshot(
            0,
            [
                forward("up-station", 1000, 0, Some(TO_HEADSHUNT)),
                main_waits.clone(),
            ],
            staged,
            &entry,
            "reverse",
        ),
        snapshot(
            0,
            [
                forward("up-station", 1000, 0, Some(TO_HEADSHUNT)),
                main_waits.clone(),
            ],
            staged,
            &entry,
            "reverse",
        ),
        snapshot(
            1,
            [
                forward("headshunt", 50, 250, Some(TO_HEADSHUNT)),
                main_waits.clone(),
            ],
            crossing_from_up,
            &entry,
            "reverse",
        ),
        snapshot(
            1,
            [
                forward("headshunt", 50, 250, Some(TO_HEADSHUNT)),
                main_waits.clone(),
            ],
            crossing_from_up,
            &entry,
            "reverse",
        ),
        snapshot(
            2,
            [
                forward("headshunt", 300, 250, Some(TO_HEADSHUNT)),
                main_waits.clone(),
            ],
            clearing_lead,
            &entry,
            "reverse",
        ),
        snapshot(
            3,
            [
                forward("headshunt", 550, 250, Some(TO_HEADSHUNT)),
                main_waits.clone(),
            ],
            in_headshunt,
            &entry,
            "reverse",
        ),
        snapshot(
            4,
            [
                forward("headshunt", 800, 250, Some(TO_HEADSHUNT)),
                main_waits.clone(),
            ],
            in_headshunt,
            &entry,
            "reverse",
        ),
        snapshot(
            5,
            [forward("headshunt", 1000, 0, None), main_waits.clone()],
            in_headshunt,
            &empty,
            "reverse",
        ),
        snapshot(
            5,
            [forward("headshunt", 1000, 0, None), main_waits.clone()],
            in_headshunt,
            &empty,
            "reverse",
        ),
        snapshot(
            5,
            [reverse("headshunt", 700, 0, None), main_waits],
            in_headshunt,
            &empty,
            "reverse",
        ),
        snapshot(
            5,
            [reverse("headshunt", 700, 0, Some(TO_GOODS)), main_staged],
            in_headshunt,
            &both,
            "normal",
        ),
        snapshot(
            6,
            [
                reverse("headshunt", 450, 250, Some(TO_GOODS)),
                main_moving(750),
            ],
            both_crossing,
            &both,
            "normal",
        ),
        snapshot(
            7,
            [
                reverse("headshunt", 200, 250, Some(TO_GOODS)),
                main_moving(500),
            ],
            main_clear,
            &both,
            "normal",
        ),
        snapshot(
            8,
            [
                reverse("goods-siding", 950, 250, Some(TO_GOODS)),
                main_moving(250),
            ],
            crossing_from_yard,
            &both,
            "normal",
        ),
        snapshot(
            9,
            [
                reverse("goods-siding", 700, 250, Some(TO_GOODS)),
                main_stops.clone(),
            ],
            crossing_from_yard,
            &goods,
            "normal",
        ),
        snapshot(
            10,
            [
                reverse("goods-siding", 450, 250, Some(TO_GOODS)),
                main_stops.clone(),
            ],
            exchanged,
            &goods,
            "normal",
        ),
        snapshot(
            11,
            [
                reverse("goods-siding", 200, 250, Some(TO_GOODS)),
                main_stops.clone(),
            ],
            exchanged,
            &goods,
            "normal",
        ),
        snapshot(
            12,
            [reverse("goods-siding", 0, 0, None), main_stops],
            exchanged,
            &empty,
            "normal",
        ),
    ];
    assert_eq!(steps.len(), expected_states.len());
    for (index, (actual, state)) in steps.iter().zip(expected_states).enumerate() {
        let sequence = index + 1;
        let (decisions, commands) = match sequence {
            1 => (
                vec![
                    decision(SHUNTER, Some(TO_HEADSHUNT), "granted"),
                    decision(MAIN_TRAIN, Some(MAIN_ROUTE), "route_conflict"),
                ],
                vec![speed_command(SHUNTER)],
            ),
            2 | 4 => (vec![decision(SHUNTER, None, "locomotive_busy")], vec![]),
            9 => (
                vec![decision(SHUNTER, Some(TO_GOODS), "wrong_direction")],
                vec![],
            ),
            10 => (
                vec![decision(SHUNTER, None, "reversed")],
                vec![
                    json!({"type": "set_direction", "locomotive": SHUNTER, "direction": "reverse"}),
                ],
            ),
            11 => (
                vec![
                    decision(SHUNTER, Some(TO_GOODS), "granted"),
                    decision(MAIN_TRAIN, Some(MAIN_ROUTE), "granted"),
                ],
                vec![speed_command(SHUNTER), speed_command(MAIN_TRAIN)],
            ),
            _ => (vec![], vec![]),
        };
        assert_eq!(
            actual,
            &json!({
                "sequence": sequence, "state": state, "decisions": decisions,
                "commands": commands, "acknowledgements": commands,
            }),
            "event {sequence}",
        );
    }
}

#[test]
fn b03_replay_rejects_changes_to_the_reversal_or_point_lock() {
    let recorded: Value = serde_json::from_slice(&simulate_fixture()).expect("read B03 report");
    for (pointer, modified, sequence) in [
        ("/steps/9/state/locomotives/0/position_mm", json!(1000), 10),
        (
            "/steps/0/state/locks/point:xo3-yard/route",
            json!(TO_GOODS),
            1,
        ),
    ] {
        let mut changed = recorded.clone();
        *changed.pointer_mut(pointer).expect("known recorded field") = modified;
        let input = serde_json::to_vec(&changed).expect("encode modified report");
        let output = run("replay", &input);

        assert!(!output.status.success(), "accepted changed {pointer}");
        assert!(output.stdout.is_empty(), "emitted a tampered report");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains(&format!("replay mismatch: step {sequence}")),
            "{stderr}"
        );
    }
}

fn request(locomotive: &str, route: &str) -> Value {
    json!({
        "type": "reserve_routes",
        "requests": [{"locomotive": locomotive, "route": route}]
    })
}

#[test]
fn b03_occupied_intermediate_lead_denies_the_entire_route() {
    let mut scenario = fixture();
    scenario["locomotives"][1]["start_block"] = json!("xo3-lead");
    scenario["locomotives"][1]["start_facing"] = json!("b");
    scenario["locomotives"][1]["length_mm"] = json!(100);
    scenario["events"] = json!([request(SHUNTER, TO_HEADSHUNT)]);
    let report = simulate_scenario(&scenario);
    let step = &report["steps"][0];

    assert!(report["initial"]["occupancy"]["headshunt"].is_null());
    assert_eq!(report["initial"]["occupancy"]["xo3-lead"], MAIN_TRAIN);
    assert_eq!(
        step["decisions"],
        json!([decision(SHUNTER, Some(TO_HEADSHUNT), "block_occupied")])
    );
    assert_eq!(step["state"], report["initial"]);
    assert_eq!(step["commands"], json!([]));
    assert_eq!(step["acknowledgements"], json!([]));
}

#[test]
fn b03_main_route_waits_for_the_contained_stop_even_after_the_tail_clears() {
    let mut scenario = fixture();
    let mut events = scenario["events"].as_array().expect("fixture events")[..6].to_vec();
    events.extend([
        request(MAIN_TRAIN, MAIN_ROUTE),
        json!({"type": "tick"}),
        json!({"type": "tick"}),
        request(MAIN_TRAIN, MAIN_ROUTE),
    ]);
    scenario["events"] = json!(events);
    let report = simulate_scenario(&scenario);
    let steps = report["steps"].as_array().expect("B03 events");

    let cleared = &steps[5]["state"];
    assert!(cleared["occupancy"]["up-station"].is_null());
    assert!(cleared["occupancy"]["xo3-lead"].is_null());
    assert_eq!(cleared["locks"]["point:xo3-main"]["locomotive"], SHUNTER);
    assert_eq!(
        steps[6]["decisions"],
        json!([decision(MAIN_TRAIN, Some(MAIN_ROUTE), "route_conflict")])
    );
    assert_eq!(steps[6]["state"], *cleared);
    assert_eq!(steps[6]["commands"], json!([]));

    assert_eq!(steps[8]["state"]["locks"], json!({}));
    assert_eq!(
        steps[9]["decisions"],
        json!([decision(MAIN_TRAIN, Some(MAIN_ROUTE), "granted")])
    );
    assert_eq!(steps[9]["commands"], json!([speed_command(MAIN_TRAIN)]));
    assert_eq!(steps[9]["state"]["points"]["xo3-main"], "normal");
}

#[test]
fn b03_rejects_a_headshunt_that_cannot_hold_the_train_clear() {
    let mut scenario = fixture();
    scenario["shunting"]["blocks"][3]["length_mm"] = json!(300);
    scenario["events"] = json!([request(SHUNTER, TO_HEADSHUNT)]);
    let report = simulate_scenario(&scenario);
    let step = &report["steps"][0];

    assert_eq!(
        step["decisions"],
        json!([decision(
            SHUNTER,
            Some(TO_HEADSHUNT),
            "destination_too_short"
        )])
    );
    assert_eq!(step["state"], report["initial"]);
    assert_eq!(step["commands"], json!([]));
    assert_eq!(step["acknowledgements"], json!([]));
}

#[test]
fn b03_rejects_shortcuts_and_invalid_oriented_topology() {
    let cases = [
        (
            "/shunting/routes/1/blocks",
            json!(["xo3-lead", "goods-siding"]),
        ),
        (
            "/shunting/routes/0/blocks",
            json!(["up-workington", "up-station", "xo3-lead"]),
        ),
        ("/shunting/points/1/reverse/end", json!("a")),
        ("/shunting/points/0/normal/block", json!("missing")),
        ("/shunting/blocks/2/length_mm", json!(0)),
        ("/locomotives/1/start_block", json!("up-station")),
        ("/locomotives/0/start_facing", json!("north")),
        (
            "/events/1",
            json!({"type": "reverse", "locomotive": SHUNTER, "extra": true}),
        ),
    ];
    for (pointer, value) in cases {
        let mut scenario = fixture();
        *scenario.pointer_mut(pointer).expect("known scenario field") = value;
        let input = serde_json::to_vec(&scenario).expect("encode invalid B03 scenario");
        let output = run("simulate", &input);
        assert!(!output.status.success(), "accepted invalid {pointer}");
        assert!(output.stdout.is_empty(), "emitted report for {pointer}");
    }
}
