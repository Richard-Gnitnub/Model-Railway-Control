use std::time::{Duration, Instant};

use model_railway_control::{
    handover::{Outcome, replay_handover},
    maryport_live::{
        CabRequest, LanguageSource, LiveFeatures, LiveLanguageOutcome, LiveStatus,
        OperatingSessionInput, OperatingSessionReport, replay_operating_session,
        with_maryport_live, with_maryport_live_features,
    },
    natural_language::Outcome as LanguageOutcome,
    shunting::ShuntingResult,
};

const FEATURES: LiveFeatures = LiveFeatures {
    session_recovery: true,
    live_language: true,
    layout_effects: false,
};
const CAB: &str = "recovery-desk";
const COMMAND: &str = "Send passenger via Up main";
const LIFT_OUT: &str = "block:up-ne-liftout";

fn dispatch_checkpoint(source: LanguageSource) -> Result<OperatingSessionReport, String> {
    with_maryport_live_features(41, None, None, FEATURES, |live| {
        let mut now = Instant::now();
        let start = CabRequest::Start {
            run_id: 41,
            client: CAB.into(),
        };
        assert_eq!(live.command(start, now)?, Outcome::Applied);
        for _ in 0..20 {
            let snapshot = live.snapshot();
            let trains = &snapshot.state.railway.locomotives;
            if trains
                .iter()
                .any(|train| train.active_route.as_deref() == Some("shunt-to-siding"))
            {
                let revision = snapshot.revision;
                let reply = live.language_command(41, CAB, revision, source, COMMAND);
                assert_eq!(
                    reply.outcome,
                    LiveLanguageOutcome::Validation(LanguageOutcome::Control {
                        result: ShuntingResult::Granted,
                    })
                );
                assert_eq!(
                    live.snapshot().state.railway.locks[LIFT_OUT].locomotive,
                    "passenger"
                );
                return Ok(live.operating_session_report().unwrap());
            }
            now += Duration::from_millis(100);
            live.tick(now);
        }
        Err("No shunt-to-siding movement in the dispatch window".into())
    })
}

#[test]
fn detector_restore_refuses_partial_replay_and_allows_a_clean_retry() -> Result<(), String> {
    let saved = with_maryport_live(1, |live| {
        let now = Instant::now();
        let drill = CabRequest::StartDrill {
            run_id: 1,
            client: CAB.into(),
        };
        assert_eq!(live.command(drill, now)?, Outcome::Applied);
        for _ in 0..60 {
            live.tick(now);
            if live.checkpoint_revision().is_some() {
                return Ok(live.report());
            }
        }
        Err("Detector drill did not reach its hold".into())
    })?;
    let mut damaged = saved.clone();
    let locks = &mut damaged.steps.last_mut().unwrap().state.railway.locks;
    assert_eq!(locks.remove(LIFT_OUT).unwrap().locomotive, "passenger");
    with_maryport_live(2, |live| {
        let fresh = live.report();
        for invalid in [damaged, fresh.clone()] {
            assert!(live.restore_checkpoint(invalid).is_err());
            assert_eq!(live.snapshot().status, LiveStatus::Ready);
            assert_eq!(live.checkpoint_revision(), None);
            assert!(
                live.report() == fresh,
                "rejected restore changed the journal"
            );
        }
        live.restore_checkpoint(saved.clone())?;
        let state = live.snapshot().state;
        assert_eq!(
            state.railway.locks,
            saved.steps.last().unwrap().state.railway.locks
        );
        assert!(state.detector_hold.is_some());
        assert!(live.checkpoint_revision().is_some());
        let recovered = live.report();
        assert!(live.restore_checkpoint(saved).is_err());
        assert_eq!(live.report(), recovered);
        assert_eq!(replay_handover(&recovered)?, recovered);
        Ok(())
    })
}

#[test]
fn restore_cannot_append_to_an_existing_pre_start_journal() -> Result<(), String> {
    let saved = dispatch_checkpoint(LanguageSource::Text)?;
    with_maryport_live_features(42, None, None, FEATURES, |live| {
        live.language_command(42, CAB, 0, LanguageSource::Text, COMMAND);
        let before = live.operating_session_report().unwrap();
        assert_eq!(before.inputs.len(), 1);
        assert_eq!(live.snapshot().status, LiveStatus::Ready);
        assert!(live.restore_operating_checkpoint(&saved).is_err());
        assert_eq!(live.operating_session_report().unwrap(), before);
        Ok(())
    })
}

#[test]
fn invalid_checkpoints_leave_a_fresh_session_available_for_retry() -> Result<(), String> {
    let saved = dispatch_checkpoint(LanguageSource::Text)?;
    let incompatible = LiveFeatures {
        live_language: false,
        ..FEATURES
    };
    with_maryport_live_features(42, None, None, incompatible, |live| {
        let before = live.operating_session_report();
        assert!(live.restore_operating_checkpoint(&saved).is_err());
        assert_eq!(live.operating_session_report(), before);
        Ok(())
    })?;

    let mut missing_lock = saved.clone();
    let last = missing_lock.handover.steps.last_mut().unwrap();
    last.state.railway.locks.remove(LIFT_OUT).unwrap();
    let mut reordered = saved.clone();
    reordered.inputs.insert(0, OperatingSessionInput::Tick);
    with_maryport_live_features(42, None, None, FEATURES, |live| {
        let before = live.operating_session_report();
        for invalid in [&missing_lock, &reordered] {
            assert!(live.restore_operating_checkpoint(invalid).is_err());
            assert_eq!(live.snapshot().status, LiveStatus::Ready);
            assert_eq!(live.operating_checkpoint_revision(), None);
            assert_eq!(live.operating_session_report(), before);
        }
        live.restore_operating_checkpoint(&saved)?;
        let held = live.operating_session_report().unwrap();
        assert!(held.inputs.starts_with(&saved.inputs));
        assert_eq!(
            live.snapshot().state.railway.locks,
            saved.handover.steps.last().unwrap().state.railway.locks
        );
        assert!(live.restore_operating_checkpoint(&saved).is_err());
        assert_eq!(live.operating_session_report().unwrap(), held);
        assert_eq!(replay_operating_session(&held)?, held);
        Ok(())
    })
}

#[test]
fn restart_retains_voice_grant_and_requires_a_post_stop_poll() -> Result<(), String> {
    let saved = dispatch_checkpoint(LanguageSource::Voice)?;
    let locks = &saved.handover.steps.last().unwrap().state.railway.locks;
    with_maryport_live_features(42, None, None, FEATURES, |live| {
        live.restore_operating_checkpoint(&saved)?;
        let restart = live.snapshot();
        assert_eq!(&restart.state.railway.locks, locks);
        let id = restart.state.session_recovery.unwrap().id;
        let stale =
            live.language_command(41, CAB, restart.revision, LanguageSource::Voice, COMMAND);
        assert_eq!(
            stale.outcome,
            LiveLanguageOutcome::Validation(LanguageOutcome::StaleContext)
        );
        let mut expected = saved.inputs.clone();
        expected.push(OperatingSessionInput::RestartSession);
        assert_eq!(live.operating_session_report().unwrap().inputs, expected);

        let mut now = Instant::now();
        let poll = |hold_id, sample_id| CabRequest::SampleSessionRecovery {
            run_id: 42,
            client: CAB.into(),
            hold_id,
            sample_id,
        };
        let ack = || CabRequest::AcknowledgeSessionRecovery {
            run_id: 42,
            client: CAB.into(),
            hold_id: id,
        };
        assert_eq!(live.command(poll(id, 1), now)?, Outcome::Unreconciled);
        let early = live.snapshot().state.session_recovery.unwrap();
        assert_eq!(early.feedback_floor, 1);
        assert!(!early.standstill_verified);
        now += Duration::from_millis(100);
        live.tick(now);
        assert_eq!(live.command(poll(id + 1, 2), now)?, Outcome::NoAuthority);
        assert_eq!(live.command(poll(id, 3), now)?, Outcome::Unreconciled);
        assert_eq!(live.command(poll(id, 1), now)?, Outcome::Unreconciled);
        assert_eq!(live.command(ack(), now)?, Outcome::Unreconciled);
        assert_eq!(live.snapshot().state.session_recovery.unwrap(), early);
        assert_eq!(&live.snapshot().state.railway.locks, locks);

        assert_eq!(live.command(poll(id, 2), now)?, Outcome::Applied);
        assert!(live.snapshot().state.session_recovery.unwrap().ready());
        assert_eq!(live.command(ack(), now)?, Outcome::Applied);
        assert!(live.snapshot().state.session_recovery.is_none());
        assert_eq!(&live.snapshot().state.railway.locks, locks);
        for _ in 0..300 {
            if live.snapshot().status == LiveStatus::Complete {
                break;
            }
            now += Duration::from_millis(100);
            live.tick(now);
        }
        assert_eq!(live.snapshot().status, LiveStatus::Complete);
        let report = live.operating_session_report().unwrap();
        assert_eq!(replay_operating_session(&report)?, report);
        Ok(())
    })
}
