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

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Xo3Phase {
    Setting,
    Held,
    Checking,
    AwaitingAcknowledgement,
    Released,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Xo3End {
    pub online: bool,
    pub epoch: u64,
    pub sample_tick: Option<u64>,
    pub servo: Servo,
}

impl Xo3End {
    fn normal() -> Self {
        Self {
            online: true,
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

    fn advance(&mut self, tick: u64) {
        if self.online {
            self.servo.travel(false);
            self.receive(tick, self.epoch, tick, self.servo.switches());
        }
    }

    pub(super) fn observed(&self, tick: u64) -> Option<PointPosition> {
        if !self.online || self.sample_tick != Some(tick) {
            return None;
        }
        match self.servo.observed {
            Indication::Normal => Some(PointPosition::Normal),
            Indication::Reverse => Some(PointPosition::Reverse),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Xo3Snapshot {
    pub phase: Xo3Phase,
    pub main: Xo3End,
    pub yard: Xo3End,
    pub standstill_verified: bool,
    pub matching_ticks: u8,
}

impl Xo3Snapshot {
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

    fn both_reverse(&self, tick: u64) -> bool {
        [&self.main, &self.yard].into_iter().all(|end| {
            end.servo.commanded == Indication::Reverse
                && end.observed(tick) == Some(PointPosition::Reverse)
        })
    }

    fn advance(&mut self, tick: u64, stopped_under_lock: bool) {
        self.main.advance(tick);
        // At the final part of the throw lose only the yard connection.
        // The main node continues to return fresh observations.
        if self.phase == Xo3Phase::Setting
            && self.main.observed(tick) == Some(PointPosition::Reverse)
        {
            self.phase = Xo3Phase::Held;
            self.yard.online = false;
            self.yard.invalidate();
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
            let checking = nodes.phase == Xo3Phase::Checking;
            nodes.advance(self.simulation.tick(), stopped);
            if checking && nodes.phase == Xo3Phase::AwaitingAcknowledgement {
                // The fourth pair triggers a new station and occupancy poll.
                // Both proofs share this tick and one cab acknowledgement.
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

    pub(super) fn restore_xo3_feedback(&mut self) -> Outcome {
        if !self.xo3_recovery_ready() {
            return Outcome::Unreconciled;
        }
        let pair = self.xo3.as_mut().expect("active XO3 exercise");
        if pair.phase != Xo3Phase::Held {
            return Outcome::Unreconciled;
        }
        pair.phase = Xo3Phase::Checking;
        pair.yard.online = true;
        pair.yard.epoch += 1;
        pair.main.invalidate();
        pair.yard.invalidate();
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
mod tests {
    use super::*;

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
