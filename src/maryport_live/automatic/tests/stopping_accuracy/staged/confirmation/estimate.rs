//! Infer the range at the last speed decision from delivered data only.
//! Keep the same possible clock shift through both marker pairs.

use super::instruments::{Bounds, FIRST, Pair, Section, markers};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Range {
    pub low: u32,
    pub high: u32,
}

impl Range {
    fn include(range: &mut Option<Self>, position: u32) {
        let r = range.get_or_insert(Self {
            low: position,
            high: position,
        });
        r.low = r.low.min(position);
        r.high = r.high.max(position);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Estimate {
    pub markers: Option<Range>,
    pub decision: Option<Range>,
}

#[derive(Clone, Copy)]
struct Step {
    start: u32,
    travel: u32,
    shape: i32,
}

impl Step {
    // Position in units of 1/3000 mm. Compare without rounding the
    // front or using the detector's crossing-time calculation.
    fn scaled(self, ms: u32) -> u32 {
        let bend = self.shape * i32::try_from(ms.min(3000 - ms)).unwrap();
        let linear = self.start * 3000 + self.travel * ms;
        linear.checked_add_signed(bend).unwrap()
    }

    fn fits(self, limits: Bounds, marks: [u32; 2], packet: Pair, clock: i32) -> bool {
        let Some(received) = packet.delivered.filter(|&ms| ms <= 3000) else {
            return false;
        };
        marks.into_iter().zip(packet.times).all(|(mark, stamp)| {
            let Some(t) = stamp.and_then(|ms| ms.checked_add_signed(-clock)) else {
                return false;
            };
            if t == 0 || t > received {
                return false;
            }
            // The first whole millisecond on or beyond the physical mark.
            let before = self.scaled(t - 1);
            let after = self.scaled(t);
            (-limits.placement..=limits.placement).any(|offset| {
                let at = mark.checked_add_signed(offset).unwrap() * 3000;
                before < at && at <= after
            })
        })
    }

    fn confirmed(self, limits: Bounds, section: Option<Section>) -> bool {
        let pitch = limits.pitch;
        if pitch == 0 {
            return section.is_none();
        }
        let Some(reading) = section else {
            return false;
        };
        let first = limits.sample_ms - limits.jitter_ms;
        let last = (limits.sample_ms + limits.jitter_ms).min(reading.received);
        if first > last
            || reading.received > 3000
            || !(1600..=1770).contains(&reading.edge)
            || !reading.edge.is_multiple_of(pitch)
        {
            return false;
        }
        // Forward motion is monotone. Intersect possible measured positions
        // with the half-open section. One micrometre is three scaled units.
        // A packet can never describe a sample taken after receipt.
        let tolerance = 3 * limits.alignment_um;
        self.scaled(last) + tolerance >= reading.edge * 3000
            && self.scaled(first) < (reading.edge + pitch) * 3000 + tolerance
    }
}

// Each entry retains a possible start at 27 seconds and its clock offset.
// A set avoids double-counting paths that reach the same state.
type Starts = std::collections::BTreeSet<(u32, i32)>;

pub(super) fn starts(cap: u32, limits: Bounds, prior: Option<Pair>) -> Starts {
    let mut possible = Starts::new();
    for clock in -limits.clock..=limits.clock {
        if cap == 219 {
            possible.extend((1599..=1609).map(|x| (x, clock)));
            continue;
        }
        let Some(pair) = prior else {
            return Starts::new();
        };
        for start in 1417..=1429 {
            for travel in 174 - limits.loss..=174 {
                for shape in -limits.shape..=limits.shape {
                    let step = Step {
                        start,
                        travel,
                        shape,
                    };
                    if step.fits(limits, FIRST, pair, clock) {
                        possible.insert((start + travel + 113, clock));
                        break;
                    }
                }
            }
        }
    }
    possible
}

pub(super) fn estimate(
    cap: u32,
    limits: Bounds,
    possible: &Starts,
    pair: Pair,
    section: Option<Section>,
) -> Estimate {
    let mut result = Estimate::default();
    let nominal = if cap == 360 { 53 } else { 110 };
    for &(start, clock) in possible {
        for travel in nominal - limits.loss..=nominal {
            for shape in -limits.shape..=limits.shape {
                let step = Step {
                    start,
                    travel,
                    shape,
                };
                if step.fits(limits, markers(cap), pair, clock) {
                    Range::include(&mut result.markers, start + travel);
                    if step.confirmed(limits, section) {
                        Range::include(&mut result.decision, start + travel);
                    }
                }
            }
        }
    }
    result
}

pub(super) fn last_demand(estimate: Estimate) -> u32 {
    estimate.decision.map_or(0, |p| (1770 - p.high).min(61))
}
