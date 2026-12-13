//! Deterministic timetable dispatch through the shared route-locking simulator.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::{
    passing_loop::RouteRequest,
    shunting::{
        ShuntingCommand, ShuntingLocomotive, ShuntingResult, ShuntingState, ShuntingTrack,
        Simulation, with_simulation,
    },
    validate_schema_version, verify_replay,
};

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TimetableScenario {
    pub schema_version: u32,
    pub track: ShuntingTrack,
    pub locomotives: Vec<ShuntingLocomotive>,
    pub timetable: Timetable,
    pub events: Vec<TimetableEvent>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Timetable {
    pub movements: Vec<TimetableMovement>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TimetableMovement {
    pub id: String,
    pub locomotive: String,
    pub route: String,
    pub departure_tick: u64,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum TimetableEvent {
    Tick {},
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TimetableReport {
    pub scenario: TimetableScenario,
    pub initial: TimetableState,
    pub steps: Vec<TimetableStep>,
}

#[derive(Debug, Serialize)]
pub struct TimetableBenchmark {
    pub report: TimetableReport,
    pub tick_elapsed_ns: Vec<u128>,
    pub command_ack_elapsed_ns: Vec<u128>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TimetableStep {
    pub sequence: usize,
    pub dispatches: Vec<Dispatch>,
    pub commands: Vec<ShuntingCommand>,
    pub acknowledgements: Vec<ShuntingCommand>,
    pub state: TimetableState,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Dispatch {
    pub movement: String,
    pub locomotive: String,
    pub route: String,
    pub result: ShuntingResult,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TimetableState {
    pub railway: ShuntingState,
    pub movements: BTreeMap<String, MovementState>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MovementStatus {
    #[default]
    Scheduled,
    Waiting,
    Running,
    Completed,
    Failed,
    Blocked,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MovementState {
    pub status: MovementStatus,
    pub attempts: u64,
    pub departed_tick: Option<u64>,
    pub arrived_tick: Option<u64>,
    pub last_result: Option<ShuntingResult>,
}

pub fn simulate_timetable(scenario: TimetableScenario) -> Result<TimetableReport, String> {
    run_timetable(scenario, |dispatcher, sequence| {
        dispatcher.tick(sequence, Simulation::reserve)
    })
}

pub fn benchmark_timetable(scenario: TimetableScenario) -> Result<TimetableBenchmark, String> {
    let mut tick_elapsed_ns = Vec::with_capacity(scenario.events.len());
    let mut command_ack_elapsed_ns = Vec::with_capacity(scenario.timetable.movements.len());
    let report = run_timetable(scenario, |dispatcher, sequence| {
        let tick_started = Instant::now();
        let step = dispatcher.tick(sequence, |simulation, request| {
            let request_started = Instant::now();
            let result = simulation.reserve(request);
            if result.is_ok() {
                command_ack_elapsed_ns.push(request_started.elapsed().as_nanos());
            }
            result
        });
        tick_elapsed_ns.push(tick_started.elapsed().as_nanos());
        step
    })?;
    Ok(TimetableBenchmark {
        report,
        tick_elapsed_ns,
        command_ack_elapsed_ns,
    })
}

fn run_timetable(
    scenario: TimetableScenario,
    mut tick: impl FnMut(&mut Dispatcher<'_>, usize) -> TimetableStep,
) -> Result<TimetableReport, String> {
    validate_schema_version(scenario.schema_version)?;
    let (initial, steps) =
        with_simulation(&scenario.track, &scenario.locomotives, |simulation| {
            let mut dispatcher = Dispatcher::new(simulation, &scenario)?;
            let initial = dispatcher.state(dispatcher.simulation.state());
            let steps = scenario
                .events
                .iter()
                .enumerate()
                .map(|(index, event)| match event {
                    TimetableEvent::Tick {} => tick(&mut dispatcher, index + 1),
                })
                .collect();
            Ok::<_, String>((initial, steps))
        })??;
    Ok(TimetableReport {
        scenario,
        initial,
        steps,
    })
}

pub fn replay_timetable(recorded: &TimetableReport) -> Result<TimetableReport, String> {
    let reproduced = simulate_timetable(recorded.scenario.clone())?;
    verify_replay(
        &recorded.initial,
        &recorded.steps,
        &reproduced.initial,
        &reproduced.steps,
    )?;
    Ok(reproduced)
}

struct ScheduledMovement<'a> {
    entry: &'a TimetableMovement,
    destination: &'a str,
    predecessor: Option<usize>,
}

fn sorted_movements(scenario: &TimetableScenario) -> Result<Vec<ScheduledMovement<'_>>, String> {
    let locomotives: BTreeMap<_, _> = scenario
        .locomotives
        .iter()
        .map(|loco| (loco.id.as_str(), loco.start_block.as_str()))
        .collect();
    let routes: BTreeMap<_, _> = scenario
        .track
        .routes
        .iter()
        .map(|route| (route.id.as_str(), &route.blocks))
        .collect();

    let mut ordered: Vec<_> = scenario.timetable.movements.iter().enumerate().collect();
    ordered.sort_unstable_by_key(|(index, movement)| (movement.departure_tick, *index));

    let mut ids = BTreeSet::new();
    let mut previous = BTreeMap::new();
    let mut schedule = Vec::with_capacity(ordered.len());
    for (_, movement) in ordered {
        let id = movement.id.as_str();
        if id.trim().is_empty() || !ids.insert(id) {
            return Err(format!("blank or duplicate timetable movement ID: {id:?}"));
        }
        if movement.departure_tick == 0 {
            return Err(format!("movement {id} needs a positive departure tick"));
        }
        let locomotive = movement.locomotive.as_str();
        let start = *locomotives
            .get(locomotive)
            .ok_or_else(|| format!("movement {id} has unknown locomotive {locomotive}"))?;
        let blocks = routes
            .get(movement.route.as_str())
            .ok_or_else(|| format!("movement {id} has unknown route {}", movement.route))?;
        // The shared shunting simulation has already validated the route.
        let origin = blocks.first().expect("validated route").as_str();
        let destination = blocks.last().expect("validated route").as_str();
        let (required_origin, predecessor) = previous
            .get(locomotive)
            .map_or((start, None), |&(destination, index)| {
                (destination, Some(index))
            });
        if origin != required_origin {
            return Err(format!(
                "movement {id} starts at {origin}, but locomotive {locomotive} must depart {required_origin}"
            ));
        }
        previous.insert(locomotive, (destination, schedule.len()));
        schedule.push(ScheduledMovement {
            entry: movement,
            destination,
            predecessor,
        });
    }
    Ok(schedule)
}

struct Dispatcher<'a> {
    simulation: Simulation<'a>,
    schedule: Vec<ScheduledMovement<'a>>,
    progress: Vec<MovementState>,
}

type Reservation = Result<(ShuntingCommand, ShuntingCommand), ShuntingResult>;

impl<'a> Dispatcher<'a> {
    fn new(simulation: Simulation<'a>, scenario: &'a TimetableScenario) -> Result<Self, String> {
        let schedule = sorted_movements(scenario)?;
        let progress = vec![MovementState::default(); schedule.len()];
        Ok(Self {
            simulation,
            schedule,
            progress,
        })
    }

    fn tick(
        &mut self,
        sequence: usize,
        mut reserve: impl FnMut(&mut Simulation<'a>, &RouteRequest) -> Reservation,
    ) -> TimetableStep {
        self.simulation.advance_tick();
        let mut railway = self.simulation.state();
        self.observe_arrivals(&railway);

        let mut dispatches = Vec::new();
        let mut commands = Vec::new();
        let mut acknowledgements = Vec::new();
        for (index, movement) in self.schedule.iter().enumerate() {
            if movement.entry.departure_tick > railway.tick {
                break;
            }
            if !matches!(
                self.progress[index].status,
                MovementStatus::Scheduled | MovementStatus::Waiting
            ) {
                continue;
            }
            if let Some(previous) = movement.predecessor {
                match self.progress[previous].status {
                    MovementStatus::Completed => {}
                    MovementStatus::Failed | MovementStatus::Blocked => {
                        self.progress[index].status = MovementStatus::Blocked;
                        continue;
                    }
                    _ => continue,
                }
            }

            let entry = movement.entry;
            let request = RouteRequest {
                locomotive: entry.locomotive.clone(),
                route: entry.route.clone(),
            };
            let state = &mut self.progress[index];
            state.attempts += 1;
            let result = match reserve(&mut self.simulation, &request) {
                Ok((command, acknowledgement)) => {
                    state.status = MovementStatus::Running;
                    state.departed_tick = Some(railway.tick);
                    commands.push(command);
                    acknowledgements.push(acknowledgement);
                    ShuntingResult::Granted
                }
                Err(result) => {
                    state.status = match result {
                        ShuntingResult::LocomotiveBusy
                        | ShuntingResult::RouteConflict
                        | ShuntingResult::BlockOccupied => MovementStatus::Waiting,
                        _ => MovementStatus::Failed,
                    };
                    result
                }
            };
            state.last_result = Some(result);
            dispatches.push(Dispatch {
                movement: entry.id.clone(),
                locomotive: request.locomotive,
                route: request.route,
                result,
            });
        }

        // Grants are the only dispatch decisions that change railway state.
        if !commands.is_empty() {
            railway = self.simulation.state();
        }
        TimetableStep {
            sequence,
            dispatches,
            commands,
            acknowledgements,
            state: self.state(railway),
        }
    }

    fn observe_arrivals(&mut self, railway: &ShuntingState) {
        for (movement, state) in self.schedule.iter().zip(&mut self.progress) {
            if state.status != MovementStatus::Running {
                continue;
            }
            if railway.locomotives.iter().any(|observation| {
                observation.id == movement.entry.locomotive
                    && observation.block == movement.destination
                    && observation.active_route.is_none()
                    && observation.speed_mm_per_tick == 0
            }) {
                // The shared simulator drops the active route only at a
                // contained stop after the train's tail has cleared.
                state.status = MovementStatus::Completed;
                state.arrived_tick = Some(railway.tick);
            }
        }
    }

    fn state(&self, railway: ShuntingState) -> TimetableState {
        TimetableState {
            railway,
            movements: self
                .schedule
                .iter()
                .zip(&self.progress)
                .map(|(movement, state)| (movement.entry.id.clone(), state.clone()))
                .collect(),
        }
    }
}
