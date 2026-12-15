use std::time::Instant;

use model_railway_control::{
    handover::{EmergencyStopState, HandoverState, Outcome, Owner, SignalAspect, replay_handover},
    maryport_live::{
        CabRequest, LiveFeatures, LiveStatus, MaryportLive, MaryportPilot, PhysicsPreset,
        SessionRecoveryReason, replay_operating_session, with_maryport_live_features,
        with_maryport_live_pilot,
    },
    shunting::ShuntingObservation,
    timetable::MovementStatus,
};

const RUN: u64 = 1;
const CAB: &str = "emergency-desk";

fn start(live: &mut MaryportLive<'_, '_>, now: Instant) -> Result<(), String> {
    let request = CabRequest::Start {
        run_id: RUN,
        client: CAB.into(),
    };
    assert_eq!(live.command(request, now)?, Outcome::Applied);
    Ok(())
}

fn until(
    live: &mut MaryportLive<'_, '_>,
    now: Instant,
    ready: impl Fn(&HandoverState) -> bool,
) -> HandoverState {
    for _ in 0..100 {
        let state = live.snapshot().state;
        if ready(&state) {
            return state;
        }
        live.tick(now);
    }
    panic!("expected Maryport state not reached");
}

fn reset(stop_id: usize) -> CabRequest {
    CabRequest::ResetEmergencyStop {
        run_id: RUN,
        client: CAB.into(),
        stop_id,
    }
}

fn stop(live: &mut MaryportLive<'_, '_>, now: Instant) -> Result<usize, String> {
    let request = CabRequest::EmergencyStop {
        run_id: RUN,
        client: CAB.into(),
    };
    assert_eq!(live.command(request, now)?, Outcome::Applied);
    let state = live.snapshot().state;
    let id = state.emergency_stop_id.expect("latched stop");
    assert_eq!(state.emergency_stop, Some(EmergencyStopState::Stopping));
    assert_eq!(live.command(reset(id), now)?, Outcome::Unreconciled);
    Ok(id)
}

fn assert_protected(state: &HandoverState, before: &HandoverState) {
    assert!(!before.railway.locks.is_empty());
    assert_eq!(state.railway.locks, before.railway.locks);
    for train in &state.railway.locomotives {
        assert_eq!(train.speed_mm_per_tick, 0);
        assert_eq!(state.leases[&train.id].requested_speed_mm_per_tick, 0);
    }
    assert!(!state.route_signals.is_empty());
    for signal in &state.route_signals {
        assert_eq!(signal.aspect, SignalAspect::Red);
        assert!(!signal.restricted);
    }
}

fn standstill(
    live: &mut MaryportLive<'_, '_>,
    now: Instant,
    moving: &HandoverState,
) -> HandoverState {
    let stopped = until(live, now, |state| {
        assert_eq!(state.railway.locks, moving.railway.locks);
        state.emergency_stop == Some(EmergencyStopState::StandstillVerified)
    });
    assert_protected(&stopped, moving);
    stopped
}

fn finish(live: &mut MaryportLive<'_, '_>, now: Instant) -> Result<(), String> {
    for _ in 0..900 {
        if live.snapshot().status == LiveStatus::Complete {
            break;
        }
        live.tick(now);
    }
    let completed = live.snapshot();
    assert_eq!(completed.status, LiveStatus::Complete);
    assert!(completed.state.railway.locks.is_empty());
    let report = live.operating_session_report().unwrap();
    assert_eq!(report.operating_session.movements.len(), 9);
    for movement in &report.operating_session.movements {
        assert_eq!(movement.status, MovementStatus::Completed);
    }
    assert_eq!(replay_operating_session(&report)?, report);
    assert_eq!(replay_handover(&report.handover)?, report.handover);
    Ok(())
}

#[test]
fn station_recovery_and_emergency_stop_require_independent_releases() -> Result<(), String> {
    let features = LiveFeatures {
        session_recovery: true,
        ..LiveFeatures::default()
    };
    with_maryport_live_features(RUN, None, None, features, |live| {
        let now = Instant::now();
        start(live, now)?;
        let moving = until(live, now, |state| {
            let trains = &state.railway.locomotives;
            trains.len() == 2 && trains.iter().all(|train| train.speed_mm_per_tick > 0)
        });
        for train in &moving.railway.locomotives {
            let mut locks = moving.railway.locks.values();
            assert!(locks.any(|lock| lock.locomotive == train.id));
        }
        let first = stop(live, now)?;
        let stopped = standstill(live, now, &moving);

        // Losing the station invalidates standstill even with both speeds already zero.
        let fault = CabRequest::InjectSessionFault {
            run_id: RUN,
            client: CAB.into(),
            fault: SessionRecoveryReason::CommandStation,
        };
        assert_eq!(live.command(fault, now)?, Outcome::Applied);
        let hold = live.snapshot().state.session_recovery.unwrap();
        assert_eq!(live.command(reset(first), now)?, Outcome::Unreconciled);
        live.tick(now);
        assert_eq!(live.command(reset(first), now)?, Outcome::Applied);
        live.tick(now);
        let recovering = live.snapshot().state;
        assert!(recovering.emergency_stop.is_none());
        assert_eq!(recovering.session_recovery.as_ref(), Some(&hold));
        assert_protected(&recovering, &moving);
        assert_eq!(recovering.railway.locomotives, stopped.railway.locomotives);

        // A new stop during the hold must survive both the old reset and station recovery.
        let second = stop(live, now)?;
        assert_ne!(first, second);
        standstill(live, now, &moving);
        assert_eq!(live.command(reset(first), now)?, Outcome::NoAuthority);
        let sample = CabRequest::SampleSessionRecovery {
            run_id: RUN,
            client: CAB.into(),
            hold_id: hold.id,
            sample_id: hold.feedback_floor + 1,
        };
        let acknowledge = CabRequest::AcknowledgeSessionRecovery {
            run_id: RUN,
            client: CAB.into(),
            hold_id: hold.id,
        };
        assert_eq!(live.command(sample, now)?, Outcome::Applied);
        assert_eq!(live.command(acknowledge, now)?, Outcome::Applied);
        let acquire = CabRequest::Acquire {
            run_id: RUN,
            client: CAB.into(),
        };
        let refused = live.operator_command("passenger", acquire, now)?;
        assert_eq!(refused, Outcome::EmergencyStopActive);
        live.tick(now);
        let held = live.snapshot().state;
        assert!(held.session_recovery.is_none());
        assert_eq!(held.emergency_stop_id, Some(second));
        assert_protected(&held, &moving);
        assert_eq!(held.railway.locomotives, stopped.railway.locomotives);
        assert_eq!(live.command(reset(second), now)?, Outcome::Applied);
        finish(live, now)
    })
}

fn passenger(state: &HandoverState) -> &ShuntingObservation {
    state
        .railway
        .locomotives
        .iter()
        .find(|train| train.id == "passenger")
        .unwrap()
}

fn sanding(state: &HandoverState) -> bool {
    passenger(state).traction.as_ref().unwrap().sanding
}

#[test]
fn emergency_stop_cuts_sanding_and_reset_keeps_manual_train_at_rest() -> Result<(), String> {
    let pilot = MaryportPilot::DrivingPhysics(PhysicsPreset::LowAdhesion);
    with_maryport_live_pilot(RUN, None, Some(pilot), |live| {
        let now = Instant::now();
        start(live, now)?;
        let moving = until(live, now, |state| {
            let train = passenger(state);
            train.block == "up-east" && train.speed_mm_per_tick == 300
        });
        let acquire = CabRequest::Acquire {
            run_id: RUN,
            client: CAB.into(),
        };
        assert_eq!(live.command(acquire, now)?, Outcome::Acquired);
        let epoch = live.snapshot().state.leases["passenger"].epoch;
        let sand = |enabled| CabRequest::Sand {
            run_id: RUN,
            client: CAB.into(),
            epoch,
            enabled,
        };
        let speed = |speed_step| CabRequest::Speed {
            run_id: RUN,
            client: CAB.into(),
            epoch,
            speed_step,
        };
        assert_eq!(live.command(sand(true), now)?, Outcome::Applied);
        assert!(sanding(&live.snapshot().state));
        let id = stop(live, now)?;
        assert!(!sanding(&live.snapshot().state));
        assert_eq!(live.command(sand(true), now)?, Outcome::EmergencyStopActive);
        assert_eq!(live.command(sand(false), now)?, Outcome::Applied);
        let stopped = standstill(live, now, &moving);
        assert_eq!(live.command(speed(1), now)?, Outcome::EmergencyStopActive);
        assert_eq!(live.command(speed(0), now)?, Outcome::Applied);
        assert_eq!(live.command(reset(id), now)?, Outcome::Applied);
        live.tick(now);
        let waiting = live.snapshot().state;
        assert_eq!(waiting.leases["passenger"].owner, Owner::Manual);
        assert_eq!(waiting.leases["passenger"].requested_speed_mm_per_tick, 0);
        assert_eq!(passenger(&waiting).speed_mm_per_tick, 0);
        let position = passenger(&stopped).position_mm;
        assert_eq!(passenger(&waiting).position_mm, position);
        assert!(!sanding(&waiting));
        let release = CabRequest::Release {
            run_id: RUN,
            client: CAB.into(),
            epoch,
        };
        assert_eq!(live.command(release, now)?, Outcome::Released);
        finish(live, now)
    })
}
