use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use serde_json::{Value, json};

const BINARY: &str = env!("CARGO_BIN_EXE_model-railway-control");

fn simulate_fixture() -> Vec<u8> {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/b00.json");
    let output = Command::new(BINARY)
        .arg("simulate")
        .arg(fixture)
        .output()
        .expect("run B00 simulation");

    successful_output(output)
}

fn run_with_json(subcommand: &str, input: &[u8]) -> Output {
    let mut child = Command::new(BINARY)
        .args([subcommand, "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run B00 command with stdin");

    child
        .stdin
        .take()
        .expect("open stdin")
        .write_all(input)
        .expect("send JSON to stdin");
    child.wait_with_output().expect("read B00 output")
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

fn state(tick: u64, position_mm: u32, requested_speed: u32, observed_speed: u32) -> Value {
    json!({
        "requested_speed_mm_per_tick": requested_speed,
        "observation": {
            "tick": tick,
            "block": "block-1",
            "occupied_by": "loco-1",
            "position_mm": position_mm,
            "speed_mm_per_tick": observed_speed
        }
    })
}

#[test]
fn b00_command_station_and_motion_match_the_expected_trace() {
    let report: Value =
        serde_json::from_slice(&simulate_fixture()).expect("read simulation report");
    let scenario: Value =
        serde_json::from_str(include_str!("fixtures/b00.json")).expect("read the B00 fixture");
    assert_eq!(report["scenario"], scenario);
    assert_eq!(report["initial"], state(0, 0, 0, 0));

    // Each row fixes the decision, tick, position, requested speed,
    // observed speed and expected station command independently of the simulator.
    let expected = [
        ("applied", 0, 0, 150, 0, Some(150)),
        ("advanced", 1, 150, 150, 150, None),
        ("speed_above_limit", 1, 150, 150, 150, None),
        ("unknown_locomotive", 1, 150, 150, 150, None),
        ("advanced", 2, 300, 150, 150, None),
        ("applied", 2, 300, 0, 150, Some(0)),
        ("advanced", 3, 300, 0, 0, None),
        ("applied", 3, 300, 200, 0, Some(200)),
        ("advanced", 4, 500, 200, 200, None),
        ("advanced", 5, 700, 200, 200, None),
        ("advanced", 6, 900, 200, 200, None),
        ("advanced", 7, 1000, 200, 0, None),
        ("end_of_block", 7, 1000, 200, 0, None),
        ("advanced", 8, 1000, 200, 0, None),
        ("applied", 8, 1000, 0, 0, Some(0)),
        ("advanced", 9, 1000, 0, 0, None),
    ];

    let steps = report["steps"].as_array().expect("report steps");
    assert_eq!(steps.len(), expected.len());
    for (index, (actual, expected)) in steps.iter().zip(expected).enumerate() {
        let (decision, tick, position, requested_speed, observed_speed, command_speed) = expected;
        let station_record =
            command_speed.map(|speed| json!({"locomotive": "loco-1", "speed_mm_per_tick": speed}));
        let sequence = index + 1;
        assert_eq!(
            actual,
            &json!({
                "sequence": sequence,
                "decision": decision,
                "command": station_record,
                "acknowledgement": station_record,
                "state": state(tick, position, requested_speed, observed_speed)
            }),
            "event {sequence}"
        );
    }
}

#[test]
fn b00_replay_reproduces_the_recording_across_processes() {
    let original = simulate_fixture();
    assert_eq!(simulate_fixture(), original);
    assert_eq!(
        successful_output(run_with_json("replay", &original)),
        original
    );
}

#[test]
fn b00_replay_rejects_a_tampered_observation() {
    let mut recording: Value =
        serde_json::from_slice(&simulate_fixture()).expect("read original recording");
    recording["steps"][1]["state"]["observation"]["position_mm"] = json!(151);
    let tampered = serde_json::to_vec(&recording).expect("encode tampered recording");
    let output = run_with_json("replay", &tampered);

    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    let diagnostic = String::from_utf8_lossy(&output.stderr);
    assert!(diagnostic.contains("replay mismatch"), "{diagnostic}");
}

#[test]
fn b00_rejects_invalid_version_and_invalid_layout_configuration() {
    let fixture: Value =
        serde_json::from_str(include_str!("fixtures/b00.json")).expect("read the B00 fixture");
    let invalid_cases = [
        ("/schema_version", json!(2)),
        ("/block/length_mm", json!(0)),
        ("/block/speed_limit_mm_per_tick", json!(0)),
        ("/block/id", json!("")),
        ("/locomotive/id", json!(" ")),
    ];

    for (field, invalid_value) in invalid_cases {
        let mut scenario = fixture.clone();
        *scenario.pointer_mut(field).expect("fixture field") = invalid_value;
        let input = serde_json::to_vec(&scenario).expect("encode invalid scenario");
        let output = run_with_json("simulate", &input);

        assert!(!output.status.success(), "accepted invalid {field}");
        assert!(output.stdout.is_empty(), "emitted report for {field}");
        let diagnostic = String::from_utf8_lossy(&output.stderr);
        assert!(diagnostic.starts_with("error: "), "{field}: {diagnostic}");
    }
}

#[test]
fn b00_rejects_unexpected_fields_on_a_tick() {
    let mut scenario: Value =
        serde_json::from_str(include_str!("fixtures/b00.json")).expect("read the B00 fixture");
    scenario["events"][1]["speed_mm_per_tick"] = json!(100);
    let input = serde_json::to_vec(&scenario).expect("encode invalid tick");
    let output = run_with_json("simulate", &input);

    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    let diagnostic = String::from_utf8_lossy(&output.stderr);
    assert!(diagnostic.contains("unknown field"), "{diagnostic}");
}
