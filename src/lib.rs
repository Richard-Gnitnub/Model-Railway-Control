//! Headless model railway simulation and deterministic replay.

#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};

pub mod accessory_node;
#[cfg(test)]
#[path = "../tests/support/audit.rs"]
mod audit_test;
mod bench_authority;
pub mod benchmark_workload;
pub mod command_audit;
pub mod dcc_ex;
pub mod handover;
pub mod live_bench;
mod loop_simulation;
pub mod maryport_live;
pub mod maryport_schedule;
pub mod natural_language;
pub mod passing_loop;
mod route_locking;
pub mod shunting;
pub mod timetable;
pub mod withrottle;

pub use loop_simulation::{
    LoopEvent, LoopObservation, LoopReport, LoopScenario, LoopState, LoopStep, LoopTrack,
    replay_loop, simulate_loop,
};
pub use passing_loop::{
    PassingLoopReport, PassingLoopScenario, replay_passing_loop, simulate_passing_loop,
};

const SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Scenario {
    pub schema_version: u32,
    pub block: Block,
    pub locomotive: Locomotive,
    pub events: Vec<Event>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Block {
    pub id: String,
    pub length_mm: u32,
    pub speed_limit_mm_per_tick: u32,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Locomotive {
    pub id: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Event {
    SetSpeed {
        locomotive: String,
        speed_mm_per_tick: u32,
    },
    Tick {},
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    pub scenario: Scenario,
    pub initial: State,
    pub steps: Vec<Step>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub sequence: usize,
    pub decision: Decision,
    pub command: Option<StationCommand>,
    pub acknowledgement: Option<StationAcknowledgement>,
    pub state: State,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Applied,
    Advanced,
    UnknownLocomotive,
    SpeedAboveLimit,
    EndOfBlock,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    pub requested_speed_mm_per_tick: u32,
    pub observation: Observation,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Observation {
    pub tick: u64,
    pub block: String,
    pub occupied_by: String,
    pub position_mm: u32,
    pub speed_mm_per_tick: u32,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct StationCommand {
    pub locomotive: String,
    pub speed_mm_per_tick: u32,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct StationAcknowledgement {
    pub locomotive: String,
    pub speed_mm_per_tick: u32,
}

pub fn simulate(scenario: Scenario) -> Result<Report, String> {
    validate(&scenario)?;
    let mut simulation = Simulation::new(&scenario);
    let initial = simulation.state.clone();
    let steps = scenario
        .events
        .iter()
        .enumerate()
        .map(|(index, event)| simulation.apply(index + 1, event))
        .collect();

    Ok(Report {
        scenario,
        initial,
        steps,
    })
}

pub fn replay(recorded: &Report) -> Result<Report, String> {
    let reproduced = simulate(recorded.scenario.clone())?;
    verify_replay(
        &recorded.initial,
        &recorded.steps,
        &reproduced.initial,
        &reproduced.steps,
    )?;
    Ok(reproduced)
}

fn verify_replay<S: PartialEq, T: PartialEq>(
    recorded_initial: &S,
    recorded_steps: &[T],
    reproduced_initial: &S,
    reproduced_steps: &[T],
) -> Result<(), String> {
    if reproduced_initial != recorded_initial {
        return Err("replay mismatch: initial state differs".to_owned());
    }
    if reproduced_steps.len() != recorded_steps.len() {
        return Err("replay mismatch: number of steps differs".to_owned());
    }
    for (index, (actual, expected)) in reproduced_steps.iter().zip(recorded_steps).enumerate() {
        if actual != expected {
            return Err(format!("replay mismatch: step {} differs", index + 1));
        }
    }
    Ok(())
}

fn validate_schema_version(schema_version: u32) -> Result<(), String> {
    if schema_version != SCHEMA_VERSION {
        return Err(format!(
            "unsupported schema_version {schema_version} (expected {SCHEMA_VERSION})"
        ));
    }
    Ok(())
}

fn validate(scenario: &Scenario) -> Result<(), String> {
    validate_schema_version(scenario.schema_version)?;
    if scenario.block.id.trim().is_empty() || scenario.locomotive.id.trim().is_empty() {
        return Err("block and locomotive IDs must be nonblank".to_owned());
    }
    if scenario.block.length_mm == 0 || scenario.block.speed_limit_mm_per_tick == 0 {
        return Err("block length and speed limit must be positive".to_owned());
    }
    Ok(())
}

struct Simulation<'a> {
    block: &'a Block,
    locomotive: &'a Locomotive,
    station: SimulatedCommandStation,
    state: State,
}

impl<'a> Simulation<'a> {
    fn new(scenario: &'a Scenario) -> Self {
        let station = SimulatedCommandStation::default();
        let observation = station.observe(&scenario.block, &scenario.locomotive);
        Self {
            block: &scenario.block,
            locomotive: &scenario.locomotive,
            station,
            state: State {
                requested_speed_mm_per_tick: 0,
                observation,
            },
        }
    }

    fn apply(&mut self, sequence: usize, event: &Event) -> Step {
        let (decision, command, acknowledgement) = match event {
            Event::Tick {} => {
                self.station.tick(self.block.length_mm);
                self.state.observation = self.station.observe(self.block, self.locomotive);
                (Decision::Advanced, None, None)
            }
            Event::SetSpeed {
                locomotive,
                speed_mm_per_tick,
            } => match self.set_speed(locomotive, *speed_mm_per_tick) {
                Ok((command, acknowledgement)) => {
                    (Decision::Applied, Some(command), Some(acknowledgement))
                }
                Err(rejection) => (rejection, None, None),
            },
        };

        Step {
            sequence,
            decision,
            command,
            acknowledgement,
            state: self.state.clone(),
        }
    }

    fn set_speed(
        &mut self,
        locomotive: &str,
        speed_mm_per_tick: u32,
    ) -> Result<(StationCommand, StationAcknowledgement), Decision> {
        if locomotive != self.locomotive.id {
            return Err(Decision::UnknownLocomotive);
        }
        if speed_mm_per_tick > self.block.speed_limit_mm_per_tick {
            return Err(Decision::SpeedAboveLimit);
        }
        if speed_mm_per_tick > 0 && self.state.observation.position_mm == self.block.length_mm {
            return Err(Decision::EndOfBlock);
        }

        let command = StationCommand {
            locomotive: locomotive.to_owned(),
            speed_mm_per_tick,
        };
        let acknowledgement = self.station.set_speed(&command);
        self.state.requested_speed_mm_per_tick = speed_mm_per_tick;
        Ok((command, acknowledgement))
    }
}

#[derive(Default)]
struct SimulatedCommandStation {
    tick: u64,
    position_mm: u64,
    drive_speed_mm_per_tick: u32,
}

impl SimulatedCommandStation {
    fn set_speed(&mut self, command: &StationCommand) -> StationAcknowledgement {
        self.drive_speed_mm_per_tick = command.speed_mm_per_tick;
        StationAcknowledgement {
            locomotive: command.locomotive.clone(),
            speed_mm_per_tick: command.speed_mm_per_tick,
        }
    }

    fn tick(&mut self, block_length_mm: u32) {
        self.tick_bounded(u64::from(block_length_mm));
    }

    fn tick_bounded(&mut self, distance_limit_mm: u64) {
        let remaining_mm = distance_limit_mm - self.position_mm;
        self.position_mm += u64::from(self.drive_speed_mm_per_tick).min(remaining_mm);
        if self.position_mm == distance_limit_mm {
            self.drive_speed_mm_per_tick = 0;
        }
        self.tick += 1;
    }

    fn tick_loop(&mut self, loop_length_mm: u64) -> u64 {
        let travelled_mm = u128::from(self.position_mm) + u128::from(self.drive_speed_mm_per_tick);
        let loop_length_mm = u128::from(loop_length_mm);
        // The remainder is below the u64 loop length. The lap count for one
        // tick is at most the u32 distance driven during that tick.
        self.position_mm = (travelled_mm % loop_length_mm) as u64;
        self.tick += 1;
        (travelled_mm / loop_length_mm) as u64
    }

    fn observe(&self, block: &Block, locomotive: &Locomotive) -> Observation {
        Observation {
            tick: self.tick,
            block: block.id.clone(),
            occupied_by: locomotive.id.clone(),
            position_mm: u32::try_from(self.position_mm).expect("position within the B00 block"),
            speed_mm_per_tick: self.drive_speed_mm_per_tick,
        }
    }
}
