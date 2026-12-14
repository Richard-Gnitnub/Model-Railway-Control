use serde::{Deserialize, Serialize};

use crate::{
    handover::CabControlsObservation,
    shunting::{CabDriveDemand, DistributedPowerProfile, TractionProfile},
};

use super::{
    BlockEnd, CabAws, CabReverser, HandoverEvent, LiveStatus, MaryportLive, OperatingSessionInput,
    Outcome, Owner, PASSENGER, PASSENGER_UP, PhysicsPreset,
};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CabKind {
    #[serde(rename = "class_37")]
    Class37,
    DistributedFreight,
}

impl CabKind {
    pub(super) fn profile(self) -> Result<TractionProfile, String> {
        match self {
            Self::Class37 => PhysicsPreset::Light.profile(),
            Self::DistributedFreight => {
                let mut profile = PhysicsPreset::Heavy.profile()?;
                profile.distributed_power = Some(DistributedPowerProfile {
                    remote_locomotive_mass_kg: 65_000,
                    remote_tractive_effort_n: 40_000,
                    dynamic_brake_force_n: 25_000,
                });
                Ok(profile)
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct LocomotiveCabSnapshot {
    pub kind: CabKind,
    pub drive: CabDriveDemand,
    pub reverser: CabReverser,
    pub aws: CabAws,
    pub horn_count: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aws_ticks_remaining: Option<u64>,
}

impl MaryportLive<'_, '_> {
    pub(super) fn locomotive_cab_snapshot(&self) -> Option<LocomotiveCabSnapshot> {
        let kind = self.locomotive_cab?;
        let CabControlsObservation {
            drive,
            reverser,
            aws,
            horn_count,
            aws_ticks_remaining,
        } = self
            .state()
            .cab_controls
            .get(PASSENGER)
            .copied()
            .unwrap_or_default();
        Some(LocomotiveCabSnapshot {
            kind,
            drive,
            reverser,
            aws,
            horn_count,
            aws_ticks_remaining,
        })
    }

    pub(super) fn start_aws_drill(&mut self) -> Result<Outcome, String> {
        if self.locomotive_cab != Some(CabKind::Class37) {
            return Ok(Outcome::NoAuthority);
        }
        if self.status != LiveStatus::Ready {
            return Err("The Maryport session has already started.".to_owned());
        }
        self.start_operating(OperatingSessionInput::StartAwsDrill);
        self.aws_drill_armed = true;
        self.activity = "AWS drill armed. Take over the Class 37 before the Up lift-out approach.";
        Ok(Outcome::Applied)
    }

    pub(super) fn observe_aws_drill(&mut self, previous: Option<CabAws>) {
        if previous == Some(CabAws::Warning)
            && self
                .state()
                .cab_controls
                .get(PASSENGER)
                .is_some_and(|cab| cab.aws == CabAws::BrakeDemand)
        {
            self.activity =
                "AWS brake demand. Stop under the retained route and acknowledge with power off.";
        }
        if !self.aws_drill_armed {
            return;
        }
        let train = self.train(PASSENGER);
        let lease = &self.state().leases[PASSENGER];
        if train.active_route.as_deref() == Some(PASSENGER_UP)
            && train.block == "up-east"
            && train.facing == BlockEnd::A
            && (1_200..=2_500).contains(&train.position_mm)
            && train.speed_mm_per_tick != 0
            && lease.owner == Owner::Manual
            && lease
                .client
                .as_deref()
                .is_some_and(|client| !client.starts_with("withrottle-"))
        {
            let warning = self.record(HandoverEvent::CabAwsWarning {
                locomotive: PASSENGER.to_owned(),
            });
            if warning.outcome == Some(Outcome::Applied) {
                self.aws_drill_armed = false;
                self.activity = "AWS warning. Acknowledge in the cab.";
            }
        }
    }
}
