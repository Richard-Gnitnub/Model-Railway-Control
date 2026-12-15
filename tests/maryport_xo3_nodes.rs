//! Independently check the R13 Workington crossover against its two turnout
//! ends, three track circuits and the shunter's 260 mm coupled length.

use std::{collections::BTreeSet, time::Instant};

use model_railway_control::{
    accessory_node::Indication,
    handover::{
        HandoverEvent, HandoverState, Outcome, RouteSignalObservation, SignalAspect,
        Xo3ApproachLoss, Xo3Phase, replay_handover,
    },
    maryport_live::{
        CabRequest, LayoutDaylight, LayoutRadioPolicy, LayoutSeason, LayoutWeather, LiveFeatures,
        LiveStatus, MaryportLive, MaryportPilot, OperatingSessionInput, OperatingSessionReport,
        SessionRecoveryReason, replay_operating_session, with_maryport_plan,
    },
    passing_loop::PointPosition,
    shunting::{ShuntingCommand, ShuntingObservation, ShuntingResult},
    timetable::MovementStatus,
    withrottle::ThrottleSession,
};

const RUN: u64 = 57;
const CAB: &str = "workington-desk";
const OPENING: &str = "up-to-siding";
const SHUNTER: &str = "shunter";
const PASSENGER: &str = "passenger";

fn train<'a>(state: &'a HandoverState, id: &str) -> &'a ShuntingObservation {
    state
        .railway
        .locomotives
        .iter()
        .find(|train| train.id == id)
        .unwrap()
}

fn signal(state: &HandoverState) -> &RouteSignalObservation {
    state
        .route_signals
        .iter()
        .find(|signal| signal.id == "workington-shunt")
        .unwrap()
}

fn locked(state: &HandoverState) {
    let locks = &state.railway.locks;
    assert_eq!(locks.len(), 5);
    for key in [
        "block:up-east",
        "point:xo3-main",
        "block:xo3-lead",
        "point:xo3-yard",
        "block:goods-siding",
    ] {
        assert_eq!(locks[key].locomotive, SHUNTER);
        assert_eq!(locks[key].route, OPENING);
    }
    assert_eq!(train(state, SHUNTER).active_route.as_deref(), Some(OPENING));
    assert!(train(state, PASSENGER).active_route.is_none());
}

fn stopped(state: &HandoverState) {
    locked(state);
    let shunter = train(state, SHUNTER);
    assert_eq!(shunter.block, "up-east");
    assert!(shunter.position_mm < 3486);
    assert_eq!(shunter.speed_mm_per_tick, 0);
    assert_eq!(state.leases[SHUNTER].requested_speed_mm_per_tick, 0);
    assert_eq!(state.railway.occupancy["xo3-lead"], None);
    assert_eq!(signal(state).aspect, SignalAspect::Red);
    assert!(signal(state).holds_movement);
    assert!(!signal(state).restricted);
}

fn send(live: &mut MaryportLive<'_, '_>, request: CabRequest) -> Outcome {
    live.command(request, Instant::now()).unwrap()
}

fn start() -> CabRequest {
    CabRequest::StartXo3Drill {
        run_id: RUN,
        client: CAB.into(),
    }
}

fn restart(run_id: u64) -> CabRequest {
    CabRequest::RestartXo3 {
        run_id,
        client: CAB.into(),
    }
}

fn ack(epoch: u64, sample_tick: u64) -> CabRequest {
    CabRequest::AcknowledgeXo3 {
        run_id: RUN,
        client: CAB.into(),
        epoch,
        sample_tick,
    }
}

fn ack_with_loss(epoch: u64, sample_tick: u64) -> CabRequest {
    CabRequest::AcknowledgeXo3WithLoss {
        run_id: RUN,
        client: CAB.into(),
        epoch,
        sample_tick,
    }
}

fn ack_with_restart(epoch: u64, sample_tick: u64) -> CabRequest {
    CabRequest::AcknowledgeXo3WithRestart {
        run_id: RUN,
        client: CAB.into(),
        epoch,
        sample_tick,
    }
}

fn stale() -> CabRequest {
    CabRequest::TestStaleXo3Feedback {
        run_id: RUN,
        client: CAB.into(),
    }
}

fn await_proof(live: &mut MaryportLive<'_, '_>, phase: Xo3Phase) -> HandoverState {
    for _ in 0..16 {
        let state = live.snapshot().state;
        stopped(&state);
        if state.xo3.as_ref().unwrap().phase == phase {
            return state;
        }
        live.tick(Instant::now());
    }
    panic!("XO3 never reached {phase:?}");
}

fn recover(live: &mut MaryportLive<'_, '_>) {
    assert_eq!(send(live, start()), Outcome::Applied);
    let held = await_proof(live, Xo3Phase::Held);
    assert_eq!(send(live, restart(RUN)), Outcome::NoAuthority);
    let nodes = held.xo3.as_ref().unwrap();
    assert!(nodes.main.online);
    assert!(!nodes.yard.online);
    assert_eq!(nodes.main.servo.observed, Indication::Reverse);
    assert_eq!(nodes.main.servo.contacts, [Some(false), Some(true)]);
    assert_eq!(nodes.yard.servo.commanded, Indication::Reverse);
    assert_eq!(nodes.yard.servo.observed, Indication::Unknown);
    assert_eq!(nodes.yard.servo.contacts, [None; 2]);
    assert_eq!(nodes.yard.sample_tick, None);
    let points = &signal(&held).points;
    assert_eq!(points.len(), 2);
    let main = points.iter().find(|point| point.id == "xo3-main").unwrap();
    let yard = points.iter().find(|point| point.id == "xo3-yard").unwrap();
    assert_eq!(main.observed, Some(PointPosition::Reverse));
    assert_eq!(yard.observed, None);
    let old_epoch = nodes.yard.epoch;
    assert_ne!(send(live, ack(old_epoch, 0)), Outcome::Applied);
    assert_eq!(send(live, stale()), Outcome::Unreconciled);
    let reset = CabRequest::Reset {
        run_id: RUN,
        client: CAB.into(),
    };
    assert!(live.command(reset, Instant::now()).is_err());
    for _ in 0..10 {
        live.tick(Instant::now());
        assert_eq!(live.snapshot().state, held);
    }
    let partial = live.operating_session_report().unwrap();
    assert_eq!(replay_operating_session(&partial).unwrap(), partial);

    let restore = CabRequest::RestoreXo3Feedback {
        run_id: RUN,
        client: CAB.into(),
    };
    assert_eq!(send(live, restore), Outcome::Applied);
    prove_and_acknowledge(live, old_epoch, held.railway.tick);
}

fn prove_and_acknowledge(live: &mut MaryportLive<'_, '_>, old_epoch: u64, after_tick: u64) {
    let checking = live.snapshot().state;
    stopped(&checking);
    let nodes = checking.xo3.as_ref().unwrap();
    assert_eq!(nodes.phase, Xo3Phase::Checking);
    assert!(!nodes.yard.jammed && !nodes.yard.contact_conflict);
    assert_eq!(nodes.matching_ticks, 0);
    let epoch = nodes.yard.epoch;
    assert!(epoch > old_epoch);
    for end in [&nodes.main, &nodes.yard] {
        assert_eq!(end.sample_tick, None);
        assert_eq!(end.servo.contacts, [None; 2]);
        assert_eq!(end.servo.observed, Indication::Unknown);
    }
    assert_eq!(send(live, stale()), Outcome::Unreconciled);
    assert_eq!(live.snapshot().state, checking);
    assert_ne!(send(live, ack(epoch, 0)), Outcome::Applied);
    for expected in 1..4 {
        live.tick(Instant::now());
        let partial = live.snapshot().state;
        stopped(&partial);
        let nodes = partial.xo3.as_ref().unwrap();
        assert_eq!(nodes.matching_ticks, expected);
        assert_eq!(nodes.phase, Xo3Phase::Checking);
        let current = after_tick + u64::from(expected);
        assert_eq!(partial.railway.tick, current);
        for end in [&nodes.main, &nodes.yard] {
            assert_eq!(end.sample_tick, Some(current));
            assert_eq!(end.servo.contacts, [Some(false), Some(true)]);
            assert_eq!(end.servo.observed, Indication::Reverse);
        }
        assert_ne!(send(live, ack(epoch, current)), Outcome::Applied);
    }
    let proved = await_proof(live, Xo3Phase::AwaitingAcknowledgement);
    let nodes = proved.xo3.as_ref().unwrap();
    assert!(nodes.standstill_verified);
    assert_eq!(nodes.matching_ticks, 4);
    let sample = nodes.yard.sample_tick.unwrap();
    assert_eq!(sample, after_tick + 4);
    assert_eq!(nodes.main.sample_tick, Some(sample));
    // A throttle may request a speed. It cannot supply cab recovery evidence.
    let denied = live.throttle_apply(HandoverEvent::AcknowledgeXo3 {
        epoch,
        sample_tick: sample,
    });
    assert_eq!(denied.outcome, Some(Outcome::NoAuthority));
    assert_eq!(denied.state, proved);
    for node in [&nodes.main, &nodes.yard] {
        assert!(node.online);
        assert_eq!(node.servo.observed, Indication::Reverse);
        assert_eq!(node.servo.contacts, [Some(false), Some(true)]);
    }
    assert_eq!(send(live, stale()), Outcome::Unreconciled);
    assert_ne!(send(live, ack(old_epoch, sample)), Outcome::Applied);
    assert_ne!(send(live, ack(epoch, sample - 1)), Outcome::Applied);
    if nodes.approach_loss == Some(Xo3ApproachLoss::Tripped) {
        // The second release needs an ordinary acknowledgement. It cannot
        // arm a second outage, even with the new epoch and current sample.
        assert_ne!(send(live, ack_with_loss(epoch, sample)), Outcome::Applied);
    }
    live.tick(Instant::now());
    assert_eq!(live.snapshot().state, proved);

    assert_eq!(send(live, ack(epoch, sample)), Outcome::Applied);
    let cleared = live.snapshot().state;
    locked(&cleared);
    assert_eq!(signal(&cleared).aspect, SignalAspect::Green);
    let clear_tick = signal(&cleared).clear_sample_tick;
    assert_eq!(clear_tick, Some(cleared.railway.tick));
    assert_ne!(send(live, ack(epoch, sample)), Outcome::Applied);
}

fn finish(live: &mut MaryportLive<'_, '_>) {
    for _ in 0..450 {
        if live.snapshot().status == LiveStatus::Complete {
            return;
        }
        live.tick(Instant::now());
    }
    panic!("R13 did not complete after XO3 recovery");
}

fn run() -> OperatingSessionReport {
    with_maryport_plan(
        RUN,
        None,
        Some(MaryportPilot::SignalledTimetable),
        LiveFeatures::default(),
        true,
        |live| {
            recover(live);
            finish(live);
            Ok(live.operating_session_report().unwrap())
        },
    )
    .unwrap()
}

#[test]
fn xo3_holds_five_resources_until_the_wagon_and_shunter_clear_the_crossover() {
    let report = run();
    check_opening_and_completion(&report, 0);
    assert!(report.layout_effects.unwrap().cues.is_empty());
    for event in &report.handover.scenario.events {
        assert!(!matches!(event, HandoverEvent::SidingDetectorSample { .. }));
    }
}

#[test]
fn layout_audio_allows_xo3_on_the_signalled_timetable_but_not_the_brake_drill() {
    let features = LiveFeatures {
        layout_effects: true,
        ..LiveFeatures::default()
    };
    for pilot in [MaryportPilot::SignalledTimetable, MaryportPilot::BrakeTest] {
        with_maryport_plan(RUN, None, Some(pilot), features, true, |live| {
            let ready = live.snapshot();
            assert_eq!(
                ready.layout_effects.unwrap().radio_policy,
                LayoutRadioPolicy::DriverAtDangerAndSetOut
            );
            if pilot == MaryportPilot::BrakeTest {
                assert!(!ready.xo3_available);
                assert_eq!(send(live, start()), Outcome::NoAuthority);
            } else {
                assert!(ready.xo3_available);
                recover(live);
                finish(live);
                let report = live.operating_session_report().unwrap();
                assert!(!report.layout_effects.as_ref().unwrap().cues.is_empty());
                assert_eq!(replay_operating_session(&report)?, report);
            }
            Ok(())
        })
        .unwrap();
    }
}

fn check_opening_and_completion(report: &OperatingSessionReport, restarts: usize) {
    assert!(report.maryport_r13);
    let steps = &report.handover.steps;
    let opening = steps
        .iter()
        .position(|step| {
            step.route_decisions.iter().any(|decision| {
                decision.route.as_deref() == Some(OPENING)
                    && decision.result == ShuntingResult::Granted
            })
        })
        .unwrap();
    let release = steps
        .iter()
        .enumerate()
        .skip(opening)
        .find(|(_, step)| train(&step.state, SHUNTER).active_route.is_none())
        .map(|(index, _)| index)
        .unwrap();

    let mut refused = false;
    let mut refused_after_restart = BTreeSet::new();
    let mut setting = false;
    let mut green = false;
    let mut fouling = false;
    for step in &steps[opening..release] {
        let state = &step.state;
        locked(state);
        let protection = signal(state);
        let head = train(state, SHUNTER);
        for decision in &step.route_decisions {
            if decision.locomotive == PASSENGER {
                assert_eq!(decision.route.as_deref(), Some("passenger-via-up"));
                if let Some(hold) = &state.session_recovery {
                    assert_eq!(hold.reason, SessionRecoveryReason::Restart);
                    assert_eq!(state.railway.tick, hold.started_tick + 1);
                    assert_eq!(decision.result, ShuntingResult::RecoveryRequired);
                    assert_eq!(state.xo3.as_ref().unwrap().phase, Xo3Phase::Held);
                    assert!(refused_after_restart.insert(hold.id));
                } else {
                    assert_eq!(decision.result, ShuntingResult::RouteConflict);
                    refused |= state.xo3.as_ref().unwrap().phase == Xo3Phase::Held;
                }
            }
        }
        if protection.aspect == SignalAspect::Green {
            let nodes = state.xo3.as_ref().unwrap();
            assert_eq!(nodes.phase, Xo3Phase::Released);
            assert_eq!(nodes.yard.sample_tick, Some(state.railway.tick));
            assert_eq!(nodes.main.sample_tick, Some(state.railway.tick));
            assert_eq!(protection.points.len(), 2);
            for point in &protection.points {
                assert_eq!(point.commanded, PointPosition::Reverse);
                assert_eq!(point.observed, Some(PointPosition::Reverse));
            }
            assert_eq!(head.block, "up-east");
            green = true;
        } else if !green {
            stopped(state);
            let nodes = state.xo3.as_ref().unwrap();
            setting |= (1..100).contains(&nodes.main.servo.position);
            for command in &step.commands {
                assert!(!matches!(
                    command,
                    ShuntingCommand::SetSpeed {
                        speed_mm_per_tick: 1..,
                        ..
                    }
                ));
            }
        }
        // The wagon enters the 2,280 mm siding at end B. Until the head is
        // more than 260 mm inside, the coupled train still fouls the lead.
        if head.block == "goods-siding" && head.position_mm >= 2280 - 260 {
            assert_eq!(
                state.railway.occupancy["xo3-lead"].as_deref(),
                Some(SHUNTER)
            );
            assert_eq!(protection.aspect, SignalAspect::Red);
            fouling = true;
        }
    }
    assert!(refused && setting && green && fouling);
    assert_eq!(refused_after_restart.len(), restarts);
    let clear = &steps[release].state;
    assert_eq!(train(clear, SHUNTER).block, "goods-siding");
    assert!(train(clear, SHUNTER).position_mm < 2280 - 260);
    assert_eq!(train(clear, SHUNTER).speed_mm_per_tick, 0);
    assert_eq!(clear.railway.occupancy["xo3-lead"], None);
    assert!(clear.railway.locks.is_empty());
    let passenger = steps
        .iter()
        .position(|step| {
            step.route_decisions.iter().any(|decision| {
                decision.locomotive == PASSENGER && decision.result == ShuntingResult::Granted
            })
        })
        .unwrap();
    assert!(passenger > release);
    let points = &steps[passenger].state.railway.points;
    assert_eq!(points["xo3-main"], PointPosition::Normal);
    let mut realigning = false;
    let mut passenger_clear = false;
    for step in &steps[passenger..] {
        let state = &step.state;
        let main = &state.xo3.as_ref().unwrap().main;
        let platform = state
            .route_signals
            .iter()
            .find(|route| route.id == "platform-up")
            .unwrap();
        if platform.aspect == SignalAspect::Green {
            assert_eq!(main.servo.observed, Indication::Normal);
            assert_eq!(main.sample_tick, Some(state.railway.tick));
            passenger_clear = true;
            break;
        }
        realigning |= (1..100).contains(&main.servo.position);
        assert_eq!(train(state, PASSENGER).speed_mm_per_tick, 0);
    }
    assert!(realigning && passenger_clear);
    let end = &steps.last().unwrap().state;
    assert!(end.railway.locks.is_empty());
    assert_eq!(train(end, PASSENGER).block, "down-platform");
    assert_eq!(train(end, SHUNTER).block, "headshunt");
    assert_eq!(report.operating_session.movements.len(), 8);
    for movement in &report.operating_session.movements {
        assert_eq!(movement.status, MovementStatus::Completed);
    }
}

#[test]
fn replay_rejects_a_forged_yard_proof_missing_lock_or_substituted_acknowledgement() {
    let report = run();
    assert_eq!(run(), report);
    assert_eq!(replay_operating_session(&report).unwrap(), report);
    assert_eq!(replay_handover(&report.handover).unwrap(), report.handover);
    let held = report
        .handover
        .steps
        .iter()
        .position(|step| {
            step.state
                .xo3
                .as_ref()
                .is_some_and(|nodes| nodes.phase == Xo3Phase::Held)
        })
        .unwrap();
    let mut forged = report.clone();
    let state = &mut forged.handover.steps[held].state;
    state.xo3.as_mut().unwrap().yard.servo.observed = Indication::Reverse;
    assert!(replay_operating_session(&forged).is_err());
    let mut unlocked = report.clone();
    let state = &mut unlocked.handover.steps[held].state;
    state.railway.locks.remove("point:xo3-yard").unwrap();
    assert!(replay_operating_session(&unlocked).is_err());
    let mut wrong_ack = report.clone();
    let ack = wrong_ack
        .handover
        .scenario
        .events
        .iter_mut()
        .zip(&report.handover.steps)
        .filter(|(_, step)| step.outcome == Some(Outcome::Applied))
        .find_map(|(event, _)| match event {
            HandoverEvent::AcknowledgeXo3 { sample_tick, .. } => Some(sample_tick),
            _ => None,
        })
        .unwrap();
    *ack -= 1;
    assert!(replay_handover(&wrong_ack.handover).is_err());
    assert!(replay_operating_session(&wrong_ack).is_err());
    let mut missing = report;
    missing.handover.steps[held].state.xo3 = None;
    assert!(replay_operating_session(&missing).is_err());
}

#[test]
fn r12_cannot_start_the_r13_drill() {
    with_maryport_plan(
        RUN,
        None,
        Some(MaryportPilot::SignalledTimetable),
        LiveFeatures::default(),
        false,
        |live| {
            let before = live.snapshot().state;
            assert_eq!(send(live, start()), Outcome::NoAuthority);
            assert_eq!(live.snapshot().state, before);
            assert_eq!(live.snapshot().status, LiveStatus::Ready);
            Ok(())
        },
    )
    .unwrap();
}

fn checkpoint_session(
    run_id: u64,
    exercise: impl FnOnce(&mut MaryportLive<'_, '_>),
) -> OperatingSessionReport {
    let features = LiveFeatures {
        session_recovery: true,
        ..LiveFeatures::default()
    };
    let pilot = Some(MaryportPilot::SignalledTimetable);
    with_maryport_plan(run_id, None, pilot, features, true, |live| {
        exercise(live);
        let saved = live.operating_session_report().unwrap();
        assert_eq!(
            live.operating_checkpoint_revision(),
            Some((run_id, saved.inputs.len()))
        );
        let bytes = serde_json::to_vec(&saved).unwrap();
        Ok(serde_json::from_slice(&bytes).unwrap())
    })
    .unwrap()
}

fn outage_checkpoint() -> OperatingSessionReport {
    checkpoint_session(RUN, |live| {
        assert_eq!(send(live, start()), Outcome::Applied);
        assert_eq!(send(live, restart(RUN)), Outcome::NoAuthority);
        let held = await_proof(live, Xo3Phase::Held);
        assert!(!held.xo3.as_ref().unwrap().yard.online);
        assert_eq!(send(live, restart(RUN)), Outcome::Applied);
    })
}

#[derive(Clone, Copy)]
enum YardFault {
    Jam,
    ConflictingContacts,
}

impl YardFault {
    fn other(self) -> Self {
        match self {
            Self::Jam => Self::ConflictingContacts,
            Self::ConflictingContacts => Self::Jam,
        }
    }

    fn reconnect(self) -> CabRequest {
        let run_id = RUN;
        let client = CAB.into();
        match self {
            Self::Jam => CabRequest::ReconnectXo3Jammed { run_id, client },
            Self::ConflictingContacts => CabRequest::ReconnectXo3Conflict { run_id, client },
        }
    }

    fn repair(self, run_id: u64, epoch: u64) -> CabRequest {
        let client = CAB.into();
        match self {
            Self::Jam => CabRequest::ClearXo3Jam {
                run_id,
                client,
                epoch,
            },
            Self::ConflictingContacts => CabRequest::CorrectXo3Contacts {
                run_id,
                client,
                epoch,
            },
        }
    }

    fn assert_held(self, state: &HandoverState) {
        stopped(state);
        let nodes = state.xo3.as_ref().unwrap();
        assert_eq!(nodes.phase, Xo3Phase::Checking);
        assert!(nodes.standstill_verified && nodes.main.online && nodes.yard.online);
        assert_eq!(nodes.main.sample_tick, Some(state.railway.tick));
        assert_eq!(nodes.main.servo.observed, Indication::Reverse);
        assert_eq!(nodes.main.servo.contacts, [Some(false), Some(true)]);
        assert_eq!(nodes.yard.sample_tick, Some(state.railway.tick));
        let servo = &nodes.yard.servo;
        assert_eq!(servo.commanded, Indication::Reverse);
        match self {
            Self::Jam => {
                assert!(nodes.yard.jammed && !nodes.yard.contact_conflict);
                assert_eq!(servo.position, 75);
                assert_eq!(servo.contacts, [Some(false); 2]);
                assert_eq!(servo.observed, Indication::Unknown);
            }
            Self::ConflictingContacts => {
                assert!(nodes.yard.contact_conflict && !nodes.yard.jammed);
                assert_eq!(servo.position, 100);
                assert_eq!(servo.contacts, [Some(true); 2]);
                assert_eq!(servo.observed, Indication::Conflict);
            }
        }
        assert_eq!(nodes.matching_ticks, 0);
        let yard = signal(state)
            .points
            .iter()
            .find(|point| point.id == "xo3-yard")
            .unwrap();
        assert_eq!(yard.observed, None);
    }
}

fn fault_on_reconnect(live: &mut MaryportLive<'_, '_>, fault: YardFault) -> u64 {
    assert_eq!(send(live, start()), Outcome::Applied);
    assert_ne!(send(live, fault.reconnect()), Outcome::Applied);
    let offline = await_proof(live, Xo3Phase::Held);
    let old = &offline.xo3.as_ref().unwrap().yard;
    assert!(!old.online && !old.jammed && !old.contact_conflict);
    assert_eq!(old.servo.position, 75);
    assert_ne!(send(live, fault.repair(RUN, old.epoch)), Outcome::Applied);
    let denied = live.throttle_apply(match fault {
        YardFault::Jam => HandoverEvent::ReconnectXo3Jammed {},
        YardFault::ConflictingContacts => HandoverEvent::ReconnectXo3Conflict {},
    });
    assert_eq!(denied.outcome, Some(Outcome::NoAuthority));
    assert_eq!(denied.state, offline);

    assert_eq!(send(live, fault.reconnect()), Outcome::Applied);
    let connected = live.snapshot().state;
    stopped(&connected);
    let nodes = connected.xo3.unwrap();
    assert_eq!(nodes.phase, Xo3Phase::Checking);
    assert!(nodes.yard.online);
    assert_eq!(nodes.yard.jammed, matches!(fault, YardFault::Jam));
    assert_eq!(
        nodes.yard.contact_conflict,
        matches!(fault, YardFault::ConflictingContacts)
    );
    let epoch = nodes.yard.epoch;
    assert!(epoch > old.epoch);
    assert_eq!(nodes.main.sample_tick, None);
    assert_eq!(nodes.yard.sample_tick, None);
    assert_ne!(send(live, fault.repair(RUN, epoch)), Outcome::Applied);

    live.tick(Instant::now());
    let held = live.snapshot().state;
    fault.assert_held(&held);
    let report = live.operating_session_report().unwrap();
    assert!(report.handover.steps.iter().any(|step| {
        step.state.railway.tick == held.railway.tick
            && step.state.xo3 == held.xo3
            && step.route_decisions.iter().any(|decision| {
                decision.locomotive == PASSENGER
                    && decision.route.as_deref() == Some("passenger-via-up")
                    && decision.result == ShuntingResult::RouteConflict
            })
    }));

    let restore = CabRequest::RestoreXo3Feedback {
        run_id: RUN,
        client: CAB.into(),
    };
    for request in [
        restore,
        fault.reconnect(),
        fault.other().reconnect(),
        stale(),
        fault.repair(RUN, old.epoch),
        fault.other().repair(RUN, epoch),
        ack(epoch, held.railway.tick),
    ] {
        assert_eq!(send(live, request), Outcome::Unreconciled);
        assert_eq!(live.snapshot().state, held);
    }
    let denied = live.throttle_apply(match fault {
        YardFault::Jam => HandoverEvent::ClearXo3Jam { epoch },
        YardFault::ConflictingContacts => HandoverEvent::CorrectXo3Contacts { epoch },
    });
    assert_eq!(denied.outcome, Some(Outcome::NoAuthority));
    for _ in 0..5 {
        live.tick(Instant::now());
        assert_eq!(live.snapshot().state, held);
    }
    epoch
}

fn replay_yard_fault(fault: YardFault) {
    let exercise = || {
        checkpoint_session(RUN, |live| {
            let epoch = fault_on_reconnect(live, fault);
            let held = live.snapshot().state;
            let position = held.xo3.unwrap().yard.servo.position;
            assert_eq!(send(live, fault.repair(RUN, epoch)), Outcome::Applied);
            let cleared = live.snapshot().state;
            assert_eq!(cleared.xo3.as_ref().unwrap().yard.servo.position, position);
            assert_ne!(send(live, fault.repair(RUN, epoch)), Outcome::Applied);
            assert_eq!(live.snapshot().state, cleared);
            prove_and_acknowledge(live, epoch, held.railway.tick);
            finish(live);
        })
    };
    let report = exercise();
    check_opening_and_completion(&report, 0);
    assert_eq!(exercise(), report);
    assert_eq!(replay_operating_session(&report).unwrap(), report);
    assert_eq!(replay_handover(&report.handover).unwrap(), report.handover);
}

#[test]
fn jammed_xo3_requires_four_new_pairs_then_acknowledgement_under_five_locks() {
    replay_yard_fault(YardFault::Jam);
}

#[test]
fn conflicting_xo3_contacts_require_four_new_pairs_then_acknowledgement_under_five_locks() {
    replay_yard_fault(YardFault::ConflictingContacts);
}

fn restore_yard() -> CabRequest {
    restore_yard_for(RUN)
}

fn restore_yard_for(run_id: u64) -> CabRequest {
    CabRequest::RestoreXo3Feedback {
        run_id,
        client: CAB.into(),
    }
}

fn arm_approach_loss(live: &mut MaryportLive<'_, '_>) -> (u64, u64) {
    assert!(live.command(ack_with_loss(1, 0), Instant::now()).is_err());
    assert_eq!(send(live, start()), Outcome::Applied);
    let held = await_proof(live, Xo3Phase::Held);
    let old = held.xo3.unwrap().yard.epoch;
    let early = ack_with_loss(old, held.railway.tick);
    assert_eq!(send(live, early), Outcome::Unreconciled);
    assert_eq!(send(live, restore_yard()), Outcome::Applied);
    let proved = await_proof(live, Xo3Phase::AwaitingAcknowledgement);
    let nodes = proved.xo3.as_ref().unwrap();
    assert_eq!(nodes.approach_loss, None);
    let epoch = nodes.yard.epoch;
    let sample_tick = proved.railway.tick;
    let event = HandoverEvent::AcknowledgeXo3WithLoss { epoch, sample_tick };
    let denied = live.throttle_apply(event);
    assert_eq!(denied.outcome, Some(Outcome::NoAuthority));
    for request in [
        ack_with_loss(old, sample_tick),
        ack_with_loss(epoch, sample_tick - 1),
    ] {
        assert_eq!(send(live, request), Outcome::Unreconciled);
        assert_eq!(live.snapshot().state, proved);
    }
    let arm = ack_with_loss(epoch, sample_tick);
    assert_eq!(send(live, arm), Outcome::Applied);
    let cleared = live.snapshot().state;
    locked(&cleared);
    assert_eq!(signal(&cleared).aspect, SignalAspect::Green);
    assert_eq!(train(&cleared, SHUNTER).position_mm, 260);
    (epoch, sample_tick)
}

fn stop_on_approach(live: &mut MaryportLive<'_, '_>) -> HandoverState {
    // The head starts 260 mm along Up East. At 180 mm per tick it first
    // comes within 1,200 mm of the 3,486 mm boundary on the twelfth tick.
    for tick in 1..12 {
        live.tick(Instant::now());
        let state = live.snapshot().state;
        locked(&state);
        let head = train(&state, SHUNTER);
        assert_eq!(head.position_mm, 260 + tick * 180);
        assert_eq!(head.speed_mm_per_tick, 180);
        assert_eq!(signal(&state).aspect, SignalAspect::Green);
        let nodes = state.xo3.unwrap();
        assert_eq!(nodes.phase, Xo3Phase::Released);
        assert_eq!(nodes.approach_loss, Some(Xo3ApproachLoss::Armed));
    }
    // The station receives zero immediately. The observed speed falls
    // by the booked 80 mm per tick squared, leaving 946 mm clear.
    for (position, speed) in [(2420, 180), (2520, 100), (2540, 20), (2540, 0)] {
        live.tick(Instant::now());
        let state = live.snapshot().state;
        locked(&state);
        let head = train(&state, SHUNTER);
        assert_eq!(head.block, "up-east");
        assert_eq!(head.position_mm, position);
        assert_eq!(head.speed_mm_per_tick, speed);
        assert_eq!(state.railway.occupancy["xo3-lead"], None);
        assert_eq!(state.leases[SHUNTER].requested_speed_mm_per_tick, 0);
        assert_eq!(signal(&state).aspect, SignalAspect::Red);
        assert!(signal(&state).holds_movement);
        let nodes = state.xo3.as_ref().unwrap();
        assert_eq!(nodes.phase, Xo3Phase::Held);
        assert_eq!(nodes.approach_loss, Some(Xo3ApproachLoss::Tripped));
        assert_eq!(nodes.standstill_verified, speed == 0);
        assert_eq!(nodes.matching_ticks, 0);
        assert_eq!(nodes.main.sample_tick, Some(state.railway.tick));
        assert_eq!(nodes.main.servo.observed, Indication::Reverse);
        assert!(!nodes.yard.online);
        assert_eq!(nodes.yard.sample_tick, None);
        assert_eq!(nodes.yard.servo.contacts, [None; 2]);
        assert_eq!(nodes.yard.servo.observed, Indication::Unknown);
        if speed != 0 {
            assert_eq!(send(live, restore_yard()), Outcome::Unreconciled);
            assert_eq!(live.snapshot().state, state);
        }
    }
    live.snapshot().state
}

fn approach_loss_run() -> OperatingSessionReport {
    checkpoint_session(RUN, |live| {
        let (epoch, sample) = arm_approach_loss(live);
        let held = stop_on_approach(live);
        stopped(&held);
        for request in [
            ack(epoch, sample),
            ack_with_loss(epoch, sample),
            stale(),
            YardFault::Jam.reconnect(),
            YardFault::ConflictingContacts.reconnect(),
        ] {
            assert_eq!(send(live, request), Outcome::Unreconciled);
            live.tick(Instant::now());
            assert_eq!(live.snapshot().state, held);
        }
        assert_eq!(send(live, restore_yard()), Outcome::Applied);
        prove_and_acknowledge(live, epoch, held.railway.tick);
        finish(live);
    })
}

#[test]
fn xo3_proof_loss_after_proceed_stops_short_then_replays_all_eight_moves() {
    let report = approach_loss_run();
    check_opening_and_completion(&report, 0);
    let steps = &report.handover.steps;
    let loss = steps
        .iter()
        .find(|step| {
            let nodes = step.state.xo3.as_ref();
            nodes.is_some_and(|pair| pair.approach_loss == Some(Xo3ApproachLoss::Tripped))
        })
        .unwrap();
    let stop = ShuntingCommand::SetSpeed {
        locomotive: SHUNTER.into(),
        speed_mm_per_tick: 0,
    };
    assert!(loss.commands.contains(&stop));
    assert!(loss.acknowledgements.contains(&stop));
    assert!(steps.iter().any(|step| {
        step.state.railway.tick == loss.state.railway.tick
            && step.route_decisions.iter().any(|decision| {
                decision.locomotive == PASSENGER
                    && decision.route.as_deref() == Some("passenger-via-up")
                    && decision.result == ShuntingResult::RouteConflict
            })
    }));
    assert_eq!(approach_loss_run(), report);
    assert_eq!(replay_handover(&report.handover).unwrap(), report.handover);
    assert_eq!(replay_operating_session(&report).unwrap(), report);
}

#[test]
fn xo3_replay_rejects_missing_approach_loss_and_reused_clearance() {
    let report = approach_loss_run();
    let accepted = |armed| {
        report
            .handover
            .scenario
            .events
            .iter()
            .zip(&report.handover.steps)
            .position(|(event, step)| {
                step.outcome == Some(Outcome::Applied)
                    && match event {
                        HandoverEvent::AcknowledgeXo3WithLoss { .. } => armed,
                        HandoverEvent::AcknowledgeXo3 { .. } => !armed,
                        _ => false,
                    }
            })
            .unwrap()
    };
    let first = accepted(true);
    let second = accepted(false);
    assert!(first < second);
    let events = &report.handover.scenario.events;
    let HandoverEvent::AcknowledgeXo3WithLoss { epoch, sample_tick } = events[first] else {
        unreachable!();
    };
    let old = HandoverEvent::AcknowledgeXo3 { epoch, sample_tick };
    // Alter the cab input and low-level event together. The first change
    // removes the fault. The second reuses the pre-fault epoch and tick.
    for index in [first, second] {
        let mut forged = report.clone();
        let original = OperatingSessionInput::Control {
            event: events[index].clone(),
        };
        let input = forged.inputs.iter().position(|i| *i == original).unwrap();
        forged.inputs[input] = OperatingSessionInput::Control { event: old.clone() };
        forged.handover.scenario.events[index] = old.clone();
        assert!(replay_handover(&forged.handover).is_err());
        assert!(replay_operating_session(&forged).is_err());
    }
}

fn restart_with_yard_fault(fault: YardFault) {
    let saved = checkpoint_session(RUN, |live| {
        fault_on_reconnect(live, fault);
    });
    let run_id = RUN + 1;
    let restored = checkpoint_session(run_id, |live| {
        let mut false_proof = saved.clone();
        let state = &mut false_proof.handover.steps.last_mut().unwrap().state;
        let servo = &mut state.xo3.as_mut().unwrap().yard.servo;
        servo.contacts = [Some(false), Some(true)];
        servo.observed = Indication::Reverse;
        assert!(replay_operating_session(&false_proof).is_err());

        let mut forged = saved.clone();
        let last = &mut forged.handover.steps.last_mut().unwrap().state;
        let yard = &mut last.xo3.as_mut().unwrap().yard;
        let old_epoch = yard.epoch;
        match fault {
            YardFault::Jam => yard.jammed = false,
            YardFault::ConflictingContacts => yard.contact_conflict = false,
        }
        assert!(replay_handover(&forged.handover).is_err());
        assert!(replay_operating_session(&forged).is_err());
        assert!(live.restore_operating_checkpoint(&forged).is_err());
        assert_eq!(live.snapshot().status, LiveStatus::Ready);

        // Restoring the link after restart cannot repair a physical fault.
        restart_and_sample(live, &saved, 0);
        live.tick(Instant::now());
        let held = live.snapshot().state;
        fault.assert_held(&held);
        assert!(held.recovery_required);
        let epoch = held.xo3.as_ref().unwrap().yard.epoch;
        let stale = fault.repair(run_id, old_epoch);
        let wrong = fault.other().repair(run_id, epoch);
        for request in [stale, wrong] {
            assert_eq!(send(live, request), Outcome::Unreconciled);
            assert_eq!(live.snapshot().state, held);
        }
        reject_shortcuts(live);
        let clear = fault.repair(run_id, epoch);
        assert_eq!(send(live, clear), Outcome::Applied);
        let ready = await_proof(live, Xo3Phase::AwaitingAcknowledgement);
        assert_eq!(ready.railway.tick, held.railway.tick + 4);
        assert!(ready.session_recovery.unwrap().ready());
        let request = CabRequest::AcknowledgeXo3 {
            run_id,
            client: CAB.into(),
            epoch: ready.xo3.unwrap().yard.epoch,
            sample_tick: ready.railway.tick,
        };
        assert_eq!(send(live, request), Outcome::Applied);
        finish(live);
    });
    check_opening_and_completion(&restored, 1);
    assert_eq!(replay_operating_session(&restored).unwrap(), restored);
}

#[test]
fn xo3_restart_retains_the_jam_and_rejects_a_forged_clearance() {
    restart_with_yard_fault(YardFault::Jam);
}

#[test]
fn xo3_restart_retains_conflicting_contacts_and_rejects_a_forged_correction() {
    restart_with_yard_fault(YardFault::ConflictingContacts);
}

#[test]
fn xo3_weather_replays_across_restart_without_changing_movement_or_authority() {
    let saved = checkpoint_session(RUN, |live| {
        let ready = live.snapshot().layout_effects.unwrap();
        assert_eq!(ready.radio_policy, LayoutRadioPolicy::WeatherOnly);
        assert_eq!(ready.operating_date.as_deref(), Some("2026-03-21"));
        assert_eq!(ready.minute_of_day, 16 * 60 + 30);
        assert_eq!(ready.utc_offset_minutes, Some(0));
        assert_eq!(ready.weather, LayoutWeather::Clear);
        assert_eq!(send(live, start()), Outcome::Applied);
        let held = await_proof(live, Xo3Phase::Held);
        let winter = CabRequest::SetSeason {
            run_id: RUN,
            client: CAB.into(),
            season: LayoutSeason::Winter,
        };
        let summer = CabRequest::SetOperatingDate {
            run_id: RUN,
            client: CAB.into(),
            date: "2026-06-21".into(),
        };
        let rain = CabRequest::SetWeather {
            run_id: RUN,
            client: CAB.into(),
            weather: LayoutWeather::Rain,
        };
        assert_eq!(send(live, winter), Outcome::Applied);
        assert_eq!(live.snapshot().state, held);
        let preset = live.snapshot().layout_effects.unwrap();
        assert_eq!(preset.operating_date.as_deref(), Some("2026-12-21"));
        for request in [summer, rain] {
            assert_eq!(send(live, request), Outcome::Applied);
            assert_eq!(live.snapshot().state, held);
        }
        let weather = live.snapshot().layout_effects.unwrap();
        let minute = u64::from(ready.minute_of_day) + 10 * held.railway.tick;
        assert_eq!(u64::from(weather.minute_of_day), minute);
        assert_eq!(weather.weather, LayoutWeather::Rain);
        assert_eq!(weather.operating_date.as_deref(), Some("2026-06-21"));
        assert_eq!(weather.utc_offset_minutes, Some(60));
        let report = live.operating_session_report().unwrap();
        assert_eq!(report.layout_effects.as_ref(), Some(&weather));
        assert_eq!(
            weather.daylight,
            Some(LayoutDaylight {
                season: LayoutSeason::Summer,
                first_light: 3 * 60 + 39,
                sunrise: 4 * 60 + 37,
                sunset: 21 * 60 + 55,
                last_light: 22 * 60 + 52,
            })
        );
    });
    let unchanged = checkpoint_session(RUN, |live| {
        assert_eq!(send(live, start()), Outcome::Applied);
        await_proof(live, Xo3Phase::Held);
    });
    assert_eq!(saved.handover, unchanged.handover);
    assert_eq!(saved.operating_session, unchanged.operating_session);
    assert_eq!(replay_operating_session(&saved).unwrap(), saved);

    let restarted = checkpoint_session(RUN + 1, |live| {
        let mut dry = saved.clone();
        dry.layout_effects.as_mut().unwrap().weather = LayoutWeather::Clear;
        let mut wrong_date = saved.clone();
        wrong_date.layout_effects.as_mut().unwrap().operating_date = Some("2026-06-20".into());
        for damaged in [dry, wrong_date] {
            assert!(replay_operating_session(&damaged).is_err());
            assert!(live.restore_operating_checkpoint(&damaged).is_err());
            assert_eq!(live.snapshot().status, LiveStatus::Ready);
            assert_eq!(live.operating_checkpoint_revision(), None);
        }
        live.restore_operating_checkpoint(&saved).unwrap();
        let restored = live.snapshot();
        stopped(&restored.state);
        assert!(restored.state.recovery_required);
        assert_eq!(restored.layout_effects, saved.layout_effects);
    });
    assert_eq!(replay_operating_session(&restarted).unwrap(), restarted);
}

fn reject_shortcuts(live: &mut MaryportLive<'_, '_>) {
    let before = live.snapshot();
    let run_id = before.run_id;
    assert_eq!(send(live, restart(run_id)), Outcome::NoAuthority);
    let hold = before.state.session_recovery.as_ref().unwrap();
    let poll = CabRequest::SampleSessionRecovery {
        run_id,
        client: CAB.into(),
        hold_id: hold.id,
        sample_id: hold.feedback_floor + 1,
    };
    let generic_ack = CabRequest::AcknowledgeSessionRecovery {
        run_id,
        client: CAB.into(),
        hold_id: hold.id,
    };
    let stale = CabRequest::TestStaleXo3Feedback {
        run_id,
        client: CAB.into(),
    };
    for request in [poll, generic_ack, stale] {
        assert_eq!(send(live, request), Outcome::Unreconciled);
        assert_eq!(live.snapshot().state, before.state);
    }
    live.tick(Instant::now());
    assert_eq!(live.snapshot().state, before.state);
}

fn restart_and_sample(live: &mut MaryportLive<'_, '_>, saved: &OperatingSessionReport, pairs: u8) {
    let previous = &saved.handover.steps.last().unwrap().state;
    let old = previous.xo3.as_ref().unwrap();
    live.restore_operating_checkpoint(saved).unwrap();
    let restart = live.snapshot();
    let run_id = restart.run_id;
    let state = &restart.state;
    stopped(state);
    assert_eq!(state.railway.locks, previous.railway.locks);
    assert_eq!(state.railway.tick, previous.railway.tick);
    assert!(state.recovery_required);
    let hold = state.session_recovery.as_ref().unwrap();
    assert_eq!(hold.reason, SessionRecoveryReason::Restart);
    assert!(!hold.standstill_verified && !hold.points_ready && !hold.detectors_ready);
    let nodes = state.xo3.as_ref().unwrap();
    assert_eq!(nodes.phase, Xo3Phase::Held);
    assert!(nodes.main.online && !nodes.yard.online);
    assert_eq!(nodes.yard.jammed, old.yard.jammed);
    assert_eq!(nodes.yard.contact_conflict, old.yard.contact_conflict);
    assert!(!nodes.standstill_verified);
    assert_eq!(nodes.matching_ticks, 0);
    assert!(nodes.main.epoch > old.main.epoch);
    assert!(nodes.yard.epoch > old.yard.epoch);
    for end in [&nodes.main, &nodes.yard] {
        assert_eq!(end.sample_tick, None);
        assert_eq!(end.servo.observed, Indication::Unknown);
        assert_eq!(end.servo.contacts, [None; 2]);
    }

    assert!(live.command(stale(), Instant::now()).is_err());
    assert_ne!(send(live, restore_yard_for(run_id)), Outcome::Applied);
    live.tick(Instant::now());
    let offline = live.snapshot().state;
    stopped(&offline);
    let single = offline.xo3.as_ref().unwrap();
    assert!(single.standstill_verified);
    assert_eq!(single.main.sample_tick, Some(offline.railway.tick));
    assert_eq!(single.main.servo.observed, Indication::Reverse);
    assert_eq!(single.yard.sample_tick, None);
    assert!(!single.yard.online);
    prove_after_restart(live, hold.id, pairs);
}

fn prove_after_restart(live: &mut MaryportLive<'_, '_>, hold_id: usize, pairs: u8) {
    reject_shortcuts(live);

    let run_id = live.snapshot().run_id;
    assert_eq!(send(live, restore_yard_for(run_id)), Outcome::Applied);
    let initial = live.snapshot().state;
    let checking = initial.xo3.unwrap();
    assert_eq!(checking.matching_ticks, 0);
    assert_eq!(checking.main.sample_tick, None);
    assert_eq!(checking.yard.sample_tick, None);
    for count in 1..=pairs {
        live.tick(Instant::now());
        let sample = live.snapshot().state;
        stopped(&sample);
        assert!(sample.recovery_required);
        assert_eq!(sample.railway.tick, initial.railway.tick + u64::from(count));
        let proof = sample.session_recovery.unwrap();
        assert_eq!(proof.id, hold_id);
        assert_eq!(proof.ready(), count == 4);
        let nodes = sample.xo3.unwrap();
        assert_eq!(nodes.matching_ticks, count);
        for end in [&nodes.main, &nodes.yard] {
            assert_eq!(end.sample_tick, Some(sample.railway.tick));
            assert_eq!(end.servo.observed, Indication::Reverse);
            assert_eq!(end.servo.contacts, [Some(false), Some(true)]);
        }
        if count < 4 {
            assert_eq!(nodes.phase, Xo3Phase::Checking);
            let early = CabRequest::AcknowledgeXo3 {
                run_id,
                client: CAB.into(),
                epoch: nodes.yard.epoch,
                sample_tick: sample.railway.tick,
            };
            assert_ne!(send(live, early), Outcome::Applied);
        } else {
            assert_eq!(nodes.phase, Xo3Phase::AwaitingAcknowledgement);
            reject_shortcuts(live);
        }
    }
}

fn restarted_run() -> OperatingSessionReport {
    let outage = outage_checkpoint();
    // Interrupt recovery both partway through proving and just before the cab
    // would acknowledge a fully proved route. Neither checkpoint grants a move.
    let partial = checkpoint_session(RUN + 1, |live| restart_and_sample(live, &outage, 3));
    let ready = checkpoint_session(RUN + 2, |live| restart_and_sample(live, &partial, 4));
    checkpoint_session(RUN + 3, |live| {
        restart_and_sample(live, &ready, 4);
        let old = &ready.handover.steps.last().unwrap().state;
        let proved = live.snapshot().state;
        let current = proved.xo3.as_ref().unwrap().yard.epoch;
        let tick = proved.railway.tick;
        let request = |epoch, sample_tick| CabRequest::AcknowledgeXo3 {
            run_id: RUN + 3,
            client: CAB.into(),
            epoch,
            sample_tick,
        };
        let expired = old.xo3.as_ref().unwrap().yard.epoch;
        let old_cab = CabRequest::AcknowledgeXo3 {
            run_id: RUN + 2,
            client: CAB.into(),
            epoch: current,
            sample_tick: tick,
        };
        assert!(live.command(old_cab, Instant::now()).is_err());
        assert_ne!(send(live, request(expired, tick)), Outcome::Applied);
        let previous = request(current, old.railway.tick);
        assert_ne!(send(live, previous), Outcome::Applied);
        assert_eq!(live.snapshot().state, proved);
        assert_eq!(send(live, request(current, tick)), Outcome::Applied);
        let cleared = live.snapshot().state;
        locked(&cleared);
        assert!(!cleared.recovery_required);
        assert!(cleared.session_recovery.is_none());
        assert_eq!(signal(&cleared).aspect, SignalAspect::Green);
        assert_eq!(cleared.xo3.unwrap().phase, Xo3Phase::Released);
        finish(live);
    })
}

#[test]
fn xo3_restart_discards_partial_and_complete_proof_before_replaying_all_eight_moves() {
    let report = restarted_run();
    check_opening_and_completion(&report, 3);
    assert_eq!(restarted_run(), report);
    assert_eq!(replay_operating_session(&report).unwrap(), report);
    assert_eq!(replay_handover(&report.handover).unwrap(), report.handover);
}

#[test]
fn xo3_restart_rejects_a_missing_lock_or_carried_over_proof_without_partial_restore() {
    let outage = outage_checkpoint();
    let saved = checkpoint_session(RUN + 1, |live| restart_and_sample(live, &outage, 4));
    let mut missing = saved.clone();
    let last = &mut missing.handover.steps.last_mut().unwrap().state;
    last.railway.locks.remove("point:xo3-yard").unwrap();
    let mut forged = saved.clone();
    let restart = &mut forged.handover.steps[outage.handover.steps.len()].state;
    let nodes = restart.xo3.as_mut().unwrap();
    assert_eq!(nodes.main.sample_tick, None);
    let old = &outage.handover.steps.last().unwrap().state;
    nodes.main = old.xo3.as_ref().unwrap().main.clone();
    checkpoint_session(RUN + 2, |live| {
        for damaged in [missing, forged] {
            assert!(replay_operating_session(&damaged).is_err());
            assert!(live.restore_operating_checkpoint(&damaged).is_err());
            assert_eq!(live.snapshot().status, LiveStatus::Ready);
            assert_eq!(live.operating_checkpoint_revision(), None);
        }
        live.restore_operating_checkpoint(&saved).unwrap();
        stopped(&live.snapshot().state);
    });
}

#[test]
fn xo3_braking_restart_needs_session_recovery_even_with_four_fresh_pairs() {
    let pilot = Some(MaryportPilot::SignalledTimetable);
    with_maryport_plan(RUN, None, pilot, LiveFeatures::default(), true, |live| {
        assert_eq!(send(live, start()), Outcome::Applied);
        await_proof(live, Xo3Phase::Held);
        assert_eq!(send(live, restore_yard()), Outcome::Applied);
        let proved = await_proof(live, Xo3Phase::AwaitingAcknowledgement);
        let epoch = proved.xo3.as_ref().unwrap().yard.epoch;
        let request = ack_with_restart(epoch, proved.railway.tick);
        assert_eq!(send(live, request), Outcome::NoAuthority);
        assert!(!live.xo3_braking_restart_pending());
        assert_eq!(live.snapshot().state, proved);
        Ok(())
    })
    .unwrap();
}

#[test]
fn xo3_interruption_cannot_be_armed_from_a_recovery_hold_or_fire_at_rest() {
    let saved = outage_checkpoint();
    checkpoint_session(RUN + 1, |live| {
        restart_and_sample(live, &saved, 4);
        let proved = live.snapshot();
        let request = CabRequest::AcknowledgeXo3WithRestart {
            run_id: proved.run_id,
            client: CAB.into(),
            epoch: proved.state.xo3.as_ref().unwrap().yard.epoch,
            sample_tick: proved.state.railway.tick,
        };
        assert_eq!(send(live, request), Outcome::NoAuthority);
        assert_eq!(live.snapshot().state, proved.state);
    });
    // Let the clock continue without the HTTP owner taking the interruption.
    // A later stationary hold must never be mistaken for the moving checkpoint.
    checkpoint_session(RUN, |live| {
        assert_eq!(send(live, start()), Outcome::Applied);
        await_proof(live, Xo3Phase::Held);
        assert_eq!(send(live, restore_yard()), Outcome::Applied);
        let proved = await_proof(live, Xo3Phase::AwaitingAcknowledgement);
        let arm = ack_with_restart(proved.xo3.unwrap().yard.epoch, proved.railway.tick);
        assert_eq!(send(live, arm), Outcome::Applied);
        stopped(&stop_on_approach(live));
        assert!(!live.xo3_braking_restart_pending());
    });
}

fn braking_checkpoint() -> OperatingSessionReport {
    checkpoint_session(RUN, |live| {
        assert_eq!(send(live, start()), Outcome::Applied);
        let held = await_proof(live, Xo3Phase::Held);
        let early = ack_with_restart(held.xo3.unwrap().yard.epoch, held.railway.tick);
        assert_eq!(send(live, early), Outcome::Unreconciled);
        assert_eq!(send(live, restore_yard()), Outcome::Applied);
        let proved = await_proof(live, Xo3Phase::AwaitingAcknowledgement);
        let epoch = proved.xo3.as_ref().unwrap().yard.epoch;
        let stale = ack_with_restart(epoch, proved.railway.tick - 1);
        assert_eq!(send(live, stale), Outcome::Unreconciled);
        assert!(!live.xo3_braking_restart_pending());
        assert_eq!(live.snapshot().state, proved);
        let arm = ack_with_restart(epoch, proved.railway.tick);
        assert_eq!(send(live, arm), Outcome::Applied);
        let cleared = live.snapshot().state;
        assert_eq!(signal(&cleared).aspect, SignalAspect::Green);

        // The head starts at 260 mm. Twelve ticks at 180 mm/tick reach
        // 2,420 mm. One braking tick at 100 mm/tick precedes interruption.
        for _ in 0..12 {
            assert!(!live.xo3_braking_restart_pending());
            live.tick(Instant::now());
        }
        let loss = live.snapshot().state;
        assert!(live.xo3_braking_restart_pending());
        assert_eq!(train(&loss, SHUNTER).position_mm, 2420);
        assert_eq!(train(&loss, SHUNTER).speed_mm_per_tick, 180);
        assert_eq!(loss.leases[SHUNTER].requested_speed_mm_per_tick, 0);
        assert_eq!(signal(&loss).aspect, SignalAspect::Red);
        live.tick(Instant::now());
        let moving = live.snapshot().state;
        assert!(live.xo3_braking_restart_pending());
        locked(&moving);
        assert_eq!(train(&moving, SHUNTER).position_mm, 2520);
        assert_eq!(train(&moving, SHUNTER).speed_mm_per_tick, 100);
        assert_eq!(moving.leases[SHUNTER].requested_speed_mm_per_tick, 0);
        assert_eq!(send(live, restart(RUN)), Outcome::NoAuthority);
        assert_eq!(live.snapshot().state, moving);
    })
}

fn braking_restart_run() -> OperatingSessionReport {
    let saved = braking_checkpoint();
    let previous = &saved.handover.steps.last().unwrap().state;
    let old = previous.xo3.as_ref().unwrap();
    let run_id = RUN + 1;
    checkpoint_session(run_id, |live| {
        live.restore_operating_checkpoint(&saved).unwrap();
        let restart = live.snapshot();
        assert!(!live.xo3_braking_restart_pending());
        assert_eq!(restart.layout_effects, saved.layout_effects);
        let hold = restart.state.session_recovery.unwrap();
        assert_eq!(hold.reason, SessionRecoveryReason::Restart);
        assert_eq!(hold.started_tick, previous.railway.tick);
        assert!(!hold.standstill_verified && !hold.station_ready);
        assert!(!hold.detectors_ready && !hold.points_ready);
        let reset = restart.state.xo3.unwrap();
        assert!(reset.main.epoch > old.main.epoch);
        assert!(reset.yard.epoch > old.yard.epoch);
        assert_eq!(reset.main.sample_tick, None);
        assert_eq!(reset.main.servo.observed, Indication::Unknown);

        // At 2,540 mm the head first has residual speed. Only a second
        // observation at the same coordinate confirms standstill.
        for (offset, position, speed) in [(0, 2520, 100), (1, 2540, 20), (2, 2540, 0)] {
            let state = live.snapshot().state;
            locked(&state);
            assert!(state.recovery_required);
            assert_eq!(state.railway.tick, hold.started_tick + offset);
            assert_eq!(state.railway.locks, previous.railway.locks);
            let occupancy = &state.railway.occupancy;
            assert_eq!(occupancy["up-east"].as_deref(), Some(SHUNTER));
            assert_eq!(occupancy["xo3-lead"], None);
            assert_eq!(occupancy["goods-siding"], None);
            assert_eq!(signal(&state).aspect, SignalAspect::Red);
            assert!(signal(&state).holds_movement);
            let head = train(&state, SHUNTER);
            assert_eq!(head.block, "up-east");
            assert_eq!(head.position_mm, position);
            assert_eq!(head.speed_mm_per_tick, speed);
            assert_eq!(state.leases[SHUNTER].requested_speed_mm_per_tick, 0);
            let nodes = state.xo3.as_ref().unwrap();
            assert_eq!(nodes.phase, Xo3Phase::Held);
            assert_eq!(nodes.approach_loss, Some(Xo3ApproachLoss::Tripped));
            assert_eq!(nodes.standstill_verified, speed == 0);
            assert_eq!(nodes.matching_ticks, 0);
            assert!(!nodes.yard.online);
            assert_eq!(nodes.yard.sample_tick, None);
            assert_eq!(nodes.yard.servo.observed, Indication::Unknown);
            if speed != 0 {
                let restore = restore_yard_for(run_id);
                assert_eq!(send(live, restore), Outcome::Unreconciled);
                assert_eq!(live.snapshot().state, state);
                live.tick(Instant::now());
            }
        }
        prove_after_restart(live, hold.id, 4);
        let proved = live.snapshot().state;
        let evidence = proved.session_recovery.as_ref().unwrap();
        assert_eq!(evidence.feedback_floor, hold.feedback_floor + 1);
        assert!(evidence.standstill_verified && evidence.station_ready);
        assert!(evidence.detectors_ready && evidence.points_ready);
        let current = proved.xo3.as_ref().unwrap().yard.epoch;
        let tick = proved.railway.tick;
        let request = |epoch, sample_tick| CabRequest::AcknowledgeXo3 {
            run_id,
            client: CAB.into(),
            epoch,
            sample_tick,
        };
        assert!(live.command(ack(current, tick), Instant::now()).is_err());
        let expired = request(old.yard.epoch, tick);
        assert_eq!(send(live, expired), Outcome::Unreconciled);
        let delayed = request(current, previous.railway.tick);
        assert_eq!(send(live, delayed), Outcome::Unreconciled);
        assert_eq!(live.snapshot().state, proved);
        assert_eq!(send(live, request(current, tick)), Outcome::Applied);
        let cleared = live.snapshot().state;
        locked(&cleared);
        assert!(!cleared.recovery_required);
        assert_eq!(signal(&cleared).aspect, SignalAspect::Green);
        assert_eq!(train(&cleared, SHUNTER).position_mm, 2540);
        assert_eq!(train(&cleared, SHUNTER).speed_mm_per_tick, 0);
        finish(live);
    })
}

#[test]
fn xo3_braking_restart_preserves_momentum_and_replays_all_eight_moves() {
    let report = braking_restart_run();
    check_opening_and_completion(&report, 1);
    assert_eq!(braking_restart_run(), report);
    assert_eq!(replay_operating_session(&report).unwrap(), report);
    assert_eq!(replay_handover(&report.handover).unwrap(), report.handover);
}

#[test]
fn xo3_second_restart_drops_three_pairs_from_the_braking_recovery() {
    let moving = braking_checkpoint();
    let partial = checkpoint_session(RUN + 1, |live| {
        live.restore_operating_checkpoint(&moving).unwrap();
        let hold = live.snapshot().state.session_recovery.unwrap();
        live.tick(Instant::now());
        live.tick(Instant::now());
        prove_after_restart(live, hold.id, 3);
    });
    let recovered = checkpoint_session(RUN + 2, |live| {
        restart_and_sample(live, &partial, 4);
        let state = live.snapshot().state;
        stopped(&state);
        assert_eq!(train(&state, SHUNTER).position_mm, 2540);
        assert!(state.session_recovery.unwrap().ready());
        assert!(!live.xo3_braking_restart_pending());
    });
    assert_eq!(replay_operating_session(&recovered).unwrap(), recovered);
}

#[test]
fn xo3_braking_restart_rejects_damaged_locks_proof_and_journal() {
    let saved = braking_checkpoint();
    let mut missing = saved.clone();
    let last = &mut missing.handover.steps.last_mut().unwrap().state;
    last.railway.locks.remove("block:xo3-lead").unwrap();
    let mut forged = saved.clone();
    let last = &mut forged.handover.steps.last_mut().unwrap().state;
    last.xo3.as_mut().unwrap().standstill_verified = true;
    let mut altered = checkpoint_session(RUN + 1, |live| {
        live.restore_operating_checkpoint(&saved).unwrap();
    });
    // A zero station demand must not overwrite the retained speed observation.
    let mut reset = altered.clone();
    let last = &mut reset.handover.steps.last_mut().unwrap().state;
    let trains = &mut last.railway.locomotives;
    let shunter = trains.iter_mut().find(|train| train.id == SHUNTER).unwrap();
    assert_eq!(shunter.speed_mm_per_tick, 100);
    shunter.speed_mm_per_tick = 0;
    // Replace the restart with a command station fault in both event streams.
    // The recorded restart hold must still expose this alteration.
    let fault = SessionRecoveryReason::CommandStation;
    let input = altered.inputs.last_mut().unwrap();
    assert_eq!(*input, OperatingSessionInput::RestartSession);
    *input = OperatingSessionInput::InjectSessionFault { fault };
    let event = altered.handover.scenario.events.last_mut().unwrap();
    *event = HandoverEvent::HoldSession { reason: fault };
    checkpoint_session(RUN + 2, |live| {
        for damaged in [missing, forged, reset, altered] {
            assert!(replay_handover(&damaged.handover).is_err());
            assert!(replay_operating_session(&damaged).is_err());
            assert!(live.restore_operating_checkpoint(&damaged).is_err());
            assert_eq!(live.snapshot().status, LiveStatus::Ready);
            assert_eq!(live.operating_checkpoint_revision(), None);
        }
        live.restore_operating_checkpoint(&saved).unwrap();
        locked(&live.snapshot().state);
    });
}

#[test]
fn restart_during_passenger_realignment_needs_contacts_instead_of_the_normal_command() {
    let changing = checkpoint_session(RUN, |live| {
        assert_eq!(send(live, start()), Outcome::Applied);
        await_proof(live, Xo3Phase::Held);
        let restore = CabRequest::RestoreXo3Feedback {
            run_id: RUN,
            client: CAB.into(),
        };
        assert_eq!(send(live, restore), Outcome::Applied);
        let proved = await_proof(live, Xo3Phase::AwaitingAcknowledgement);
        let epoch = proved.xo3.unwrap().yard.epoch;
        assert_eq!(
            send(live, ack(epoch, proved.railway.tick)),
            Outcome::Applied
        );
        for _ in 0..450 {
            live.tick(Instant::now());
            let state = live.snapshot().state;
            if train(&state, PASSENGER).active_route.is_some() {
                assert_eq!(state.railway.points["xo3-main"], PointPosition::Normal);
                let main = state.xo3.unwrap().main;
                assert_eq!(main.servo.commanded, Indication::Normal);
                assert_eq!(main.servo.position, 100);
                return;
            }
        }
        panic!("passenger not booked after the wagon cleared");
    });
    let restored = checkpoint_session(RUN + 1, |live| {
        live.restore_operating_checkpoint(&changing).unwrap();
        let before = live.snapshot().state;
        let hold_id = before.session_recovery.unwrap().id;
        let poll = |sample_id| CabRequest::SampleSessionRecovery {
            run_id: RUN + 1,
            client: CAB.into(),
            hold_id,
            sample_id,
        };
        for sample in 1..=4 {
            live.tick(Instant::now());
            let state = live.snapshot().state;
            assert_eq!(state.railway.locks, before.railway.locks);
            assert_eq!(train(&state, PASSENGER).speed_mm_per_tick, 0);
            let main = state.xo3.unwrap().main;
            assert_eq!(main.sample_tick, Some(state.railway.tick));
            if sample < 4 {
                assert_eq!(main.servo.observed, Indication::Unknown);
                assert_eq!(send(live, poll(sample)), Outcome::Unreconciled);
            } else {
                assert_eq!(main.servo.observed, Indication::Normal);
                assert_eq!(send(live, poll(sample)), Outcome::Applied);
            }
        }
        let resume = CabRequest::AcknowledgeSessionRecovery {
            run_id: RUN + 1,
            client: CAB.into(),
            hold_id,
        };
        assert_eq!(send(live, resume), Outcome::Applied);
        finish(live);
    });
    check_opening_and_completion(&restored, 0);
    assert_eq!(replay_operating_session(&restored).unwrap(), restored);
}

#[test]
fn a_second_fault_and_an_emergency_stop_retire_the_previous_xo3_acknowledgement() {
    let outage = outage_checkpoint();
    let run_id = RUN + 1;
    let report = checkpoint_session(run_id, |live| {
        restart_and_sample(live, &outage, 4);
        let first = live.snapshot().state;
        let previous = first.xo3.unwrap();
        let fault = CabRequest::InjectSessionFault {
            run_id,
            client: CAB.into(),
            fault: SessionRecoveryReason::CommandStation,
        };
        assert_eq!(send(live, fault), Outcome::Applied);
        let lost = live.snapshot().state;
        stopped(&lost);
        assert!(!lost.session_recovery.unwrap().ready());
        let reset = lost.xo3.unwrap();
        assert_eq!(reset.phase, Xo3Phase::Held);
        assert!(reset.main.epoch > previous.main.epoch);
        assert!(reset.yard.epoch > previous.yard.epoch);
        assert!(!reset.yard.online);
        live.tick(Instant::now());
        let restore = CabRequest::RestoreXo3Feedback {
            run_id,
            client: CAB.into(),
        };
        assert_eq!(send(live, restore), Outcome::Applied);
        let ready = await_proof(live, Xo3Phase::AwaitingAcknowledgement);
        let request = |epoch, sample_tick| CabRequest::AcknowledgeXo3 {
            run_id,
            client: CAB.into(),
            epoch,
            sample_tick,
        };
        let tick = ready.railway.tick;
        let epoch = ready.xo3.unwrap().yard.epoch;
        let old_poll = ready.session_recovery.unwrap().feedback_floor;
        let expired = request(previous.yard.epoch, tick);
        assert_eq!(send(live, expired), Outcome::Unreconciled);

        let stop = CabRequest::EmergencyStop {
            run_id,
            client: CAB.into(),
        };
        assert_eq!(send(live, stop), Outcome::Applied);
        assert_eq!(send(live, request(epoch, tick)), Outcome::Unreconciled);
        live.tick(Instant::now());
        let held = live.snapshot().state;
        stopped(&held);
        let hold = held.session_recovery.unwrap();
        assert!(hold.ready());
        assert_eq!(hold.feedback_floor, old_poll + 1);
        let reset = CabRequest::ResetEmergencyStop {
            run_id,
            client: CAB.into(),
            stop_id: held.emergency_stop_id.unwrap(),
        };
        assert_eq!(send(live, reset), Outcome::Applied);
        assert_eq!(send(live, request(epoch, tick)), Outcome::Unreconciled);
        stopped(&live.snapshot().state);
        let current = request(epoch, held.railway.tick);
        assert_eq!(send(live, current), Outcome::Applied);
        locked(&live.snapshot().state);
        assert!(!live.snapshot().state.recovery_required);
    });
    assert_eq!(replay_operating_session(&report).unwrap(), report);
}
