//! Move the service braking target once, after MS47 clears. Keep the booked
//! berth, route, feedback and timetable identical to the five-minute control.

use super::running_times::{movement, train};
use super::*;
use crate::timetable::MovementStatus;
use serde_json::{Value, json};

mod final_approach;
mod sections;
mod staged;

const EXIT: &str = "down-from-platform";
const END: u64 = 260; // Normal end of the timetable, 16:43.

fn protected(state: &HandoverState) {
    assert_eq!(train(state, DOWN).active_route.as_deref(), Some(EXIT));
    for key in [
        "point:t2",
        "point:xo2-down",
        "block:down-platform",
        "block:down-platform-north",
        "block:down-t2-xo2",
        "block:down-north",
    ] {
        let lock = &state.railway.locks[key];
        assert_eq!(lock.locomotive, DOWN);
        assert_eq!(lock.route, EXIT);
    }
    for entry in ["up-lift-out", "down-lift-out"] {
        assert_eq!(signal(state, entry).aspect, SignalAspect::Red);
    }
    for deck in ["down-ne-liftout", "up-ne-liftout"] {
        assert_eq!(state.railway.occupancy[deck], None);
    }
    assert!(state.detector_hold.is_none());
}

fn run(depart: u64, error_mm: i32) -> OperatingSessionReport {
    let pilot = Some(MaryportPilot::Automatic);
    let features = LiveFeatures::default();
    with_plan(1, None, pilot, features, Plan::R13, None, |live| {
        live.start(false)?;
        for tick in 0..END {
            assert_eq!(live.state().railway.tick, tick);
            if tick == depart {
                protected(live.state());
                assert_eq!(signal(live.state(), "ms47").aspect, SignalAspect::Green);
                let down = live.train(DOWN);
                assert_eq!(down.block, "down-platform");
                assert_eq!(down.position_mm, 1250);
                assert_eq!(down.speed_mm_per_tick, 0);
                live.session.offset_service_stop(DOWN, error_mm);
            }
            live.tick(Instant::now());
        }
        assert_eq!(live.state().railway.tick, END);
        assert_eq!(live.status == LiveStatus::Complete, error_mm == 0);
        Ok(live.operating_session_report().unwrap())
    })
    .unwrap()
}

// Use measured speed on Tick events only. E is the far end of the 43 mm
// link, not the C1 turnout. A rear exactly on E still occupies the link.
fn measure(report: &OperatingSessionReport, cycle: u64, error: i32) -> Value {
    let down = movement(report, &format!("down-{cycle}-out"));
    let up = movement(report, &format!("up-{cycle}-in"));
    let depart = down.departed_tick.unwrap();
    assert_eq!(depart, down.due_tick);
    assert_eq!(up.due_tick, depart + 12);
    let h = &report.handover;
    let mut distance = 0;
    let mut clear = None;
    let mut stopped = None;
    let mut unlock = None;
    for (event, step) in h.scenario.events.iter().zip(&h.steps) {
        let state = &step.state;
        let tick = state.railway.tick;
        if tick <= depart {
            continue;
        }
        let t = train(state, DOWN);
        if matches!(event, HandoverEvent::Tick {}) {
            distance += i32::try_from(t.speed_mm_per_tick).unwrap();
        }
        let rear = distance - 525 - 43 - 1174;
        let occupied = distance > 525 && rear <= 0;
        let link = state.railway.occupancy["down-t2-xo2"].as_deref();
        assert_eq!(link, occupied.then_some(DOWN));
        if rear > 0 {
            clear.get_or_insert(tick);
        }
        if distance > 135 {
            assert_eq!(signal(state, "ms47").aspect, SignalAspect::Red);
        }
        if t.speed_mm_per_tick == 0 {
            stopped.get_or_insert(tick);
        }
        if stopped.is_some() {
            assert_eq!(t.block, "down-north");
            assert_eq!(i32::try_from(t.position_mm).unwrap(), 1202 + error);
            assert_eq!(t.speed_mm_per_tick, 0);
            assert_eq!(state.leases[DOWN].requested_speed_mm_per_tick, 0);
        }
        if error == 0 && stopped.is_some() {
            assert!(state.railway.locks.values().all(|l| l.locomotive != DOWN));
            unlock = Some(tick);
            break;
        }
        protected(state);
    }
    let stop = stopped.unwrap();
    assert_eq!(distance, 1770 + error);
    let rear = distance - 568 - 1174;
    let front = 1870 - distance;
    assert_eq!(clear.is_some(), error > -28);
    assert_eq!(rear + front, 128);
    assert_eq!(down.arrived_tick, unlock);
    if error == 0 {
        assert_eq!(unlock, Some(depart + 11));
        assert_eq!(up.departed_tick, Some(up.due_tick));
    } else {
        assert!(stop <= up.due_tick);
        assert!(stop < report.operating_session.tick);
        assert_eq!(down.status, MovementStatus::Running);
        assert_eq!(up.status, MovementStatus::Waiting);
        assert!(up.departed_tick.is_none());
        assert!(up.wait_reason.is_some());
    }
    json!({
        "cycle": cycle, "error_mm": error, "front_from_b2_mm": distance,
        "rear_clearance_mm": rear, "to_c3_mm": front,
        "inside": rear > 0 && front > 0, "full_setback": front >= 100,
        "depart": depart, "rear_clear": clear, "standstill": stop, "unlock": unlock,
        "up_due": up.due_tick, "up_grant": up.departed_tick, "up_wait": up.wait_reason,
        "observed_until": report.operating_session.tick,
    })
}

#[test]
fn measure_each_down_stop_against_both_boundaries() {
    let control = compare(None);
    super::running_times::check(&control, 180, [360; 2], [0; 3]);
    let mut cases = Vec::new();
    for (cycle, depart) in [(1, 93), (2, 193)] {
        let mut inside = Vec::new();
        for error in -40..=100 {
            eprintln!("Down {cycle}, stop error {error} mm");
            let report = run(depart, error);
            if error == 0 {
                assert!(report == control);
            }
            let row = measure(&report, cycle, error);
            if row["inside"].as_bool().unwrap() {
                inside.push(error);
            }
            cases.push(row);
        }
        assert_eq!(inside, (-27..=99).collect::<Vec<_>>());
    }
    assert_eq!(cases.len(), 282);
    let directory = Path::new("target/evidence");
    if directory.is_dir() {
        let path = directory.join("r13-t2-stopping.json");
        std::fs::write(path, serde_json::to_vec_pretty(&cases).unwrap()).unwrap();
    }
}

// A fault is external to the journal. Supply it explicitly on replay, without
// trusting the recorded position or stopping tick to reconstruct the error.
fn reproduces(report: &OperatingSessionReport, depart: u64, error: i32) -> bool {
    let h = &report.handover;
    with_session(&h.scenario, |session| {
        let mut tick = 0;
        assert_eq!(h.scenario.events.len(), h.steps.len());
        for (event, step) in h.scenario.events.iter().zip(&h.steps) {
            if matches!(event, HandoverEvent::Tick {}) {
                if tick == depart {
                    session.offset_service_stop(DOWN, error);
                }
                tick += 1;
            }
            if session.apply(event) != *step {
                return Ok(false);
            }
        }
        Ok(tick == END)
    })
    .unwrap()
}

#[test]
fn reject_unrecorded_stop_errors_and_invented_release() {
    let control = run(93, 0);
    assert!(replay_operating_session(&control).unwrap() == control);
    for (depart, error) in [(93, -28), (193, 1), (193, 100)] {
        let report = run(depart, error);
        assert!(reproduces(&report, depart, error));
        // A test-only error is absent from both normal replay formats.
        assert!(replay_operating_session(&report).is_err());
        assert!(replay_handover(&report.handover).is_err());
    }

    // At -1 mm the link really is clear, but the train is short of its mark.
    let mut report = run(93, -1);
    assert!(reproduces(&report, 93, -1));
    assert!(!reproduces(&report, 93, -2));
    let steps = &mut report.handover.steps;
    let held = &mut steps.last_mut().unwrap().state;
    assert!(held.railway.occupancy["down-t2-xo2"].is_none());
    assert!(held.railway.locks.remove("point:t2").is_some());
    assert!(!reproduces(&report, 93, -1));
}
