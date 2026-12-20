//! A due time never releases a point. Lose time through actual braking and
//! acceleration, then follow the delayed movements through the interlocking.

use std::time::Instant;

use model_railway_control::{
    handover::{EmergencyStopState, HandoverState, Outcome, SignalAspect, replay_handover},
    maryport_live::{
        CabRequest, LiveFeatures, LiveStatus, MaryportPilot, OperatingSessionReport,
        replay_operating_session, with_maryport_plan,
    },
    maryport_schedule::OperatingMovementSnapshot,
    shunting::ShuntingResult,
    timetable::MovementStatus,
};

fn working<'a>(run: &'a OperatingSessionReport, id: &str) -> &'a OperatingMovementSnapshot {
    let moves = &run.operating_session.movements;
    moves.iter().find(|m| m.id == id).unwrap()
}

// Use the last observation at the tick, after the dispatcher has tried
// every due booking, including a possible extension at MS48.
fn at(run: &OperatingSessionReport, tick: u64) -> &HandoverState {
    let steps = &run.handover.steps;
    let sample = steps.iter().rfind(|s| s.state.railway.tick == tick);
    &sample.unwrap().state
}

fn aspect(state: &HandoverState, id: &str) -> SignalAspect {
    let signals = &state.route_signals;
    signals.iter().find(|s| s.id == id).unwrap().aspect
}

fn stop_and_resume(stops: &[u64]) -> OperatingSessionReport {
    let pilot = Some(MaryportPilot::Automatic);
    let features = LiveFeatures::default();
    let report = with_maryport_plan(1, None, pilot, features, true, |live| {
        let now = Instant::now();
        let start = CabRequest::Start {
            run_id: 1,
            client: "cab".into(),
        };
        assert_eq!(live.command(start, now)?, Outcome::Applied);
        for &tick in stops {
            for _ in live.snapshot().state.railway.tick..tick {
                live.tick(now);
            }
            let before = live.snapshot().state;
            assert_eq!(before.railway.tick, tick);
            let moving = &before.railway.locomotives;
            assert!(moving.iter().any(|t| t.speed_mm_per_tick > 0));
            let stop = CabRequest::EmergencyStop {
                run_id: 1,
                client: "cab".into(),
            };
            assert_eq!(live.command(stop, now)?, Outcome::Applied);
            for _ in 0..8 {
                live.tick(now);
            }
            let held = live.snapshot().state;
            let verified = EmergencyStopState::StandstillVerified;
            assert_eq!(held.emergency_stop, Some(verified));
            assert_eq!(held.railway.locks, before.railway.locks);
            assert!(held.railway.tick > tick);
            for t in &held.railway.locomotives {
                assert_eq!(t.speed_mm_per_tick, 0);
            }
            for s in &held.route_signals {
                assert_eq!(s.aspect, SignalAspect::Red);
            }
            // The railway clock freezes at confirmed standstill.
            live.tick(now);
            assert_eq!(live.snapshot().state, held);
            let reset = CabRequest::ResetEmergencyStop {
                run_id: 1,
                client: "cab".into(),
                stop_id: held.emergency_stop_id.unwrap(),
            };
            assert_eq!(live.command(reset, now)?, Outcome::Applied);
        }
        for _ in 0..350 {
            live.tick(now);
            if live.snapshot().status == LiveStatus::Complete {
                break;
            }
        }
        let end = live.snapshot();
        assert_eq!(end.status, LiveStatus::Complete);
        assert!(end.state.railway.locks.is_empty());
        let brake = end.state.brake_test.unwrap();
        assert!(brake.withdrawn && brake.passed_tick.unwrap() >= brake.started_tick + 2);
        Ok(live.operating_session_report().unwrap())
    })
    .unwrap();

    assert_eq!(report.operating_session.movements.len(), 13);
    for m in &report.operating_session.movements {
        assert_eq!(m.status, MovementStatus::Completed);
        assert!(m.departed_tick.unwrap() >= m.due_tick);
    }
    for call in ["down-1", "up-1", "down-2", "up-2"] {
        let inbound = working(&report, &format!("{call}-in"));
        let arrival = inbound.arrived_tick.unwrap();
        let departure = working(&report, &format!("{call}-out"));
        assert!(departure.departed_tick.unwrap() >= arrival + 15);
    }
    assert!(replay_operating_session(&report).unwrap() == report);
    report
}

#[test]
fn late_shunt_retains_xo3_and_the_down_approach_stops_at_ms48() {
    // One stop can still allow an Up grant when the Down is due.
    // Interrupt twice at cruising speed to require separate authorities.
    let run = stop_and_resume(&[10, 22]);
    let release = working(&run, "goods-set-out").arrived_tick.unwrap();
    let up = working(&run, "up-open");
    assert!(run.xo3_observation.is_none());
    assert_eq!(up.due_tick, 40);
    assert!(release > 43);
    assert_eq!(up.departed_tick, Some(release));
    assert_eq!(up.wait_reason.as_deref(), Some("Route conflict"));
    for tick in 40..release {
        let state = at(&run, tick);
        for key in [
            "block:up-east",
            "block:xo3-lead",
            "block:goods-siding",
            "point:xo3-main",
            "point:xo3-yard",
        ] {
            assert_eq!(state.railway.locks[key].locomotive, "shunter");
        }
        assert_eq!(aspect(state, "platform-up"), SignalAspect::Red);
    }
    assert_eq!(
        aspect(at(&run, release), "platform-up"),
        SignalAspect::Green
    );

    // Down 1 has its own protected approach and can leave on time.
    let down = working(&run, "down-1-in");
    assert_eq!(down.departed_tick, Some(43));
    assert_eq!(aspect(at(&run, 43), "down-lift-out"), SignalAspect::Yellow);
    let clear = up.arrived_tick.unwrap();
    let waiting = at(&run, clear - 1);
    assert_eq!(aspect(waiting, "ms48"), SignalAspect::Red);
    assert_eq!(waiting.railway.locks["point:t1"].locomotive, "passenger");
    let trains = &waiting.railway.locomotives;
    let t = trains.iter().find(|t| t.id == "passenger-down").unwrap();
    assert_eq!(t.active_route.as_deref(), Some("down-approach"));
    assert_eq!(t.block, "down-east");
    assert_eq!(t.position_mm, 3200 - 135);
    assert_eq!(t.speed_mm_per_tick, 0);
    assert_eq!(waiting.railway.occupancy["down-ne-liftout"], None);
    assert_eq!(aspect(at(&run, clear), "ms48"), SignalAspect::Yellow);

    // The late set-out also pushes coupling past the brake test window.
    // Neither the booking nor the missed sample can authorise the return.
    let coupled = working(&run, "goods-pickup").arrived_tick.unwrap();
    let back = working(&run, "goods-return");
    assert!(coupled + 2 > back.due_tick);
    assert_eq!(back.departed_tick, Some(coupled + 2));
    let brake = at(&run, coupled + 2).brake_test.as_ref().unwrap();
    assert_eq!(brake.started_tick, coupled);
    assert_eq!(brake.passed_tick, Some(coupled + 2));
    assert!(brake.withdrawn);
}

#[test]
fn late_down_release_holds_the_up_entry_and_preserves_dwell() {
    // Three powered ticks after MS47's route was granted, T2 remains locked.
    let run = stop_and_resume(&[96]);
    let release = working(&run, "down-1-out").arrived_tick.unwrap();
    let up = working(&run, "up-1-in");
    assert_eq!(up.due_tick, 105);
    assert!(release > up.due_tick);
    assert_eq!(up.departed_tick, Some(release));
    assert_eq!(up.wait_reason.as_deref(), Some("Route conflict"));
    for tick in 105..release {
        let state = at(&run, tick);
        let locks = &state.railway.locks;
        for key in ["point:t2", "block:down-platform"] {
            assert_eq!(locks[key].locomotive, "passenger-down");
        }
        assert_eq!(aspect(state, "up-lift-out"), SignalAspect::Red);
        assert_eq!(state.railway.occupancy["up-ne-liftout"], None);
    }
    assert_eq!(
        aspect(at(&run, release), "up-lift-out"),
        SignalAspect::Green
    );
    let arrival = up.arrived_tick.unwrap();
    assert!(arrival > 125);
    let dep = working(&run, "up-1-out");
    assert_eq!(dep.due_tick, 140);
    assert_eq!(dep.departed_tick, Some(arrival + 15));
}

#[test]
fn reject_invented_up_clearance_during_the_conflict() {
    let mut run = stop_and_resume(&[10]);
    let steps = &mut run.handover.steps;
    let decisions = steps.iter_mut().flat_map(|s| &mut s.route_decisions);
    let conflict = decisions
        .filter(|d| d.route.as_deref() == Some("platform-to-up-east"))
        .find(|d| d.result == ShuntingResult::RouteConflict)
        .unwrap();
    conflict.result = ShuntingResult::Granted;
    assert!(replay_handover(&run.handover).is_err());
    assert!(replay_operating_session(&run).is_err());
}
