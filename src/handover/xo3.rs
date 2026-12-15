//! Maryport R13 exercise. The simulated points table contains the requested
//! positions. Only independent end contacts provide proof to the interlocking.

use serde::{Deserialize, Serialize};

use super::{Outcome, Session};
use crate::{
    accessory_node::{Indication, Servo},
    maryport_schedule::{SHUNTER, UP_TO_SIDING},
    passing_loop::PointPosition,
    shunting::Simulation,
};

const MAIN: &str = "xo3-main";
const YARD: &str = "xo3-yard";
const ENDS: [Indication; 2] = [Indication::Normal, Indication::Reverse];
const PROOF_TICKS: u8 = 4;
const LOSS_APPROACH_MM: u64 = 1_200;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Xo3ApproachLoss {
    Armed,
    Tripped,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Xo3Phase {
    Setting,
    Held,
    Checking,
    AwaitingAcknowledgement,
    Released,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Xo3Fault {
    Jam,
    ContactConflict,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Xo3End {
    pub online: bool,
    /// Mechanical state survives loss of feedback and a controller restart.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub jammed: bool,
    /// A persistent contact fault is independent of actual drive travel.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub contact_conflict: bool,
    pub epoch: u64,
    pub sample_tick: Option<u64>,
    pub servo: Servo,
}

impl Xo3End {
    fn normal() -> Self {
        Self {
            online: true,
            jammed: false,
            contact_conflict: false,
            epoch: 1,
            sample_tick: Some(0),
            servo: Servo::new(Indication::Normal),
        }
    }

    fn invalidate(&mut self) {
        self.sample_tick = None;
        self.servo.read([None; 2], ENDS);
    }

    fn target(&mut self, position: Option<PointPosition>) {
        let target = match position {
            Some(PointPosition::Normal) => Indication::Normal,
            Some(PointPosition::Reverse) => Indication::Reverse,
            None => {
                self.invalidate();
                self.online = false;
                return;
            }
        };
        if self.servo.commanded != target {
            self.servo.commanded = target;
            self.invalidate();
        }
    }

    fn receive(&mut self, now: u64, epoch: u64, tick: u64, contacts: [Option<bool>; 2]) -> bool {
        if !self.online
            || epoch != self.epoch
            || tick != now
            || self.sample_tick.is_some_and(|last| tick <= last)
        {
            return false;
        }
        self.servo.read(contacts, ENDS);
        self.sample_tick = Some(tick);
        true
    }

    pub(crate) fn has_fault(&self) -> bool {
        self.jammed || self.contact_conflict
    }

    fn partway_to_reverse(&self) -> bool {
        self.servo.commanded == Indication::Reverse && (1..100).contains(&self.servo.position)
    }

    fn advance(&mut self, tick: u64) {
        if self.online {
            // The yard link fails three quarters through the throw. A jam
            // arrests the drive there, but the live contacts still report.
            if !self.jammed {
                self.servo.travel(false);
            }
            let contacts = if self.contact_conflict {
                [Some(true); 2]
            } else {
                self.servo.switches()
            };
            self.receive(tick, self.epoch, tick, contacts);
        }
    }

    pub(super) fn observed(&self, tick: u64) -> Option<PointPosition> {
        if !self.online || self.has_fault() || self.sample_tick != Some(tick) {
            return None;
        }
        match (self.servo.observed, self.servo.contacts) {
            (Indication::Normal, [Some(true), Some(false)]) => Some(PointPosition::Normal),
            (Indication::Reverse, [Some(false), Some(true)]) => Some(PointPosition::Reverse),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Xo3Snapshot {
    pub phase: Xo3Phase,
    /// Absent from ordinary drills and their existing recordings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approach_loss: Option<Xo3ApproachLoss>,
    pub main: Xo3End,
    pub yard: Xo3End,
    pub standstill_verified: bool,
    pub matching_ticks: u8,
}

impl Xo3Snapshot {
    pub(crate) fn held_after_loss(&self) -> bool {
        (self.phase, self.approach_loss) == (Xo3Phase::Held, Some(Xo3ApproachLoss::Tripped))
    }

    fn end(&self, point: &str) -> Option<&Xo3End> {
        match point {
            MAIN => Some(&self.main),
            YARD => Some(&self.yard),
            _ => None,
        }
    }

    // Keep simulated travel and target. Discard saved observations.
    // Repeated restarts must also retire a partly or fully proved reconnect.
    pub(super) fn invalidate_session(&mut self) {
        for node in [&mut self.main, &mut self.yard] {
            node.epoch += 1;
            node.invalidate();
        }
        self.standstill_verified = false;
        self.matching_ticks = 0;
        if self.phase != Xo3Phase::Released {
            self.phase = Xo3Phase::Held;
            self.yard.online = false;
        }
    }

    fn begin_checking(&mut self) {
        self.phase = Xo3Phase::Checking;
        self.matching_ticks = 0;
        self.yard.epoch += 1;
        self.main.invalidate();
        self.yard.invalidate();
    }

    pub(crate) fn observed_fault(&self, tick: u64) -> Option<Xo3Fault> {
        let yard = &self.yard;
        if self.phase != Xo3Phase::Checking
            || self.matching_ticks != 0
            || !yard.online
            || yard.sample_tick != Some(tick)
            || yard.servo.commanded != Indication::Reverse
            || self.main.servo.commanded != Indication::Reverse
            || self.main.observed(tick) != Some(PointPosition::Reverse)
        {
            return None;
        }
        if yard.jammed
            && !yard.contact_conflict
            && yard.partway_to_reverse()
            && yard.servo.observed == Indication::Unknown
            && yard.servo.contacts == [Some(false); 2]
        {
            Some(Xo3Fault::Jam)
        } else if yard.contact_conflict
            && !yard.jammed
            && yard.servo.observed == Indication::Conflict
            && yard.servo.contacts == [Some(true); 2]
        {
            Some(Xo3Fault::ContactConflict)
        } else {
            None
        }
    }

    fn both_reverse(&self, tick: u64) -> bool {
        [&self.main, &self.yard].into_iter().all(|end| {
            end.servo.commanded == Indication::Reverse
                && end.observed(tick) == Some(PointPosition::Reverse)
        })
    }

    fn lose_yard_feedback(&mut self) {
        self.phase = Xo3Phase::Held;
        self.matching_ticks = 0;
        self.standstill_verified = false;
        self.yard.online = false;
        self.yard.invalidate();
    }

    fn advance(&mut self, tick: u64, stopped_under_lock: bool) {
        self.main.advance(tick);
        // At the final part of the throw lose only the yard connection.
        // The main node continues to return fresh observations.
        if self.phase == Xo3Phase::Setting
            && self.main.observed(tick) == Some(PointPosition::Reverse)
        {
            self.lose_yard_feedback();
        }
        self.yard.advance(tick);
        self.standstill_verified = stopped_under_lock && self.phase != Xo3Phase::Released;
        if self.phase == Xo3Phase::Checking {
            if self.standstill_verified && self.both_reverse(tick) {
                self.matching_ticks += 1;
                if self.matching_ticks == PROOF_TICKS {
                    self.phase = Xo3Phase::AwaitingAcknowledgement;
                }
            } else {
                self.matching_ticks = 0;
            }
        }
    }
}

// Both signal clearance and session recovery must see the same readback.
// An unproved node never falls back to its commanded position.
pub(super) fn observed_point(
    simulation: &Simulation<'_>,
    nodes: Option<&Xo3Snapshot>,
    point: &str,
) -> Option<PointPosition> {
    match nodes.and_then(|pair| pair.end(point)) {
        Some(node) => node.observed(simulation.tick()),
        None => simulation.point_position(point),
    }
}

// On the opening R13 move the head advances from end A of Up East.
// The first route segment and the head position share the same origin.
fn loss_due(simulation: &Simulation<'_>) -> bool {
    let boundary = simulation.approaching_signal(SHUNTER, UP_TO_SIDING, "up-east", "xo3-lead");
    let Some(entrance) = boundary else {
        return false;
    };
    let head = simulation
        .control_observation(SHUNTER)
        .expect("opening route has a shunter")
        .observation;
    let distance = entrance.checked_sub(u64::from(head.position_mm));
    head.speed_mm_per_tick > 0 && matches!(distance, Some(1..=LOSS_APPROACH_MM))
}

fn opening_locked(simulation: &Simulation<'_>) -> bool {
    simulation
        .control_observation(SHUNTER)
        .is_some_and(|train| {
            train.route_locked && train.observation.active_route.as_deref() == Some(UP_TO_SIDING)
        })
}

impl Session<'_> {
    pub(super) fn start_xo3_drill(&mut self) -> Outcome {
        if self.xo3.is_some()
            || self.simulation.tick() != 0
            || !self.has_workington_signal()
            || !self.all_stopped_and_reconciled()
            || ![MAIN, YARD].into_iter().all(|point| {
                self.simulation.point_position(point) == Some(PointPosition::Normal)
                    && self.simulation.route_point_position(UP_TO_SIDING, point)
                        == Some(PointPosition::Reverse)
                    && self.simulation.point_lock_owner(point).is_none()
            })
        {
            return Outcome::NoAuthority;
        }
        self.xo3 = Some(Xo3Snapshot {
            phase: Xo3Phase::Setting,
            approach_loss: None,
            main: Xo3End::normal(),
            yard: Xo3End::normal(),
            standstill_verified: false,
            matching_ticks: 0,
        });
        Outcome::Applied
    }

    pub(super) fn xo3_pending(&self) -> bool {
        self.xo3
            .as_ref()
            .is_some_and(|nodes| nodes.phase != Xo3Phase::Released)
    }

    pub(super) fn update_xo3(&mut self, advance: bool) {
        if self.xo3.is_none() {
            return;
        }
        let stopped = opening_locked(&self.simulation) && self.stopped_and_reconciled(SHUNTER);
        let nodes = self.xo3.as_mut().expect("active XO3 exercise");
        nodes.main.target(self.simulation.point_position(MAIN));
        nodes.yard.target(self.simulation.point_position(YARD));
        if advance {
            // Invalidate the yard before sampling the signal on this same tick.
            // Ordinary route protection then cuts demand and supervises braking.
            if nodes.approach_loss == Some(Xo3ApproachLoss::Armed) && loss_due(&self.simulation) {
                nodes.approach_loss = Some(Xo3ApproachLoss::Tripped);
                nodes.lose_yard_feedback();
            }
            nodes.advance(self.simulation.tick(), stopped);
            if nodes.phase == Xo3Phase::AwaitingAcknowledgement {
                // Keep all evidence on the same tick, including a new
                // standstill sample after an independent emergency stop.
                self.poll_xo3_session();
            }
        }
    }

    fn xo3_recovery_ready(&self) -> bool {
        self.emergency_stop.is_none()
            && !self.detector_recovery_required
            && self.siding_recovery.is_none()
            && !self.retest_restart()
            && opening_locked(&self.simulation)
            && self.stopped_and_reconciled(SHUNTER)
            && self
                .xo3
                .as_ref()
                .is_some_and(|pair| pair.standstill_verified)
    }

    pub(super) fn restore_xo3_feedback(&mut self, fault: Option<Xo3Fault>) -> Outcome {
        if !self.xo3_recovery_ready() {
            return Outcome::Unreconciled;
        }
        let pair = self.xo3.as_mut().expect("active XO3 exercise");
        if pair.phase != Xo3Phase::Held || pair.yard.online {
            return Outcome::Unreconciled;
        }
        if let Some(fault) = fault {
            if pair.yard.has_fault() || !pair.yard.partway_to_reverse() {
                return Outcome::Unreconciled;
            }
            match fault {
                Xo3Fault::Jam => pair.yard.jammed = true,
                Xo3Fault::ContactConflict => pair.yard.contact_conflict = true,
            }
        }
        // Reconnecting after a restart cannot repair or replace a fault.
        pair.yard.online = true;
        pair.begin_checking();
        Outcome::Applied
    }

    pub(super) fn repair_xo3(&mut self, epoch: u64, fault: Xo3Fault) -> Outcome {
        if !self.xo3_recovery_ready() {
            return Outcome::Unreconciled;
        }
        let pair = self.xo3.as_mut().expect("active XO3 exercise");
        let observed = pair.observed_fault(self.simulation.tick());
        if pair.yard.epoch != epoch || observed != Some(fault) {
            return Outcome::Unreconciled;
        }
        // A repair supplies no proof. Both ends must report again on later ticks.
        match fault {
            Xo3Fault::Jam => pair.yard.jammed = false,
            Xo3Fault::ContactConflict => pair.yard.contact_conflict = false,
        }
        pair.begin_checking();
        Outcome::Applied
    }

    pub(super) fn test_stale_xo3_feedback(&mut self) -> Outcome {
        let Some(pair) = self.xo3.as_mut() else {
            return Outcome::NoAuthority;
        };
        let tick = self.simulation.tick();
        let previous = pair.yard.epoch - 1;
        let contacts = [Some(false), Some(true)];
        if pair.yard.receive(tick, previous, tick, contacts) {
            Outcome::Applied
        } else {
            Outcome::Unreconciled
        }
    }

    pub(super) fn acknowledge_xo3_with_loss(&mut self, epoch: u64, tick: u64) -> Outcome {
        // This is a single-use exercise. Recovery needs a normal acknowledgement.
        if self.xo3.as_ref().is_some_and(|p| p.approach_loss.is_some()) {
            return Outcome::Unreconciled;
        }
        let outcome = self.acknowledge_xo3(epoch, tick);
        if outcome == Outcome::Applied {
            let pair = self.xo3.as_mut().expect("acknowledged XO3 exercise");
            pair.approach_loss = Some(Xo3ApproachLoss::Armed);
        }
        outcome
    }

    pub(super) fn acknowledge_xo3(&mut self, epoch: u64, tick: u64) -> Outcome {
        if !self.xo3_recovery_ready() || !self.workington_proved() {
            return Outcome::Unreconciled;
        }
        let pair = self.xo3.as_ref().expect("active XO3 exercise");
        if pair.phase != Xo3Phase::AwaitingAcknowledgement
            || pair.matching_ticks != PROOF_TICKS
            || pair.yard.epoch != epoch
            || tick != self.simulation.tick()
            || !pair.both_reverse(tick)
        {
            return Outcome::Unreconciled;
        }
        if self.session_recovery.hold.is_some() && !self.finish_session_recovery() {
            return Outcome::Unreconciled;
        }
        self.xo3.as_mut().expect("active XO3 exercise").phase = Xo3Phase::Released;
        Outcome::Applied
    }
}

#[cfg(test)]
pub(super) mod recovery_tests;

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn three_fresh_pairs() -> Xo3Snapshot {
        let mut pair = Xo3Snapshot {
            phase: Xo3Phase::Checking,
            approach_loss: None,
            main: Xo3End::normal(),
            yard: Xo3End::normal(),
            standstill_verified: true,
            matching_ticks: 0,
        };
        for end in [&mut pair.main, &mut pair.yard] {
            end.target(Some(PointPosition::Reverse));
            end.servo.position = 75;
        }
        for tick in 1..=3 {
            pair.advance(tick, true);
        }
        assert_eq!(pair.matching_ticks, 3);
        pair
    }

    #[test]
    fn contradictory_contacts_on_pair_four_cannot_prove_reverse() {
        let mut pair = three_fresh_pairs();
        pair.yard.contact_conflict = true;
        pair.advance(4, true);
        assert_eq!(pair.matching_ticks, 0);
        assert_eq!(pair.phase, Xo3Phase::Checking);
        assert_eq!(pair.observed_fault(4), Some(Xo3Fault::ContactConflict));
        assert_eq!(pair.observed_fault(5), None);
        assert!(!pair.both_reverse(4));

        // A plausible but corrupt Reverse label must not override two made contacts.
        pair.yard.contact_conflict = false;
        pair.yard.servo.observed = Indication::Reverse;
        assert_eq!(pair.yard.servo.contacts, [Some(true); 2]);
        assert!(!pair.both_reverse(4));
        pair.advance(5, true);
        assert_eq!(pair.matching_ticks, 1);
    }

    #[test]
    fn an_interrupted_pair_count_must_start_again_from_zero() {
        let mut pair = three_fresh_pairs();
        // A missed reading on the fourth tick must break the sequence.
        pair.yard.online = false;
        pair.advance(4, true);
        assert_eq!(pair.matching_ticks, 0);
        pair.yard.online = true;
        for tick in 5..=7 {
            pair.advance(tick, true);
            assert_eq!(pair.phase, Xo3Phase::Checking);
        }
        pair.advance(8, true);
        assert_eq!(pair.phase, Xo3Phase::AwaitingAcknowledgement);
        assert_eq!(pair.matching_ticks, 4);
    }

    #[test]
    fn point_evidence_requires_this_epoch_tick_and_one_made_contact() {
        let mut node = Xo3End::normal();
        node.target(Some(PointPosition::Reverse));
        node.epoch = 2;
        let reverse = [Some(false), Some(true)];
        assert!(!node.receive(4, 1, 4, reverse));
        assert!(!node.receive(4, 2, 3, reverse));
        assert!(!node.receive(4, 2, 5, reverse));
        assert_eq!(node.observed(4), None);
        assert!(node.receive(4, 2, 4, [Some(true); 2]));
        assert_eq!(node.observed(4), None);
        assert!(!node.receive(4, 2, 4, reverse));
        assert!(node.receive(5, 2, 5, [None, Some(true)]));
        assert_eq!(node.observed(5), None);
        assert!(node.receive(6, 2, 6, reverse));
        assert_eq!(node.observed(6), Some(PointPosition::Reverse));
        assert_eq!(node.observed(7), None);
        node.online = false;
        assert!(!node.receive(7, 2, 7, reverse));
        assert_eq!(node.observed(6), None);
    }
}
