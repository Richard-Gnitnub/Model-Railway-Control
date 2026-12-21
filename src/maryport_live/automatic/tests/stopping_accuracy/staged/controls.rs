//! Hand-summed examples and counterexamples for the study harness.

use super::*;

fn early(cap: u32, rate: u32, mode: Mode) -> Case {
    Case {
        cycle: 1,
        cap,
        rate,
        trigger: Some(900),
        mode,
    }
}

#[test]
fn reproduce_hand_calculated_stops_and_the_weak_brake_bound() {
    let check = |cap, rate, expected: &[u32]| {
        let case = early(cap, rate, Mode::Fine);
        let trial = run_case(case);
        let h = &trial.report.handover;
        let mut actual = Vec::new();
        for (event, step) in h.scenario.events.iter().zip(&h.steps) {
            if step.state.railway.tick > 93 && matches!(event, HandoverEvent::Tick {}) {
                let speed = train(&step.state, DOWN).speed_mm_per_tick;
                actual.push(speed);
                if speed == 0 {
                    break;
                }
            }
        }
        assert_eq!(actual, expected);
        assert_eq!(actual.iter().sum::<u32>(), 1770);
    };
    let nominal = [60, 120, 180, 240, 300, 295, 226, 174, 114, 61, 0];
    let weak = [60, 120, 180, 240, 300, 295, 234, 174, 113, 54, 0];
    let medium = [60, 120, 180, 240, 260, 260, 191, 168, 135, 100, 56, 0];
    let slow = [60, 120, 180, 219, 219, 219, 219, 217, 148, 110, 59, 0];
    check(360, 69, &nominal);
    check(360, 61, &weak);
    check(260, 69, &medium);
    check(219, 69, &slow);

    // In ten moving ticks with 61 braking, the 260 cap permits at most
    // 60+120+180+240+260+260+244+183+122+61 = 1,730 mm. Rest needs
    // its own tick. A 33 s guarantee at this cap is impossible.
    assert_eq!(running_times::duration(1770, 260, 60, 61), 12);
}

#[test]
fn only_delivered_position_information_can_change_the_choice() {
    let weak = run_case(early(260, 61, Mode::Fine));
    let strong = run_case(early(260, 73, Mode::Fine));
    assert_eq!(weak.demands[..10], strong.demands[..10]);
    assert_eq!(weak.reading.unwrap().high, 1622);
    assert_eq!(strong.reading.unwrap().high, 1610);
    assert_eq!(weak.demands[10], 48);
    assert_eq!(strong.demands[10], 60);
    // Both heads fall in 1,610..1,614. The 5 mm report cannot tell
    // the two brake settings apart, even though the simulator can.
    let a = run_case(early(260, 69, Mode::Coarse));
    let b = run_case(early(260, 73, Mode::Coarse));
    assert_eq!(a.reading, b.reading);
    assert_eq!(a.demands, b.demands);
    assert_eq!(a.demands[10], 56);
    assert_ne!(a.report.operating_session, b.report.operating_session);
    for rate in [61, 73] {
        let mut case = early(360, rate, Mode::Fine);
        case.trigger = None;
        let late_change = run_case(case);
        assert_eq!(late_change.change, 102);
        assert_eq!(&late_change.demands[8..], &[114, 61, 0]);
    }
}

#[test]
fn reject_late_or_missing_positions_and_changed_replay() {
    let case = early(260, 69, Mode::Deadline);
    let mut trial = run_case(case);
    assert!(reproduces_case(case, &trial));
    assert_eq!(trial.demands[10], 56);
    trial.reading.as_mut().unwrap().delay_ms += 1;
    assert!(!reproduces_case(case, &trial));
    trial.reading.as_mut().unwrap().delay_ms -= 1;
    trial.demands[10] -= 1;
    assert!(!reproduces_case(case, &trial));

    let lost = early(260, 69, Mode::Missing);
    let mut held = run_case(lost);
    let delayed = run_case(early(260, 69, Mode::Late));
    assert!(held.report == delayed.report);
    assert_eq!(&held.demands[10..], &[0, 0]);
    assert!(!reproduces_case(lost, &delayed));
    let end = &mut held.report.handover.steps.last_mut().unwrap().state;
    assert_eq!(train(end, DOWN).position_mm, 1177);
    assert!(end.railway.occupancy["down-t2-xo2"].is_none());
    protected(end);
    end.railway.locks.remove("block:down-north").unwrap();
    assert!(!reproduces_case(lost, &held));
}

#[test]
fn reject_an_unjustified_exact_position() {
    let coarse = sample(1610, Mode::Coarse).unwrap();
    assert_eq!((coarse.low, coarse.high), (1610, 1614));
    let uncertain = sample(1614, Mode::Centre).unwrap();
    assert_eq!((uncertain.low, uncertain.high), (1613, 1615));
    assert_eq!(choose(260, Some(uncertain)), [55]);
    assert_eq!(choose(260, sample(1614, Mode::Minus)), [54]);
    assert_eq!(choose(260, sample(1614, Mode::Plus)), [56]);
    assert_eq!(choose(260, sample(1614, Mode::Deadline)), [56]);
    assert!(choose(260, sample(1614, Mode::Late)).is_empty());
    assert!(choose(260, None).is_empty());

    // Cap 219 at the weakest brake. Even the highest 1 mm error
    // bound allows the last demand to be met from 110 at 61 braking.
    assert_eq!(choose(219, sample(1609, Mode::Minus)), [49]);
    assert_eq!(choose(219, sample(1609, Mode::Coarse)), [51]);
}
