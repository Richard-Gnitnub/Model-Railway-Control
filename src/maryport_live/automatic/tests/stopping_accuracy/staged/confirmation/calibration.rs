//! Phase 6F. Vary the calibration and sample clock of the last section.
//! Only declared limits and the delivered observations reach the estimator.

use super::*;
use instruments::{Bounds, SAMPLE};
use serde::Serialize;
use windows::LATER;

mod controls;
mod windows;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Test {
    Aligned,
    Position,
    Time,
    Common,
    Combined,
    Wide,
    Deadline,
    Overdue,
    Missing,
}

use Test::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub(super) struct Probe {
    mode: Test,
    sample_ms: u32,
    shift_ms: i32,
    grid_um: i32,
    jitter_ms: u32,
    alignment_um: u32,
    pub(super) sign: i32,
    pub(super) clock_ms: i32,
    pub(super) shape: i32,
    pub(super) early_loss: u32,
    pub(super) late_loss: u32,
}

impl Probe {
    fn new(mode: Test, sample_ms: u32, sign: i32) -> Self {
        let (alignment_um, jitter_ms): (i32, i32) = match mode {
            Aligned | Deadline | Overdue | Missing => (0, 0),
            Position => (200, 0),
            Time => (0, 12),
            Common => (1000, 0),
            Combined | Wide => (50, 5),
        };
        let bend = match mode {
            Combined => 2,
            Wide => 4,
            _ => 0,
        };
        Self {
            mode,
            sample_ms,
            shift_ms: -sign * jitter_ms,
            grid_um: sign * alignment_um,
            jitter_ms: jitter_ms.unsigned_abs(),
            alignment_um: alignment_um.unsigned_abs(),
            sign,
            clock_ms: if bend == 0 { 0 } else { sign * 10 },
            shape: -sign * bend,
            early_loss: 0,
            late_loss: 0,
        }
    }

    pub(super) fn bounds(self) -> Bounds {
        let shape = match self.mode {
            Combined => 2,
            Wide => 4,
            _ => 0,
        };
        Bounds {
            pitch: 1,
            alignment_um: self.alignment_um,
            sample_ms: self.sample_ms,
            jitter_ms: self.jitter_ms,
            placement: 1,
            clock: if shape == 0 { 0 } else { 10 },
            shape,
            loss: u32::from(shape != 0),
        }
    }

    pub(super) fn read(self, start: u32, travel: u32) -> Option<Section> {
        // Measure back from the observed end. Only the second half of the
        // step remains. Positive displacement moves a physical edge later.
        let received = match self.mode {
            Missing => return None,
            Deadline => 3000,
            Overdue => 3001,
            _ => 2950,
        };
        let at = self.sample_ms.checked_add_signed(self.shift_ms).unwrap();
        assert!((1500..=received.min(3000)).contains(&at));
        let rate = travel.checked_add_signed(-self.shape).unwrap();
        let scaled = (start + travel) * 3000 - rate * (3000 - at);
        let edge = scaled.checked_add_signed(-3 * self.grid_um).unwrap() / 3000;
        Some(Section { edge, received })
    }

    pub(super) fn check_delivery(self, accepted: bool) {
        assert_eq!(accepted, !matches!(self.mode, Missing | Overdue));
    }
}

fn scenarios_for(cap: u32, sample: u32) -> Vec<Probe> {
    let mut probes = Vec::new();
    for sign in [-1, 1] {
        for mode in [Aligned, Position, Time, Common] {
            probes.push(Probe::new(mode, sample, sign));
        }
        for mode in [Combined, Wide] {
            for early_loss in 0..=u32::from(cap == 360) {
                for late_loss in 0..=1 {
                    probes.push(Probe {
                        early_loss,
                        late_loss,
                        ..Probe::new(mode, sample, sign)
                    });
                }
            }
        }
    }
    for mode in [Deadline, Overdue, Missing] {
        probes.push(Probe::new(mode, sample, 0));
    }
    probes
}

fn trial_row(setup: Setup, control: &OperatingSessionReport) -> Value {
    let Condition::Calibration(probe) = setup.mode else {
        unreachable!()
    };
    let case = setup.case;
    let result = run(setup);
    let mut row = measure(setup, &result, control);
    let fields = row["mode"].take();
    let Value::Object(fields) = fields else {
        unreachable!()
    };
    row.as_object_mut().unwrap().extend(fields);
    let data = &result.data;
    if probe.sample_ms == LATER && probe.mode == Combined {
        // The section alone must resolve position across the entire
        // declared motion envelope. A known position may still be too far.
        let front = data.section.unwrap().edge + if case.cap == 360 { 6 } else { 12 };
        let range = data.estimate.decision.unwrap();
        assert_eq!((range.low, range.high), (front, front));
        assert_eq!(row["proven"], front + 61 >= 1770);
    }
    if matches!(probe.mode, Aligned | Deadline) {
        assert_eq!(row["proven"], true);
    }
    assert!(run(setup) == result);
    row
}

#[test]
fn compare_calibration_on_both_departures() {
    let control = compare(None);
    running_times::check(&control, 180, [360; 2], [0; 3]);
    let mut trials = Vec::new();
    for cycle in 1..=2 {
        for cap in [360, 219] {
            for rate in 61..=73 {
                for sample in [SAMPLE, LATER] {
                    for probe in scenarios_for(cap, sample) {
                        let setup = Setup::new(cycle, cap, rate, Condition::Calibration(probe), 1);
                        eprintln!("{setup:?}");
                        trials.push(trial_row(setup, &control));
                    }
                }
            }
        }
    }
    assert_eq!(trials.len(), 2392);
    let windows = windows::sweep();
    assert_eq!(windows.len(), 7506);
    let directory = Path::new("target/evidence");
    if directory.is_dir() {
        let path = directory.join("r13-t2-calibration.json");
        let data = json!({"trials": trials, "windows": windows});
        std::fs::write(path, serde_json::to_vec_pretty(&data).unwrap()).unwrap();
    }
}
