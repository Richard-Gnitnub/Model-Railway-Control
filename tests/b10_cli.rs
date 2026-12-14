use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::process::{Command, Output, Stdio};

use model_railway_control::{
    passing_loop::{PointPosition, RouteLock},
    shunting::{BlockEnd, ShuntingResult, ShuntingState},
    timetable::{MovementStatus, TimetableReport},
};

const TRAIN_COUNTS: [usize; 6] = [2, 4, 8, 16, 32, 64];

fn binary() -> Command {
    Command::new(env!("CARGO_BIN_EXE_model-railway-control"))
}

fn generate(train_count: usize) -> Vec<u8> {
    successful(
        binary()
            .args(["benchmark-scenario", &train_count.to_string()])
            .output()
            .expect("run B10 scenario generator"),
    )
}

fn run_with_input(operation: &str, input: &[u8]) -> Output {
    let mut child = binary()
        .args([operation, "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start railway controller");
    child
        .stdin
        .take()
        .expect("open input")
        .write_all(input)
        .expect("send input");
    child.wait_with_output().expect("collect output")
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

fn report(train_count: usize) -> TimetableReport {
    let simulated = successful(run_with_input("simulate", &generate(train_count)));
    serde_json::from_slice(&simulated).expect("decode B10 timetable report")
}

fn assert_connected(report: &TimetableReport) {
    let track = &report.scenario.track;
    let mut neighbors: BTreeMap<&str, Vec<&str>> = track
        .blocks
        .iter()
        .map(|block| (block.id.as_str(), Vec::new()))
        .collect();
    for point in &track.points {
        let approach = point.approach.block.as_str();
        for branch in [&point.normal.block, &point.reverse.block] {
            neighbors.get_mut(approach).unwrap().push(branch);
            neighbors.get_mut(branch.as_str()).unwrap().push(approach);
        }
    }

    let mut reached = BTreeSet::new();
    let mut pending = vec![track.blocks[0].id.as_str()];
    while let Some(block) = pending.pop() {
        if reached.insert(block) {
            pending.extend(neighbors[block].iter().copied());
        }
    }
    assert_eq!(reached.len(), track.blocks.len());
}

fn assert_safe_state(report: &TimetableReport, state: &ShuntingState) {
    let track = &report.scenario.track;
    let lengths: BTreeMap<_, _> = track
        .blocks
        .iter()
        .map(|block| (block.id.as_str(), block.length_mm))
        .collect();
    let mut expected_locks = BTreeMap::new();
    let mut occupied = BTreeMap::new();
    for train in &state.locomotives {
        let length = report
            .scenario
            .locomotives
            .iter()
            .find(|spec| spec.id == train.id)
            .unwrap()
            .length_mm;
        let head = train.block.as_str();
        let head_distance = match train.facing {
            BlockEnd::A => lengths[head] - train.position_mm,
            BlockEnd::B => train.position_mm,
        };
        assert!(
            occupied.insert(head, train.id.as_str()).is_none(),
            "tick {}: two trains in {head}",
            state.tick
        );

        let Some(route_id) = &train.active_route else {
            assert_eq!(train.speed_mm_per_tick, 0);
            assert!(
                head_distance > length,
                "train {} released its tail",
                train.id
            );
            continue;
        };
        let route = track
            .routes
            .iter()
            .find(|route| &route.id == route_id)
            .unwrap();
        let lock = RouteLock {
            locomotive: train.id.clone(),
            route: route.id.clone(),
        };
        for block in &route.blocks {
            assert!(
                expected_locks
                    .insert(format!("block:{block}"), lock.clone())
                    .is_none(),
                "tick {}: conflicting grants over {block}",
                state.tick
            );
        }
        for pair in route.blocks.windows(2) {
            let (point, position) = track
                .points
                .iter()
                .find_map(|point| {
                    if !pair.contains(&point.approach.block) {
                        return None;
                    }
                    if pair.contains(&point.normal.block) {
                        Some((&point.id, PointPosition::Normal))
                    } else if pair.contains(&point.reverse.block) {
                        Some((&point.id, PointPosition::Reverse))
                    } else {
                        None
                    }
                })
                .expect("route traverses connected blocks");
            assert_eq!(
                state.points[point], position,
                "tick {}: point {point}",
                state.tick
            );
            assert!(
                expected_locks
                    .insert(format!("point:{point}"), lock.clone())
                    .is_none(),
                "tick {}: conflicting grants over {point}",
                state.tick
            );
        }

        // A tail at a block boundary still occupies the preceding block.
        let head_index = route.blocks.iter().position(|block| block == head).unwrap();
        let mut distance_behind_head = head_distance;
        for block in route.blocks[..head_index].iter().rev() {
            if distance_behind_head > length {
                break;
            }
            assert!(
                occupied.insert(block.as_str(), train.id.as_str()).is_none(),
                "tick {}: train {} overlaps another train in {block}",
                state.tick,
                train.id
            );
            distance_behind_head += lengths[block.as_str()];
        }
    }

    assert_eq!(state.locks, expected_locks, "tick {}", state.tick);
    assert_eq!(state.occupancy.len(), lengths.len());
    for block in lengths.keys() {
        let occupant = &state.occupancy[*block];
        assert_eq!(occupant.as_deref(), occupied.get(block).copied());
        if let (Some(train), Some(lock)) = (occupant, state.locks.get(&format!("block:{block}"))) {
            assert_eq!(
                train, &lock.locomotive,
                "tick {}: foreign lock on {block}",
                state.tick
            );
        }
    }
}

#[test]
fn b10_workloads_complete_with_exclusive_routes_at_every_scale() {
    // Four station profiles have different running times. Each B train waits for
    // the A train through its station, then A can enter the next station after
    // B clears that station's approach. The final station connects to the first.
    const EXPECTED: [[(u64, u64); 3]; 4] = [
        [(1, 6), (6, 12), (12, 16)],
        [(1, 6), (6, 12), (14, 19)],
        [(1, 7), (7, 14), (14, 18)],
        [(1, 7), (7, 14), (12, 19)],
    ];

    for train_count in TRAIN_COUNTS {
        let report = report(train_count);
        let station_count = train_count / 2;
        assert_eq!(report.initial.railway.locomotives.len(), train_count);
        assert_eq!(report.scenario.track.blocks.len(), station_count * 6);
        assert_eq!(report.scenario.track.points.len(), station_count * 4);
        assert_eq!(report.scenario.track.routes.len(), station_count * 3);
        assert_eq!(report.steps.len(), 21);
        assert_connected(&report);
        assert_safe_state(&report, &report.initial.railway);

        let first = &report.steps[0];
        assert_eq!(first.state.railway.tick, 1);
        assert_eq!(first.dispatches.len(), train_count);
        assert_eq!(first.commands.len(), station_count);
        assert_eq!(first.commands, first.acknowledgements);
        let complete = &report.steps[18].state;
        assert_eq!(complete.railway.tick, 19);
        assert_eq!(complete.movements.len(), station_count * 3);

        for station in 0..station_count {
            let prefix = format!("train-{:02}", station + 1);
            let a = format!("{prefix}-a");
            let b = format!("{prefix}-b");
            let local_a = format!("{a}-platform");
            let local_b = format!("{b}-platform");
            let onward = format!("{a}-onward");
            let given = &first.dispatches[station * 2];
            let withheld = &first.dispatches[station * 2 + 1];
            assert_eq!(given.movement, local_a);
            assert_eq!(given.result, ShuntingResult::Granted);
            assert_eq!(withheld.movement, local_b);
            assert_eq!(withheld.result, ShuntingResult::RouteConflict);
            assert_eq!(
                first.state.movements[&local_b].status,
                MovementStatus::Waiting
            );
            let mut expected = EXPECTED[station % 4];
            if station_count == 2 && station == 1 {
                // The second station returns to station 1, which clears at tick 12.
                expected[2] = (12, 17);
            }
            for (id, (departure, arrival)) in [local_a, local_b, onward].into_iter().zip(expected) {
                let movement = &complete.movements[&id];
                assert_eq!(movement.status, MovementStatus::Completed, "{id}");
                assert_eq!(movement.departed_tick, Some(departure), "{id}");
                assert_eq!(movement.arrived_tick, Some(arrival), "{id}");
            }
            let next = (station + 1) % station_count + 1;
            assert_eq!(
                complete.railway.occupancy[&format!("station-{next:02}-west-b")].as_deref(),
                Some(a.as_str())
            );
            assert_eq!(
                complete.railway.occupancy[&format!("station-{:02}-east-b", station + 1)]
                    .as_deref(),
                Some(b.as_str())
            );
        }

        for step in &report.steps {
            assert_safe_state(&report, &step.state.railway);
        }
        for step in &report.steps[18..] {
            assert!(step.state.railway.locks.is_empty());
            assert_eq!(step.state.movements, complete.movements);
        }
    }
}

#[test]
fn b10_scenario_generation_and_replay_are_byte_identical_at_every_scale() {
    for train_count in TRAIN_COUNTS {
        let scenario = generate(train_count);
        assert_eq!(generate(train_count), scenario, "{train_count} trains");
        let simulated = successful(run_with_input("simulate", &scenario));
        assert_eq!(
            successful(run_with_input("simulate", &scenario)),
            simulated,
            "{train_count} trains"
        );
        assert_eq!(
            successful(run_with_input("replay", &simulated)),
            simulated,
            "{train_count} trains"
        );
    }
}

#[test]
fn b10_timing_preserves_reports_and_accounts_for_each_acknowledgement() {
    #[derive(serde::Deserialize)]
    struct BenchmarkOutput {
        report: TimetableReport,
        tick_elapsed_ns: Vec<u128>,
        command_ack_elapsed_ns: Vec<u128>,
    }

    for train_count in TRAIN_COUNTS {
        let scenario = generate(train_count);
        let ordinary = successful(run_with_input("simulate", &scenario));
        let instrumented = successful(run_with_input("benchmark-timetable", &scenario));
        let measured: BenchmarkOutput =
            serde_json::from_slice(&instrumented).expect("decode B10 timings");
        let ordinary: TimetableReport =
            serde_json::from_slice(&ordinary).expect("decode ordinary timetable report");
        assert_eq!(measured.report, ordinary);
        assert_eq!(measured.tick_elapsed_ns.len(), ordinary.steps.len());
        let acknowledgements = ordinary
            .steps
            .iter()
            .map(|step| step.acknowledgements.len())
            .sum::<usize>();
        assert_eq!(acknowledgements, train_count * 3 / 2);
        assert_eq!(measured.command_ack_elapsed_ns.len(), acknowledgements);
    }
}

#[test]
fn b10_replay_rejects_a_forged_point_release() {
    for train_count in TRAIN_COUNTS {
        let mut report = report(train_count);
        assert!(
            report.steps[0]
                .state
                .railway
                .locks
                .remove("point:station-01-west-throat")
                .is_some()
        );
        let tampered = serde_json::to_vec(&report).expect("encode tampered report");
        let replay = run_with_input("replay", &tampered);
        assert!(!replay.status.success(), "{train_count} trains");
        assert!(replay.stdout.is_empty());
        let error = String::from_utf8_lossy(&replay.stderr);
        assert!(error.contains("replay mismatch: step 1 differs"), "{error}");
    }
}

#[test]
fn b10_rejects_unsupported_workload_sizes() {
    for count in ["0", "1", "3", "17", "128", "two"] {
        let output = binary()
            .args(["benchmark-scenario", count])
            .output()
            .expect("run B10 scenario generator");
        assert!(!output.status.success(), "{count}");
        assert!(output.stdout.is_empty());
        assert!(!output.stderr.is_empty());
    }
}
