use super::*;
use crate::handover::{EmergencyStopState, HandoverStep, simulate_handover};
use crate::maryport_live::{PlanSource, automatic::tests::compare, replay_operating_session};
use crate::shunting::TrainSeparationObservation;

#[test]
fn trace_xo3_without_releasing_the_shunt() {
    // Study D's recorded operating times and the 180 + 80 mm consist.
    let mut old = compare(Some(PlanSource::StudyD));
    assert!(old.xo3_observation.is_none());
    let baseline = observe(&old.handover, &old.operating_session).unwrap();
    assert_eq!(
        baseline,
        Xo3Observation {
            lead_occupied_tick: 18,
            up_east_clear_tick: 20,
            siding_entered_tick: 22,
            rear_inside_tick: 23,
            shunt_stop_tick: None,
            booked_tick: 25,
            rear_at_booking_mm: 455,
            main_at_booking: PointPosition::Reverse,
            yard_at_booking: PointPosition::Reverse,
            actual_grant_tick: 34,
            actual_delay_ticks: 9,
            potential_saving_ticks: 9,
        }
    );
    // Book the Up at tick 22 instead. Run the same request through the
    // interlocking while the rear still occupies the lead. That first tick
    // of delay cannot be saved even with instantaneous point proof.
    let up = old
        .operating_session
        .movements
        .iter_mut()
        .find(|m| m.id == "up-open")
        .unwrap();
    up.due_tick = 22;
    let first = sample(&mut old.handover, 25, true).sequence;
    let request = old.handover.scenario.events[first - 1].clone();
    for tick in (22..25).rev() {
        let after = sample(&mut old.handover, tick, false).sequence;
        old.handover.scenario.events.insert(after, request.clone());
    }
    let early = simulate_handover(old.handover.scenario).unwrap();
    let trace = observe(&early, &old.operating_session).unwrap();
    assert_eq!(trace.rear_at_booking_mm, -85);
    assert_eq!(trace.actual_delay_ticks, 12);
    assert_eq!(trace.potential_saving_ticks, 11);

    // The first five steps now cover 35 + 70 + 105 + 140 + 175 mm.
    // The rear at booking has travelled 525 + 20 * 180 past the origin.
    let run = compare(Some(PlanSource::StoppingTrial));
    let trace = run.xo3_observation.unwrap();
    assert_eq!(trace.shunt_stop_tick, None);
    assert_eq!(trace.lead_occupied_tick, 21);
    assert_eq!(trace.up_east_clear_tick, 22);
    assert_eq!(trace.siding_entered_tick, 24);
    assert_eq!(trace.rear_inside_tick, 25);
    assert_eq!(trace.rear_at_booking_mm, 525 + 20 * 180 - 3486 - 559);
    assert_eq!(trace.actual_grant_tick, 39);
    assert_eq!(trace.actual_delay_ticks, 14);
    assert_eq!(trace.potential_saving_ticks, 14);
    let mut refused = 0;
    for step in &run.handover.steps {
        let r = &step.state.railway;
        if r.tick >= trace.actual_grant_tick {
            break;
        }
        if r.tick >= trace.booked_tick {
            assert_eq!(r.locks.len(), 5);
            assert!(r.locks.values().all(|lock| lock.locomotive == SHUNTER));
            for decision in &step.route_decisions {
                assert_eq!(decision.result, ShuntingResult::RouteConflict);
                refused += 1;
            }
        }
    }
    assert_eq!(refused, 14);
}

fn sample(report: &mut HandoverReport, tick: u64, decision: bool) -> &mut HandoverStep {
    report
        .steps
        .iter_mut()
        .find(|s| s.state.railway.tick == tick && s.route_decisions.is_empty() != decision)
        .unwrap()
}

#[test]
fn trace_on_time_up_only_after_the_complete_set_out() {
    let mut run = compare(None);
    let trace = run.xo3_observation.as_ref().unwrap();
    assert_eq!(
        *trace,
        Xo3Observation {
            lead_occupied_tick: 21,
            up_east_clear_tick: 22,
            siding_entered_tick: 24,
            rear_inside_tick: 25,
            shunt_stop_tick: Some(39),
            booked_tick: 40,
            rear_at_booking_mm: 2280 - 180 - 80,
            main_at_booking: PointPosition::Reverse,
            yard_at_booking: PointPosition::Reverse,
            actual_grant_tick: 40,
            actual_delay_ticks: 0,
            potential_saving_ticks: 0,
        }
    );
    let journal = &mut run.handover;
    for tick in 25..=38 {
        let r = &sample(journal, tick, false).state.railway;
        assert_eq!(r.locks.len(), 5);
        assert!(r.locks.values().all(|lock| lock.locomotive == SHUNTER));
    }
    for tick in [39, 40] {
        let r = &sample(journal, tick, false).state.railway;
        assert!(r.locks.is_empty());
        assert_eq!(r.points[MAIN], PointPosition::Reverse);
        assert_eq!(r.occupancy[GOODS_SIDING].as_deref(), Some(SHUNTER));
    }
    let granted = &sample(journal, 40, true).state.railway;
    assert_eq!(granted.locks["point:xo3-main"].locomotive, PASSENGER);
    assert_eq!(granted.points[MAIN], PointPosition::Normal);
    assert_eq!(granted.points[YARD], PointPosition::Reverse);
    assert!(replay_operating_session(&run).unwrap() == run);
    run.xo3_observation.as_mut().unwrap().shunt_stop_tick = Some(25);
    assert!(replay_operating_session(&run).is_err());
}

#[test]
fn reject_unproved_stop_or_grant_on_the_five_minute_working() {
    let run = compare(None);
    for claimed_stop in [38, 40, 41] {
        let mut timetable = run.operating_session.clone();
        let moves = &mut timetable.movements;
        let set_out = moves.iter_mut().find(|m| m.id == "goods-set-out");
        set_out.unwrap().arrived_tick = Some(claimed_stop);
        assert!(observe(&run.handover, &timetable).is_none());
    }
    let reject = |damage: fn(&mut HandoverReport)| {
        let mut journal = run.handover.clone();
        damage(&mut journal);
        assert_eq!(observe(&journal, &run.operating_session), None);
    };
    reject(|h| {
        // The set reached the buffer end but was still moving.
        let r = &mut sample(h, 38, false).state.railway;
        r.locks.remove("point:xo3-main");
    });
    reject(|h| {
        let s = &mut sample(h, 39, false).state;
        s.railway.locomotives[0].speed_mm_per_tick = 13;
    });
    reject(|h| {
        let leases = &mut sample(h, 39, false).state.leases;
        leases.get_mut(SHUNTER).unwrap().requested_speed_mm_per_tick = 1;
    });
    reject(|h| {
        let s = &mut sample(h, 39, false).state;
        s.railway.locomotives[0].active_route = Some(UP_TO_SIDING.into());
    });
    reject(|h| {
        let old = sample(h, 38, false).state.railway.locks.clone();
        sample(h, 39, false).state.railway.locks = old;
    });
    reject(|h| {
        let s = &mut sample(h, 39, false).state;
        s.railway.locomotives[0].block = LEAD.into();
    });
    reject(|h| {
        let s = &mut sample(h, 39, false).state;
        s.railway.locomotives[0].position_mm = 80;
    });
    reject(|h| {
        let s = &mut sample(h, 40, false).state;
        s.railway.wagon.as_mut().unwrap().id = "another-wagon".into();
    });
    reject(|h| {
        let s = &mut sample(h, 40, false).state;
        s.railway.points.insert(MAIN.into(), PointPosition::Normal);
    });
    reject(|h| {
        let s = &mut sample(h, 40, true).state;
        s.railway.locks.remove("block:up-east");
    });
    reject(|h| {
        let s = &mut sample(h, 40, true).state;
        let lock = s.railway.locks.get_mut("block:up-east").unwrap();
        lock.locomotive = SHUNTER.into();
    });
    reject(|h| {
        let s = &mut sample(h, 40, true).state;
        let lock = s.railway.locks.get_mut("point:xo3-main").unwrap();
        lock.route = UP_TO_SIDING.into();
    });
    reject(|h| {
        let signals = &mut sample(h, 40, true).state.route_signals;
        let starter = signals.iter_mut().find(|s| s.route == EXIT).unwrap();
        let main = starter.points.iter_mut().find(|p| p.id == MAIN).unwrap();
        main.observed = None;
    });
    reject(|h| {
        let signals = &mut sample(h, 40, true).state.route_signals;
        let starter = signals.iter_mut().find(|s| s.route == EXIT).unwrap();
        let main = starter.points.iter_mut().find(|p| p.id == MAIN).unwrap();
        main.commanded = PointPosition::Reverse;
    });
}

#[test]
fn omit_xo3_estimates_when_evidence_is_incomplete() {
    let run = compare(Some(PlanSource::StudyD));
    let reject = |damage: fn(&mut HandoverReport)| {
        let mut journal = run.handover.clone();
        damage(&mut journal);
        assert_eq!(observe(&journal, &run.operating_session), None);
    };
    reject(|h| {
        // The front has entered the siding, but the last 85 mm still occupy XO3.
        let r = &mut sample(h, 22, false).state.railway;
        r.occupancy.insert(LEAD.into(), None);
    });
    reject(|h| {
        let r = &mut sample(h, 22, false).state.railway;
        r.occupancy.insert(GOODS_SIDING.into(), None);
    });
    reject(|h| {
        let r = &mut sample(h, 22, false).state.railway;
        r.locomotives[0].facing = BlockEnd::B;
    });
    reject(|h| {
        let s = &mut sample(h, 23, false).state;
        s.railway.locks.remove("point:xo3-main");
    });
    reject(|h| {
        let s = &mut sample(h, 25, true).state;
        s.railway.locks.get_mut("point:xo3-yard").unwrap().route = EXIT.into();
    });
    reject(|h| {
        let s = &mut sample(h, 25, false).state;
        s.railway.wagon.as_mut().unwrap().attached_to = None;
    });
    reject(|h| {
        let r = &mut sample(h, 25, false).state.railway;
        r.train_separation = Some(TrainSeparationObservation {
            locomotive: SHUNTER.into(),
            block: GOODS_SIDING.into(),
            route: UP_TO_SIDING.into(),
        });
    });
    reject(|h| {
        sample(h, 25, false).state.emergency_stop = Some(EmergencyStopState::Stopping);
    });
    reject(|h| {
        let r = &mut sample(h, 25, false).state.railway;
        r.points.insert(YARD.into(), PointPosition::Normal);
    });
    reject(|h| {
        let s = &mut sample(h, 25, false).state;
        let signal = s.route_signals.iter_mut().find(|s| s.route == UP_TO_SIDING);
        signal.unwrap().points[0].observed = None;
    });
    reject(|h| {
        let s = &mut sample(h, 25, false).state;
        let signal = s.route_signals.iter_mut().find(|s| s.route == UP_TO_SIDING);
        let points = &mut signal.unwrap().points;
        points.push(points[0].clone());
    });
    reject(|h| {
        let s = &mut sample(h, 26, true).state;
        let signal = s.route_signals.iter_mut().find(|s| s.route == EXIT);
        signal.unwrap().clear_sample_tick = Some(25);
    });
    reject(|h| {
        sample(h, 26, true).route_decisions[0].result = ShuntingResult::SignalHeld;
    });
    reject(|h| {
        let r = &mut sample(h, 26, false).state.railway;
        r.locomotives[0].position_mm += 200;
    });
    reject(|h| {
        sample(h, 26, false).state.railway.tick = 27;
    });
    reject(|h| {
        sample(h, 26, false).sequence -= 1;
    });
    reject(|h| {
        sample(h, 28, true).route_decisions.clear();
    });
    reject(|h| {
        sample(h, 34, true).route_decisions[0].result = ShuntingResult::RouteConflict;
    });
    reject(|h| {
        h.steps.retain(|s| s.state.railway.tick < 34);
    });
}

#[test]
fn replay_rejects_an_invented_xo3_saving() {
    for source in [Some(PlanSource::StoppingTrial), None] {
        let mut run = compare(source);
        let expected = run.xo3_observation.take().unwrap();
        assert!(replay_operating_session(&run).is_err());
        run.xo3_observation = Some(expected.clone());
        let replayed = replay_operating_session(&run).unwrap();
        assert_eq!(replayed.xo3_observation.as_ref(), Some(&expected));
        let observation = run.xo3_observation.as_mut().unwrap();
        observation.potential_saving_ticks += 1;
        assert!(replay_operating_session(&run).is_err());
    }
}
