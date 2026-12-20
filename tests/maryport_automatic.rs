//! Witness the actual train positions and authorities, independent of the
//! timetable descriptions and the display's interpretation of the routes.

use std::path::Path;
use std::time::Instant;

use model_railway_control::{
    handover::{
        EmergencyStopState, HandoverEvent, HandoverState, Outcome, Owner, SignalAspect,
        replay_handover,
    },
    maryport_live::{
        CabRequest, LiveFeatures, LiveStatus, MaryportPilot, OperatingSessionInput,
        OperatingSessionReport, replay_operating_session, with_maryport_plan,
    },
    shunting::{BlockEnd, ShuntingObservation},
    timetable::MovementStatus,
};

const UP: &str = "passenger";
const DOWN: &str = "passenger-down";
const PLATFORM: &str = "down-platform";

fn train<'a>(state: &'a HandoverState, id: &str) -> &'a ShuntingObservation {
    state
        .railway
        .locomotives
        .iter()
        .find(|t| t.id == id)
        .unwrap()
}

fn session(interrupt: bool) -> OperatingSessionReport {
    let pilot = Some(MaryportPilot::Automatic);
    let features = LiveFeatures {
        layout_effects: interrupt,
        ..LiveFeatures::default()
    };
    with_maryport_plan(1, None, pilot, features, true, |live| {
        let now = Instant::now();
        let client = || "cab".to_owned();
        let start = || CabRequest::Start {
            run_id: 1,
            client: client(),
        };
        let ready = live.snapshot();
        assert!(ready.automatic_timetable && ready.manual_goods.is_none());
        assert_eq!(live.command(start(), now)?, Outcome::Applied);
        assert!(live.command(start(), now).is_err());
        let acquire = CabRequest::Acquire {
            run_id: 1,
            client: client(),
        };
        assert_eq!(live.command(acquire, now)?, Outcome::NoAuthority);
        let mut stopped = false;
        for _ in 0..400 {
            let view = live.snapshot();
            let state = &view.state;
            let clock = view.layout_effects.unwrap();
            assert_eq!(
                u64::from(clock.minute_of_day),
                990 + state.railway.tick / 20
            );
            if view.status == LiveStatus::Complete {
                break;
            }
            if interrupt && !stopped && train(state, DOWN).speed_mm_per_tick > 0 {
                let stop = CabRequest::EmergencyStop {
                    run_id: 1,
                    client: client(),
                };
                assert_eq!(live.command(stop, now)?, Outcome::Applied);
                let id = live.snapshot().state.emergency_stop_id.unwrap();
                let reset = |stop_id| CabRequest::ResetEmergencyStop {
                    run_id: 1,
                    client: client(),
                    stop_id,
                };
                assert_eq!(live.command(reset(id), now)?, Outcome::Unreconciled);
                for _ in 0..5 {
                    live.tick(now);
                }
                let held = live.snapshot().state;
                assert_eq!(
                    held.emergency_stop,
                    Some(EmergencyStopState::StandstillVerified)
                );
                assert_eq!(held.railway.locks, state.railway.locks);
                for t in &held.railway.locomotives {
                    assert_eq!(t.speed_mm_per_tick, 0);
                    assert_eq!(held.leases[&t.id].requested_speed_mm_per_tick, 0);
                }
                for s in &held.route_signals {
                    assert_eq!(s.aspect, SignalAspect::Red);
                    assert!(!s.restricted);
                }
                assert_ne!(live.command(reset(id + 1), now)?, Outcome::Applied);
                assert_eq!(live.command(reset(id), now)?, Outcome::Applied);
                stopped = true;
            }
            live.tick(now);
        }
        let end = live.snapshot();
        assert_eq!(stopped, interrupt);
        assert_eq!(
            end.status,
            LiveStatus::Complete,
            "{:?}",
            end.operating_session
        );
        assert!(end.state.railway.locks.is_empty());
        Ok(live.operating_session_report().unwrap())
    })
    .unwrap()
}

#[test]
fn both_services_stop_and_continue_under_their_own_signals() {
    let report = session(false);
    let journal = &report.handover;
    let moves = &report.operating_session.movements;
    assert_eq!(moves.len(), 13);
    for m in moves {
        assert_eq!(m.status, MovementStatus::Completed);
        assert!(m.departed_tick.unwrap() >= m.due_tick);
        assert!(m.arrived_tick.unwrap() > m.departed_tick.unwrap());
    }
    let opening = moves.iter().find(|m| m.id == "up-open").unwrap();
    assert_eq!(opening.departed_tick, Some(40));
    assert_eq!(opening.wait_reason, None);
    let last = moves.iter().find(|m| m.id == "up-2-out").unwrap();
    // With service braking the final Up must still take its full dwell.
    let inbound = moves.iter().find(|m| m.id == "up-2-in").unwrap();
    let ready = inbound.arrived_tick.unwrap() + 15;
    assert_eq!(last.departed_tick, Some(ready.max(last.due_tick)));
    let mut previous = &journal.initial;
    let mut calls = Vec::new();
    let mut exits = Vec::new();
    let mut freight_turns = 0;
    for (event, step) in journal.scenario.events.iter().zip(&journal.steps) {
        let state = &step.state;
        if let HandoverEvent::Reverse { locomotive } = event {
            assert_eq!(locomotive, "shunter");
            freight_turns += 1;
        }
        for block in ["up-west", "down-west"] {
            assert_eq!(state.railway.occupancy[block], None);
            assert!(!state.railway.locks.contains_key(&format!("block:{block}")));
        }
        for (id, facing, berth) in [
            (UP, BlockEnd::A, "up-east"),
            (DOWN, BlockEnd::B, "down-north"),
        ] {
            let prior = train(previous, id);
            let next = train(state, id);
            assert_eq!(state.leases[id].owner, Owner::Automation);
            assert_eq!(next.direction, prior.direction);
            if next.block == PLATFORM {
                assert_eq!(next.facing, facing);
            }
            if prior.active_route.is_some() && next.active_route.is_none() {
                assert_eq!(next.speed_mm_per_tick, 0);
                if next.block == PLATFORM {
                    calls.push((id, state.railway.tick));
                } else {
                    assert_eq!(next.block, berth);
                    exits.push(id);
                }
            }
        }
        previous = state;
    }
    assert!(freight_turns >= 3);
    assert_eq!(exits, [UP, DOWN, UP, DOWN, UP]);
    assert_eq!(calls.len(), 4);
    for ((id, arrival), (expected, booking)) in calls.iter().zip([
        (DOWN, "down-1"),
        (UP, "up-1"),
        (DOWN, "down-2"),
        (UP, "up-2"),
    ]) {
        assert_eq!(*id, expected);
        let inbound = moves
            .iter()
            .find(|m| m.id == format!("{booking}-in"))
            .unwrap();
        let onward = moves
            .iter()
            .find(|m| m.id == format!("{booking}-out"))
            .unwrap();
        assert_eq!(inbound.arrived_tick, Some(*arrival));
        assert_eq!(onward.locomotive, *id);
        assert!(onward.departed_tick.unwrap() >= arrival + 15);
    }
    let brake = previous.brake_test.as_ref().unwrap();
    assert!(brake.withdrawn && brake.passed_tick.unwrap() > brake.started_tick);
    assert_eq!(train(previous, "shunter").block, "headshunt");
    assert_eq!(previous.railway.occupancy["goods-siding"], None);
    assert!(replay_handover(journal).unwrap() == *journal);
    assert!(replay_operating_session(&report).unwrap() == report);
    let directory = Path::new("target/evidence");
    if directory.is_dir() {
        let data = serde_json::to_vec_pretty(&report).unwrap();
        std::fs::write(directory.join("r13-running-session.json"), data).unwrap();
    }
}

#[test]
fn every_booked_post_protects_the_correct_train_and_replaces_on_passage() {
    let report = session(false);
    let journal = &report.handover;
    for (id, loco, count) in [
        ("platform-up", UP, 3),
        ("up-lift-out", UP, 2),
        ("ms14", UP, 2),
        ("down-lift-out", DOWN, 2),
        ("ms48", DOWN, 2),
        ("ms47", DOWN, 2),
        ("ms18", UP, 0),
        ("down-circuit", DOWN, 0),
        ("workington-shunt", "shunter", 1),
        ("goods-exit", "shunter", 2),
        ("goods-entry", "shunter", 1),
        ("disc-32", "shunter", 0),
        ("disc-33", "shunter", 0),
    ] {
        let mut before = &journal.initial;
        let mut passages = 0;
        for step in &journal.steps {
            let after = &step.state;
            let old = before.route_signals.iter().find(|s| s.id == id).unwrap();
            let new = after.route_signals.iter().find(|s| s.id == id).unwrap();
            assert_eq!(old.locomotive, loco);
            if count == 0 {
                assert_eq!(new.aspect, SignalAspect::Red);
                assert!(!new.restricted);
            }
            let a = train(before, loco);
            let b = train(after, loco);
            let crossed = match id {
                "ms48" => a.position_mm <= 3200 && b.position_mm > 3200,
                "platform-up" => a.position_mm >= 390 && b.position_mm < 390,
                "ms47" => a.position_mm <= 135 && b.position_mm > 135,
                _ => a.block != b.block,
            };
            if a.active_route.as_ref() == Some(&old.route)
                && a.block == old.approach_block
                && crossed
            {
                let block = format!("block:{}", old.protected_block);
                assert_eq!(before.railway.locks[&block].locomotive, loco);
                for point in &old.points {
                    let key = format!("point:{}", point.id);
                    assert_eq!(before.railway.locks[&key].route, old.route);
                    assert_eq!(point.observed, Some(point.commanded));
                }
                if id == "goods-entry" {
                    assert!(old.restricted);
                    assert_eq!(old.effective_speed_limit_mm_per_tick, Some(60));
                } else {
                    let caution = matches!(id, "ms14" | "ms48") || old.route == "down-approach";
                    let expected = if caution {
                        SignalAspect::Yellow
                    } else {
                        SignalAspect::Green
                    };
                    assert_eq!(old.aspect, expected, "{id}");
                    assert_eq!(old.feather, id == "ms14");
                    assert!(!new.feather);
                    assert_eq!(old.clear_sample_tick, Some(before.railway.tick));
                }
                assert_eq!(new.aspect, SignalAspect::Red);
                assert!(!new.restricted);
                passages += 1;
            }
            before = after;
        }
        assert_eq!(passages, count, "{id}");
    }
}

#[test]
fn reject_turnbacks_through_roads_and_fabricated_departures() {
    let original = session(false);
    let mut bad = original.clone();
    bad.automatic_timetable = false;
    assert!(replay_operating_session(&bad).is_err());
    let mut bad = original.clone();
    bad.inputs[0] = OperatingSessionInput::StartSignalDrill;
    assert!(replay_operating_session(&bad).is_err());
    let mut bad = original.clone();
    let moves = &mut bad.operating_session.movements;
    let onward = moves.iter_mut().find(|m| m.id == "down-1-out").unwrap();
    onward.departed_tick = Some(1);
    assert!(replay_operating_session(&bad).is_err());
    let mut bad = original.clone();
    let routes = &mut bad.handover.scenario.handover.routes;
    let route = routes
        .iter_mut()
        .find(|r| r.id == "passenger-via-up")
        .unwrap();
    *route.blocks.last_mut().unwrap() = "down-west".into();
    assert!(replay_operating_session(&bad).is_err());
    let mut bad = original;
    bad.handover.scenario.events.push(HandoverEvent::Reverse {
        locomotive: DOWN.into(),
    });
    assert!(replay_operating_session(&bad).is_err());
}

#[test]
fn replay_automatic_session_after_protected_emergency_reset() {
    let report = session(true);
    assert!(replay_operating_session(&report).unwrap() == report);
}

#[test]
fn automatic_replay_cannot_select_a_legacy_clock_or_radio() {
    use model_railway_control::maryport_live::{LayoutLighting, LayoutRadioPolicy};

    let mut report = session(true);
    let effects = report.layout_effects.as_mut().unwrap();
    effects.radio_policy = LayoutRadioPolicy::DriverAtDanger;
    assert!(replay_operating_session(&report).is_err());

    // Preserve the sound and movement history, but replace the complete MET
    // observation with a self-consistent pre-calendar, ten-minute clock.
    let effects = report.layout_effects.as_mut().unwrap();
    effects.radio_policy = LayoutRadioPolicy::DriverAtDangerAndSetOut;
    effects.operating_date = None;
    effects.utc_offset_minutes = None;
    effects.daylight_offset_minutes = None;
    effects.daylight = None;
    let minute = (990 + 10 * report.operating_session.tick) % 1440;
    effects.minute_of_day = u16::try_from(minute).unwrap();
    effects.lighting = match minute {
        300..420 => LayoutLighting::Dawn,
        420..1080 => LayoutLighting::Day,
        1080..1200 => LayoutLighting::Dusk,
        _ => LayoutLighting::Night,
    };
    assert!(replay_operating_session(&report).is_err());
}

#[test]
fn study_d_extends_two_approaches_without_releasing_the_deck_or_skipping_a_stop() {
    use SignalAspect::{Red, Yellow};

    let report = session(false);
    let journal = &report.handover;
    let mut extensions = 0;
    let mut approaches = 0;
    let mut travel = 0u64;
    let mut previous = &journal.initial;
    let mut stops = Vec::new();
    for step in &journal.steps {
        let state = &step.state;
        let old = train(previous, DOWN);
        let new = train(state, DOWN);
        let signal = |id: &str| state.route_signals.iter().find(|s| s.id == id).unwrap();
        for id in [
            "ms14",
            "ms48",
            "ms18",
            "down-circuit",
            "up-lift-out",
            "down-lift-out",
        ] {
            assert_eq!(signal(id).aspects, Some(3));
        }
        for id in ["platform-up", "ms47"] {
            assert_eq!(signal(id).aspects, Some(2));
            assert_ne!(signal(id).aspect, Yellow);
        }
        assert_ne!(signal("up-lift-out").aspect, Yellow);
        if signal("down-lift-out").aspect == Yellow {
            assert_eq!(new.active_route.as_deref(), Some("down-approach"));
            assert_eq!(signal("ms48").aspect, Red);
            assert_eq!(state.railway.locks["point:t1"].locomotive, UP);
            if old.active_route.is_none() {
                travel = 0;
                approaches += 1;
            }
        }
        if old.active_route.as_deref() == Some("down-approach") {
            if state.railway.tick > previous.railway.tick {
                travel += u64::from(new.speed_mm_per_tick);
            }
            for block in ["down-north", "down-ne-liftout", "down-east"] {
                let key = format!("block:{block}");
                assert_eq!(state.railway.locks[&key].locomotive, DOWN);
            }
            if new.active_route.as_deref() == Some("passenger-via-down") {
                // The throat may clear while the set is still on the deck.
                // Measure from entry and verify no jump or loss of occupancy.
                let distance = match old.block.as_str() {
                    "down-ne-liftout" => u64::from(old.position_mm),
                    "down-east" => 882 + u64::from(old.position_mm),
                    _ => panic!("approach outside the protected section"),
                };
                assert_eq!(distance + 100, travel);
                assert!(distance <= 882 + 3065);
                assert_eq!(previous.railway.occupancy, state.railway.occupancy);
                assert_eq!(new.block, old.block);
                assert_eq!(new.position_mm, old.position_mm);
                assert_eq!(new.speed_mm_per_tick, old.speed_mm_per_tick);
                assert_eq!(signal("ms48").aspect, Yellow);
                assert_eq!(signal("ms47").aspect, Red);
                assert_eq!(state.railway.locks["point:t1"].locomotive, DOWN);
                extensions += 1;
            }
        }
        for id in [UP, DOWN] {
            let a = train(previous, id);
            let b = train(state, id);
            assert!(a.speed_mm_per_tick <= b.speed_mm_per_tick + 69);
            if a.active_route.is_some() && b.active_route.is_none() {
                assert!(a.speed_mm_per_tick <= 69);
                assert_eq!(b.speed_mm_per_tick, 0);
                stops.push((id, b.block.as_str()));
            }
        }
        previous = state;
    }
    assert_eq!((approaches, extensions), (2, 2));
    assert_eq!(stops.len(), 9);
    assert_eq!(stops.iter().filter(|(_, b)| *b == PLATFORM).count(), 4);
}

#[test]
fn study_d_rejects_false_clearances_feathers_and_missing_equipment() {
    let report = session(false);
    for id in ["ms14", "ms48", "down-lift-out"] {
        let mut changed = report.clone();
        let head = changed
            .handover
            .steps
            .iter_mut()
            .flat_map(|s| &mut s.state.route_signals)
            .find(|s| s.id == id && s.aspect == SignalAspect::Yellow)
            .unwrap();
        head.aspect = SignalAspect::Green;
        assert!(replay_operating_session(&changed).is_err());
        let mut changed = report.clone();
        let head = changed
            .handover
            .steps
            .iter_mut()
            .flat_map(|s| &mut s.state.route_signals)
            .find(|s| s.id == id && s.aspect == SignalAspect::Yellow)
            .unwrap();
        head.feather = !head.feather;
        assert!(replay_handover(&changed.handover).is_err());
    }
    let mut missing = report;
    for signal in &mut missing.handover.scenario.route_signals {
        signal.running = None;
    }
    assert!(replay_operating_session(&missing).is_err());
}

#[test]
fn service_speeds_and_berths_follow_the_scale_timetable() {
    let report = session(false);
    let mut previous = &report.handover.initial;
    assert_eq!(train(previous, DOWN).position_mm, 1202);
    assert_eq!(train(previous, UP).position_mm, 0);
    let mut stops = [0; 4];
    let mut starts = [0; 3];
    let mut maxima = [0; 3];
    for step in &report.handover.steps {
        let state = &step.state;
        for (i, (id, acceleration, braking)) in [(UP, 60, 69), (DOWN, 60, 69), ("shunter", 35, 45)]
            .into_iter()
            .enumerate()
        {
            let old = train(previous, id);
            let new = train(state, id);
            let v = new.speed_mm_per_tick;
            let prior = old.speed_mm_per_tick;
            assert!(
                v <= prior + acceleration && prior <= v + braking,
                "{id} {prior} -> {v}"
            );
            if prior == 0 && v > 0 {
                assert_eq!(v, acceleration);
                starts[i] += 1;
            }
            maxima[i] = maxima[i].max(v);
            if id == "shunter" {
                if new.active_route.as_deref() == Some("shunt-to-siding") {
                    assert!(v <= 60);
                }
                continue;
            }
            if old.active_route.is_some() && new.active_route.is_none() {
                let (index, position) = match (id, new.block.as_str()) {
                    (UP, PLATFORM) => (0, 0),
                    (DOWN, PLATFORM) => (1, 1250),
                    (UP, "up-east") => (2, 135),
                    (DOWN, "down-north") => (3, 1302 - 100),
                    _ => panic!("unexpected passenger stop"),
                };
                assert_eq!(v, 0);
                assert_eq!(new.position_mm, position);
                stops[index] += 1;
            }
        }
        previous = state;
    }
    assert_eq!(stops, [2, 2, 3, 2]);
    // Down has only 525 + 43 + 1302 - 100 = 1770 mm to staging.
    // The first five steps use 900 mm. The remaining 870 exactly fits
    // 312 + 243 + 174 + 105 + 36. One more mm/tick would overshoot.
    assert_eq!(maxima, [360, 312, 180]);
    assert_eq!(starts[0], 5);
    assert!(starts[1] >= 4);
    assert_eq!(starts[2], 4);
}

#[test]
fn reject_a_changed_stopping_point_or_impossible_restart() {
    let mut report = session(false);
    let mut altered = report.clone();
    let train = altered
        .handover
        .initial
        .railway
        .locomotives
        .iter_mut()
        .find(|t| t.id == DOWN)
        .unwrap();
    train.position_mm = 1302;
    assert!(replay_operating_session(&altered).is_err());
    let mut altered = report.clone();
    let post = altered
        .handover
        .scenario
        .route_signals
        .iter_mut()
        .find(|s| s.id == "ms47")
        .unwrap();
    post.post_distance_mm = Some(134);
    assert!(replay_operating_session(&altered).is_err());
    let start = report
        .handover
        .steps
        .iter_mut()
        .flat_map(|s| &mut s.state.railway.locomotives)
        .find(|t| t.id == UP && t.speed_mm_per_tick > 0)
        .unwrap();
    start.speed_mm_per_tick = 360;
    assert!(replay_handover(&report.handover).is_err());
}

#[test]
fn five_minute_calls_keep_every_slot_and_allow_time_for_brake_proof() {
    use model_railway_control::maryport_schedule::TimetableEdition;

    let run = session(false);
    let table = &run.operating_session;
    assert_eq!(table.edition, Some(TimetableEdition::FiveMinute));
    // Independent reviewed bookings and expected durations from the PR #72
    // working. Both Down approaches now start three ticks after the Up.
    // The first recorded Down took 33 ticks with that overlap.
    let slots = [
        ("goods-set-out", 0, 40, 39),
        ("up-open", 40, 61, 20),
        ("goods-withdraw", 41, 66, 24),
        ("down-1-in", 43, 78, 33),
        ("goods-pickup", 71, 127, 55),
        ("down-1-out", 93, 105, 11),
        ("up-1-in", 105, 125, 19),
        ("goods-return", 130, 155, 24),
        ("up-1-out", 140, 161, 20),
        ("down-2-in", 143, 178, 33),
        ("down-2-out", 193, 205, 11),
        ("up-2-in", 205, 225, 19),
        ("up-2-out", 240, 261, 20),
    ];
    assert_eq!(table.movements.len(), slots.len());
    for (m, (id, start, end, duration)) in table.movements.iter().zip(slots) {
        assert_eq!(m.id, id);
        assert_eq!((m.due_tick, m.due_arrival_tick), (start, end), "{id}");
        assert_eq!(m.departed_tick, Some(start), "{id}");
        assert_eq!(m.arrived_tick, Some(start + duration), "{id}");
        assert_eq!(m.status, MovementStatus::Completed);
        assert_eq!(m.wait_reason, None, "{id}");
    }
    let movement = |id: &str| table.movements.iter().find(|m| m.id == id).unwrap();
    for (a, b) in [
        ("up-open", "up-1-out"),
        ("up-1-out", "up-2-out"),
        ("down-1-out", "down-2-out"),
    ] {
        let interval = movement(b).departed_tick.unwrap() - movement(a).departed_tick.unwrap();
        assert_eq!(3 * interval, 300);
    }
    let state = &run.handover.steps.last().unwrap().state;
    let brake = state.brake_test.as_ref().unwrap();
    assert_eq!(brake.started_tick, 126);
    // A pass at tick 128 would expire before the booking at 130.
    let mut samples = Vec::new();
    let events = &run.handover.scenario.events;
    for (event, step) in events.iter().zip(&run.handover.steps) {
        if let HandoverEvent::SampleBrakeTest { sample_id, .. } = event {
            assert_eq!(step.outcome, Some(Outcome::Applied));
            samples.push((*sample_id, step.state.railway.tick));
        }
    }
    assert_eq!(samples, [(1, 129), (2, 130)]);
    assert_eq!(brake.passed_tick, Some(130));
    assert!(brake.withdrawn);
    assert_eq!(table.tick, 260);
    assert_eq!(state.railway.tick, 260);
    assert!(state.railway.locks.is_empty());
}
