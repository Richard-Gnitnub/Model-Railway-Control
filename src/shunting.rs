//! Route-locked working with oriented blocks and explicit reversals.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{
    Block, SimulatedCommandStation, StationCommand,
    passing_loop::{PointPosition, RouteLock, RouteRequest},
    route_locking, validate_schema_version, verify_replay,
};

mod approach;
mod topology;
mod traction;

pub use approach::ServiceMotion;

use topology::{Layout, PlannedRoute};
use traction::MovementSample;
pub use traction::{
    CabDriveDemand, CabForceObservation, DistributedPowerProfile, TrackGrade, TractionObservation,
    TractionProfile,
};

const WAGON_PICKUP_SPEED_MM_PER_TICK: u32 = 60;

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

/// One wagon initially coupled behind a locomotive, with a designated set-out siding.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WagonConfig {
    pub id: String,
    pub locomotive: String,
    pub length_mm: u32,
    pub set_out_block: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ShuntingLocomotive {
    pub id: String,
    pub start_block: String,
    pub start_facing: BlockEnd,
    pub length_mm: u32,
    pub cruise_speed_mm_per_tick: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub motion_profile: Option<MotionProfile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub traction_profile: Option<TractionProfile>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MotionProfile {
    pub acceleration_mm_per_tick_squared: u32,
    pub braking_mm_per_tick_squared: u32,
    pub approach: BrakingApproach,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BrakingApproach {
    pub route: String,
    pub detector_block: String,
    pub observation_window_mm: u32,
}

pub(crate) fn distance_to_stop(speed: u32, braking: u32) -> u64 {
    let speed = u64::from(speed);
    let braking = u64::from(braking);
    let ticks = speed.div_ceil(braking);
    ticks * speed - braking * ticks * ticks.saturating_sub(1) / 2
}

fn braking_speed_limit(distance: u64, maximum: u32, braking: u32) -> u32 {
    let (mut lower, mut upper) = (0, maximum);
    while lower < upper {
        let speed = lower + (upper - lower).div_ceil(2);
        if distance_to_stop(speed, braking) <= distance {
            lower = speed;
        } else {
            upper = speed - 1;
        }
    }
    lower
}

impl MotionProfile {
    // Includes the tick at the current speed before its observation can
    // trigger braking. Later ticks slow down before advancing the train.
    fn distance_to_stop(&self, speed: u32) -> u64 {
        distance_to_stop(speed, self.braking_mm_per_tick_squared)
    }

    fn safe_speed(&self, distance: u64, maximum: u32) -> u32 {
        braking_speed_limit(distance, maximum, self.braking_mm_per_tick_squared)
    }

    fn validate(&self, layout: &Layout<'_>) -> Result<(), &'static str> {
        if self.acceleration_mm_per_tick_squared == 0 || self.braking_mm_per_tick_squared == 0 {
            return Err("acceleration and braking must both be positive");
        }
        if self.approach.observation_window_mm == 0 {
            return Err("the braking observation window must be positive");
        }
        let route = layout
            .routes
            .get(self.approach.route.as_str())
            .ok_or("unknown braking approach route")?;
        // Require a segment before the window's block. This keeps the train's
        // starting position outside the protected observation window.
        let has_approach = route.segments.windows(2).skip(1).any(|pair| {
            pair[1].block.id == self.approach.detector_block
                && pair[0].block.length_mm > self.approach.observation_window_mm
        });
        if !has_approach {
            return Err(
                "the detector block needs a preceding block longer than the observation window",
            );
        }
        Ok(())
    }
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
    EmergencyStopActive,
    SignalHeld,
    PointProofHeld,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wagon: Option<WagonObservation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wagon_pickup: Option<WagonPickupObservation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub train_separation: Option<TrainSeparationObservation>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TrainSeparationObservation {
    pub locomotive: String,
    pub block: String,
    pub route: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WagonPickupObservation {
    pub locomotive: String,
    /// The coupling coordinate measured from end A of the siding.
    pub stop_mm: u32,
    pub speed_limit_mm_per_tick: u32,
    pub coupled: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WagonObservation {
    pub id: String,
    pub length_mm: u32,
    pub attached_to: Option<String>,
    pub leading: bool,
    /// The detached wagon's block and fixed coordinates, measured from end A.
    pub block: Option<String>,
    pub start_mm: Option<u32>,
    pub end_mm: Option<u32>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ShuntingObservation {
    pub id: String,
    pub block: String,
    /// Leading coordinate of the locomotive or its coupled consist, measured from end A.
    pub position_mm: u32,
    pub speed_mm_per_tick: u32,
    pub active_route: Option<String>,
    pub direction: Direction,
    pub facing: BlockEnd,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub traction: Option<TractionObservation>,
}

pub fn simulate_shunting(scenario: ShuntingScenario) -> Result<ShuntingReport, String> {
    validate_schema_version(scenario.schema_version)?;
    let layout = Layout::new(&scenario.shunting)?;
    let mut simulation = Simulation::new(&layout, &scenario.shunting, &scenario.locomotives, None)?;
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
    with_wagon_simulation(track, locomotives, None, run)
}

pub(crate) fn with_wagon_simulation<T>(
    track: &ShuntingTrack,
    locomotives: &[ShuntingLocomotive],
    wagon: Option<&WagonConfig>,
    run: impl FnOnce(Simulation<'_>) -> T,
) -> Result<T, String> {
    let layout = Layout::new(track)?;
    Ok(run(Simulation::new(&layout, track, locomotives, wagon)?))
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
    speed_limit_mm_per_tick: u32,
    pickup: Option<WagonPickup>,
    train_separated: bool,
    signal_braking: Option<u32>,
    service: Option<ServiceMotion>,
    /// Absolute braking target. Only the final berth can complete a route.
    /// A short approach always retains the movement until extension.
    service_stop_mm: Option<u64>,
    cab_drive: Option<CabDriveDemand>,
}

struct WagonPickup {
    stop_mm: u32,
    stop_progress_mm: u64,
    coupled: bool,
}

impl ActiveMovement<'_> {
    fn trailing_wagon_in_origin(
        &self,
        locomotive_length_mm: u32,
        wagon_length_mm: u32,
    ) -> Option<ParkedWagon> {
        let origin = &self.route.segments[0];
        let coupling = self
            .station
            .position_mm
            .checked_sub(u64::from(locomotive_length_mm))?;
        let tail = coupling.checked_sub(u64::from(wagon_length_mm))?;
        if tail < origin.start_mm || coupling > origin.end_mm {
            return None;
        }
        let coordinate = |progress| {
            let distance = u32::try_from(progress - origin.start_mm)
                .expect("wagon lies within its origin block");
            origin
                .facing
                .distance_to_position(origin.block.length_mm, distance)
        };
        let coupling_mm = coordinate(coupling);
        let tail_mm = coordinate(tail);
        Some(ParkedWagon {
            start_mm: coupling_mm.min(tail_mm),
            end_mm: coupling_mm.max(tail_mm),
        })
    }

    fn effective_speed_limit(&self) -> u32 {
        if self.train_separated
            || self
                .service_stop_mm
                .is_some_and(|stop| self.station.position_mm >= stop)
            || self
                .pickup
                .as_ref()
                .is_some_and(|pickup| self.station.position_mm >= pickup.stop_progress_mm)
        {
            0
        } else {
            self.speed_limit_mm_per_tick
        }
    }

    fn endpoint(&self) -> u64 {
        self.pickup
            .as_ref()
            .filter(|pickup| !pickup.coupled)
            .map_or_else(|| self.route.length_mm(), |pickup| pickup.stop_progress_mm)
    }

    fn advance_traction(
        &mut self,
        profile: &TractionProfile,
        observation: &mut TractionObservation,
        cruise_speed: u32,
        observed_speed: u32,
        protected_limit: Option<u64>,
    ) -> u32 {
        let endpoint = self.endpoint();
        let progress = self.station.position_mm;
        let segment = self.route.locate_head(progress);
        let remaining_mm = protected_limit
            .map_or(endpoint, |limit| limit.min(endpoint))
            .saturating_sub(progress);
        if self.train_separated {
            observation.sanding = false;
            self.cab_drive = None;
        }
        let sample = MovementSample {
            block: &segment.block.id,
            facing: segment.facing,
            observed_speed,
            requested_speed: if self.train_separated {
                0
            } else {
                self.station.drive_speed_mm_per_tick
            },
            cruise_speed,
            maximum_speed: self.effective_speed_limit(),
            remaining_mm,
        };
        let speed = match self.cab_drive {
            Some(demand) => profile.advance_cab(sample, observation, demand),
            None => profile.advance(sample, observation),
        };
        self.station.position_mm += u64::from(speed);
        self.station.tick += 1;
        if self.pickup.is_some() && self.station.position_mm == endpoint {
            self.station.drive_speed_mm_per_tick = 0;
        }
        speed
    }

    fn advance(
        &mut self,
        profile: Option<&MotionProfile>,
        observed_speed: u32,
        protected_limit: Option<u64>,
    ) -> u32 {
        if self.train_separated {
            // This fault harness holds both pieces at the separation coordinates.
            self.station.tick_bounded(self.station.position_mm);
            return 0;
        }
        let endpoint = self.endpoint();
        let Some(profile) = profile else {
            if let (Some(limit), Some(braking)) = (protected_limit, self.signal_braking) {
                let remaining = limit.min(endpoint).saturating_sub(self.station.position_mm);
                let mut target = self.station.drive_speed_mm_per_tick;
                if let Some(service) = self.service {
                    target = target.min(observed_speed.saturating_add(service.acceleration()));
                }
                let service_speed = target.max(observed_speed.saturating_sub(braking));
                // Late proof loss still imposes the absolute signal boundary.
                let speed = braking_speed_limit(remaining, service_speed, braking);
                self.station.position_mm += u64::from(speed);
                self.station.tick += 1;
                return speed;
            }
            self.station
                .tick_bounded(protected_limit.unwrap_or(endpoint).min(endpoint));
            return self.station.drive_speed_mm_per_tick;
        };

        // Leave room to brake to zero at the route end. By holding this
        // invariant on each tick, the next target never requires an abrupt
        // speed change or a position clamp to fit the remaining distance.
        // The station retains the commanded speed while the train stores
        // the speed actually achieved on this tick.
        let remaining = endpoint - self.station.position_mm;
        let target = profile.safe_speed(remaining, self.station.drive_speed_mm_per_tick);
        let speed = if target >= observed_speed {
            target.min(observed_speed.saturating_add(profile.acceleration_mm_per_tick_squared))
        } else {
            target.max(observed_speed.saturating_sub(profile.braking_mm_per_tick_squared))
        };
        debug_assert!(profile.distance_to_stop(speed) <= remaining);
        // A red boundary is a hard movement limit, including a fault
        // reported after the normal braking point. Timely stops use the
        // configured braking profile without this last-resort restriction.
        let speed = protected_limit.map_or(speed, |limit| {
            profile.safe_speed(limit - self.station.position_mm, speed)
        });
        self.station.position_mm += u64::from(speed);
        self.station.tick += 1;
        if self.pickup.is_some() && self.station.position_mm == endpoint {
            self.station.drive_speed_mm_per_tick = 0;
        }
        speed
    }
}

struct Train<'a> {
    config: &'a ShuntingLocomotive,
    length_mm: u32,
    block: &'a Block,
    position_mm: u32,
    speed_mm_per_tick: u32,
    direction: Direction,
    facing: BlockEnd,
    movement: Option<ActiveMovement<'a>>,
    traction: Option<TractionObservation>,
}

impl<'a> Train<'a> {
    fn new(config: &'a ShuntingLocomotive, length_mm: u32, block: &'a Block) -> Self {
        Self {
            config,
            length_mm,
            block,
            position_mm: config
                .start_facing
                .distance_to_position(block.length_mm, block.length_mm),
            speed_mm_per_tick: 0,
            direction: Direction::Forward,
            facing: config.start_facing,
            movement: None,
            traction: config
                .traction_profile
                .as_ref()
                .map(|profile| profile.observation(&block.id, config.start_facing)),
        }
    }

    fn occupies(&self, block: &str) -> bool {
        let Some(movement) = &self.movement else {
            return self.block.id == block;
        };
        let head = movement.station.position_mm;
        let tail = head - u64::from(self.length_mm);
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
            traction: self.traction.clone().map(|mut observation| {
                observation.route_progress_mm = self
                    .movement
                    .as_ref()
                    .map(|movement| movement.station.position_mm);
                observation
            }),
        }
    }

    fn start_route(
        &mut self,
        route: &'a PlannedRoute<'a>,
        start_stopped: bool,
        pickup: Option<WagonPickup>,
    ) -> (ShuntingCommand, ShuntingCommand) {
        // Measuring towards the first block's exit is the inverse of
        // expressing a distance as a coordinate measured from end A.
        let distance = self
            .facing
            .distance_to_position(self.block.length_mm, self.position_mm);
        let mut limit = route
            .segments
            .iter()
            .map(|segment| segment.block.speed_limit_mm_per_tick)
            .min()
            .expect("a validated route has blocks");
        if let Some(profile) = &self.config.motion_profile {
            limit = limit.min(self.config.cruise_speed_mm_per_tick);
            if route.id == profile.approach.route {
                limit =
                    profile.safe_speed(u64::from(profile.approach.observation_window_mm), limit);
            }
        }
        if self.traction.is_some() {
            limit = limit.min(self.config.cruise_speed_mm_per_tick);
        }
        self.idle_traction();
        if pickup.is_some() {
            limit = limit.min(WAGON_PICKUP_SPEED_MM_PER_TICK);
        }
        let mut movement = ActiveMovement {
            route,
            station: SimulatedCommandStation {
                position_mm: u64::from(distance),
                ..SimulatedCommandStation::default()
            },
            speed_limit_mm_per_tick: limit,
            pickup,
            train_separated: false,
            signal_braking: None,
            service: None,
            service_stop_mm: None,
            cab_drive: None,
        };
        let speed = if start_stopped {
            0
        } else {
            self.config.cruise_speed_mm_per_tick.min(limit)
        };
        let effects = set_station_speed(&mut movement.station, &self.config.id, speed);
        self.movement = Some(movement);
        effects
    }

    fn advance(
        &mut self,
        release_arrivals: bool,
        entrance: Option<u64>,
        held_block: Option<&str>,
    ) -> Option<&'a PlannedRoute<'a>> {
        let Some(movement) = self.movement.as_mut() else {
            self.idle_traction();
            return None;
        };
        let route = movement.route;
        // A detector hold protects its entrance even on an unsignalled
        // route. A failure behind the head still prevents route release.
        let held = held_block.and_then(|block| {
            route
                .segments
                .iter()
                .find(|segment| segment.block.id == block)
        });
        let head = movement.station.position_mm;
        let detector = held
            .map(|segment| segment.start_mm)
            .filter(|mm| *mm >= head);
        let protected_limit = entrance
            .into_iter()
            .chain(detector)
            .map(|mm| mm.saturating_sub(1).max(head))
            .chain(movement.service_stop_mm)
            .min();
        self.speed_mm_per_tick = match (&self.config.traction_profile, &mut self.traction) {
            (Some(profile), Some(observation)) => movement.advance_traction(
                profile,
                observation,
                self.config.cruise_speed_mm_per_tick,
                self.speed_mm_per_tick,
                protected_limit,
            ),
            _ => movement.advance(
                self.config.motion_profile.as_ref(),
                self.speed_mm_per_tick,
                protected_limit,
            ),
        };
        let head = movement.station.position_mm;
        if movement.service_stop_mm == Some(head) {
            movement.station.drive_speed_mm_per_tick = 0;
        }
        let segment = route.locate_head(head);
        let distance = u32::try_from(head - segment.start_mm).expect("position within route block");
        self.block = segment.block;
        self.position_mm = segment
            .facing
            .distance_to_position(segment.block.length_mm, distance);
        self.facing = segment.facing;
        let tail = head - u64::from(self.length_mm);
        if release_arrivals
            && held.is_none()
            && !movement.train_separated
            && movement.pickup.is_none()
            && head == movement.berth_mm()
            && self.speed_mm_per_tick == 0
            && tail > segment.start_mm
        {
            self.movement = None;
            if let Some(observation) = &mut self.traction {
                observation.sanding = false;
                observation.cab_force = None;
            }
            Some(route)
        } else {
            None
        }
    }

    fn idle_traction(&mut self) {
        if let (Some(profile), Some(observation)) =
            (&self.config.traction_profile, &mut self.traction)
        {
            observation.rest(
                &self.block.id,
                profile.signed_grade(&self.block.id, self.facing),
            );
        }
    }

    fn reverse(&mut self) -> Result<ShuntingCommand, ShuntingResult> {
        if self.movement.is_some() || self.speed_mm_per_tick != 0 {
            return Err(ShuntingResult::LocomotiveBusy);
        }
        Ok(self.reverse_facing())
    }

    fn reverse_facing(&mut self) -> ShuntingCommand {
        self.position_mm = match self.facing {
            BlockEnd::A => self.position_mm + self.length_mm,
            BlockEnd::B => self.position_mm - self.length_mm,
        };
        self.facing = self.facing.opposite();
        self.direction = self.direction.opposite();
        self.idle_traction();
        ShuntingCommand::SetDirection {
            locomotive: self.config.id.clone(),
            direction: self.direction,
        }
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

pub(crate) struct SignalApproach {
    /// Absolute route limit if proof is lost on this tick.
    pub stop_mm: u64,
    pub passed_post: bool,
}

pub(crate) struct ControlObservation {
    pub observation: ShuntingObservation,
    pub route_locked: bool,
    pub speed_limit_mm_per_tick: Option<u32>,
    pub profiled_motion: bool,
    pub restricted_pickup: bool,
    pub train_separated: bool,
    pub requested_speed_mm_per_tick: u32,
    pub position_reconciled: bool,
}

struct Wagon<'a> {
    config: &'a WagonConfig,
    buffer_end: BlockEnd,
    parked: Option<ParkedWagon>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ParkedWagon {
    start_mm: u32,
    end_mm: u32,
}

impl<'a> Wagon<'a> {
    fn new(
        config: &'a WagonConfig,
        track: &ShuntingTrack,
        locomotives: &[ShuntingLocomotive],
    ) -> Result<Self, String> {
        if config.id.trim().is_empty() || locomotives.iter().any(|loco| loco.id == config.id) {
            return Err(format!("blank or duplicate wagon ID: {:?}", config.id));
        }
        if config.length_mm == 0 {
            return Err(format!("wagon {} needs a positive length", config.id));
        }
        if !locomotives.iter().any(|loco| loco.id == config.locomotive) {
            return Err(format!(
                "wagon {} refers to an unknown locomotive",
                config.id
            ));
        }

        let mut siding_ends = track
            .points
            .iter()
            .flat_map(|point| [&point.approach, &point.normal, &point.reverse])
            .chain(track.joins.iter().flat_map(|join| &join.ends))
            .filter(|endpoint| endpoint.block == config.set_out_block);
        let connected = siding_ends
            .next()
            .filter(|_| siding_ends.next().is_none())
            .ok_or_else(|| {
                format!(
                    "wagon {} needs a set-out siding with a buffer end",
                    config.id
                )
            })?;
        Ok(Self {
            config,
            buffer_end: connected.end.opposite(),
            parked: None,
        })
    }

    fn observe(&self, trains: &[Train<'_>]) -> WagonObservation {
        let attached_to = self
            .parked
            .is_none()
            .then(|| self.config.locomotive.clone());
        WagonObservation {
            id: self.config.id.clone(),
            length_mm: self.config.length_mm,
            leading: self.parked.is_none()
                && trains.iter().any(|train| {
                    train.config.id == self.config.locomotive
                        && train.direction == Direction::Reverse
                }),
            attached_to,
            block: self.parked.map(|_| self.config.set_out_block.clone()),
            start_mm: self.parked.map(|parked| parked.start_mm),
            end_mm: self.parked.map(|parked| parked.end_mm),
        }
    }

    fn parks_in(&self, block: &str) -> bool {
        self.parked.is_some() && self.config.set_out_block == block
    }

    fn can_depart_from_parked_wagon(&self, train: &Train<'_>) -> bool {
        let Some(parked) = self.parked else {
            return true;
        };
        if train.block.id != self.config.set_out_block {
            return true;
        }
        if train.config.id != self.config.locomotive {
            return false;
        }
        // Coordinates may touch at the coupling boundary. The train's rear must already be beyond
        // the entire wagon in the selected direction so the train moves away from it.
        match train.facing {
            BlockEnd::A => train
                .position_mm
                .checked_add(train.length_mm)
                .is_some_and(|tail| tail <= parked.start_mm),
            BlockEnd::B => train
                .position_mm
                .checked_sub(train.length_mm)
                .is_some_and(|tail| tail >= parked.end_mm),
        }
    }
}

pub(crate) struct Simulation<'a> {
    layout: &'a Layout<'a>,
    trains: Vec<Train<'a>>,
    wagon: Option<Wagon<'a>>,
    locks: BTreeMap<String, RouteLock>,
    points: BTreeMap<String, PointPosition>,
    tick: u64,
}

impl<'a> Simulation<'a> {
    fn new(
        layout: &'a Layout<'a>,
        track: &ShuntingTrack,
        locomotives: &'a [ShuntingLocomotive],
        wagon: Option<&'a WagonConfig>,
    ) -> Result<Self, String> {
        if locomotives.is_empty() {
            return Err("shunting requires at least one locomotive".to_owned());
        }
        let wagon = wagon
            .map(|config| Wagon::new(config, track, locomotives))
            .transpose()?;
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
            let attached_wagon = wagon
                .as_ref()
                .filter(|wagon| wagon.config.locomotive == config.id);
            let wagon_length_mm = attached_wagon.map_or(0, |wagon| wagon.config.length_mm);
            let length_mm = config
                .length_mm
                .checked_add(wagon_length_mm)
                .ok_or_else(|| format!("consist {} exceeds the maximum length", config.id))?;
            if length_mm >= block.length_mm {
                let stock = if attached_wagon.is_some() {
                    "consist"
                } else {
                    "locomotive"
                };
                return Err(format!(
                    "{stock} {} must be shorter than start block {}",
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
            if let Some(profile) = &config.motion_profile {
                if config.traction_profile.is_some() {
                    return Err(format!(
                        "locomotive {} must choose either a motion profile or a traction profile",
                        config.id
                    ));
                }
                profile
                    .validate(layout)
                    .map_err(|error| format!("locomotive {} motion profile: {error}", config.id))?;
            }
            if let Some(profile) = &config.traction_profile {
                profile.validate(layout).map_err(|error| {
                    format!("locomotive {} traction profile: {error}", config.id)
                })?;
            }
            trains.push(Train::new(config, length_mm, block));
        }
        Ok(Self {
            layout,
            trains,
            wagon,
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
        self.advance_movements(true, &[], None);
    }

    pub(crate) fn advance_tick_holding_routes(&mut self) {
        self.advance_movements(false, &[], None);
    }

    /// Retain checkpoint coordinates with the simulated station de-energised.
    /// An interrupted braking movement must still run down on subsequent ticks.
    pub(crate) fn settle_restarted_trains(&mut self, braking: Option<&str>) {
        for train in &mut self.trains {
            debug_assert!(
                train
                    .movement
                    .as_ref()
                    .is_none_or(|movement| { movement.station.drive_speed_mm_per_tick == 0 })
            );
            if braking != Some(train.config.id.as_str()) {
                train.speed_mm_per_tick = 0;
                train.idle_traction();
            }
        }
    }

    pub(crate) fn advance_movements(
        &mut self,
        release_arrivals: bool,
        barriers: &[Option<(&str, u64)>],
        held_block: Option<&str>,
    ) {
        self.tick += 1;
        for train in &mut self.trains {
            let entrance = barriers
                .iter()
                .flatten()
                .filter(|(locomotive, _)| *locomotive == train.config.id)
                .map(|(_, entrance)| *entrance)
                .min();
            if let Some(route) = train.advance(release_arrivals, entrance, held_block) {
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

    pub(crate) fn parked_wagon_is_alone(&self, block: &str) -> Option<bool> {
        self.wagon
            .as_ref()
            .filter(|wagon| wagon.parks_in(block))
            .map(|_| !self.trains.iter().any(|train| train.occupies(block)))
    }

    pub(crate) fn tick(&self) -> u64 {
        self.tick
    }

    pub(crate) fn point_position(&self, point: &str) -> Option<PointPosition> {
        self.points.get(point).copied()
    }

    pub(crate) fn route_point_requirements(&self, route: &str) -> Vec<(&str, PointPosition)> {
        self.layout.routes[route]
            .points
            .iter()
            .map(|point| (point.id, point.position))
            .collect()
    }

    pub(crate) fn restrict_signal_speed(&mut self, locomotive: &str, speed: u32, braking: u32) {
        let index = self
            .train_index(locomotive)
            .expect("a reserved train exists");
        let train = &mut self.trains[index];
        let movement = train.movement.as_mut().expect("a reserved route exists");
        movement.speed_limit_mm_per_tick = movement
            .speed_limit_mm_per_tick
            .min(train.config.cruise_speed_mm_per_tick)
            .min(speed);
        movement.signal_braking = Some(braking);
    }

    pub(crate) fn signal_speed_limit(&self, locomotive: &str) -> Option<u32> {
        self.trains[self.train_index(locomotive).ok()?]
            .movement
            .as_ref()
            .filter(|movement| movement.signal_braking.is_some())
            .map(ActiveMovement::effective_speed_limit)
    }

    pub(crate) fn restricted_pickup_is_proven(&self, locomotive: &str, block: &str) -> bool {
        let movement = self
            .train_index(locomotive)
            .ok()
            .and_then(|index| self.trains[index].movement.as_ref());
        movement.is_some_and(|movement| {
            movement
                .pickup
                .as_ref()
                .is_some_and(|pickup| !pickup.coupled)
                && movement
                    .route
                    .segments
                    .last()
                    .is_some_and(|segment| segment.block.id == block)
                && movement.speed_limit_mm_per_tick <= WAGON_PICKUP_SPEED_MM_PER_TICK
        }) && self
            .wagon
            .as_ref()
            .is_some_and(|wagon| wagon.config.locomotive == locomotive)
            && self.parked_wagon_is_alone(block) == Some(true)
    }

    pub(crate) fn route_point_position(&self, route: &str, point: &str) -> Option<PointPosition> {
        self.layout
            .routes
            .get(route)?
            .points
            .iter()
            .find_map(|entry| (entry.id == point).then_some(entry.position))
    }

    pub(crate) fn point_lock_owner(&self, point: &str) -> Option<&str> {
        self.locks
            .get(&format!("point:{point}"))
            .map(|lock| lock.locomotive.as_str())
    }

    pub(crate) fn approaching_point(&self, locomotive: &str, point: &str) -> Option<u64> {
        let movement = self.trains[self.train_index(locomotive).ok()?]
            .movement
            .as_ref()?;
        movement.route.points.iter().find_map(|entry| {
            (entry.id == point && movement.station.position_mm <= entry.entrance_mm)
                .then_some(entry.entrance_mm)
        })
    }

    pub(crate) fn route_uses_signal(&self, route: &str, approach: &str, protected: &str) -> bool {
        self.layout
            .routes
            .get(route)
            .is_some_and(|route| route.entrance_to(approach, protected).is_some())
    }

    pub(crate) fn approaching_signal(
        &self,
        locomotive: &str,
        route: &str,
        approach: &str,
        protected: &str,
    ) -> Option<u64> {
        self.signal_approach(locomotive, route, approach, protected, None)
            .map(|approach| approach.stop_mm)
    }

    pub(crate) fn signal_post(&self, route: &str, approach: &str, distance: u32) -> Option<u64> {
        let route = self.layout.routes.get(route)?;
        let segment = route.segments.iter().find(|s| s.block.id == approach)?;
        (distance > 0 && distance < segment.block.length_mm)
            .then_some(segment.start_mm + u64::from(distance))
    }

    pub(crate) fn signal_approach(
        &self,
        locomotive: &str,
        route: &str,
        approach: &str,
        protected: &str,
        post_mm: Option<u64>,
    ) -> Option<SignalApproach> {
        let movement = self.trains[self.train_index(locomotive).ok()?]
            .movement
            .as_ref()?;
        if movement.route.id != route {
            return None;
        }
        let entrance = movement.route.entrance_to(approach, protected)?;
        let head = movement.station.position_mm;
        if head > entrance {
            return None;
        }
        // As in locate_head, a train exactly at the post has yet to pass it.
        // Behind the train the signal replaces to Stop, but the protected
        // entrance remains a hard limit if proof is subsequently lost.
        let post = post_mm.unwrap_or(entrance);
        let passed_post = head > post;
        Some(SignalApproach {
            stop_mm: if passed_post { entrance } else { post },
            passed_post,
        })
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

    pub(crate) fn route_conflicts_with_separation(&self, route: &str) -> bool {
        let Some((_, held)) = self.separated_movement() else {
            return false;
        };
        self.layout.routes.get(route).is_some_and(|route| {
            route
                .resources
                .iter()
                .any(|resource| held.resources.contains(resource))
        })
    }

    fn separated_movement(&self) -> Option<(&str, &PlannedRoute<'_>)> {
        let locomotive = self.wagon.as_ref()?.config.locomotive.as_str();
        let movement = self.trains[self.train_index(locomotive).ok()?]
            .movement
            .as_ref()?;
        movement
            .train_separated
            .then_some((locomotive, movement.route))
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
                    >= train.length_mm
        };
        Some(ControlObservation {
            observation: train.observe(),
            route_locked: route.is_some_and(|route| self.route_is_locked(route, locomotive)),
            speed_limit_mm_per_tick: movement.map(ActiveMovement::effective_speed_limit),
            profiled_motion: train.config.motion_profile.is_some() || train.traction.is_some(),
            restricted_pickup: movement.is_some_and(|movement| movement.pickup.is_some()),
            train_separated: movement.is_some_and(|movement| movement.train_separated),
            requested_speed_mm_per_tick: movement
                .map_or(0, |movement| movement.station.drive_speed_mm_per_tick),
            position_reconciled,
        })
    }

    fn route_is_locked(&self, route: &PlannedRoute<'_>, locomotive: &str) -> bool {
        route.resources.iter().all(|resource| {
            self.locks
                .get(resource)
                .is_some_and(|lock| lock.locomotive == locomotive && lock.route == route.id)
        }) && route
            .points
            .iter()
            .all(|point| self.points.get(point.id) == Some(&point.position))
    }

    pub(crate) fn set_handover_speed(
        &mut self,
        locomotive: &str,
        speed_mm_per_tick: u32,
    ) -> Option<(ShuntingCommand, ShuntingCommand)> {
        let index = self.train_index(locomotive).ok()?;
        let train = &mut self.trains[index];
        let movement = train.movement.as_mut()?;
        let restricted = movement.pickup.is_some()
            || movement.train_separated
            || train.traction.is_some()
            || movement.service_stop_mm.is_some();
        if restricted && speed_mm_per_tick > movement.effective_speed_limit() {
            return None;
        }
        Some(set_station_speed(
            &mut movement.station,
            locomotive,
            speed_mm_per_tick,
        ))
    }

    pub(crate) fn set_sand(&mut self, locomotive: &str, enabled: bool) -> bool {
        let Ok(index) = self.train_index(locomotive) else {
            return false;
        };
        let train = &mut self.trains[index];
        let Some(observation) = &mut train.traction else {
            return false;
        };
        if !observation.sanding_supported
            || !train
                .movement
                .as_ref()
                .is_some_and(|movement| !movement.train_separated || !enabled)
        {
            return false;
        }
        observation.sanding = enabled;
        true
    }

    pub(crate) fn cab_profiled(&self, locomotive: &str) -> bool {
        self.train_index(locomotive)
            .is_ok_and(|index| self.trains[index].traction.is_some())
    }

    pub(crate) fn cab_drive_engaged(&self, locomotive: &str) -> bool {
        self.train_index(locomotive).is_ok_and(|index| {
            self.trains[index]
                .movement
                .as_ref()
                .is_some_and(|movement| movement.cab_drive.is_some())
        })
    }

    pub(crate) fn cab_accepts_drive(&self, locomotive: &str, demand: CabDriveDemand) -> bool {
        self.train_index(locomotive).is_ok_and(|index| {
            let train = &self.trains[index];
            train
                .movement
                .as_ref()
                .is_some_and(|movement| !movement.train_separated)
                && train
                    .config
                    .traction_profile
                    .as_ref()
                    .is_some_and(|profile| demand.is_valid_for(profile.distributed_power.is_some()))
        })
    }

    pub(crate) fn set_cab_drive(
        &mut self,
        locomotive: &str,
        demand: Option<CabDriveDemand>,
    ) -> bool {
        let Ok(index) = self.train_index(locomotive) else {
            return false;
        };
        if demand.is_some_and(|demand| !self.cab_accepts_drive(locomotive, demand)) {
            return false;
        }
        let train = &mut self.trains[index];
        let Some(observation) = &mut train.traction else {
            return false;
        };
        if let Some(movement) = &mut train.movement {
            movement.cab_drive = demand;
        }
        if demand.is_none() {
            observation.cab_force = None;
        }
        true
    }

    pub(crate) fn reserve(
        &mut self,
        request: &RouteRequest,
    ) -> Result<(ShuntingCommand, ShuntingCommand), ShuntingResult> {
        self.reserve_movement(request, false)
    }

    pub(crate) fn reserve_movement(
        &mut self,
        request: &RouteRequest,
        start_stopped: bool,
    ) -> Result<(ShuntingCommand, ShuntingCommand), ShuntingResult> {
        self.reserve_approach(request, start_stopped, false)
    }

    pub(crate) fn reserve_wagon_pickup(
        &mut self,
        request: &RouteRequest,
        start_stopped: bool,
    ) -> Result<(ShuntingCommand, ShuntingCommand), ShuntingResult> {
        self.reserve_approach(request, start_stopped, true)
    }

    fn reserve_approach(
        &mut self,
        request: &RouteRequest,
        start_stopped: bool,
        pick_up_wagon: bool,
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
        if train.length_mm >= destination.block.length_mm {
            return Err(ShuntingResult::DestinationTooShort);
        }
        if route_locking::conflicts(&self.locks, &route.resources) {
            return Err(ShuntingResult::RouteConflict);
        }
        let pickup = pick_up_wagon
            .then(|| self.wagon_pickup_approach(train, route))
            .transpose()?;
        if self
            .wagon
            .as_ref()
            .is_some_and(|wagon| !wagon.can_depart_from_parked_wagon(train))
            || route.segments[1..].iter().any(|section| {
                if pickup.is_some() && section.block.id == destination.block.id {
                    self.trains
                        .iter()
                        .any(|train| train.occupies(&section.block.id))
                } else {
                    self.occupant(&section.block.id).is_some()
                }
            })
        {
            return Err(ShuntingResult::BlockOccupied);
        }

        self.lock_route(route, &request.locomotive);
        Ok(self.trains[index].start_route(route, start_stopped, pickup))
    }

    fn lock_route(&mut self, route: &PlannedRoute<'_>, locomotive: &str) {
        route_locking::acquire(&mut self.locks, &route.resources, locomotive, route.id);
        for point in &route.points {
            self.points.insert(point.id.to_owned(), point.position);
        }
    }

    fn wagon_pickup_approach(
        &self,
        train: &Train<'_>,
        route: &PlannedRoute<'_>,
    ) -> Result<WagonPickup, ShuntingResult> {
        let destination = route.segments.last().expect("validated route");
        let wagon = self
            .wagon
            .as_ref()
            .filter(|wagon| {
                wagon.config.locomotive == train.config.id && wagon.parks_in(&destination.block.id)
            })
            .ok_or(ShuntingResult::BlockOccupied)?;
        if destination.facing != wagon.buffer_end || train.direction != Direction::Reverse {
            return Err(ShuntingResult::WrongDirection);
        }
        let parked = wagon.parked.expect("wagon occupies the destination");
        let stop_mm = match destination.facing {
            BlockEnd::A => parked.end_mm,
            BlockEnd::B => parked.start_mm,
        };
        let distance = destination
            .facing
            .distance_to_position(destination.block.length_mm, stop_mm);
        if distance <= train.length_mm {
            return Err(ShuntingResult::DestinationTooShort);
        }
        Ok(WagonPickup {
            stop_mm,
            stop_progress_mm: destination.start_mm + u64::from(distance),
            coupled: false,
        })
    }

    pub(crate) fn couple_wagon(&mut self, locomotive: &str) -> bool {
        let Ok(index) = self.train_index(locomotive) else {
            return false;
        };
        let train = &self.trains[index];
        let Some(movement) = &train.movement else {
            return false;
        };
        let Some(pickup) = &movement.pickup else {
            return false;
        };
        let Some(wagon) = self.wagon.as_ref().filter(|wagon| {
            wagon.config.locomotive == locomotive && wagon.parks_in(&train.block.id)
        }) else {
            return false;
        };
        if pickup.coupled
            || train.facing != wagon.buffer_end
            || train.position_mm != pickup.stop_mm
            || movement.station.position_mm != pickup.stop_progress_mm
            || train.speed_mm_per_tick != 0
            || movement.station.drive_speed_mm_per_tick != 0
            || !self.route_is_locked(movement.route, locomotive)
        {
            return false;
        }

        let parked = wagon.parked.expect("wagon occupies the destination");
        let (contact, wagon_head) = match train.facing {
            BlockEnd::A => (parked.end_mm, parked.start_mm),
            BlockEnd::B => (parked.start_mm, parked.end_mm),
        };
        if train.position_mm != contact {
            return false;
        }

        // Move the head to the far end of the wagon while the couplers and rear stay put.
        let wagon_length = wagon.config.length_mm;
        let train = &mut self.trains[index];
        train.position_mm = wagon_head;
        train.length_mm += wagon_length;
        let movement = train.movement.as_mut().expect("pickup owns the route");
        movement.station.position_mm += u64::from(wagon_length);
        movement.pickup.as_mut().expect("pickup is active").coupled = true;
        self.wagon.as_mut().expect("pickup has a wagon").parked = None;
        true
    }

    pub(crate) fn withdraw_wagon_pickup(
        &mut self,
        request: &RouteRequest,
        start_stopped: bool,
    ) -> Result<(ShuntingCommand, (ShuntingCommand, ShuntingCommand)), ShuntingResult> {
        let index = self.train_index(&request.locomotive)?;
        let route = self
            .layout
            .routes
            .get(request.route.as_str())
            .ok_or(ShuntingResult::UnknownRoute)?;
        let train = &self.trains[index];
        let approach = train
            .movement
            .as_ref()
            .filter(|movement| {
                movement
                    .pickup
                    .as_ref()
                    .is_some_and(|pickup| pickup.coupled)
                    && movement.station.drive_speed_mm_per_tick == 0
                    && train.speed_mm_per_tick == 0
            })
            .ok_or(ShuntingResult::LocomotiveBusy)?;
        let origin = &route.segments[0];
        if train.block.id != origin.block.id {
            return Err(ShuntingResult::WrongOrigin);
        }
        if train.facing.opposite() != origin.facing {
            return Err(ShuntingResult::WrongDirection);
        }
        let destination = route.segments.last().expect("validated route");
        if train.length_mm >= destination.block.length_mm {
            return Err(ShuntingResult::DestinationTooShort);
        }
        if !is_reverse_route(approach.route, route)
            || !self.route_is_locked(approach.route, &request.locomotive)
        {
            return Err(ShuntingResult::RouteConflict);
        }

        // Transfer each existing lock to the reverse route without releasing any resource.
        for resource in &route.resources {
            self.locks
                .get_mut(resource)
                .expect("reverse route has the same resources")
                .route = route.id.to_owned();
        }
        let train = &mut self.trains[index];
        let direction = train.reverse_facing();
        Ok((direction, train.start_route(route, start_stopped, None)))
    }

    pub(crate) fn separate_wagon(
        &mut self,
        locomotive: &str,
    ) -> Option<(ShuntingCommand, ShuntingCommand)> {
        let index = self.train_index(locomotive).ok()?;
        let wagon = self
            .wagon
            .as_ref()
            .filter(|wagon| wagon.config.locomotive == locomotive && wagon.parked.is_none())?;
        let train = &self.trains[index];
        let movement = train.movement.as_ref()?;
        let route = movement.route;
        let origin = &route.segments[0];
        let destination = route.segments.last().expect("validated route");
        let head = movement.station.position_mm;
        if train.speed_mm_per_tick == 0
            || train.direction != Direction::Forward
            || origin.block.id != wagon.config.set_out_block
            || origin.facing == wagon.buffer_end
            || train.block.id != destination.block.id
            || head <= destination.start_mm
            || !self.route_is_locked(route, locomotive)
        {
            return None;
        }

        let locomotive_length_mm = train.config.length_mm;
        if train.length_mm.checked_sub(locomotive_length_mm)? != wagon.config.length_mm {
            return None;
        }
        let parked =
            movement.trailing_wagon_in_origin(locomotive_length_mm, wagon.config.length_mm)?;

        // The train head and coupling boundary stay fixed. Track the wagon's former
        // portion of the footprint independently and retain the original route locks.
        self.wagon
            .as_mut()
            .expect("the train has an attached wagon")
            .parked = Some(parked);
        let train = &mut self.trains[index];
        train.length_mm = locomotive_length_mm;
        let movement = train
            .movement
            .as_mut()
            .expect("the moving train has a route");
        movement.train_separated = true;
        Some(set_station_speed(&mut movement.station, locomotive, 0))
    }

    pub(crate) fn separation_occupies_siding(&self, block: &str) -> bool {
        let Some(wagon) = self
            .wagon
            .as_ref()
            .filter(|wagon| wagon.config.set_out_block == block)
        else {
            return false;
        };
        let locomotive = wagon.config.locomotive.as_str();
        let Ok(index) = self.train_index(locomotive) else {
            return false;
        };
        let train = &self.trains[index];
        let Some(movement) = train
            .movement
            .as_ref()
            .filter(|movement| movement.train_separated)
        else {
            return false;
        };
        let origin = &movement.route.segments[0];
        if origin.block.id != block || !self.route_is_locked(movement.route, locomotive) {
            return false;
        }

        if let Some(parked) = wagon.parked {
            parked.end_mm <= origin.block.length_mm
                && parked.end_mm.checked_sub(parked.start_mm) == Some(wagon.config.length_mm)
        } else {
            train.length_mm.checked_sub(train.config.length_mm) == Some(wagon.config.length_mm)
                && movement
                    .trailing_wagon_in_origin(train.config.length_mm, wagon.config.length_mm)
                    .is_some()
        }
    }

    fn stopped_separation(
        &self,
        locomotive: &str,
    ) -> Option<(&Train<'a>, &Wagon<'a>, ParkedWagon)> {
        let observed = self.control_observation(locomotive)?;
        if !observed.train_separated
            || !observed.route_locked
            || !observed.position_reconciled
            || observed.observation.speed_mm_per_tick != 0
            || observed.requested_speed_mm_per_tick != 0
        {
            return None;
        }
        let wagon = self
            .wagon
            .as_ref()
            .filter(|wagon| wagon.config.locomotive == locomotive)?;
        let train = &self.trains[self.train_index(locomotive).ok()?];
        let movement = train.movement.as_ref()?;
        let origin = &movement.route.segments[0];
        let destination = movement.route.segments.last().expect("validated route");
        if train.direction != Direction::Forward
            || origin.block.id != wagon.config.set_out_block
            || origin.facing == wagon.buffer_end
            || train.block.id != destination.block.id
            || movement.station.position_mm <= destination.start_mm
        {
            return None;
        }
        let expected =
            movement.trailing_wagon_in_origin(train.config.length_mm, wagon.config.length_mm)?;
        Some((train, wagon, expected))
    }

    pub(crate) fn separation_coupler_contact(&self, locomotive: &str) -> bool {
        self.stopped_separation(locomotive)
            .is_some_and(|(train, wagon, expected)| {
                train.length_mm == train.config.length_mm && wagon.parked == Some(expected)
            })
    }

    pub(crate) fn recouple_separated_wagon(&mut self, locomotive: &str) -> bool {
        if !self.separation_coupler_contact(locomotive) {
            return false;
        }
        let index = self
            .train_index(locomotive)
            .expect("contact verifies the locomotive");
        let wagon = self.wagon.as_mut().expect("contact verifies the wagon");
        // The shunter still leads. Extending the tail reattaches the existing footprint.
        self.trains[index].length_mm += wagon.config.length_mm;
        wagon.parked = None;
        true
    }

    pub(crate) fn acknowledge_separation_recovery(&mut self, locomotive: &str) -> bool {
        let Some((train, wagon, _)) = self.stopped_separation(locomotive) else {
            return false;
        };
        if wagon.parked.is_some()
            || train.length_mm.checked_sub(train.config.length_mm) != Some(wagon.config.length_mm)
        {
            return false;
        }
        let index = self.train_index(locomotive).expect("verified locomotive");
        let movement = self.trains[index]
            .movement
            .as_mut()
            .expect("verified movement");
        movement.train_separated = false;
        true
    }

    pub(crate) fn uncouple_wagon(&mut self, locomotive: &str) -> bool {
        let Ok(index) = self.train_index(locomotive) else {
            return false;
        };
        let Some(wagon) = &mut self.wagon else {
            return false;
        };
        let train = &mut self.trains[index];
        if wagon.parked.is_some()
            || wagon.config.locomotive != locomotive
            || wagon.config.set_out_block != train.block.id
            || train.movement.is_some()
            || train.speed_mm_per_tick != 0
            || train.length_mm >= train.block.length_mm
            || train.direction != Direction::Reverse
            || train.facing != wagon.buffer_end
            || train.position_mm
                != train
                    .facing
                    .distance_to_position(train.block.length_mm, train.block.length_mm)
        {
            return false;
        }

        // The reconciled, stopped consist fits in the block. Move the locomotive's leading
        // coordinate to the coupling so detaching the leading wagon leaves both bodies in place.
        let parked = match train.facing {
            BlockEnd::A => ParkedWagon {
                start_mm: train.position_mm,
                end_mm: train.position_mm + wagon.config.length_mm,
            },
            BlockEnd::B => ParkedWagon {
                start_mm: train.position_mm - wagon.config.length_mm,
                end_mm: train.position_mm,
            },
        };
        train.position_mm = match train.facing {
            BlockEnd::A => parked.end_mm,
            BlockEnd::B => parked.start_mm,
        };
        train.length_mm = train.config.length_mm;
        wagon.parked = Some(parked);
        true
    }

    fn occupant(&self, block: &str) -> Option<&str> {
        if let Some(wagon) = self.wagon.as_ref().filter(|wagon| wagon.parks_in(block)) {
            return Some(wagon.config.id.as_str());
        }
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
            wagon: self.wagon.as_ref().map(|wagon| wagon.observe(&self.trains)),
            wagon_pickup: self.wagon.as_ref().and_then(|wagon| {
                let train = &self.trains[self.train_index(&wagon.config.locomotive).ok()?];
                let movement = train.movement.as_ref()?;
                let pickup = movement.pickup.as_ref()?;
                Some(WagonPickupObservation {
                    locomotive: train.config.id.clone(),
                    stop_mm: pickup.stop_mm,
                    speed_limit_mm_per_tick: movement.speed_limit_mm_per_tick,
                    coupled: pickup.coupled,
                })
            }),
            train_separation: self.separated_movement().map(|(locomotive, route)| {
                TrainSeparationObservation {
                    locomotive: locomotive.to_owned(),
                    block: route.segments[0].block.id.clone(),
                    route: route.id.to_owned(),
                }
            }),
        }
    }
}

fn is_reverse_route(approach: &PlannedRoute<'_>, withdrawal: &PlannedRoute<'_>) -> bool {
    approach.segments.len() == withdrawal.segments.len()
        && approach
            .segments
            .iter()
            .rev()
            .zip(&withdrawal.segments)
            .all(|(inbound, outbound)| {
                inbound.block.id == outbound.block.id
                    && inbound.facing.opposite() == outbound.facing
            })
        && approach.points.len() == withdrawal.points.len()
        && approach
            .points
            .iter()
            .rev()
            .zip(&withdrawal.points)
            .all(|(inbound, outbound)| {
                inbound.id == outbound.id && inbound.position == outbound.position
            })
        && approach.resources.len() == withdrawal.resources.len()
        && withdrawal
            .resources
            .iter()
            .all(|resource| approach.resources.contains(resource))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn separation_scenario() -> (ShuntingScenario, WagonConfig) {
        let mut scenario: ShuntingScenario =
            serde_json::from_str(include_str!("../tests/fixtures/b11.json")).unwrap();
        scenario.locomotives[0].start_block = "goods-siding".to_owned();
        scenario.locomotives[0].start_facing = BlockEnd::B;
        scenario.locomotives[0].cruise_speed_mm_per_tick = 120;
        scenario.shunting.routes.push(ShuntingRoute {
            id: "siding-to-headshunt".to_owned(),
            blocks: vec!["goods-siding".to_owned(), "headshunt".to_owned()],
        });
        let wagon = WagonConfig {
            id: "wagon".to_owned(),
            locomotive: "shunter".to_owned(),
            length_mm: 80,
            set_out_block: "goods-siding".to_owned(),
        };
        (scenario, wagon)
    }

    #[test]
    fn train_separation_holds_the_original_route_and_both_footprints() {
        let (scenario, wagon) = separation_scenario();
        with_wagon_simulation(
            &scenario.shunting,
            &scenario.locomotives,
            Some(&wagon),
            |mut simulation| {
                simulation
                    .reserve(&RouteRequest {
                        locomotive: "shunter".to_owned(),
                        route: "siding-to-headshunt".to_owned(),
                    })
                    .unwrap();
                assert!(simulation.separate_wagon("shunter").is_none());
                simulation.advance_tick();
                let moving = simulation.state();
                assert_eq!(moving.locomotives[0].block, "headshunt");
                assert_eq!(moving.locomotives[0].position_mm, 120);
                assert_eq!(moving.locomotives[0].speed_mm_per_tick, 120);

                simulation
                    .points
                    .insert("xo3-yard".to_owned(), PointPosition::Reverse);
                assert!(simulation.separate_wagon("shunter").is_none());
                simulation
                    .points
                    .insert("xo3-yard".to_owned(), PointPosition::Normal);
                let stopped = ShuntingCommand::SetSpeed {
                    locomotive: "shunter".to_owned(),
                    speed_mm_per_tick: 0,
                };
                assert_eq!(
                    simulation.separate_wagon("shunter"),
                    Some((stopped.clone(), stopped))
                );
                let separated = simulation.state();
                assert_eq!(separated.locomotives, moving.locomotives);
                assert_eq!(separated.locks, moving.locks);
                let parked = separated.wagon.as_ref().unwrap();
                assert_eq!(parked.attached_to, None);
                assert_eq!(parked.block.as_deref(), Some("goods-siding"));
                assert_eq!((parked.start_mm, parked.end_mm), (Some(2964), Some(3044)));
                assert_eq!(
                    separated.occupancy["goods-siding"].as_deref(),
                    Some("wagon")
                );
                assert!(simulation.trains[0].occupies("goods-siding"));
                assert!(simulation.route_conflicts_with_separation("shunt-to-siding"));
                assert!(!simulation.route_conflicts_with_separation("passenger-via-up"));

                let observed = simulation.control_observation("shunter").unwrap();
                assert!(observed.route_locked && observed.train_separated);
                assert_eq!(observed.speed_limit_mm_per_tick, Some(0));
                assert_eq!(observed.requested_speed_mm_per_tick, 0);
                assert!(simulation.set_handover_speed("shunter", 1).is_none());
                assert!(simulation.separate_wagon("shunter").is_none());

                for _ in 0..16 {
                    simulation.advance_tick();
                }
                let held = simulation.state();
                assert_eq!(held.locomotives[0].speed_mm_per_tick, 0);
                assert_eq!(held.locomotives[0].position_mm, 120);
                assert_eq!(held.locks, moving.locks);
                assert_eq!(held.wagon, separated.wagon);
                assert_eq!(held.train_separation, separated.train_separation);
            },
        )
        .unwrap();
    }

    #[test]
    fn separation_recovery_requires_contact_and_preserves_occupancy_under_lock() {
        let (scenario, wagon) = separation_scenario();
        with_wagon_simulation(
            &scenario.shunting,
            &scenario.locomotives,
            Some(&wagon),
            |mut simulation| {
                let shunter = "shunter";
                let siding = "goods-siding";
                simulation
                    .reserve(&RouteRequest {
                        locomotive: shunter.to_owned(),
                        route: "siding-to-headshunt".to_owned(),
                    })
                    .unwrap();
                simulation.advance_tick();
                assert!(simulation.separate_wagon(shunter).is_some());
                assert!(!simulation.separation_coupler_contact(shunter));
                assert!(!simulation.recouple_separated_wagon(shunter));
                simulation.advance_tick();
                assert!(simulation.separation_coupler_contact(shunter));
                assert!(!simulation.acknowledge_separation_recovery(shunter));
                let held = simulation.state();

                let wagon = simulation.wagon.as_mut().unwrap();
                let contact = wagon.parked.unwrap();
                wagon.parked = Some(ParkedWagon {
                    start_mm: contact.start_mm - 1,
                    end_mm: contact.end_mm - 1,
                });
                let gap = simulation.state();
                assert!(simulation.separation_occupies_siding(siding));
                assert!(!simulation.separation_coupler_contact(shunter));
                assert!(!simulation.recouple_separated_wagon(shunter));
                assert_eq!(simulation.state(), gap);
                simulation.wagon.as_mut().unwrap().parked = Some(contact);

                simulation
                    .points
                    .insert("xo3-yard".to_owned(), PointPosition::Reverse);
                assert!(!simulation.separation_coupler_contact(shunter));
                simulation
                    .points
                    .insert("xo3-yard".to_owned(), PointPosition::Normal);
                assert!(simulation.recouple_separated_wagon(shunter));
                assert!(!simulation.separation_coupler_contact(shunter));
                let coupled = simulation.state();
                assert_eq!(coupled.locomotives, held.locomotives);
                assert_eq!(coupled.locks, held.locks);
                assert_eq!(coupled.points, held.points);
                assert_eq!(coupled.train_separation, held.train_separation);
                assert_eq!(coupled.wagon.unwrap().attached_to.as_deref(), Some(shunter));
                assert!(simulation.separation_occupies_siding(siding));
                assert_eq!(simulation.occupant(siding), Some(shunter));
                assert!(simulation.set_handover_speed(shunter, 1).is_none());
                let observation = simulation.control_observation(shunter).unwrap();
                assert_eq!(observation.speed_limit_mm_per_tick, Some(0));

                let lock = simulation.locks.remove("block:goods-siding").unwrap();
                assert!(!simulation.acknowledge_separation_recovery(shunter));
                simulation
                    .locks
                    .insert("block:goods-siding".to_owned(), lock);
                assert!(simulation.acknowledge_separation_recovery(shunter));
                let acknowledged = simulation.state();
                assert_eq!(acknowledged.train_separation, None);
                assert_eq!(acknowledged.locks, held.locks);
                assert_eq!(acknowledged.locomotives, held.locomotives);
                simulation.advance_tick();
                assert_eq!(simulation.state().locomotives, held.locomotives);

                assert!(simulation.set_handover_speed(shunter, 120).is_some());
                simulation.advance_tick();
                assert_eq!(simulation.occupant(siding), Some(shunter));
                assert_eq!(simulation.locks, held.locks);
                simulation.advance_tick();
                assert_eq!(simulation.occupant(siding), None);
                assert!(simulation.locks.is_empty());
            },
        )
        .unwrap();
    }

    #[test]
    fn wagon_pickup_requires_proved_locks_at_contact_and_on_withdrawal() {
        let mut scenario: ShuntingScenario =
            serde_json::from_str(include_str!("../tests/fixtures/b11.json")).unwrap();
        scenario.shunting.routes.push(ShuntingRoute {
            id: "siding-to-headshunt".to_owned(),
            blocks: vec!["goods-siding".to_owned(), "headshunt".to_owned()],
        });
        let wagon = WagonConfig {
            id: "wagon".to_owned(),
            locomotive: "shunter".to_owned(),
            length_mm: 80,
            set_out_block: "goods-siding".to_owned(),
        };
        let request = |route: &str| RouteRequest {
            locomotive: "shunter".to_owned(),
            route: route.to_owned(),
        };
        let inbound = request("shunt-to-siding");
        let outbound = request("siding-to-headshunt");
        with_wagon_simulation(
            &scenario.shunting,
            &scenario.locomotives,
            Some(&wagon),
            |mut simulation| {
                simulation.reserve(&request("shunt-to-headshunt")).unwrap();
                for _ in 0..16 {
                    simulation.advance_tick();
                }
                simulation.trains[0].reverse().unwrap();
                simulation.reserve(&inbound).unwrap();
                for _ in 0..16 {
                    simulation.advance_tick();
                }
                assert!(simulation.uncouple_wagon("shunter"));
                simulation.trains[0].reverse().unwrap();
                simulation.reserve(&outbound).unwrap();
                for _ in 0..16 {
                    simulation.advance_tick();
                }
                simulation.trains[0].reverse().unwrap();

                assert_eq!(
                    simulation.reserve(&inbound),
                    Err(ShuntingResult::BlockOccupied)
                );
                simulation.reserve_wagon_pickup(&inbound, false).unwrap();
                assert!(simulation.set_handover_speed("shunter", 61).is_none());
                assert!(!simulation.couple_wagon("shunter"));
                let approach_locks = simulation.locks.clone();
                for _ in 0..64 {
                    simulation.advance_tick();
                }
                let contact = simulation.control_observation("shunter").unwrap();
                assert_eq!(contact.observation.position_mm, 80);
                assert_eq!(contact.observation.speed_mm_per_tick, 0);
                assert_eq!(contact.requested_speed_mm_per_tick, 0);
                assert_eq!(contact.speed_limit_mm_per_tick, Some(0));
                assert_eq!(simulation.locks, approach_locks);
                assert!(simulation.set_handover_speed("shunter", 1).is_none());

                simulation
                    .points
                    .insert("xo3-yard".to_owned(), PointPosition::Reverse);
                assert!(!simulation.couple_wagon("shunter"));
                simulation
                    .points
                    .insert("xo3-yard".to_owned(), PointPosition::Normal);
                assert!(simulation.couple_wagon("shunter"));
                assert_eq!(simulation.trains[0].position_mm, 0);
                assert_eq!(simulation.trains[0].length_mm, 260);
                assert_eq!(simulation.locks, approach_locks);

                let removed = simulation.locks.remove("block:goods-siding").unwrap();
                let incomplete = simulation.state();
                assert_eq!(
                    simulation.withdraw_wagon_pickup(&outbound, false),
                    Err(ShuntingResult::RouteConflict)
                );
                assert_eq!(simulation.state(), incomplete);
                simulation
                    .locks
                    .insert("block:goods-siding".to_owned(), removed);
                simulation.withdraw_wagon_pickup(&outbound, false).unwrap();
                assert_eq!(
                    simulation.locks.keys().collect::<Vec<_>>(),
                    approach_locks.keys().collect::<Vec<_>>()
                );
                for _ in 0..12 {
                    simulation.advance_tick();
                }
                assert_eq!(simulation.trains[0].block.id, "headshunt");
                assert_eq!(simulation.occupant("goods-siding"), Some("shunter"));
                simulation.advance_tick();
                assert_eq!(simulation.occupant("goods-siding"), None);
                assert!(simulation.locks.contains_key("block:goods-siding"));
                simulation.advance_tick();
                assert!(simulation.locks.is_empty());
            },
        )
        .unwrap();
    }

    #[test]
    fn profiled_wagon_pickup_brakes_at_the_coupling_coordinate() {
        let scenario: ShuntingScenario =
            serde_json::from_str(include_str!("../tests/fixtures/b11.json")).unwrap();
        let layout = Layout::new(&scenario.shunting).unwrap();
        let route = &layout.routes["shunt-to-siding"];
        let contact = route.length_mm() - 80;
        let approach = BrakingApproach {
            route: "shunt-to-siding".to_owned(),
            detector_block: "goods-siding".to_owned(),
            observation_window_mm: 200,
        };
        let profile = MotionProfile {
            acceleration_mm_per_tick_squared: 20,
            braking_mm_per_tick_squared: 15,
            approach,
        };
        let mut movement = ActiveMovement {
            route,
            station: SimulatedCommandStation {
                position_mm: contact - 300,
                drive_speed_mm_per_tick: WAGON_PICKUP_SPEED_MM_PER_TICK,
                ..SimulatedCommandStation::default()
            },
            speed_limit_mm_per_tick: WAGON_PICKUP_SPEED_MM_PER_TICK,
            pickup: Some(WagonPickup {
                stop_mm: 80,
                stop_progress_mm: contact,
                coupled: false,
            }),
            train_separated: false,
            signal_braking: None,
            service: None,
            service_stop_mm: None,
            cab_drive: None,
        };
        let mut speed = 0;
        for _ in 0..20 {
            let next_speed = movement.advance(Some(&profile), speed, None);
            assert!(next_speed <= WAGON_PICKUP_SPEED_MM_PER_TICK);
            assert!(speed.saturating_sub(next_speed) <= profile.braking_mm_per_tick_squared);
            assert!(movement.station.position_mm <= contact);
            speed = next_speed;
        }
        assert_eq!(movement.station.position_mm, contact);
        assert_eq!(speed, 0);
        assert_eq!(movement.station.drive_speed_mm_per_tick, 0);
        assert_eq!(movement.effective_speed_limit(), 0);
    }

    #[test]
    fn route_observation_requires_both_point_alignment_and_all_locks() {
        let scenario: ShuntingScenario =
            serde_json::from_str(include_str!("../tests/fixtures/b11.json")).unwrap();
        with_simulation(
            &scenario.shunting,
            &scenario.locomotives,
            |mut simulation| {
                simulation
                    .reserve(&RouteRequest {
                        locomotive: "passenger".to_owned(),
                        route: "passenger-via-up".to_owned(),
                    })
                    .unwrap();
                let proved = |simulation: &Simulation<'_>| {
                    simulation
                        .control_observation("passenger")
                        .unwrap()
                        .route_locked
                };
                assert!(proved(&simulation));
                let required = simulation.points["xo2-up"];
                *simulation.points.get_mut("xo2-up").unwrap() = match required {
                    PointPosition::Normal => PointPosition::Reverse,
                    PointPosition::Reverse => PointPosition::Normal,
                };
                assert!(!proved(&simulation));
                *simulation.points.get_mut("xo2-up").unwrap() = required;
                assert!(proved(&simulation));
                simulation.locks.remove("block:up-ne-liftout").unwrap();
                assert!(!proved(&simulation));
            },
        )
        .unwrap();
    }

    fn passenger_profile() -> MotionProfile {
        MotionProfile {
            acceleration_mm_per_tick_squared: 100,
            braking_mm_per_tick_squared: 120,
            approach: BrakingApproach {
                route: "passenger-via-up".to_owned(),
                detector_block: "up-ne-liftout".to_owned(),
                observation_window_mm: 1200,
            },
        }
    }

    #[test]
    fn braking_budget_includes_the_observation_tick() {
        let mut profile = passenger_profile();
        assert_eq!(profile.distance_to_stop(480), 480 + 360 + 240 + 120);
        assert_eq!(profile.distance_to_stop(481), 481 + 361 + 241 + 121 + 1);
        assert_eq!(profile.safe_speed(1200, 600), 480);
        assert_eq!(profile.safe_speed(1199, 600), 479);
        assert_eq!(profile.safe_speed(1200, 100), 100);
        assert_eq!(profile.safe_speed(1, 600), 1);
        assert_eq!(profile.safe_speed(0, 600), 0);

        profile.braking_mm_per_tick_squared = 1;
        assert_eq!(
            profile.distance_to_stop(u32::MAX),
            9_223_372_034_707_292_160
        );
    }

    #[test]
    fn profiled_train_releases_the_berth_only_after_observed_stop() {
        let mut scenario: ShuntingScenario =
            serde_json::from_str(include_str!("../tests/fixtures/b11.json")).unwrap();
        scenario.locomotives[1].motion_profile = Some(passenger_profile());
        with_simulation(
            &scenario.shunting,
            &scenario.locomotives,
            |mut simulation| {
                let (command, _) = simulation
                    .reserve(&RouteRequest {
                        locomotive: "passenger".to_owned(),
                        route: "passenger-via-up".to_owned(),
                    })
                    .unwrap();
                assert_eq!(
                    command,
                    ShuntingCommand::SetSpeed {
                        locomotive: "passenger".to_owned(),
                        speed_mm_per_tick: 480,
                    },
                );
                let locks = simulation.locks.clone();
                let mut previous = 0_u32;
                for _ in 0..100 {
                    simulation.advance_tick();
                    let train = &simulation.trains[1];
                    let speed = train.speed_mm_per_tick;
                    assert!(speed <= previous + 100);
                    assert!(speed >= previous.saturating_sub(120));
                    if train.movement.is_none() {
                        assert!(previous > 0);
                        assert_eq!(speed, 0);
                        assert_eq!(train.block.id, "down-west");
                        assert_eq!(train.position_mm, 0);
                        assert!(simulation.locks.is_empty());
                        return;
                    }
                    assert!(speed > 0);
                    assert_eq!(simulation.locks, locks);
                    previous = speed;
                }
                panic!("profiled train did not stop in the berth");
            },
        )
        .unwrap();
    }

    #[test]
    fn stopped_train_at_the_berth_keeps_its_route_until_holding_ticks_end() {
        let mut scenario: ShuntingScenario =
            serde_json::from_str(include_str!("../tests/fixtures/b11.json")).unwrap();
        scenario.locomotives[1].motion_profile = Some(passenger_profile());
        with_simulation(
            &scenario.shunting,
            &scenario.locomotives,
            |mut simulation| {
                simulation
                    .reserve(&RouteRequest {
                        locomotive: "passenger".to_owned(),
                        route: "passenger-via-up".to_owned(),
                    })
                    .unwrap();
                let locks = simulation.locks.clone();
                for _ in 0..100 {
                    simulation.advance_tick();
                    let train = &simulation.trains[1];
                    if train.block.id == "down-west" && train.position_mm == 0 {
                        assert!(train.speed_mm_per_tick > 0);
                        simulation.set_handover_speed("passenger", 0).unwrap();
                        for _ in 0..2 {
                            simulation.advance_tick_holding_routes();
                            let observed = simulation.control_observation("passenger").unwrap();
                            assert_eq!(observed.observation.speed_mm_per_tick, 0);
                            assert!(observed.position_reconciled && observed.route_locked);
                            assert_eq!(simulation.locks, locks);
                        }
                        simulation.advance_tick();
                        assert!(simulation.trains[1].movement.is_none());
                        assert!(simulation.locks.is_empty());
                        return;
                    }
                }
                panic!("profiled train did not reach the berth");
            },
        )
        .unwrap();
    }

    #[test]
    fn profile_requires_a_braking_rate_and_room_for_the_observation_window() {
        let scenario: ShuntingScenario =
            serde_json::from_str(include_str!("../tests/fixtures/b11.json")).unwrap();
        let layout = Layout::new(&scenario.shunting).unwrap();
        let mut profile = passenger_profile();
        assert_eq!(profile.validate(&layout), Ok(()));

        profile.braking_mm_per_tick_squared = 0;
        assert!(profile.validate(&layout).is_err());
        profile.braking_mm_per_tick_squared = 120;
        profile.approach.observation_window_mm = 3757;
        assert!(profile.validate(&layout).is_err());
        profile.approach.observation_window_mm = 1200;
        profile.approach.detector_block = "down-platform-south".to_owned();
        assert!(profile.validate(&layout).is_err());
    }
}
