//! A whole-session hold which preserves the railway while it is reconciled.

use serde::{Deserialize, Serialize};

use super::{Effects, EmergencyStopState, Outcome, Owner, PointProofStatus, Session};

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionRecoveryReason {
    Detector,
    Point,
    CommandStation,
    CabDisconnected,
    Restart,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SessionRecoveryHold {
    pub id: usize,
    pub reason: SessionRecoveryReason,
    pub started_tick: u64,
    pub feedback_floor: u64,
    pub standstill_verified: bool,
    pub station_ready: bool,
    pub detectors_ready: bool,
    pub points_ready: bool,
}

impl SessionRecoveryHold {
    pub fn ready(&self) -> bool {
        self.standstill_verified && self.station_ready && self.detectors_ready && self.points_ready
    }
}

#[derive(Default)]
pub(super) struct SessionRecovery {
    pub(super) hold: Option<SessionRecoveryHold>,
    last_feedback_id: u64,
}

impl Session<'_> {
    pub(super) fn hold_session(
        &mut self,
        reason: SessionRecoveryReason,
        effects: &mut Effects,
    ) -> Outcome {
        // A new fault can arrive between the station poll and the cab's
        // acknowledgement. Retire that proof but keep its sequence floor.
        self.session_recovery.hold = Some(SessionRecoveryHold {
            id: self.sequence,
            reason,
            started_tick: self.simulation.tick(),
            feedback_floor: self.session_recovery.last_feedback_id,
            standstill_verified: false,
            station_ready: false,
            detectors_ready: false,
            points_ready: false,
        });
        self.stop_all_movements(effects);
        if reason == SessionRecoveryReason::Restart {
            self.simulation.settle_restarted_trains();
        }
        for (locomotive, lease) in &mut self.leases {
            // Only a driver can acknowledge AWS. Keep the stopped train
            // recoverable by a new cab once the session hold is cleared.
            let owner = if self
                .cab_controls
                .get(locomotive)
                .is_some_and(|cab| cab.aws_pending())
            {
                Owner::Suspended
            } else {
                Owner::Automation
            };
            lease.transition(owner, None);
        }
        if let Some((_, state)) = &mut self.emergency_stop {
            *state = EmergencyStopState::Stopping;
        }
        Outcome::Applied
    }

    pub(super) fn sample_session_recovery(&mut self, hold_id: usize, sample_id: u64) -> Outcome {
        let Some(hold) = self
            .session_recovery
            .hold
            .as_ref()
            .filter(|hold| hold.id == hold_id)
        else {
            return Outcome::NoAuthority;
        };
        if hold.feedback_floor.checked_add(1) != Some(sample_id) {
            return Outcome::Unreconciled;
        }

        // A cab asks for a fresh virtual station poll. Occupancy, point
        // positions and standstill come from the simulator's readbacks.
        let railway = self.simulation.state();
        let standstill_verified =
            self.simulation.tick() > hold.started_tick && self.all_stopped_and_reconciled();
        let station_ready = self.leases.keys().all(|id| {
            self.simulation
                .control_observation(id)
                .is_some_and(|observation| {
                    observation.position_reconciled && observation.requested_speed_mm_per_tick == 0
                })
        });
        let detectors_ready = self.detector_hold.is_none()
            && self
                .siding_detector
                .as_ref()
                .is_none_or(|sample| !sample.disagreement)
            && railway.occupancy.iter().all(|(block, occupant)| {
                self.simulation.block_is_clear(block) == Some(occupant.is_none())
            });
        let points_ready = self
            .point_proof
            .as_ref()
            .is_none_or(|proof| proof.status == PointProofStatus::Proved)
            && railway
                .locomotives
                .iter()
                .filter_map(|train| train.active_route.as_deref())
                .all(|route| {
                    self.simulation
                        .route_point_requirements(route)
                        .into_iter()
                        .all(|(point, commanded)| {
                            self.simulation.point_position(point) == Some(commanded)
                        })
                });
        self.session_recovery.last_feedback_id = sample_id;
        let hold = self
            .session_recovery
            .hold
            .as_mut()
            .expect("matching recovery hold");
        hold.feedback_floor = sample_id;
        hold.standstill_verified = standstill_verified;
        hold.station_ready = station_ready;
        hold.detectors_ready = detectors_ready;
        hold.points_ready = points_ready;
        if hold.ready() {
            Outcome::Applied
        } else {
            Outcome::Unreconciled
        }
    }

    pub(super) fn acknowledge_session_recovery(&mut self, hold_id: usize) -> Outcome {
        let Some(hold) = self
            .session_recovery
            .hold
            .as_ref()
            .filter(|hold| hold.id == hold_id)
        else {
            return Outcome::NoAuthority;
        };
        if !hold.ready() || !self.all_stopped_and_reconciled() {
            return Outcome::Unreconciled;
        }
        self.session_recovery.hold = None;
        Outcome::Applied
    }
}
