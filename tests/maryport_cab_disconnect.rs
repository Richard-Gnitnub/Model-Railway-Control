//! Browser lease deadlines are independent of the simulation tick.

use std::time::{Duration, Instant};

use model_railway_control::{
    handover::{HandoverEvent, Outcome, Owner, SessionRecoveryReason},
    maryport_live::{
        CabRequest, LiveFeatures, LiveStatus, MaryportLive, MaryportPilot,
        replay_operating_session, with_maryport_live_features,
    },
};

const RUN: u64 = 71;
const SHUNTER: &str = "shunter";
const PASSENGER: &str = "passenger";
const GOODS_CAB: &str = "phone-one";
const MAIN_CAB: &str = "phone-two";
const TIMEOUT: Duration = Duration::from_secs(6);
const ONE_NS: Duration = Duration::from_nanos(1);

fn acquire(client: &str) -> CabRequest {
    CabRequest::Acquire {
        run_id: RUN,
        client: client.into(),
    }
}

fn heartbeat(client: &str, epoch: u64) -> CabRequest {
    CabRequest::Heartbeat {
        run_id: RUN,
        client: client.into(),
        epoch,
    }
}

fn release(client: &str, epoch: u64) -> CabRequest {
    CabRequest::Release {
        run_id: RUN,
        client: client.into(),
        epoch,
    }
}

fn speed(epoch: u64) -> CabRequest {
    CabRequest::Speed {
        run_id: RUN,
        client: GOODS_CAB.into(),
        epoch,
        speed_step: 10,
    }
}

fn take_both(live: &mut MaryportLive<'_, '_>, now: Instant) -> Result<Instant, String> {
    let start = CabRequest::Start {
        run_id: RUN,
        client: "dispatcher".into(),
    };
    assert_eq!(live.command(start, now)?, Outcome::Applied);
    for _ in 0..40 {
        live.tick(now);
        let state = live.snapshot().state;
        let trains = &state.railway.locomotives;
        if trains.len() != 2 || trains.iter().any(|train| train.speed_mm_per_tick == 0) {
            continue;
        }
        for (train, cab) in [(SHUNTER, GOODS_CAB), (PASSENGER, MAIN_CAB)] {
            let mut locks = state.railway.locks.values();
            assert!(locks.any(|lock| lock.locomotive == train));
            let reply = live.operator_command(train, acquire(cab), now)?;
            assert_eq!(reply, Outcome::Acquired);
        }
        // Only the passenger cab renews. No intervening tick can detect either timeout.
        let deadline = now + TIMEOUT;
        let renew = heartbeat(MAIN_CAB, live.snapshot().state.leases[PASSENGER].epoch);
        let reply = live.operator_command(PASSENGER, renew, deadline - ONE_NS)?;
        assert_eq!(reply, Outcome::Applied);
        return Ok(deadline);
    }
    Err("Expected both trains moving together".into())
}

fn finish(live: &mut MaryportLive<'_, '_>, now: Instant) -> Result<(), String> {
    for _ in 0..300 {
        if live.snapshot().status == LiveStatus::Complete {
            break;
        }
        live.tick(now);
    }
    assert_eq!(live.snapshot().status, LiveStatus::Complete);
    assert!(live.snapshot().state.railway.locks.is_empty());
    let report = live.operating_session_report().unwrap();
    assert_eq!(replay_operating_session(&report)?, report);
    Ok(())
}

#[test]
fn stale_controls_cannot_extend_the_new_lease_after_reconnection() -> Result<(), String> {
    let pilot = Some(MaryportPilot::SignalledTimetable);
    with_maryport_live_features(RUN, None, pilot, LiveFeatures::default(), |live| {
        let deadline = take_both(live, Instant::now())?;
        let moving = live.snapshot().state;
        let old = moving.leases[SHUNTER].epoch;
        assert_eq!(live.command(speed(old), deadline)?, Outcome::StaleLease);
        let dropped = live.snapshot().state;
        assert_eq!(dropped.leases[SHUNTER].owner, Owner::Suspended);
        assert_eq!(dropped.leases[SHUNTER].requested_speed_mm_per_tick, 0);
        assert_eq!(dropped.leases[PASSENGER], moving.leases[PASSENGER]);
        assert_eq!(dropped.railway.locks, moving.railway.locks);
        let early = live.command(acquire(GOODS_CAB), deadline)?;
        assert_eq!(early, Outcome::Unreconciled);
        live.tick(deadline);
        let stopped = live.snapshot().state;
        for train in &stopped.railway.locomotives {
            assert_eq!(train.speed_mm_per_tick == 0, train.id == SHUNTER);
        }
        let handback = release(MAIN_CAB, moving.leases[PASSENGER].epoch);
        let result = live.operator_command(PASSENGER, handback, deadline)?;
        assert_eq!(result, Outcome::Released);
        let reconnected = live.command(acquire(GOODS_CAB), deadline)?;
        assert_eq!(reconnected, Outcome::Acquired);
        let fresh = live.snapshot().state;
        let new = fresh.leases[SHUNTER].epoch;
        assert!(new > old);
        assert_eq!(fresh.railway.locks, moving.railway.locks);

        let expiry = deadline + TIMEOUT;
        let ping = heartbeat(GOODS_CAB, old);
        for command in [speed(old), release(GOODS_CAB, old), ping] {
            let result = live.command(command, expiry - ONE_NS)?;
            assert_eq!(result, Outcome::StaleLease);
            assert_eq!(live.snapshot().state, fresh);
        }
        let late = live.command(heartbeat(GOODS_CAB, new), expiry)?;
        assert_eq!(late, Outcome::StaleLease);
        let expired = live.snapshot().state;
        assert_eq!(expired.leases[SHUNTER].owner, Owner::Suspended);
        assert_eq!(expired.railway.locks, moving.railway.locks);
        let reconnected = live.command(acquire(GOODS_CAB), expiry)?;
        assert_eq!(reconnected, Outcome::Acquired);
        let epoch = live.snapshot().state.leases[SHUNTER].epoch;
        let handback = release(GOODS_CAB, epoch);
        assert_eq!(live.command(handback, expiry)?, Outcome::Released);
        finish(live, expiry)
    })
}

#[test]
fn late_handback_with_session_recovery_revokes_both_cabs_once() -> Result<(), String> {
    let features = LiveFeatures {
        session_recovery: true,
        ..LiveFeatures::default()
    };
    with_maryport_live_features(RUN, None, None, features, |live| {
        let deadline = take_both(live, Instant::now())?;
        let moving = live.snapshot().state;
        let late = release(GOODS_CAB, moving.leases[SHUNTER].epoch);
        assert_eq!(live.command(late, deadline)?, Outcome::StaleLease);
        let held = live.snapshot().state;
        let hold = held.session_recovery.unwrap();
        assert_eq!(hold.reason, SessionRecoveryReason::CabDisconnected);
        for train in [SHUNTER, PASSENGER] {
            let lease = &held.leases[train];
            assert_eq!(lease.owner, Owner::Automation);
            assert!(lease.client.is_none());
            assert!(lease.epoch > moving.leases[train].epoch);
            assert_eq!(lease.requested_speed_mm_per_tick, 0);
        }
        let renew = heartbeat(MAIN_CAB, moving.leases[PASSENGER].epoch);
        let result = live.operator_command(PASSENGER, renew, deadline)?;
        assert_eq!(result, Outcome::StaleLease);
        let acknowledge = || CabRequest::AcknowledgeSessionRecovery {
            run_id: RUN,
            client: "dispatcher".into(),
            hold_id: hold.id,
        };
        // R12 passenger demand is capped at 300 mm/tick. The two Up signals
        // impose service braking of 120 mm/tick² until observed standstill.
        let trains = &moving.railway.locomotives;
        let passenger = trains.iter().find(|t| t.id == PASSENGER).unwrap();
        assert_eq!(passenger.speed_mm_per_tick, 300);
        for speed in [180, 60, 0] {
            live.tick(deadline);
            let state = live.snapshot().state;
            assert_eq!(state.session_recovery.as_ref(), Some(&hold));
            assert_eq!(state.railway.locks, moving.railway.locks);
            for train in &state.railway.locomotives {
                let expected = if train.id == PASSENGER { speed } else { 0 };
                assert_eq!(train.speed_mm_per_tick, expected);
            }
            if speed > 0 {
                let reply = live.command(acknowledge(), deadline)?;
                assert_eq!(reply, Outcome::Unreconciled);
            }
        }
        let later = deadline + TIMEOUT;
        live.tick(later);
        let stopped = live.snapshot().state;
        assert_eq!(stopped.session_recovery.as_ref(), Some(&hold));
        assert_eq!(stopped.railway.locks, moving.railway.locks);
        for train in &stopped.railway.locomotives {
            assert_eq!(train.speed_mm_per_tick, 0);
        }
        assert_eq!(live.command(acknowledge(), later)?, Outcome::Unreconciled);
        let poll = CabRequest::SampleSessionRecovery {
            run_id: RUN,
            client: "dispatcher".into(),
            hold_id: hold.id,
            sample_id: hold.feedback_floor + 1,
        };
        assert_eq!(live.command(poll, later)?, Outcome::Applied);
        assert_eq!(live.command(acknowledge(), later)?, Outcome::Applied);
        assert_eq!(live.snapshot().state.railway.locks, moving.railway.locks);
        let events = live.report().scenario.events;
        let disconnects = events.iter().filter_map(|event| match event {
            HandoverEvent::SessionCabDisconnected { client } => Some(client.as_str()),
            _ => None,
        });
        assert!(disconnects.eq([GOODS_CAB]));
        finish(live, later)
    })
}
