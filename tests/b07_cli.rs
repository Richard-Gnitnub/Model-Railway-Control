use std::io::Write;
use std::process::{Command, Output, Stdio};

use serde_json::{Value, json};

const BINARY: &str = env!("CARGO_BIN_EXE_model-railway-control");
const FIXTURE: &[u8] = include_bytes!("fixtures/b07.json");
const A_ROUTE: &str = "double-crossover-east";
const B_ROUTE: &str = "upper-straight-west";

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
        .expect("open B07 input pipe")
        .write_all(input)
        .expect("send B07 input");
    child.wait_with_output().expect("collect B07 output")
}

fn successful(output: Output) -> Vec<u8> {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty());
    output.stdout
}

fn fixture() -> Value {
    serde_json::from_slice(FIXTURE).expect("read B07 fixture")
}

fn parse_report(report: &[u8]) -> Value {
    serde_json::from_slice(report).expect("read B07 report")
}

fn simulate(scenario: &Value) -> Value {
    let input = serde_json::to_vec(scenario).expect("encode B07 scenario");
    parse_report(&successful(run_cli("simulate", &input)))
}

fn request(operator: &str, observed_sequence: usize, text: &str) -> Value {
    json!({"type": "command", "operator": operator, "observed_sequence": observed_sequence, "text": text})
}

fn route_intent(locomotive: &str, route: &str) -> Value {
    json!({"type": "reserve_route", "locomotive": locomotive, "route": route})
}

fn control(result: &str) -> Value {
    json!({"type": "control", "result": result})
}

fn speed(locomotive: &str) -> Value {
    json!({"type": "set_speed", "locomotive": locomotive, "speed_mm_per_tick": 500})
}

fn assert_effects(step: &Value, commands: Value) {
    assert_eq!(step["commands"], commands);
    assert_eq!(step["acknowledgements"], commands);
}

fn assert_boundary_rejection(step: &Value, previous_state: &Value, reason: &str) {
    assert_eq!(step["intent"], Value::Null);
    assert_eq!(step["outcome"], json!({"type": reason}));
    assert_effects(step, json!([]));
    assert_eq!(&step["state"], previous_state);
}

#[test]
fn b07_validated_text_cannot_bypass_crossover_locks() {
    let report = parse_report(&successful(run_cli("simulate", FIXTURE)));
    let steps = report["steps"].as_array().expect("B07 steps");
    assert_eq!(report["scenario"], fixture());
    assert_eq!(report["initial"]["locks"], json!({}));
    assert_eq!(steps.len(), 14);
    assert_eq!(steps[0]["intent"], route_intent("A", A_ROUTE));
    assert_eq!(steps[0]["outcome"], control("granted"));
    assert_eq!(steps[2]["state"]["occupancy"]["upper-west"], Value::Null);
    assert_eq!(steps[3]["intent"], route_intent("B", B_ROUTE));
    assert_eq!(steps[3]["outcome"], control("route_conflict"));
    assert_eq!(steps[3]["state"], steps[2]["state"]);
    assert_eq!(
        steps[4]["intent"],
        json!({"type": "reverse", "locomotive": "A"})
    );
    assert_eq!(steps[4]["outcome"], control("locomotive_busy"));
    assert_eq!(steps[4]["state"], steps[3]["state"]);
    assert_eq!(steps[10]["state"]["locomotives"][0]["block"], "upper-east");
    assert_eq!(steps[10]["state"]["locomotives"][0]["speed_mm_per_tick"], 0);
    assert_eq!(steps[11]["intent"], route_intent("B", B_ROUTE));
    assert_eq!(steps[11]["outcome"], control("granted"));

    let a_lock = json!({"locomotive": "A", "route": A_ROUTE});
    let crossover_locks = json!({
        "block:upper-west": a_lock, "block:west-diagonal": a_lock,
        "block:lower-middle": a_lock, "block:east-diagonal": a_lock,
        "block:upper-east": a_lock, "point:west-upper": a_lock,
        "point:west-lower": a_lock, "point:east-lower": a_lock,
        "point:east-upper": a_lock
    });
    let b_lock = json!({"locomotive": "B", "route": B_ROUTE});
    let straight_locks = json!({
        "block:upper-middle": b_lock, "block:upper-west": b_lock,
        "point:west-upper": b_lock
    });
    let no_locks = json!({});
    let ticks = [0, 1, 2, 2, 2, 3, 4, 5, 6, 7, 8, 8, 9, 10];
    for (index, (step, tick)) in steps.iter().zip(ticks).enumerate() {
        let sequence = index + 1;
        assert_eq!(step["sequence"], sequence);
        assert_eq!(step["state"]["tick"], tick);
        let expected_locks = match sequence {
            1..=10 => &crossover_locks,
            12..=13 => &straight_locks,
            _ => &no_locks,
        };
        assert_eq!(&step["state"]["locks"], expected_locks, "step {sequence}");
        assert_eq!(
            step["state"]["points"]["west-upper"],
            if sequence < 12 { "reverse" } else { "normal" },
        );
        let expected_commands = match sequence {
            1 => json!([speed("A")]),
            12 => json!([speed("B")]),
            _ => json!([]),
        };
        assert_effects(step, expected_commands);
        if matches!(sequence, 2..=3 | 6..=11 | 13..=14) {
            assert_eq!(step["outcome"], Value::Null);
            assert_eq!(step["intent"], Value::Null);
        }
    }

    let final_state = &steps[13]["state"];
    assert_eq!(final_state["occupancy"]["upper-east"], "A");
    assert_eq!(final_state["occupancy"]["upper-west"], "B");
    for locomotive in final_state["locomotives"].as_array().unwrap() {
        assert_eq!(locomotive["speed_mm_per_tick"], 0);
        assert_eq!(locomotive["active_route"], Value::Null);
    }
}

#[test]
fn b07_rejects_unauthorized_and_stale_requests_at_the_same_tick() {
    let mut scenario = fixture();
    scenario["events"] = json!([
        request("Dispatcher", 0, "reverse A"),
        request("dispatcher", 0, "reverse A"),
        request("dispatcher", 2, "reverse A"),
        request("dispatcher", 2, "reverse A"),
        request("dispatcher", 4, "reverse A")
    ]);
    let report = simulate(&scenario);
    let steps = report["steps"].as_array().expect("B07 steps");
    let initial = &report["initial"];
    assert_boundary_rejection(&steps[0], initial, "unauthorized");
    assert_boundary_rejection(&steps[1], initial, "stale_context");
    assert_eq!(steps[2]["outcome"], control("reversed"));
    assert_eq!(steps[2]["state"]["tick"], 0);
    assert_eq!(steps[2]["state"]["locomotives"][0]["direction"], "reverse");
    assert_boundary_rejection(&steps[3], &steps[2]["state"], "stale_context");
    assert_eq!(steps[4]["outcome"], control("reversed"));
    assert_eq!(&steps[4]["state"], initial);
}

#[test]
fn b07_rejects_invalid_text_without_executing_a_valid_prefix() {
    let mut scenario = fixture();
    let cases = [
        (
            "Send A via double-crossover-east then reverse B",
            "unsupported",
        ),
        ("Send A via double-crossover-east; Reverse B", "unsupported"),
        ("set_speed A 500", "unsupported"),
        ("send\u{00a0}A via double-crossover-east", "unsupported"),
        ("send Ghost via double-crossover-east", "unknown_locomotive"),
        ("Send A via missing-route", "unknown_route"),
    ];
    let mut events: Vec<_> = cases
        .iter()
        .enumerate()
        .map(|(observed_sequence, (text, _))| request("dispatcher", observed_sequence, text))
        .collect();
    events.push(request(
        "dispatcher",
        cases.len(),
        "send B via double-crossover-east",
    ));
    scenario["events"] = json!(events);
    let report = simulate(&scenario);
    let steps = report["steps"].as_array().expect("B07 steps");
    for (step, (_, expected)) in steps.iter().zip(cases) {
        assert_boundary_rejection(step, &report["initial"], expected);
    }
    let wrong_origin = &steps[cases.len()];
    assert_eq!(wrong_origin["intent"], route_intent("B", A_ROUTE));
    assert_eq!(wrong_origin["outcome"], control("wrong_origin"));
    assert_effects(wrong_origin, json!([]));
    assert_eq!(wrong_origin["state"], report["initial"]);
}

#[test]
fn b07_ambiguous_identifiers_never_choose_a_target() {
    let mut scenario = fixture();
    let mut other_train = scenario["locomotives"][0].clone();
    other_train["id"] = json!("a");
    other_train["start_block"] = json!("lower-west");
    scenario["locomotives"]
        .as_array_mut()
        .unwrap()
        .push(other_train);
    let mut alternate_route = scenario["natural_language"]["routes"][1].clone();
    alternate_route["id"] = json!("UPPER-STRAIGHT-WEST");
    scenario["natural_language"]["routes"]
        .as_array_mut()
        .unwrap()
        .push(alternate_route);
    scenario["events"] = json!([
        request("dispatcher", 0, "Send A via double-crossover-east"),
        request("dispatcher", 1, "Send B via upper-straight-west")
    ]);
    let report = simulate(&scenario);
    for step in report["steps"].as_array().expect("B07 steps") {
        assert_boundary_rejection(step, &report["initial"], "ambiguous");
    }
}

#[test]
fn b07_interpretation_outage_preserves_existing_motion_and_locks() {
    let mut scenario = fixture();
    scenario["events"] = json!([
        request("dispatcher", 0, "\tPLEASE MOVE a via DOUBLE-CROSSOVER-EAST.  "),
        {"type": "interpretation_unavailable", "operator": "dispatcher", "observed_sequence": 1, "text": "Reverse train B"},
        {"type": "tick"},
        request("dispatcher", 3, "Please reverse train b.")
    ]);
    let report = simulate(&scenario);
    let steps = report["steps"].as_array().expect("B07 steps");
    assert_eq!(steps[0]["intent"], route_intent("A", A_ROUTE));
    assert_eq!(steps[0]["outcome"], control("granted"));
    assert_boundary_rejection(&steps[1], &steps[0]["state"], "provider_unavailable");
    assert_eq!(steps[2]["state"]["tick"], 1);
    assert_eq!(
        steps[2]["state"]["locomotives"][0]["block"],
        "west-diagonal"
    );
    assert_eq!(
        steps[2]["state"]["locomotives"][0]["speed_mm_per_tick"],
        500
    );
    assert_eq!(steps[3]["outcome"], control("reversed"));
    assert_effects(
        &steps[3],
        json!([{"type": "set_direction", "locomotive": "B", "direction": "reverse"}]),
    );
    assert_eq!(
        steps[3]["state"]["occupancy"],
        steps[2]["state"]["occupancy"]
    );
    assert_eq!(steps[3]["state"]["locks"], steps[0]["state"]["locks"]);
}

#[test]
fn b07_replays_text_intents_effects_and_state_byte_for_byte() {
    let original = successful(run_cli("simulate", FIXTURE));
    assert_eq!(successful(run_cli("simulate", FIXTURE)), original);
    assert_eq!(successful(run_cli("replay", &original)), original);
}

#[test]
fn b07_replay_rejects_forged_text_intents_and_lock_decisions() {
    let original = parse_report(&successful(run_cli("simulate", FIXTURE)));
    for (path, replacement, sequence) in [
        ("/scenario/events/0/text", json!("Reverse A"), 1),
        ("/steps/0/intent/locomotive", json!("B"), 1),
        ("/steps/3/outcome/result", json!("granted"), 4),
        (
            "/steps/3/state/locks/point:west-upper/locomotive",
            json!("B"),
            4,
        ),
    ] {
        let mut forged = original.clone();
        *forged.pointer_mut(path).expect("existing B07 report field") = replacement;
        let output = run_cli("replay", &serde_json::to_vec(&forged).unwrap());
        assert!(!output.status.success(), "accepted forged {path}");
        assert!(output.stdout.is_empty());
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(
            error.contains(&format!("replay mismatch: step {sequence} differs")),
            "{error}"
        );
    }
}
