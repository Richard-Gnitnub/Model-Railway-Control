use super::*;
use crate::handover::{
    HandoverState, Outcome, RouteSignalObservation, SignalAspect, replay_handover, with_session,
};
use crate::maryport_live::{
    LiveFeatures, LiveStatus, MaryportPilot, OperatingSessionReport, Plan,
    replay_operating_session, with_plan,
};
use std::{path::Path, time::Instant};

mod detector_latency;
mod running_times;
mod stopping_accuracy;

pub(super) fn compare(source: Option<PlanSource<'_>>) -> OperatingSessionReport {
    let pilot = Some(MaryportPilot::Automatic);
    let features = LiveFeatures::default();
    with_plan(1, None, pilot, features, Plan::R13, source, |live| {
        live.start(false)?;
        for _ in 0..400 {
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
    let current = compare(Some(PlanSource::StudyD));
    let mut old = current.handover.scenario.clone();
    for head in &mut old.route_signals {
        head.running = None;
    }
    let phase_five = compare(Some(PlanSource::Replay(&old, None)));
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
        for (name, report) in [
            ("phase-5", phase_five),
            ("braking-only", braking),
            ("study-d", current),
        ] {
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
        assert_eq!(train.position_mm, 3065);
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
    let mut plan = compare(Some(PlanSource::StudyD)).handover.scenario;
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

#[test]
fn keep_the_original_study_d_routes_and_times_as_a_replay_control() {
    let old = compare(Some(PlanSource::StudyD));
    let trial = compare(Some(PlanSource::StoppingTrial));
    assert!(replay_operating_session(&old).unwrap() == old);
    assert_eq!(old.operating_session.movements.len(), 13);
    assert_eq!(trial.operating_session.movements.len(), 13);
    let times = [
        (0, 34),
        (34, 51),
        (36, 56),
        (42, 69),
        (61, 114),
        (84, 92),
        (92, 107),
        (117, 137),
        (122, 139),
        (137, 164),
        (179, 187),
        (187, 202),
        (217, 234),
    ];
    for ((a, b), (start, end)) in old
        .operating_session
        .movements
        .iter()
        .zip(&trial.operating_session.movements)
        .zip(times)
    {
        assert_eq!((a.departed_tick, a.arrived_tick), (Some(start), Some(end)));
        assert_eq!(a.id, b.id);
        assert_eq!(a.locomotive, b.locomotive);
        assert_eq!(a.due_tick, b.due_tick);
        assert_eq!(a.due_arrival_tick, b.due_arrival_tick);
    }
    let mut extensions = Vec::new();
    for pair in old.handover.steps.windows(2) {
        let down = |i: usize| {
            pair[i]
                .state
                .railway
                .locomotives
                .iter()
                .find(|t| t.id == DOWN)
                .unwrap()
        };
        let (a, b) = (down(0), down(1));
        if a.active_route.as_deref() == Some(APPROACH)
            && b.active_route.as_deref() == Some(PASSENGER_DOWN)
        {
            assert_eq!(a.speed_mm_per_tick, 300);
            assert_eq!(a.speed_mm_per_tick, b.speed_mm_per_tick);
            assert_eq!(a.position_mm, b.position_mm);
            extensions.push((pair[0].state.railway.tick, a.block.as_str(), a.position_mm));
        }
    }
    assert_eq!(
        extensions,
        [(51, "down-east", 1818), (139, "down-ne-liftout", 600)]
    );
}

#[test]
fn extend_during_braking_or_after_standstill_without_skipping_the_call() {
    let mut free = compare(None).handover.scenario;
    free.locomotives
        .iter_mut()
        .find(|t| t.id == PASSENGER)
        .unwrap()
        .start_block = "up-west".into();
    for stopped in [false, true] {
        with_session(&free, |s| {
            let speed = HandoverEvent::AutoSpeed {
                locomotive: DOWN.into(),
                epoch: 0,
                speed_mm_per_tick: 300,
            };
            let initial = s.apply(&reserve(DOWN, APPROACH)).state;
            assert_eq!(s.apply(&speed).outcome, Some(Outcome::Applied));
            let down = |state: &HandoverState| {
                state
                    .railway
                    .locomotives
                    .iter()
                    .find(|t| t.id == DOWN)
                    .unwrap()
                    .clone()
            };
            let mut state = initial;
            for _ in 0..24 {
                state = s.apply(&HandoverEvent::Tick {}).state;
                let t = down(&state);
                if t.block == "down-east"
                    && t.speed_mm_per_tick < 300
                    && (t.speed_mm_per_tick == 0) == stopped
                {
                    break;
                }
            }
            let before = down(&state);
            assert_eq!(before.block, "down-east");
            assert!(before.position_mm <= 3065);
            assert!(before.speed_mm_per_tick < 300);
            assert_eq!(before.speed_mm_per_tick == 0, stopped);
            assert_eq!(signal(&state, "ms48").aspect, SignalAspect::Red);
            let granted = s.apply(&reserve(DOWN, PASSENGER_DOWN)).state;
            assert_eq!(signal(&granted, "ms48").aspect, SignalAspect::Yellow);
            assert_eq!(state.railway.occupancy, granted.railway.occupancy);
            for key in state.railway.locks.keys() {
                assert_eq!(granted.railway.locks[key].locomotive, DOWN);
            }
            assert_eq!(down(&granted).position_mm, before.position_mm);
            assert_eq!(down(&granted).speed_mm_per_tick, before.speed_mm_per_tick);
            assert_eq!(s.apply(&speed).outcome, Some(Outcome::Applied));
            state = s.apply(&HandoverEvent::Tick {}).state;
            assert_eq!(
                down(&state).speed_mm_per_tick,
                (before.speed_mm_per_tick + 60).min(300)
            );
            for _ in 0..30 {
                state = s.apply(&HandoverEvent::Tick {}).state;
            }
            assert_eq!(signal(&state, "ms47").aspect, SignalAspect::Red);
            let arrival = down(&state);
            assert_eq!(arrival.block, "down-platform");
            assert_eq!(arrival.position_mm, 1250);
            assert_eq!(arrival.speed_mm_per_tick, 0);
            assert!(state.railway.locks.is_empty());
            Ok(())
        })
        .unwrap();
    }
}

#[test]
fn losing_starter_proof_before_or_after_passage_protects_the_turnout() {
    use crate::handover::simulate_handover;
    let journal = compare(None).handover;
    for (id, train, block, turnout) in [
        ("platform-up", PASSENGER, "down-platform-south", "t1"),
        ("ms47", DOWN, "down-platform-north", "t2"),
    ] {
        // Distance from the berth after one and two powered ticks.
        for (distance, expected) in [(60, 60), (180, 231)] {
            let coordinate = |t: &crate::shunting::ShuntingObservation| {
                if train == PASSENGER {
                    525 - t.position_mm
                } else {
                    t.position_mm
                }
            };
            let moment = journal
                .steps
                .iter()
                .find(|step| {
                    step.state
                        .railway
                        .locomotives
                        .iter()
                        .any(|t| t.id == train && t.block == block && coordinate(t) == distance)
                })
                .unwrap();
            let mut scenario = journal.scenario.clone();
            scenario.events.truncate(moment.sequence);
            scenario
                .events
                .push(HandoverEvent::RouteSignalFeedbackLost { signal: id.into() });
            scenario
                .events
                .extend([HandoverEvent::Tick {}, HandoverEvent::Tick {}]);
            let result = simulate_handover(scenario).unwrap();
            let state = &result.steps.last().unwrap().state;
            let t = state
                .railway
                .locomotives
                .iter()
                .find(|t| t.id == train)
                .unwrap();
            assert_eq!(t.block, block);
            assert_eq!(coordinate(t), expected);
            assert_eq!(t.speed_mm_per_tick, 0);
            assert_eq!(signal(state, id).aspect, SignalAspect::Red);
            assert!(signal(state, id).holds_movement);
            assert_eq!(
                state.railway.locks[&format!("point:{turnout}")].locomotive,
                train
            );
            assert!(replay_handover(&result).unwrap() == result);
        }
    }
}

#[test]
fn replay_the_stopping_trial_and_compare_the_same_thirteen_routes() {
    let baseline = compare(Some(PlanSource::StoppingTrial));
    let current = compare(None);
    assert_eq!(baseline.operating_session.edition, None);
    assert_eq!(
        current.operating_session.edition,
        Some(TimetableEdition::FiveMinute)
    );
    assert!(replay_operating_session(&baseline).unwrap() == baseline);
    assert!(replay_operating_session(&current).unwrap() == current);
    // The tested PR #72 journal fixes the original grant and completion
    // times. Only the bookings change. Geometry, proof and speed limits stay.
    let original = [
        (0, 39),
        (39, 59),
        (40, 64),
        (42, 75),
        (69, 124),
        (90, 101),
        (101, 120),
        (126, 150),
        (135, 155),
        (137, 172),
        (187, 198),
        (198, 217),
        (232, 252),
    ];
    let old = &baseline.operating_session.movements;
    let new = &current.operating_session.movements;
    assert_eq!(old.len(), original.len());
    assert_eq!(new.len(), original.len());
    assert_eq!(baseline.handover.initial, current.handover.initial);
    let mut plan = baseline.handover.scenario.clone();
    plan.events.clear();
    let mut revised = current.handover.scenario.clone();
    revised.events.clear();
    assert_eq!(plan, revised);
    for ((a, b), (start, end)) in old.iter().zip(new).zip(original) {
        assert_eq!((a.departed_tick, a.arrived_tick), (Some(start), Some(end)));
        assert_eq!(a.id, b.id);
        assert_eq!(a.locomotive, b.locomotive);
        assert_eq!(a.route, b.route);
        assert_eq!(b.departed_tick, Some(b.due_tick));
        assert!(b.arrived_tick.unwrap() <= b.due_arrival_tick);
    }
    let opening = old.iter().find(|m| m.id == "up-open").unwrap();
    assert_eq!(opening.departed_tick.unwrap() - opening.due_tick, 14);
    assert_eq!(opening.wait_reason.as_deref(), Some("Route conflict"));
    let directory = Path::new("target/evidence");
    if directory.is_dir() {
        let path = directory.join("r13-pr72.json");
        std::fs::write(path, serde_json::to_vec_pretty(&baseline).unwrap()).unwrap();
    }
}

#[test]
fn reject_relabelled_journals_and_substituted_allowances() {
    let mut current = compare(None);
    let mut previous = compare(Some(PlanSource::StoppingTrial));
    std::mem::swap(
        &mut current.operating_session.edition,
        &mut previous.operating_session.edition,
    );
    assert!(replay_operating_session(&current).is_err());
    assert!(replay_operating_session(&previous).is_err());
    current.operating_session.edition = Some(TimetableEdition::FiveMinute);
    // Even an internally plausible earlier arrival cannot rewrite a booking.
    current.operating_session.movements[0].due_arrival_tick = 39;
    assert!(replay_operating_session(&current).is_err());
    let mut older = compare(Some(PlanSource::StudyD));
    older.operating_session.edition = Some(TimetableEdition::FiveMinute);
    assert!(replay_operating_session(&older).is_err());
}
