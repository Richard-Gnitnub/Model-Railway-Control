//! Exercise Study C against the train journals independently of display geometry.

use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use model_railway_control::{
    handover::{
        HandoverEvent, HandoverState, Outcome, Owner, RouteSignalObservation, RouteSignalProof,
        SignalAspect, replay_handover, simulate_handover,
    },
    maryport_live::{
        CabRequest, LiveFeatures, LiveStatus, MaryportPilot, OperatingSessionReport,
        replay_operating_session, with_maryport_plan,
    },
    shunting::ShuntingObservation,
    timetable::MovementStatus,
};

fn timetable() -> OperatingSessionReport {
    let pilot = Some(MaryportPilot::StudyC);
    let features = LiveFeatures::default();
    with_maryport_plan(13, None, pilot, features, true, |live| {
        let view = live.snapshot();
        assert!(view.study_c && view.up_down && view.maryport_r13);
        assert!(view.signalled_timetable && view.north_stops.is_none());
        assert!(view.manual_goods.is_some());
        let start = CabRequest::Start {
            run_id: 13,
            client: "study-c".into(),
        };
        let mut now = Instant::now();
        assert_eq!(live.command(start, now)?, Outcome::Applied);
        for _ in 0..250 {
            if live.snapshot().status == LiveStatus::Complete {
                break;
            }
            now += Duration::from_millis(100);
            live.tick(now);
        }
        assert_eq!(live.snapshot().status, LiveStatus::Complete);
        Ok(live.operating_session_report().unwrap())
    })
    .unwrap()
}

fn train<'a>(state: &'a HandoverState, id: &str) -> &'a ShuntingObservation {
    let trains = &state.railway.locomotives;
    trains.iter().find(|t| t.id == id).unwrap()
}

fn signal<'a>(state: &'a HandoverState, id: &str) -> &'a RouteSignalObservation {
    state.route_signals.iter().find(|s| s.id == id).unwrap()
}

fn check_authority(state: &HandoverState, head: &RouteSignalObservation) {
    assert_eq!(head.proof, RouteSignalProof::Ready);
    assert!(!head.holds_movement);
    let lock = |key: &str| {
        let held = &state.railway.locks[key];
        assert_eq!(held.locomotive, head.locomotive);
        assert_eq!(held.route, head.route);
    };
    lock(&format!("block:{}", head.protected_block));
    assert!(!head.points.is_empty());
    for point in &head.points {
        lock(&format!("point:{}", point.id));
        assert_eq!(point.observed, Some(point.commanded));
        assert_eq!(state.railway.points[&point.id], point.commanded);
    }
    if head.id == "goods-entry" {
        assert_eq!(head.aspect, SignalAspect::Red);
        assert!(head.restricted);
        assert_eq!(head.effective_speed_limit_mm_per_tick, Some(60));
        let wagon = state.railway.wagon.as_ref().unwrap();
        assert_eq!(wagon.block.as_deref(), Some("goods-siding"));
        assert!(wagon.attached_to.is_none());
    } else {
        assert_eq!(head.aspect, SignalAspect::Green);
        assert!(!head.restricted);
        assert_eq!(head.clear_sample_tick, Some(state.railway.tick));
        assert_eq!(state.railway.occupancy[&head.protected_block], None);
    }
}

#[test]
fn study_c_proves_each_booked_crossing_and_replays() {
    let report = timetable();
    assert!(report.study_c && report.up_down && report.maryport_r13);
    let moves = &report.operating_session.movements;
    assert_eq!(moves.len(), 8);
    assert!(moves.iter().all(|m| m.status == MovementStatus::Completed));
    let journal = &report.handover;
    let up = "passenger-via-up";
    let down = "passenger-via-down";
    let platform = "down-platform";
    let north = "down-platform-north";
    let siding = "goods-siding";
    let headshunt = "headshunt";
    let east = "up-east";
    // R13 has twelve physical indications and a separate reverse pickup guard.
    // The count in each row is the number of booked passes in one timetable.
    let plan = [
        ("ms14", up, "up-north", "xo2-lead", 2),
        ("ms18", "up-through", "up-west", "up-xo1-xo3", 0),
        ("platform-up", up, platform, "down-platform-south", 2),
        ("down-circuit", down, "down-west", "down-t2-xo2", 2),
        ("ms47", "down-from-platform", platform, north, 0),
        ("ms48", down, "down-east", "down-t1-xo1", 2),
        ("disc-32", "up-main-shunt", east, "up-xo1-xo3", 0),
        ("workington-shunt", "up-to-siding", east, "xo3-lead", 1),
        ("goods-exit", "siding-to-headshunt", siding, headshunt, 2),
        ("disc-33", "siding-to-up", siding, "xo3-lead", 0),
        ("up-lift-out", up, east, "up-ne-liftout", 2),
        ("down-lift-out", down, "down-north", "down-ne-liftout", 2),
        ("goods-entry", "shunt-to-siding", headshunt, siding, 1),
    ];
    assert_eq!(journal.initial.route_signals.len(), plan.len());
    assert_eq!(journal.scenario.route_signals.len(), plan.len());
    for (id, route, from, into, expected) in plan {
        let mut before = &journal.initial;
        let first = signal(before, id);
        assert_eq!(first.aspect, SignalAspect::Red);
        assert!(!first.restricted);
        let loco = if route == up || route == down || id.starts_with("ms") {
            "passenger"
        } else {
            "shunter"
        };
        let mut passes = 0;
        for step in &journal.steps {
            let after = &step.state;
            assert_eq!(after.route_signals.len(), plan.len());
            let old = signal(before, id);
            let new = signal(after, id);
            assert_eq!(new.route, route);
            assert_eq!(new.approach_block, from);
            assert_eq!(new.protected_block, into);
            assert_eq!(new.locomotive, loco);
            assert_eq!(after.leases[loco].owner, Owner::Automation);
            if expected == 0 {
                assert_eq!(new.aspect, SignalAspect::Red);
                assert!(!new.restricted);
            }
            let prior = train(before, loco);
            // A single tick can carry the leading end beyond a 43 mm turnout.
            if prior.active_route.as_deref() == Some(route)
                && prior.block == from
                && train(after, loco).block != from
            {
                check_authority(before, old);
                assert_eq!(new.aspect, SignalAspect::Red);
                assert!(!new.restricted);
                passes += 1;
            }
            before = after;
        }
        assert_eq!(passes, expected, "{id}");
    }
    let final_state = &journal.steps.last().unwrap().state;
    assert!(final_state.railway.locks.is_empty());
    assert!(replay_handover(journal).unwrap() == *journal);
    assert!(replay_operating_session(&report).unwrap() == report);
    let directory = Path::new("target/evidence");
    if directory.is_dir() {
        let mut bytes = serde_json::to_vec_pretty(&report).unwrap();
        bytes.push(b'\n');
        std::fs::write(directory.join("r13-study-c.json"), bytes).unwrap();
    }
}

#[test]
fn loss_at_either_home_or_lift_out_stops_the_passenger_under_lock() {
    let journal = timetable().handover;
    for id in ["ms14", "ms48", "up-lift-out", "down-lift-out"] {
        let index = journal
            .steps
            .iter()
            .position(|step| {
                let front = train(&step.state, "passenger");
                let head = signal(&step.state, id);
                head.aspect == SignalAspect::Green
                    && front.block == head.approach_block
                    && front.speed_mm_per_tick > 0
            })
            .unwrap();
        let mut trial = journal.scenario.clone();
        trial.events.truncate(index + 1);
        let loss = HandoverEvent::RouteSignalFeedbackLost { signal: id.into() };
        trial.events.push(loss);
        for _ in 0..5 {
            trial.events.push(HandoverEvent::Tick {});
        }
        let held = simulate_handover(trial).unwrap();
        assert_eq!(held.steps[index + 1].outcome, Some(Outcome::Applied));
        let end = &held.steps.last().unwrap().state;
        let head = signal(end, id);
        assert_eq!(head.proof, RouteSignalProof::FeedbackLost);
        assert_eq!(head.aspect, SignalAspect::Red);
        assert!(head.holds_movement);
        assert_eq!(train(end, "passenger").speed_mm_per_tick, 0);
        assert_eq!(train(end, "passenger").block, head.approach_block);
        assert_eq!(end.railway.occupancy[&head.protected_block], None);
        let lock = &end.railway.locks[&format!("block:{}", head.protected_block)];
        assert_eq!(lock.locomotive, "passenger");
        assert_eq!(lock.route, head.route);
        assert!(replay_handover(&held).unwrap() == held);
    }
}

#[test]
fn replay_rejects_missing_or_misassigned_authority() {
    let mut report = timetable();
    report.study_c = false;
    assert!(replay_operating_session(&report).is_err());
    report.study_c = true;
    report.up_down = false;
    assert!(replay_operating_session(&report).is_err());
    report.up_down = true;
    let missing_ids = [
        "ms14",
        "ms48",
        "up-lift-out",
        "down-lift-out",
        "workington-shunt",
        "goods-exit",
        "goods-entry",
    ];
    for id in missing_ids {
        let mut missing = report.clone();
        let signals = &mut missing.handover.scenario.route_signals;
        signals.retain(|s| s.id != id);
        assert!(replay_operating_session(&missing).is_err());
    }
    // A consistent lower-level recording with the two unbooked discs
    // interchanged must still fail replay against the adopted timetable.
    let mut swapped = report.handover.scenario.clone();
    for head in &mut swapped.route_signals {
        match head.id.as_str() {
            "disc-32" => head.id = "disc-33".into(),
            "disc-33" => head.id = "disc-32".into(),
            _ => {}
        }
    }
    report.handover = simulate_handover(swapped).unwrap();
    assert!(replay_operating_session(&report).is_err());
}

#[test]
fn study_c_requires_the_local_signalled_cab() {
    // A sentinel address stops the CLI after option parsing, before binding.
    let reject = |flags: &[&str], reason: &str| {
        let result = Command::new(env!("CARGO_BIN_EXE_model-railway-control"))
            .args(["serve-maryport", "display.html", "invalid", "550"])
            .args(flags)
            .output()
            .unwrap();
        let message = String::from_utf8_lossy(&result.stderr);
        assert!(!result.status.success());
        assert!(message.contains(reason), "{message}");
    };
    let local = "local signalled cab only";
    let study = "--r13-study-c";
    reject(&[study, "--layout-effects"], "expected a loopback address");
    reject(&[study, "--live-language"], local);
    reject(&[study, "--session-recovery"], local);
    reject(&[study, "--checkpoint", "unused"], local);
    reject(&["127.0.0.1:12090", study], local);
    reject(&[study, "--r13-up-down"], "invalid Maryport options");
}
