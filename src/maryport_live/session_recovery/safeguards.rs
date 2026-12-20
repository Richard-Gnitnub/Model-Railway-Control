//! Refuse incompatible journals and distinguish a delay from a mutual blockage.

use crate::{
    accessory_node::Indication,
    handover::{
        BrakeTestObservation, BrakeTestStage, HandoverEvent, Outcome, SessionRecoveryReason,
    },
    maryport_live::{
        CabKind, LayoutRadioPolicy, LiveFeatures, LiveStatus, MaryportPilot,
        OperatingSessionReport, PhysicsPreset, replay_operating_session,
        with_maryport_live_features, with_maryport_plan,
    },
    shunting::ShuntingResult,
};

const RECOVERY: LiveFeatures = LiveFeatures {
    session_recovery: true,
    layout_effects: true,
    live_language: false,
};

fn running_session() -> Result<OperatingSessionReport, String> {
    with_maryport_live_features(1, None, None, RECOVERY, |live| {
        assert_eq!(live.start(false)?, Outcome::Applied);
        Ok(live.operating_session_report().unwrap())
    })
}

#[test]
fn cab_cannot_inject_a_restart_or_a_disconnect() -> Result<(), String> {
    with_maryport_live_features(1, None, None, RECOVERY, |live| {
        live.start(false)?;
        let before = live.operating_session_report().unwrap();
        for reason in [
            SessionRecoveryReason::Restart,
            SessionRecoveryReason::CabDisconnected,
        ] {
            assert_eq!(live.inject_session_fault(reason), Outcome::NoAuthority);
            assert_eq!(live.operating_session_report().unwrap(), before);
        }
        Ok(())
    })
}

#[test]
fn disabled_recovery_has_no_authority_to_read_or_extend_a_journal() -> Result<(), String> {
    let saved = running_session()?;
    let features = LiveFeatures {
        session_recovery: false,
        ..RECOVERY
    };
    let pilot = Some(MaryportPilot::SignalledTimetable);
    with_maryport_live_features(2, None, pilot, features, |live| {
        let ready = live.operating_session_report();
        assert!(live.restore_operating_checkpoint(&saved).is_err());
        assert_eq!(live.operating_session_report(), ready);
        live.start(false)?;
        let started = live.operating_session_report();
        let fault = SessionRecoveryReason::Detector;
        assert_eq!(live.inject_session_fault(fault), Outcome::NoAuthority);
        assert_eq!(live.sample_operating_session(1, 1), Outcome::NoAuthority);
        assert_eq!(live.acknowledge_operating_session(1), Outcome::NoAuthority);
        assert_eq!(live.operating_session_report(), started);
        assert_eq!(live.operating_checkpoint_revision(), None);
        Ok(())
    })
}

#[test]
fn restore_checks_initial_state_and_all_operating_modes_before_replay() -> Result<(), String> {
    let saved = running_session()?;
    let incompatible: [fn(&mut OperatingSessionReport); 8] = [
        |r| r.handover.scenario.roster[0].address = "S7".into(),
        |r| r.handover.initial.railway.tick += 1,
        |r| {
            r.operating_session.edition =
                Some(crate::maryport_schedule::TimetableEdition::FiveMinute)
        },
        |r| r.engine_driver_demo = true,
        |r| r.driving_physics = Some(PhysicsPreset::Heavy),
        |r| r.locomotive_cab = Some(CabKind::Class37),
        |r| r.live_language = true,
        |r| r.layout_effects.as_mut().unwrap().radio_policy = LayoutRadioPolicy::LegacyClearance,
    ];
    with_maryport_live_features(2, None, None, RECOVERY, |live| {
        let ready = live.operating_session_report();
        let mut disabled = saved.clone();
        disabled.session_recovery = false;
        let error = live.restore_operating_checkpoint(&disabled).unwrap_err();
        assert!(error.contains("fresh recovery-enabled timetable"));
        assert_eq!(live.operating_session_report(), ready);
        for change in incompatible {
            let mut altered = saved.clone();
            change(&mut altered);
            let error = live.restore_operating_checkpoint(&altered).unwrap_err();
            assert!(error.contains("does not match the configured Maryport"));
            assert_eq!(live.operating_session_report(), ready);
            assert_eq!(live.status, LiveStatus::Ready);
            assert_eq!(live.operating_checkpoint_revision(), None);
        }
        live.restore_operating_checkpoint(&saved)?;
        let locks = &saved.handover.steps.last().unwrap().state.railway.locks;
        assert!(!locks.is_empty());
        assert_eq!(&live.state().railway.locks, locks);
        let hold = live.state().session_recovery.as_ref().unwrap();
        assert_eq!(hold.reason, SessionRecoveryReason::Restart);
        assert!(!hold.ready());
        let restored = live.operating_session_report().unwrap();
        assert_eq!(replay_operating_session(&restored)?, restored);
        Ok(())
    })
}

#[test]
fn completed_timetable_restores_without_a_restart_hold() -> Result<(), String> {
    let completed = with_maryport_live_features(1, None, None, RECOVERY, |live| {
        live.start(false)?;
        for _ in 0..300 {
            if live.status == LiveStatus::Complete {
                break;
            }
            live.tick_session();
        }
        assert_eq!(live.status, LiveStatus::Complete);
        Ok(live.operating_session_report().unwrap())
    })?;
    with_maryport_live_features(2, None, None, RECOVERY, |live| {
        live.restore_operating_checkpoint(&completed)?;
        assert_eq!(live.status, LiveStatus::Complete);
        assert!(live.state().session_recovery.is_none());
        assert_eq!(live.operating_session_report().unwrap(), completed);
        Ok(())
    })
}

#[test]
fn offline_xo3_does_not_generate_idle_ticks_during_recovery() -> Result<(), String> {
    with_maryport_plan(1, None, None, RECOVERY, true, |live| {
        assert_eq!(live.start_xo3_drill(), Outcome::Applied);
        for _ in 0..10 {
            live.tick_session();
        }
        let restore = HandoverEvent::RestoreXo3Feedback {};
        assert_eq!(live.xo3_command(restore), Outcome::Applied);
        for _ in 0..4 {
            live.tick_session();
        }
        let acknowledge = HandoverEvent::AcknowledgeXo3 {
            epoch: live.state().xo3.as_ref().unwrap().yard.epoch,
            sample_tick: live.state().railway.tick,
        };
        assert_eq!(live.xo3_command(acknowledge), Outcome::Applied);
        live.restart_operating_session();
        live.tick_session();
        assert!(!live.session_recovery_needs_tick());

        // Model a missed reading in the scheduler's last observation. An
        // online node can supply a new sample. An offline one cannot.
        let last = live.steps.last_mut().unwrap();
        let yard = &mut last.state.xo3.as_mut().unwrap().yard;
        yard.servo.observed = Indication::Unknown;
        yard.servo.contacts = [None; 2];
        yard.sample_tick = None;
        assert!(live.session_recovery_needs_tick());
        let last = live.steps.last_mut().unwrap();
        last.state.xo3.as_mut().unwrap().yard.online = false;
        assert!(!live.session_recovery_needs_tick());
        let before = live.operating_checkpoint_revision();
        live.tick_session();
        assert_eq!(live.operating_checkpoint_revision(), before);
        assert!(live.state().recovery_required);
        assert_eq!(live.state().railway.locks.len(), 5);
        Ok(())
    })
}

#[test]
fn brake_reading_cannot_replace_an_unrelated_wait_reason() -> Result<(), String> {
    with_maryport_plan(1, None, None, RECOVERY, true, |live| {
        let timetable = live.operating_timetable.as_mut().unwrap();
        timetable.wait(1, "Signal at danger");
        let expected = live.operating_timetable_snapshot().unwrap();
        // Simulate a brake reading before any withdrawal has been booked.
        live.initial.brake_test = Some(BrakeTestObservation {
            locomotive: "shunter".into(),
            retest: false,
            test_id: 1,
            started_tick: 0,
            stage: BrakeTestStage::AwaitingRelease,
            sample_id: 1,
            passed_tick: None,
            withdrawn: false,
        });
        let activity = live.brake_test_activity();
        assert_eq!(activity, Some("Waiting for brake release"));
        assert_eq!(live.operating_timetable_snapshot().unwrap(), expected);
        Ok(())
    })
}

#[test]
fn restart_during_brake_application_keeps_the_withdrawal_waiting() -> Result<(), String> {
    use crate::{handover::BrakeFeedback, timetable::MovementStatus};

    fn withdrawal_reason(report: &OperatingSessionReport) -> &str {
        let movement = report
            .operating_session
            .movements
            .iter()
            .find(|movement| movement.id == "goods-return")
            .unwrap();
        assert_eq!(movement.status, MovementStatus::Waiting);
        movement.wait_reason.as_deref().unwrap()
    }

    let pilot = Some(MaryportPilot::BrakeTest);
    let saved = with_maryport_live_features(1, None, pilot, RECOVERY, |live| {
        live.start(false)?;
        for _ in 0..180 {
            live.tick_session();
            if live.state().brake_test.is_some() {
                break;
            }
        }
        let test_id = live.state().brake_test.as_ref().unwrap().test_id;
        let apply = HandoverEvent::SampleBrakeTest {
            test_id,
            sample_id: 1,
            feedback: BrakeFeedback::Applied,
        };
        assert_eq!(live.brake_test_input("shunter", apply), Outcome::Applied);
        let report = live.operating_session_report().unwrap();
        assert_eq!(withdrawal_reason(&report), "Waiting for brake release");
        Ok(report)
    })?;
    with_maryport_live_features(2, None, pilot, RECOVERY, |live| {
        live.restore_operating_checkpoint(&saved)?;
        let locks = &saved.handover.steps.last().unwrap().state.railway.locks;
        assert_eq!(locks["point:xo3-yard"].locomotive, "shunter");
        live.tick_session();
        let hold = live.state().session_recovery.clone().unwrap();
        assert_eq!(hold.reason, SessionRecoveryReason::Restart);
        let poll = live.sample_operating_session(hold.id, hold.feedback_floor + 1);
        assert_eq!(poll, Outcome::Applied);
        let acknowledgement = live.acknowledge_operating_session(hold.id);
        assert_eq!(acknowledgement, Outcome::Applied);
        assert!(live.state().session_recovery.is_none());

        // The station poll cannot complete a partially witnessed brake cycle.
        let release = HandoverEvent::SampleBrakeTest {
            test_id: live.state().brake_test.as_ref().unwrap().test_id,
            sample_id: 2,
            feedback: BrakeFeedback::Released,
        };
        let outcome = live.brake_test_input("shunter", release);
        assert_eq!(outcome, Outcome::Unreconciled);
        assert_eq!(&live.state().railway.locks, locks);
        let restored = live.operating_session_report().unwrap();
        assert_eq!(
            withdrawal_reason(&restored),
            "Brake test interrupted. Retest required"
        );
        assert_eq!(replay_operating_session(&restored)?, restored);
        Ok(())
    })
}

#[test]
fn only_reciprocal_blockers_with_no_active_route_count_as_deadlock() -> Result<(), String> {
    with_maryport_plan(1, None, None, RECOVERY, true, |live| {
        // Model the two refused opening bookings in the timetable view. The
        // shunter on up-east blocks the passenger, but a wagon cannot wait on it.
        let timetable = live.operating_timetable.as_mut().unwrap();
        let goods = 0;
        let passenger = 1;
        assert_eq!(timetable.movements()[goods].route, "up-to-siding");
        assert_eq!(timetable.movements()[passenger].route, "passenger-via-up");
        timetable.dispatched(goods, 26, ShuntingResult::BlockOccupied);
        timetable.dispatched(passenger, 26, ShuntingResult::BlockOccupied);
        let railway = &mut live.initial.railway;
        railway.tick = 26;
        let siding = railway.occupancy.get_mut("goods-siding").unwrap();
        *siding = Some("wagon".into());
        let reason = |index: usize| {
            let snapshot = live.operating_timetable_snapshot().unwrap();
            snapshot.movements[index].wait_reason.clone().unwrap()
        };
        assert_eq!(reason(goods), "Block occupied. wagon blocks goods-siding.");
        assert_eq!(reason(passenger), "Block occupied. shunter blocks up-east.");

        // A passenger presence on the XO3 lead closes the cycle.
        let occupancy = &mut live.initial.railway.occupancy;
        *occupancy.get_mut("xo3-lead").unwrap() = Some("passenger".into());
        let blocked = live.operating_timetable_snapshot().unwrap().movements;
        assert_eq!(
            blocked[goods].wait_reason.as_deref(),
            Some("Timetable deadlock. passenger blocks xo3-lead on this booked route.")
        );
        assert_eq!(
            blocked[passenger].wait_reason.as_deref(),
            Some("Timetable deadlock. shunter blocks up-east on this booked route.")
        );

        // A stopped train with a route still able to clear is not idle.
        let train = &mut live.initial.railway.locomotives[0];
        train.active_route = Some("up-to-siding".into());
        let moving = live.operating_timetable_snapshot().unwrap().movements;
        assert_eq!(
            moving[goods].wait_reason.as_deref(),
            Some("Block occupied. passenger blocks xo3-lead.")
        );
        Ok(())
    })
}
