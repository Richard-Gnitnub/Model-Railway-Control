use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use model_railway_control::{
    passing_loop::{PointPosition, RouteLock},
    shunting::{
        BlockEnd, Direction, ShuntingObservation, ShuntingReport, ShuntingResult, ShuntingScenario,
        ShuntingState, ShuntingStep,
    },
};

const BINARY: &str = env!("CARGO_BIN_EXE_model-railway-control");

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
        .expect("write B11 input");
    child.wait_with_output().expect("collect B11 output")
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

fn simulate() -> Vec<u8> {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/b11.json");
    successful(
        Command::new(BINARY)
            .arg("simulate")
            .arg(file)
            .output()
            .expect("run Maryport fixture"),
    )
}

fn report() -> ShuntingReport {
    serde_json::from_slice(&simulate()).expect("read B11 report")
}

#[test]
fn b11_matches_the_maryport_running_lines_and_yard_connections() {
    let report = report();
    let track = &report.scenario.shunting;
    // In each row, the common leg and normal branch form the uninterrupted
    // running line (or the yard road). The reverse branch is the diverging leg.
    let selected_points = [
        ("xo1-up", ["up-west", "up-xo1-xo3"], "xo1-lead"),
        ("xo1-down", ["down-t1-xo1", "down-east"], "xo1-lead"),
        ("xo2-up", ["up-west", "up-north"], "xo2-lead"),
        ("xo2-down", ["down-t2-xo2", "down-north"], "xo2-lead"),
        ("t1", ["down-t1-xo1", "down-west"], "down-platform-south"),
        ("t2", ["down-t2-xo2", "down-west"], "down-platform-north"),
        ("xo3-main", ["up-xo1-xo3", "up-east"], "xo3-lead"),
        ("xo3-yard", ["goods-siding", "headshunt"], "xo3-lead"),
    ];
    assert_eq!(track.points.len(), selected_points.len());
    for (id, mut main_road, diverging) in selected_points {
        let point = track.points.iter().find(|point| point.id == id).unwrap();
        let mut actual = [point.approach.block.as_str(), point.normal.block.as_str()];
        actual.sort_unstable();
        main_road.sort_unstable();
        assert_eq!(actual, main_road, "normal road at {id}");
        assert_eq!(point.reverse.block, diverging, "diverging road at {id}");
    }

    assert_eq!(track.joins.len(), 6);
    for (start, end) in [
        ("up-north", "up-ne-liftout"),
        ("up-ne-liftout", "up-east"),
        ("down-north", "down-ne-liftout"),
        ("down-ne-liftout", "down-east"),
        ("down-platform-south", "down-platform"),
        ("down-platform", "down-platform-north"),
    ] {
        assert!(
            track.joins.iter().any(|join| {
                join.ends
                    .iter()
                    .any(|endpoint| endpoint.block == start && endpoint.end == BlockEnd::B)
                    && join
                        .ends
                        .iter()
                        .any(|endpoint| endpoint.block == end && endpoint.end == BlockEnd::A)
            }),
            "missing plain join from {start} to {end}"
        );
    }
    let berth = track
        .blocks
        .iter()
        .find(|block| block.id == "down-platform")
        .unwrap();
    assert_eq!(berth.length_mm, 1250);
}

#[test]
fn b11_plain_joins_work_regardless_of_declaration_order() {
    let expected = report();
    let mut scenario = expected.scenario.clone();
    for join in &mut scenario.shunting.joins {
        join.ends.swap(0, 1);
    }
    let output = successful(run("simulate", &serde_json::to_vec(&scenario).unwrap()));
    let actual: ShuntingReport = serde_json::from_slice(&output).unwrap();
    assert_eq!(actual.initial, expected.initial);
    assert_eq!(actual.steps, expected.steps);
}

fn assert_join_reuses_end(scenario: &ShuntingScenario, endpoint: &str) {
    let output = run("simulate", &serde_json::to_vec(scenario).unwrap());
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        error.contains(&format!("plain join reuses block {endpoint}")),
        "{error}"
    );
}

#[test]
fn b11_rejects_two_connections_using_the_same_block_end() {
    let original = report().scenario;
    let mut scenario = original.clone();
    let joins = &mut scenario.shunting.joins;
    joins[2].ends[0] = joins[0].ends[0].clone();
    assert_join_reuses_end(&scenario, "up-north end B");

    let mut scenario = original;
    // The north end at XO2 cannot also attach to the removable deck.
    scenario.shunting.joins[0].ends[0].end = BlockEnd::A;
    assert_join_reuses_end(&scenario, "up-north end A");
}

fn assert_decisions(step: &ShuntingStep, expected: &[(&str, Option<&str>, ShuntingResult)]) {
    let actual: Vec<_> = step
        .decisions
        .iter()
        .map(|decision| {
            (
                decision.locomotive.as_str(),
                decision.route.as_deref(),
                decision.result,
            )
        })
        .collect();
    assert_eq!(actual, expected, "decisions at event {}", step.sequence);
}

fn train<'a>(state: &'a ShuntingState, id: &str) -> &'a ShuntingObservation {
    state
        .locomotives
        .iter()
        .find(|train| train.id == id)
        .expect("recorded train")
}

#[test]
fn b11_shunt_then_passenger_circuit_exercise_the_maryport_plan() {
    use ShuntingResult::{Granted, LocomotiveBusy, Reversed, RouteConflict, WrongDirection};

    let report = report();
    let steps = &report.steps;
    assert_decisions(
        &steps[0],
        &[
            ("shunter", Some("shunt-to-headshunt"), Granted),
            ("passenger", Some("passenger-via-up"), RouteConflict),
        ],
    );
    assert_eq!(steps[0].commands.len(), 1);
    assert_eq!(
        train(&steps[0].state, "passenger"),
        train(&report.initial, "passenger")
    );
    assert_eq!(
        steps[0].state.locks["block:up-xo1-xo3"].locomotive,
        "shunter"
    );
    for point in ["xo3-main", "xo3-yard"] {
        assert_eq!(steps[0].state.points[point], PointPosition::Reverse);
        assert_eq!(
            steps[0].state.locks[&format!("point:{point}")].locomotive,
            "shunter"
        );
    }
    assert_decisions(&steps[1], &[("shunter", None, LocomotiveBusy)]);
    assert!(steps[1].commands.is_empty());

    assert_decisions(
        &steps[6],
        &[("shunter", Some("shunt-to-siding"), WrongDirection)],
    );
    assert!(steps[6].commands.is_empty());
    let before = &steps[6].state;
    let after = &steps[7].state;
    assert_decisions(&steps[7], &[("shunter", None, Reversed)]);
    assert_eq!(before.tick, 4);
    assert_eq!(before.tick, after.tick);
    assert_eq!(before.occupancy, after.occupancy);
    assert!(before.locks.is_empty() && after.locks.is_empty());
    let old_head = train(before, "shunter");
    let new_head = train(after, "shunter");
    assert_eq!(old_head.block, "headshunt");
    assert_eq!(new_head.block, "headshunt");
    assert_eq!(old_head.speed_mm_per_tick, 0);
    assert_eq!(new_head.speed_mm_per_tick, 0);
    assert_ne!(old_head.facing, new_head.facing);
    assert_eq!(new_head.direction, Direction::Reverse);
    assert_eq!(old_head.position_mm.abs_diff(new_head.position_mm), 180);

    assert_decisions(
        &steps[8],
        &[
            ("shunter", Some("shunt-to-siding"), Granted),
            ("passenger", Some("passenger-via-up"), Granted),
        ],
    );
    assert_eq!(steps[8].state.points["xo3-main"], PointPosition::Normal);
    assert_eq!(steps[8].state.points["xo3-yard"], PointPosition::Normal);
    for point in ["xo1-up", "xo1-down", "xo2-up", "xo2-down"] {
        assert_eq!(steps[8].state.points[point], PointPosition::Reverse);
        assert_eq!(
            steps[8].state.locks[&format!("point:{point}")].locomotive,
            "passenger"
        );
    }

    for (deck, north, south, route) in [
        ("up-ne-liftout", "up-north", "up-east", "passenger-via-up"),
        (
            "down-ne-liftout",
            "down-north",
            "down-east",
            "passenger-via-down",
        ),
    ] {
        let on_deck = steps
            .iter()
            .find(|step| {
                train(&step.state, "passenger").block == deck
                    && step.state.occupancy[south].as_deref() == Some("passenger")
            })
            .expect("passenger head on deck with tail still on fixed approach");
        assert_eq!(on_deck.state.occupancy[deck].as_deref(), Some("passenger"));
        assert_eq!(on_deck.state.locks[&format!("block:{deck}")].route, route);

        let past_deck = steps
            .iter()
            .find(|step| {
                train(&step.state, "passenger").block != deck
                    && step.state.occupancy[north].as_deref() == Some("passenger")
                    && step.state.occupancy[deck].as_deref() == Some("passenger")
            })
            .expect("passenger spans the deck and its fixed exit with the head past the deck");
        assert!(past_deck.sequence > on_deck.sequence);
        assert_eq!(
            past_deck.state.locks[&format!("block:{deck}")].locomotive,
            "passenger"
        );
    }

    let down_leg = steps
        .iter()
        .find(|step| {
            step.decisions
                .iter()
                .any(|decision| decision.route.as_deref() == Some("passenger-via-down"))
        })
        .expect("passenger starting its Down circuit");
    assert_decisions(
        down_leg,
        &[("passenger", Some("passenger-via-down"), Granted)],
    );
    let earlier = &steps[down_leg.sequence - 2].state;
    assert_eq!(earlier.tick, 20);
    assert_eq!(train(earlier, "passenger").block, "down-west");
    assert_eq!(train(earlier, "passenger").speed_mm_per_tick, 0);
    assert!(earlier.locks.is_empty());

    let final_state = &steps.last().unwrap().state;
    assert_eq!(final_state.tick, 36);
    assert_eq!(
        final_state.occupancy["down-platform"].as_deref(),
        Some("passenger")
    );
    assert_eq!(
        final_state.occupancy["goods-siding"].as_deref(),
        Some("shunter")
    );
    assert!(final_state.locks.is_empty());
}

fn assert_exclusive_snapshot(report: &ShuntingReport, state: &ShuntingState) {
    let track = &report.scenario.shunting;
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
            .expect("configured train")
            .length_mm;
        let head = train.block.as_str();
        let head_distance = match train.facing {
            BlockEnd::A => lengths[head] - train.position_mm,
            BlockEnd::B => train.position_mm,
        };
        assert!(
            occupied.insert(head, train.id.as_str()).is_none(),
            "two trains in {head} at tick {}",
            state.tick
        );

        let Some(route_id) = &train.active_route else {
            assert_eq!(train.speed_mm_per_tick, 0);
            assert!(head_distance >= length, "released tail of {}", train.id);
            continue;
        };
        let route = track
            .routes
            .iter()
            .find(|route| &route.id == route_id)
            .expect("configured route");
        let lock = RouteLock {
            locomotive: train.id.clone(),
            route: route.id.clone(),
        };
        for block in &route.blocks {
            assert!(
                expected_locks
                    .insert(format!("block:{block}"), lock.clone())
                    .is_none(),
                "conflicting grants over {block} at tick {}",
                state.tick
            );
        }
        for pair in route.blocks.windows(2) {
            for point in &track.points {
                if !pair.contains(&point.approach.block) {
                    continue;
                }
                let position = if pair.contains(&point.normal.block) {
                    PointPosition::Normal
                } else if pair.contains(&point.reverse.block) {
                    PointPosition::Reverse
                } else {
                    continue;
                };
                assert_eq!(state.points[&point.id], position, "point {}", point.id);
                assert!(
                    expected_locks
                        .insert(format!("point:{}", point.id), lock.clone())
                        .is_none(),
                    "conflicting grants over {} at tick {}",
                    point.id,
                    state.tick
                );
            }
        }

        // Work backwards from the observed head instead of trusting the reported
        // occupancy map. A tail at a boundary still holds the preceding section.
        let head_index = route
            .blocks
            .iter()
            .position(|block| block == head)
            .expect("head on its active route");
        let mut distance = head_distance;
        for block in route.blocks[..head_index].iter().rev() {
            if distance > length {
                break;
            }
            assert!(
                occupied.insert(block.as_str(), train.id.as_str()).is_none(),
                "tail of {} overlaps another train in {block} at tick {}",
                train.id,
                state.tick
            );
            distance += lengths[block.as_str()];
        }
    }

    assert_eq!(state.locks, expected_locks, "locks at tick {}", state.tick);
    assert_eq!(state.occupancy.len(), lengths.len());
    for block in lengths.keys() {
        let occupant = &state.occupancy[*block];
        assert_eq!(
            occupant.as_deref(),
            occupied.get(block).copied(),
            "occupancy of {block} at tick {}",
            state.tick
        );
        if let (Some(train), Some(lock)) = (occupant, state.locks.get(&format!("block:{block}"))) {
            assert_eq!(train, &lock.locomotive, "foreign lock on {block}");
        }
    }
}

#[test]
fn b11_keeps_occupied_blocks_and_movement_authority_exclusive() {
    let report = report();
    assert_exclusive_snapshot(&report, &report.initial);
    for step in &report.steps {
        assert_exclusive_snapshot(&report, &step.state);
        assert_eq!(step.commands, step.acknowledgements);
    }
    let final_state = &report.steps.last().expect("Maryport events").state;
    assert!(final_state.locks.is_empty());
}

#[test]
fn b11_replay_repeats_the_full_maryport_recording() {
    let recording = simulate();
    assert_eq!(simulate(), recording);
    assert_eq!(successful(run("replay", &recording)), recording);
}

fn assert_replay_rejects(recording: &ShuntingReport, sequence: usize) {
    let input = serde_json::to_vec(recording).expect("encode altered recording");
    let output = run("replay", &input);
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        error.contains(&format!("replay mismatch: step {sequence} differs")),
        "{error}"
    );
}

#[test]
fn b11_replay_rejects_missing_xo3_lock_and_forged_liftout_clearance() {
    let mut missing_lock = report();
    let first = &mut missing_lock.steps[0];
    assert!(first.state.locks.remove("point:xo3-yard").is_some());
    assert_replay_rejects(&missing_lock, 1);

    let mut false_clear = report();
    let step = false_clear
        .steps
        .iter_mut()
        .find(|step| {
            train(&step.state, "passenger").block == "down-north"
                && step.state.occupancy["down-ne-liftout"].as_deref() == Some("passenger")
        })
        .expect("passenger tail still on the Down lift-out span");
    let sequence = step.sequence;
    step.state.occupancy.insert("down-ne-liftout".into(), None);
    assert_replay_rejects(&false_clear, sequence);
}
