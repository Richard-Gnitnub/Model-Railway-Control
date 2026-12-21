//! Perturb speed demand after authority, never the clock, proof or bookings.

use super::*;
use crate::maryport_schedule::{OperatingMovementSnapshot, SHUNTER};
use crate::shunting::ShuntingObservation;
use crate::timetable::MovementStatus;
use serde_json::{Value, json};

// Positive mm per three-second tick. The nominal MS47 request is 360,
// but only 312 is reached on the short run to Down North.
const SHUNT: [u32; 9] = [180, 174, 168, 162, 144, 140, 137, 126, 108];
const EXIT: [u32; 8] = [360, 240, 200, 168, 144, 132, 120, 90];

pub(super) fn demand(live: &mut MaryportLive<'_, '_>, train: &str, speed: u32) {
    let lease = &live.state().leases[train];
    assert_eq!(lease.owner, Owner::Automation);
    assert!(speed > 0 && speed <= lease.speed_limit_mm_per_tick.unwrap());
    let command = HandoverEvent::AutoSpeed {
        locomotive: train.into(),
        epoch: lease.epoch,
        speed_mm_per_tick: speed,
    };
    assert_eq!(live.record(command).outcome, Some(Outcome::Applied));
}

pub(super) fn run(shunt: u32, exits: [u32; 2]) -> OperatingSessionReport {
    let pilot = Some(MaryportPilot::Automatic);
    let features = LiveFeatures::default();
    with_plan(1, None, pilot, features, Plan::R13, None, |live| {
        live.start(false)?;
        if shunt < SHUNT[0] {
            demand(live, SHUNTER, shunt);
        }
        let mut on_exit = false;
        let mut count = 0;
        for _ in 0..400 {
            if live.status == LiveStatus::Complete {
                break;
            }
            let route = live.train(DOWN).active_route.as_deref();
            let departing = route == Some("down-from-platform");
            if departing && !on_exit {
                if exits[count] < EXIT[0] {
                    demand(live, DOWN, exits[count]);
                }
                count += 1;
            }
            on_exit = departing;
            live.tick(Instant::now());
        }
        assert_eq!(count, 2);
        assert_eq!(live.status, LiveStatus::Complete);
        assert!(live.state().railway.locks.is_empty());
        Ok(live.operating_session_report().unwrap())
    })
    .unwrap()
}

// Independent bound. On moving tick i, acceleration limits speed from
// the start and braking limits it backwards from rest. Sum the envelope
// until the route fits, then count the separate zero-speed observation.
pub(super) fn duration(distance: u32, limit: u32, acceleration: u32, braking: u32) -> u64 {
    for n in 1..100 {
        let capacity: u32 = (1..=n)
            .map(|i| limit.min(i * acceleration).min((n + 1 - i) * braking))
            .sum();
        if capacity >= distance {
            return u64::from(n + 1);
        }
    }
    panic!("trial outside the running time envelope");
}

pub(super) fn train<'a>(state: &'a HandoverState, id: &str) -> &'a ShuntingObservation {
    let trains = &state.railway.locomotives;
    trains.iter().find(|t| t.id == id).unwrap()
}

pub(super) fn movement<'a>(
    run: &'a OperatingSessionReport,
    id: &str,
) -> &'a OperatingMovementSnapshot {
    let rows = &run.operating_session.movements;
    rows.iter().find(|m| m.id == id).unwrap()
}

fn check_move(run: &OperatingSessionReport, id: &str, start: u64, end: u64) {
    let m = movement(run, id);
    assert_eq!(m.status, MovementStatus::Completed);
    assert_eq!(m.departed_tick, Some(start), "{id}");
    assert_eq!(m.arrived_tick, Some(end), "{id}");
    assert!(start >= m.due_tick);
    assert_eq!(m.wait_reason.is_some(), start > m.due_tick, "{id}");
}

// Share the independent timetable and protection checks with the detector
// trials. Only the latter allow extra ticks *after* physical standstill.
pub(super) fn check(
    run: &OperatingSessionReport,
    shunt: u32,
    exits: [u32; 2],
    holds: [u64; 3],
) -> Value {
    use SignalAspect::{Green, Red, Yellow};

    let table = &run.operating_session;
    assert_eq!(table.movements.len(), 13);
    let mut states = vec![&run.handover.initial; table.tick as usize + 1];
    for step in &run.handover.steps {
        let state = &step.state;
        states[state.railway.tick as usize] = state;
    }
    let at = |tick: u64| {
        let state = states[tick as usize];
        assert_eq!(state.railway.tick, tick);
        state
    };
    let peak = |id: &str, start: u64, end: u64| {
        (start..=end)
            .map(|t| train(at(t), id).speed_mm_per_tick)
            .max()
            .unwrap()
    };

    // Up East, lead and siding less the initial 180 + 80 mm consist.
    let stop = duration(3486 + 559 + 2280 - 260, shunt, 35, 45) + holds[0];
    let opening = 40.max(stop);
    check_move(run, "goods-set-out", 0, stop);
    check_move(run, "up-open", opening, opening + 20);
    assert_eq!(peak(SHUNTER, 0, stop), shunt);
    if holds[0] == 0 {
        let trace = run.xo3_observation.as_ref().unwrap();
        assert_eq!(trace.booked_tick, 40);
        assert_eq!(trace.actual_grant_tick, opening);
        assert_eq!(trace.actual_delay_ticks, opening - 40);
    } else {
        assert!(run.xo3_observation.is_none());
    }
    for t in 0..stop {
        let state = at(t);
        assert_eq!(signal(state, "platform-up").aspect, Red);
        for key in [
            "block:up-east",
            "block:xo3-lead",
            "block:goods-siding",
            "point:xo3-main",
            "point:xo3-yard",
        ] {
            assert_eq!(state.railway.locks[key].locomotive, SHUNTER);
        }
    }
    assert_eq!(signal(at(opening), "platform-up").aspect, Green);

    let withdraw = 41.max(stop + 1);
    let pickup = 71.max(withdraw + 24 + 5);
    let back = 130.max(pickup + 55 + 2);
    check_move(run, "goods-withdraw", withdraw, withdraw + 24);
    check_move(run, "goods-pickup", pickup, pickup + 55);
    check_move(run, "goods-return", back, back + 24);
    let brake = at(back).brake_test.as_ref().unwrap();
    assert!(brake.withdrawn);
    assert_eq!(brake.passed_tick, Some(back));

    let mut preceding_up = opening;
    let mut calls = Vec::new();
    for (i, limit) in exits.into_iter().enumerate() {
        let n = i + 1;
        let offset = 100 * i as u64;
        let entry = 43 + offset;
        let clear = preceding_up + 20;
        // PR #72 reached MS48 at 81 or 12 mm/tick after 17 or 18
        // ticks. From rest, the remaining 3516 mm take 17 ticks.
        let (speed, remaining) = match clear - entry {
            17 => (81, 16),
            18 => (12, 17),
            _ => (0, duration(3516, 300, 60, 69)),
        };
        let arrival = clear + remaining;
        let depart = (93 + offset).max(arrival + 15);
        // Platform end to Down North, including the staging setback.
        let release = depart + duration(525 + 43 + 1302 - 100, limit, 60, 69) + holds[n];
        let grant = (105 + offset).max(release);
        let up = (140 + offset).max(grant + 19 + 15);
        check_move(run, &format!("down-{n}-in"), entry, arrival);
        check_move(run, &format!("down-{n}-out"), depart, release);
        check_move(run, &format!("up-{n}-in"), grant, grant + 19);
        check_move(run, &format!("up-{n}-out"), up, up + 20);

        assert_eq!(signal(at(entry), "down-lift-out").aspect, Yellow);
        for t in entry..clear {
            let state = at(t);
            assert_eq!(signal(state, "ms48").aspect, Red);
            let down = train(state, DOWN);
            assert_eq!(down.active_route.as_deref(), Some(APPROACH));
            if down.block == "down-east" {
                assert!(down.position_mm <= 3200 - 135);
            }
        }
        let down = train(at(clear), DOWN);
        assert_eq!(signal(at(clear), "ms48").aspect, Yellow);
        assert_eq!(down.speed_mm_per_tick, speed);
        if speed == 0 {
            assert_eq!(down.position_mm, 3200 - 135);
        }
        let maximum = peak(DOWN, depart, release);
        assert_eq!(maximum, limit.min(312));
        for t in depart..release {
            let state = at(t);
            assert_eq!(signal(state, "up-lift-out").aspect, Red);
            assert_eq!(state.railway.occupancy["up-ne-liftout"], None);
            for key in [
                "point:t2",
                "point:xo2-down",
                "block:down-platform",
                "block:down-platform-north",
                "block:down-t2-xo2",
                "block:down-north",
            ] {
                assert_eq!(state.railway.locks[key].locomotive, DOWN);
            }
        }
        // Read the unlock event before a following grant on the same tick.
        let frames = run.handover.steps.iter().map(|s| &s.state);
        let free = frames
            .filter(|s| s.railway.tick > depart)
            .find(|s| !s.railway.locks.contains_key("point:t2"))
            .unwrap();
        assert_eq!(free.railway.tick, release);
        let locks = &free.railway.locks;
        assert!(locks.values().all(|lock| lock.locomotive != DOWN));
        let stopped = train(free, DOWN);
        assert!(stopped.active_route.is_none());
        assert_eq!(stopped.block, "down-north");
        assert_eq!(stopped.position_mm, 1202);
        assert_eq!(stopped.speed_mm_per_tick, 0);
        assert_eq!(signal(at(grant), "up-lift-out").aspect, Green);
        assert_eq!(at(grant).railway.locks["point:t2"].locomotive, PASSENGER);
        calls.push(json!({
            "cycle": n, "ms48_clear": clear, "ms48_speed": down.speed_mm_per_tick,
            "down_exit_peak": maximum, "t2_release": free.railway.tick, "up_grant": grant,
        }));
        preceding_up = up;
    }
    assert_eq!(table.tick, preceding_up + 20);
    json!({
        "shunt": shunt, "exits": exits, "xo3": run.xo3_observation, "calls": calls, "timetable": table
    })
}

pub(super) fn speed_cases(mut trial: impl FnMut(u32, [u32; 2])) {
    for shunt in SHUNT {
        for exit in EXIT {
            trial(shunt, [exit, exit]);
        }
    }
    for exit in &EXIT[1..] {
        trial(SHUNT[0], [*exit, EXIT[0]]);
        trial(SHUNT[0], [EXIT[0], *exit]);
    }
}

#[test]
fn vary_shunt_and_each_down_exit_under_full_route_protection() {
    let mut cases = Vec::new();
    speed_cases(|shunt, exits| {
        eprintln!("shunt {shunt}, Down exits {exits:?}");
        let report = run(shunt, exits);
        assert!(replay_handover(&report.handover).unwrap() == report.handover);
        cases.push(check(&report, shunt, exits, [0; 3]));
    });
    assert_eq!(cases.len(), 86);
    let directory = Path::new("target/evidence");
    if directory.is_dir() {
        let path = directory.join("r13-running-times.json");
        std::fs::write(path, serde_json::to_vec_pretty(&cases).unwrap()).unwrap();
    }
}

#[test]
fn reject_false_t2_release_and_unrecorded_speed_changes() {
    let control = run(180, [360, 360]);
    assert!(control == compare(None));
    assert!(replay_operating_session(&control).unwrap() == control);

    let mut trial = run(162, [168, 360]);
    assert!(trial == run(162, [168, 360]));
    // Speed perturbations are internal simulation events. They cannot be
    // imported as operator inputs to a normal five-minute recording.
    assert!(replay_operating_session(&trial).is_err());
    assert!(replay_handover(&trial.handover).unwrap() == trial.handover);
    let release = movement(&trial, "down-1-out").arrived_tick.unwrap();
    assert!(release > 105);
    let steps = &mut trial.handover.steps;
    let step = steps.iter_mut().find(|s| s.state.railway.tick == 105);
    let locks = &mut step.unwrap().state.railway.locks;
    assert_eq!(locks.remove("point:t2").unwrap().locomotive, DOWN);
    assert!(replay_handover(&trial.handover).is_err());
}
