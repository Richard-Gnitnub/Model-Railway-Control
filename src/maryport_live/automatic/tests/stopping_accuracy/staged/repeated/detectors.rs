//! Observations within one three-second step. Virtual detectors assume
//! uniform movement between the two measured end positions.

use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Experiment {
    Single,
    Pair,
    Five,
    Early,
    Centre,
    Late,
    Deadline,
    Overdue,
    Missing,
    Steady,
    Slow,
    Marks,
    MarkSteady,
    MarkSlow,
    MarkEarly,
    MarkLate,
    MarkIn,
    MarkOut,
    MarkAhead,
    MarkBehind,
    MarkMissing,
    MarkMixed,
    MarkMixedSlow,
}

use Experiment::*;

pub(super) const MODES: [Experiment; 23] = [
    Single,
    Pair,
    Five,
    Early,
    Centre,
    Late,
    Deadline,
    Overdue,
    Missing,
    Steady,
    Slow,
    Marks,
    MarkSteady,
    MarkSlow,
    MarkEarly,
    MarkLate,
    MarkIn,
    MarkOut,
    MarkAhead,
    MarkBehind,
    MarkMissing,
    MarkMixed,
    MarkMixedSlow,
];

#[derive(Clone, Copy)]
enum Sensor {
    Sections(&'static [u32]),
    Markers,
}

// Information available to the planner. The error realisation and the
// experiment identity are deliberately absent.
#[derive(Clone, Copy)]
pub(super) struct Limits {
    sensor: Sensor,
    placement: i32,
    jitter: u32,
    loss: u32,
}

#[derive(Debug, PartialEq)]
pub(super) struct Packet {
    pub reports: Vec<Option<u32>>,
    pub received_ms: Option<u32>,
}

fn markers(cap: u32) -> [u32; 2] {
    match cap {
        360 => [1450, 1550],
        219 => [1620, 1680],
        _ => unreachable!(),
    }
}

impl Experiment {
    pub(super) fn loss(self) -> u32 {
        u32::from(matches!(self, Slow | MarkSlow | MarkMixedSlow))
    }

    pub(super) fn limits(self) -> Limits {
        let sensor = match self {
            Single => Sensor::Sections(&[0]),
            Pair => Sensor::Sections(&[0, 1500]),
            Five | Early | Centre | Late | Deadline | Overdue | Missing | Steady | Slow => {
                Sensor::Sections(&[0, 330, 660, 990, 1320])
            }
            _ => Sensor::Markers,
        };
        let mixed = matches!(self, MarkMixed | MarkMixedSlow);
        let displaced = matches!(self, Early | Centre | Late | MarkEarly | MarkLate);
        let variable = matches!(self, Steady | Slow | MarkSteady | MarkSlow);
        let timed = matches!(self, MarkIn | MarkOut | MarkAhead | MarkBehind);
        Limits {
            sensor,
            placement: i32::from(displaced || mixed),
            jitter: if mixed || timed { 10 } else { 0 },
            loss: u32::from(variable || mixed),
        }
    }

    pub(super) fn observe(self, cap: u32, start: u32, travel: u32) -> Packet {
        let (mut reports, received) = match self.limits().sensor {
            Sensor::Sections(times) => {
                let indicated = match self {
                    Early => start + 1,
                    Late => start - 1,
                    _ => start,
                };
                let readings = times
                    .iter()
                    .map(|ms| Some((indicated + travel * ms / 3000) / 5 * 5))
                    .collect::<Vec<_>>();
                let delivery = match self {
                    Deadline => 3000,
                    Overdue => 3001,
                    _ => times.last().unwrap() + 250,
                };
                (readings, delivery)
            }
            Sensor::Markers => {
                let offsets = match self {
                    MarkEarly => [-1, -1],
                    MarkLate => [1, 1],
                    MarkMixed | MarkMixedSlow => [-1, 1],
                    _ => [0, 0],
                };
                let jitter = match self {
                    MarkIn | MarkMixed | MarkMixedSlow => [10, -10],
                    MarkOut => [-10, 10],
                    MarkAhead => [10, 10],
                    MarkBehind => [-10, -10],
                    _ => [0, 0],
                };
                let mut readings = Vec::new();
                let mut delivery = 0;
                for (i, mark) in markers(cap).into_iter().enumerate() {
                    let mm = mark.checked_add_signed(offsets[i]).unwrap() - start;
                    let crossing = (mm * 3000).div_ceil(travel);
                    readings.push(crossing.checked_add_signed(jitter[i]));
                    delivery = crossing + 250;
                }
                (readings, delivery)
            }
        };
        let lost = matches!(self, Missing | MarkMissing);
        if lost {
            *reports.last_mut().unwrap() = None;
        }
        Packet {
            reports,
            received_ms: (!lost).then_some(received),
        }
    }
}

// A single grid offset applies to every read. Marker positions and
// timestamp errors may vary independently between the two crossings.
impl Limits {
    fn compatible(self, cap: u32, start: u32, travel: u32, reports: &[u32], received: u32) -> bool {
        let offsets = || -self.placement..=self.placement;
        match self.sensor {
            Sensor::Sections(times) => {
                times.len() == reports.len()
                    && received >= *times.last().unwrap()
                    && reports.iter().all(|r| (1000..=1770).contains(r))
                    && offsets().any(|bias| {
                        times.iter().zip(reports).all(|(&ms, &edge)| {
                            let low = edge.checked_add_signed(bias).unwrap() * 3000;
                            let front = start * 3000 + travel * ms;
                            edge.is_multiple_of(5) && (low..low + 15000).contains(&front)
                        })
                    })
            }
            Sensor::Markers => {
                reports.len() == 2
                    && reports.iter().all(|r| (1..=3000).contains(r))
                    && markers(cap).into_iter().zip(reports).all(|(mark, &ms)| {
                        offsets().any(|offset| {
                            let distance = mark.checked_add_signed(offset).unwrap() - start;
                            let scaled = distance * 3000;
                            let earliest = ms.saturating_sub(self.jitter + 1);
                            let latest = (ms + self.jitter).min(received);
                            earliest * travel < scaled && scaled <= latest * travel
                        })
                    })
            }
        }
    }

    // Before the brake-sensitive step the 360 profile has covered 1195 mm
    // at 295 mm/tick, the 219 profile 1453 mm at 217. Rates 61..73 and
    // demands 220 or 146 give the following independent start envelopes.
    pub(super) fn positions(self, cap: u32, packet: &Packet) -> Option<(u32, u32)> {
        let received = packet.received_ms?;
        if received > 3000 {
            return None;
        }
        let reports = packet.reports.iter().copied().collect::<Option<Vec<_>>>()?;
        let (starts, nominal) = match cap {
            360 => (1417..=1429, 174),
            219 => (1599..=1609, 110),
            _ => unreachable!(),
        };
        let mut low = u32::MAX;
        let mut high = 0;
        for start in starts {
            for travel in nominal - self.loss..=nominal {
                if self.compatible(cap, start, travel, &reports, received) {
                    low = low.min(start + travel);
                    high = high.max(start + travel);
                }
            }
        }
        (low <= high).then_some((low, high))
    }
}
