//! End-to-end virtual brake proof on the R13 goods pickup.

use std::time::Instant;

use model_railway_control::{
    handover::{
        BrakeFeedback, BrakeTestMode, BrakeTestStage, HandoverEvent, HandoverState, Outcome,
        replay_handover,
    },
    maryport_live::{
        CabRequest, LayoutCueKind, LiveFeatures, LiveStatus, MaryportLive, MaryportPilot,
        OperatingSessionInput, OperatingSessionReport, replay_operating_session,
        with_maryport_live_features,
    },
    shunting::ShuntingResult,
    withrottle::ThrottleSession,
};

const CLIENT: &str = "brake-test-cab";
const FEATURES: LiveFeatures = LiveFeatures {
    session_recovery: true,
    layout_effects: false,
    live_language: false,
};

fn drill<T>(id: u64, run: impl FnOnce(&mut MaryportLive<'_, '_>) -> Result<T, String>) -> T {
    with_maryport_live_features(id, None, Some(MaryportPilot::BrakeTest), FEATURES, run).unwrap()
}

fn held(state: &HandoverState, expected: BrakeTestStage) -> usize {
    let test = state.brake_test.as_ref().unwrap();
    assert_eq!(test.stage, expected);
    assert!(!test.withdrawn);
    let train = state
        .railway
        .locomotives
        .iter()
        .find(|t| t.id == "shunter")
        .unwrap();
    assert_eq!(train.active_route.as_deref(), Some("shunt-to-siding"));
    assert_eq!(train.block, "goods-siding");
    assert_eq!(train.speed_mm_per_tick, 0);
    assert_eq!(state.leases["shunter"].requested_speed_mm_per_tick, 0);
    assert!(state.railway.wagon_pickup.as_ref().unwrap().coupled);
    for key in ["block:goods-siding", "point:xo3-yard", "block:headshunt"] {
        let lock = &state.railway.locks[key];
        assert_eq!(lock.locomotive, "shunter");
        assert_eq!(lock.route, "shunt-to-siding");
    }
    test.test_id
}

fn reach_coupling(live: &mut MaryportLive<'_, '_>) -> usize {
    let ready = live.snapshot();
    assert!(ready.maryport_r13 && ready.brake_test_drill);
    let start = CabRequest::Start {
        run_id: ready.run_id,
        client: CLIENT.to_owned(),
    };
    assert_eq!(
        live.command(start, Instant::now()).unwrap(),
        Outcome::Applied
    );
    for _ in 0..180 {
        live.tick(Instant::now());
        let snapshot = live.snapshot();
        assert!(snapshot.pickup_call.is_none());
        if snapshot.state.brake_test.is_some() {
            return held(&snapshot.state, BrakeTestStage::AwaitingApplication);
        }
    }
    panic!("R13 failed to reach the coupled stop")
}

fn sample(
    live: &mut MaryportLive<'_, '_>,
    test_id: usize,
    sample_id: u64,
    feedback: BrakeFeedback,
) -> Outcome {
    let request = CabRequest::SampleBrakeTest {
        client: CLIENT.to_owned(),
        run_id: live.snapshot().run_id,
        test_id,
        sample_id,
        feedback,
    };
    live.command(request, Instant::now()).unwrap()
}

fn retry(live: &mut MaryportLive<'_, '_>, test_id: usize) -> usize {
    let request = CabRequest::RetryBrakeTest {
        client: CLIENT.to_owned(),
        run_id: live.snapshot().run_id,
        test_id,
    };
    assert_eq!(
        live.command(request, Instant::now()).unwrap(),
        Outcome::Applied
    );
    let fresh = held(&live.snapshot().state, BrakeTestStage::AwaitingApplication);
    assert_ne!(fresh, test_id);
    fresh
}

fn finish(live: &mut MaryportLive<'_, '_>, id: usize) -> OperatingSessionReport {
    assert_eq!(
        sample(live, id, 1, BrakeFeedback::Applied),
        Outcome::Applied
    );
    held(&live.snapshot().state, BrakeTestStage::AwaitingRelease);
    assert_eq!(
        sample(live, id, 2, BrakeFeedback::Released),
        Outcome::Applied
    );
    held(&live.snapshot().state, BrakeTestStage::Passed);
    for _ in 0..80 {
        live.tick(Instant::now());
        if live.snapshot().status == LiveStatus::Complete {
            break;
        }
    }
    let finished = live.snapshot();
    assert_eq!(finished.status, LiveStatus::Complete);
    assert_eq!(
        finished.pickup_call.unwrap().kind,
        LayoutCueKind::WagonPickup
    );
    assert!(finished.state.railway.locks.is_empty());
    assert_eq!(finished.state.railway.occupancy["goods-siding"], None);
    assert_eq!(
        finished.state.railway.occupancy["down-platform"].as_deref(),
        Some("passenger")
    );
    let report = live.operating_session_report().unwrap();
    let cues = &report.layout_effects.as_ref().unwrap().cues;
    let calls = cues
        .iter()
        .filter(|cue| cue.kind == LayoutCueKind::BrakeTest)
        .collect::<Vec<_>>();
    assert_eq!(calls.len(), 1);
    let events = &report.handover.scenario.events;
    assert!(matches!(
        events[calls[0].sequence - 1],
        HandoverEvent::CoupleWagon { .. }
    ));
    let transfers = events
        .iter()
        .enumerate()
        .filter_map(|(i, event)| {
            matches!(event, HandoverEvent::WithdrawWagonPickup { .. }).then_some(i)
        })
        .collect::<Vec<_>>();
    assert_eq!(transfers.len(), 1);
    let at = transfers[0];
    let before = &report.handover.steps[at - 1].state;
    assert_eq!(held(before, BrakeTestStage::Passed), id);
    let transfer = &report.handover.steps[at];
    assert_eq!(transfer.route_decisions[0].result, ShuntingResult::Granted);
    assert!(transfer.state.brake_test.as_ref().unwrap().withdrawn);
    assert_eq!(report.handover, replay_handover(&report.handover).unwrap());
    assert_eq!(report, replay_operating_session(&report).unwrap());
    report
}

#[test]
fn fresh_brakes_are_required_even_when_the_passenger_and_radio_finish() {
    let run = || {
        drill(1, |live| {
            let id = reach_coupling(live);
            assert_eq!(
                sample(live, id, 1, BrakeFeedback::Applied),
                Outcome::Applied
            );
            assert_eq!(
                sample(live, id, 1, BrakeFeedback::Released),
                Outcome::Unreconciled
            );
            held(&live.snapshot().state, BrakeTestStage::AwaitingRelease);
            assert_eq!(sample(live, id, 2, BrakeFeedback::Failed), Outcome::Applied);
            for _ in 0..300 {
                live.tick(Instant::now());
            }
            held(&live.snapshot().state, BrakeTestStage::Failed);
            assert!(live.snapshot().pickup_call.is_none());
            let failed = live.operating_session_report().unwrap();
            assert_eq!(failed, replay_operating_session(&failed)?);
            let next = retry(live, id);
            assert_eq!(
                sample(live, id, 1, BrakeFeedback::Applied),
                Outcome::NoAuthority
            );
            Ok(finish(live, next))
        })
    };
    let report = run();
    let bytes = serde_json::to_vec(&report).unwrap();
    assert_eq!(bytes, serde_json::to_vec(&run()).unwrap());

    let mut altered = report.clone();
    let last = altered
        .inputs
        .iter()
        .rposition(|input| {
            matches!(
                input,
                OperatingSessionInput::Control {
                    event: HandoverEvent::SampleBrakeTest {
                        feedback: BrakeFeedback::Released,
                        ..
                    }
                }
            )
        })
        .unwrap();
    altered.inputs.remove(last);
    assert!(replay_operating_session(&altered).is_err());
    let mut altered = report;
    altered.handover.scenario.brake_test = Some(BrakeTestMode::Automatic);
    assert!(replay_operating_session(&altered).is_err());
}

#[test]
fn a_throttle_cannot_supply_brake_feedback_or_retry_a_failed_test() {
    drill(1, |live| {
        let test_id = reach_coupling(live);
        let forged = HandoverEvent::SampleBrakeTest {
            test_id,
            sample_id: 1,
            feedback: BrakeFeedback::Applied,
        };
        let reply = live.throttle_apply(forged);
        assert_eq!(reply.outcome, Some(Outcome::NoAuthority));
        held(&reply.state, BrakeTestStage::AwaitingApplication);
        assert_eq!(
            sample(live, test_id, 1, BrakeFeedback::Failed),
            Outcome::Applied
        );
        let reply = live.throttle_apply(HandoverEvent::RetryBrakeTest { test_id });
        assert_eq!(reply.outcome, Some(Outcome::NoAuthority));
        held(&reply.state, BrakeTestStage::Failed);
        Ok(())
    });
}

#[test]
fn restart_before_lock_transfer_retires_even_a_passed_test() {
    let saved = drill(1, |live| {
        let id = reach_coupling(live);
        assert_eq!(
            sample(live, id, 1, BrakeFeedback::Applied),
            Outcome::Applied
        );
        assert_eq!(
            sample(live, id, 2, BrakeFeedback::Released),
            Outcome::Applied
        );
        held(&live.snapshot().state, BrakeTestStage::Passed);
        Ok(live.operating_session_report().unwrap())
    });
    drill(2, |live| {
        live.restore_operating_checkpoint(&saved)?;
        live.tick(Instant::now());
        let state = live.snapshot().state;
        let id = held(&state, BrakeTestStage::Interrupted);
        let hold_id = state.session_recovery.unwrap().id;
        for request in [
            CabRequest::SampleSessionRecovery {
                client: CLIENT.to_owned(),
                run_id: 2,
                hold_id,
                sample_id: 1,
            },
            CabRequest::AcknowledgeSessionRecovery {
                client: CLIENT.to_owned(),
                run_id: 2,
                hold_id,
            },
        ] {
            assert_eq!(live.command(request, Instant::now())?, Outcome::Applied);
        }
        live.tick(Instant::now());
        held(&live.snapshot().state, BrakeTestStage::Interrupted);
        assert!(live.snapshot().pickup_call.is_none());
        let new_id = retry(live, id);
        finish(live, new_id);
        Ok(())
    });
}

#[test]
fn automatic_pickup_observes_each_phase_on_a_separate_tick() {
    with_maryport_live_features(
        1,
        None,
        Some(MaryportPilot::WagonPickup),
        LiveFeatures::default(),
        |live| {
            live.command(
                CabRequest::Start {
                    run_id: 1,
                    client: CLIENT.to_owned(),
                },
                Instant::now(),
            )?;
            // The stationary coupling operation consumes a controller poll
            // without advancing the railway clock. Observe the actual hold.
            for _ in 0..180 {
                live.tick(Instant::now());
                if live.snapshot().state.brake_test.is_some() {
                    break;
                }
            }
            let coupled = live.snapshot().state;
            assert_eq!(coupled.railway.tick, 94);
            let test_id = held(&coupled, BrakeTestStage::AwaitingApplication);
            let forged = HandoverEvent::SampleBrakeTest {
                test_id,
                sample_id: 1,
                feedback: BrakeFeedback::Failed,
            };
            let refused = live.throttle_apply(forged);
            assert_eq!(refused.outcome, Some(Outcome::NoAuthority));
            assert_eq!(
                sample(live, test_id, 1, BrakeFeedback::Applied),
                Outcome::NoAuthority
            );
            for _ in 0..60 {
                live.tick(Instant::now());
            }
            let report = live.report();
            let samples = report
                .scenario
                .events
                .iter()
                .zip(&report.steps)
                .filter_map(|(event, step)| {
                    if let HandoverEvent::SampleBrakeTest { feedback, .. } = event {
                        Some((*feedback, step.state.railway.tick))
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>();
            // R13 reference pickup reaches contact at 94. Coupling itself supplies no brake proof.
            assert_eq!(
                samples,
                [(BrakeFeedback::Applied, 95), (BrakeFeedback::Released, 96)]
            );
            assert_eq!(live.snapshot().status, LiveStatus::Complete);
            assert_eq!(report, replay_handover(&report)?);
            Ok(())
        },
    )
    .unwrap();
}
