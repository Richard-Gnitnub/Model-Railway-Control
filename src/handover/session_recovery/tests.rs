use super::Outcome::{Applied, Unreconciled};
use super::{Session, SessionRecoveryReason};
use crate::handover::SidingDetectorOccupancy::{Clear, Occupied};
use crate::handover::xo3::recovery_tests::{hold_at_danger, r13, reserve_opening};
use crate::handover::{HandoverEvent, PointProofConfig, Xo3Phase, with_session};
use crate::passing_loop::RouteRequest;
use crate::shunting::ShuntingResult;

fn with_held_route(check: impl FnOnce(&mut Session<'_>, usize)) {
    let mut scenario = r13();
    scenario.point_proof = Some(PointProofConfig {
        point: "xo3-main".into(),
    });
    with_session(&scenario, |session| {
        reserve_opening(session);
        let locks = session.simulation.state().locks;
        let hold = session.apply(&HandoverEvent::HoldSession {
            reason: SessionRecoveryReason::CommandStation,
        });
        assert_eq!(hold.outcome, Some(Applied));
        session.apply(&HandoverEvent::Tick {});
        check(session, hold.sequence);
        assert_eq!(session.state().railway.locks, locks);
        Ok(())
    })
    .unwrap();
}

#[test]
fn xo3_cannot_wrap_the_station_sample_counter_after_restart() {
    with_session(&r13(), |s| {
        hold_at_danger(s);
        let locks = s.simulation.state().locks;
        s.session_recovery.last_feedback_id = u64::MAX;
        let restart = s.apply(&HandoverEvent::HoldSession {
            reason: SessionRecoveryReason::Restart,
        });
        s.apply(&HandoverEvent::Tick {});
        assert_eq!(s.restore_xo3_feedback(None), Applied);
        for _ in 0..4 {
            s.apply(&HandoverEvent::Tick {});
        }
        let pair = s.xo3.as_ref().unwrap();
        assert_eq!(pair.phase, Xo3Phase::AwaitingAcknowledgement);
        let epoch = pair.yard.epoch;
        let tick = s.simulation.tick();
        assert_eq!(s.acknowledge_xo3(epoch, tick), Unreconciled);
        assert_eq!(s.session_recovery.hold, restart.state.session_recovery);
        assert_eq!(s.session_recovery.last_feedback_id, u64::MAX);
        assert_eq!(s.simulation.state().locks, locks);
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_nonzero_station_demand_after_the_poll_blocks_acknowledgement() {
    with_held_route(|session, id| {
        assert_eq!(session.sample_session_recovery(id, 1), Applied);
        // Simulate a station readback that has changed since the successful poll.
        session.simulation.set_handover_speed("shunter", 1).unwrap();
        assert_eq!(session.acknowledge_session_recovery(id), Unreconciled);
        assert_eq!(session.sample_session_recovery(id, 2), Unreconciled);
        let hold = session.session_recovery.hold.as_ref().unwrap();
        assert!(!hold.standstill_verified && !hold.station_ready);
        assert!(hold.detectors_ready && hold.points_ready);

        session.simulation.set_handover_speed("shunter", 0).unwrap();
        assert_eq!(session.acknowledge_session_recovery(id), Unreconciled);
        assert_eq!(session.sample_session_recovery(id, 3), Applied);
        assert_eq!(session.acknowledge_session_recovery(id), Applied);
        assert!(!session.state().recovery_required);
    });
}

#[test]
fn station_polls_distinguish_detector_loss_from_unacknowledged_point_proof() {
    with_held_route(|session, id| {
        let block = "xo3-lead";
        let point = "xo3-main";
        let lost = session.apply(&HandoverEvent::DetectorLost {
            block: block.into(),
        });
        assert_eq!(lost.outcome, Some(Applied));
        assert_eq!(session.sample_session_recovery(id, 1), Unreconciled);
        let hold = session.session_recovery.hold.as_ref().unwrap();
        assert!(hold.standstill_verified && hold.station_ready);
        assert!(!hold.detectors_ready && hold.points_ready);
        assert_eq!(session.refresh_detector(block), Applied);
        assert_eq!(session.acknowledge_detector(block), Applied);
        assert_eq!(session.sample_session_recovery(id, 2), Applied);

        assert_eq!(session.fail_point_feedback(point), Applied);
        assert_eq!(session.restore_point_feedback(point), Applied);
        assert_eq!(session.sample_session_recovery(id, 3), Unreconciled);
        let hold = session.session_recovery.hold.as_ref().unwrap();
        assert!(hold.standstill_verified && hold.station_ready);
        assert!(hold.detectors_ready && !hold.points_ready);
        assert_eq!(session.acknowledge_point_proof(point), Applied);
        assert_eq!(session.acknowledge_session_recovery(id), Unreconciled);
        assert_eq!(session.sample_session_recovery(id, 4), Applied);
        assert_eq!(session.acknowledge_session_recovery(id), Applied);
    });
}

#[test]
fn a_false_clear_during_recovery_needs_occupied_feedback_and_another_poll() {
    let drive_to_berth = |s: &mut Session<'_>| {
        let demand = s.apply(&HandoverEvent::AutoSpeed {
            locomotive: "shunter".into(),
            epoch: 0,
            speed_mm_per_tick: 120,
        });
        assert_eq!(demand.outcome, Some(Applied));
        for _ in 0..64 {
            let step = s.apply(&HandoverEvent::Tick {});
            if step.state.railway.locks.is_empty() {
                return;
            }
        }
        panic!("shunter never cleared the booked route");
    };
    with_session(&r13(), |s| {
        reserve_opening(s);
        drive_to_berth(s);
        assert_eq!(s.uncouple_wagon("shunter"), Applied);
        s.apply(&HandoverEvent::Reverse {
            locomotive: "shunter".into(),
        });
        let withdrawal = s.apply(&HandoverEvent::ReserveRoutes {
            requests: vec![RouteRequest {
                locomotive: "shunter".into(),
                route: "siding-to-headshunt".into(),
            }],
        });
        let decision = withdrawal.route_decisions[0].result;
        assert_eq!(decision, ShuntingResult::Granted);
        drive_to_berth(s);
        let block = "goods-siding";
        assert_eq!(s.simulation.parked_wagon_is_alone(block), Some(true));

        let hold = s.apply(&HandoverEvent::HoldSession {
            reason: SessionRecoveryReason::Detector,
        });
        let id = hold.sequence;
        s.apply(&HandoverEvent::Tick {});
        assert_eq!(s.sample_siding_detector(block, Clear, 1), Applied);
        assert_eq!(s.sample_session_recovery(id, 1), Unreconciled);
        let poll = s.session_recovery.hold.as_ref().unwrap();
        assert!(poll.standstill_verified && poll.station_ready && poll.points_ready);
        assert!(!poll.detectors_ready);
        assert_eq!(s.sample_siding_detector(block, Occupied, 2), Applied);
        assert_eq!(s.acknowledge_session_recovery(id), Unreconciled);
        assert_eq!(s.sample_session_recovery(id, 2), Applied);
        assert_eq!(s.acknowledge_session_recovery(id), Applied);
        assert_eq!(s.simulation.parked_wagon_is_alone(block), Some(true));
        Ok(())
    })
    .unwrap();
}
