//! Read the opening shunt from the journal after dispatch. This observer has
//! no access to the writer. A clear block is not proof of fouling clearance.

use serde::{Deserialize, Serialize};

use crate::{
    handover::{
        HandoverEvent, HandoverReport, HandoverState, Owner, RouteSignalProof, SignalAspect,
    },
    maryport_schedule::{
        GOODS_SIDING, OperatingTimetableSnapshot, PASSENGER, SHUNTER, UP_TO_SIDING,
    },
    passing_loop::PointPosition,
    shunting::{BlockEnd, Direction, ShuntingResult, WagonConfig},
};

const UP: &str = "up-east";
const LEAD: &str = "xo3-lead";
const MAIN: &str = "xo3-main";
const YARD: &str = "xo3-yard";
const EXIT: &str = "platform-to-up-east";
const SHUNT_LOCKS: [&str; 5] = [
    "block:up-east",
    "block:xo3-lead",
    "block:goods-siding",
    "point:xo3-main",
    "point:xo3-yard",
];

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Xo3Observation {
    pub lead_occupied_tick: u64,
    pub up_east_clear_tick: u64,
    pub siding_entered_tick: u64,
    pub rear_inside_tick: u64,
    /// On a punctual run the contained stop can precede the Up request.
    /// Earlier delayed journals already identify it by the grant tick.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shunt_stop_tick: Option<u64>,
    pub booked_tick: u64,
    /// Signed distance from the lead/siding joint, positive inside the siding.
    /// The position and both point ends are sampled before the Up request.
    pub rear_at_booking_mm: i64,
    pub main_at_booking: PointPosition,
    pub yard_at_booking: PointPosition,
    pub actual_grant_tick: u64,
    pub actual_delay_ticks: u64,
    /// Upper bound assuming instant clearance, point movement and proof.
    /// No time was saved by this observation.
    pub potential_saving_ticks: u64,
}

fn unique<T>(mut matches: impl Iterator<Item = T>) -> Option<T> {
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

/// Check the observed footprint against both vehicles on the three blocks.
/// Measure along the route even while the rear is still on the preceding block.
fn rear_mm(state: &HandoverState, blocks: [i64; 3], length: i64, previous: i64) -> Option<i64> {
    let [up, lead, siding] = blocks;
    let r = &state.railway;
    let train = unique(r.locomotives.iter().filter(|t| t.id == SHUNTER))?;
    let pos = i64::from(train.position_mm);
    let head = match (train.block.as_str(), train.facing) {
        (UP, BlockEnd::B) if pos <= up => pos - up - lead,
        (LEAD, BlockEnd::B) if pos <= lead => pos - lead,
        (GOODS_SIDING, BlockEnd::A) if pos <= siding => siding - pos,
        _ => return None,
    };
    let rear = head - length;
    if rear != previous + i64::from(train.speed_mm_per_tick) {
        return None;
    }
    for (block, occupied) in [
        (UP, rear <= -lead),
        (LEAD, head > -lead && rear <= 0),
        (GOODS_SIDING, head > 0),
    ] {
        if r.occupancy.get(block)?.as_deref() != occupied.then_some(SHUNTER) {
            return None;
        }
    }
    Some(rear)
}

fn check_shunt(state: &HandoverState, config: &WagonConfig, stopped: bool) -> Option<()> {
    let r = &state.railway;
    let wagon = r.wagon.as_ref()?;
    let train = unique(r.locomotives.iter().filter(|t| t.id == SHUNTER))?;
    if wagon.id != config.id
        || !wagon.leading
        || wagon.attached_to.as_deref() != Some(SHUNTER)
        || wagon.length_mm != config.length_mm
        || train.direction != Direction::Reverse
    {
        return None;
    }
    if stopped {
        // Reaching the buffer end is not enough. One sample can still show
        // motion there with all five locks held. Require verified standstill
        // and a completed route before the passenger booking.
        if train.block != GOODS_SIDING
            || train.position_mm != 0
            || train.speed_mm_per_tick != 0
            || state.leases.get(SHUNTER)?.requested_speed_mm_per_tick != 0
            || train.active_route.is_some()
            || SHUNT_LOCKS.iter().any(|key| r.locks.contains_key(*key))
        {
            return None;
        }
    } else {
        if train.active_route.as_deref() != Some(UP_TO_SIDING) {
            return None;
        }
        for key in SHUNT_LOCKS {
            let lock = r.locks.get(key)?;
            if lock.locomotive != SHUNTER || lock.route != UP_TO_SIDING {
                return None;
            }
        }
    }
    let signals = &state.route_signals;
    let signal = unique(signals.iter().filter(|s| s.route == UP_TO_SIDING))?;
    let clear = r.occupancy.get(LEAD)?.is_none();
    if signal.proof != RouteSignalProof::Ready
        || signal.clear_sample_tick != clear.then_some(r.tick)
    {
        return None;
    }
    for id in [MAIN, YARD] {
        let point = unique(signal.points.iter().filter(|p| p.id == id))?;
        if point.commanded != PointPosition::Reverse
            || point.observed != Some(point.commanded)
            || r.points.get(id) != point.observed.as_ref()
        {
            return None;
        }
    }
    Some(())
}

/// Only report a continuous, undisturbed traversal followed by the actual
/// passenger grant. A gap, hold or unsupported sequence leaves no estimate.
pub(crate) fn observe(
    report: &HandoverReport,
    timetable: &OperatingTimetableSnapshot,
) -> Option<Xo3Observation> {
    let movement = |id: &str| unique(timetable.movements.iter().filter(|m| m.id == id));
    let up = movement("up-open")?;
    let booked = up.due_tick;
    let grant = up.departed_tick?;
    let stop = movement("goods-set-out")?.arrived_tick?;
    if grant != booked.max(stop) {
        return None;
    }
    let scenario = &report.scenario;
    let wagon = scenario.wagon.as_ref()?;
    let loco = unique(scenario.locomotives.iter().filter(|l| l.id == SHUNTER))?;
    let length = i64::from(loco.length_mm) + i64::from(wagon.length_mm);
    let blocks = &scenario.handover.blocks;
    let size = |id: &str| unique(blocks.iter().filter(|b| b.id == id));
    let up_east = i64::from(size(UP)?.length_mm);
    let lead = i64::from(size(LEAD)?.length_mm);
    let siding = i64::from(size(GOODS_SIDING)?.length_mm);
    let mut entered = None;
    let mut up_clear = None;
    let mut in_siding = None;
    let mut inside = None;
    let mut previous = -up_east - lead;
    let mut at_booking = None;
    let mut clock = 0;
    let mut next_request = booked;
    for (index, (event, step)) in scenario.events.iter().zip(&report.steps).enumerate() {
        let state = &step.state;
        let r = &state.railway;
        let tick = r.tick;
        let advanced = matches!(event, HandoverEvent::Tick {});
        clock += u64::from(advanced);
        if step.sequence != index + 1
            || tick != clock
            || state.emergency_stop.is_some()
            || state.detector_hold.is_some()
            || state.recovery_required
            || r.train_separation.is_some()
            || state.leases.get(SHUNTER)?.owner != Owner::Automation
            || state.leases.get(PASSENGER)?.owner != Owner::Automation
        {
            return None;
        }
        // At a punctual booking the tick sample still has the coupled set
        // at rest and both points Reverse. The grant changes 34B to Normal
        // in a separate event on that same tick.
        if advanced {
            check_shunt(state, wagon, tick >= stop)?;
            // Older shunts reached the buffer and reported zero speed on
            // the same tick. Their earlier booking already has a measured
            // rear position. Check the stop without extrapolating that step.
            if tick == grant && booked < grant {
                continue;
            }
            let rear = rear_mm(state, [up_east, lead, siding], length, previous)?;
            previous = rear;
            if r.occupancy.get(LEAD)?.is_some() {
                entered.get_or_insert(tick);
            }
            if rear > -lead {
                up_clear.get_or_insert(tick);
            }
            if rear + length > 0 {
                in_siding.get_or_insert(tick);
            }
            if rear > 0 {
                inside.get_or_insert(tick);
            }
            if tick == booked {
                at_booking = Some((rear, *r.points.get(MAIN)?, *r.points.get(YARD)?));
            }
        }
        for decision in &step.route_decisions {
            if decision.locomotive != PASSENGER || decision.route.as_deref() != Some(EXIT) {
                continue;
            }
            let starter = unique(state.route_signals.iter().filter(|s| s.route == EXIT))?;
            if tick != next_request
                || starter.clear_sample_tick != Some(tick)
                || starter.proof != RouteSignalProof::Ready
            {
                return None;
            }
            if tick < grant {
                check_shunt(state, wagon, false)?;
                if decision.result != ShuntingResult::RouteConflict
                    || starter.aspect != SignalAspect::Red
                {
                    return None;
                }
                next_request += 1;
                continue;
            }
            let main = unique(starter.points.iter().filter(|p| p.id == MAIN))?;
            if tick != grant
                || decision.result != ShuntingResult::Granted
                || starter.aspect != SignalAspect::Green
                || main.commanded != PointPosition::Normal
                || main.observed != Some(PointPosition::Normal)
                || r.points.get(MAIN) != Some(&PointPosition::Normal)
            {
                return None;
            }
            for key in ["point:xo3-main", "block:up-east"] {
                let lock = r.locks.get(key)?;
                if lock.locomotive != PASSENGER || lock.route != EXIT {
                    return None;
                }
            }
            let (rear_at_booking_mm, main_at_booking, yard_at_booking) = at_booking?;
            let rear_inside_tick = inside?;
            return Some(Xo3Observation {
                lead_occupied_tick: entered?,
                up_east_clear_tick: up_clear?,
                siding_entered_tick: in_siding?,
                rear_inside_tick,
                shunt_stop_tick: (grant == booked).then_some(stop),
                booked_tick: booked,
                rear_at_booking_mm,
                main_at_booking,
                yard_at_booking,
                actual_grant_tick: grant,
                actual_delay_ticks: grant - booked,
                potential_saving_ticks: grant - booked.max(rear_inside_tick),
            });
        }
    }
    None
}

#[cfg(test)]
mod tests;
