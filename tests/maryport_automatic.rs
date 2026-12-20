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
        for _ in 0..300 {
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
    assert!(opening.departed_tick.unwrap() > opening.due_tick);
    assert_eq!(opening.wait_reason.as_deref(), Some("Route conflict"));
    let last = moves.iter().find(|m| m.id == "up-2-out").unwrap();
    assert_eq!(last.departed_tick, Some(last.due_tick));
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
            let crossed = if id == "ms48" {
                a.position_mm <= 3200 && b.position_mm > 3200
            } else {
                a.block != b.block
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
                    assert_eq!(old.aspect, SignalAspect::Green);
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
