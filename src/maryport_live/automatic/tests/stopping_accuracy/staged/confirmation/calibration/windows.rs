//! A bound from the section alone, independent of the crossing estimator.
//! Distances are in 1/3000 mm. Positive alignment error increases the
//! distance from the reported lower edge to the end of the step.

use serde::Serialize;

pub(super) const LATER: u32 = 2685;

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Model {
    Uniform,
    Bounded,
    Wide,
}

#[derive(Debug, Serialize)]
pub(super) struct Window {
    cap: u32,
    model: Model,
    sample_ms: u32,
    pub(super) alignment_um: Option<u32>,
    pub(super) timing_ms: Option<u32>,
    pub(super) offset_mm: Option<u32>,
}

// If the front ends on a whole mm, add k to the reported edge exactly
// when the remaining travel plus grid shift lies in (k - 1, k] mm.
// The extrema use opposite ends of the sample window. Require the
// earliest sample in the second half and allow 250 ms for transport.
pub(super) fn window(cap: u32, model: Model, sample_ms: u32) -> Window {
    let travel = match cap {
        360 => 53,
        219 => 110,
        _ => unreachable!(),
    };
    let (slow, fast) = match model {
        Model::Uniform => (travel, travel),
        Model::Bounded => (travel - 3, travel + 2),
        Model::Wide => (travel - 5, travel + 4),
    };
    let remaining = 3000 - sample_ms;
    let k = (slow * remaining).div_ceil(3000);
    let lower = slow * remaining - (k - 1) * 3000 - 1;
    let upper = (k * 3000).checked_sub(fast * remaining);
    let room = (sample_ms - 1500).min(2750 - sample_ms);
    let alignment_um = upper.and_then(|upper| {
        if room < 5 {
            return None;
        }
        let early = upper.checked_sub(5 * fast)?;
        let late = lower.checked_sub(5 * slow)?;
        Some(early.min(late) / 3)
    });
    let timing_ms = upper.and_then(|upper| {
        let early = upper.checked_sub(150)? / fast;
        let late = lower.checked_sub(150)? / slow;
        Some(room.min(early).min(late))
    });
    let offset_mm = alignment_um.filter(|&a| a >= 50).map(|_| k);
    assert_eq!(offset_mm.is_some(), timing_ms.is_some_and(|t| t >= 5));
    Window {
        cap,
        model,
        sample_ms,
        alignment_um,
        timing_ms,
        offset_mm,
    }
}

pub(super) fn sweep() -> Vec<Window> {
    let mut windows = Vec::new();
    for cap in [360, 219] {
        for model in [Model::Uniform, Model::Bounded, Model::Wide] {
            for sample in 1500..=2750 {
                windows.push(window(cap, model, sample));
            }
        }
    }
    windows
}
