use super::*;
use crate::handover::{HandoverEvent, HandoverScenario, SessionRecoveryReason, with_session};
use crate::handover::{SeparationRecovery, SeparationStage, SidingRecovery};
use crate::maryport_live::{LiveFeatures, MaryportPilot, with_maryport_plan};
use crate::passing_loop::RouteRequest;
use crate::shunting::{ShuntingResult, ShuntingRoute};

pub(in crate::handover) fn r13() -> HandoverScenario {
    with_maryport_plan(
        1,
        None,
        Some(MaryportPilot::SignalledTimetable),
        LiveFeatures::default(),
        true,
        |live| Ok(live.report().scenario),
    )
    .unwrap()
}

pub(in crate::handover) fn reserve_opening(session: &mut Session<'_>) {
    session.apply(&HandoverEvent::Reverse {
        locomotive: SHUNTER.into(),
    });
    let granted = session.apply(&HandoverEvent::ReserveRoutes {
        requests: vec![RouteRequest {
            locomotive: SHUNTER.into(),
            route: UP_TO_SIDING.into(),
        }],
    });
    assert_eq!(granted.route_decisions[0].result, ShuntingResult::Granted);
    assert_eq!(granted.state.railway.locks.len(), 5);
}

fn exercise(scenario: &HandoverScenario, check: impl FnOnce(&mut Session<'_>)) {
    with_session(scenario, |s| {
        check(s);
        Ok(())
    })
    .unwrap();
}

pub(in crate::handover) fn hold_at_danger(session: &mut Session<'_>) {
    assert_eq!(session.start_xo3_drill(), Outcome::Applied);
    assert_eq!(session.start_xo3_drill(), Outcome::NoAuthority);
    reserve_opening(session);
    for _ in 0..4 {
        session.apply(&HandoverEvent::Tick {});
    }
    assert_eq!(session.xo3.as_ref().unwrap().phase, Xo3Phase::Held);
    assert!(session.xo3_recovery_ready());
}

#[test]
fn starting_the_drill_requires_an_idle_layout_with_the_r13_alignment() {
    let mut scenario = r13();
    exercise(&scenario, |s| {
        assert_eq!(s.test_stale_xo3_feedback(), Outcome::NoAuthority);
        assert_eq!(s.repair_xo3(1, Xo3Fault::Jam), Outcome::Unreconciled);
        s.apply(&HandoverEvent::Tick {});
        assert_eq!(s.start_xo3_drill(), Outcome::NoAuthority);
    });
    exercise(&scenario, |s| {
        reserve_opening(s);
        let locks = s.simulation.state().locks;
        assert_eq!(s.start_xo3_drill(), Outcome::NoAuthority);
        assert_eq!(s.simulation.state().locks, locks);
        assert!(s.xo3.is_none());
    });
    scenario.route_signals.clear();
    exercise(&scenario, |s| {
        assert_eq!(s.start_xo3_drill(), Outcome::NoAuthority);
    });
}

#[test]
fn an_active_speed_request_prevents_start_even_when_both_points_are_free() {
    let mut scenario = r13();
    scenario.handover.routes.push(ShuntingRoute {
        id: "up-approach".into(),
        blocks: vec!["up-east".into(), "up-ne-liftout".into()],
    });
    exercise(&scenario, |s| {
        let request = RouteRequest {
            locomotive: SHUNTER.into(),
            route: "up-approach".into(),
        };
        s.simulation.reserve(&request).unwrap();
        assert!(!s.all_stopped_and_reconciled());
        assert_eq!(s.simulation.point_lock_owner(MAIN), None);
        assert_eq!(s.simulation.point_lock_owner(YARD), None);
        assert_eq!(s.start_xo3_drill(), Outcome::NoAuthority);
    });
}

#[test]
fn a_normal_lock_or_an_inverted_point_blocks_start() {
    let mut scenario = r13();
    // A locked Normal point looks ready but belongs to another route.
    scenario.handover.routes.push(ShuntingRoute {
        id: "through".into(),
        blocks: vec!["up-east".into(), "up-xo1-xo3".into()],
    });
    exercise(&scenario, |s| {
        s.apply(&HandoverEvent::Reverse {
            locomotive: SHUNTER.into(),
        });
        let request = RouteRequest {
            locomotive: SHUNTER.into(),
            route: "through".into(),
        };
        s.simulation.reserve_movement(&request, true).unwrap();
        assert_eq!(s.simulation.point_lock_owner(MAIN), Some(SHUNTER));
        assert_eq!(s.start_xo3_drill(), Outcome::NoAuthority);
    });
    let yard = scenario
        .handover
        .points
        .iter_mut()
        .find(|p| p.id == YARD)
        .unwrap();
    std::mem::swap(&mut yard.normal, &mut yard.reverse);
    exercise(&scenario, |s| {
        assert_eq!(s.start_xo3_drill(), Outcome::NoAuthority);
    });
}

#[test]
fn other_recovery_holds_or_new_speed_demand_veto_reconnection() {
    exercise(&r13(), |s| {
        hold_at_danger(s);
        let before = s.xo3.clone();
        let refuse = |s: &mut Session<'_>| {
            assert_eq!(s.restore_xo3_feedback(None), Outcome::Unreconciled);
            assert_eq!(s.xo3, before);
        };
        s.detector_recovery_required = true;
        refuse(s);
        s.detector_recovery_required = false;
        s.siding_recovery = Some(SidingRecovery {
            sample_floor: 1,
            standstill_verified: true,
        });
        refuse(s);
        s.siding_recovery = None;
        s.separation_recovery = Some(SeparationRecovery {
            locomotive: SHUNTER.into(),
            sample_floor: 1,
            verify_after_tick: 4,
            restarting: true,
            stage: SeparationStage::Recoupled,
        });
        refuse(s);
        s.separation_recovery = None;
        s.simulation.set_handover_speed(SHUNTER, 10).unwrap();
        refuse(s);
        s.simulation.set_handover_speed(SHUNTER, 0).unwrap();
        assert_eq!(s.restore_xo3_feedback(None), Outcome::Applied);
    });
}

#[test]
fn reconnect_cannot_replace_a_fault_or_inject_one_at_full_travel() {
    exercise(&r13(), |s| {
        hold_at_danger(s);
        for damage in [
            (true, false, 75),
            (false, true, 75),
            (false, false, 0),
            (false, false, 100),
        ] {
            let yard = &mut s.xo3.as_mut().unwrap().yard;
            (yard.online, yard.jammed, yard.servo.position) = damage;
            let before = s.xo3.clone();
            let result = s.restore_xo3_feedback(Some(Xo3Fault::ContactConflict));
            assert_eq!(result, Outcome::Unreconciled);
            assert_eq!(s.xo3, before);
        }
    });
}

#[test]
fn repaired_points_need_four_fresh_pairs_and_the_current_acknowledgement() {
    for fault in [Xo3Fault::Jam, Xo3Fault::ContactConflict] {
        exercise(&r13(), |s| {
            hold_at_danger(s);
            let locks = s.simulation.state().locks;
            assert_eq!(s.restore_xo3_feedback(Some(fault)), Outcome::Applied);
            let epoch = s.xo3.as_ref().unwrap().yard.epoch;
            assert_eq!(s.repair_xo3(epoch, fault), Outcome::Unreconciled);
            s.apply(&HandoverEvent::Tick {});
            let before = s.xo3.clone();
            assert_eq!(s.test_stale_xo3_feedback(), Outcome::Unreconciled);
            assert_eq!(s.repair_xo3(epoch - 1, fault), Outcome::Unreconciled);
            assert_eq!(s.xo3, before);
            assert_eq!(s.repair_xo3(epoch, fault), Outcome::Applied);
            let reset = s.xo3.as_ref().unwrap();
            assert_eq!(reset.main.sample_tick, None);
            assert_eq!(reset.yard.sample_tick, None);
            let current = reset.yard.epoch;
            assert!(current > epoch);
            for count in 1..=4 {
                s.apply(&HandoverEvent::Tick {});
                assert_eq!(s.xo3.as_ref().unwrap().matching_ticks, count);
                assert_eq!(s.simulation.state().locks, locks);
                assert!(s.route_signal_holds(SHUNTER));
            }
            let tick = s.simulation.tick();
            assert_eq!(s.acknowledge_xo3(epoch, tick), Outcome::Unreconciled);
            assert_eq!(s.acknowledge_xo3(current, tick - 1), Outcome::Unreconciled);
            assert!(s.route_signal_holds(SHUNTER));
            assert_eq!(s.acknowledge_xo3(current, tick), Outcome::Applied);
            assert!(!s.route_signal_holds(SHUNTER));
            assert_eq!(s.simulation.state().locks, locks);
        });
    }
}

#[test]
fn acknowledgement_rechecks_the_count_contacts_and_station_after_restart() {
    exercise(&r13(), |s| {
        hold_at_danger(s);
        let locks = s.simulation.state().locks;
        s.apply(&HandoverEvent::HoldSession {
            reason: SessionRecoveryReason::Restart,
        });
        s.apply(&HandoverEvent::Tick {});
        assert_eq!(s.restore_xo3_feedback(None), Outcome::Applied);
        for _ in 0..4 {
            s.apply(&HandoverEvent::Tick {});
        }
        let proved = s.xo3.clone().unwrap();
        let epoch = proved.yard.epoch;
        let tick = s.simulation.tick();
        let refuse = |s: &mut Session<'_>| {
            assert_eq!(s.acknowledge_xo3(epoch, tick), Outcome::Unreconciled);
            assert!(s.xo3_pending());
            assert_eq!(s.simulation.state().locks, locks);
        };
        s.xo3.as_mut().unwrap().matching_ticks = 3;
        refuse(s);
        s.xo3 = Some(proved.clone());
        s.xo3.as_mut().unwrap().yard.servo.contacts = [Some(true); 2];
        refuse(s);
        s.xo3 = Some(proved);
        s.session_recovery.hold.as_mut().unwrap().station_ready = false;
        refuse(s);
        s.session_recovery.hold.as_mut().unwrap().station_ready = true;
        assert_eq!(s.acknowledge_xo3(epoch, tick), Outcome::Applied);
        assert!(!s.xo3_pending());
    });
}

#[test]
fn a_repair_needs_one_unambiguous_fault_and_live_main_proof() {
    let mut jam = tests::three_fresh_pairs();
    jam.yard.servo.position = 75;
    jam.yard.jammed = true;
    jam.advance(4, true);
    assert_eq!(jam.observed_fault(4), Some(Xo3Fault::Jam));

    let mut conflict = tests::three_fresh_pairs();
    conflict.yard.contact_conflict = true;
    conflict.advance(4, true);
    assert_eq!(conflict.observed_fault(4), Some(Xo3Fault::ContactConflict));

    // Change one part of a previously valid diagnosis at a time.
    let defects: [fn(&mut Xo3Snapshot); 9] = [
        |p| p.phase = Xo3Phase::Held,
        |p| p.matching_ticks = 1,
        |p| p.yard.online = false,
        |p| p.yard.servo.commanded = Indication::Normal,
        |p| p.main.servo.commanded = Indication::Normal,
        |p| p.main.sample_tick = Some(3),
        |p| p.yard.servo.observed = Indication::Reverse,
        |p| p.yard.servo.contacts = [None; 2],
        |p| p.yard.jammed = !p.yard.jammed,
    ];
    for fault in [&jam, &conflict] {
        for damage in defects {
            let mut damaged = fault.clone();
            damage(&mut damaged);
            assert_eq!(damaged.observed_fault(4), None, "{damaged:?}");
        }
    }
    jam.yard.servo.position = 100;
    assert_eq!(jam.observed_fault(4), None);
    conflict.yard.contact_conflict = false;
    assert_eq!(conflict.observed_fault(4), None);
}

#[test]
fn losing_standstill_or_the_point_command_interrupts_proof() {
    let mut pair = tests::three_fresh_pairs();
    pair.advance(4, false);
    assert!(pair.both_reverse(4));
    assert_eq!(pair.matching_ticks, 0);
    assert_eq!(pair.phase, Xo3Phase::Checking);
    pair.advance(5, true);
    assert_eq!(pair.matching_ticks, 1);
    pair.yard.target(None);
    assert!(!pair.yard.online);
    assert_eq!(pair.yard.sample_tick, None);
    assert_eq!(pair.yard.servo.observed, Indication::Unknown);
    pair.advance(6, true);
    assert_eq!(pair.matching_ticks, 0);
    pair.main.target(Some(PointPosition::Normal));
    assert!(!pair.main.partway_to_reverse());
    assert!(!pair.both_reverse(6));
}

#[test]
fn only_a_current_acknowledgement_can_arm_loss_and_standstill_cannot_trigger_it() {
    exercise(&r13(), |s| {
        assert!(!loss_due(&s.simulation));
        hold_at_danger(s);
        let locks = s.simulation.state().locks;
        assert_eq!(s.restore_xo3_feedback(None), Outcome::Applied);
        for _ in 0..4 {
            s.apply(&HandoverEvent::Tick {});
        }
        let pair = s.xo3.clone().unwrap();
        let epoch = pair.yard.epoch;
        let tick = s.simulation.tick();
        for (link, sample) in [(epoch - 1, tick), (epoch, tick - 1)] {
            let result = s.acknowledge_xo3_with_loss(link, sample);
            assert_eq!(result, Outcome::Unreconciled);
            assert_eq!(s.xo3.as_ref(), Some(&pair));
            assert!(s.route_signal_holds(SHUNTER));
        }
        assert_eq!(s.acknowledge_xo3_with_loss(epoch, tick), Outcome::Applied);
        // A green aspect alone cannot trip the drill. Leave speed demand at zero.
        for _ in 0..20 {
            s.apply(&HandoverEvent::Tick {});
            let pair = s.xo3.as_ref().unwrap();
            assert_eq!(pair.approach_loss, Some(Xo3ApproachLoss::Armed));
            assert!(pair.yard.online);
            assert!(s.stopped_and_reconciled(SHUNTER));
            assert!(!s.route_signal_holds(SHUNTER));
            assert_eq!(s.simulation.state().locks, locks);
        }
    });
}

#[test]
fn loss_trips_at_the_approach_boundary_even_after_a_pause_one_mm_outside() {
    exercise(&r13(), |s| {
        hold_at_danger(s);
        let locks = s.simulation.state().locks;
        assert_eq!(s.restore_xo3_feedback(None), Outcome::Applied);
        for _ in 0..4 {
            s.apply(&HandoverEvent::Tick {});
        }
        let epoch = s.xo3.as_ref().unwrap().yard.epoch;
        let sample = s.simulation.tick();
        assert_eq!(s.acknowledge_xo3_with_loss(epoch, sample), Outcome::Applied);
        let drive = |speed| HandoverEvent::AutoSpeed {
            locomotive: SHUNTER.into(),
            epoch: 0,
            speed_mm_per_tick: speed,
        };
        // The consist starts at 260 mm. Fifteen steps of 135 mm put its
        // head 1,201 mm from the lead. Elapsed time must not fire the fault.
        assert_eq!(s.apply(&drive(135)).outcome, Some(Outcome::Applied));
        for _ in 0..15 {
            s.apply(&HandoverEvent::Tick {});
        }
        assert_eq!(s.apply(&drive(0)).outcome, Some(Outcome::Applied));
        s.apply(&HandoverEvent::Tick {});
        let head = s.simulation.control_observation(SHUNTER).unwrap();
        assert_eq!(head.observation.position_mm, 2285);
        assert!(s.stopped_and_reconciled(SHUNTER));
        assert!(!s.route_signal_holds(SHUNTER));

        assert_eq!(s.apply(&drive(1)).outcome, Some(Outcome::Applied));
        s.apply(&HandoverEvent::Tick {});
        let head = s.simulation.control_observation(SHUNTER).unwrap();
        assert_eq!(head.observation.position_mm, 2286);
        assert_eq!(head.observation.speed_mm_per_tick, 1);
        assert_eq!(head.requested_speed_mm_per_tick, 0);
        let loss = s.xo3.clone().unwrap();
        assert_eq!(loss.approach_loss, Some(Xo3ApproachLoss::Tripped));
        assert!(!loss.standstill_verified);
        assert!(s.route_signal_holds(SHUNTER));
        assert_eq!(s.apply(&drive(1)).outcome, Some(Outcome::NoAuthority));
        let duplicate = s.acknowledge_xo3_with_loss(epoch, sample);
        assert_eq!(duplicate, Outcome::Unreconciled);
        assert_eq!(s.xo3.as_ref(), Some(&loss));
        s.apply(&HandoverEvent::Tick {});
        assert!(s.stopped_and_reconciled(SHUNTER));
        assert!(s.route_signal_holds(SHUNTER));
        assert_eq!(s.simulation.state().locks, locks);
    });
}
