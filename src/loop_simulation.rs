//! B01 autonomous running on an ordered loop of virtual blocks.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::{
    Block, Decision, Locomotive, SimulatedCommandStation, StationAcknowledgement, StationCommand,
    validate_schema_version, verify_replay,
};

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LoopScenario {
    pub schema_version: u32,
    #[serde(rename = "loop")]
    pub track: LoopTrack,
    pub locomotive: Locomotive,
    pub cruise_speed_mm_per_tick: u32,
    pub events: Vec<LoopEvent>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LoopTrack {
    pub blocks: Vec<Block>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum LoopEvent {
    Tick {},
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LoopReport {
    pub scenario: LoopScenario,
    pub initial: LoopState,
    pub steps: Vec<LoopStep>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LoopStep {
    pub sequence: usize,
    pub decision: Decision,
    pub command: Option<StationCommand>,
    pub acknowledgement: Option<StationAcknowledgement>,
    pub state: LoopState,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LoopState {
    pub requested_speed_mm_per_tick: u32,
    pub observation: LoopObservation,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LoopObservation {
    pub tick: u64,
    pub block: String,
    pub occupied_by: String,
    pub position_mm: u32,
    pub speed_mm_per_tick: u32,
    pub loop_position_mm: u64,
    pub completed_laps: u64,
}

pub fn simulate_loop(scenario: LoopScenario) -> Result<LoopReport, String> {
    validate_schema_version(scenario.schema_version)?;
    if scenario.locomotive.id.trim().is_empty() {
        return Err("locomotive ID must be nonblank".to_owned());
    }
    let speed = scenario.cruise_speed_mm_per_tick;
    let layout = LoopLayout::new(&scenario.track, speed)?;
    let mut station = SimulatedCommandStation::default();
    let initial = layout.observe(&station, &scenario.locomotive, 0, 0);
    let mut completed_laps = 0_u64;
    let mut steps = Vec::with_capacity(scenario.events.len());

    for (index, LoopEvent::Tick {}) in scenario.events.iter().enumerate() {
        let (command, acknowledgement) = if index == 0 {
            let command = StationCommand {
                locomotive: scenario.locomotive.id.clone(),
                speed_mm_per_tick: speed,
            };
            let acknowledgement = station.set_speed(&command);
            (Some(command), Some(acknowledgement))
        } else {
            (None, None)
        };

        completed_laps = completed_laps
            .checked_add(station.tick_loop(layout.length_mm))
            .ok_or_else(|| "completed lap count exceeds u64".to_owned())?;
        steps.push(LoopStep {
            sequence: index + 1,
            decision: Decision::Advanced,
            command,
            acknowledgement,
            state: layout.observe(&station, &scenario.locomotive, speed, completed_laps),
        });
    }

    Ok(LoopReport {
        scenario,
        initial,
        steps,
    })
}

pub fn replay_loop(recorded: &LoopReport) -> Result<LoopReport, String> {
    let reproduced = simulate_loop(recorded.scenario.clone())?;
    verify_replay(
        &recorded.initial,
        &recorded.steps,
        &reproduced.initial,
        &reproduced.steps,
    )?;
    Ok(reproduced)
}

struct LoopLayout<'a> {
    blocks: &'a [Block],
    block_ends_mm: Vec<u64>,
    length_mm: u64,
}

impl<'a> LoopLayout<'a> {
    fn new(track: &'a LoopTrack, cruise_speed_mm_per_tick: u32) -> Result<Self, String> {
        if track.blocks.is_empty() {
            return Err("loop must contain at least one block".to_owned());
        }
        if cruise_speed_mm_per_tick == 0 {
            return Err("cruise speed must be positive".to_owned());
        }

        let mut block_ids = BTreeSet::new();
        let mut block_ends_mm = Vec::with_capacity(track.blocks.len());
        let mut length_mm = 0_u64;
        for block in &track.blocks {
            if block.id.trim().is_empty() {
                return Err("block ID must be nonblank".to_owned());
            }
            if !block_ids.insert(&block.id) {
                return Err(format!("duplicate block ID: {}", block.id));
            }
            if block.length_mm == 0 || block.speed_limit_mm_per_tick == 0 {
                return Err(format!(
                    "block {} needs a positive length and speed limit",
                    block.id
                ));
            }
            if cruise_speed_mm_per_tick > block.speed_limit_mm_per_tick {
                return Err(format!(
                    "cruise speed exceeds the limit for block {}",
                    block.id
                ));
            }
            length_mm = length_mm
                .checked_add(u64::from(block.length_mm))
                .ok_or_else(|| "loop length exceeds u64".to_owned())?;
            block_ends_mm.push(length_mm);
        }

        Ok(Self {
            blocks: &track.blocks,
            block_ends_mm,
            length_mm,
        })
    }

    fn observe(
        &self,
        station: &SimulatedCommandStation,
        locomotive: &Locomotive,
        requested_speed_mm_per_tick: u32,
        completed_laps: u64,
    ) -> LoopState {
        let index = self
            .block_ends_mm
            .partition_point(|end| *end <= station.position_mm);
        let block = &self.blocks[index];
        let block_start_mm = self.block_ends_mm[index] - u64::from(block.length_mm);
        let position_mm = u32::try_from(station.position_mm - block_start_mm)
            .expect("position within a validated loop block");

        LoopState {
            requested_speed_mm_per_tick,
            observation: LoopObservation {
                tick: station.tick,
                block: block.id.clone(),
                occupied_by: locomotive.id.clone(),
                position_mm,
                speed_mm_per_tick: station.drive_speed_mm_per_tick,
                loop_position_mm: station.position_mm,
                completed_laps,
            },
        }
    }
}
