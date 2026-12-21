//! Hand-calculated comparisons and damaged evidence for the late approach.

use super::*;
use Condition::*;
use estimate::Range;

#[test]
fn reproduce_slow_final_steps_without_moving_the_berth() {
    let check = |rate, mode, expected: &[u32]| {
        let setup = Setup::new(1, 360, rate, mode, 1);
        let result = run(setup);
        let loss = mode.loss();
        let steps = evidence::check_motion(setup.case, &result.trial, loss, loss);
        assert_eq!(steps, expected);
        assert_eq!(steps.iter().sum::<u32>(), 1770);
    };
    let weak = [60, 120, 180, 240, 300, 295, 234, 174, 113, 53, 1, 0];
    let normal = [60, 120, 180, 240, 300, 295, 226, 174, 113, 53, 9, 0];
    let strong = [60, 120, 180, 240, 300, 295, 222, 173, 113, 52, 15, 0];
    check(61, Clean, &weak);
    check(69, Clean, &normal);
    check(73, Loss, &strong);

    // The earlier 219 limit remains binding even at an exact position.
    let setup = Setup::new(2, 219, 73, Loss, 1);
    let result = run(setup);
    let range = result.data.estimate.decision.unwrap();
    assert_eq!((range.low, range.high), (1708, 1708));
    assert_eq!(&result.trial.demands[10..], &[61, 0]);
    let steps = evidence::motion(setup.case, &result.trial, 1);
    assert_eq!(steps.iter().sum::<u32>(), 1769);
}

#[test]
fn resolve_shifted_markers_only_with_an_independent_reference() {
    // Same marker packets. With a late grid too, the front looks
    // exactly like a train one millimetre further back on a true grid.
    let markers_only = run(Setup::new(1, 360, 69, Late, 0));
    let calibrated = run(Setup::new(1, 360, 69, Late, 1));
    let common = run(Setup::new(1, 360, 69, Common, 1));
    let other = run(Setup::new(1, 360, 70, Clean, 1));
    let a = &calibrated.data;
    let b = &common.data;
    assert_eq!(a.pair, b.pair);
    assert_eq!(a.prior, b.prior);
    assert_eq!(b.pair, other.data.pair);
    assert_eq!(b.prior, other.data.prior);
    assert_eq!(b.section, other.data.section);
    assert_ne!(a.section, b.section);
    let range = |low, high| Some(Range { low, high });
    assert_eq!(markers_only.data.estimate.decision, range(1759, 1761));
    assert_eq!(b.estimate.decision, range(1759, 1761));
    let bounds = Common.bounds(1);
    let packet = &other.data;
    let paths = starts(360, bounds, packet.prior);
    let report = packet.pair.unwrap();
    let same = estimate(360, bounds, &paths, report, packet.section);
    assert_eq!(same, b.estimate);
    assert_eq!(a.estimate.decision, range(1761, 1761));
    assert_eq!(a.section.unwrap().edge, 1754);
    assert_eq!(other.trial.demands[10], 10);
    assert_eq!(calibrated.trial.demands[10], 9);
}

#[test]
fn separate_midpoint_motion_and_common_clock_error() {
    // Distances 17 and 36 mm into a 53 mm step. Midpoint shifts of
    // +/-1 mm leave the measured endpoint unchanged.
    let marks = markers(360);
    let times = |mode: Condition| mode.observe(marks, 1708, 53).times;
    assert_eq!(times(Clean), [Some(963), Some(2038)]);
    assert_eq!(times(Front), [Some(928), Some(2000)]);
    assert_eq!(times(Back), [Some(1000), Some(2073)]);
    assert_eq!(times(Ahead), [Some(973), Some(2048)]);
    assert_eq!(Front.read(1, 1708, 53).unwrap().edge, 1755);
    assert_eq!(Back.read(1, 1708, 53).unwrap().edge, 1754);

    // Each pair alone is plausible. A single clock cannot run ten ms
    // ahead for the first pair and ten behind for the second.
    let bounds = Ahead.bounds(1);
    let prior = Ahead.observe(FIRST, 1421, 174);
    let possible = starts(360, bounds, Some(prior));
    let read = Ahead.read(1, 1708, 53);
    let check = |mode: Condition| {
        let pair = mode.observe(marks, 1708, 53);
        estimate(360, bounds, &possible, pair, read)
    };
    assert_eq!(last_demand(check(Ahead)), 9);
    assert_eq!(last_demand(check(Behind)), 0);
}

#[test]
fn confirm_a_loss_only_during_the_late_step() {
    // The main grid injects a loss on both observed steps at 360.
    // Also check the estimator with an unaltered first step.
    let bounds = Loss.bounds(1);
    let prior = Clean.observe(FIRST, 1421, 174);
    let possible = starts(360, bounds, Some(prior));
    let pair = Loss.observe(markers(360), 1708, 52);
    let read = Loss.read(1, 1708, 52);
    let result = estimate(360, bounds, &possible, pair, read);
    assert_eq!(last_demand(result), 10);
}

#[test]
fn reject_absent_conflicting_and_late_confirmation() {
    let bounds = Clean.bounds(1);
    let prior = Clean.observe(FIRST, 1421, 174);
    let possible = starts(360, bounds, Some(prior));
    let pair = Clean.observe(markers(360), 1708, 53);
    let choose = |pair, section| last_demand(estimate(360, bounds, &possible, pair, section));
    let mut read = Deadline.read(1, 1708, 53).unwrap();
    assert_eq!(read.received, 3000);
    assert_eq!(choose(pair, Some(read)), 9);
    assert_eq!(choose(pair, None), 0);
    for ms in [2649, 3001] {
        read.received = ms;
        assert_eq!(choose(pair, Some(read)), 0);
    }
    read.received = 2900;
    let mut lost = pair;
    lost.times[1] = None;
    assert_eq!(choose(lost, Some(read)), 0);
    read.edge += 1;
    assert_eq!(choose(pair, Some(read)), 0);
}

#[test]
fn reject_changed_replay_and_unlock_after_a_lost_report() {
    let setup = Setup::new(1, 360, 61, Missing, 1);
    let mut held = run(setup);
    let overdue = run(Setup::new(1, 360, 61, Overdue, 1));
    assert!(held.trial == overdue.trial);
    assert!(held != overdue);
    assert_eq!(&held.trial.demands[9..], &[53, 0]);
    let end = &mut held.trial.report.handover.steps.last_mut().unwrap().state;
    assert_eq!(train(end, DOWN).position_mm, 1201);
    assert!(end.railway.occupancy["down-t2-xo2"].is_none());
    protected(end);
    end.railway.locks.remove("point:t2").unwrap();
    assert!(run(setup) != held);

    let setup = Setup::new(2, 360, 69, Clean, 1);
    let mut good = run(setup);
    good.data.section.as_mut().unwrap().edge -= 1;
    assert!(run(setup) != good);
    good.data.section.as_mut().unwrap().edge += 1;
    good.trial.demands[10] -= 1;
    assert!(run(setup) != good);
}
