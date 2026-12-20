use super::*;
use crate::handover::{
    HandoverState, Outcome, RouteSignalObservation, SignalAspect, replay_handover, with_session,
};
use crate::maryport_live::{
    LiveFeatures, LiveStatus, MaryportPilot, OperatingSessionReport, Plan,
    replay_operating_session, with_plan,
};
use std::{path::Path, time::Instant};

fn compare(source: Option<PlanSource<'_>>) -> OperatingSessionReport {
    let pilot = Some(MaryportPilot::Automatic);
    let features = LiveFeatures::default();
    with_plan(1, None, pilot, features, Plan::R13, source, |live| {
        live.start(false)?;
        for _ in 0..300 {
            if live.status == LiveStatus::Complete {
                break;
            }
            live.tick(Instant::now());
        }
        assert_eq!(live.status, LiveStatus::Complete);
        assert!(live.state().railway.locks.is_empty());
        Ok(live.operating_session_report().unwrap())
    })
    .unwrap()
}

#[test]
fn separate_the_effect_of_braking_from_the_down_approach_and_replay_phase_five() {
    let current = compare(None);
    let mut old = current.handover.scenario.clone();
    for head in &mut old.route_signals {
        head.running = None;
    }
    let phase_five = compare(Some(PlanSource::Replay(&old)));
    let braking = compare(Some(PlanSource::BrakingOnly));
    // Independent times recorded before this change. The old final
    // departure ran to time and the same train arrived at tick 231.
    let times = |report: &OperatingSessionReport| {
        report
            .operating_session
            .movements
            .iter()
            .filter(|m| m.locomotive != "shunter")
            .map(|m| (m.departed_tick.unwrap(), m.arrived_tick.unwrap()))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        times(&phase_five),
        [
            (34, 49),
            (49, 74),
            (89, 95),
            (95, 109),
            (124, 139),
            (139, 164),
            (179, 185),
            (186, 200),
            (216, 231),
        ]
    );
    assert!(replay_operating_session(&phase_five).unwrap() == phase_five);
    assert!(replay_handover(&braking.handover).unwrap() == braking.handover);
    assert!(times(&current)[1].1 < times(&braking)[1].1);
    assert!(times(&current)[5].1 < times(&braking)[5].1);
    assert!(current.operating_session.tick < braking.operating_session.tick);
    for report in [&braking, &current] {
        assert_eq!(report.operating_session.movements.len(), 13);
        for (a, b) in phase_five
            .operating_session
            .movements
            .iter()
            .zip(&report.operating_session.movements)
        {
            assert_eq!(a.id, b.id);
            assert_eq!(a.due_tick, b.due_tick);
            assert_eq!(a.due_arrival_tick, b.due_arrival_tick);
            if a.locomotive == "shunter" {
                assert_eq!(a, b);
            }
        }
    }
    let directory = Path::new("target/evidence");
    if directory.is_dir() {
        for (name, report) in [("phase-5", phase_five), ("braking-only", braking)] {
            let path = directory.join(format!("r13-{name}.json"));
            std::fs::write(path, serde_json::to_vec_pretty(&report).unwrap()).unwrap();
        }
    }
}

fn signal<'a>(state: &'a HandoverState, id: &str) -> &'a RouteSignalObservation {
    state.route_signals.iter().find(|s| s.id == id).unwrap()
}

fn reserve(id: &str, route: &str) -> HandoverEvent {
    HandoverEvent::ReserveRoutes {
        requests: vec![request(id, route)],
    }
}

#[test]
fn occupied_platform_holds_the_whole_down_train_clear_of_the_deck_at_red() {
    let scenario = compare(None).handover.scenario;
    with_session(&scenario, |s| {
        let approach = s.apply(&reserve(DOWN, APPROACH)).state;
        assert_eq!(
            signal(&approach, "down-lift-out").aspect,
            SignalAspect::Yellow
        );
        let locks = approach.railway.locks;
        assert_eq!(locks.len(), 3);
        let speed = HandoverEvent::AutoSpeed {
            locomotive: DOWN.into(),
            epoch: 0,
            speed_mm_per_tick: 300,
        };
        assert_eq!(s.apply(&speed).outcome, Some(Outcome::Applied));
        for _ in 0..24 {
            let attempt = s.apply(&reserve(DOWN, PASSENGER_DOWN));
            assert_eq!(
                attempt.route_decisions[0].result,
                ShuntingResult::BlockOccupied
            );
            let state = s.apply(&HandoverEvent::Tick {}).state;
            assert_eq!(signal(&state, "ms48").aspect, SignalAspect::Red);
            assert_eq!(state.railway.locks, locks);
        }
        let state = s.state();
        let train = state
            .railway
            .locomotives
            .iter()
            .find(|t| t.id == DOWN)
            .unwrap();
        assert_eq!(train.block, "down-east");
        assert_eq!(train.position_mm, 3000);
        assert_eq!(train.speed_mm_per_tick, 0);
        assert_eq!(state.railway.occupancy["down-ne-liftout"], None);
        assert_ne!(s.apply(&speed).outcome, Some(Outcome::Applied));
        Ok(())
    })
    .unwrap();
}

#[test]
fn lost_proof_cannot_authorise_entry_or_a_moving_extension() {
    use HandoverEvent::{DetectorLost, RouteSignalFeedbackLost};
    use SignalAspect::Red;

    let scenario = compare(None).handover.scenario;
    for block in ["down-ne-liftout", "down-east"] {
        with_session(&scenario, |s| {
            let entry = reserve(DOWN, APPROACH);
            let initial = s.apply(&entry).state;
            let lost = DetectorLost {
                block: block.into(),
            };
            let held = s.apply(&lost).state;
            assert_eq!(signal(&held, "down-lift-out").aspect, Red);
            assert!(signal(&held, "down-lift-out").holds_movement);
            assert_eq!(held.railway.locks, initial.railway.locks);
            let refused = s.apply(&reserve(DOWN, PASSENGER_DOWN));
            let result = refused.route_decisions[0].result;
            assert_eq!(result, ShuntingResult::DetectorHeld);
            Ok(())
        })
        .unwrap();
    }
    with_session(&scenario, |s| {
        let initial = s.apply(&reserve(DOWN, APPROACH)).state;
        let lost = RouteSignalFeedbackLost {
            signal: "ms48".into(),
        };
        s.apply(&lost);
        let refused = s.apply(&reserve(DOWN, PASSENGER_DOWN));
        assert_eq!(
            refused.route_decisions[0].result,
            ShuntingResult::SignalHeld
        );
        assert_eq!(refused.state.railway.locks, initial.railway.locks);
        Ok(())
    })
    .unwrap();

    // Make the station available. Loss of the home on the full route
    // must protect the earlier entry as well as the turnout.
    let mut free = scenario;
    for t in &mut free.locomotives {
        if t.id == PASSENGER {
            t.start_block = "up-west".into();
        }
    }
    with_session(&free, |s| {
        let full = s.apply(&reserve(DOWN, PASSENGER_DOWN)).state;
        assert_eq!(signal(&full, "down-lift-out").aspect, SignalAspect::Green);
        assert_eq!(signal(&full, "ms48").aspect, SignalAspect::Yellow);
        let lost = RouteSignalFeedbackLost {
            signal: "ms48".into(),
        };
        let failed = s.apply(&lost).state;
        for id in ["ms48", "down-lift-out"] {
            assert_eq!(signal(&failed, id).aspect, Red);
            assert!(signal(&failed, id).holds_movement);
        }
        assert_eq!(failed.railway.locks, full.railway.locks);
        Ok(())
    })
    .unwrap();
}

#[test]
fn through_freight_proves_the_opposite_feather_selection_on_both_roads() {
    use SignalAspect::{Red, Yellow};

    // Independent virtual workings. Substitute freight sets in the two
    // staging berths. Never send a booked passenger to a through road.
    let mut plan = compare(None).handover.scenario;
    plan.handover.routes.retain(|r| r.id != APPROACH);
    for (old, freight, path, home, starter, exit) in [
        (
            DOWN,
            "down-goods",
            PASSENGER_DOWN,
            "ms48",
            "down-circuit",
            "down-west",
        ),
        (
            PASSENGER,
            "up-goods",
            "passenger-via-up",
            "ms14",
            "ms18",
            "up-west",
        ),
    ] {
        let trains = &mut plan.locomotives;
        let train = trains.iter_mut().find(|t| t.id == old).unwrap();
        train.id = freight.into();
        if old == PASSENGER {
            train.start_block = "up-east".into();
        }
        for entry in &mut plan.roster {
            if entry.locomotive == old {
                entry.locomotive = freight.into();
            }
        }
        for head in &mut plan.route_signals {
            if head.locomotive == old {
                head.locomotive = freight.into();
            }
            if head.route == path {
                head.route = freight.into();
            }
            if head.id == home && old == PASSENGER {
                head.protected_block = exit.into();
            }
        }
        let routes = &mut plan.handover.routes;
        let route = routes.iter_mut().find(|r| r.id == path).unwrap();
        route.id = freight.into();
        route.blocks.truncate(if old == DOWN { 4 } else { 3 });
        route.blocks.push(exit.into());
        assert!(plan.route_signals.iter().any(|h| h.id == starter));
    }
    for t in &mut plan.locomotives {
        if t.id == "shunter" {
            t.start_block = "headshunt".into();
        }
    }
    study_d(&mut plan).unwrap();
    with_session(&plan, |s| {
        for (id, home, starter, block, onward, feather) in [
            (
                "down-goods",
                "ms48",
                "down-circuit",
                "down-west",
                "down-through",
                true,
            ),
            ("up-goods", "ms14", "ms18", "up-west", "up-through", false),
        ] {
            let arrival = s.apply(&reserve(id, id)).state;
            let head = signal(&arrival, home);
            assert_eq!(head.aspect, Yellow);
            assert_eq!(head.feather, feather);
            assert_eq!(signal(&arrival, starter).aspect, Red);
            assert!(!arrival.railway.locks.contains_key("block:down-platform"));
            let speed = HandoverEvent::AutoSpeed {
                locomotive: id.into(),
                epoch: 0,
                speed_mm_per_tick: 300,
            };
            assert_eq!(s.apply(&speed).outcome, Some(Outcome::Applied));
            for _ in 0..40 {
                s.apply(&HandoverEvent::Tick {});
            }
            let state = s.state();
            assert_eq!(state.railway.occupancy[block].as_deref(), Some(id));
            assert_eq!(signal(&state, home).aspect, Red);
            assert!(!signal(&state, home).feather);
            let departure = s.apply(&reserve(id, onward)).state;
            assert_eq!(signal(&departure, starter).aspect, Yellow);
            assert_eq!(s.apply(&speed).outcome, Some(Outcome::Applied));
            for _ in 0..30 {
                s.apply(&HandoverEvent::Tick {});
            }
            assert!(s.state().railway.locks.is_empty());
        }
        Ok(())
    })
    .unwrap();
}
