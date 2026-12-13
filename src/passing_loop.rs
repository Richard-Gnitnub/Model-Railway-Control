//! B02 route reservations and two-locomotive simulation.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{
    Block, SimulatedCommandStation, StationAcknowledgement, StationCommand,
    validate_schema_version, verify_replay,
};

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PassingLoopScenario {
    pub schema_version: u32,
    pub passing_loop: PassingLoopTrack,
    pub locomotives: Vec<PassingLoopLocomotive>,
    pub events: Vec<PassingLoopEvent>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PassingLoopTrack {
    pub blocks: Vec<Block>,
    pub points: Vec<PassingLoopPoint>,
    pub routes: Vec<PassingLoopRoute>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PassingLoopPoint {
    pub id: String,
    pub approach: String,
    pub normal: String,
    pub reverse: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PassingLoopRoute {
    pub id: String,
    pub from: String,
    pub to: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PassingLoopLocomotive {
    pub id: String,
    pub start_block: String,
    pub length_mm: u32,
    pub cruise_speed_mm_per_tick: u32,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum PassingLoopEvent {
    ReserveRoutes { requests: Vec<RouteRequest> },
    Tick {},
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RouteRequest {
    pub locomotive: String,
    pub route: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PassingLoopReport {
    pub scenario: PassingLoopScenario,
    pub initial: PassingLoopState,
    pub steps: Vec<PassingLoopStep>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PassingLoopStep {
    pub sequence: usize,
    pub decisions: Vec<RouteDecision>,
    pub commands: Vec<StationCommand>,
    pub acknowledgements: Vec<StationAcknowledgement>,
    pub state: PassingLoopState,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RouteDecision {
    pub locomotive: String,
    pub route: String,
    pub result: RouteResult,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteResult {
    Granted,
    UnknownLocomotive,
    UnknownRoute,
    LocomotiveBusy,
    WrongOrigin,
    RouteConflict,
    DestinationOccupied,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PassingLoopState {
    pub tick: u64,
    pub locomotives: Vec<PassingLoopTrainState>,
    pub occupancy: BTreeMap<String, Option<String>>,
    pub locks: BTreeMap<String, RouteLock>,
    pub points: BTreeMap<String, PointPosition>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PassingLoopTrainState {
    pub id: String,
    pub block: String,
    pub position_mm: u32,
    pub speed_mm_per_tick: u32,
    pub active_route: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RouteLock {
    pub locomotive: String,
    pub route: String,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PointPosition {
    Normal,
    Reverse,
}

pub fn simulate_passing_loop(scenario: PassingLoopScenario) -> Result<PassingLoopReport, String> {
    validate_schema_version(scenario.schema_version)?;
    let layout = Layout::new(&scenario.passing_loop)?;
    let mut simulation = Simulation::new(&layout, &scenario.locomotives)?;
    let initial = simulation.state();
    let steps = scenario
        .events
        .iter()
        .enumerate()
        .map(|(index, event)| simulation.apply(index + 1, event))
        .collect();

    Ok(PassingLoopReport {
        scenario,
        initial,
        steps,
    })
}

pub fn replay_passing_loop(recorded: &PassingLoopReport) -> Result<PassingLoopReport, String> {
    let reproduced = simulate_passing_loop(recorded.scenario.clone())?;
    verify_replay(
        &recorded.initial,
        &recorded.steps,
        &reproduced.initial,
        &reproduced.steps,
    )?;
    Ok(reproduced)
}

struct Layout<'a> {
    blocks: BTreeMap<&'a str, &'a Block>,
    points: &'a [PassingLoopPoint],
    routes: BTreeMap<&'a str, PlannedRoute<'a>>,
}

struct PlannedRoute<'a> {
    id: &'a str,
    origin: &'a Block,
    destination: &'a Block,
    point: &'a str,
    position: PointPosition,
    resources: [String; 3],
}

impl<'a> Layout<'a> {
    fn new(track: &'a PassingLoopTrack) -> Result<Self, String> {
        let mut blocks = BTreeMap::new();
        for block in &track.blocks {
            if block.id.trim().is_empty() || blocks.insert(block.id.as_str(), block).is_some() {
                return Err(format!("blank or duplicate block ID: {:?}", block.id));
            }
            if block.length_mm == 0 || block.speed_limit_mm_per_tick == 0 {
                return Err(format!(
                    "block {} needs a positive length and speed limit",
                    block.id
                ));
            }
        }

        let mut point_ids = BTreeSet::new();
        for point in &track.points {
            if point.id.trim().is_empty() || !point_ids.insert(point.id.as_str()) {
                return Err(format!("blank or duplicate point ID: {:?}", point.id));
            }
            let ends = [
                point.approach.as_str(),
                point.normal.as_str(),
                point.reverse.as_str(),
            ];
            if ends.into_iter().collect::<BTreeSet<_>>().len() != ends.len()
                || ends.iter().any(|end| !blocks.contains_key(end))
            {
                return Err(format!(
                    "point {} must connect three distinct known blocks",
                    point.id
                ));
            }
        }

        let mut routes = BTreeMap::new();
        for route in &track.routes {
            if route.id.trim().is_empty() || routes.contains_key(route.id.as_str()) {
                return Err(format!("blank or duplicate route ID: {:?}", route.id));
            }
            let origin = *blocks
                .get(route.from.as_str())
                .ok_or_else(|| format!("route {} has an unknown origin", route.id))?;
            let destination = *blocks
                .get(route.to.as_str())
                .ok_or_else(|| format!("route {} has an unknown destination", route.id))?;
            let mut connections = track.points.iter().filter_map(|point| {
                point
                    .position_for(&route.from, &route.to)
                    .map(|position| (point, position))
            });
            let connection_error =
                || format!("route {} must match exactly one point connection", route.id);
            let (point, position) = connections.next().ok_or_else(connection_error)?;
            if connections.next().is_some() {
                return Err(connection_error());
            }
            routes.insert(
                route.id.as_str(),
                PlannedRoute {
                    id: &route.id,
                    origin,
                    destination,
                    point: &point.id,
                    position,
                    resources: [
                        format!("block:{}", origin.id),
                        format!("block:{}", destination.id),
                        format!("point:{}", point.id),
                    ],
                },
            );
        }
        if routes.is_empty() {
            return Err("passing loop must contain at least one route".to_owned());
        }

        Ok(Self {
            blocks,
            points: &track.points,
            routes,
        })
    }
}

impl PassingLoopPoint {
    fn position_for(&self, origin: &str, destination: &str) -> Option<PointPosition> {
        let branch = if origin == self.approach {
            destination
        } else if destination == self.approach {
            origin
        } else {
            return None;
        };
        if branch == self.normal {
            Some(PointPosition::Normal)
        } else if branch == self.reverse {
            Some(PointPosition::Reverse)
        } else {
            None
        }
    }
}

struct Train<'a> {
    config: &'a PassingLoopLocomotive,
    parked_block: &'a Block,
    active: Option<&'a PlannedRoute<'a>>,
    station: SimulatedCommandStation,
}

impl Train<'_> {
    fn occupies(&self, block: &str) -> bool {
        match self.active {
            Some(route) if self.station.position_mm > 0 => {
                block == route.destination.id
                    || (block == route.origin.id
                        && self.station.position_mm <= u64::from(self.config.length_mm))
            }
            _ => block == self.parked_block.id,
        }
    }

    fn observation(&self) -> PassingLoopTrainState {
        let (block, position_mm, speed_mm_per_tick) = match self.active {
            Some(route) if self.station.position_mm > 0 => (
                route.destination,
                u32::try_from(self.station.position_mm)
                    .expect("position within the destination block"),
                self.station.drive_speed_mm_per_tick,
            ),
            _ => (self.parked_block, self.parked_block.length_mm, 0),
        };
        PassingLoopTrainState {
            id: self.config.id.clone(),
            block: block.id.clone(),
            position_mm,
            speed_mm_per_tick,
            active_route: self.active.map(|route| route.id.to_owned()),
        }
    }
}

struct Simulation<'a> {
    layout: &'a Layout<'a>,
    trains: Vec<Train<'a>>,
    locks: BTreeMap<String, RouteLock>,
    points: BTreeMap<String, PointPosition>,
    tick: u64,
}

impl<'a> Simulation<'a> {
    fn new(
        layout: &'a Layout<'a>,
        locomotives: &'a [PassingLoopLocomotive],
    ) -> Result<Self, String> {
        if locomotives.len() != 2 {
            return Err("passing loop requires exactly two locomotives".to_owned());
        }
        let mut locomotive_ids = BTreeSet::new();
        let mut start_blocks = BTreeSet::new();
        let mut trains = Vec::with_capacity(locomotives.len());
        for config in locomotives {
            if config.id.trim().is_empty() || !locomotive_ids.insert(config.id.as_str()) {
                return Err(format!("blank or duplicate locomotive ID: {:?}", config.id));
            }
            let parked_block = *layout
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
            for block in layout.blocks.values() {
                if config.length_mm >= block.length_mm {
                    return Err(format!(
                        "locomotive {} must be shorter than block {}",
                        config.id, block.id
                    ));
                }
                if config.cruise_speed_mm_per_tick > block.speed_limit_mm_per_tick {
                    return Err(format!(
                        "locomotive {} cruise speed exceeds the limit for block {}",
                        config.id, block.id
                    ));
                }
            }
            trains.push(Train {
                config,
                parked_block,
                active: None,
                station: SimulatedCommandStation::default(),
            });
        }

        Ok(Self {
            layout,
            trains,
            locks: BTreeMap::new(),
            points: layout
                .points
                .iter()
                .map(|point| (point.id.clone(), PointPosition::Normal))
                .collect(),
            tick: 0,
        })
    }

    fn apply(&mut self, sequence: usize, event: &PassingLoopEvent) -> PassingLoopStep {
        let mut decisions = Vec::new();
        let mut commands = Vec::new();
        let mut acknowledgements = Vec::new();
        match event {
            PassingLoopEvent::ReserveRoutes { requests } => {
                for request in requests {
                    let result = match self.reserve(request) {
                        Ok((command, acknowledgement)) => {
                            commands.push(command);
                            acknowledgements.push(acknowledgement);
                            RouteResult::Granted
                        }
                        Err(result) => result,
                    };
                    decisions.push(RouteDecision {
                        locomotive: request.locomotive.clone(),
                        route: request.route.clone(),
                        result,
                    });
                }
            }
            PassingLoopEvent::Tick {} => self.advance(),
        }
        PassingLoopStep {
            sequence,
            decisions,
            commands,
            acknowledgements,
            state: self.state(),
        }
    }

    fn reserve(
        &mut self,
        request: &RouteRequest,
    ) -> Result<(StationCommand, StationAcknowledgement), RouteResult> {
        let train_index = self
            .trains
            .iter()
            .position(|train| train.config.id == request.locomotive)
            .ok_or(RouteResult::UnknownLocomotive)?;
        let route = self
            .layout
            .routes
            .get(request.route.as_str())
            .ok_or(RouteResult::UnknownRoute)?;
        let train = &self.trains[train_index];
        if train.active.is_some() {
            return Err(RouteResult::LocomotiveBusy);
        }
        if train.parked_block.id != route.origin.id {
            return Err(RouteResult::WrongOrigin);
        }
        if route
            .resources
            .iter()
            .any(|key| self.locks.contains_key(key))
        {
            return Err(RouteResult::RouteConflict);
        }
        if self.occupant(&route.destination.id).is_some() {
            return Err(RouteResult::DestinationOccupied);
        }

        // All checks precede reservation, point setting and station output.
        let command = StationCommand {
            locomotive: train.config.id.clone(),
            speed_mm_per_tick: train.config.cruise_speed_mm_per_tick,
        };
        let owner = RouteLock {
            locomotive: command.locomotive.clone(),
            route: route.id.to_owned(),
        };
        for resource in &route.resources {
            self.locks.insert(resource.clone(), owner.clone());
        }
        self.points.insert(route.point.to_owned(), route.position);

        let train = &mut self.trains[train_index];
        train.active = Some(route);
        train.station = SimulatedCommandStation::default();
        let acknowledgement = train.station.set_speed(&command);
        Ok((command, acknowledgement))
    }

    fn advance(&mut self) {
        self.tick += 1;
        for train in &mut self.trains {
            let Some(route) = train.active else {
                continue;
            };
            train.station.tick(route.destination.length_mm);

            // Keep the whole route through the contained stop, even after
            // observations show that the tail has cleared the origin.
            let position = train.station.position_mm;
            if position == u64::from(route.destination.length_mm)
                && position > u64::from(train.config.length_mm)
                && train.station.drive_speed_mm_per_tick == 0
            {
                for resource in &route.resources {
                    self.locks.remove(resource);
                }
                train.parked_block = route.destination;
                train.active = None;
            }
        }
    }

    fn occupant(&self, block: &str) -> Option<String> {
        self.trains
            .iter()
            .find(|train| train.occupies(block))
            .map(|train| train.config.id.clone())
    }

    fn state(&self) -> PassingLoopState {
        PassingLoopState {
            tick: self.tick,
            locomotives: self.trains.iter().map(Train::observation).collect(),
            occupancy: self
                .layout
                .blocks
                .keys()
                .map(|&block| (block.to_owned(), self.occupant(block)))
                .collect(),
            locks: self.locks.clone(),
            points: self.points.clone(),
        }
    }
}
