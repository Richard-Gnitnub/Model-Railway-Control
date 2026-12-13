//! Route-locked working with oriented blocks and explicit reversals.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{
    Block, SimulatedCommandStation, StationCommand,
    passing_loop::{PointPosition, RouteLock, RouteRequest},
    route_locking, validate_schema_version, verify_replay,
};

mod topology;

use topology::{Layout, PlannedRoute};

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockEnd {
    A,
    B,
}

impl BlockEnd {
    fn opposite(self) -> Self {
        match self {
            Self::A => Self::B,
            Self::B => Self::A,
        }
    }

    fn distance_to_position(self, length_mm: u32, distance_mm: u32) -> u32 {
        match self {
            Self::A => length_mm - distance_mm,
            Self::B => distance_mm,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Forward,
    Reverse,
}

impl Direction {
    fn opposite(self) -> Self {
        match self {
            Self::Forward => Self::Reverse,
            Self::Reverse => Self::Forward,
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ShuntingScenario {
    pub schema_version: u32,
    pub shunting: ShuntingTrack,
    pub locomotives: Vec<ShuntingLocomotive>,
    pub events: Vec<ShuntingEvent>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ShuntingTrack {
    pub blocks: Vec<Block>,
    pub points: Vec<ShuntingPoint>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub joins: Vec<ShuntingJoin>,
    pub routes: Vec<ShuntingRoute>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TrackEndpoint {
    pub block: String,
    pub end: BlockEnd,
}

/// A fixed, bidirectional connection between two block ends.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ShuntingJoin {
    pub ends: [TrackEndpoint; 2],
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ShuntingPoint {
    pub id: String,
    pub approach: TrackEndpoint,
    pub normal: TrackEndpoint,
    pub reverse: TrackEndpoint,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ShuntingRoute {
    pub id: String,
    pub blocks: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ShuntingLocomotive {
    pub id: String,
    pub start_block: String,
    pub start_facing: BlockEnd,
    pub length_mm: u32,
    pub cruise_speed_mm_per_tick: u32,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ShuntingEvent {
    ReserveRoutes { requests: Vec<RouteRequest> },
    Reverse { locomotive: String },
    Tick {},
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ShuntingReport {
    pub scenario: ShuntingScenario,
    pub initial: ShuntingState,
    pub steps: Vec<ShuntingStep>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ShuntingStep {
    pub sequence: usize,
    pub decisions: Vec<ShuntingDecision>,
    pub commands: Vec<ShuntingCommand>,
    pub acknowledgements: Vec<ShuntingCommand>,
    pub state: ShuntingState,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ShuntingDecision {
    pub locomotive: String,
    pub route: Option<String>,
    pub result: ShuntingResult,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ShuntingResult {
    Granted,
    Reversed,
    UnknownLocomotive,
    UnknownRoute,
    LocomotiveBusy,
    WrongOrigin,
    WrongDirection,
    DestinationTooShort,
    RouteConflict,
    BlockOccupied,
    DetectorHeld,
    RecoveryRequired,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ShuntingCommand {
    SetSpeed {
        locomotive: String,
        speed_mm_per_tick: u32,
    },
    SetDirection {
        locomotive: String,
        direction: Direction,
    },
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ShuntingState {
    pub tick: u64,
    pub locomotives: Vec<ShuntingObservation>,
    pub occupancy: BTreeMap<String, Option<String>>,
    pub locks: BTreeMap<String, RouteLock>,
    pub points: BTreeMap<String, PointPosition>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ShuntingObservation {
    pub id: String,
    pub block: String,
    pub position_mm: u32,
    pub speed_mm_per_tick: u32,
    pub active_route: Option<String>,
    pub direction: Direction,
    pub facing: BlockEnd,
}

pub fn simulate_shunting(scenario: ShuntingScenario) -> Result<ShuntingReport, String> {
    validate_schema_version(scenario.schema_version)?;
    let layout = Layout::new(&scenario.shunting)?;
    let mut simulation = Simulation::new(&layout, &scenario.shunting, &scenario.locomotives)?;
    let initial = simulation.state();
    let steps = scenario
        .events
        .iter()
        .enumerate()
        .map(|(index, event)| simulation.apply(index + 1, event))
        .collect();
    Ok(ShuntingReport {
        scenario,
        initial,
        steps,
    })
}

pub(crate) fn with_simulation<T>(
    track: &ShuntingTrack,
    locomotives: &[ShuntingLocomotive],
    run: impl FnOnce(Simulation<'_>) -> T,
) -> Result<T, String> {
    let layout = Layout::new(track)?;
    Ok(run(Simulation::new(&layout, track, locomotives)?))
}

pub fn replay_shunting(recorded: &ShuntingReport) -> Result<ShuntingReport, String> {
    let reproduced = simulate_shunting(recorded.scenario.clone())?;
    verify_replay(
        &recorded.initial,
        &recorded.steps,
        &reproduced.initial,
        &reproduced.steps,
    )?;
    Ok(reproduced)
}

struct ActiveMovement<'a> {
    route: &'a PlannedRoute<'a>,
    station: SimulatedCommandStation,
}

struct Train<'a> {
    config: &'a ShuntingLocomotive,
    block: &'a Block,
    position_mm: u32,
    speed_mm_per_tick: u32,
    direction: Direction,
    facing: BlockEnd,
    movement: Option<ActiveMovement<'a>>,
}

impl<'a> Train<'a> {
    fn new(config: &'a ShuntingLocomotive, block: &'a Block) -> Self {
        Self {
            config,
            block,
            position_mm: config
                .start_facing
                .distance_to_position(block.length_mm, block.length_mm),
            speed_mm_per_tick: 0,
            direction: Direction::Forward,
            facing: config.start_facing,
            movement: None,
        }
    }

    fn occupies(&self, block: &str) -> bool {
        let Some(movement) = &self.movement else {
            return self.block.id == block;
        };
        let head = movement.station.position_mm;
        let tail = head - u64::from(self.config.length_mm);
        movement.route.segments.iter().any(|segment| {
            segment.block.id == block && head > segment.start_mm && tail <= segment.end_mm
        })
    }

    fn observe(&self) -> ShuntingObservation {
        ShuntingObservation {
            id: self.config.id.clone(),
            block: self.block.id.clone(),
            position_mm: self.position_mm,
            speed_mm_per_tick: self.speed_mm_per_tick,
            active_route: self
                .movement
                .as_ref()
                .map(|movement| movement.route.id.to_owned()),
            direction: self.direction,
            facing: self.facing,
        }
    }

    fn start_route(&mut self, route: &'a PlannedRoute<'a>) -> (ShuntingCommand, ShuntingCommand) {
        // Measuring towards the first block's exit is the inverse of
        // expressing a distance as a coordinate measured from end A.
        let distance = self
            .facing
            .distance_to_position(self.block.length_mm, self.position_mm);
        let mut station = SimulatedCommandStation {
            position_mm: u64::from(distance),
            ..SimulatedCommandStation::default()
        };
        let effects = set_station_speed(
            &mut station,
            &self.config.id,
            self.config.cruise_speed_mm_per_tick,
        );
        self.movement = Some(ActiveMovement { route, station });
        effects
    }

    fn advance(&mut self) -> Option<&'a PlannedRoute<'a>> {
        let movement = self.movement.as_mut()?;
        let route = movement.route;
        movement.station.tick_bounded(route.length_mm());
        let head = movement.station.position_mm;
        let segment = route.locate_head(head);
        let distance = u32::try_from(head - segment.start_mm).expect("position within route block");
        self.block = segment.block;
        self.position_mm = segment
            .facing
            .distance_to_position(segment.block.length_mm, distance);
        self.facing = segment.facing;
        self.speed_mm_per_tick = movement.station.drive_speed_mm_per_tick;

        let tail = head - u64::from(self.config.length_mm);
        if head == route.length_mm() && self.speed_mm_per_tick == 0 && tail > segment.start_mm {
            self.movement = None;
            Some(route)
        } else {
            None
        }
    }

    fn reverse(&mut self) -> Result<ShuntingCommand, ShuntingResult> {
        if self.movement.is_some() || self.speed_mm_per_tick != 0 {
            return Err(ShuntingResult::LocomotiveBusy);
        }
        self.position_mm = match self.facing {
            BlockEnd::A => self.position_mm + self.config.length_mm,
            BlockEnd::B => self.position_mm - self.config.length_mm,
        };
        self.facing = self.facing.opposite();
        self.direction = self.direction.opposite();
        Ok(ShuntingCommand::SetDirection {
            locomotive: self.config.id.clone(),
            direction: self.direction,
        })
    }
}

fn set_station_speed(
    station: &mut SimulatedCommandStation,
    locomotive: &str,
    speed_mm_per_tick: u32,
) -> (ShuntingCommand, ShuntingCommand) {
    let command = StationCommand {
        locomotive: locomotive.to_owned(),
        speed_mm_per_tick,
    };
    let acknowledgement = station.set_speed(&command);
    (
        ShuntingCommand::SetSpeed {
            locomotive: command.locomotive,
            speed_mm_per_tick: command.speed_mm_per_tick,
        },
        ShuntingCommand::SetSpeed {
            locomotive: acknowledgement.locomotive,
            speed_mm_per_tick: acknowledgement.speed_mm_per_tick,
        },
    )
}

pub(crate) struct ControlObservation {
    pub observation: ShuntingObservation,
    pub route_locked: bool,
    pub speed_limit_mm_per_tick: Option<u32>,
    pub requested_speed_mm_per_tick: u32,
    pub position_reconciled: bool,
}

pub(crate) struct Simulation<'a> {
    layout: &'a Layout<'a>,
    trains: Vec<Train<'a>>,
    locks: BTreeMap<String, RouteLock>,
    points: BTreeMap<String, PointPosition>,
    tick: u64,
}

impl<'a> Simulation<'a> {
    fn new(
        layout: &'a Layout<'a>,
        track: &ShuntingTrack,
        locomotives: &'a [ShuntingLocomotive],
    ) -> Result<Self, String> {
        if locomotives.is_empty() {
            return Err("shunting requires at least one locomotive".to_owned());
        }
        let mut locomotive_ids = BTreeSet::new();
        let mut start_blocks = BTreeSet::new();
        let mut trains = Vec::with_capacity(locomotives.len());
        for config in locomotives {
            if config.id.trim().is_empty() || !locomotive_ids.insert(config.id.as_str()) {
                return Err(format!("blank or duplicate locomotive ID: {:?}", config.id));
            }
            let block = *layout
                .blocks
                .get(config.start_block.as_str())
                .ok_or_else(|| format!("locomotive {} has an unknown start block", config.id))?;
            if !start_blocks.insert(config.start_block.as_str()) {
                return Err("locomotives must start in distinct blocks".to_owned());
            }
            if config.length_mm == 0 || config.cruise_speed_mm_per_tick == 0 {
                return Err(format!(
                    "locomotive {} needs a positive length and cruise speed",
                    config.id
                ));
            }
            if config.length_mm >= block.length_mm {
                return Err(format!(
                    "locomotive {} must be shorter than start block {}",
                    config.id, block.id
                ));
            }
            if let Some(block) = layout
                .blocks
                .values()
                .find(|block| config.cruise_speed_mm_per_tick > block.speed_limit_mm_per_tick)
            {
                return Err(format!(
                    "locomotive {} cruise speed exceeds the limit for block {}",
                    config.id, block.id
                ));
            }
            trains.push(Train::new(config, block));
        }
        Ok(Self {
            layout,
            trains,
            locks: BTreeMap::new(),
            points: track
                .points
                .iter()
                .map(|point| (point.id.clone(), PointPosition::Normal))
                .collect(),
            tick: 0,
        })
    }

    pub(crate) fn apply(&mut self, sequence: usize, event: &ShuntingEvent) -> ShuntingStep {
        let mut decisions = Vec::new();
        let mut commands = Vec::new();
        let mut acknowledgements = Vec::new();
        match event {
            ShuntingEvent::ReserveRoutes { requests } => {
                for request in requests {
                    let result = match self.reserve(request) {
                        Ok((command, acknowledgement)) => {
                            commands.push(command);
                            acknowledgements.push(acknowledgement);
                            ShuntingResult::Granted
                        }
                        Err(result) => result,
                    };
                    decisions.push(ShuntingDecision {
                        locomotive: request.locomotive.clone(),
                        route: Some(request.route.clone()),
                        result,
                    });
                }
            }
            ShuntingEvent::Reverse { locomotive } => {
                let result = self
                    .train_index(locomotive)
                    .and_then(|index| self.trains[index].reverse());
                let result = match result {
                    Ok(command) => {
                        acknowledgements.push(command.clone());
                        commands.push(command);
                        ShuntingResult::Reversed
                    }
                    Err(result) => result,
                };
                decisions.push(ShuntingDecision {
                    locomotive: locomotive.clone(),
                    route: None,
                    result,
                });
            }
            ShuntingEvent::Tick {} => self.advance_tick(),
        }
        ShuntingStep {
            sequence,
            decisions,
            commands,
            acknowledgements,
            state: self.state(),
        }
    }

    pub(crate) fn advance_tick(&mut self) {
        self.tick += 1;
        for train in &mut self.trains {
            if let Some(route) = train.advance() {
                route_locking::release(&mut self.locks, &route.resources);
            }
        }
    }

    fn train_index(&self, locomotive: &str) -> Result<usize, ShuntingResult> {
        self.trains
            .iter()
            .position(|train| train.config.id == locomotive)
            .ok_or(ShuntingResult::UnknownLocomotive)
    }

    pub(crate) fn cruise_speed(&self, locomotive: &str) -> Option<u32> {
        self.train_index(locomotive)
            .ok()
            .map(|index| self.trains[index].config.cruise_speed_mm_per_tick)
    }

    pub(crate) fn block_is_clear(&self, block: &str) -> Option<bool> {
        self.layout
            .blocks
            .contains_key(block)
            .then(|| self.occupant(block).is_none())
    }

    pub(crate) fn block_lock_owner(&self, block: &str) -> Option<&str> {
        self.locks
            .get(&format!("block:{block}"))
            .map(|lock| lock.locomotive.as_str())
    }

    pub(crate) fn route_uses_block(&self, route: &str, block: &str) -> bool {
        self.layout.routes.get(route).is_some_and(|route| {
            route
                .segments
                .iter()
                .any(|segment| segment.block.id == block)
        })
    }

    pub(crate) fn control_observation(&self, locomotive: &str) -> Option<ControlObservation> {
        let train = &self.trains[self.train_index(locomotive).ok()?];
        let movement = train.movement.as_ref();
        let route = movement.map(|movement| movement.route);
        let position_reconciled = if let Some(movement) = movement {
            let head = movement.station.position_mm;
            let segment = movement.route.locate_head(head);
            let distance_mm =
                u32::try_from(head - segment.start_mm).expect("position within route block");
            train.block.id == segment.block.id
                && train.facing == segment.facing
                && train.position_mm
                    == segment
                        .facing
                        .distance_to_position(segment.block.length_mm, distance_mm)
        } else {
            train.position_mm <= train.block.length_mm
                && train
                    .facing
                    .distance_to_position(train.block.length_mm, train.position_mm)
                    >= train.config.length_mm
        };
        Some(ControlObservation {
            observation: train.observe(),
            route_locked: route.is_some_and(|route| {
                route.resources.iter().all(|resource| {
                    self.locks
                        .get(resource)
                        .is_some_and(|lock| lock.locomotive == locomotive && lock.route == route.id)
                }) && route
                    .point_positions
                    .iter()
                    .all(|(point, position)| self.points.get(*point) == Some(position))
            }),
            speed_limit_mm_per_tick: route.and_then(|route| {
                route
                    .segments
                    .iter()
                    .map(|segment| segment.block.speed_limit_mm_per_tick)
                    .min()
            }),
            requested_speed_mm_per_tick: movement
                .map_or(0, |movement| movement.station.drive_speed_mm_per_tick),
            position_reconciled,
        })
    }

    pub(crate) fn set_handover_speed(
        &mut self,
        locomotive: &str,
        speed_mm_per_tick: u32,
    ) -> Option<(ShuntingCommand, ShuntingCommand)> {
        let index = self.train_index(locomotive).ok()?;
        let movement = self.trains[index].movement.as_mut()?;
        Some(set_station_speed(
            &mut movement.station,
            locomotive,
            speed_mm_per_tick,
        ))
    }

    pub(crate) fn reserve(
        &mut self,
        request: &RouteRequest,
    ) -> Result<(ShuntingCommand, ShuntingCommand), ShuntingResult> {
        let index = self.train_index(&request.locomotive)?;
        let route = self
            .layout
            .routes
            .get(request.route.as_str())
            .ok_or(ShuntingResult::UnknownRoute)?;
        let train = &self.trains[index];
        let origin = &route.segments[0];
        if train.movement.is_some() {
            return Err(ShuntingResult::LocomotiveBusy);
        }
        if train.block.id != origin.block.id {
            return Err(ShuntingResult::WrongOrigin);
        }
        if train.facing != origin.facing {
            return Err(ShuntingResult::WrongDirection);
        }
        let destination = route.segments.last().expect("validated route");
        if train.config.length_mm >= destination.block.length_mm {
            return Err(ShuntingResult::DestinationTooShort);
        }
        if route_locking::conflicts(&self.locks, &route.resources) {
            return Err(ShuntingResult::RouteConflict);
        }
        if route.segments[1..]
            .iter()
            .any(|section| self.occupant(&section.block.id).is_some())
        {
            return Err(ShuntingResult::BlockOccupied);
        }

        route_locking::acquire(
            &mut self.locks,
            &route.resources,
            &request.locomotive,
            route.id,
        );
        for (point, position) in &route.point_positions {
            self.points.insert((*point).to_owned(), *position);
        }
        Ok(self.trains[index].start_route(route))
    }

    fn occupant(&self, block: &str) -> Option<&str> {
        self.trains
            .iter()
            .find(|train| train.occupies(block))
            .map(|train| train.config.id.as_str())
    }

    pub(crate) fn state(&self) -> ShuntingState {
        ShuntingState {
            tick: self.tick,
            locomotives: self.trains.iter().map(Train::observe).collect(),
            occupancy: self
                .layout
                .blocks
                .keys()
                .map(|&block| (block.to_owned(), self.occupant(block).map(str::to_owned)))
                .collect(),
            locks: self.locks.clone(),
            points: self.points.clone(),
        }
    }
}
