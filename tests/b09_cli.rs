use std::io::Write;
use std::process::{Command, Output, Stdio};

use model_railway_control::{
    passing_loop::PointPosition,
    shunting::{ShuntingCommand, ShuntingResult},
    timetable::{MovementStatus, TimetableReport},
};

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/b09.json");

fn simulate() -> Vec<u8> {
    successful(
        Command::new(env!("CARGO_BIN_EXE_model-railway-control"))
            .args(["simulate", FIXTURE])
            .output()
            .expect("run B09 fixture"),
    )
}

fn replay(report: &[u8]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_model-railway-control"))
        .args(["replay", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start replay");
    child
        .stdin
        .take()
        .expect("open replay input")
        .write_all(report)
        .expect("send B09 report");
    child.wait_with_output().expect("collect replay output")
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

fn timetable() -> TimetableReport {
    serde_json::from_slice(&simulate()).expect("decode B09 report")
}

#[test]
fn b09_eight_trains_finish_the_known_timetable() {
    let report = timetable();
    assert_eq!(report.initial.railway.locomotives.len(), 8);
    assert_eq!(report.steps.len(), 21);

    // Travel times follow from each route's remaining length and cruise speed.
    // Contending services can start on the tick when the previous lock is released.
    let expected_movements = [
        ("A0", 1, 6, 1),
        ("B0", 6, 12, 6),
        ("C0", 1, 6, 1),
        ("D0", 6, 12, 6),
        ("E0", 1, 7, 1),
        ("F0", 7, 14, 7),
        ("G0", 1, 7, 1),
        ("H0", 7, 14, 7),
        ("A1", 12, 16, 7),
        ("C1", 14, 19, 9),
        ("E1", 14, 18, 8),
        ("G1", 12, 19, 4),
    ];
    let complete = &report.steps[18].state;
    assert_eq!(complete.railway.tick, 19);
    assert_eq!(complete.movements.len(), expected_movements.len());
    for (id, departure, arrival, attempts) in expected_movements {
        let movement = &complete.movements[id];
        assert_eq!(movement.status, MovementStatus::Completed, "{id}");
        assert_eq!(movement.departed_tick, Some(departure), "{id}");
        assert_eq!(movement.arrived_tick, Some(arrival), "{id}");
        assert_eq!(movement.attempts, attempts, "{id}");
    }

    let destinations = [
        ("A", "vale-west-b"),
        ("B", "ridge-east-b"),
        ("C", "heath-west-b"),
        ("D", "vale-east-b"),
        ("E", "brook-west-b"),
        ("F", "heath-east-b"),
        ("G", "ridge-west-b"),
        ("H", "brook-east-b"),
    ];
    for step in &report.steps[18..] {
        let railway = &step.state.railway;
        assert_eq!(step.state.movements, complete.movements);
        assert!(railway.locks.is_empty());
        assert_eq!(railway.occupancy.values().flatten().count(), 8);
        for (train, (id, block)) in railway.locomotives.iter().zip(destinations) {
            assert_eq!(train.id, id);
            assert_eq!(train.block, block);
            assert_eq!(train.speed_mm_per_tick, 0);
            assert!(train.active_route.is_none());
            assert_eq!(railway.occupancy[block].as_deref(), Some(id));
        }
    }
}

#[test]
fn b09_conflicts_wait_while_disjoint_routes_run() {
    let report = timetable();
    let first = &report.steps[0];
    let granted: Vec<_> = first
        .dispatches
        .iter()
        .filter(|dispatch| dispatch.result == ShuntingResult::Granted)
        .map(|dispatch| dispatch.locomotive.as_str())
        .collect();
    assert_eq!(granted, ["A", "C", "E", "G"]);
    assert_eq!(first.commands.len(), 4);
    assert_eq!(first.commands, first.acknowledgements);
    for train in &report.steps[1].state.railway.locomotives {
        assert_eq!(
            train.speed_mm_per_tick > 0,
            granted.contains(&train.id.as_str())
        );
    }

    for (waiting, incumbent, departure, district) in [
        ("B", "A", 6, "ridge"),
        ("D", "C", 6, "vale"),
        ("F", "E", 7, "heath"),
        ("H", "G", 7, "brook"),
    ] {
        let movement = format!("{waiting}0");
        let throat = format!("point:{district}-west-throat");
        let point = format!("{district}-west-throat");
        let origin = format!("{district}-west-b");
        let initial = &report.initial.railway;
        let stopped = initial
            .locomotives
            .iter()
            .find(|train| train.id == waiting)
            .unwrap();
        for step in &report.steps[..departure - 1] {
            let railway = &step.state.railway;
            let train = railway
                .locomotives
                .iter()
                .find(|train| train.id == waiting)
                .unwrap();
            assert_eq!(train, stopped);
            assert_eq!(railway.occupancy[&origin].as_deref(), Some(waiting));
            assert_eq!(railway.locks[&throat].locomotive, incumbent);
            assert_eq!(railway.points[&point], PointPosition::Normal);
            assert_eq!(
                step.state.movements[&movement].status,
                MovementStatus::Waiting
            );
            assert_eq!(
                step.state.movements[&movement].last_result,
                Some(ShuntingResult::RouteConflict)
            );
            assert!(step.commands.iter().all(|command| !matches!(command,
                ShuntingCommand::SetSpeed { locomotive, .. } if locomotive == waiting
            )));
        }
        let release = &report.steps[departure - 1].state.railway;
        assert_eq!(release.locks[&throat].locomotive, waiting);
        assert_eq!(release.points[&point], PointPosition::Reverse);
    }

    let tick_four = &report.steps[3].state.railway;
    assert_eq!(tick_four.locomotives[0].block, "ridge-east-a");
    assert_eq!(tick_four.occupancy["ridge-main"].as_deref(), Some("A"));
    assert_eq!(tick_four.locks["block:ridge-main"].locomotive, "A");

    let tick_six = &report.steps[5].state;
    assert_eq!(tick_six.railway.occupancy["ridge-main"], None);
    assert_eq!(
        tick_six.railway.occupancy["heath-west-b"].as_deref(),
        Some("F")
    );
    assert_eq!(
        tick_six.movements["C1"].last_result,
        Some(ShuntingResult::BlockOccupied)
    );
    assert_eq!(tick_six.movements["C1"].departed_tick, None);

    for step in &report.steps {
        let railway = &step.state.railway;
        for (block, occupant) in &railway.occupancy {
            let resource = format!("block:{block}");
            if let (Some(occupant), Some(lock)) = (occupant, railway.locks.get(&resource)) {
                assert_eq!(&lock.locomotive, occupant, "tick {} {block}", railway.tick);
            }
        }
    }
}

#[test]
fn b09_replays_the_full_timetable_byte_for_byte() {
    let report = simulate();
    assert_eq!(simulate(), report);
    assert_eq!(successful(replay(&report)), report);
}

#[test]
fn b09_replay_rejects_a_missing_route_lock() {
    let mut report = timetable();
    assert!(
        report.steps[5]
            .state
            .railway
            .locks
            .remove("point:ridge-west-throat")
            .is_some()
    );
    let output = replay(&serde_json::to_vec(&report).expect("encode changed report"));
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("replay mismatch: step 6 differs"), "{error}");
}
