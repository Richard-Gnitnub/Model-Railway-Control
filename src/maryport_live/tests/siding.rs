//! Occupied siding drills on R13. Drive the cab between ticks so feedback
//! can arrive before the first standstill observation after a restart.

use super::*;
use crate::shunting::ShuntingResult::{BlockOccupied, DetectorHeld};

fn restore(run_id: u64) -> CabRequest {
    CabRequest::RestoreSidingFeedback {
        run_id,
        client: "cab".into(),
    }
}

fn acknowledge(run_id: u64, client: &str) -> CabRequest {
    CabRequest::AcknowledgeSidingRecovery {
        run_id,
        client: client.into(),
    }
}

fn run_to_disagreement(live: &mut MaryportLive<'_, '_>, now: Instant) -> Result<(), String> {
    let start = CabRequest::StartDrill {
        run_id: 1,
        client: "cab".into(),
    };
    assert_eq!(live.command(start, now)?, Outcome::Applied);
    for _ in 0..100 {
        live.tick(now);
        if live.state().siding_detector.is_some() {
            break;
        }
    }
    let sample = live.state().siding_detector.as_ref().unwrap();
    assert_eq!(sample.reported, SidingDetectorOccupancy::Clear);
    assert!(sample.disagreement);
    let wagon = live.state().railway.wagon.as_ref().unwrap();
    assert_eq!(wagon.block.as_deref(), Some(GOODS_SIDING));
    assert!(wagon.attached_to.is_none());
    assert!(live.arrived(SHUNTER, HEADSHUNT));
    assert!(live.train(PASSENGER).active_route.is_some());
    assert!(!live.snapshot().siding_feedback_ready);
    assert_eq!(live.command(restore(1), now)?, Outcome::Unreconciled);
    Ok(())
}

fn check_finish(live: &MaryportLive<'_, '_>) -> Result<(), String> {
    let state = live.state();
    assert_eq!(live.status, LiveStatus::Complete);
    assert!(live.arrived(PASSENGER, "down-platform"));
    assert!(live.arrived(SHUNTER, HEADSHUNT));
    let occupant = state.railway.occupancy[GOODS_SIDING].as_deref();
    assert_eq!(occupant, Some("wagon"));
    assert!(state.railway.locks.is_empty());
    let sample = state.siding_detector.as_ref().unwrap();
    assert_eq!(sample.reported, SidingDetectorOccupancy::Occupied);
    assert!(!sample.disagreement);
    let report = live.report();
    let decisions: Vec<_> = report
        .steps
        .iter()
        .flat_map(|step| &step.route_decisions)
        .filter(|decision| decision.route.as_deref() == Some(TO_SIDING))
        .map(|decision| decision.result)
        .collect();
    assert_eq!(decisions, [DetectorHeld, BlockOccupied]);
    assert_eq!(replay_handover(&report)?, report);
    Ok(())
}

#[test]
fn fresh_feedback_keeps_the_wagon_blocking_the_siding() -> Result<(), String> {
    let pilot = Some(MaryportPilot::FalseClear);
    let features = LiveFeatures::default();
    with_maryport_plan(1, None, pilot, features, true, |live| {
        let now = Instant::now();
        run_to_disagreement(live, now)?;
        let parked = live.state().railway.wagon.clone();
        for _ in 0..100 {
            live.tick(now);
            if live.snapshot().siding_feedback_ready {
                break;
            }
        }
        assert!(live.arrived(PASSENGER, "down-platform"));
        assert!(live.snapshot().siding_feedback_ready);
        assert_eq!(live.checkpoint_revision(), None);
        // A recovery acknowledgement cannot substitute for an occupied sample.
        let ack = acknowledge(1, "cab");
        assert_eq!(live.command(ack, now)?, Outcome::NoAuthority);
        assert_eq!(live.status, LiveStatus::Running);
        assert_eq!(live.command(restore(1), now)?, Outcome::Applied);
        assert_eq!(live.state().railway.wagon, parked);
        check_finish(live)
    })
}

#[test]
fn restart_rejects_damaged_proof_and_premature_acknowledgement() -> Result<(), String> {
    let pilot = Some(MaryportPilot::SidingRestart);
    let features = LiveFeatures::default();
    let now = Instant::now();
    let saved = with_maryport_plan(1, None, pilot, features, true, |live| {
        run_to_disagreement(live, now)?;
        for _ in 0..20 {
            live.tick(now);
            if live.snapshot().siding_checkpoint_ready {
                break;
            }
        }
        assert!(live.snapshot().siding_checkpoint_ready);
        assert!(!live.state().railway.locks.is_empty());
        Ok(live.report())
    })?;
    with_maryport_plan(2, None, pilot, features, true, |live| {
        let mut truncated = saved.clone();
        truncated.steps.pop().unwrap();
        assert!(live.restore_checkpoint(truncated).is_err());
        let mut damaged = saved.clone();
        let held = &mut damaged.steps.last_mut().unwrap().state;
        held.railway.locks.clear();
        assert!(replay_handover(&damaged).is_err());
        assert!(live.restore_checkpoint(damaged).is_err());
        assert_eq!(live.status, LiveStatus::Ready);
        assert!(live.report().steps.is_empty());

        let before = saved.steps.last().unwrap().state.railway.clone();
        live.restore_checkpoint(saved)?;
        assert!(live.state().recovery_required);
        assert!(live.snapshot().siding_feedback_ready);
        let stale = CabRequest::TestStaleSidingFeedback {
            run_id: 2,
            client: "cab".into(),
        };
        assert_eq!(live.command(stale, now)?, Outcome::Unreconciled);
        assert_eq!(live.command(restore(2), now)?, Outcome::Applied);
        let proof = live.state().siding_recovery.as_ref().unwrap();
        assert!(proof.fresh_occupied && !proof.standstill_verified);
        let ack = || acknowledge(2, "cab");
        assert_eq!(live.command(ack(), now)?, Outcome::Unreconciled);
        assert_eq!(live.state().railway, before);

        live.tick(now);
        let proof = live.state().siding_recovery.as_ref().unwrap();
        assert!(proof.fresh_occupied && proof.standstill_verified);
        // Even with both proofs, a previous cab session or a reserved
        // WiThrottle identity must not release the recovery hold.
        let revision = live.checkpoint_revision().unwrap();
        for foreign in [acknowledge(1, "cab"), acknowledge(2, "withrottle-1")] {
            assert!(live.command(foreign, now).is_err());
            assert_eq!(live.checkpoint_revision(), Some(revision));
            assert!(live.state().recovery_required);
            assert_eq!(live.state().railway.locks, before.locks);
        }
        assert_eq!(live.command(ack(), now)?, Outcome::Applied);
        assert!(!live.state().recovery_required);
        assert_eq!(live.state().railway.locks, before.locks);
        for _ in 0..100 {
            live.tick(now);
            if live.status == LiveStatus::Complete {
                break;
            }
        }
        assert_eq!(live.state().railway.wagon, before.wagon);
        check_finish(live)
    })
}
