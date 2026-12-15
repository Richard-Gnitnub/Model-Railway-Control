use std::collections::BTreeSet;
use std::io::Write;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use model_railway_control::{
    handover::{
        HandoverEvent, HandoverScenario, HandoverState, Outcome, RouteSignalConfig,
        RouteSignalObservation, RouteSignalProof, SignalAspect, replay_handover, simulate_handover,
    },
    maryport_live::{
        CabRequest, LiveSnapshot, LiveStatus, MaryportLive, MaryportPilot, OperatingSessionReport,
        with_maryport_live_pilot,
    },
    passing_loop::{PointPosition, RouteRequest},
    shunting::{ShuntingCommand, ShuntingObservation, ShuntingResult},
    timetable::MovementStatus,
    withrottle::ThrottleSession,
};
use serde_json::Value;

const BINARY: &str = env!("CARGO_BIN_EXE_model-railway-control");
const RUN_ID: u64 = 17;
const CAB: &str = "timetable-signals-desk";
const SHUNTER: &str = "shunter";
const PASSENGER: &str = "passenger";
const UP_SIGNAL: &str = "up-lift-out";
const UP_APPROACH: &str = "up-east";
const LIFT_OUT: &str = "up-ne-liftout";

fn train<'a>(state: &'a HandoverState, locomotive: &str) -> &'a ShuntingObservation {
    state
        .railway
        .locomotives
        .iter()
        .find(|train| train.id == locomotive)
        .unwrap_or_else(|| panic!("missing train {locomotive}"))
}

fn signal<'a>(state: &'a HandoverState, id: &str) -> &'a RouteSignalObservation {
    state
        .route_signals
        .iter()
        .find(|signal| signal.id == id)
        .unwrap_or_else(|| panic!("missing signal {id}"))
}

fn tick_until(
    live: &mut MaryportLive<'_, '_>,
    clock: &mut Instant,
    mut predicate: impl FnMut(&LiveSnapshot) -> bool,
) -> LiveSnapshot {
    for _ in 0..450 {
        let snapshot = live.snapshot();
        if predicate(&snapshot) {
            return snapshot;
        }
        assert_ne!(snapshot.status, LiveStatus::Complete, "condition missed");
        *clock += Duration::from_millis(100);
        live.tick(*clock);
    }
    let snapshot = live.snapshot();
    panic!(
        "condition missed after tick {}: {:?}",
        snapshot.state.railway.tick, snapshot.state.railway.locomotives
    );
}

fn finish(live: &mut MaryportLive<'_, '_>, clock: &mut Instant) -> OperatingSessionReport {
    tick_until(live, clock, |snapshot| {
        snapshot.status == LiveStatus::Complete
    });
    let report = live
        .operating_session_report()
        .expect("recorded signalled timetable");
    assert_eq!(report.operating_session.movements.len(), 9);
    assert!(
        report
            .operating_session
            .movements
            .iter()
            .all(|movement| movement.status == MovementStatus::Completed)
    );
    let last = &report.handover.steps.last().unwrap().state;
    assert_eq!(train(last, PASSENGER).block, "down-platform");
    assert_eq!(train(last, SHUNTER).block, "headshunt");
    assert_eq!(last.railway.occupancy["goods-siding"], None);
    assert!(last.railway.locks.is_empty());
    assert!(
        last.route_signals
            .iter()
            .all(|signal| signal.aspect == SignalAspect::Red && !signal.restricted)
    );
    report
}

fn assert_route_proofs(report: &OperatingSessionReport) {
    let record = &report.handover;
    let protected_routes: BTreeSet<_> = record
        .scenario
        .route_signals
        .iter()
        .map(|signal| signal.route.as_str())
        .collect();
    assert_eq!(
        protected_routes,
        BTreeSet::from([
            "passenger-via-up",
            "passenger-via-down",
            "shunt-to-headshunt",
            "shunt-to-siding",
            "siding-to-headshunt",
        ])
    );
    let signal_ids: BTreeSet<_> = record
        .initial
        .route_signals
        .iter()
        .map(|signal| signal.id.as_str())
        .collect();
    assert_eq!(
        signal_ids,
        BTreeSet::from([
            "workington-shunt",
            "goods-entry",
            "goods-exit",
            "platform-up",
            UP_SIGNAL,
            "down-circuit",
            "down-lift-out",
        ])
    );
    assert!(
        record
            .initial
            .route_signals
            .iter()
            .all(|signal| signal.aspect == SignalAspect::Red && !signal.restricted)
    );

    let mut cleared = BTreeSet::new();
    let mut restricted_pickup = false;
    for step in &record.steps {
        let state = &step.state;
        for signal in state
            .route_signals
            .iter()
            .filter(|signal| signal.aspect == SignalAspect::Green || signal.restricted)
        {
            let route = record
                .scenario
                .handover
                .routes
                .iter()
                .find(|route| route.id == signal.route)
                .expect("signal names an existing route");
            assert_eq!(
                train(state, &signal.locomotive).active_route.as_deref(),
                Some(route.id.as_str())
            );
            assert!(route.blocks.windows(2).any(|blocks| {
                blocks[0] == signal.approach_block && blocks[1] == signal.protected_block
            }));
            assert_eq!(signal.proof, RouteSignalProof::Ready);
            for block in &route.blocks {
                let lock = &state.railway.locks[&format!("block:{block}")];
                assert_eq!(lock.locomotive, signal.locomotive);
                assert_eq!(lock.route, signal.route);
            }
            assert!(!signal.points.is_empty(), "{} crosses a turnout", signal.id);
            for point in &signal.points {
                let lock = &state.railway.locks[&format!("point:{}", point.id)];
                assert_eq!(lock.locomotive, signal.locomotive);
                assert_eq!(lock.route, signal.route);
                assert_eq!(state.railway.points[&point.id], point.commanded);
                assert_eq!(point.observed, Some(point.commanded));
            }
            if signal.id == UP_SIGNAL {
                assert!(signal.points.iter().any(|point| {
                    point.id == "xo2-up" && point.observed == Some(PointPosition::Reverse)
                }));
            }
            if signal.aspect == SignalAspect::Green {
                assert!(!signal.restricted);
                assert_eq!(signal.clear_sample_tick, Some(state.railway.tick));
                assert_eq!(state.railway.occupancy[&signal.protected_block], None);
                cleared.insert(signal.id.as_str());
            } else {
                let pickup = state
                    .railway
                    .wagon_pickup
                    .as_ref()
                    .expect("restricted aspect requires a pickup route");
                let wagon = state.railway.wagon.as_ref().expect("pickup wagon");
                assert_eq!(signal.id, "goods-entry");
                assert_eq!(pickup.locomotive, SHUNTER);
                assert_eq!(pickup.speed_limit_mm_per_tick, 60);
                assert_eq!(wagon.attached_to, None);
                assert_eq!(wagon.block.as_deref(), Some("goods-siding"));
                assert_eq!(
                    signal
                        .effective_speed_limit_mm_per_tick
                        .expect("pickup limit"),
                    60
                );
                restricted_pickup = true;
            }
        }
    }
    assert_eq!(cleared, signal_ids);
    assert!(
        restricted_pickup,
        "scheduled shunting exercised the call-on"
    );
}

fn assert_passes_and_release(report: &OperatingSessionReport) {
    let record = &report.handover;
    let mut passed = BTreeSet::new();
    let mut previous = &record.initial;
    for step in &record.steps {
        let state = &step.state;
        for old in &previous.route_signals {
            let new = signal(state, &old.id);
            let front = train(state, &new.locomotive);
            let last_front = train(previous, &old.locomotive);
            if last_front.active_route.as_deref() != Some(new.route.as_str()) {
                continue;
            }
            let blocks = &record
                .scenario
                .handover
                .routes
                .iter()
                .find(|route| route.id == new.route)
                .expect("signal route")
                .blocks;
            let index_of = |block: &str| blocks.iter().position(|entry| entry == block).unwrap();
            let signal_boundary = index_of(&new.protected_block);
            if index_of(&last_front.block) >= signal_boundary
                || index_of(&front.block) < signal_boundary
            {
                continue;
            }
            assert!(
                old.aspect == SignalAspect::Green || old.restricted,
                "{} entered {} without its proceed or call-on aspect",
                front.id,
                new.protected_block
            );
            assert_eq!(
                new.aspect,
                SignalAspect::Red,
                "{} did not return red",
                new.id
            );
            assert!(!new.restricted);
            passed.insert(new.id.as_str());
        }
        for old_lock in previous.railway.locks.values() {
            if state.railway.locks.values().any(|lock| lock == old_lock) {
                continue;
            }
            let front = train(state, &old_lock.locomotive);
            let destination = record
                .scenario
                .handover
                .routes
                .iter()
                .find(|route| route.id == old_lock.route)
                .and_then(|route| route.blocks.last())
                .expect("route destination");
            // Restricted pickup can hand the same resources to the proved withdrawal route.
            if old_lock.route == "shunt-to-siding"
                && front.active_route.as_deref() == Some("siding-to-headshunt")
            {
                assert!(
                    previous
                        .railway
                        .locks
                        .iter()
                        .filter(|(_, lock)| *lock == old_lock)
                        .all(|(resource, _)| {
                            state.railway.locks.get(resource).is_some_and(|lock| {
                                lock.locomotive == SHUNTER && lock.route == "siding-to-headshunt"
                            })
                        })
                );
            } else {
                assert_eq!(&front.block, destination);
                assert_eq!(front.speed_mm_per_tick, 0, "release before standstill");
                assert!(
                    state.railway.occupancy.iter().all(|(block, occupant)| {
                        block == destination || occupant.as_deref() != Some(front.id.as_str())
                    }),
                    "release before tail stayed inside {destination}"
                );
            }
        }
        previous = state;
    }
    assert_eq!(
        passed,
        record
            .initial
            .route_signals
            .iter()
            .map(|signal| signal.id.as_str())
            .collect(),
        "every configured approach must be traversed"
    );
}

fn replay(recording: &[u8]) -> Output {
    let mut child = Command::new(BINARY)
        .args(["replay", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start CLI replay");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(recording)
        .expect("send recording");
    child.wait_with_output().expect("read CLI replay")
}

fn assert_replay(report: &OperatingSessionReport) {
    let recording = serde_json::to_string_pretty(report).unwrap() + "\n";
    let replayed = replay(recording.as_bytes());
    assert!(
        replayed.status.success(),
        "{}",
        String::from_utf8_lossy(&replayed.stderr)
    );
    assert_eq!(replayed.stdout, recording.as_bytes());
}

fn up_booking() -> HandoverScenario {
    let mut scenario = with_maryport_live_pilot(
        RUN_ID,
        None,
        Some(MaryportPilot::SignalledTimetable),
        |live| Ok(live.report().scenario),
    )
    .unwrap();
    scenario.events.push(HandoverEvent::ReserveRoutes {
        requests: vec![RouteRequest {
            route: "passenger-via-up".into(),
            locomotive: PASSENGER.into(),
        }],
    });
    scenario
}

fn lift_out_config(scenario: &mut HandoverScenario) -> &mut RouteSignalConfig {
    scenario
        .route_signals
        .iter_mut()
        .find(|signal| signal.id == UP_SIGNAL)
        .unwrap()
}

#[test]
fn ambiguous_or_invalid_signal_protection_fails_before_booking() {
    let scenario = up_booking();
    let reject = |change: fn(&mut RouteSignalConfig), reason: &str| {
        let mut trial = scenario.clone();
        change(lift_out_config(&mut trial));
        let error = simulate_handover(trial).unwrap_err();
        assert!(error.contains(reason), "{error}");
    };
    reject(|s| s.id = " ".into(), "blank or duplicate");
    reject(|s| s.id = "platform-up".into(), "blank or duplicate");
    reject(|s| s.approach_speed_mm_per_tick = 0, "positive speed");
    reject(|s| s.braking_mm_per_tick_squared = 0, "positive speed");
    reject(|s| s.locomotive = "missing".into(), "known train");
    reject(|s| s.approach_block = "xo1-lead".into(), "adjacent route");
    reject(
        |s| {
            s.approach_block = "down-platform".into();
            s.protected_block = "down-platform-south".into();
        },
        "duplicate route signal entrance",
    );
}

#[test]
fn a_shared_entrance_requires_a_matching_signal_for_the_booked_train() {
    let mut scenario = up_booking();
    let mut other = lift_out_config(&mut scenario).clone();
    other.id = "shunter-lift-out".into();
    other.locomotive = SHUNTER.into();
    scenario.route_signals.push(other);
    let booked = simulate_handover(scenario.clone()).unwrap();
    let step = &booked.steps[0];
    assert_eq!(step.route_decisions[0].result, ShuntingResult::Granted);
    assert_eq!(signal(&step.state, UP_SIGNAL).aspect, SignalAspect::Green);
    assert_eq!(
        signal(&step.state, "shunter-lift-out").aspect,
        SignalAspect::Red
    );

    scenario.route_signals.retain(|s| s.id != UP_SIGNAL);
    let refused = simulate_handover(scenario).unwrap();
    let step = &refused.steps[0];
    assert_eq!(step.route_decisions[0].result, ShuntingResult::SignalHeld);
    assert_eq!(step.state, refused.initial);
    assert!(step.commands.is_empty());
    assert!(step.acknowledgements.is_empty());
    assert_eq!(replay_handover(&refused).unwrap(), refused);
}

#[test]
fn detector_loss_invalidates_restored_proof_before_signal_acknowledgement() {
    let mut scenario = up_booking();
    let lose = |id: &str| HandoverEvent::RouteSignalFeedbackLost { signal: id.into() };
    let restore = |id: &str| HandoverEvent::RestoreRouteSignalFeedback { signal: id.into() };
    let acknowledge = |id: &str| HandoverEvent::AcknowledgeRouteSignal { signal: id.into() };
    let drive = HandoverEvent::AutoSpeed {
        locomotive: PASSENGER.into(),
        epoch: 0,
        speed_mm_per_tick: 60,
    };
    let lost = HandoverEvent::DetectorLost {
        block: LIFT_OUT.into(),
    };
    let fresh = HandoverEvent::DetectorFresh {
        block: LIFT_OUT.into(),
    };
    let confirm = HandoverEvent::AcknowledgeDetector {
        block: LIFT_OUT.into(),
    };
    let held = [
        (lose(UP_SIGNAL), Some(Outcome::Applied), false),
        (restore("missing"), Some(Outcome::NoAuthority), false),
        (restore(UP_SIGNAL), Some(Outcome::Applied), true),
        (restore(UP_SIGNAL), Some(Outcome::Unreconciled), true),
        (lose("missing"), Some(Outcome::NoAuthority), true),
        (acknowledge("missing"), Some(Outcome::NoAuthority), true),
        (lost, Some(Outcome::Applied), false),
        (HandoverEvent::Tick {}, None, false),
        (acknowledge(UP_SIGNAL), Some(Outcome::Unreconciled), false),
        (fresh, Some(Outcome::Applied), false),
        (acknowledge(UP_SIGNAL), Some(Outcome::Unreconciled), false),
        (confirm, Some(Outcome::Applied), true),
        (drive.clone(), Some(Outcome::NoAuthority), true),
    ];
    let events = held.iter().map(|(event, ..)| event.clone());
    scenario.events.extend(events);
    scenario.events.extend([acknowledge(UP_SIGNAL), drive]);
    let report = simulate_handover(scenario).unwrap();
    let booked = &report.steps[0].state;
    assert_eq!(signal(booked, UP_SIGNAL).aspect, SignalAspect::Green);
    assert!(booked.railway.locks.contains_key("block:up-ne-liftout"));
    for ((event, outcome, clear), step) in held.iter().zip(&report.steps[1..]) {
        let up = signal(&step.state, UP_SIGNAL);
        assert_eq!(step.outcome, *outcome, "{event:?}");
        assert_eq!(up.aspect, SignalAspect::Red);
        assert!(up.holds_movement && !up.restricted);
        assert_eq!(up.effective_speed_limit_mm_per_tick, Some(0));
        let expected_tick = clear.then_some(step.state.railway.tick);
        assert_eq!(up.clear_sample_tick, expected_tick, "{event:?}");
        assert_eq!(step.state.railway.locks, booked.railway.locks);
        assert_eq!(train(&step.state, PASSENGER), train(booked, PASSENGER));
        assert!(step.commands.is_empty());
        assert!(step.acknowledgements.is_empty());
    }
    let [ack, resumed] = &report.steps[1 + held.len()..] else {
        panic!("expected acknowledgement followed by drive");
    };
    assert_eq!(ack.outcome, Some(Outcome::Applied));
    assert_eq!(signal(&ack.state, UP_SIGNAL).aspect, SignalAspect::Green);
    assert_eq!(resumed.outcome, Some(Outcome::Applied));
    let lease = &resumed.state.leases[PASSENGER];
    assert_eq!(lease.requested_speed_mm_per_tick, 60);
    assert_eq!(replay_handover(&report).unwrap(), report);
}

#[test]
fn every_timetable_route_has_a_proved_signal_and_releases_only_after_clearance() {
    let report = with_maryport_live_pilot(
        RUN_ID,
        None,
        Some(MaryportPilot::SignalledTimetable),
        |live| {
            let mut clock = Instant::now();
            assert_eq!(
                live.command(
                    CabRequest::Start {
                        run_id: RUN_ID,
                        client: CAB.into()
                    },
                    clock
                )?,
                Outcome::Applied
            );
            Ok(finish(live, &mut clock))
        },
    )
    .expect("run signalled timetable");
    assert_route_proofs(&report);
    assert_passes_and_release(&report);
    assert_replay(&report);
}

#[test]
fn signalled_drill_brakes_at_danger_retains_locks_and_requires_fresh_acknowledged_proof() {
    let report = with_maryport_live_pilot(
        RUN_ID,
        None,
        Some(MaryportPilot::SignalledTimetable),
        |live| {
            let mut clock = Instant::now();
            assert_eq!(
                live.command(
                    CabRequest::StartDrill {
                        run_id: RUN_ID,
                        client: CAB.into()
                    },
                    clock
                )?,
                Outcome::Applied
            );
            let loss = tick_until(live, &mut clock, |snapshot| {
                let signal = signal(&snapshot.state, UP_SIGNAL);
                signal.holds_movement && signal.proof == RouteSignalProof::FeedbackLost
            });
            let train_at_loss = train(&loss.state, PASSENGER);
            assert_eq!(train_at_loss.block, UP_APPROACH);
            assert!(train_at_loss.speed_mm_per_tick > 0);
            assert_eq!(signal(&loss.state, UP_SIGNAL).aspect, SignalAspect::Red);
            let passenger_locks = |state: &HandoverState| {
                state
                    .railway
                    .locks
                    .iter()
                    .filter(|(_, lock)| lock.locomotive == PASSENGER)
                    .map(|(id, lock)| (id.clone(), lock.clone()))
                    .collect::<Vec<_>>()
            };
            let held = passenger_locks(&loss.state);
            assert!(held.iter().any(|(id, _)| id == "block:up-ne-liftout"));
            assert!(held.iter().any(|(id, _)| id == "point:xo2-up"));
            let restore = || CabRequest::RestoreSignalProof {
                run_id: RUN_ID,
                client: CAB.into(),
            };
            let acknowledge = || CabRequest::AcknowledgeSignalProof {
                run_id: RUN_ID,
                client: CAB.into(),
            };
            assert_ne!(live.command(restore(), clock)?, Outcome::Applied);
            let mut last_speed = train_at_loss.speed_mm_per_tick;
            let stopped = tick_until(live, &mut clock, |snapshot| {
                let state = &snapshot.state;
                let passenger = train(state, PASSENGER);
                assert_eq!(passenger.block, UP_APPROACH);
                assert!(
                    passenger.position_mm > 0,
                    "front crossed the end-A stop boundary"
                );
                assert!(passenger.speed_mm_per_tick <= last_speed);
                assert!(
                    last_speed - passenger.speed_mm_per_tick <= 120,
                    "abrupt stop inside the normal braking envelope"
                );
                assert_eq!(state.railway.occupancy[LIFT_OUT], None);
                assert_eq!(passenger_locks(state), held);
                assert_eq!(signal(state, UP_SIGNAL).aspect, SignalAspect::Red);
                last_speed = passenger.speed_mm_per_tick;
                last_speed == 0
            });
            assert!(train(&stopped.state, PASSENGER).position_mm <= train_at_loss.position_mm);
            assert_ne!(live.command(acknowledge(), clock)?, Outcome::Applied);
            let shunter_at_stop = train(&stopped.state, SHUNTER).clone();
            tick_until(live, &mut clock, |snapshot| {
                let state = &snapshot.state;
                assert_eq!(train(state, PASSENGER), train(&stopped.state, PASSENGER));
                assert_eq!(signal(state, UP_SIGNAL).aspect, SignalAspect::Red);
                assert_eq!(passenger_locks(state), held);
                train(state, SHUNTER) != &shunter_at_stop
            });
            assert_eq!(live.command(restore(), clock)?, Outcome::Applied);
            let awaiting = live.snapshot();
            assert_eq!(signal(&awaiting.state, UP_SIGNAL).aspect, SignalAspect::Red);
            assert_eq!(
                signal(&awaiting.state, UP_SIGNAL).proof,
                RouteSignalProof::AwaitingAcknowledgement
            );
            assert_eq!(
                signal(&awaiting.state, UP_SIGNAL).clear_sample_tick,
                Some(awaiting.state.railway.tick)
            );
            assert_eq!(passenger_locks(&awaiting.state), held);
            assert_eq!(live.command(acknowledge(), clock)?, Outcome::Applied);
            tick_until(live, &mut clock, |snapshot| {
                signal(&snapshot.state, UP_SIGNAL).aspect == SignalAspect::Green
            });
            Ok(finish(live, &mut clock))
        },
    )
    .expect("run signalled proof loss drill");
    assert_replay(&report);

    let mut forged = serde_json::to_value(&report).unwrap();
    let proof = forged["handover"]["steps"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find_map(|step| {
            step["state"]["route_signals"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|signal| signal["id"] == UP_SIGNAL && signal["proof"] == "feedback_lost")
        })
        .expect("recorded red proof");
    proof["aspect"] = Value::String("green".into());
    let replayed = replay(&serde_json::to_vec(&forged).unwrap());
    assert!(!replayed.status.success(), "forged proceed aspect accepted");
    assert!(replayed.stdout.is_empty());
}

#[test]
fn late_proof_loss_enforces_the_boundary_even_inside_normal_braking_distance() {
    let (mut scenario, approach) = with_maryport_live_pilot(
        RUN_ID,
        None,
        Some(MaryportPilot::SignalledTimetable),
        |live| {
            let mut clock = Instant::now();
            live.command(
                CabRequest::Start {
                    run_id: RUN_ID,
                    client: CAB.into(),
                },
                clock,
            )?;
            let approaching = tick_until(live, &mut clock, |snapshot| {
                let passenger = train(&snapshot.state, PASSENGER);
                passenger.block == UP_APPROACH
                    && (1..=120).contains(&passenger.position_mm)
                    && passenger.speed_mm_per_tick >= 240
                    && signal(&snapshot.state, UP_SIGNAL).aspect == SignalAspect::Green
            });
            Ok((
                live.operating_session_report().unwrap().handover.scenario,
                approaching.state,
            ))
        },
    )
    .expect("reach the final tick of the Up lift-out approach");

    let loss_index = scenario.events.len();
    scenario
        .events
        .push(HandoverEvent::RouteSignalFeedbackLost {
            signal: UP_SIGNAL.into(),
        });
    scenario.events.extend([
        HandoverEvent::Tick {},
        HandoverEvent::Tick {},
        HandoverEvent::Tick {},
    ]);
    let report = simulate_handover(scenario).expect("reproduce late lost-proof run");
    assert_eq!(report.steps[loss_index - 1].state, approach);
    let passenger = train(&approach, PASSENGER);
    let service_speed = passenger.speed_mm_per_tick - 120;
    assert!(service_speed >= passenger.position_mm);
    assert_eq!(report.steps[loss_index].outcome, Some(Outcome::Applied));
    assert!(
        train(&report.steps[loss_index + 1].state, PASSENGER).speed_mm_per_tick < service_speed
    );
    for step in &report.steps[loss_index..] {
        let state = &step.state;
        let passenger = train(state, PASSENGER);
        assert_eq!(passenger.block, UP_APPROACH);
        assert!(
            passenger.position_mm > 0,
            "train reached the signal boundary"
        );
        assert_eq!(state.railway.occupancy[LIFT_OUT], None);
        assert_eq!(signal(state, UP_SIGNAL).aspect, SignalAspect::Red);
        assert!(signal(state, UP_SIGNAL).holds_movement);
        for (resource, lock) in &approach.railway.locks {
            if lock.locomotive == PASSENGER {
                assert_eq!(state.railway.locks.get(resource), Some(lock));
            }
        }
    }
    assert_eq!(
        train(&report.steps.last().unwrap().state, PASSENGER).speed_mm_per_tick,
        0
    );
    let recording = serde_json::to_string_pretty(&report).unwrap() + "\n";
    let replayed = replay(recording.as_bytes());
    assert!(
        replayed.status.success(),
        "{}",
        String::from_utf8_lossy(&replayed.stderr)
    );
    assert_eq!(replayed.stdout, recording.as_bytes());
}

#[test]
fn both_requested_and_observed_speed_remain_within_the_approach_cap() {
    let report = with_maryport_live_pilot(
        RUN_ID,
        None,
        Some(MaryportPilot::SignalledTimetable),
        |live| {
            let mut clock = Instant::now();
            assert_eq!(
                live.command(
                    CabRequest::Start {
                        run_id: RUN_ID,
                        client: CAB.into()
                    },
                    clock
                )?,
                Outcome::Applied
            );
            let approach = tick_until(live, &mut clock, |snapshot| {
                let goods = signal(&snapshot.state, "goods-entry");
                goods.aspect == SignalAspect::Green
                    && goods
                        .effective_speed_limit_mm_per_tick
                        .is_some_and(|limit| limit < 240)
            });
            let limit = signal(&approach.state, "goods-entry")
                .effective_speed_limit_mm_per_tick
                .unwrap();
            let acquire = live.throttle_apply(HandoverEvent::Acquire {
                locomotive: SHUNTER.into(),
                client: CAB.into(),
            });
            assert_eq!(acquire.outcome, Some(Outcome::Acquired));
            let epoch = acquire.state.leases[SHUNTER].epoch;
            let too_fast = live.throttle_apply(HandoverEvent::ManualSpeed {
                locomotive: SHUNTER.into(),
                client: CAB.into(),
                epoch,
                speed_step: 126,
            });
            assert_eq!(too_fast.outcome, Some(Outcome::InvalidSpeed));
            assert_eq!(too_fast.state, acquire.state);
            assert!(too_fast.commands.is_empty());
            assert!(too_fast.acknowledgements.is_empty());

            let allowed_step = u8::try_from(limit * 126 / 240).unwrap();
            let allowed = live.throttle_apply(HandoverEvent::ManualSpeed {
                locomotive: SHUNTER.into(),
                client: CAB.into(),
                epoch,
                speed_step: allowed_step,
            });
            assert_eq!(allowed.outcome, Some(Outcome::Applied));
            assert!(allowed.commands.iter().any(|command| matches!(
                command,
                ShuntingCommand::SetSpeed { locomotive, speed_mm_per_tick }
                    if locomotive == SHUNTER && (1..=limit).contains(speed_mm_per_tick)
            )));
            tick_until(live, &mut clock, |snapshot| {
                let state = &snapshot.state;
                let shunter = train(state, SHUNTER);
                let requested = state.leases[SHUNTER].requested_speed_mm_per_tick;
                assert!(requested <= limit);
                assert!(shunter.speed_mm_per_tick <= limit);
                requested > 0 && shunter.speed_mm_per_tick == requested
            });
            let release = live.throttle_apply(HandoverEvent::Release {
                locomotive: SHUNTER.into(),
                client: CAB.into(),
                epoch,
            });
            assert_eq!(release.outcome, Some(Outcome::Released));
            Ok(finish(live, &mut clock))
        },
    )
    .expect("run approach speed checks");
    assert_replay(&report);
}
