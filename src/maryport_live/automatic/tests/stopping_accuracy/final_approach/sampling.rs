//! Latched leading-edge crossings. Uniform travel within each measured
//! step is an observation assumption only. The control clock stays at 3 s.

use super::*;

pub(super) const PERIODS: [u32; 5] = [3000, 1000, 500, 250, 100];
const MARKS: [u32; 9] = [525, 568, 600, 900, 1025, 1456, 1700, 1742, 1770];

// Count whole subintervals to the first sample on or past the mark.
// Keep the fractional crossing until rounding up to the sampling grid.
fn seen(speeds: &[u32], mark: u32, period: u32) -> Option<u32> {
    assert!(mark > 0 && period > 0 && 3000_u32.is_multiple_of(period));
    let mut remaining = mark;
    let mut start = 0;
    for &step in speeds {
        if remaining <= step {
            let count = (remaining * 3000).div_ceil(step * period);
            return Some(start + count * period);
        }
        remaining -= step;
        start += 3000;
    }
    None
}

pub(super) fn marks(speeds: &[u32]) -> Vec<Value> {
    let grid = |mm| PERIODS.map(|period| seen(speeds, mm, period));
    MARKS
        .map(|mm| {
            json!({
                "mm": mm, "early_ms": grid(mm - 1),
                "seen_ms": grid(mm), "late_ms": grid(mm + 1)
            })
        })
        .into()
}

#[test]
fn separate_c1_and_e_before_the_first_braking_decision() {
    // C1 at 11,062.5 ms. E at 11,600 ms. The fourth step ends at 600 mm.
    let prefix = APPROACHES[0].1;
    let grid = |mm| PERIODS.map(|p| seen(prefix, mm, p).unwrap());
    assert_eq!(grid(525), [12000, 12000, 11500, 11250, 11100]);
    assert_eq!(grid(568), [12000, 12000, 12000, 11750, 11600]);
    assert_eq!(grid(600), [12000; 5]);
    assert_eq!(grid(900), [15000; 5]);
    assert_eq!(grid(1025), [18000, 17000, 16500, 16250, 16300]);
    // An earlier report need not be from the faster sampling grid.
    assert_eq!(seen(APPROACHES[2].1, 900, 250), Some(15750));
    assert_eq!(seen(APPROACHES[2].1, 1025, 250), Some(17500));
}

#[test]
fn reject_late_missing_and_ambiguous_observations() {
    let prefix = APPROACHES[0].1;
    let timely = |mm, delay| seen(prefix, mm, 250).is_some_and(|ms| ms + delay <= 15000);
    assert!(timely(900, 0));
    assert!(!timely(900, 1));
    assert!(!timely(901, 0));
    assert!(!timely(1456, 0));

    // A weaker brake reaches 1,456 at 21 s. The control is 1 mm short
    // there. A misplaced marker can erase this distinction.
    let trace = |rate| {
        let report = trial(93, 360, 99, rate);
        assert!(reproduce(&report, 99, rate));
        observe(&report, 93, prefix, rate)
    };
    let weak = trace(68);
    let normal = trace(69);
    let strong = trace(70);
    for period in PERIODS {
        let crossing = |speeds: &[u32], mm| seen(speeds, mm, period);
        assert_eq!(crossing(&weak, 1456), Some(21000));
        assert_eq!(crossing(&normal, 1456), Some(21000 + period));
        assert_eq!(crossing(&normal, 1455), crossing(&weak, 1456));
        assert_eq!(crossing(&strong, 1770), None);
        assert_eq!(crossing(&normal, 1770), Some(30000));
    }
}
