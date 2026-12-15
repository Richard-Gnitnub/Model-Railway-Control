use super::Outcome::{Applied, Unreconciled};
use super::{Session, SessionRecoveryReason};
use crate::handover::{HandoverEvent, HandoverScenario, PointProofConfig, with_session};
use crate::shunting::ShuntingResult;

fn with_held_route(check: impl FnOnce(&mut Session<'_>, usize)) {
    let mut scenario: HandoverScenario =
        serde_json::from_str(include_str!("../../../tests/fixtures/b04_live.json")).unwrap();
    scenario.point_proof = Some(PointProofConfig {
        point: "xo3-main".into(),
    });
    with_session(&scenario, |session| {
        let booked = session.apply(&scenario.events[0]);
        assert_eq!(booked.route_decisions[0].result, ShuntingResult::Granted);
        let locks = booked.state.railway.locks;
        assert_eq!(locks.len(), 5);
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
