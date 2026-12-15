//! Virtual accessory site. Check physical observations separately from commands.

use model_railway_control::accessory_node::{
    Action, Indication, Node, Phase, replay_accessory, validate_sites,
};

const FIRST: [Option<bool>; 2] = [Some(true), Some(false)];
const SECOND: [Option<bool>; 2] = [Some(false), Some(true)];

fn until(node: &mut Node, phase: Phase) {
    for _ in 0..32 {
        if node.state().phase == phase {
            return;
        }
        node.step(Action::Tick);
    }
    panic!("never reached {phase:?} from {:?}", node.state());
}

fn ready() -> Node {
    let mut node = Node::default();
    assert!(node.step(Action::Reserve));
    until(&mut node, Phase::Ready);
    assert!(node.state().can_move);
    node
}

fn finish(node: &mut Node) {
    assert!(node.step(Action::Move));
    until(node, Phase::Returning);
    assert!(!node.state().tail_clear);
    assert_eq!(node.state().tail_position, 95);
    assert_eq!(node.state().signal.commanded, Indication::Danger);
    verify_release(node);
}

fn verify_release(node: &mut Node) {
    until(node, Phase::Complete);
    let end = node.state();
    assert_eq!(end.position, 100);
    assert!(end.tail_clear && end.locks.is_empty());
    assert_eq!(end.tail_position, 100);
    assert_eq!(end.signal.contacts, FIRST);
    assert_eq!(end.signal.observed, Indication::Danger);

    // Even a single step with a missing lock or a changed owner is a failure.
    let report = node.report();
    let start = report.steps.iter().position(|s| !s.state.locks.is_empty());
    let steps = &report.steps[start.unwrap()..];
    let locks = &steps[0].state.locks;
    assert_eq!(locks.len(), 3);
    for key in ["block:approach", "point:P01", "block:reverse-hold"] {
        assert_eq!(locks[key].locomotive, "08317");
        assert_eq!(locks[key].route, "approach-to-reverse");
    }
    for step in &steps[..steps.len() - 1] {
        assert_eq!(&step.state.locks, locks);
    }
    assert_eq!(&replay_accessory(report).unwrap(), report);
}

fn recover(node: &mut Node) {
    let stopped = node.state().position;
    assert_eq!(node.state().phase, Phase::Held);
    assert!(node.state().recovery_required);
    assert!(!node.state().can_move);
    assert_eq!(&replay_accessory(node.report()).unwrap(), node.report());
    assert!(!node.step(Action::Conflict));
    assert!(!node.step(Action::Move));
    assert!(!node.step(Action::Acknowledge));
    assert!(node.step(Action::Restore));
    assert!(!node.state().heartbeat_fresh);
    assert_eq!(node.state().point.contacts, [None; 2]);
    assert_eq!(node.state().signal.contacts, [None; 2]);
    assert!(!node.state().can_acknowledge);
    assert!(!node.step(Action::Acknowledge));
    for _ in 0..2 {
        assert!(node.step(Action::Tick));
        assert!(!node.state().detector_valid);
        assert!(!node.state().tail_clear);
        assert!(!node.step(Action::Acknowledge));
    }
    for _ in 0..20 {
        node.step(Action::Tick);
        assert!(node.state().recovery_required);
        assert!(!node.state().can_move);
        assert_eq!(node.state().position, stopped);
    }
    assert!(node.state().can_acknowledge);
    assert_eq!(node.state().signal.observed, Indication::Danger);
    assert!(!node.step(Action::Move));
    assert!(node.step(Action::Acknowledge));
    assert!(!node.step(Action::Acknowledge));
    if stopped == 100 {
        assert_eq!(node.state().phase, Phase::Returning);
        assert_eq!(node.state().signal.commanded, Indication::Danger);
        assert!(!node.step(Action::Move));
        verify_release(node);
        return;
    }
    until(node, Phase::Ready);
    assert_eq!(node.state().position, stopped);
    finish(node);
}

#[test]
fn va01_point_travel_precedes_semaphore_clear_and_locks_out_other_routes() {
    let mut node = Node::default();
    assert_eq!(node.state().point.contacts, FIRST);
    assert_eq!(node.state().signal.contacts, FIRST);
    assert!(!node.step(Action::Move));
    assert!(node.step(Action::Reserve));
    assert_eq!(node.state().locks.len(), 3);
    let request = node.state().request.as_ref().unwrap();
    assert_eq!(request.locomotive, "shunter");
    assert_eq!(request.route, "up-to-siding");
    assert!(!node.step(Action::Reserve));
    assert!(!node.step(Action::Conflict));
    for _ in 0..3 {
        node.step(Action::Tick);
        let state = node.state();
        assert!((1..100).contains(&state.point.position));
        assert_eq!(state.point.contacts, [Some(false); 2]);
        assert_eq!(state.point.observed, Indication::Unknown);
        assert_eq!(state.signal.commanded, Indication::Danger);
        assert_eq!(state.signal.position, 0);
        assert!(!node.step(Action::Move));
    }
    until(&mut node, Phase::ClearingSignal);
    assert_eq!(node.state().point.contacts, SECOND);
    node.step(Action::Tick);
    assert!((1..100).contains(&node.state().signal.position));
    assert_eq!(node.state().signal.contacts, [Some(false); 2]);
    assert!(!node.step(Action::Move));
    until(&mut node, Phase::Ready);
    assert_eq!(node.state().signal.contacts, SECOND);
    assert_eq!(node.state().position, 0);
    finish(&mut node);
}

#[test]
fn va02_jammed_point_or_arm_times_out_without_authority() {
    for fault in [Action::JamPoint, Action::JamSignal] {
        let mut node = Node::default();
        assert!(node.step(fault));
        assert!(!node.step(Action::JamSignal));
        assert!(node.step(Action::Reserve));
        assert!(!node.step(Action::Restore));
        until(&mut node, Phase::Held);
        let state = node.state();
        assert_eq!(state.position, 0);
        if fault == Action::JamPoint {
            assert!((1..100).contains(&state.point.position));
            assert_eq!(state.signal.position, 0);
        } else {
            assert!((1..100).contains(&state.signal.position));
        }
        recover(&mut node);
    }
    let mut node = ready();
    assert!(node.step(Action::Contradiction));
    assert_eq!(node.state().point.contacts, [Some(true); 2]);
    assert_eq!(node.state().point.observed, Indication::Conflict);
    recover(&mut node);
}

#[test]
fn va03_link_loss_and_reboot_never_home_the_point_or_accept_old_messages() {
    for fault in [Action::WifiLoss, Action::NodeReset] {
        let mut node = ready();
        let epoch = node.state().epoch;
        assert!(node.step(fault));
        assert!(!node.state().online);
        assert!(node.step(Action::Restore));
        // Stale feedback must not repopulate the newly invalidated contacts.
        assert!(!node.step(Action::StaleSample));
        assert_eq!(node.state().signal.contacts, [None; 2]);
        node.step(Action::Tick);
        let arm = node.state().signal.position;
        assert!(!node.step(Action::StaleCommand));
        assert_eq!(node.state().signal.position, arm);
        for _ in 0..20 {
            node.step(Action::Tick);
            assert_eq!(node.state().point.position, 100);
            assert!(node.state().recovery_required);
        }
        assert!(node.state().epoch > epoch);
        assert!(node.state().can_acknowledge);
        assert!(node.step(Action::PowerLoss));
        assert!(!node.state().can_acknowledge);
        recover(&mut node);
    }
}

#[test]
fn va04_power_loss_leaves_a_clear_arm_unverified_even_when_danger_is_requested() {
    let mut node = ready();
    assert!(node.step(Action::PowerLoss));
    for _ in 0..6 {
        node.step(Action::Tick);
        let state = node.state();
        assert!(!state.power);
        assert_eq!(state.signal.position, 100);
        assert_eq!(state.signal.contacts, [None; 2]);
        assert_eq!(state.signal.observed, Indication::Unknown);
        assert_eq!(state.signal.commanded, Indication::Danger);
    }
    recover(&mut node);
}

#[test]
fn va05_fault_in_motion_stops_the_train_and_retains_the_fouling_zone() {
    for fault in [
        Action::BrokenPointLead,
        Action::BrokenSignalLead,
        Action::FeederLoss,
        Action::StaleHeartbeat,
        Action::DetachedWagon,
    ] {
        let mut node = ready();
        assert!(node.step(Action::Move));
        for _ in 0..3 {
            node.step(Action::Tick);
        }
        assert_eq!(node.state().position, 15);
        assert!(node.step(fault));
        let state = node.state();
        match fault {
            Action::BrokenPointLead => assert_eq!(state.point.observed, Indication::Unknown),
            Action::BrokenSignalLead => assert_eq!(state.signal.observed, Indication::Unknown),
            Action::FeederLoss => assert!(!state.feeder),
            Action::StaleHeartbeat => assert!(!state.heartbeat_fresh),
            Action::DetachedWagon => assert!(!state.tail_clear),
            _ => unreachable!(),
        }
        for _ in 0..24 {
            node.step(Action::Tick);
            assert_eq!(node.state().position, 15);
            assert!(!node.state().tail_clear);
        }
        recover(&mut node);
    }
}

#[test]
fn va05_fault_after_head_arrival_revokes_tail_proof_without_a_second_departure() {
    for fault in [Action::DetachedWagon, Action::FeederLoss] {
        let mut node = ready();
        assert!(node.step(Action::Move));
        until(&mut node, Phase::Returning);
        node.step(Action::Tick);
        assert!(node.state().tail_clear);
        assert!(node.step(fault));
        assert!(!node.state().tail_clear);
        assert_eq!(node.state().position, 100);
        recover(&mut node);
    }
}

#[test]
fn va06_duplicate_exports_and_altered_records_are_refused() {
    assert!(validate_sites(&[]).is_err());
    assert!(validate_sites(&[("P01", " ")]).is_err());
    assert!(validate_sites(&[("P01", " p01 ")]).is_err());
    assert!(validate_sites(&[("P01", "S01"), ("P01", "S02")]).is_err());
    assert!(validate_sites(&[("P01", "S01"), ("P02", "S01")]).is_err());
    validate_sites(&[("P01", "S01"), ("P02", "S02")]).unwrap();

    let run = || {
        let mut node = ready();
        finish(&mut node);
        node.report().clone()
    };
    let mut report = run();
    assert_eq!(report, run());
    report.steps[0].state.locks.remove("point:P01").unwrap();
    assert!(replay_accessory(&report).is_err());
    let mut report = run();
    report.steps[0].state.request = None;
    assert!(replay_accessory(&report).is_err());
    let mut report = run();
    report.steps[0].state.signal.contacts = SECOND;
    assert!(replay_accessory(&report).is_err());
}

#[test]
fn fault_at_each_route_tick_requires_fresh_proof_and_preserves_the_same_locks() {
    // Eight actuator ticks, Ready, twenty movement ticks and four return ticks.
    // Challenge both boundaries of each phase, including the arrival tick.
    for fault in [
        Action::BrokenPointLead,
        Action::BrokenSignalLead,
        Action::Contradiction,
        Action::WifiLoss,
        Action::NodeReset,
        Action::PowerLoss,
        Action::FeederLoss,
        Action::StaleHeartbeat,
        Action::DetachedWagon,
    ] {
        for at in 0..32 {
            let mut node = Node::default();
            assert!(node.step(Action::Reserve));
            for _ in 0..at {
                if node.state().phase == Phase::Ready {
                    assert!(node.step(Action::Move));
                }
                assert!(node.step(Action::Tick));
            }
            let before = node.state().clone();
            if fault == Action::DetachedWagon && at < 8 {
                assert!(!node.step(fault));
                assert_eq!(node.state(), &before);
                continue;
            }
            assert!(node.step(fault), "{fault:?} at {at}");
            assert_eq!(node.state().phase, Phase::Held);
            assert_eq!(node.state().position, before.position);
            assert_eq!(node.state().locks, before.locks);
            assert_eq!(node.state().signal.commanded, Indication::Danger);
            assert!(!node.state().tail_clear);
            assert!(!node.state().can_move);
            recover(&mut node);
        }
    }
}
