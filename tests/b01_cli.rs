use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use serde_json::{Value, json};

const BINARY: &str = env!("CARGO_BIN_EXE_model-railway-control");

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/b01.json")).expect("read the B01 fixture")
}

fn simulate_fixture() -> Vec<u8> {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/b01.json");
    successful_output(
        Command::new(BINARY)
            .arg("simulate")
            .arg(fixture)
            .output()
            .expect("run B01 simulation"),
    )
}

fn run_with_json(subcommand: &str, input: &[u8]) -> Output {
    let mut child = Command::new(BINARY)
        .args([subcommand, "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run B01 command with stdin");

    child
        .stdin
        .take()
        .expect("open stdin")
        .write_all(input)
        .expect("send JSON to stdin");
    child.wait_with_output().expect("read B01 output")
}

fn successful_output(output: Output) -> Vec<u8> {
    assert!(
        output.status.success(),
        "unexpected error: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty());
    output.stdout
}

fn state(
    tick: usize,
    block: &str,
    position_mm: u32,
    loop_position_mm: u32,
    completed_laps: u32,
    speed: u32,
) -> Value {
    json!({
        "requested_speed_mm_per_tick": speed,
        "observation": {
            "tick": tick,
            "block": block,
            "occupied_by": "loco-1",
            "position_mm": position_mm,
            "speed_mm_per_tick": speed,
            "loop_position_mm": loop_position_mm,
            "completed_laps": completed_laps
        }
    })
}

#[test]
fn b01_starts_autonomously_and_keeps_running_after_three_laps() {
    let report: Value = serde_json::from_slice(&simulate_fixture()).expect("read B01 report");
    assert_eq!(report["scenario"], fixture());
    assert_eq!(report["initial"], state(0, "west", 0, 0, 0, 0));

    // Check exact block-boundary assignment, wrapped distance, and lap count
    // against hand-calculated observations at all ticks.
    let expected = [
        ("north", 0, 140, 0),
        ("north", 140, 280, 0),
        ("east", 70, 420, 0),
        ("east", 210, 560, 0),
        ("west", 0, 0, 1),
        ("north", 0, 140, 1),
        ("north", 140, 280, 1),
        ("east", 70, 420, 1),
        ("east", 210, 560, 1),
        ("west", 0, 0, 2),
        ("north", 0, 140, 2),
        ("north", 140, 280, 2),
        ("east", 70, 420, 2),
        ("east", 210, 560, 2),
        ("west", 0, 0, 3),
        ("north", 0, 140, 3),
    ];
    let steps = report["steps"].as_array().expect("B01 steps");
    assert_eq!(steps.len(), expected.len());
    for (index, (actual, expected)) in steps.iter().zip(expected).enumerate() {
        let (block, position, loop_position, laps) = expected;
        let tick = index + 1;
        let station_record =
            (tick == 1).then(|| json!({"locomotive": "loco-1", "speed_mm_per_tick": 140}));
        assert_eq!(
            actual,
            &json!({
                "sequence": tick,
                "decision": "advanced",
                "command": station_record,
                "acknowledgement": station_record,
                "state": state(tick, block, position, loop_position, laps, 140)
            }),
            "tick {tick}"
        );
    }
}

#[test]
fn b01_replay_reproduces_the_recording_across_processes() {
    let original = simulate_fixture();
    assert_eq!(simulate_fixture(), original);
    assert_eq!(
        successful_output(run_with_json("replay", &original)),
        original
    );
}

#[test]
fn b01_replay_rejects_a_tampered_lap_count() {
    let mut report: Value = serde_json::from_slice(&simulate_fixture()).expect("read B01 report");
    report["steps"][4]["state"]["observation"]["completed_laps"] = json!(0);
    let tampered = serde_json::to_vec(&report).expect("encode tampered report");
    let output = run_with_json("replay", &tampered);

    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    let diagnostic = String::from_utf8_lossy(&output.stderr);
    assert!(diagnostic.contains("replay mismatch"), "{diagnostic}");
    assert!(diagnostic.contains("step 5"), "{diagnostic}");
}

#[test]
fn b01_rejects_invalid_loop_configuration_and_manual_events() {
    let invalid_cases = [
        ("/schema_version", json!(2)),
        ("/loop/blocks", json!([])),
        ("/loop/blocks/0/id", json!(" ")),
        ("/loop/blocks/1/id", json!("west")),
        ("/loop/blocks/0/length_mm", json!(0)),
        ("/loop/blocks/0/speed_limit_mm_per_tick", json!(0)),
        ("/locomotive/id", json!(" ")),
        ("/cruise_speed_mm_per_tick", json!(0)),
        ("/cruise_speed_mm_per_tick", json!(141)),
        (
            "/events/0",
            json!({"type": "set_speed", "locomotive": "loco-1", "speed_mm_per_tick": 100}),
        ),
        (
            "/events/0",
            json!({"type": "tick", "speed_mm_per_tick": 100}),
        ),
    ];

    for (field, value) in invalid_cases {
        let mut scenario = fixture();
        *scenario.pointer_mut(field).expect("fixture field") = value;
        let input = serde_json::to_vec(&scenario).expect("encode invalid scenario");
        let output = run_with_json("simulate", &input);
        assert!(!output.status.success(), "accepted invalid {field}");
        assert!(output.stdout.is_empty(), "emitted report for {field}");
        let diagnostic = String::from_utf8_lossy(&output.stderr);
        assert!(diagnostic.starts_with("error: "), "{field}: {diagnostic}");
    }
}

#[test]
fn b01_counts_multiple_laps_crossed_in_one_tick() {
    let scenario = json!({
        "schema_version": 1,
        "loop": {
            "blocks": [
                {"id": "west", "length_mm": 3, "speed_limit_mm_per_tick": 20},
                {"id": "east", "length_mm": 4, "speed_limit_mm_per_tick": 20}
            ]
        },
        "locomotive": {"id": "loco-1"},
        "cruise_speed_mm_per_tick": 20,
        "events": [{"type": "tick"}, {"type": "tick"}]
    });
    let input = serde_json::to_vec(&scenario).expect("encode short loop");
    let output = successful_output(run_with_json("simulate", &input));
    let report: Value = serde_json::from_slice(&output).expect("read B01 report");

    assert_eq!(report["steps"][0]["state"], state(1, "east", 3, 6, 2, 20));
    assert_eq!(report["steps"][1]["state"], state(2, "east", 2, 5, 5, 20));
}

#[test]
fn topology_dispatch_keeps_duplicate_field_rejection_for_b00_and_b01() {
    let cases = [
        (include_str!("fixtures/b00.json"), r#""id": "block-1""#),
        (include_str!("fixtures/b01.json"), r#""id": "west""#),
    ];
    for (fixture, field) in cases {
        let input = fixture.replacen(field, &format!("{field}, {field}"), 1);
        let output = run_with_json("simulate", input.as_bytes());

        assert!(!output.status.success(), "accepted duplicate {field}");
        assert!(
            output.stdout.is_empty(),
            "emitted report for duplicate {field}"
        );
        let diagnostic = String::from_utf8_lossy(&output.stderr);
        assert!(
            diagnostic.contains("duplicate field `id`"),
            "{field}: {diagnostic}"
        );
    }
}
