//! A split invalidates the pickup proof. The recoupled wagon needs its own
//! brake test and an acknowledgement for that exact attempt.

use std::time::Instant;

use model_railway_control::{
    handover::{
        BrakeFeedback, BrakeTestMode, BrakeTestStage, EmergencyStopState, HandoverEvent,
        HandoverReport, HandoverState, Outcome, replay_handover,
    },
    maryport_live::{
        CabRequest, LayoutCueKind, LiveFeatures, LiveStatus, MaryportLive, MaryportPilot,
        with_maryport_plan,
    },
    shunting::ShuntingObservation,
    withrottle::ThrottleSession,
};

const RUN: u64 = 1;
const CAB: &str = "retest-cab";
const SIDING: &str = "goods-siding";

fn shunter(state: &HandoverState) -> &ShuntingObservation {
    state
        .railway
        .locomotives
        .iter()
        .find(|train| train.id == "shunter")
        .unwrap()
}

fn locked(state: &HandoverState) {
    for key in ["block:goods-siding", "point:xo3-yard", "block:headshunt"] {
        let lock = &state.railway.locks[key];
        assert_eq!(lock.locomotive, "shunter");
        assert_eq!(lock.route, "siding-to-headshunt");
    }
}

fn held(state: &HandoverState, stage: BrakeTestStage) -> usize {
    locked(state);
    let test = state.brake_test.as_ref().unwrap();
    assert!(test.retest && !test.withdrawn);
    assert_eq!(test.stage, stage);
    let train = shunter(state);
    assert_eq!(train.block, "headshunt");
    // R13 withdrawal covers 2,020 mm to XO3. Nine 240 mm ticks put the
    // shunter nose 140 mm beyond it, with the 80 mm wagon still in the siding.
    assert_eq!(train.position_mm, 140);
    assert_eq!(train.speed_mm_per_tick, 0);
    assert_eq!(state.leases["shunter"].requested_speed_mm_per_tick, 0);
    assert_eq!(state.leases["shunter"].speed_limit_mm_per_tick, Some(0));
    let recovery = state.separation_recovery.as_ref().unwrap();
    assert!(recovery.standstill_verified && recovery.fresh_occupied);
    assert!(recovery.contact_confirmed && recovery.recoupled);
    assert!(state.railway.train_separation.is_some());
    assert_eq!(state.railway.occupancy[SIDING].as_deref(), Some("shunter"));
    let wagon = state.railway.wagon.as_ref().unwrap();
    assert_eq!(wagon.attached_to.as_deref(), Some("shunter"));
    test.test_id
}

fn send(live: &mut MaryportLive<'_, '_>, request: CabRequest) -> Outcome {
    live.command(request, Instant::now()).unwrap()
}

fn sample(
    live: &mut MaryportLive<'_, '_>,
    test_id: usize,
    sample_id: u64,
    feedback: BrakeFeedback,
) -> Outcome {
    let request = CabRequest::SampleBrakeTest {
        run_id: RUN,
        client: CAB.into(),
        test_id,
        sample_id,
        feedback,
    };
    send(live, request)
}

fn acknowledge(live: &mut MaryportLive<'_, '_>, test_id: usize) -> Outcome {
    let request = CabRequest::AcknowledgeBrakeRetest {
        run_id: RUN,
        client: CAB.into(),
        test_id,
    };
    send(live, request)
}

fn retry(live: &mut MaryportLive<'_, '_>, test_id: usize) -> usize {
    let request = CabRequest::RetryBrakeTest {
        run_id: RUN,
        client: CAB.into(),
        test_id,
    };
    assert_eq!(send(live, request), Outcome::Applied);
    let snapshot = live.snapshot();
    assert!(snapshot.retest_call.is_none(), "one call per recoupling");
    let next = held(&snapshot.state, BrakeTestStage::AwaitingApplication);
    assert_ne!(next, test_id);
    next
}

fn pass(live: &mut MaryportLive<'_, '_>, id: usize) {
    let apply = sample(live, id, 1, BrakeFeedback::Applied);
    assert_eq!(apply, Outcome::Applied);
    let pending = held(&live.snapshot().state, BrakeTestStage::AwaitingRelease);
    assert_eq!(pending, id);
    assert_ne!(acknowledge(live, id), Outcome::Applied);
    let release = sample(live, id, 2, BrakeFeedback::Released);
    assert_eq!(release, Outcome::Applied);
    assert_eq!(held(&live.snapshot().state, BrakeTestStage::Passed), id);
    assert!(live.snapshot().retest_call.is_none());
}

fn recouple(live: &mut MaryportLive<'_, '_>) -> (usize, usize) {
    let start = CabRequest::StartDrill {
        run_id: RUN,
        client: CAB.into(),
    };
    assert_eq!(send(live, start), Outcome::Applied);
    let mut pickup = None;
    for _ in 0..180 {
        live.tick(Instant::now());
        let snapshot = live.snapshot();
        assert!(snapshot.retest_call.is_none());
        if let Some(test) = snapshot.state.brake_test {
            assert!(!test.retest);
            if test.stage == BrakeTestStage::Passed {
                pickup = Some(test.test_id);
            }
        }
        if snapshot.siding_feedback_ready {
            break;
        }
    }
    let pickup = pickup.expect("initial automatic brake test never passed");
    let split = live.snapshot();
    assert!(split.maryport_r13 && split.brake_retest_drill && !split.brake_test_drill);
    assert!(split.siding_feedback_ready && split.separation_call.is_some());
    assert!(split.state.brake_test.is_none());
    let occupied = split.state.railway.occupancy[SIDING].as_deref();
    assert_eq!(occupied, Some("wagon"));
    locked(&split.state);
    assert_ne!(acknowledge(live, pickup), Outcome::Applied);
    for request in [
        CabRequest::RestoreSidingFeedback {
            run_id: RUN,
            client: CAB.into(),
        },
        CabRequest::ConfirmSeparationContact {
            run_id: RUN,
            client: CAB.into(),
        },
        CabRequest::RecoupleSeparatedWagon {
            run_id: RUN,
            client: CAB.into(),
        },
    ] {
        assert!(live.snapshot().retest_call.is_none());
        assert_eq!(send(live, request), Outcome::Applied);
    }
    let snapshot = live.snapshot();
    let id = held(&snapshot.state, BrakeTestStage::AwaitingApplication);
    assert_ne!(id, pickup);
    assert!(snapshot.separation_call.is_none());
    let cue = snapshot.retest_call.unwrap();
    assert_eq!(cue.kind, LayoutCueKind::BrakeTest);
    assert_eq!(cue.locomotive, "shunter");
    assert_eq!(cue.block, "headshunt");
    assert_eq!((cue.id, cue.sequence), (id, id));
    assert_eq!(cue.tick, snapshot.state.railway.tick);
    for _ in 0..3 {
        live.tick(Instant::now());
        let waiting = live.snapshot();
        held(&waiting.state, BrakeTestStage::AwaitingApplication);
        assert_eq!(waiting.retest_call.as_ref(), Some(&cue));
    }
    (pickup, id)
}

fn drill(exercise: impl FnOnce(&mut MaryportLive<'_, '_>, usize, usize)) -> HandoverReport {
    with_maryport_plan(
        RUN,
        None,
        Some(MaryportPilot::SeparationRecovery),
        LiveFeatures::default(),
        true,
        |live| {
            let (pickup, retest) = recouple(live);
            exercise(live, pickup, retest);
            let report = live.report();
            assert_eq!(report.scenario.brake_test, Some(BrakeTestMode::Retest));
            assert_eq!(report, replay_handover(&report)?);
            Ok(report)
        },
    )
    .unwrap()
}

fn finish(live: &mut MaryportLive<'_, '_>, id: usize) {
    assert_eq!(acknowledge(live, id), Outcome::Applied);
    let release = live.snapshot().state;
    assert!(release.separation_recovery.is_none());
    assert!(release.railway.train_separation.is_none());
    assert!(release.brake_test.as_ref().unwrap().withdrawn);
    let route = shunter(&release).active_route.as_deref();
    assert_eq!(route, Some("siding-to-headshunt"));
    assert_eq!(shunter(&release).speed_mm_per_tick, 0);
    assert_eq!(release.leases["shunter"].requested_speed_mm_per_tick, 0);
    locked(&release);
    assert_ne!(acknowledge(live, id), Outcome::Applied);
    for _ in 0..100 {
        live.tick(Instant::now());
        if live.snapshot().status == LiveStatus::Complete {
            break;
        }
    }
    let end = live.snapshot();
    assert_eq!(end.status, LiveStatus::Complete);
    assert!(end.state.railway.occupancy[SIDING].is_none());
    assert!(end.state.railway.locks.is_empty());
    assert_eq!(shunter(&end.state).block, "headshunt");
    assert_eq!(shunter(&end.state).speed_mm_per_tick, 0);
}

fn fail_and_retry() -> HandoverReport {
    drill(|live, pickup, id| {
        assert_ne!(acknowledge(live, id), Outcome::Applied);
        let delayed = sample(live, pickup, 1, BrakeFeedback::Applied);
        assert_ne!(delayed, Outcome::Applied);
        held(&live.snapshot().state, BrakeTestStage::AwaitingApplication);
        let apply = sample(live, id, 1, BrakeFeedback::Applied);
        assert_eq!(apply, Outcome::Applied);
        let old_release = sample(live, pickup, 2, BrakeFeedback::Released);
        assert_ne!(old_release, Outcome::Applied);
        let stale = sample(live, id, 1, BrakeFeedback::Released);
        assert_ne!(stale, Outcome::Applied);
        held(&live.snapshot().state, BrakeTestStage::AwaitingRelease);
        assert_eq!(sample(live, id, 2, BrakeFeedback::Failed), Outcome::Applied);
        assert_ne!(acknowledge(live, id), Outcome::Applied);
        held(&live.snapshot().state, BrakeTestStage::Failed);
        let fresh = retry(live, id);
        let late = sample(live, id, 1, BrakeFeedback::Applied);
        assert_ne!(late, Outcome::Applied);
        pass(live, fresh);

        // Neither a stale cab acknowledgement nor a throttle can use the pass.
        assert_ne!(acknowledge(live, pickup), Outcome::Applied);
        assert_ne!(acknowledge(live, id), Outcome::Applied);
        let legacy = CabRequest::AcknowledgeSeparationRecovery {
            run_id: RUN,
            client: CAB.into(),
        };
        assert_ne!(send(live, legacy), Outcome::Applied);
        let forged = live.throttle_apply(HandoverEvent::AcknowledgeBrakeRetest {
            locomotive: "shunter".into(),
            test_id: fresh,
        });
        assert_eq!(forged.outcome, Some(Outcome::NoAuthority));

        let tick = live.snapshot().state.railway.tick;
        let mut passenger_ran = false;
        for _ in 0..100 {
            live.tick(Instant::now());
            let state = live.snapshot().state;
            held(&state, BrakeTestStage::Passed);
            passenger_ran |= state
                .railway
                .locomotives
                .iter()
                .any(|train| train.id == "passenger" && train.speed_mm_per_tick > 0);
        }
        let waiting = live.snapshot();
        assert_eq!(waiting.status, LiveStatus::Running);
        assert!(passenger_ran && waiting.state.railway.tick > tick + 1);
        let railway = waiting.state.railway;
        let arrived = railway.occupancy["down-platform"].as_deref();
        assert_eq!(arrived, Some("passenger"));
        assert_eq!(railway.locks.len(), 3);
        finish(live, fresh);
    })
}

#[test]
fn retest_and_matching_acknowledgement_keep_the_original_route_until_tail_clearance() {
    let report = fail_and_retry();
    assert_eq!(report, fail_and_retry());
    let events = &report.scenario.events;
    let split = events
        .iter()
        .position(|event| matches!(event, HandoverEvent::TrainSeparated { .. }))
        .unwrap();
    let ack = events
        .iter()
        .zip(&report.steps)
        .position(|(event, step)| {
            matches!(event, HandoverEvent::AcknowledgeBrakeRetest { .. })
                && step.outcome == Some(Outcome::Applied)
        })
        .unwrap();
    assert!(report.steps[ack].commands.is_empty());
    let clear = report.steps[ack..]
        .iter()
        .position(|step| step.state.railway.occupancy[SIDING].is_none())
        .unwrap()
        + ack;
    assert!(split < ack && ack < clear);
    for step in &report.steps[split..clear] {
        locked(&step.state);
        assert!(step.state.railway.occupancy[SIDING].is_some());
    }
    locked(&report.steps[clear].state);
    // An empty siding is credible only once both 180 mm and 80 mm have crossed XO3.
    assert!(shunter(&report.steps[clear].state).position_mm > 180 + 80);

    let mut altered = report.clone();
    altered.scenario.events[ack] = HandoverEvent::AcknowledgeSeparationRecovery {
        locomotive: "shunter".into(),
    };
    assert!(replay_handover(&altered).is_err());
    let mut stale = report;
    let release = stale
        .scenario
        .events
        .iter_mut()
        .rev()
        .find_map(|event| match event {
            HandoverEvent::SampleBrakeTest {
                feedback: BrakeFeedback::Released,
                sample_id,
                ..
            } => Some(sample_id),
            _ => None,
        })
        .unwrap();
    *release = 1;
    assert!(replay_handover(&stale).is_err());
}

#[test]
fn emergency_stop_after_retest_pass_requires_a_new_attempt_before_acknowledgement() {
    drill(|live, _, id| {
        pass(live, id);
        let stop = CabRequest::EmergencyStop {
            run_id: RUN,
            client: CAB.into(),
        };
        assert_eq!(send(live, stop), Outcome::Applied);
        let stop_id = live.snapshot().state.emergency_stop_id.unwrap();
        live.tick(Instant::now());
        let stopped = live.snapshot().state;
        let verified = Some(EmergencyStopState::StandstillVerified);
        assert_eq!(stopped.emergency_stop, verified);
        held(&stopped, BrakeTestStage::Interrupted);
        let reset = CabRequest::ResetEmergencyStop {
            run_id: RUN,
            client: CAB.into(),
            stop_id,
        };
        assert_eq!(send(live, reset), Outcome::Applied);
        assert_ne!(acknowledge(live, id), Outcome::Applied);
        held(&live.snapshot().state, BrakeTestStage::Interrupted);
        let retry_id = retry(live, id);
        pass(live, retry_id);
        finish(live, retry_id);
    });
}
