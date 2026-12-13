use std::collections::BTreeMap;
use std::io::Write;
use std::process::{Command, Output, Stdio};

use model_railway_control::{
    passing_loop::{PointPosition, RouteLock},
    shunting::{BlockEnd, ShuntingCommand, ShuntingObservation, ShuntingResult},
    timetable::{Dispatch, MovementState, MovementStatus, TimetableReport, TimetableScenario},
};

const FIXTURE: &[u8] = include_bytes!("fixtures/b06.json");
const CROSSOVER: &str = "double-crossover-east";
const STRAIGHT_WEST: &str = "upper-straight-west";

fn run_cli(operation: &str, input: &[u8]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_model-railway-control"))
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
        .expect("send B06 input");
    child.wait_with_output().expect("collect B06 output")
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

fn dispatch(movement: &str, locomotive: &str, route: &str, result: ShuntingResult) -> Dispatch {
    Dispatch {
        movement: movement.to_owned(),
        locomotive: locomotive.to_owned(),
        route: route.to_owned(),
        result,
    }
}

fn speed_command(locomotive: &str) -> ShuntingCommand {
    ShuntingCommand::SetSpeed {
        locomotive: locomotive.to_owned(),
        speed_mm_per_tick: 500,
    }
}

fn route_locks(locomotive: &str, route: &str, resources: &[&str]) -> BTreeMap<String, RouteLock> {
    resources
        .iter()
        .map(|&resource| {
            (
                resource.to_owned(),
                RouteLock {
                    locomotive: locomotive.to_owned(),
                    route: route.to_owned(),
                },
            )
        })
        .collect()
}

fn train_position(train: &ShuntingObservation) -> (&str, u32, u32, Option<&str>) {
    (
        &train.block,
        train.position_mm,
        train.speed_mm_per_tick,
        train.active_route.as_deref(),
    )
}

fn completed(attempts: u64, departure: u64, arrival: u64) -> MovementState {
    MovementState {
        status: MovementStatus::Completed,
        attempts,
        departed_tick: Some(departure),
        arrived_tick: Some(arrival),
        last_result: Some(ShuntingResult::Granted),
    }
}

#[test]
fn b06_conflicting_junction_movement_waits_until_crossover_arrival() {
    let report: TimetableReport =
        serde_json::from_slice(&successful(run_cli("simulate", FIXTURE))).expect("B06 report");
    let steps = &report.steps;
    assert_eq!(steps.len(), 12);
    assert!(report.initial.railway.locks.is_empty());

    let crossover_locks = route_locks(
        "A",
        CROSSOVER,
        &[
            "block:upper-west",
            "block:west-diagonal",
            "block:lower-middle",
            "block:east-diagonal",
            "block:upper-east",
            "point:west-upper",
            "point:west-lower",
            "point:east-lower",
            "point:east-upper",
        ],
    );
    let straight_locks = route_locks(
        "B",
        STRAIGHT_WEST,
        &["block:upper-middle", "block:upper-west", "point:west-upper"],
    );
    for (index, step) in steps.iter().enumerate() {
        let tick = (index + 1) as u64;
        let railway = &step.state.railway;
        assert_eq!(railway.tick, tick);
        let expected_locks = match tick {
            1..=8 => crossover_locks.clone(),
            9..=10 => straight_locks.clone(),
            _ => BTreeMap::new(),
        };
        assert_eq!(railway.locks, expected_locks, "tick {tick}");
        for point in ["west-lower", "east-upper", "east-lower"] {
            assert_eq!(railway.points[point], PointPosition::Reverse, "tick {tick}");
        }
        let west_upper = if tick < 9 {
            PointPosition::Reverse
        } else {
            PointPosition::Normal
        };
        assert_eq!(railway.points["west-upper"], west_upper, "tick {tick}");

        let a_granted = dispatch("A0", "A", CROSSOVER, ShuntingResult::Granted);
        let b_waits = dispatch("B0", "B", STRAIGHT_WEST, ShuntingResult::RouteConflict);
        let b_granted = dispatch("B0", "B", STRAIGHT_WEST, ShuntingResult::Granted);
        let (expected_dispatches, expected_commands) = match tick {
            1 => (vec![a_granted, b_waits], vec![speed_command("A")]),
            2..=8 => (vec![b_waits], vec![]),
            9 => (vec![b_granted], vec![speed_command("B")]),
            _ => (vec![], vec![]),
        };
        assert_eq!(step.dispatches, expected_dispatches, "tick {tick}");
        assert_eq!(step.commands, expected_commands, "tick {tick}");
        assert_eq!(step.acknowledgements, expected_commands, "tick {tick}");

        if tick < 9 {
            assert_eq!(
                step.state.movements["B0"],
                MovementState {
                    status: MovementStatus::Waiting,
                    attempts: tick,
                    departed_tick: None,
                    arrived_tick: None,
                    last_result: Some(ShuntingResult::RouteConflict),
                }
            );
            assert_eq!(
                train_position(&railway.locomotives[1]),
                ("upper-middle", 0, 0, None)
            );
            if tick >= 3 {
                // The shared block is empty. The retained route protects the point.
                assert_eq!(railway.occupancy["upper-west"], None, "tick {tick}");
            }
        }
    }

    let first_crossing = &steps[1].state.railway;
    assert_eq!(
        train_position(&first_crossing.locomotives[0]),
        ("west-diagonal", 500, 500, Some(CROSSOVER))
    );
    assert_eq!(first_crossing.occupancy["upper-west"].as_deref(), Some("A"));

    let before_arrival = &steps[7].state.railway;
    assert_eq!(
        train_position(&before_arrival.locomotives[0]),
        ("upper-east", 500, 500, Some(CROSSOVER))
    );
    assert_eq!(
        before_arrival.occupancy["east-diagonal"].as_deref(),
        Some("A")
    );

    let crossover_arrival = &steps[8].state;
    assert_eq!(crossover_arrival.movements["A0"], completed(1, 1, 9));
    assert_eq!(crossover_arrival.movements["B0"].departed_tick, Some(9));
    assert_eq!(crossover_arrival.railway.occupancy["east-diagonal"], None);

    for step in &steps[10..] {
        assert_eq!(step.state.movements["A0"], completed(1, 1, 9));
        assert_eq!(step.state.movements["B0"], completed(9, 9, 11));
        let railway = &step.state.railway;
        assert_eq!(
            train_position(&railway.locomotives[0]),
            ("upper-east", 1000, 0, None)
        );
        assert_eq!(
            train_position(&railway.locomotives[1]),
            ("upper-west", 0, 0, None)
        );
        assert_eq!(railway.occupancy["upper-middle"], None);
    }
}

#[test]
fn b06_parallel_straight_routes_run_together() {
    let mut scenario: TimetableScenario = serde_json::from_slice(FIXTURE).expect("B06 fixture");
    scenario.locomotives[1].start_block = "lower-west".to_owned();
    scenario.locomotives[1].start_facing = BlockEnd::B;
    scenario.timetable.movements[0].route = "upper-straight-east".to_owned();
    scenario.timetable.movements[1].route = "lower-straight-east".to_owned();

    let input = serde_json::to_vec(&scenario).expect("encode parallel routes");
    let report: TimetableReport =
        serde_json::from_slice(&successful(run_cli("simulate", &input))).expect("B06 report");
    let departure = &report.steps[0];
    assert_eq!(
        departure.dispatches,
        [
            dispatch("A0", "A", "upper-straight-east", ShuntingResult::Granted),
            dispatch("B0", "B", "lower-straight-east", ShuntingResult::Granted),
        ]
    );
    assert_eq!(departure.commands, [speed_command("A"), speed_command("B")]);
    assert_eq!(departure.acknowledgements, departure.commands);

    let moving = &report.steps[1].state.railway;
    assert_eq!(moving.occupancy["upper-middle"].as_deref(), Some("A"));
    assert_eq!(moving.occupancy["lower-middle"].as_deref(), Some("B"));
    let arrivals = &report.steps[4].state;
    assert_eq!(arrivals.movements["A0"], completed(1, 1, 5));
    assert_eq!(arrivals.movements["B0"], completed(1, 1, 5));
    assert!(arrivals.railway.locks.is_empty());
    assert_eq!(
        arrivals.railway.occupancy["upper-east"].as_deref(),
        Some("A")
    );
    assert_eq!(
        arrivals.railway.occupancy["lower-east"].as_deref(),
        Some("B")
    );
}

#[test]
fn b06_crossover_replays_byte_for_byte() {
    let original = successful(run_cli("simulate", FIXTURE));
    assert_eq!(successful(run_cli("simulate", FIXTURE)), original);
    assert_eq!(successful(run_cli("replay", &original)), original);
}

#[test]
fn b06_replay_rejects_a_missing_junction_lock() {
    let mut report: TimetableReport =
        serde_json::from_slice(&successful(run_cli("simulate", FIXTURE))).expect("B06 report");
    assert!(
        report.steps[2]
            .state
            .railway
            .locks
            .remove("point:west-upper")
            .is_some()
    );
    let bad_report = serde_json::to_vec(&report).expect("encode altered report");
    let replay = run_cli("replay", &bad_report);
    assert!(!replay.status.success());
    assert!(replay.stdout.is_empty());
    let error = String::from_utf8_lossy(&replay.stderr);
    assert!(error.contains("replay mismatch: step 3 differs"), "{error}");
}
