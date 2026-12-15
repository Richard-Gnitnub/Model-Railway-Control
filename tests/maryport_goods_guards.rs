//! Manual goods authority must not displace passenger protection or cab supervision.

use std::time::{Duration, Instant};

use model_railway_control::{
    handover::{EmergencyStopState, HandoverEvent, HandoverState, Outcome, Owner, SignalAspect},
    maryport_live::{
        CabRequest, GoodsAction, LiveFeatures, LiveStatus, MaryportLive, MaryportPilot,
        with_maryport_plan,
    },
    withrottle::ThrottleSession,
};

const RUN: u64 = 73;
const CAB: &str = "goods-desk";
const SHUNTER: &str = "shunter";
const PASSENGER: &str = "passenger";

fn trial(r13: bool, recovery: bool, test: impl FnOnce(&mut MaryportLive<'_, '_>, Instant)) {
    let features = LiveFeatures {
        session_recovery: recovery,
        ..LiveFeatures::default()
    };
    let pilot = Some(MaryportPilot::SignalledTimetable);
    with_maryport_plan(RUN, None, pilot, features, r13, |live| {
        test(live, Instant::now());
        Ok(())
    })
    .unwrap();
}

fn goods(operation: GoodsAction) -> CabRequest {
    CabRequest::ManualGoods {
        run_id: RUN,
        client: CAB.into(),
        operation,
    }
}

fn acquire(client: &str) -> CabRequest {
    CabRequest::Acquire {
        run_id: RUN,
        client: client.into(),
    }
}

fn speed(epoch: u64, speed_step: u8) -> CabRequest {
    CabRequest::Speed {
        run_id: RUN,
        client: CAB.into(),
        epoch,
        speed_step,
    }
}

fn observed(state: &HandoverState, id: &str) -> u32 {
    let trains = &state.railway.locomotives;
    let train = trains.iter().find(|t| t.id == id).unwrap();
    train.speed_mm_per_tick
}

fn refused(live: &mut MaryportLive<'_, '_>, action: GoodsAction, now: Instant) {
    let before = live.snapshot();
    let result = live.command(goods(action), now).unwrap();
    let denied = matches!(result, Outcome::NoAuthority | Outcome::Unreconciled);
    assert!(denied);
    assert_eq!(live.snapshot().state, before.state);
    assert_eq!(live.snapshot().operating_session, before.operating_session);
}

fn apply(live: &mut MaryportLive<'_, '_>, action: GoodsAction, now: Instant) {
    assert_eq!(live.command(goods(action), now).unwrap(), Outcome::Applied);
}

fn open_route(live: &mut MaryportLive<'_, '_>, now: Instant) -> u64 {
    apply(live, GoodsAction::Start, now);
    apply(live, GoodsAction::FaceSiding, now);
    apply(live, GoodsAction::SetOut, now);
    assert!(live.snapshot().manual_goods.unwrap().can_take);
    assert_eq!(live.command(acquire(CAB), now).unwrap(), Outcome::Acquired);
    live.snapshot().state.leases[SHUNTER].epoch
}

#[test]
fn manual_goods_needs_a_fresh_compatible_r13_session() {
    for (r13, recovery) in [(false, false), (true, true)] {
        trial(r13, recovery, |live, now| {
            refused(live, GoodsAction::Start, now);
            assert_eq!(live.snapshot().status, LiveStatus::Ready);
        });
    }
    trial(true, false, |live, now| {
        let stale = CabRequest::ManualGoods {
            run_id: RUN - 1,
            client: CAB.into(),
            operation: GoodsAction::Start,
        };
        let initial = live.snapshot().state;
        assert!(live.command(stale, now).is_err());
        let wrong_desk = live.operator_command(PASSENGER, goods(GoodsAction::Start), now);
        assert_eq!(wrong_desk.unwrap(), Outcome::NoAuthority);
        assert_eq!(live.snapshot().state, initial);
        let start = CabRequest::Start {
            run_id: RUN,
            client: CAB.into(),
        };
        assert_eq!(live.command(start, now).unwrap(), Outcome::Applied);
        refused(live, GoodsAction::Start, now);
    });
}

#[test]
fn manual_goods_cannot_give_the_passenger_the_occupied_up_east() {
    trial(true, false, |live, now| {
        apply(live, GoodsAction::Start, now);
        let face = goods(GoodsAction::FaceSiding);
        let result = live.operator_command(PASSENGER, face, now).unwrap();
        assert_eq!(result, Outcome::NoAuthority);
        let next = live.snapshot().manual_goods.unwrap().next;
        assert_eq!(next, Some(GoodsAction::FaceSiding));
        for _ in 0..40 {
            live.tick(now);
            let state = live.snapshot().state;
            assert!(state.railway.locks.is_empty());
            assert_eq!(state.railway.occupancy["up-east"].as_deref(), Some(SHUNTER));
            assert_eq!(observed(&state, PASSENGER), 0);
            assert_eq!(state.leases[PASSENGER].owner, Owner::Automation);
        }
        assert_eq!(live.snapshot().state.railway.tick, 40);
        apply(live, GoodsAction::FaceSiding, now);
        refused(live, GoodsAction::FaceSiding, now);
        apply(live, GoodsAction::SetOut, now);
        refused(live, GoodsAction::SetOut, now);
        live.tick(now);
        let state = live.snapshot().state;
        assert_eq!(state.railway.locks.len(), 5);
        assert_eq!(state.railway.locks["block:up-east"].locomotive, SHUNTER);
        assert_eq!(state.leases[SHUNTER].requested_speed_mm_per_tick, 0);
        assert_eq!(observed(&state, SHUNTER), 0);
    });
}

#[test]
fn manual_goods_cab_silence_stops_under_lock_until_fresh_takeover() {
    trial(true, false, |live, now| {
        let epoch = open_route(live, now);
        let held = live.snapshot().state;
        assert_eq!(held.railway.locks.len(), 5);
        let excessive = live.command(speed(epoch, 96), now).unwrap();
        assert_eq!(excessive, Outcome::InvalidSpeed);
        assert_eq!(live.snapshot().state, held);
        let valid = live.command(speed(epoch, 95), now).unwrap();
        assert_eq!(valid, Outcome::Applied);
        live.tick(now + Duration::from_millis(550));
        assert_eq!(observed(&live.snapshot().state, SHUNTER), 180);
        let deadline = now + Duration::from_secs(6);
        assert!(!live.poll_cab_timeouts(deadline - Duration::from_nanos(1)));
        assert!(live.poll_cab_timeouts(deadline));
        for _ in 0..3 {
            live.tick(deadline);
            let stopped = live.snapshot().state;
            assert_eq!(stopped.railway.locks, held.railway.locks);
            assert_eq!(stopped.leases[SHUNTER].owner, Owner::Suspended);
            assert_eq!(stopped.leases[SHUNTER].requested_speed_mm_per_tick, 0);
            assert_eq!(observed(&stopped, SHUNTER), 0);
        }
        let resumed = live.command(acquire(CAB), deadline).unwrap();
        assert_eq!(resumed, Outcome::Acquired);
        let fresh = live.snapshot().state;
        let new = fresh.leases[SHUNTER].epoch;
        assert!(new > epoch);
        let stale = live.command(speed(epoch, 95), deadline).unwrap();
        assert_eq!(stale, Outcome::StaleLease);
        assert_eq!(live.snapshot().state, fresh);
        let resume = live.command(speed(new, 95), deadline).unwrap();
        assert_eq!(resume, Outcome::Applied);
        live.tick(deadline);
        assert_eq!(observed(&live.snapshot().state, SHUNTER), 180);
    });
}

#[test]
fn passenger_desk_can_stop_the_layout_but_cannot_take_a_moving_train() {
    trial(true, false, |live, now| {
        let epoch = open_route(live, now);
        let result = live.command(speed(epoch, 95), now).unwrap();
        assert_eq!(result, Outcome::Applied);
        for _ in 0..36 {
            live.tick(now);
        }
        let moving = live.snapshot().state;
        assert_eq!(observed(&moving, PASSENGER), 300);
        assert_eq!(observed(&moving, SHUNTER), 0);
        let siding = &moving.railway.occupancy["goods-siding"];
        assert_eq!(siding.as_deref(), Some(SHUNTER));
        let take = live.operator_command(PASSENGER, acquire("second-desk"), now);
        assert_eq!(take.unwrap(), Outcome::NoAuthority);
        let external = live.throttle_apply(HandoverEvent::Acquire {
            locomotive: PASSENGER.into(),
            client: "withrottle-second".into(),
        });
        assert_eq!(external.outcome, Some(Outcome::NoAuthority));
        assert!(external.commands.is_empty());
        assert_eq!(live.snapshot().state, moving);
        let stop = CabRequest::EmergencyStop {
            run_id: RUN,
            client: "second-desk".into(),
        };
        let result = live.operator_command(PASSENGER, stop, now).unwrap();
        assert_eq!(result, Outcome::Applied);
        let braking = live.snapshot().state;
        assert_eq!(braking.emergency_stop, Some(EmergencyStopState::Stopping));
        assert_eq!(braking.railway.locks, moving.railway.locks);
        let stop_id = braking.emergency_stop_id.unwrap();
        let reset = || CabRequest::ResetEmergencyStop {
            run_id: RUN,
            client: "second-desk".into(),
            stop_id,
        };
        let early = live.operator_command(PASSENGER, reset(), now).unwrap();
        assert_eq!(early, Outcome::Unreconciled);
        // The Up approach brakes at 120 mm/tick² with its route retained.
        for speed in [180, 60] {
            live.tick(now);
            let slowing = live.snapshot().state;
            assert_eq!(slowing.emergency_stop, Some(EmergencyStopState::Stopping));
            assert_eq!(observed(&slowing, PASSENGER), speed);
            assert_eq!(slowing.railway.locks, moving.railway.locks);
            let retry = live.operator_command(PASSENGER, reset(), now).unwrap();
            assert_eq!(retry, Outcome::Unreconciled);
        }
        live.tick(now);
        let held = live.snapshot().state;
        let verified = EmergencyStopState::StandstillVerified;
        assert_eq!(held.emergency_stop, Some(verified));
        assert_eq!(held.railway.locks, moving.railway.locks);
        assert_eq!(held.route_signals.len(), 7);
        for signal in &held.route_signals {
            assert_eq!(signal.aspect, SignalAspect::Red);
        }
        for id in [PASSENGER, SHUNTER] {
            assert_eq!(observed(&held, id), 0);
            assert_eq!(held.leases[id].requested_speed_mm_per_tick, 0);
        }
        let cleared = live.operator_command(PASSENGER, reset(), now).unwrap();
        assert_eq!(cleared, Outcome::Applied);
        let reset = live.snapshot().state;
        assert!(reset.emergency_stop.is_none());
        assert_eq!(reset.railway, held.railway);
        live.tick(now);
        let running = live.snapshot().state;
        assert_eq!(observed(&running, SHUNTER), 0);
        assert_eq!(running.leases[SHUNTER].requested_speed_mm_per_tick, 0);
        assert_eq!(observed(&running, PASSENGER), 300);
    });
}
