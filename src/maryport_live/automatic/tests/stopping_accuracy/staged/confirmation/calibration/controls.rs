//! Independent boundary examples and deliberate damage to the reports.

use super::*;
use windows::{Model, window};

#[test]
fn locate_the_front_with_bounded_motion_and_clock_error() {
    // At 360 the two limits on remaining travel including alignment are
    // 50*310-150=15350 and 55*320+150=17750, strictly inside (5,6] mm.
    // At 219 the limits are 33020 and 35990, inside (11,12] mm.
    for (cap, offset, alignment, timing) in [(360, 6, 133, 9), (219, 12, 53, 5)] {
        let w = window(cap, Model::Bounded, LATER);
        assert_eq!(w.offset_mm, Some(offset));
        assert_eq!(w.alignment_um, Some(alignment));
        assert_eq!(w.timing_ms, Some(timing));
        assert_eq!(window(cap, Model::Bounded, SAMPLE).offset_mm, None);
        assert_eq!(window(cap, Model::Wide, LATER).offset_mm, None);
    }
}

#[test]
fn reject_one_extra_millisecond_or_micrometre() {
    // Construct readings directly at the adverse corner. An adjacent
    // section invalidates the common offset. Markers may still help.
    for (start, travel, edge, ms, um) in [(1708, 53, 1755, 9, 133), (1601, 110, 1699, 5, 53)] {
        let read = |early: i32, grid_um| {
            let probe = Probe {
                shift_ms: -early,
                grid_um,
                ..Probe::new(Combined, LATER, 1)
            };
            probe.read(start, travel).unwrap().edge
        };
        assert_eq!(read(ms, 50), edge);
        assert_eq!(read(ms + 1, 50), edge - 1);
        assert_eq!(read(5, um), edge);
        assert_eq!(read(5, um + 1), edge - 1);
    }
}

#[test]
fn compare_every_window_with_independent_section_readings() {
    // Check both sides of every reported limit using the forward sensor.
    // Include a window with no admissible error and the transport deadline.
    for cap in [360, 219] {
        let travel = if cap == 360 { 53 } else { 110 };
        for model in [Model::Uniform, Model::Bounded, Model::Wide] {
            let mode = match model {
                Model::Uniform => Aligned,
                Model::Bounded => Combined,
                Model::Wide => Wide,
            };
            for sample in 1500..=2750 {
                let w = window(cap, model, sample);
                let unique = |time: u32, alignment: u32| {
                    if sample < time + 1500 || sample + time + 250 > 3000 {
                        return None;
                    }
                    let offset = |sign: i32| {
                        let probe = Probe {
                            mode: Deadline,
                            shift_ms: -sign * time as i32,
                            grid_um: sign * alignment as i32,
                            ..Probe::new(mode, sample, sign)
                        };
                        let loss = u32::from(sign < 0 && !matches!(mode, Aligned));
                        let end = 1600 + travel - loss;
                        end - probe.read(1600, travel - loss).unwrap().edge
                    };
                    let low = offset(-1);
                    (low == offset(1)).then_some(low)
                };
                assert_eq!(unique(5, 50), w.offset_mm);
                if let Some(a) = w.alignment_um {
                    assert!(unique(5, a).is_some());
                }
                let next = w.alignment_um.map_or(0, |a| a + 1);
                assert_eq!(unique(5, next), None);
                if let Some(t) = w.timing_ms {
                    assert!(unique(t, 50).is_some());
                }
                let next = w.timing_ms.map_or(0, |t| t + 1);
                assert_eq!(unique(next, 50), None);
            }
        }
    }
}

fn experiment(cap: u32, rate: u32, probe: Probe) -> Setup {
    Setup::new(1, cap, rate, Condition::Calibration(probe), 1)
}

#[test]
fn separate_early_and_late_transfer_loss() {
    let probe = Probe::new(Combined, LATER, -1);
    for (early_loss, late_loss, start, travel, demand) in [
        (0, 0, 1708, 53, 9),
        (1, 0, 1707, 53, 10),
        (0, 1, 1708, 52, 10),
        (1, 1, 1707, 52, 11),
    ] {
        let test = Probe {
            early_loss,
            late_loss,
            ..probe
        };
        let setup = experiment(360, 69, test);
        let result = run(setup);
        let data = result.data;
        assert_eq!((data.start, data.travel), (Some(start), Some(travel)));
        assert_eq!(data.section.unwrap().edge, start + travel - 6);
        assert_eq!(&result.trial.demands[10..], &[demand, 0]);
        let speeds = evidence::check_motion(setup.case, &result.trial, early_loss, late_loss);
        assert_eq!(speeds.iter().sum::<u32>(), 1770);
    }

    let test = Probe {
        late_loss: 1,
        ..probe
    };
    let result = run(experiment(219, 73, test));
    let range = result.data.estimate.decision.unwrap();
    assert_eq!((range.low, range.high), (1708, 1708));
    assert_eq!(&result.trial.demands[10..], &[61, 0]);
    assert_eq!(result.trial.report.operating_session.tick, 260);
}

#[test]
fn reject_a_section_crossed_only_after_receipt() {
    // At the furthest compatible start, 1708, the next edge needs
    // 47 mm of a 53 mm step. 47 * 3000 / 53 rounds up to 2661 ms.
    let setup = experiment(360, 69, Probe::new(Time, SAMPLE, 1));
    let data = run(setup).data;
    let limits = setup.mode.bounds(1);
    let possible = starts(360, limits, data.prior);
    let pair = data.pair.unwrap();
    let choose = |received| {
        let read = Section {
            edge: 1755,
            received,
        };
        last_demand(estimate(360, limits, &possible, pair, Some(read)))
    };
    assert_eq!(choose(2660), 0);
    assert_eq!(choose(2661), 9);
}

#[test]
fn reject_missing_late_or_altered_measurements() {
    let setup = |mode| experiment(360, 69, Probe::new(mode, LATER, 0));
    let mut good = run(setup(Deadline));
    let late = run(setup(Overdue));
    let mut lost = run(setup(Missing));
    assert_eq!(&good.trial.demands[10..], &[9, 0]);
    assert_eq!(&late.trial.demands[10..], &[0]);
    assert!(late.trial == lost.trial);
    assert!(late != lost);

    let limits = setup(Deadline).mode.bounds(1);
    let possible = starts(360, limits, good.data.prior);
    let pair = good.data.pair.unwrap();
    let choose = |reading| last_demand(estimate(360, limits, &possible, pair, Some(reading)));
    let mut reading = good.data.section.unwrap();
    assert_eq!(choose(reading), 9);
    reading.received = LATER - 1;
    assert_eq!(choose(reading), 0);
    reading.received = 3000;
    reading.edge += 3;
    assert_eq!(choose(reading), 0);
    good.data.section = Some(reading);
    assert!(run(setup(Deadline)) != good);
    let end = &mut lost.trial.report.handover.steps.last_mut().unwrap().state;
    assert_eq!(end.railway.tick, 260);
    protected(end);
    end.railway.locks.remove("block:down-north").unwrap();
    assert!(run(setup(Missing)) != lost);
}
