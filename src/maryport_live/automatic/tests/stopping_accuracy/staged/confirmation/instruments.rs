//! Virtual instruments only. No observation commands motion or unlocks
//! a route. Report distances from B2 and times within the observed step.

use super::calibration::Probe;
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Condition {
    Clean,
    Loss,
    Front,
    Back,
    Ahead,
    Behind,
    Early,
    Late,
    Common,
    Mixed,
    MixedLoss,
    Uncertain,
    UncertainLoss,
    Deadline,
    Overdue,
    Missing,
    NoMarkers,
    #[serde(untagged)]
    Calibration(Probe),
}

use Condition::*;

// Zero pitch denotes the comparison without a confirmation instrument.
// A lost mandatory report never selects that comparison.
pub(super) fn scenarios() -> Vec<(Condition, u32)> {
    let mut cases = Vec::new();
    let motion = [Clean, Loss, Front, Back, Ahead, Behind];
    let placement = [Early, Late, Common, Mixed, MixedLoss];
    for mode in motion.into_iter().chain(placement) {
        cases.extend([(mode, 0), (mode, 1)]);
    }
    cases.extend([(Mixed, 5), (MixedLoss, 5)]);
    cases.extend([(Uncertain, 1), (UncertainLoss, 1)]);
    for mode in [Deadline, Overdue, Missing, NoMarkers] {
        cases.push((mode, 1));
    }
    cases
}

// Only the bounds cross the interface to the estimator.
#[derive(Clone, Copy)]
pub(super) struct Bounds {
    pub pitch: u32,
    pub alignment_um: u32,
    pub sample_ms: u32,
    pub jitter_ms: u32,
    pub placement: i32,
    pub clock: i32,
    pub shape: i32,
    pub loss: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Pair {
    pub times: [Option<u32>; 2],
    pub delivered: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Section {
    pub edge: u32,
    pub received: u32,
}

pub(super) const FIRST: [u32; 2] = [1450, 1550];
pub(super) const SAMPLE: u32 = 2650;

pub(super) fn markers(cap: u32) -> [u32; 2] {
    match cap {
        360 => [1725, 1744],
        219 => [1620, 1680],
        _ => unreachable!(),
    }
}

impl Condition {
    fn mixed(self) -> bool {
        matches!(self, Mixed | MixedLoss | Uncertain | UncertainLoss)
    }

    pub(super) fn bounds(self, pitch: u32) -> Bounds {
        if let Calibration(probe) = self {
            assert_eq!(pitch, 1);
            return probe.bounds();
        }
        let mixed = self.mixed();
        let timed = mixed || matches!(self, Ahead | Behind);
        let shaped = mixed || matches!(self, Front | Back);
        Bounds {
            pitch,
            alignment_um: 1000 * u32::from(matches!(self, Common | Uncertain | UncertainLoss)),
            sample_ms: SAMPLE,
            jitter_ms: 0,
            placement: i32::from(mixed || matches!(self, Early | Late | Common)),
            clock: if timed { 10 } else { 0 },
            shape: if shaped { 2 } else { 0 },
            loss: u32::from(mixed || self == Loss),
        }
    }

    pub(super) fn loss(self) -> u32 {
        u32::from(matches!(self, Loss | MixedLoss | UncertainLoss))
    }

    pub(super) fn losses(self) -> [u32; 2] {
        match self {
            Calibration(p) => [p.early_loss, p.late_loss],
            _ => [self.loss(); 2],
        }
    }

    // Two constant speeds, one in each half of the step. The midpoint
    // moves by half this value in mm. Endpoints are measured, never moved.
    fn shape(self) -> i32 {
        match self {
            Front | Mixed | Uncertain => 2,
            Back | MixedLoss | UncertainLoss => -2,
            _ => 0,
        }
    }

    pub(super) fn observe(self, marks: [u32; 2], start: u32, travel: u32) -> Pair {
        let offsets = match self {
            Early => [-1, -1],
            Late | Common => [1, 1],
            Mixed | Uncertain => [-1, 1],
            MixedLoss | UncertainLoss => [1, -1],
            Calibration(p) => [p.sign; 2],
            _ => [0, 0],
        };
        let bias = match self {
            Ahead | MixedLoss | UncertainLoss => 10,
            Behind | Mixed | Uncertain => -10,
            Calibration(p) => p.clock_ms,
            _ => 0,
        };
        let shape = match self {
            Calibration(p) if marks == FIRST => -p.shape,
            Calibration(p) => p.shape,
            _ => self.shape(),
        };
        let first = travel.checked_add_signed(shape).unwrap();
        let second = travel.checked_add_signed(-shape).unwrap();
        let mut times = [None; 2];
        let mut delivered = None;
        for i in 0..2 {
            let mm = marks[i].checked_add_signed(offsets[i]).unwrap() - start;
            assert!(mm > 0 && mm < travel);
            let crossing = if 2 * mm <= first {
                (3000 * mm).div_ceil(first)
            } else {
                3000 - 3000 * (travel - mm) / second
            };
            times[i] = crossing.checked_add_signed(bias);
            delivered = Some(crossing + 250);
        }
        if self == NoMarkers {
            times[1] = None;
            delivered = None;
        }
        Pair { times, delivered }
    }

    // The independent section has its own alignment and sample clock.
    // The marker timestamp bias never shifts the section sample.
    pub(super) fn read(self, pitch: u32, start: u32, travel: u32) -> Option<Section> {
        if let Calibration(probe) = self {
            return probe.read(start, travel);
        }
        if pitch == 0 || self == Missing {
            return None;
        }
        let bias = match self {
            Common | UncertainLoss => 1,
            Uncertain => -1,
            _ => 0,
        };
        let indicated = start.checked_add_signed(-bias).unwrap();
        let second = travel.checked_add_signed(-self.shape()).unwrap();
        let unseen = (second * (3000 - SAMPLE)).div_ceil(3000);
        let edge = (indicated + travel - unseen) / pitch * pitch;
        let received = match self {
            Deadline => 3000,
            Overdue => 3001,
            _ => SAMPLE + 250,
        };
        Some(Section { edge, received })
    }
}
