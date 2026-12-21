//! One front position report during braking. Only the detector sees
//! truth. The last speed choices are made one tick later. A separate
//! fixed control uses no report by design.

use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Mode {
    Fine,
    Deadline,
    Late,
    Missing,
    Minus,
    Centre,
    Plus,
    Coarse,
    Fixed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub(super) struct Reading {
    pub low: u32,
    pub high: u32,
    pub delay_ms: u32,
}

// A calibrated section identifies an inclusive range of whole millimetres.
// Offset moves the physical edges. The observer knows only the error bound.
pub(super) fn sample(front: u32, mode: Mode) -> Option<Reading> {
    use Mode::*;
    let (pitch, offset, uncertainty, delay_ms) = match mode {
        Fine => (1, 0, 0, 250),
        Deadline => (1, 0, 0, 3000),
        Late => (1, 0, 0, 3001),
        Missing | Fixed => return None,
        Minus => (1, -1, 1, 250),
        Centre => (1, 0, 1, 250),
        Plus => (1, 1, 1, 250),
        Coarse => (5, 0, 0, 250),
    };
    let indicated = front.checked_add_signed(-offset).unwrap();
    let start = indicated / pitch * pitch;
    Some(Reading {
        low: start - uncertainty,
        high: start + pitch - 1 + uncertainty,
        delay_ms,
    })
}

// The last entry covers the step while the position report is in transit.
// The 180, 146 and 220 demands call for heavy braking. The achieved
// speed depends on the unknown station response.
pub(super) fn approach(cap: u32) -> &'static [u32] {
    match cap {
        260 => &[260, 260, 260, 260, 260, 260, 180, 168, 135, 100],
        219 => &[219, 219, 219, 219, 219, 219, 219, 217, 146, 110],
        360 => &[360, 360, 360, 360, 360, 295, 220, 174],
        _ => unreachable!(),
    }
}

// The fixed comparison plans for the longest possible approach under the
// weakest brake. Losing a required report never selects this fallback.
pub(super) fn fixed(cap: u32) -> Vec<u32> {
    match cap {
        260 => vec![48],
        219 => vec![51],
        360 => vec![113, 54],
        _ => unreachable!(),
    }
}

// No access to simulated position, speed, fault setting or the actual
// detector offset. Use the furthest possible front. The transfer step
// can be made under every tested brake. The motion audit checks this.
pub(super) fn choose(cap: u32, report: Option<Reading>) -> Vec<u32> {
    let Some(reading) = report.filter(|r| r.delay_ms <= 3000) else {
        return Vec::new();
    };
    let transfer = *approach(cap).last().unwrap();
    let remaining = 1770 - reading.high - transfer;
    if cap == 360 {
        // From 174, drop at most 61, then leave at most 61 to stop.
        let first = (remaining - 61).max(113);
        vec![first, remaining - first]
    } else {
        vec![remaining]
    }
}
