use serde::{Deserialize, Serialize};

use crate::shunting::{CabDriveDemand, Direction};

use super::{Effects, Outcome, Owner, Session};

const AWS_RESPONSE_TICKS: u64 = 3;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CabReverser {
    #[default]
    Forward,
    Neutral,
    Reverse,
}

impl CabReverser {
    fn matches(self, direction: Direction) -> bool {
        matches!(
            (self, direction),
            (Self::Forward, Direction::Forward) | (Self::Reverse, Direction::Reverse)
        )
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CabAws {
    #[default]
    Clear,
    Warning,
    Acknowledged,
    BrakeDemand,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CabControlsObservation {
    pub drive: CabDriveDemand,
    pub reverser: CabReverser,
    pub aws: CabAws,
    pub horn_count: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aws_ticks_remaining: Option<u64>,
}

#[derive(Default)]
pub(super) struct CabControls {
    drive: CabDriveDemand,
    reverser: CabReverser,
    aws: CabAws,
    horn_count: u64,
    aws_deadline: Option<u64>,
}

impl CabControls {
    pub(super) fn observe(&self, tick: u64) -> CabControlsObservation {
        CabControlsObservation {
            drive: self.drive,
            reverser: self.reverser,
            aws: self.aws,
            horn_count: self.horn_count,
            aws_ticks_remaining: self
                .aws_deadline
                .map(|deadline| deadline.saturating_sub(tick)),
        }
    }

    pub(super) fn aws_pending(&self) -> bool {
        matches!(self.aws, CabAws::Warning | CabAws::BrakeDemand)
    }

    pub(super) fn reset_drive(&mut self) {
        self.drive = CabDriveDemand::default();
    }
}

impl Session<'_> {
    fn check_cab_controls(
        &self,
        locomotive: &str,
        client: &str,
        epoch: u64,
    ) -> Result<(), Outcome> {
        self.check_lease(locomotive, Some(client), epoch)?;
        if !self.simulation.cab_profiled(locomotive) {
            return Err(Outcome::NoAuthority);
        }
        Ok(())
    }

    pub(super) fn cab_drive(
        &mut self,
        locomotive: &str,
        client: &str,
        epoch: u64,
        drive: CabDriveDemand,
        effects: &mut Effects,
    ) -> Outcome {
        if let Err(outcome) = self.check_cab_controls(locomotive, client, epoch) {
            return outcome;
        }
        let observed = self
            .simulation
            .control_observation(locomotive)
            .expect("known locomotive");
        let Some(limit) = observed
            .speed_limit_mm_per_tick
            .filter(|_| observed.route_locked && !observed.train_separated)
        else {
            return Outcome::NoAuthority;
        };
        if !self.simulation.cab_accepts_drive(locomotive, drive) {
            return Outcome::InvalidSpeed;
        }
        let reverser = self.cab_controls.get(locomotive).map_or_else(
            || {
                if observed.observation.direction == Direction::Forward {
                    CabReverser::Forward
                } else {
                    CabReverser::Reverse
                }
            },
            |cab| cab.reverser,
        );
        if drive.has_power() && !reverser.matches(observed.observation.direction) {
            return Outcome::DirectionDenied;
        }
        if drive.has_power() && limit == 0 {
            return Outcome::NoAuthority;
        }
        let outcome = self.apply_speed(locomotive, limit, effects);
        if outcome != Outcome::Applied {
            if drive.has_power() {
                return outcome;
            }
            // Keep the protection demand at zero while allowing the driver to
            // return the controls to a neutral position during the hold.
            self.apply_speed(locomotive, 0, effects);
        }
        let set = self.simulation.set_cab_drive(locomotive, Some(drive));
        debug_assert!(set, "validated active cab drive");
        let cab = self.cab_controls.entry(locomotive.to_owned()).or_default();
        cab.reverser = reverser;
        cab.drive = drive;
        Outcome::Applied
    }

    pub(super) fn cab_reverser(
        &mut self,
        locomotive: &str,
        client: &str,
        epoch: u64,
        reverser: CabReverser,
    ) -> Outcome {
        if let Err(outcome) = self.check_cab_controls(locomotive, client, epoch) {
            return outcome;
        }
        let observed = self
            .simulation
            .control_observation(locomotive)
            .expect("known locomotive");
        if !observed.position_reconciled
            || observed.observation.speed_mm_per_tick != 0
            || self
                .cab_controls
                .get(locomotive)
                .is_some_and(|cab| cab.drive.has_power())
        {
            return Outcome::Unreconciled;
        }
        self.cab_controls
            .entry(locomotive.to_owned())
            .or_default()
            .reverser = reverser;
        Outcome::Applied
    }

    pub(super) fn cab_horn(&mut self, locomotive: &str, client: &str, epoch: u64) -> Outcome {
        if let Err(outcome) = self.check_cab_controls(locomotive, client, epoch) {
            return outcome;
        }
        let cab = self.cab_controls.entry(locomotive.to_owned()).or_default();
        cab.horn_count = cab.horn_count.saturating_add(1);
        Outcome::Applied
    }

    pub(super) fn warn_aws(&mut self, locomotive: &str) -> Outcome {
        if !self.simulation.cab_profiled(locomotive)
            || self.leases[locomotive].owner != Owner::Manual
            || !self
                .simulation
                .control_observation(locomotive)
                .is_some_and(|observed| {
                    observed.route_locked && observed.observation.speed_mm_per_tick > 0
                })
        {
            return Outcome::NoAuthority;
        }
        let cab = self.cab_controls.entry(locomotive.to_owned()).or_default();
        if cab.aws_pending() {
            return Outcome::NoAuthority;
        }
        cab.aws = CabAws::Warning;
        cab.aws_deadline = Some(self.simulation.tick().saturating_add(AWS_RESPONSE_TICKS));
        Outcome::Applied
    }

    pub(super) fn advance_aws(&mut self, effects: &mut Effects) {
        let tick = self.simulation.tick();
        for (locomotive, cab) in &mut self.cab_controls {
            if cab.aws_deadline.is_some_and(|deadline| deadline <= tick) {
                cab.aws_deadline = None;
                cab.aws = CabAws::BrakeDemand;
                if let Some(pair) = self.simulation.set_handover_speed(locomotive, 0) {
                    effects.record(pair);
                }
            }
        }
    }

    pub(super) fn acknowledge_aws(
        &mut self,
        locomotive: &str,
        client: &str,
        epoch: u64,
    ) -> Outcome {
        if let Err(outcome) = self.check_cab_controls(locomotive, client, epoch) {
            return outcome;
        }
        let Some(cab) = self.cab_controls.get(locomotive) else {
            return Outcome::NoAuthority;
        };
        match cab.aws {
            CabAws::Warning => {}
            CabAws::BrakeDemand
                if !cab.drive.has_power() && self.stopped_and_reconciled(locomotive) => {}
            CabAws::BrakeDemand => return Outcome::Unreconciled,
            _ => return Outcome::NoAuthority,
        }
        let cab = self.cab_controls.get_mut(locomotive).expect("active AWS");
        cab.aws = CabAws::Acknowledged;
        cab.aws_deadline = None;
        Outcome::Applied
    }

    pub(super) fn aws_brake_demand(&self, locomotive: &str) -> bool {
        self.cab_controls
            .get(locomotive)
            .is_some_and(|cab| cab.aws == CabAws::BrakeDemand)
    }
}
