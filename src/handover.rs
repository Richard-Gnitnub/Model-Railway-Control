//! Deterministic throttle leases over the route-locked railway simulation.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{
    passing_loop::RouteRequest,
    shunting::{
        Direction, ShuntingCommand, ShuntingDecision, ShuntingEvent, ShuntingLocomotive,
        ShuntingResult, ShuntingState, ShuntingTrack, Simulation, with_simulation,
    },
    validate_schema_version, verify_replay,
};

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct HandoverScenario {
    pub schema_version: u32,
    pub handover: ShuntingTrack,
    pub locomotives: Vec<ShuntingLocomotive>,
    pub roster: Vec<RosterEntry>,
    pub events: Vec<HandoverEvent>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RosterEntry {
    pub locomotive: String,
    pub address: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum HandoverEvent {
    ReserveRoutes {
        requests: Vec<RouteRequest>,
    },
    Reverse {
        locomotive: String,
    },
    Tick {},
    Acquire {
        locomotive: String,
        client: String,
    },
    ManualSpeed {
        locomotive: String,
        client: String,
        epoch: u64,
        speed_step: u8,
    },
    ManualDirection {
        locomotive: String,
        client: String,
        epoch: u64,
        direction: Direction,
    },
    Release {
        locomotive: String,
        client: String,
        epoch: u64,
    },
    Disconnect {
        client: String,
    },
    AutoSpeed {
        locomotive: String,
        epoch: u64,
        speed_mm_per_tick: u32,
    },
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct HandoverReport {
    pub scenario: HandoverScenario,
    pub initial: HandoverState,
    pub steps: Vec<HandoverStep>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct HandoverStep {
    pub sequence: usize,
    pub route_decisions: Vec<ShuntingDecision>,
    pub outcome: Option<Outcome>,
    pub commands: Vec<ShuntingCommand>,
    pub acknowledgements: Vec<ShuntingCommand>,
    pub state: HandoverState,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Acquired,
    Released,
    Applied,
    Disconnected,
    UnknownLocomotive,
    AlreadyOwned,
    StaleLease,
    NoAuthority,
    Unreconciled,
    DirectionDenied,
    InvalidSpeed,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Owner {
    Automation,
    Manual,
    Suspended,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Lease {
    pub owner: Owner,
    pub client: Option<String>,
    pub epoch: u64,
    pub requested_speed_mm_per_tick: u32,
}

struct Authority {
    owner: Owner,
    client: Option<String>,
    epoch: u64,
}

impl Authority {
    fn owns(&self, client: Option<&str>, epoch: u64) -> bool {
        let owner = if client.is_some() {
            Owner::Manual
        } else {
            Owner::Automation
        };
        self.owner == owner && self.client.as_deref() == client && self.epoch == epoch
    }

    fn transition(&mut self, owner: Owner, client: Option<String>) {
        self.owner = owner;
        self.client = client;
        self.epoch += 1;
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct HandoverState {
    pub railway: ShuntingState,
    pub leases: BTreeMap<String, Lease>,
}

pub fn simulate_handover(scenario: HandoverScenario) -> Result<HandoverReport, String> {
    let (initial, steps) = with_session(&scenario, |session| {
        let initial = session.state();
        let steps = scenario
            .events
            .iter()
            .map(|event| session.apply(event))
            .collect();
        Ok((initial, steps))
    })?;
    Ok(HandoverReport {
        scenario,
        initial,
        steps,
    })
}

pub fn replay_handover(recorded: &HandoverReport) -> Result<HandoverReport, String> {
    let reproduced = simulate_handover(recorded.scenario.clone())?;
    verify_replay(
        &recorded.initial,
        &recorded.steps,
        &reproduced.initial,
        &reproduced.steps,
    )?;
    Ok(reproduced)
}

pub fn with_session<T>(
    scenario: &HandoverScenario,
    run: impl FnOnce(&mut Session<'_>) -> Result<T, String>,
) -> Result<T, String> {
    validate_schema_version(scenario.schema_version)?;
    validate_roster(scenario)?;
    with_simulation(&scenario.handover, &scenario.locomotives, |simulation| {
        let leases = scenario
            .locomotives
            .iter()
            .map(|loco| {
                (
                    loco.id.clone(),
                    Authority {
                        owner: Owner::Automation,
                        client: None,
                        epoch: 0,
                    },
                )
            })
            .collect();
        run(&mut Session {
            simulation,
            leases,
            sequence: 0,
        })
    })?
}

fn validate_roster(scenario: &HandoverScenario) -> Result<(), String> {
    let known: BTreeSet<_> = scenario
        .locomotives
        .iter()
        .map(|loco| loco.id.as_str())
        .collect();
    let mut covered = BTreeSet::new();
    let mut addresses = BTreeSet::new();
    for entry in &scenario.roster {
        if !known.contains(entry.locomotive.as_str()) || !covered.insert(entry.locomotive.as_str())
        {
            return Err(format!(
                "unknown or duplicate roster locomotive: {}",
                entry.locomotive
            ));
        }
        if !valid_address(&entry.address) || !addresses.insert(entry.address.as_str()) {
            return Err(format!(
                "invalid or duplicate WiThrottle address: {}",
                entry.address
            ));
        }
    }
    if covered != known {
        return Err("the WiThrottle roster must cover every locomotive".to_owned());
    }
    Ok(())
}

fn valid_address(address: &str) -> bool {
    let Some((prefix, digits)) = address.split_at_checked(1) else {
        return false;
    };
    let maximum = match prefix {
        "S" => 127,
        "L" => 10239,
        _ => return false,
    };
    digits
        .parse::<u16>()
        .is_ok_and(|number| (1..=maximum).contains(&number) && digits == number.to_string())
}

#[derive(Default)]
struct Effects {
    commands: Vec<ShuntingCommand>,
    acknowledgements: Vec<ShuntingCommand>,
}

impl Effects {
    fn record(&mut self, (command, acknowledgement): (ShuntingCommand, ShuntingCommand)) {
        self.commands.push(command);
        self.acknowledgements.push(acknowledgement);
    }
}

pub struct Session<'a> {
    simulation: Simulation<'a>,
    leases: BTreeMap<String, Authority>,
    sequence: usize,
}

impl Session<'_> {
    pub fn state(&self) -> HandoverState {
        let leases = self
            .leases
            .iter()
            .map(|(locomotive, authority)| {
                let observed = self
                    .simulation
                    .control_observation(locomotive)
                    .expect("each lease has a locomotive");
                (
                    locomotive.clone(),
                    Lease {
                        owner: authority.owner,
                        client: authority.client.clone(),
                        epoch: authority.epoch,
                        requested_speed_mm_per_tick: observed.requested_speed_mm_per_tick,
                    },
                )
            })
            .collect();
        HandoverState {
            railway: self.simulation.state(),
            leases,
        }
    }

    pub fn apply(&mut self, event: &HandoverEvent) -> HandoverStep {
        self.sequence += 1;
        let mut effects = Effects::default();
        let mut route_decisions = Vec::new();
        let outcome = match event {
            HandoverEvent::ReserveRoutes { requests } => {
                route_decisions.extend(
                    requests
                        .iter()
                        .map(|request| self.reserve(request, &mut effects)),
                );
                None
            }
            HandoverEvent::Reverse { locomotive } => {
                if self.held_by_operator(locomotive) {
                    route_decisions.push(ShuntingDecision {
                        locomotive: locomotive.clone(),
                        route: None,
                        result: ShuntingResult::LocomotiveBusy,
                    });
                } else {
                    let reverse = self.simulation.apply(
                        self.sequence,
                        &ShuntingEvent::Reverse {
                            locomotive: locomotive.clone(),
                        },
                    );
                    route_decisions = reverse.decisions;
                    effects.commands = reverse.commands;
                    effects.acknowledgements = reverse.acknowledgements;
                }
                None
            }
            HandoverEvent::Tick {} => {
                self.simulation.advance_tick();
                None
            }
            HandoverEvent::Acquire { locomotive, client } => Some(self.acquire(locomotive, client)),
            HandoverEvent::Release {
                locomotive,
                client,
                epoch,
            } => Some(self.release(locomotive, client, *epoch)),
            HandoverEvent::ManualSpeed {
                locomotive,
                client,
                epoch,
                speed_step,
            } => Some(self.manual_speed(locomotive, client, *epoch, *speed_step, &mut effects)),
            HandoverEvent::ManualDirection {
                locomotive,
                client,
                epoch,
                direction,
            } => Some(self.manual_direction(locomotive, client, *epoch, *direction)),
            HandoverEvent::Disconnect { client } => {
                self.disconnect(client, &mut effects);
                Some(Outcome::Disconnected)
            }
            HandoverEvent::AutoSpeed {
                locomotive,
                epoch,
                speed_mm_per_tick,
            } => Some(self.speed(locomotive, None, *epoch, *speed_mm_per_tick, &mut effects)),
        };
        HandoverStep {
            sequence: self.sequence,
            route_decisions,
            outcome,
            commands: effects.commands,
            acknowledgements: effects.acknowledgements,
            state: self.state(),
        }
    }

    fn held_by_operator(&self, locomotive: &str) -> bool {
        self.leases
            .get(locomotive)
            .is_some_and(|lease| lease.owner != Owner::Automation)
    }

    fn reserve(&mut self, request: &RouteRequest, effects: &mut Effects) -> ShuntingDecision {
        let result = if self.held_by_operator(&request.locomotive) {
            ShuntingResult::LocomotiveBusy
        } else {
            match self.simulation.reserve(request) {
                Ok(pair) => {
                    effects.record(pair);
                    ShuntingResult::Granted
                }
                Err(result) => result,
            }
        };
        ShuntingDecision {
            locomotive: request.locomotive.clone(),
            route: Some(request.route.clone()),
            result,
        }
    }

    fn acquire(&mut self, locomotive: &str, client: &str) -> Outcome {
        let Some(lease) = self.leases.get_mut(locomotive) else {
            return Outcome::UnknownLocomotive;
        };
        if client.trim().is_empty() {
            return Outcome::StaleLease;
        }
        if lease.owner == Owner::Manual {
            return Outcome::AlreadyOwned;
        }
        let observed = self
            .simulation
            .control_observation(locomotive)
            .expect("each lease has a locomotive");
        if lease.owner == Owner::Suspended {
            if !observed.position_reconciled
                || observed.observation.speed_mm_per_tick != 0
                || observed.requested_speed_mm_per_tick != 0
            {
                return Outcome::Unreconciled;
            }
            if observed.observation.active_route.is_some() && !observed.route_locked {
                return Outcome::NoAuthority;
            }
        } else if !observed.route_locked {
            return Outcome::NoAuthority;
        }
        lease.transition(Owner::Manual, Some(client.to_owned()));
        Outcome::Acquired
    }

    fn release(&mut self, locomotive: &str, client: &str, epoch: u64) -> Outcome {
        let Some(lease) = self.leases.get_mut(locomotive) else {
            return Outcome::UnknownLocomotive;
        };
        if !lease.owns(Some(client), epoch) {
            return Outcome::StaleLease;
        }
        let observed = self
            .simulation
            .control_observation(locomotive)
            .expect("each lease has a locomotive");
        if !observed.position_reconciled
            || observed.requested_speed_mm_per_tick != observed.observation.speed_mm_per_tick
            || (observed.observation.active_route.is_some() && !observed.route_locked)
        {
            return Outcome::Unreconciled;
        }
        lease.transition(Owner::Automation, None);
        Outcome::Released
    }

    fn manual_speed(
        &mut self,
        locomotive: &str,
        client: &str,
        epoch: u64,
        speed_step: u8,
        effects: &mut Effects,
    ) -> Outcome {
        if let Err(outcome) = self.check_lease(locomotive, Some(client), epoch) {
            return outcome;
        }
        if speed_step > 126 {
            return Outcome::InvalidSpeed;
        }
        let cruise = self
            .simulation
            .cruise_speed(locomotive)
            .expect("known locomotive");
        let speed = if speed_step == 0 {
            0
        } else {
            let scaled = u64::from(cruise) * u64::from(speed_step) / 126;
            u32::try_from(scaled.max(1)).expect("scaled speed within configured cruise speed")
        };
        self.apply_speed(locomotive, speed, effects)
    }

    fn manual_direction(
        &self,
        locomotive: &str,
        client: &str,
        epoch: u64,
        direction: Direction,
    ) -> Outcome {
        if let Err(outcome) = self.check_lease(locomotive, Some(client), epoch) {
            return outcome;
        }
        let observed = self
            .simulation
            .control_observation(locomotive)
            .expect("known locomotive");
        if observed.observation.direction == direction {
            Outcome::Applied
        } else {
            Outcome::DirectionDenied
        }
    }

    fn disconnect(&mut self, client: &str, effects: &mut Effects) {
        for (locomotive, lease) in &mut self.leases {
            if lease.owner != Owner::Manual || lease.client.as_deref() != Some(client) {
                continue;
            }
            let observed = self
                .simulation
                .control_observation(locomotive)
                .expect("each lease has a locomotive");
            if observed.requested_speed_mm_per_tick != 0 {
                let pair = self
                    .simulation
                    .set_handover_speed(locomotive, 0)
                    .expect("a requested speed has an active movement");
                effects.record(pair);
            }
            lease.transition(Owner::Suspended, None);
        }
    }

    fn check_lease(
        &self,
        locomotive: &str,
        client: Option<&str>,
        epoch: u64,
    ) -> Result<(), Outcome> {
        let lease = self
            .leases
            .get(locomotive)
            .ok_or(Outcome::UnknownLocomotive)?;
        if !lease.owns(client, epoch) {
            return Err(Outcome::StaleLease);
        }
        Ok(())
    }

    fn speed(
        &mut self,
        locomotive: &str,
        client: Option<&str>,
        epoch: u64,
        speed_mm_per_tick: u32,
        effects: &mut Effects,
    ) -> Outcome {
        if let Err(outcome) = self.check_lease(locomotive, client, epoch) {
            return outcome;
        }
        self.apply_speed(locomotive, speed_mm_per_tick, effects)
    }

    fn apply_speed(
        &mut self,
        locomotive: &str,
        speed_mm_per_tick: u32,
        effects: &mut Effects,
    ) -> Outcome {
        if speed_mm_per_tick > 0 {
            let observed = self
                .simulation
                .control_observation(locomotive)
                .expect("known locomotive");
            match observed.speed_limit_mm_per_tick {
                Some(limit) if observed.route_locked => {
                    if speed_mm_per_tick > limit {
                        return Outcome::InvalidSpeed;
                    }
                }
                _ => return Outcome::NoAuthority,
            }
        }
        if let Some(pair) = self
            .simulation
            .set_handover_speed(locomotive, speed_mm_per_tick)
        {
            effects.record(pair);
        }
        Outcome::Applied
    }
}
