use super::*;
use crate::handover::Outcome::{Applied, NoAuthority, Unreconciled};
use crate::handover::xo3::recovery_tests::{r13, reserve_opening};
use crate::handover::{HandoverEvent, PointProofConfig, with_session};

const SIGNAL: &str = "workington-shunt";

fn workington(session: &Session<'_>) -> RouteSignalObservation {
    session
        .route_signal_observations()
        .into_iter()
        .find(|signal| signal.id == SIGNAL)
        .unwrap()
}

#[test]
fn a_post_inside_the_approach_replaces_only_after_the_leading_end_passes() {
    let mut scenario = r13();
    let signals = &mut scenario.route_signals;
    let signal = signals.iter_mut().find(|s| s.id == SIGNAL).unwrap();
    // The reversed shunter and wagon start 260 mm into Up East. Use a
    // different post and speed from MS48 to distinguish distance from time.
    signal.post_distance_mm = Some(261);
    with_session(&scenario, |s| {
        reserve_opening(s);
        let locks = s.simulation.state().locks;
        let crawl = HandoverEvent::AutoSpeed {
            locomotive: "shunter".into(),
            epoch: 0,
            speed_mm_per_tick: 1,
        };
        assert_eq!(s.apply(&crawl).outcome, Some(Applied));
        use SignalAspect::{Green, Red};
        for (position, aspect) in [(260, Green), (261, Green), (262, Red)] {
            let train = s.simulation.control_observation("shunter").unwrap();
            assert_eq!(train.observation.position_mm, position);
            let head = workington(s);
            assert_eq!(head.post_distance_mm, Some(261));
            assert_eq!(head.aspect, aspect);
            assert!(!head.holds_movement);
            assert_eq!(s.simulation.state().locks, locks);
            s.apply(&HandoverEvent::Tick {});
        }
        Ok(())
    })
    .unwrap();
}

#[test]
fn reject_posts_at_or_outside_the_approach_ends() {
    for distance in [0, 3_486, 3_487, u32::MAX] {
        let mut scenario = r13();
        let signals = &mut scenario.route_signals;
        let signal = signals.iter_mut().find(|s| s.id == SIGNAL).unwrap();
        signal.post_distance_mm = Some(distance);
        let error = with_session(&scenario, |_| Ok(())).unwrap_err();
        assert!(error.contains("post must be inside up-east"));
    }
}

#[test]
fn the_workington_name_cannot_authorize_a_different_train_route_or_boundary() {
    let changes: [fn(&mut RouteSignalConfig); 4] = [
        |c| c.route = "shunt-to-siding".into(),
        |c| c.locomotive = "passenger".into(),
        |c| c.approach_block = "up-west".into(),
        |c| c.protected_block = "up-xo1-xo3".into(),
    ];
    for change in changes {
        with_session(&r13(), |s| {
            assert!(s.has_workington_signal());
            // Damage one field in the association after configuration.
            let signal = s
                .route_signals
                .iter_mut()
                .find(|signal| signal.config.id == SIGNAL)
                .unwrap();
            change(&mut signal.config);
            assert!(!s.has_workington_signal());
            assert_eq!(s.start_xo3_drill(), NoAuthority);
            assert!(s.xo3.is_none());
            assert!(s.simulation.state().locks.is_empty());
            Ok(())
        })
        .unwrap();
    }
}

#[test]
fn a_clear_entrance_needs_both_route_locks_and_independent_point_proof() {
    let mut scenario = r13();
    let point = "xo3-main";
    scenario.point_proof = Some(PointProofConfig {
        point: point.into(),
    });
    with_session(&scenario, |s| {
        let signal = s.workington_signal().unwrap();
        assert!(!s.workington_proved());
        let entrance = s.authorized_entrance(signal);
        assert!(matches!(entrance, EntranceObservation::Unproved));
        reserve_opening(s);
        let locks = s.simulation.state().locks;
        assert!(s.workington_proved());
        assert_eq!(workington(s).aspect, SignalAspect::Green);

        assert_eq!(s.fail_point_feedback(point), Applied);
        assert_eq!(workington(s).aspect, SignalAspect::Red);
        assert_eq!(s.restore_point_feedback(point), Applied);
        let held = workington(s);
        assert_eq!(held.clear_sample_tick, Some(s.simulation.tick()));
        assert_eq!(held.aspect, SignalAspect::Red);
        assert!(held.holds_movement);
        assert_eq!(held.effective_speed_limit_mm_per_tick, Some(0));
        assert_eq!(s.acknowledge_point_proof(point), Applied);
        assert_eq!(workington(s).aspect, SignalAspect::Green);
        assert_eq!(s.simulation.state().locks, locks);
        Ok(())
    })
    .unwrap();
}

#[test]
fn signal_acknowledgement_rechecks_sample_age_detector_and_station_demand() {
    with_session(&r13(), |s| {
        reserve_opening(s);
        let locks = s.simulation.state().locks;
        let refuse = |s: &mut Session<'_>| {
            assert_eq!(s.acknowledge_route_signal(SIGNAL), Unreconciled);
            assert_eq!(workington(s).aspect, SignalAspect::Red);
            assert_eq!(s.simulation.state().locks, locks);
        };
        assert_eq!(s.lose_route_signal_feedback(SIGNAL), Applied);
        assert!(!s.workington_proved());
        assert_eq!(workington(s).proof, RouteSignalProof::FeedbackLost);
        assert_eq!(s.restore_route_signal_feedback(SIGNAL), Applied);
        refuse(s); // No sample since restoration.
        s.observe_route_signals();
        s.simulation.advance_tick_holding_routes();
        refuse(s); // Clear, but from the previous tick.

        s.observe_route_signals();
        let block = "xo3-lead";
        assert_eq!(s.lose_detector(block, &mut Effects::default()), Applied);
        refuse(s); // Detector loss in the same tick as a clear sample.
        assert_eq!(s.refresh_detector(block), Applied);
        assert_eq!(s.acknowledge_detector(block), Applied);
        s.observe_route_signals();
        s.simulation.set_handover_speed("shunter", 1).unwrap();
        refuse(s);
        s.protect_route_signals(&mut Effects::default());
        assert_eq!(s.state().leases["shunter"].requested_speed_mm_per_tick, 0);
        assert_eq!(s.acknowledge_route_signal(SIGNAL), Applied);
        assert_eq!(workington(s).aspect, SignalAspect::Green);
        assert_eq!(s.simulation.state().locks, locks);
        Ok(())
    })
    .unwrap();
}
