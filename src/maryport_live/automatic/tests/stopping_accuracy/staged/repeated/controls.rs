//! Hand arithmetic and damaged observations for the Phase 6D estimator.

use super::*;
use Experiment::*;

#[test]
fn distinguish_positions_in_the_same_section() {
    // 174 mm/tick gives whole-mm offsets 0, 19, 38, 57, 76.
    let five = Five.observe(360, 1421, 174);
    let readings = [1420, 1440, 1455, 1475, 1495].map(Some);
    assert_eq!(five.reports, readings);
    let single = Single.observe(360, 1421, 174);
    assert_eq!(single, Single.observe(360, 1424, 174));
    assert_ne!(five, Five.observe(360, 1424, 174));
    let initial = Single.limits().positions(360, &single);
    assert_eq!(initial, Some((1594, 1598)));
    let repeated = Five.limits().positions(360, &five);
    assert_eq!(repeated, Some((1595, 1595)));
    assert_eq!(plan(360, repeated), [114, 61]);

    // A second look 55 mm further along repeats the same 5 mm bin
    // boundaries. Five looks at offsets 0, 12, 24, 36, 48 separate them.
    let pair = Pair.observe(219, 1600, 110);
    assert_eq!(pair, Pair.observe(219, 1604, 110));
    assert_eq!(Pair.limits().positions(219, &pair), Some((1710, 1714)));
    let slow = Five.observe(219, 1601, 110);
    assert_eq!(slow.reports, [1600, 1610, 1625, 1635, 1645].map(Some));
    assert_eq!(Five.limits().positions(219, &slow), Some((1711, 1711)));

    // 29 and 129 mm from the sample. Round 500 and 2224.14 ms upwards.
    let marks = Marks.observe(360, 1421, 174);
    assert_eq!(marks.reports, [Some(500), Some(2225)]);
    assert_eq!(Marks.limits().positions(360, &marks), repeated);
    let inward = MarkIn.observe(360, 1421, 174);
    assert_eq!(inward.reports, [Some(510), Some(2215)]);
}

#[test]
fn distinguish_clock_bias_from_opposite_timestamp_errors() {
    // At 360 one millimetre takes about 17 ms. Two clocks each
    // reading 10 ms ahead can mimic a front one millimetre behind.
    // The receipt time only sets a deadline. Latency is unknown.
    let ahead = MarkAhead.observe(360, 1421, 174);
    assert_eq!(ahead.reports, [Some(510), Some(2235)]);
    let limits = MarkAhead.limits();
    let possible = limits.positions(360, &ahead);
    assert_eq!(possible, Some((1594, 1595)));
    let behind = MarkBehind.observe(360, 1421, 174);
    assert_eq!(limits.positions(360, &behind), Some((1595, 1596)));
    let inward = MarkIn.observe(360, 1421, 174);
    assert_eq!(limits.positions(360, &inward), Some((1595, 1595)));

    // At 219 the same step of one millimetre takes over 27 ms.
    let slow = MarkAhead.observe(219, 1601, 110);
    assert_eq!(limits.positions(219, &slow), Some((1711, 1711)));
}

#[test]
fn reject_hidden_position_and_transfer_information() {
    let normal = run(profile(1, 360, 69), Steady);
    let slower = run(profile(1, 360, 69), Slow);
    assert_eq!(normal.packet, slower.packet);
    assert_eq!(normal.positions, Some((1594, 1595)));
    assert_eq!(normal.positions, slower.positions);
    assert_eq!(normal.trial.demands, slower.trial.demands);
    let exact = evidence::motion(profile(1, 360, 69), &normal.trial, 0);
    let short = evidence::motion(profile(1, 360, 69), &slower.trial, 1);
    assert_eq!(exact, [60, 120, 180, 240, 300, 295, 226, 174, 114, 61, 0]);
    assert_eq!(short, [60, 120, 180, 240, 300, 295, 226, 173, 114, 61, 0]);
    assert_eq!(short.iter().sum::<u32>(), 1769);

    let shifted = Late.observe(360, 1422, 174);
    assert_eq!(shifted, Centre.observe(360, 1421, 174));
    assert_eq!(shifted, Early.observe(360, 1420, 174));
    assert_eq!(Late.limits().positions(360, &shifted), Some((1594, 1596)));
    let markers = MarkEarly.observe(360, 1420, 174);
    assert_eq!(markers, MarkLate.observe(360, 1422, 174));
    let possible = MarkEarly.limits().positions(360, &markers);
    assert_eq!(possible, Some((1594, 1596)));
}

#[test]
fn respect_the_weakest_brake_and_the_last_speed_limit() {
    // From 1429 and 234, a 175 mm step needs 175 + 114 + 53 mm.
    // It cannot fit in 341 mm. Never count a clipped step as evidence.
    let coast = |speed: u32| speed + (speed - 61) + (speed - 122);
    assert_eq!(1429 + coast(175), 1771);
    assert_eq!(1429 + coast(174), 1768);
    let excess = Marks.observe(360, 1429, 175);
    assert_eq!(MarkSteady.limits().positions(360, &excess), None);
    assert_eq!(plan(360, Some((1603, 1603))), [113, 54]);

    // At 219 a lost millimetre can leave 62 mm for a single step.
    // Even perfect information cannot justify assuming a stronger brake.
    let case = profile(2, 219, 73);
    let short = run(case, MarkSlow);
    assert_eq!(short.positions, Some((1708, 1708)));
    assert_eq!(plan(219, short.positions), [61]);
    let speeds = evidence::motion(case, &short.trial, 1);
    assert_eq!(speeds.iter().sum::<u32>(), 1769);
}

#[test]
fn reject_lost_late_impossible_and_changed_packets() {
    let mut frame = Deadline.observe(360, 1421, 174);
    let positions = |p: &Packet| Five.limits().positions(360, p);
    assert_eq!(positions(&frame), Some((1595, 1595)));
    frame.received_ms = Some(3001);
    assert_eq!(positions(&frame), None);
    frame.received_ms = Some(1319);
    assert_eq!(positions(&frame), None);
    frame.received_ms = Some(1570);
    frame.reports[1] = None;
    assert_eq!(positions(&frame), None);
    frame.reports[1] = Some(1460);
    assert_eq!(positions(&frame), None);
    let mut marks = Marks.observe(360, 1421, 174);
    marks.received_ms = Some(2224);
    assert_eq!(Marks.limits().positions(360, &marks), None);
    marks.received_ms = Some(2475);
    marks.reports[1] = Some(2224);
    assert_eq!(Marks.limits().positions(360, &marks), None);

    let case = profile(1, 360, 69);
    let mut held = run(case, Missing);
    let late = run(case, Overdue);
    assert!(late.trial == held.trial);
    assert!(held.trial.demands[8..].iter().all(|&speed| speed == 0));
    assert!(late != held);
    let end = &mut held.trial.report.handover.steps.last_mut().unwrap().state;
    protected(end);
    end.railway.locks.remove("point:t2").unwrap();
    assert!(run(case, Missing) != held);
    let mut good = run(case, Marks);
    good.packet.reports[0] = Some(501);
    assert!(run(case, Marks) != good);
}
