//! Exercise Study C against the train journals independently of display geometry.

use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use model_railway_control::{
    handover::{
        HandoverEvent, HandoverReport, HandoverState, Outcome, Owner, RouteSignalObservation,
        RouteSignalProof, SignalAspect, replay_handover, simulate_handover,
    },
    maryport_live::{
        CabRequest, LiveFeatures, LiveStatus, MaryportPilot, OperatingSessionReport,
        replay_operating_session, with_maryport_plan,
    },
    passing_loop::RouteRequest,
    shunting::{BlockEnd, ShuntingObservation, ShuntingResult},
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

fn check_proved_route(state: &HandoverState, head: &RouteSignalObservation) {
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
}

fn check_authority(state: &HandoverState, head: &RouteSignalObservation) {
    check_proved_route(state, head);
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
        assert_eq!(first.post_distance_mm, (id == "ms48").then_some(3200));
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
            let next = train(after, loco);
            // MS48 stands inside Down East. Other posts mark block exits.
            // A single tick can carry the leading end beyond a 43 mm turnout.
            let passed = if id == "ms48" {
                prior.position_mm <= 3200 && next.position_mm > 3200
            } else {
                next.block != from
            };
            if prior.active_route.as_deref() == Some(route) && prior.block == from && passed {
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

// These routes are deliberately absent from the live timetable. Use its
// complete Study C interlocking, changing only the starting berths needed
// for a single isolated movement. Keep the wagon coupled to the shunter.
fn unbooked_passage(id: &str) -> (HandoverReport, usize) {
    let pilot = Some(MaryportPilot::StudyC);
    let features = LiveFeatures::default();
    let mut trial = with_maryport_plan(1, None, pilot, features, true, |live| {
        Ok(live.report().scenario)
    })
    .unwrap();
    let mut place = |loco: &str, block: &str, facing| {
        let trains = &mut trial.locomotives;
        let train = trains.iter_mut().find(|t| t.id == loco).unwrap();
        train.start_block = block.into();
        train.start_facing = facing;
    };
    // Independent remaining distances after reversing at the far end
    // of the approach. The passenger is 1,174 mm and the shunt is 260 mm.
    let (loco, route, distance) = match id {
        "ms18" => {
            place("passenger", "up-west", BlockEnd::B);
            place("shunter", "goods-siding", BlockEnd::A);
            ("passenger", "up-through", 3770 - 1174)
        }
        "ms47" => ("passenger", "down-from-platform", 1250 - 1174),
        "disc-32" => ("shunter", "up-main-shunt", 3486 - 260),
        "disc-33" => {
            place("shunter", "goods-siding", BlockEnd::A);
            ("shunter", "siding-to-up", 2280 - 260)
        }
        _ => panic!("unexpected signal {id}"),
    };
    let request = RouteRequest {
        locomotive: loco.into(),
        route: route.into(),
    };
    let speed = |speed_mm_per_tick| HandoverEvent::AutoSpeed {
        locomotive: loco.into(),
        epoch: 0,
        speed_mm_per_tick,
    };
    trial.events = vec![
        HandoverEvent::Reverse {
            locomotive: loco.into(),
        },
        HandoverEvent::ReserveRoutes {
            requests: vec![request],
        },
        speed(100),
    ];
    for _ in 0..distance / 100 {
        trial.events.push(HandoverEvent::Tick {});
    }
    // Bring the leading end exactly to the post, then pass it by 1 mm.
    trial.events.push(speed(distance % 100));
    trial.events.push(HandoverEvent::Tick {});
    trial.events.push(speed(1));
    let crossing = trial.events.len();
    trial.events.push(HandoverEvent::Tick {});
    trial.events.push(speed(100));
    for _ in 0..50 {
        trial.events.push(HandoverEvent::Tick {});
    }
    let journal = simulate_handover(trial).unwrap();
    let decision = |i: usize| journal.steps[i].route_decisions[0].result;
    assert_eq!(decision(0), ShuntingResult::Reversed, "{id}");
    assert_eq!(decision(1), ShuntingResult::Granted, "{id}");
    let head = signal(&journal.steps[1].state, id);
    assert_eq!(head.route, route);
    assert_eq!(head.locomotive, loco);
    (journal, crossing)
}

#[test]
fn study_c_unbooked_signals_replace_on_passage_and_replay() {
    let mut passages = serde_json::Map::new();
    let main = "up-xo1-xo3";
    let north = "down-platform-north";
    let siding = "goods-siding";
    // Coordinates run from end A, even for a train moving towards A.
    for (id, from, exit, into, first, berth) in [
        ("ms18", "up-west", 0, main, 1, "up-east"),
        ("ms47", "down-platform", 1250, north, 1, "down-north"),
        ("disc-32", "up-east", 3486, main, 343, main),
        ("disc-33", siding, 2280, "xo3-lead", 558, "up-east"),
    ] {
        let (journal, crossing) = unbooked_passage(id);
        let before = &journal.steps[crossing - 1].state;
        let after = &journal.steps[crossing].state;
        let head = signal(before, id);
        let loco = &head.locomotive;
        let prior = train(before, loco);
        let next = train(after, loco);
        let facing = if exit == 0 { BlockEnd::A } else { BlockEnd::B };
        assert_eq!(prior.facing, facing);
        assert_eq!(prior.block, from);
        assert_eq!(prior.position_mm, exit);
        assert_eq!(next.block, into);
        assert_eq!(next.position_mm, first);
        assert_eq!(after.railway.tick, before.railway.tick + 1);
        check_proved_route(after, signal(after, id));
        assert_eq!(after.railway.locks, before.railway.locks);
        let booked = &journal.steps[1].state.railway.locks;
        for (i, step) in journal.steps.iter().enumerate().skip(1) {
            let state = &step.state;
            let front = train(state, loco);
            assert_eq!(state.route_signals.len(), 13);
            if let Some(route) = &front.active_route {
                assert_eq!(route, &head.route);
                assert_eq!(&state.railway.locks, booked);
            } else {
                assert_eq!(front.block, berth);
                assert_eq!(front.speed_mm_per_tick, 0);
                assert!(state.railway.locks.is_empty());
            }
            for s in &state.route_signals {
                if s.id == id && i < crossing {
                    check_authority(state, s);
                } else {
                    assert_eq!(s.aspect, SignalAspect::Red, "{} at step {i}", s.id);
                    assert!(!s.restricted);
                }
            }
        }
        assert!(journal.steps.last().unwrap().state.railway.locks.is_empty());
        assert!(replay_handover(&journal).unwrap() == journal);
        passages.insert(id.into(), serde_json::json!([before, after]));
    }
    let directory = Path::new("target/evidence");
    if directory.is_dir() {
        let bytes = serde_json::to_vec_pretty(&passages).unwrap();
        std::fs::write(directory.join("r13-study-c-unbooked.json"), bytes).unwrap();
    }
}

#[test]
fn study_c_replay_rejects_a_retained_clear_on_each_unbooked_route() {
    for id in ["ms18", "ms47", "disc-32", "disc-33"] {
        let (mut journal, crossing) = unbooked_passage(id);
        let heads = &mut journal.steps[crossing].state.route_signals;
        let head = heads.iter_mut().find(|s| s.id == id).unwrap();
        assert_eq!(head.aspect, SignalAspect::Red);
        head.aspect = SignalAspect::Green;
        assert!(replay_handover(&journal).is_err(), "{id}");
    }
}

fn index_at(journal: &HandoverReport, tick: u64) -> usize {
    journal
        .steps
        .iter()
        .position(|step| step.state.railway.tick == tick)
        .unwrap()
}

#[test]
fn ms48_returns_to_stop_on_both_passes_before_xo1() {
    let report = timetable();
    let journal = &report.handover;
    // The original timetable takes six ticks from the last approach sample
    // to XO1. Only the first tick crosses the post, on both Down journeys.
    for start in [87, 157] {
        for offset in 0..=6_u32 {
            let tick = start + u64::from(offset);
            let state = &journal.steps[index_at(journal, tick)].state;
            let front = train(state, "passenger");
            let home = signal(state, "ms48");
            check_proved_route(state, home);
            assert_eq!(home.post_distance_mm, Some(3200));
            assert!(home.points.iter().any(|point| point.id == "xo1-down"));
            assert_eq!(front.speed_mm_per_tick, 300);
            if offset < 6 {
                assert_eq!(front.block, "down-east");
                assert_eq!(front.position_mm, 2980 + 300 * offset);
                assert_eq!(state.railway.occupancy["down-t1-xo1"], None);
                assert_eq!(home.clear_sample_tick, Some(tick));
                assert_eq!(home.effective_speed_limit_mm_per_tick, Some(300));
            } else {
                assert_eq!(front.block, "down-t1-xo1");
            }
            if offset == 0 {
                assert_eq!(home.aspect, SignalAspect::Green);
            } else {
                assert_eq!(home.aspect, SignalAspect::Red);
                assert!(!home.restricted);
            }
        }
    }
    assert!(replay_operating_session(&report).unwrap() == report);
}

fn lose_feedback(journal: &HandoverReport, id: &str, index: usize) -> HandoverReport {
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
    held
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
        lose_feedback(&journal, id, index);
    }
}

#[test]
fn ms48_proof_loss_protects_the_post_then_xo1() {
    let journal = timetable().handover;
    // At 2980 mm ordinary braking takes 240 mm, enough to overrun MS48.
    // After passage, lost proof must still stop the train short of XO1.
    for (tick, position, limit) in [(87, 2980, 3200), (88, 3280, 4763), (92, 4480, 4763)] {
        let index = index_at(&journal, tick);
        let before = &journal.steps[index].state;
        assert_eq!(train(before, "passenger").position_mm, position);
        let held = lose_feedback(&journal, "ms48", index);
        if position > 3200 {
            // The post behind the train must not force an instant stop.
            let end = &held.steps.last().unwrap().state;
            assert_eq!(train(end, "passenger").position_mm, position + 180 + 60);
        }
        for step in &held.steps[index + 1..] {
            let state = &step.state;
            let home = signal(state, "ms48");
            assert!(home.holds_movement);
            assert_eq!(home.aspect, SignalAspect::Red);
            let front = train(state, "passenger");
            assert_eq!(front.block, "down-east");
            assert!((position..limit).contains(&front.position_mm));
            for key in ["point:xo1-down", "block:down-t1-xo1"] {
                assert_eq!(state.railway.locks[key], before.railway.locks[key]);
            }
        }
    }
}

fn move_ms48(journal: &mut HandoverReport, distance: Option<u32>) {
    let signals = &mut journal.scenario.route_signals;
    let home = signals.iter_mut().find(|s| s.id == "ms48").unwrap();
    home.post_distance_mm = distance;
}

#[test]
fn ms48_replay_rejects_a_forged_clear_or_changed_post() {
    let report = timetable();
    let mut forged = report.clone();
    let index = index_at(&forged.handover, 88);
    let signals = &mut forged.handover.steps[index].state.route_signals;
    let home = signals.iter_mut().find(|s| s.id == "ms48").unwrap();
    home.aspect = SignalAspect::Green;
    assert!(replay_handover(&forged.handover).is_err());
    assert!(replay_operating_session(&forged).is_err());

    let mut changed = report;
    move_ms48(&mut changed.handover, None);
    assert!(replay_operating_session(&changed).is_err());
    // Reject a misplaced post at configuration, even in a standalone
    // handover with no timetable or operating report to compare against.
    for distance in [0, 4763, 4764, u32::MAX] {
        move_ms48(&mut changed.handover, Some(distance));
        let scenario = changed.handover.scenario.clone();
        let error = simulate_handover(scenario).unwrap_err();
        assert!(error.contains("ms48 post must be inside down-east"));
    }
    // Even a consistent journal with identical passage ticks must respect
    // the position adopted for Study C.
    move_ms48(&mut changed.handover, Some(3275));
    changed.handover = simulate_handover(changed.handover.scenario).unwrap();
    assert!(replay_operating_session(&changed).is_err());
}

#[test]
fn ms48_legacy_recordings_keep_the_xo1_boundary() {
    let mut legacy = timetable();
    move_ms48(&mut legacy.handover, None);
    legacy.handover = simulate_handover(legacy.handover.scenario).unwrap();
    let journal = &legacy.handover;
    for tick in [88, 158] {
        let state = &journal.steps[index_at(journal, tick)].state;
        assert_eq!(train(state, "passenger").position_mm, 3280);
        assert_eq!(signal(state, "ms48").aspect, SignalAspect::Green);
        let entry = &journal.steps[index_at(journal, tick + 5)].state;
        assert_eq!(train(entry, "passenger").block, "down-t1-xo1");
        assert_eq!(signal(entry, "ms48").aspect, SignalAspect::Red);
    }
    let json = serde_json::to_string(&legacy).unwrap();
    assert!(!json.contains("post_distance_mm"));
    let saved = serde_json::from_str(&json).unwrap();
    assert!(replay_operating_session(&saved).unwrap() == legacy);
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
