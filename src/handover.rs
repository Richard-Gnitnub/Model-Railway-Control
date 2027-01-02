//! Deterministic throttle leases over the route-locked railway simulation.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

mod brake_test;
mod cab_controls;
mod route_signals;
mod running;
mod session_recovery;
mod xo3;

pub use brake_test::{BrakeFeedback, BrakeTestMode, BrakeTestObservation, BrakeTestStage};
use cab_controls::CabControls;
pub use cab_controls::{CabAws, CabControlsObservation, CabReverser};
use route_signals::RouteSignal;
pub use route_signals::{
    RouteSignalConfig, RouteSignalObservation, RouteSignalPointObservation, RouteSignalProof,
};
pub use running::RunningHead;
use session_recovery::SessionRecovery;
pub use session_recovery::{SessionRecoveryHold, SessionRecoveryReason};
use xo3::Xo3Fault;
pub use xo3::{Xo3ApproachLoss, Xo3End, Xo3Phase, Xo3Snapshot};

use crate::{
    passing_loop::{PointPosition, RouteRequest},
    shunting::{
        CabDriveDemand, Direction, ShuntingCommand, ShuntingDecision, ShuntingEvent,
        ShuntingLocomotive, ShuntingResult, ShuntingState, ShuntingTrack, Simulation, WagonConfig,
        with_wagon_simulation,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signal: Option<SignalConfig>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub route_signals: Vec<RouteSignalConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub point_proof: Option<PointProofConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wagon: Option<WagonConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brake_test: Option<BrakeTestMode>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub separation_recovery: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PointProofConfig {
    pub point: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SignalConfig {
    pub id: String,
    pub approach_block: String,
    pub protected_block: String,
    pub route: String,
    pub locomotive: String,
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
    ReserveWagonPickup {
        request: RouteRequest,
    },
    Reverse {
        locomotive: String,
    },
    UncoupleWagon {
        locomotive: String,
    },
    CoupleWagon {
        locomotive: String,
    },
    SampleBrakeTest {
        test_id: usize,
        sample_id: u64,
        feedback: BrakeFeedback,
    },
    RetryBrakeTest {
        test_id: usize,
    },
    WithdrawWagonPickup {
        request: RouteRequest,
    },
    TrainSeparated {
        locomotive: String,
    },
    ConfirmSeparationContact {
        locomotive: String,
    },
    RecoupleSeparatedWagon {
        locomotive: String,
    },
    AcknowledgeSeparationRecovery {
        locomotive: String,
    },
    AcknowledgeBrakeRetest {
        locomotive: String,
        test_id: usize,
    },
    SidingDetectorSample {
        block: String,
        reported: SidingDetectorOccupancy,
        sample_id: u64,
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
    ManualSand {
        locomotive: String,
        client: String,
        epoch: u64,
        enabled: bool,
    },
    CabDrive {
        locomotive: String,
        client: String,
        epoch: u64,
        drive: CabDriveDemand,
    },
    CabReverser {
        locomotive: String,
        client: String,
        epoch: u64,
        reverser: CabReverser,
    },
    CabHorn {
        locomotive: String,
        client: String,
        epoch: u64,
    },
    CabAwsWarning {
        locomotive: String,
    },
    CabAwsAcknowledge {
        locomotive: String,
        client: String,
        epoch: u64,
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
    DetectorLost {
        block: String,
    },
    RestartRecovery {
        block: String,
    },
    HoldSession {
        reason: SessionRecoveryReason,
    },
    SessionCabDisconnected {
        client: String,
    },
    SampleSessionRecovery {
        hold_id: usize,
        sample_id: u64,
    },
    AcknowledgeSessionRecovery {
        hold_id: usize,
    },
    DetectorFresh {
        block: String,
    },
    AcknowledgeDetector {
        block: String,
    },
    PointFeedbackFailed {
        point: String,
    },
    RestorePointFeedback {
        point: String,
    },
    AcknowledgePointProof {
        point: String,
    },
    StartXo3Drill {},
    RestoreXo3Feedback {},
    ReconnectXo3Jammed {},
    ReconnectXo3Conflict {},
    CorrectXo3Contacts {
        epoch: u64,
    },
    ClearXo3Jam {
        epoch: u64,
    },
    TestStaleXo3Feedback {},
    AcknowledgeXo3 {
        epoch: u64,
        sample_tick: u64,
    },
    AcknowledgeXo3WithLoss {
        epoch: u64,
        sample_tick: u64,
    },
    RouteSignalFeedbackLost {
        signal: String,
    },
    RestoreRouteSignalFeedback {
        signal: String,
    },
    AcknowledgeRouteSignal {
        signal: String,
    },
    EmergencyStop {},
    ResetEmergencyStop {
        stop_id: usize,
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
    EmergencyStopActive,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed_limit_mm_per_tick: Option<u32>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detector_hold: Option<DetectorHold>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub recovery_required: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_recovery: Option<SessionRecoveryHold>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emergency_stop: Option<EmergencyStopState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emergency_stop_id: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signal: Option<SignalObservation>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub route_signals: Vec<RouteSignalObservation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xo3: Option<Xo3Snapshot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub point_proof: Option<PointProofObservation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub siding_detector: Option<SidingDetectorObservation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub siding_recovery: Option<SidingRecoveryObservation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub separation_recovery: Option<SeparationRecoveryObservation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brake_test: Option<BrakeTestObservation>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub cab_controls: BTreeMap<String, CabControlsObservation>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SidingRecoveryObservation {
    pub standstill_verified: bool,
    pub fresh_occupied: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SeparationRecoveryObservation {
    pub locomotive: String,
    pub standstill_verified: bool,
    pub fresh_occupied: bool,
    pub contact_confirmed: bool,
    pub recoupled: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SidingDetectorObservation {
    pub block: String,
    pub reported: SidingDetectorOccupancy,
    pub sample_id: u64,
    pub disagreement: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SidingDetectorOccupancy {
    Clear,
    Occupied,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PointProofObservation {
    pub point: String,
    pub commanded: PointPosition,
    pub observed: Option<PointPosition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_tick: Option<u64>,
    pub status: PointProofStatus,
    pub holds_movement: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PointProofStatus {
    Proved,
    Disagreement,
    AwaitingAcknowledgement,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SignalObservation {
    pub id: String,
    pub approach_block: String,
    pub protected_block: String,
    pub locomotive: String,
    pub aspect: SignalAspect,
    pub holds_movement: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clear_sample_tick: Option<u64>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SignalAspect {
    Red,
    Yellow,
    Green,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EmergencyStopState {
    Stopping,
    StandstillVerified,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DetectorHold {
    pub block: String,
    pub status: DetectorStatus,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DetectorStatus {
    Unknown,
    AwaitingAcknowledgement,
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
    let wagon = scenario.wagon.as_ref();
    if scenario.brake_test.is_some() && wagon.is_none() {
        return Err("A pickup brake test requires a wagon.".to_owned());
    }
    if scenario.brake_test == Some(BrakeTestMode::Retest) && !scenario.separation_recovery {
        return Err("A brake retest requires separation recovery.".to_owned());
    }
    with_wagon_simulation(
        &scenario.handover,
        &scenario.locomotives,
        wagon,
        |mut simulation| {
            if let Some(config) = &scenario.signal {
                if config.id.trim().is_empty() {
                    return Err("a signal needs a nonblank identifier".to_owned());
                }
                if simulation.control_observation(&config.locomotive).is_none() {
                    return Err(format!(
                        "signal {} refers to an unknown locomotive",
                        config.id
                    ));
                }
                if !simulation.route_uses_signal(
                    &config.route,
                    &config.approach_block,
                    &config.protected_block,
                ) {
                    return Err(format!(
                        "signal {} must protect adjacent blocks on its configured route",
                        config.id
                    ));
                }
            }
            let route_signals = RouteSignal::configure(&scenario.route_signals, &simulation)?;
            running::validate(scenario, &simulation)?;
            running::position_berths(scenario, &mut simulation)?;
            let point_proof = scenario
                .point_proof
                .as_ref()
                .map(|config| {
                    let position = simulation.point_position(&config.point).ok_or_else(|| {
                        format!("point proof refers to unknown point {}", config.point)
                    })?;
                    Ok::<_, String>(PointProof {
                        point: config.point.clone(),
                        sample: Some(PointSample {
                            position,
                            tick: simulation.tick(),
                        }),
                        status: PointProofStatus::Proved,
                    })
                })
                .transpose()?;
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
            let mut session = Session {
                simulation,
                leases,
                sequence: 0,
                cab_controls: BTreeMap::new(),
                detector_hold: None,
                detector_recovery_required: false,
                emergency_stop: None,
                last_emergency_reset: 0,
                signal: scenario.signal.clone().map(|config| Signal {
                    config,
                    clear_sample_tick: None,
                }),
                route_signals,
                xo3: None,
                point_proof,
                siding_detector: None,
                siding_recovery: None,
                separation_recovery_enabled: scenario.separation_recovery,
                separation_recovery: None,
                brake_test_mode: scenario.brake_test,
                brake_test: None,
                session_recovery: SessionRecovery::default(),
            };
            session.observe_route_signals();
            run(&mut session)
        },
    )?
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

enum RouteMovement {
    Running,
    WagonPickup,
    WagonWithdrawal,
}

pub struct Session<'a> {
    simulation: Simulation<'a>,
    leases: BTreeMap<String, Authority>,
    sequence: usize,
    cab_controls: BTreeMap<String, CabControls>,
    detector_hold: Option<DetectorHold>,
    detector_recovery_required: bool,
    emergency_stop: Option<(usize, EmergencyStopState)>,
    last_emergency_reset: usize,
    signal: Option<Signal>,
    route_signals: Vec<RouteSignal>,
    xo3: Option<Xo3Snapshot>,
    point_proof: Option<PointProof>,
    siding_detector: Option<SidingDetectorObservation>,
    siding_recovery: Option<SidingRecovery>,
    separation_recovery_enabled: bool,
    separation_recovery: Option<SeparationRecovery>,
    brake_test_mode: Option<BrakeTestMode>,
    brake_test: Option<BrakeTestObservation>,
    session_recovery: SessionRecovery,
}

struct SidingRecovery {
    sample_floor: u64,
    standstill_verified: bool,
}

struct SeparationRecovery {
    locomotive: String,
    sample_floor: u64,
    verify_after_tick: u64,
    restarting: bool,
    stage: SeparationStage,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SeparationStage {
    AwaitingContact,
    ContactConfirmed,
    Recoupled,
}

struct Signal {
    config: SignalConfig,
    clear_sample_tick: Option<u64>,
}

struct PointProof {
    point: String,
    sample: Option<PointSample>,
    status: PointProofStatus,
}

#[derive(Clone, Copy)]
struct PointSample {
    position: PointPosition,
    tick: u64,
}

impl Session<'_> {
    pub(crate) fn sequence(&self) -> usize {
        self.sequence
    }

    pub(crate) fn last_emergency_reset(&self) -> usize {
        self.last_emergency_reset
    }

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
                        speed_limit_mm_per_tick: if self.route_signal_holds(locomotive)
                            || self.aws_brake_demand(locomotive)
                        {
                            Some(0)
                        } else if let Some(limit) = self.simulation.signal_speed_limit(locomotive) {
                            Some(limit)
                        } else if observed.profiled_motion
                            || observed.restricted_pickup
                            || observed.train_separated
                        {
                            observed.speed_limit_mm_per_tick
                        } else {
                            None
                        },
                    },
                )
            })
            .collect();
        HandoverState {
            railway: self.simulation.state(),
            brake_test: self.brake_test.clone(),
            cab_controls: self
                .cab_controls
                .iter()
                .map(|(id, cab)| (id.clone(), cab.observe(self.simulation.tick())))
                .collect(),
            leases,
            detector_hold: self.detector_hold.clone(),
            recovery_required: self.recovery_required(),
            session_recovery: self.session_recovery.hold.clone(),
            emergency_stop: self.emergency_stop.map(|(_, state)| state),
            emergency_stop_id: self.emergency_stop.map(|(id, _)| id),
            signal: self.signal.as_ref().map(|signal| {
                let config = &signal.config;
                let approaching = self.signal_entrance(config).is_some();
                let green = approaching && self.signal_route_is_proven(signal);
                SignalObservation {
                    id: config.id.clone(),
                    approach_block: config.approach_block.clone(),
                    protected_block: config.protected_block.clone(),
                    locomotive: config.locomotive.clone(),
                    aspect: if green {
                        SignalAspect::Green
                    } else {
                        SignalAspect::Red
                    },
                    holds_movement: approaching && !green,
                    clear_sample_tick: signal.clear_sample_tick,
                }
            }),
            route_signals: self.route_signal_observations(),
            xo3: self.xo3.clone(),
            point_proof: self
                .point_proof
                .as_ref()
                .map(|proof| PointProofObservation {
                    point: proof.point.clone(),
                    commanded: self
                        .simulation
                        .point_position(&proof.point)
                        .expect("a proved point is configured on the track"),
                    observed: proof.sample.map(|sample| sample.position),
                    observed_tick: proof.sample.map(|sample| sample.tick),
                    status: proof.status,
                    holds_movement: !self.point_proof_is_proven(proof),
                }),
            siding_detector: self.siding_detector.clone(),
            siding_recovery: self.siding_recovery.as_ref().map(|recovery| {
                SidingRecoveryObservation {
                    standstill_verified: recovery.standstill_verified,
                    fresh_occupied: self.fresh_siding_occupied(recovery),
                }
            }),
            separation_recovery: self.separation_recovery.as_ref().map(|recovery| {
                SeparationRecoveryObservation {
                    locomotive: recovery.locomotive.clone(),
                    standstill_verified: self.separation_route_at_standstill(recovery).is_some(),
                    fresh_occupied: self.fresh_separation_occupied(recovery),
                    contact_confirmed: recovery.stage != SeparationStage::AwaitingContact,
                    recoupled: recovery.stage == SeparationStage::Recoupled,
                }
            }),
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
                        .map(|request| self.reserve(request, RouteMovement::Running, &mut effects)),
                );
                None
            }
            HandoverEvent::ReserveWagonPickup { request } => {
                route_decisions.push(self.reserve(
                    request,
                    RouteMovement::WagonPickup,
                    &mut effects,
                ));
                None
            }
            HandoverEvent::Reverse { locomotive } => {
                let rejection = if self.emergency_stop.is_some() {
                    Some(ShuntingResult::EmergencyStopActive)
                } else if self.recovery_required() {
                    Some(ShuntingResult::RecoveryRequired)
                } else {
                    self.held_by_operator(locomotive)
                        .then_some(ShuntingResult::LocomotiveBusy)
                };
                if let Some(result) = rejection {
                    route_decisions.push(ShuntingDecision {
                        locomotive: locomotive.clone(),
                        route: None,
                        result,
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
            HandoverEvent::UncoupleWagon { locomotive } => Some(self.uncouple_wagon(locomotive)),
            HandoverEvent::CoupleWagon { locomotive } => Some(self.couple_wagon(locomotive)),
            HandoverEvent::SampleBrakeTest {
                test_id,
                sample_id,
                feedback,
            } => Some(self.sample_brake_test(*test_id, *sample_id, *feedback)),
            HandoverEvent::RetryBrakeTest { test_id } => Some(self.retry_brake_test(*test_id)),
            HandoverEvent::WithdrawWagonPickup { request } => {
                let decision = self.reserve(request, RouteMovement::WagonWithdrawal, &mut effects);
                if decision.result == ShuntingResult::Granted
                    && let Some(test) = &mut self.brake_test
                {
                    test.withdrawn = true;
                }
                route_decisions.push(decision);
                None
            }
            HandoverEvent::TrainSeparated { locomotive } => {
                Some(self.separate_train(locomotive, &mut effects))
            }
            HandoverEvent::ConfirmSeparationContact { locomotive } => {
                Some(self.confirm_separation_contact(locomotive))
            }
            HandoverEvent::RecoupleSeparatedWagon { locomotive } => {
                Some(self.recouple_separated_wagon(locomotive))
            }
            HandoverEvent::AcknowledgeSeparationRecovery { locomotive } => {
                Some(self.acknowledge_separation_recovery(locomotive, None))
            }
            HandoverEvent::AcknowledgeBrakeRetest {
                locomotive,
                test_id,
            } => Some(self.acknowledge_separation_recovery(locomotive, Some(*test_id))),
            HandoverEvent::SidingDetectorSample {
                block,
                reported,
                sample_id,
            } => Some(self.sample_siding_detector(block, *reported, *sample_id)),
            HandoverEvent::Tick {} => {
                self.protect_movements(&mut effects);
                self.advance_tick();
                self.advance_aws(&mut effects);
                None
            }
            HandoverEvent::Acquire { locomotive, client } => Some(self.acquire(locomotive, client)),
            HandoverEvent::Release {
                locomotive,
                client,
                epoch,
            } => Some(self.release(locomotive, client, *epoch, &mut effects)),
            HandoverEvent::ManualSpeed {
                locomotive,
                client,
                epoch,
                speed_step,
            } => Some(self.manual_speed(locomotive, client, *epoch, *speed_step, &mut effects)),
            HandoverEvent::ManualSand {
                locomotive,
                client,
                epoch,
                enabled,
            } => Some(self.manual_sand(locomotive, client, *epoch, *enabled)),
            HandoverEvent::CabDrive {
                locomotive,
                client,
                epoch,
                drive,
            } => Some(self.cab_drive(locomotive, client, *epoch, *drive, &mut effects)),
            HandoverEvent::CabReverser {
                locomotive,
                client,
                epoch,
                reverser,
            } => Some(self.cab_reverser(locomotive, client, *epoch, *reverser)),
            HandoverEvent::CabHorn {
                locomotive,
                client,
                epoch,
            } => Some(self.cab_horn(locomotive, client, *epoch)),
            HandoverEvent::CabAwsWarning { locomotive } => Some(self.warn_aws(locomotive)),
            HandoverEvent::CabAwsAcknowledge {
                locomotive,
                client,
                epoch,
            } => Some(self.acknowledge_aws(locomotive, client, *epoch)),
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
            HandoverEvent::DetectorLost { block } => Some(self.lose_detector(block, &mut effects)),
            HandoverEvent::RestartRecovery { block } => {
                Some(self.restart_recovery(block, &mut effects))
            }
            HandoverEvent::HoldSession { reason } => Some(self.hold_session(*reason, &mut effects)),
            HandoverEvent::SessionCabDisconnected { client } => {
                if self.leases.values().any(|lease| {
                    lease.owner == Owner::Manual && lease.client.as_deref() == Some(client)
                }) {
                    self.hold_session(SessionRecoveryReason::CabDisconnected, &mut effects);
                }
                Some(Outcome::Disconnected)
            }
            HandoverEvent::SampleSessionRecovery { hold_id, sample_id } => {
                Some(self.sample_session_recovery(*hold_id, *sample_id))
            }
            HandoverEvent::AcknowledgeSessionRecovery { hold_id } => {
                Some(self.acknowledge_session_recovery(*hold_id))
            }
            HandoverEvent::DetectorFresh { block } => Some(self.refresh_detector(block)),
            HandoverEvent::AcknowledgeDetector { block } => Some(self.acknowledge_detector(block)),
            HandoverEvent::PointFeedbackFailed { point } => Some(self.fail_point_feedback(point)),
            HandoverEvent::RestorePointFeedback { point } => {
                Some(self.restore_point_feedback(point))
            }
            HandoverEvent::AcknowledgePointProof { point } => {
                Some(self.acknowledge_point_proof(point))
            }
            HandoverEvent::StartXo3Drill {} => Some(self.start_xo3_drill()),
            HandoverEvent::RestoreXo3Feedback {} => Some(self.restore_xo3_feedback(None)),
            HandoverEvent::ReconnectXo3Jammed {} => {
                Some(self.restore_xo3_feedback(Some(Xo3Fault::Jam)))
            }
            HandoverEvent::ReconnectXo3Conflict {} => {
                Some(self.restore_xo3_feedback(Some(Xo3Fault::ContactConflict)))
            }
            HandoverEvent::CorrectXo3Contacts { epoch } => {
                Some(self.repair_xo3(*epoch, Xo3Fault::ContactConflict))
            }
            HandoverEvent::ClearXo3Jam { epoch } => Some(self.repair_xo3(*epoch, Xo3Fault::Jam)),
            HandoverEvent::TestStaleXo3Feedback {} => Some(self.test_stale_xo3_feedback()),
            HandoverEvent::AcknowledgeXo3 { epoch, sample_tick } => {
                Some(self.acknowledge_xo3(*epoch, *sample_tick))
            }
            HandoverEvent::AcknowledgeXo3WithLoss { epoch, sample_tick } => {
                Some(self.acknowledge_xo3_with_loss(*epoch, *sample_tick))
            }
            HandoverEvent::RouteSignalFeedbackLost { signal } => {
                Some(self.lose_route_signal_feedback(signal))
            }
            HandoverEvent::RestoreRouteSignalFeedback { signal } => {
                Some(self.restore_route_signal_feedback(signal))
            }
            HandoverEvent::AcknowledgeRouteSignal { signal } => {
                Some(self.acknowledge_route_signal(signal))
            }
            HandoverEvent::EmergencyStop {} => Some(self.latch_emergency_stop(&mut effects)),
            HandoverEvent::ResetEmergencyStop { stop_id } => {
                Some(self.reset_emergency_stop(*stop_id))
            }
        };
        self.update_xo3(matches!(event, HandoverEvent::Tick {}));
        self.observe_route_signals();
        self.protect_movements(&mut effects);
        self.reconcile_brake_test();
        HandoverStep {
            sequence: self.sequence,
            route_decisions,
            outcome,
            commands: effects.commands,
            acknowledgements: effects.acknowledgements,
            state: self.state(),
        }
    }

    fn advance_tick(&mut self) {
        let protected = self.signal.as_ref().and_then(|signal| {
            let entrance = self.signal_entrance(&signal.config)?;
            (!self.signal_route_is_proven(signal))
                .then_some((signal.config.locomotive.as_str(), entrance))
        });
        let unproved = self.point_proof.as_ref().and_then(|proof| {
            let owner = self.unproved_point_owner(proof)?;
            let entrance = self.simulation.approaching_point(owner, &proof.point)?;
            Some((owner, entrance))
        });
        let release_arrivals = self.emergency_stop.is_none() && !self.recovery_required();
        let route_signals = self.route_signal_barriers();
        let held_block = self.detector_hold.as_ref().map(|hold| hold.block.as_str());
        if protected.is_some()
            || unproved.is_some()
            || held_block.is_some()
            || !route_signals.is_empty()
        {
            let unproved = unproved.map(|(owner, entrance)| (owner.to_owned(), entrance));
            let mut barriers = vec![
                protected,
                unproved
                    .as_ref()
                    .map(|(owner, entrance)| (owner.as_str(), *entrance)),
            ];
            barriers.extend(
                route_signals
                    .iter()
                    .map(|(owner, entrance)| Some((owner.as_str(), *entrance))),
            );
            self.simulation
                .advance_movements(release_arrivals, &barriers, held_block);
        } else if !release_arrivals {
            self.simulation.advance_tick_holding_routes();
        } else {
            self.simulation.advance_tick();
        }
        self.sample_point_feedback();
        self.sample_signal_feedback();
        if !release_arrivals {
            let standstill_verified = self.all_stopped_and_reconciled();
            if let Some((_, state)) = &mut self.emergency_stop {
                *state = if standstill_verified {
                    EmergencyStopState::StandstillVerified
                } else {
                    EmergencyStopState::Stopping
                };
            }
            if let Some(recovery) = &mut self.siding_recovery {
                recovery.standstill_verified = standstill_verified;
            }
        }
    }

    fn recovery_required(&self) -> bool {
        self.other_recovery_required() || self.retest_restart()
    }

    fn retest_restart(&self) -> bool {
        self.separation_recovery
            .as_ref()
            .is_some_and(|recovery| recovery.restarting)
    }

    fn other_recovery_required(&self) -> bool {
        self.detector_recovery_required
            || self.siding_recovery.is_some()
            || self.session_recovery.hold.is_some()
    }

    fn signal_entrance(&self, config: &SignalConfig) -> Option<u64> {
        self.simulation.approaching_signal(
            &config.locomotive,
            &config.route,
            &config.approach_block,
            &config.protected_block,
        )
    }

    fn signal_feedback_is_proven(&self, signal: &Signal) -> bool {
        self.emergency_stop.is_none()
            && !self.recovery_required()
            && self.detector_hold.is_none()
            && signal.clear_sample_tick == Some(self.simulation.tick())
            && self
                .simulation
                .block_is_clear(&signal.config.protected_block)
                == Some(true)
    }

    fn signal_route_is_proven(&self, signal: &Signal) -> bool {
        self.signal_feedback_is_proven(signal)
            && !self.point_holds_movement(&signal.config.locomotive)
            && self
                .simulation
                .control_observation(&signal.config.locomotive)
                .is_some_and(|observed| observed.route_locked && observed.position_reconciled)
    }

    fn signal_holds_movement(&self, locomotive: &str) -> bool {
        self.signal.as_ref().is_some_and(|signal| {
            signal.config.locomotive == locomotive
                && self.signal_entrance(&signal.config).is_some()
                && !self.signal_route_is_proven(signal)
        })
    }

    fn protect_movements(&mut self, effects: &mut Effects) {
        self.protect_unproved_point(effects);
        self.protect_red_signal(effects);
        self.protect_route_signals(effects);
    }

    fn sample_signal_feedback(&mut self) {
        if let Some(signal) = &mut self.signal {
            let block = &signal.config.protected_block;
            let unknown = self
                .detector_hold
                .as_ref()
                .is_some_and(|hold| hold.block == *block && hold.status == DetectorStatus::Unknown);
            signal.clear_sample_tick = (!unknown
                && self.simulation.block_is_clear(block) == Some(true))
            .then_some(self.simulation.tick());
        }
    }

    fn protect_red_signal(&mut self, effects: &mut Effects) {
        let Some(signal) = &self.signal else {
            return;
        };
        let locomotive = &signal.config.locomotive;
        if self.signal_entrance(&signal.config).is_some()
            && !self.signal_route_is_proven(signal)
            && self
                .simulation
                .control_observation(locomotive)
                .is_some_and(|observed| observed.requested_speed_mm_per_tick != 0)
        {
            effects.record(
                self.simulation
                    .set_handover_speed(locomotive, 0)
                    .expect("the approaching train has an active route"),
            );
        }
    }

    fn point_sample_matches(&self, proof: &PointProof) -> bool {
        proof.sample.is_some_and(|sample| {
            sample.tick == self.simulation.tick()
                && Some(sample.position) == self.simulation.point_position(&proof.point)
        })
    }

    fn point_proof_is_proven(&self, proof: &PointProof) -> bool {
        proof.status == PointProofStatus::Proved && self.point_sample_matches(proof)
    }

    fn unproved_point_owner(&self, proof: &PointProof) -> Option<&str> {
        if self.point_proof_is_proven(proof) {
            return None;
        }
        self.simulation.point_lock_owner(&proof.point)
    }

    fn point_holds_movement(&self, locomotive: &str) -> bool {
        self.point_proof
            .as_ref()
            .is_some_and(|proof| self.unproved_point_owner(proof) == Some(locomotive))
    }

    fn sample_point_feedback(&mut self) {
        if let Some(proof) = &mut self.point_proof
            && proof.status != PointProofStatus::Disagreement
        {
            // A healthy virtual actuator follows the command and reports its
            // end position. A failed one leaves its separate sample latched.
            proof.sample = self
                .simulation
                .point_position(&proof.point)
                .map(|position| PointSample {
                    position,
                    tick: self.simulation.tick(),
                });
        }
    }

    fn protect_unproved_point(&mut self, effects: &mut Effects) {
        if let Some(locomotive) = self
            .point_proof
            .as_ref()
            .and_then(|proof| self.unproved_point_owner(proof))
            .map(str::to_owned)
            && self
                .simulation
                .control_observation(&locomotive)
                .is_some_and(|observed| observed.requested_speed_mm_per_tick != 0)
        {
            effects.record(
                self.simulation
                    .set_handover_speed(&locomotive, 0)
                    .expect("the point lock owner has an active route"),
            );
        }
    }

    fn fail_point_feedback(&mut self, point: &str) -> Outcome {
        let Some(proof) = self
            .point_proof
            .as_mut()
            .filter(|proof| proof.point == point)
        else {
            return Outcome::NoAuthority;
        };
        if self
            .simulation
            .point_lock_owner(point)
            .is_some_and(|owner| self.simulation.approaching_point(owner, point).is_none())
        {
            return Outcome::NoAuthority;
        }
        let commanded = self
            .simulation
            .point_position(point)
            .expect("a configured point");
        proof.sample = Some(PointSample {
            position: match commanded {
                PointPosition::Normal => PointPosition::Reverse,
                PointPosition::Reverse => PointPosition::Normal,
            },
            tick: self.simulation.tick(),
        });
        proof.status = PointProofStatus::Disagreement;
        if let Some(hold) = &mut self.session_recovery.hold {
            hold.points_ready = false;
        }
        Outcome::Applied
    }

    fn restore_point_feedback(&mut self, point: &str) -> Outcome {
        let Some(proof) = self
            .point_proof
            .as_mut()
            .filter(|proof| proof.point == point)
        else {
            return Outcome::NoAuthority;
        };
        if proof.status != PointProofStatus::Disagreement {
            return Outcome::Unreconciled;
        }
        proof.status = PointProofStatus::AwaitingAcknowledgement;
        self.sample_point_feedback();
        Outcome::Applied
    }

    fn acknowledge_point_proof(&mut self, point: &str) -> Outcome {
        let Some(proof) = self
            .point_proof
            .as_ref()
            .filter(|proof| proof.point == point)
        else {
            return Outcome::NoAuthority;
        };
        if proof.status != PointProofStatus::AwaitingAcknowledgement
            || !self.point_sample_matches(proof)
            || self
                .simulation
                .point_lock_owner(point)
                .is_some_and(|owner| !self.stopped_and_reconciled(owner))
        {
            return Outcome::Unreconciled;
        }
        self.point_proof
            .as_mut()
            .expect("a configured point")
            .status = PointProofStatus::Proved;
        Outcome::Applied
    }

    fn latch_emergency_stop(&mut self, effects: &mut Effects) -> Outcome {
        if self.emergency_stop.is_none() {
            self.emergency_stop = Some((self.sequence, EmergencyStopState::Stopping));
            self.stop_all_movements(effects);
        }
        Outcome::Applied
    }

    fn reset_emergency_stop(&mut self, stop_id: usize) -> Outcome {
        match self.emergency_stop.filter(|(id, _)| *id == stop_id) {
            Some((_, EmergencyStopState::StandstillVerified))
                if self.all_stopped_and_reconciled() =>
            {
                self.emergency_stop = None;
                self.last_emergency_reset = self.sequence;
                Outcome::Applied
            }
            Some(_) => Outcome::Unreconciled,
            None => Outcome::NoAuthority,
        }
    }

    fn stop_all_movements(&mut self, effects: &mut Effects) {
        for locomotive in self.leases.keys() {
            self.simulation.set_sand(locomotive, false);
            if let Some(cab) = self.cab_controls.get_mut(locomotive) {
                cab.reset_drive();
            }
            self.simulation.set_cab_drive(locomotive, None);
            let observed = self
                .simulation
                .control_observation(locomotive)
                .expect("each lease has a locomotive");
            if observed.requested_speed_mm_per_tick != 0
                || observed.observation.speed_mm_per_tick != 0
            {
                effects.record(
                    self.simulation
                        .set_handover_speed(locomotive, 0)
                        .expect("a moving locomotive has an active route"),
                );
            }
        }
    }

    fn held_by_operator(&self, locomotive: &str) -> bool {
        self.leases
            .get(locomotive)
            .is_some_and(|lease| lease.owner != Owner::Automation)
    }

    fn detector_holds_route(&self, route: &str) -> bool {
        self.detector_hold
            .as_ref()
            .is_some_and(|hold| self.simulation.route_uses_block(route, &hold.block))
            || self.siding_detector.as_ref().is_some_and(|detector| {
                detector.disagreement && self.simulation.route_uses_block(route, &detector.block)
            })
    }

    fn reserve(
        &mut self,
        request: &RouteRequest,
        movement: RouteMovement,
        effects: &mut Effects,
    ) -> ShuntingDecision {
        let result = if self.emergency_stop.is_some() {
            ShuntingResult::EmergencyStopActive
        } else if self.recovery_required() {
            ShuntingResult::RecoveryRequired
        } else if self
            .simulation
            .route_conflicts_with_separation(&request.route)
        {
            ShuntingResult::RouteConflict
        } else if self.held_by_operator(&request.locomotive) {
            ShuntingResult::LocomotiveBusy
        } else if self.detector_holds_route(&request.route) {
            ShuntingResult::DetectorHeld
        } else if self.point_proof.as_ref().is_some_and(|proof| {
            !self.point_proof_is_proven(proof)
                && self
                    .simulation
                    .route_point_position(&request.route, &proof.point)
                    .is_some()
        }) {
            ShuntingResult::PointProofHeld
        } else if self.signal.as_ref().is_some_and(|signal| {
            let config = &signal.config;
            (request.route != config.route || request.locomotive != config.locomotive)
                && self.simulation.route_uses_signal(
                    &request.route,
                    &config.approach_block,
                    &config.protected_block,
                )
        }) {
            ShuntingResult::SignalHeld
        } else if let Ok(signal_limit) = self.booked_signal_limit(request) {
            let start_stopped = signal_limit.is_some()
                || self.signal.as_ref().is_some_and(|signal| {
                    request.route == signal.config.route && !self.signal_feedback_is_proven(signal)
                })
                || self.point_proof.as_ref().is_some_and(|proof| {
                    self.simulation
                        .route_point_position(&request.route, &proof.point)
                        .is_some_and(|position| {
                            proof
                                .sample
                                .is_none_or(|sample| sample.position != position)
                        })
                });
            let reserved = match movement {
                RouteMovement::Running => self.reserve_running(request, start_stopped),
                RouteMovement::WagonPickup => self
                    .simulation
                    .reserve_wagon_pickup(request, start_stopped)
                    .map(Some),
                RouteMovement::WagonWithdrawal
                    if !self.brake_test_permits_withdrawal(&request.locomotive) =>
                {
                    Err(ShuntingResult::LocomotiveBusy)
                }
                RouteMovement::WagonWithdrawal => self
                    .simulation
                    .withdraw_wagon_pickup(request, start_stopped)
                    .map(|(direction, speed)| {
                        effects.record((direction.clone(), direction));
                        Some(speed)
                    }),
            };
            match reserved {
                Ok(pair) => {
                    if let Some(limit) = signal_limit {
                        self.simulation.restrict_signal_speed(
                            &request.locomotive,
                            limit.speed,
                            limit.braking,
                        );
                    }
                    self.apply_stop_target(request);
                    if let Some(command) = pair {
                        effects.record(command);
                    }
                    self.sample_point_feedback();
                    ShuntingResult::Granted
                }
                Err(result) => result,
            }
        } else {
            ShuntingResult::SignalHeld
        };
        ShuntingDecision {
            locomotive: request.locomotive.clone(),
            route: Some(request.route.clone()),
            result,
        }
    }

    fn uncouple_wagon(&mut self, locomotive: &str) -> Outcome {
        let Some(lease) = self.leases.get(locomotive) else {
            return Outcome::UnknownLocomotive;
        };
        if self.emergency_stop.is_some() {
            return Outcome::EmergencyStopActive;
        }
        if self.recovery_required() || lease.owner != Owner::Automation {
            return Outcome::NoAuthority;
        }
        let observed = self
            .simulation
            .control_observation(locomotive)
            .expect("each lease has a locomotive");
        if !observed.position_reconciled
            || observed.observation.active_route.is_some()
            || observed.requested_speed_mm_per_tick != 0
            || observed.observation.speed_mm_per_tick != 0
            || self
                .detector_hold
                .as_ref()
                .is_some_and(|hold| hold.block == observed.observation.block)
        {
            return Outcome::Unreconciled;
        }

        if self.simulation.uncouple_wagon(locomotive) {
            Outcome::Applied
        } else {
            Outcome::NoAuthority
        }
    }

    fn couple_wagon(&mut self, locomotive: &str) -> Outcome {
        let Some(lease) = self.leases.get(locomotive) else {
            return Outcome::UnknownLocomotive;
        };
        if self.emergency_stop.is_some() {
            return Outcome::EmergencyStopActive;
        }
        if self.recovery_required() || lease.owner != Owner::Automation {
            return Outcome::NoAuthority;
        }
        let observed = self
            .simulation
            .control_observation(locomotive)
            .expect("each lease has a locomotive");
        let Some(route) = observed.observation.active_route.as_deref() else {
            return Outcome::NoAuthority;
        };
        if !observed.restricted_pickup {
            return Outcome::NoAuthority;
        }
        if !observed.position_reconciled
            || !observed.route_locked
            || observed.requested_speed_mm_per_tick != 0
            || observed.observation.speed_mm_per_tick != 0
            || self.detector_holds_route(route)
            || self.point_holds_movement(locomotive)
            || self.signal_holds_movement(locomotive)
        {
            return Outcome::Unreconciled;
        }

        if self.simulation.couple_wagon(locomotive) {
            if self.brake_test_mode.is_some() {
                self.begin_brake_test(locomotive, false);
            }
            Outcome::Applied
        } else {
            Outcome::Unreconciled
        }
    }

    fn separate_train(&mut self, locomotive: &str, effects: &mut Effects) -> Outcome {
        let Some(observed) = self.simulation.control_observation(locomotive) else {
            return Outcome::UnknownLocomotive;
        };
        if observed.train_separated || !observed.position_reconciled || !observed.route_locked {
            return Outcome::Unreconciled;
        }
        let Some(stop) = self.simulation.separate_wagon(locomotive) else {
            return Outcome::Unreconciled;
        };
        let lease = self.leases.get_mut(locomotive).expect("known locomotive");
        if lease.owner == Owner::Manual {
            lease.transition(Owner::Automation, None);
        }
        if self.brake_test_mode == Some(BrakeTestMode::Retest) {
            // The previous proof described a consist that no longer exists.
            self.brake_test = None;
        }
        if self.separation_recovery_enabled {
            self.separation_recovery = Some(SeparationRecovery {
                locomotive: locomotive.to_owned(),
                sample_floor: self
                    .siding_detector
                    .as_ref()
                    .map_or(0, |sample| sample.sample_id),
                verify_after_tick: self.simulation.tick(),
                restarting: false,
                stage: SeparationStage::AwaitingContact,
            });
        }
        effects.record(stop);
        Outcome::Applied
    }

    fn separation_route_at_standstill(&self, recovery: &SeparationRecovery) -> Option<String> {
        if self.simulation.tick() <= recovery.verify_after_tick
            || (recovery.restarting && !self.all_stopped_and_reconciled())
        {
            return None;
        }
        let observed = self.simulation.control_observation(&recovery.locomotive)?;
        if observed.train_separated
            && observed.position_reconciled
            && observed.route_locked
            && observed.requested_speed_mm_per_tick == 0
            && observed.observation.speed_mm_per_tick == 0
        {
            observed.observation.active_route
        } else {
            None
        }
    }

    fn separation_recovery_stage(&self, locomotive: &str) -> Result<SeparationStage, Outcome> {
        let Some(lease) = self.leases.get(locomotive) else {
            return Err(Outcome::UnknownLocomotive);
        };
        if self.emergency_stop.is_some() {
            return Err(Outcome::EmergencyStopActive);
        }
        // The retest may progress under its own restart hold. Independent
        // detector and session holds must still block it.
        if self.other_recovery_required() || lease.owner == Owner::Manual {
            return Err(Outcome::NoAuthority);
        }
        let Some(recovery) = self
            .separation_recovery
            .as_ref()
            .filter(|recovery| recovery.locomotive == locomotive)
        else {
            return Err(Outcome::NoAuthority);
        };
        let route = self
            .separation_route_at_standstill(recovery)
            .ok_or(Outcome::Unreconciled)?;
        if !self.fresh_separation_occupied(recovery)
            || self.detector_holds_route(&route)
            || self.point_holds_movement(locomotive)
            || self.signal_holds_movement(locomotive)
        {
            return Err(Outcome::Unreconciled);
        }
        Ok(recovery.stage)
    }

    fn confirm_separation_contact(&mut self, locomotive: &str) -> Outcome {
        match self.separation_recovery_stage(locomotive) {
            Ok(SeparationStage::AwaitingContact)
                if self.simulation.separation_coupler_contact(locomotive) =>
            {
                self.separation_recovery
                    .as_mut()
                    .expect("separation recovery is active")
                    .stage = SeparationStage::ContactConfirmed;
                Outcome::Applied
            }
            Ok(_) => Outcome::Unreconciled,
            Err(outcome) => outcome,
        }
    }

    fn recouple_separated_wagon(&mut self, locomotive: &str) -> Outcome {
        match self.separation_recovery_stage(locomotive) {
            Ok(SeparationStage::ContactConfirmed)
                if self.simulation.separation_coupler_contact(locomotive)
                    && self.simulation.recouple_separated_wagon(locomotive) =>
            {
                self.separation_recovery
                    .as_mut()
                    .expect("separation recovery is active")
                    .stage = SeparationStage::Recoupled;
                if self.brake_test_mode == Some(BrakeTestMode::Retest) {
                    self.begin_brake_test(locomotive, true);
                }
                Outcome::Applied
            }
            Ok(_) => Outcome::Unreconciled,
            Err(outcome) => outcome,
        }
    }

    fn acknowledge_separation_recovery(
        &mut self,
        locomotive: &str,
        test_id: Option<usize>,
    ) -> Outcome {
        let stage = match self.separation_recovery_stage(locomotive) {
            Ok(stage) => stage,
            Err(outcome) => return outcome,
        };
        if stage != SeparationStage::Recoupled
            || !self.brake_retest_permits_acknowledgement(locomotive, test_id)
            || !self.simulation.acknowledge_separation_recovery(locomotive)
        {
            return Outcome::Unreconciled;
        }
        if let Some(test) = &mut self.brake_test {
            test.withdrawn = true;
        }
        self.separation_recovery = None;
        Outcome::Applied
    }

    fn acquire(&mut self, locomotive: &str, client: &str) -> Outcome {
        let recovery_required = self.recovery_required() || self.brake_test_holds(locomotive);
        let Some(lease) = self.leases.get_mut(locomotive) else {
            return Outcome::UnknownLocomotive;
        };
        if client.trim().is_empty() {
            return Outcome::StaleLease;
        }
        if self.emergency_stop.is_some() {
            return Outcome::EmergencyStopActive;
        }
        if recovery_required {
            return Outcome::NoAuthority;
        }
        if lease.owner == Owner::Manual {
            return Outcome::AlreadyOwned;
        }
        let observed = self
            .simulation
            .control_observation(locomotive)
            .expect("each lease has a locomotive");
        if observed.train_separated {
            return Outcome::NoAuthority;
        }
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

    fn release(
        &mut self,
        locomotive: &str,
        client: &str,
        epoch: u64,
        effects: &mut Effects,
    ) -> Outcome {
        let Some(lease) = self.leases.get(locomotive) else {
            return Outcome::UnknownLocomotive;
        };
        if !lease.owns(Some(client), epoch) {
            return Outcome::StaleLease;
        }
        let observed = self
            .simulation
            .control_observation(locomotive)
            .expect("each lease has a locomotive");
        let cab_drive_engaged = self.simulation.cab_drive_engaged(locomotive);
        if !observed.position_reconciled
            || (!cab_drive_engaged
                && observed.requested_speed_mm_per_tick != observed.observation.speed_mm_per_tick)
            || (observed.observation.active_route.is_some() && !observed.route_locked)
            || self
                .cab_controls
                .get(locomotive)
                .is_some_and(CabControls::aws_pending)
        {
            return Outcome::Unreconciled;
        }
        if cab_drive_engaged {
            let outcome =
                self.apply_speed(locomotive, observed.observation.speed_mm_per_tick, effects);
            if outcome != Outcome::Applied {
                return outcome;
            }
        }
        self.leases
            .get_mut(locomotive)
            .expect("known locomotive")
            .transition(Owner::Automation, None);
        self.simulation.set_sand(locomotive, false);
        self.simulation.set_cab_drive(locomotive, None);
        if let Some(cab) = self.cab_controls.get_mut(locomotive) {
            cab.reset_drive();
        }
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
        if self.simulation.cab_drive_engaged(locomotive) && speed_step != 0 {
            return Outcome::NoAuthority;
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
        if self.emergency_stop.is_some() {
            return Outcome::EmergencyStopActive;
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

    fn manual_sand(
        &mut self,
        locomotive: &str,
        client: &str,
        epoch: u64,
        enabled: bool,
    ) -> Outcome {
        if let Err(outcome) = self.check_lease(locomotive, Some(client), epoch) {
            return outcome;
        }
        if enabled && self.emergency_stop.is_some() {
            return Outcome::EmergencyStopActive;
        }
        let observation = self
            .simulation
            .control_observation(locomotive)
            .expect("known locomotive");
        if !observation.route_locked
            || observation.train_separated
            || !self.simulation.set_sand(locomotive, enabled)
        {
            return Outcome::NoAuthority;
        }
        Outcome::Applied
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
            self.simulation.set_sand(locomotive, false);
            self.simulation.set_cab_drive(locomotive, None);
            if let Some(cab) = self.cab_controls.get_mut(locomotive) {
                cab.reset_drive();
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

    fn sample_siding_detector(
        &mut self,
        block: &str,
        reported: SidingDetectorOccupancy,
        sample_id: u64,
    ) -> Outcome {
        if sample_id == 0
            || self
                .siding_detector
                .as_ref()
                .is_some_and(|sample| sample_id <= sample.sample_id)
        {
            return Outcome::Unreconciled;
        }
        if let Some(recovery) = &mut self.separation_recovery {
            if !self.simulation.separation_occupies_siding(block) {
                return Outcome::NoAuthority;
            }
            if reported == SidingDetectorOccupancy::Clear
                && recovery.stage == SeparationStage::ContactConfirmed
            {
                recovery.stage = SeparationStage::AwaitingContact;
            }
        } else {
            match self.simulation.parked_wagon_is_alone(block) {
                None => return Outcome::NoAuthority,
                Some(false) => return Outcome::Unreconciled,
                Some(true) => {}
            }
            if self.simulation.block_lock_owner(block).is_some() {
                return Outcome::Unreconciled;
            }
        }

        // The tracked wagon remains authoritative for route occupancy. A fresh detector
        // sample can flag disagreement or confirm its presence without moving the wagon.
        if reported == SidingDetectorOccupancy::Clear {
            self.invalidate_session_detector_proof();
        }
        self.siding_detector = Some(SidingDetectorObservation {
            block: block.to_owned(),
            reported,
            sample_id,
            disagreement: reported == SidingDetectorOccupancy::Clear,
        });
        Outcome::Applied
    }

    fn fresh_siding_occupied(&self, recovery: &SidingRecovery) -> bool {
        self.siding_detector.as_ref().is_some_and(|sample| {
            sample.sample_id > recovery.sample_floor
                && sample.reported == SidingDetectorOccupancy::Occupied
        })
    }

    fn fresh_separation_occupied(&self, recovery: &SeparationRecovery) -> bool {
        self.siding_detector.as_ref().is_some_and(|sample| {
            sample.sample_id > recovery.sample_floor
                && sample.reported == SidingDetectorOccupancy::Occupied
                && self.simulation.separation_occupies_siding(&sample.block)
        })
    }

    // Device recovery cannot restore a previous whole-session observation.
    // Only the next accepted station poll can establish that proof again.
    fn invalidate_session_detector_proof(&mut self) {
        if let Some(hold) = &mut self.session_recovery.hold {
            hold.detectors_ready = false;
        }
    }

    fn lose_detector(&mut self, block: &str, effects: &mut Effects) -> Outcome {
        if self.simulation.block_is_clear(block).is_none()
            || self
                .detector_hold
                .as_ref()
                .is_some_and(|hold| hold.block != block)
        {
            return Outcome::NoAuthority;
        }
        self.invalidate_session_detector_proof();
        self.detector_hold = Some(DetectorHold {
            block: block.to_owned(),
            status: DetectorStatus::Unknown,
        });
        if let Some(signal) = &mut self.signal
            && signal.config.protected_block == block
        {
            signal.clear_sample_tick = None;
        }
        // A block lock has one owner. Withdraw its speed command while
        // retaining the route and its existing lease.
        if let Some(locomotive) = self.simulation.block_lock_owner(block).map(str::to_owned)
            && self
                .simulation
                .control_observation(&locomotive)
                .is_some_and(|observed| observed.requested_speed_mm_per_tick != 0)
        {
            effects.record(
                self.simulation
                    .set_handover_speed(&locomotive, 0)
                    .expect("the block lock owner has an active route"),
            );
        }
        Outcome::Applied
    }

    fn refresh_detector(&mut self, block: &str) -> Outcome {
        let Some(hold) = self
            .detector_hold
            .as_mut()
            .filter(|hold| hold.block == block)
        else {
            return Outcome::NoAuthority;
        };
        // Take a new sample from the virtual detector. Commands do not carry
        // a caller-provided occupancy assertion.
        if hold.status != DetectorStatus::Unknown
            || self.simulation.block_is_clear(block) != Some(true)
        {
            return Outcome::Unreconciled;
        }
        hold.status = DetectorStatus::AwaitingAcknowledgement;
        self.sample_signal_feedback();
        Outcome::Applied
    }

    fn restart_recovery(&mut self, block: &str, effects: &mut Effects) -> Outcome {
        if let Some(recovery) = &mut self.separation_recovery
            && recovery.stage == SeparationStage::Recoupled
            && self.brake_test_mode == Some(BrakeTestMode::Retest)
            && let Some(sample) = self.siding_detector.as_ref().filter(|s| s.block == block)
        {
            // Keep the coupled footprint and its withdrawal authority. The old
            // speed, detector and brake observations cannot prove this restart.
            if !self.simulation.separation_occupies_siding(block)
                || !self.brake_test.as_ref().is_some_and(|test| {
                    test.retest && !test.withdrawn && test.locomotive == recovery.locomotive
                })
            {
                return Outcome::Unreconciled;
            }
            recovery.restarting = true;
            recovery.verify_after_tick = self.simulation.tick();
            recovery.sample_floor = sample.sample_id;
            // reconcile_brake_test interrupts this attempt before publishing the step.
        } else if let Some(sample) = self.siding_detector.as_ref().filter(|sample| {
            sample.block == block && (sample.disagreement || self.siding_recovery.is_some())
        }) {
            if self.simulation.parked_wagon_is_alone(block) != Some(true)
                || self.simulation.block_lock_owner(block).is_some()
            {
                return Outcome::Unreconciled;
            }
            self.siding_recovery = Some(SidingRecovery {
                sample_floor: sample.sample_id,
                standstill_verified: false,
            });
        } else if let Some(hold) = self
            .detector_hold
            .as_mut()
            .filter(|hold| hold.block == block)
        {
            hold.status = DetectorStatus::Unknown;
            self.detector_recovery_required = true;
        } else {
            return Outcome::NoAuthority;
        }
        if let Some(signal) = &mut self.signal {
            signal.clear_sample_tick = None;
        }
        if let Some(proof) = &mut self.point_proof
            && proof.status != PointProofStatus::Proved
        {
            proof.status = PointProofStatus::Disagreement;
            proof.sample = None;
        }
        if let Some((id, _)) = self.emergency_stop {
            self.emergency_stop = Some((id, EmergencyStopState::Stopping));
        }
        self.stop_all_movements(effects);
        if self.retest_restart() {
            // As in a session restart, retain every saved position. Only a
            // subsequent tick can verify the simulated station is at rest.
            self.simulation.settle_restarted_trains(None);
        }
        for lease in self.leases.values_mut() {
            let owner = if lease.owner == Owner::Suspended {
                Owner::Suspended
            } else {
                Owner::Automation
            };
            lease.transition(owner, None);
        }
        Outcome::Applied
    }

    fn acknowledge_detector(&mut self, block: &str) -> Outcome {
        if let Some(recovery) = &self.siding_recovery
            && self
                .siding_detector
                .as_ref()
                .is_some_and(|sample| sample.block == block)
        {
            if !recovery.standstill_verified
                || !self.fresh_siding_occupied(recovery)
                || !self.all_stopped_and_reconciled()
            {
                return Outcome::Unreconciled;
            }
            self.siding_recovery = None;
            return Outcome::Applied;
        }

        let Some(hold) = self
            .detector_hold
            .as_ref()
            .filter(|hold| hold.block == block)
        else {
            return Outcome::NoAuthority;
        };
        if hold.status != DetectorStatus::AwaitingAcknowledgement
            || self.simulation.block_is_clear(block) != Some(true)
        {
            return Outcome::Unreconciled;
        }
        let unreconciled = if self.detector_recovery_required {
            !self.all_stopped_and_reconciled()
        } else {
            self.simulation
                .block_lock_owner(block)
                .is_some_and(|id| !self.stopped_and_reconciled(id))
        };
        if unreconciled {
            return Outcome::Unreconciled;
        }
        self.detector_hold = None;
        self.detector_recovery_required = false;
        Outcome::Applied
    }

    fn all_stopped_and_reconciled(&self) -> bool {
        self.leases.keys().all(|id| self.stopped_and_reconciled(id))
    }

    fn stopped_and_reconciled(&self, locomotive: &str) -> bool {
        self.simulation
            .control_observation(locomotive)
            .is_some_and(|observed| {
                observed.position_reconciled
                    && (observed.observation.active_route.is_none() || observed.route_locked)
                    && observed.requested_speed_mm_per_tick == 0
                    && observed.observation.speed_mm_per_tick == 0
            })
    }

    fn apply_speed(
        &mut self,
        locomotive: &str,
        speed_mm_per_tick: u32,
        effects: &mut Effects,
    ) -> Outcome {
        if speed_mm_per_tick > 0 {
            if self.emergency_stop.is_some() {
                return Outcome::EmergencyStopActive;
            }
            if self.recovery_required()
                || self.brake_test_holds(locomotive)
                || self.point_holds_movement(locomotive)
                || self.detector_hold.as_ref().is_some_and(|hold| {
                    self.simulation.block_lock_owner(&hold.block) == Some(locomotive)
                })
                || self.signal_holds_movement(locomotive)
                || self.route_signal_holds(locomotive)
                || self.aws_brake_demand(locomotive)
            {
                return Outcome::NoAuthority;
            }
            let observed = self
                .simulation
                .control_observation(locomotive)
                .expect("known locomotive");
            if observed.train_separated {
                return Outcome::NoAuthority;
            }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shunting::{
        BlockEnd, BrakingApproach, MotionProfile, ShuntingRoute, ShuntingScenario,
    };

    fn maryport_scenario() -> HandoverScenario {
        let fixture: ShuntingScenario =
            serde_json::from_str(include_str!("../tests/fixtures/b11.json")).unwrap();
        HandoverScenario {
            schema_version: fixture.schema_version,
            handover: fixture.shunting,
            locomotives: fixture.locomotives,
            roster: [("shunter", "S3"), ("passenger", "S4")]
                .map(|(locomotive, address)| RosterEntry {
                    locomotive: locomotive.to_owned(),
                    address: address.to_owned(),
                })
                .into(),
            events: Vec::new(),
            signal: None,
            route_signals: Vec::new(),
            point_proof: None,
            wagon: None,
            brake_test: None,
            separation_recovery: false,
        }
    }

    fn maryport_signal_scenario() -> HandoverScenario {
        let signal: SignalConfig = serde_json::from_str(include_str!(
            "../tests/fixtures/maryport-up-liftout-signal.json"
        ))
        .unwrap();
        let mut scenario = maryport_scenario();
        scenario.signal = Some(signal.clone());
        scenario.locomotives[1].motion_profile = Some(MotionProfile {
            acceleration_mm_per_tick_squared: 100,
            braking_mm_per_tick_squared: 120,
            approach: BrakingApproach {
                route: signal.route.clone(),
                detector_block: signal.protected_block.clone(),
                observation_window_mm: 1200,
            },
        });
        scenario
    }

    fn wagon_scenario(length_mm: u32) -> HandoverScenario {
        let mut scenario = maryport_scenario();
        scenario.handover.routes.push(ShuntingRoute {
            id: "siding-to-headshunt".to_owned(),
            blocks: vec!["goods-siding".to_owned(), "headshunt".to_owned()],
        });
        scenario.wagon = Some(WagonConfig {
            id: "wagon".to_owned(),
            locomotive: "shunter".to_owned(),
            length_mm,
            set_out_block: "goods-siding".to_owned(),
        });
        scenario
    }

    fn shunt(route: &str) -> HandoverEvent {
        HandoverEvent::ReserveRoutes {
            requests: vec![RouteRequest {
                locomotive: "shunter".to_owned(),
                route: route.to_owned(),
            }],
        }
    }

    #[test]
    fn wagon_extends_the_occupied_footprint_and_must_fit_the_berth() {
        // The headshunt is 280 mm long. A 180 mm shunter and 100 mm wagon have no
        // tail clearance when the head touches the buffer.
        with_session(&wagon_scenario(100), |session| {
            let denied = session.apply(&shunt("shunt-to-headshunt"));
            assert_eq!(
                denied.route_decisions[0].result,
                ShuntingResult::DestinationTooShort
            );
            assert!(denied.state.railway.locks.is_empty());
            assert!(denied.commands.is_empty());
            Ok(())
        })
        .unwrap();

        with_session(&wagon_scenario(80), |session| {
            let granted = session.apply(&shunt("shunt-to-headshunt"));
            assert_eq!(granted.route_decisions[0].result, ShuntingResult::Granted);
            let tick = HandoverEvent::Tick {};
            let crossing = session.apply(&tick).state.railway;
            assert_eq!(crossing.locomotives[0].block, "xo3-lead");
            assert_eq!(crossing.occupancy["up-west"].as_deref(), Some("shunter"));
            let clear = session.apply(&tick).state.railway;
            assert_eq!(clear.occupancy["up-west"], None);
            assert!(clear.locks.contains_key("block:up-west"));
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn wagon_cannot_be_uncoupled_while_moving_or_without_verified_siding_arrival() {
        let scenario = wagon_scenario(80);
        let uncouple = HandoverEvent::UncoupleWagon {
            locomotive: "shunter".to_owned(),
        };
        let tick = HandoverEvent::Tick {};
        with_session(&scenario, |session| {
            let early = session.apply(&uncouple);
            assert_eq!(early.outcome, Some(Outcome::NoAuthority));
            session.apply(&shunt("shunt-to-headshunt"));
            for _ in 0..16 {
                session.apply(&tick);
            }
            let reversed = session.apply(&HandoverEvent::Reverse {
                locomotive: "shunter".to_owned(),
            });
            assert_eq!(reversed.route_decisions[0].result, ShuntingResult::Reversed);
            let siding = session.apply(&shunt("shunt-to-siding"));
            assert_eq!(siding.route_decisions[0].result, ShuntingResult::Granted);
            let moving = session.apply(&tick).state;
            assert!(moving.railway.locomotives[0].speed_mm_per_tick > 0);
            let denied = session.apply(&uncouple);
            assert_eq!(denied.outcome, Some(Outcome::Unreconciled));
            assert_eq!(denied.state, moving);

            let speed = |speed_mm_per_tick| HandoverEvent::AutoSpeed {
                locomotive: "shunter".to_owned(),
                epoch: 0,
                speed_mm_per_tick,
            };
            session.apply(&speed(0));
            let stopped_on_route = session.apply(&tick).state;
            assert_eq!(stopped_on_route.railway.locomotives[0].speed_mm_per_tick, 0);
            let denied = session.apply(&uncouple);
            assert_eq!(denied.outcome, Some(Outcome::Unreconciled));
            assert_eq!(denied.state, stopped_on_route);

            session.apply(&speed(240));
            for _ in 0..16 {
                session.apply(&tick);
            }
            let lost = session.apply(&HandoverEvent::DetectorLost {
                block: "goods-siding".to_owned(),
            });
            let shunter = &lost.state.railway.locomotives[0];
            assert_eq!(shunter.block, "goods-siding");
            assert_eq!(shunter.speed_mm_per_tick, 0);
            assert_eq!(shunter.active_route, None);
            assert_eq!(lost.outcome, Some(Outcome::Applied));
            let denied = session.apply(&uncouple);
            assert_eq!(denied.outcome, Some(Outcome::Unreconciled));
            assert_eq!(denied.state, lost.state);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn wagon_pickup_keeps_the_speed_cap_and_requires_proved_authority() {
        let locomotive = "shunter".to_owned();
        let tick = HandoverEvent::Tick {};
        let reverse = HandoverEvent::Reverse {
            locomotive: locomotive.clone(),
        };
        let couple = HandoverEvent::CoupleWagon {
            locomotive: locomotive.clone(),
        };
        let pickup = HandoverEvent::ReserveWagonPickup {
            request: RouteRequest {
                locomotive: locomotive.clone(),
                route: "shunt-to-siding".to_owned(),
            },
        };
        let withdraw = HandoverEvent::WithdrawWagonPickup {
            request: RouteRequest {
                locomotive: locomotive.clone(),
                route: "siding-to-headshunt".to_owned(),
            },
        };
        with_session(&wagon_scenario(80), |session| {
            for route in [
                "shunt-to-headshunt",
                "shunt-to-siding",
                "siding-to-headshunt",
            ] {
                assert_eq!(
                    session.apply(&shunt(route)).route_decisions[0].result,
                    ShuntingResult::Granted
                );
                for _ in 0..16 {
                    session.apply(&tick);
                }
                if route == "shunt-to-siding" {
                    let uncoupled = session.apply(&HandoverEvent::UncoupleWagon {
                        locomotive: locomotive.clone(),
                    });
                    assert_eq!(uncoupled.outcome, Some(Outcome::Applied));
                }
                assert_eq!(
                    session.apply(&reverse).route_decisions[0].result,
                    ShuntingResult::Reversed
                );
            }

            let sample = |reported, sample_id| HandoverEvent::SidingDetectorSample {
                block: "goods-siding".to_owned(),
                reported,
                sample_id,
            };
            let disagreement = session.apply(&sample(SidingDetectorOccupancy::Clear, 1));
            assert_eq!(disagreement.outcome, Some(Outcome::Applied));
            for event in [&pickup, &withdraw] {
                let denied = session.apply(event);
                assert_eq!(
                    denied.route_decisions[0].result,
                    ShuntingResult::DetectorHeld
                );
                assert_eq!(denied.state, disagreement.state);
                assert!(denied.commands.is_empty());
            }
            assert_eq!(
                session
                    .apply(&sample(SidingDetectorOccupancy::Occupied, 2))
                    .outcome,
                Some(Outcome::Applied)
            );
            let reserved = session.apply(&pickup);
            assert_eq!(reserved.route_decisions[0].result, ShuntingResult::Granted);
            assert_eq!(
                reserved.state.leases[&locomotive].speed_limit_mm_per_tick,
                Some(60)
            );
            let locks = reserved.state.railway.locks;
            session.apply(&tick);
            assert_eq!(session.apply(&couple).outcome, Some(Outcome::Unreconciled));

            let client = "pickup-cab".to_owned();
            let acquired = session.apply(&HandoverEvent::Acquire {
                locomotive: locomotive.clone(),
                client: client.clone(),
            });
            assert_eq!(acquired.outcome, Some(Outcome::Acquired));
            let epoch = acquired.state.leases[&locomotive].epoch;
            let too_fast = session.apply(&HandoverEvent::ManualSpeed {
                locomotive: locomotive.clone(),
                client: client.clone(),
                epoch,
                speed_step: 126,
            });
            assert_eq!(too_fast.outcome, Some(Outcome::InvalidSpeed));
            assert!(too_fast.commands.is_empty());
            assert_eq!(session.apply(&couple).outcome, Some(Outcome::NoAuthority));
            let returned = session.apply(&HandoverEvent::Release {
                locomotive: locomotive.clone(),
                client,
                epoch,
            });
            assert_eq!(returned.outcome, Some(Outcome::Released));
            assert_eq!(returned.state.railway.locks, locks);

            for _ in 0..64 {
                if session.apply(&tick).state.leases[&locomotive].speed_limit_mm_per_tick == Some(0)
                {
                    break;
                }
            }
            let stopped = session.state();
            assert_eq!(stopped.leases[&locomotive].speed_limit_mm_per_tick, Some(0));
            assert_eq!(stopped.railway.locks, locks);

            let block = "headshunt".to_owned();
            assert_eq!(
                session
                    .apply(&HandoverEvent::DetectorLost {
                        block: block.clone()
                    })
                    .outcome,
                Some(Outcome::Applied)
            );
            assert_eq!(session.apply(&couple).outcome, Some(Outcome::Unreconciled));
            assert_eq!(
                session
                    .apply(&HandoverEvent::DetectorFresh {
                        block: block.clone()
                    })
                    .outcome,
                Some(Outcome::Applied)
            );
            assert_eq!(session.apply(&couple).outcome, Some(Outcome::Unreconciled));
            assert_eq!(
                session
                    .apply(&HandoverEvent::AcknowledgeDetector { block })
                    .outcome,
                Some(Outcome::Applied)
            );

            let coupled = session.apply(&couple);
            assert_eq!(coupled.outcome, Some(Outcome::Applied));
            assert_eq!(coupled.state.railway.locks, locks);
            assert!(coupled.commands.is_empty());
            let withdrawn = session.apply(&withdraw);
            assert_eq!(withdrawn.route_decisions[0].result, ShuntingResult::Granted);
            assert!(matches!(
                withdrawn.commands.as_slice(),
                [
                    ShuntingCommand::SetDirection { .. },
                    ShuntingCommand::SetSpeed { .. }
                ]
            ));
            assert_eq!(withdrawn.commands, withdrawn.acknowledgements);
            Ok(())
        })
        .unwrap();
    }

    fn at_r13_brake_test(run: impl FnOnce(&mut Session<'_>, usize, HandoverEvent)) {
        let plan: ShuntingScenario =
            serde_json::from_str(include_str!("../tests/fixtures/maryport-r13.json")).unwrap();
        let mut scenario = wagon_scenario(80);
        scenario.handover = plan.shunting;
        scenario.locomotives = plan.locomotives;
        scenario.brake_test = Some(BrakeTestMode::Drill);
        let locomotive = "shunter".to_owned();
        let reverse = HandoverEvent::Reverse {
            locomotive: locomotive.clone(),
        };
        let request = |route: &str| RouteRequest {
            locomotive: locomotive.clone(),
            route: route.to_owned(),
        };
        let pickup = HandoverEvent::ReserveWagonPickup {
            request: request("shunt-to-siding"),
        };
        let withdraw = HandoverEvent::WithdrawWagonPickup {
            request: request("siding-to-headshunt"),
        };
        with_session(&scenario, |session| {
            for (route, ticks) in [
                (shunt("up-to-siding"), 26),
                (shunt("siding-to-headshunt"), 14),
                (pickup, 53),
            ] {
                session.apply(&reverse);
                let grant = session.apply(&route);
                assert_eq!(grant.route_decisions[0].result, ShuntingResult::Granted);
                for _ in 0..ticks {
                    session.apply(&HandoverEvent::Tick {});
                }
                if grant.route_decisions[0].route.as_deref() == Some("up-to-siding") {
                    session.apply(&HandoverEvent::UncoupleWagon {
                        locomotive: locomotive.clone(),
                    });
                }
            }
            let coupling = session.apply(&HandoverEvent::CoupleWagon { locomotive });
            assert_eq!(coupling.outcome, Some(Outcome::Applied));
            let test = coupling.state.brake_test.unwrap();
            assert_eq!(test.stage, BrakeTestStage::AwaitingApplication);
            assert_eq!(test.test_id, coupling.sequence);
            run(session, test.test_id, withdraw);
            Ok(())
        })
        .unwrap();
    }

    fn brake_sample(test_id: usize, sample_id: u64, feedback: BrakeFeedback) -> HandoverEvent {
        HandoverEvent::SampleBrakeTest {
            test_id,
            sample_id,
            feedback,
        }
    }

    #[test]
    fn direct_controls_and_invalid_feedback_cannot_bypass_the_brake_test() {
        use BrakeFeedback::{Applied, Failed, Released};

        at_r13_brake_test(|session, id, withdraw| {
            let initial = session.state();
            let acquire = HandoverEvent::Acquire {
                locomotive: "shunter".to_owned(),
                client: "cab".to_owned(),
            };
            let speed = HandoverEvent::AutoSpeed {
                locomotive: "shunter".to_owned(),
                epoch: initial.leases["shunter"].epoch,
                speed_mm_per_tick: 1,
            };
            for event in [
                acquire,
                speed,
                brake_sample(id, 1, Released),
                brake_sample(id, 0, Applied),
                brake_sample(id, 2, Applied),
                brake_sample(id + 1, 1, Applied),
            ] {
                let refused = session.apply(&event);
                assert_ne!(refused.outcome, Some(Outcome::Applied));
                assert_eq!(refused.state, initial);
                assert!(refused.commands.is_empty());
            }
            for event in [
                brake_sample(id, 1, Applied),
                brake_sample(id, 1, Released),
                brake_sample(id, 2, Failed),
                brake_sample(id, 3, Released),
            ] {
                session.apply(&event);
                let denied = session.apply(&withdraw);
                let result = denied.route_decisions[0].result;
                assert_eq!(result, ShuntingResult::LocomotiveBusy);
                assert_eq!(denied.state.railway, initial.railway);
                assert!(denied.commands.is_empty());
            }
            let failed = session.state().brake_test.unwrap();
            assert_eq!(failed.stage, BrakeTestStage::Failed);
            let retry = session.apply(&HandoverEvent::RetryBrakeTest { test_id: id });
            let new_id = retry.state.brake_test.unwrap().test_id;
            assert_ne!(id, new_id);
            session.apply(&brake_sample(new_id, 1, Applied));
            let old = session.apply(&brake_sample(id, 2, Released));
            assert_eq!(old.outcome, Some(Outcome::NoAuthority));
            let pass = session.apply(&brake_sample(new_id, 2, Released));
            assert_eq!(pass.state.brake_test.unwrap().stage, BrakeTestStage::Passed);
            session.apply(&HandoverEvent::Tick {});
            let grant = session.apply(&withdraw);
            assert_eq!(grant.route_decisions[0].result, ShuntingResult::Granted);
            assert!(grant.state.brake_test.unwrap().withdrawn);
        });
    }

    #[test]
    fn a_pass_expires_and_emergency_reset_does_not_restore_it() {
        for emergency in [false, true] {
            at_r13_brake_test(|session, id, withdraw| {
                let locks = session.state().railway.locks;
                session.apply(&brake_sample(id, 1, BrakeFeedback::Applied));
                session.apply(&brake_sample(id, 2, BrakeFeedback::Released));
                if emergency {
                    let stop = session.apply(&HandoverEvent::EmergencyStop {});
                    session.apply(&HandoverEvent::Tick {});
                    let reset = session.apply(&HandoverEvent::ResetEmergencyStop {
                        stop_id: stop.sequence,
                    });
                    assert_eq!(reset.outcome, Some(Outcome::Applied));
                } else {
                    session.apply(&HandoverEvent::Tick {});
                    session.apply(&HandoverEvent::Tick {});
                }
                let denied = session.apply(&withdraw);
                let test = denied.state.brake_test.unwrap();
                assert_eq!(test.stage, BrakeTestStage::Interrupted);
                assert!(test.passed_tick.is_none());
                assert!(denied.commands.is_empty());
                assert_eq!(denied.state.railway.locks, locks);
            });
        }
    }

    #[test]
    fn separation_revokes_only_the_affected_lease_and_holds_conflicting_routes() {
        let scenario = separable_wagon_scenario();
        let locomotive = "shunter".to_owned();
        let client = "shunting-cab".to_owned();
        let separate = HandoverEvent::TrainSeparated {
            locomotive: locomotive.clone(),
        };
        let tick = HandoverEvent::Tick {};
        with_session(&scenario, |session| {
            let stopped = session.apply(&separate);
            assert_eq!(stopped.outcome, Some(Outcome::Unreconciled));
            assert!(stopped.commands.is_empty());
            assert_eq!(
                session
                    .apply(&HandoverEvent::TrainSeparated {
                        locomotive: "missing".to_owned(),
                    })
                    .outcome,
                Some(Outcome::UnknownLocomotive)
            );

            let departures = session.apply(&HandoverEvent::ReserveRoutes {
                requests: [
                    ("shunter", "siding-to-headshunt"),
                    ("passenger", "passenger-via-up"),
                ]
                .map(|(locomotive, route)| RouteRequest {
                    locomotive: locomotive.to_owned(),
                    route: route.to_owned(),
                })
                .into(),
            });
            assert!(
                departures
                    .route_decisions
                    .iter()
                    .all(|decision| decision.result == ShuntingResult::Granted)
            );
            let acquire = HandoverEvent::Acquire {
                locomotive: locomotive.clone(),
                client: client.clone(),
            };
            assert_eq!(session.apply(&acquire).outcome, Some(Outcome::Acquired));
            assert_eq!(
                session
                    .apply(&HandoverEvent::Acquire {
                        locomotive: "passenger".to_owned(),
                        client: "passenger-cab".to_owned(),
                    })
                    .outcome,
                Some(Outcome::Acquired)
            );
            let moving = session.apply(&tick).state;
            let epoch = moving.leases[&locomotive].epoch;
            assert_eq!(moving.railway.locomotives[0].block, "headshunt");

            let separated = session.apply(&separate);
            assert_eq!(separated.outcome, Some(Outcome::Applied));
            assert_eq!(
                separated.commands,
                [ShuntingCommand::SetSpeed {
                    locomotive: locomotive.clone(),
                    speed_mm_per_tick: 0,
                }]
            );
            assert_eq!(separated.acknowledgements, separated.commands);
            assert_eq!(separated.state.railway.locks, moving.railway.locks);
            assert_eq!(
                separated.state.railway.occupancy["goods-siding"].as_deref(),
                Some("wagon")
            );
            assert_eq!(
                separated.state.leases["passenger"],
                moving.leases["passenger"]
            );
            let lease = &separated.state.leases[&locomotive];
            assert_eq!(lease.owner, Owner::Automation);
            assert!(lease.epoch > epoch);
            assert_eq!(lease.requested_speed_mm_per_tick, 0);
            assert_eq!(lease.speed_limit_mm_per_tick, Some(0));

            let denied = session.apply(&shunt("shunt-to-siding"));
            assert_eq!(
                denied.route_decisions[0].result,
                ShuntingResult::RouteConflict
            );
            assert_eq!(denied.state, separated.state);
            assert!(denied.commands.is_empty());
            for (event, outcome) in [
                (separate.clone(), Outcome::Unreconciled),
                (acquire, Outcome::NoAuthority),
                (
                    HandoverEvent::ManualSpeed {
                        locomotive: locomotive.clone(),
                        client,
                        epoch,
                        speed_step: 1,
                    },
                    Outcome::StaleLease,
                ),
                (
                    HandoverEvent::AutoSpeed {
                        locomotive,
                        epoch: lease.epoch,
                        speed_mm_per_tick: 1,
                    },
                    Outcome::NoAuthority,
                ),
            ] {
                let denied = session.apply(&event);
                assert_eq!(denied.outcome, Some(outcome));
                assert_eq!(denied.state, separated.state);
                assert!(denied.commands.is_empty());
            }

            let held = session.apply(&tick).state;
            assert_eq!(held.railway.locks, moving.railway.locks);
            assert_eq!(held.railway.locomotives[0].speed_mm_per_tick, 0);
            assert_ne!(held.railway.locomotives[1], moving.railway.locomotives[1]);
            assert_eq!(
                held.railway.locomotives[1].speed_mm_per_tick,
                moving.railway.locomotives[1].speed_mm_per_tick
            );
            Ok(())
        })
        .unwrap();
    }

    fn separable_wagon_scenario() -> HandoverScenario {
        let mut scenario = wagon_scenario(80);
        let shunter = &mut scenario.locomotives[0];
        shunter.start_block = "goods-siding".to_owned();
        shunter.start_facing = BlockEnd::B;
        shunter.cruise_speed_mm_per_tick = 120;
        scenario
    }

    #[test]
    fn recoupled_brakes_lose_their_pass_if_siding_proof_is_withdrawn() {
        use BrakeFeedback::{Applied, Released};
        use SidingDetectorOccupancy::{Clear, Occupied};

        let mut scenario = separable_wagon_scenario();
        scenario.separation_recovery = true;
        scenario.brake_test = Some(BrakeTestMode::Retest);
        let locomotive = "shunter".to_owned();
        let sample = |reported, sample_id| HandoverEvent::SidingDetectorSample {
            block: "goods-siding".to_owned(),
            reported,
            sample_id,
        };
        let acknowledge = |test_id| HandoverEvent::AcknowledgeBrakeRetest {
            locomotive: locomotive.clone(),
            test_id,
        };
        with_session(&scenario, |session| {
            session.apply(&shunt("siding-to-headshunt"));
            let tick = HandoverEvent::Tick {};
            session.apply(&tick);
            let split = session.apply(&HandoverEvent::TrainSeparated {
                locomotive: locomotive.clone(),
            });
            assert_eq!(split.outcome, Some(Outcome::Applied));
            let locks = split.state.railway.locks;
            session.apply(&tick);
            session.apply(&sample(Occupied, 1));
            session.apply(&HandoverEvent::ConfirmSeparationContact {
                locomotive: locomotive.clone(),
            });
            let joined = session.apply(&HandoverEvent::RecoupleSeparatedWagon {
                locomotive: locomotive.clone(),
            });
            assert_eq!(joined.outcome, Some(Outcome::Applied));
            let id = joined.sequence;
            let prove = |session: &mut Session<'_>, test_id| {
                session.apply(&brake_sample(test_id, 1, Applied));
                let step = session.apply(&brake_sample(test_id, 2, Released));
                assert_eq!(step.state.brake_test.unwrap().stage, BrakeTestStage::Passed);
                assert_eq!(step.state.railway.locks, locks);
            };
            prove(session, id);
            let lost = session.apply(&sample(Clear, 2));
            assert_eq!(lost.outcome, Some(Outcome::Applied));
            let test = lost.state.brake_test.unwrap();
            assert_eq!(test.stage, BrakeTestStage::Interrupted);
            assert!(test.passed_tick.is_none());
            let retry = HandoverEvent::RetryBrakeTest { test_id: id };
            assert_eq!(session.apply(&retry).outcome, Some(Outcome::Unreconciled));
            session.apply(&sample(Occupied, 3));
            assert_eq!(
                session.apply(&acknowledge(id)).outcome,
                Some(Outcome::Unreconciled)
            );
            let blocked = session.apply(&HandoverEvent::AutoSpeed {
                locomotive: locomotive.clone(),
                epoch: session.state().leases[&locomotive].epoch,
                speed_mm_per_tick: 1,
            });
            assert_eq!(blocked.outcome, Some(Outcome::NoAuthority));
            assert!(blocked.commands.is_empty());
            let next = session.apply(&retry);
            assert_eq!(next.outcome, Some(Outcome::Applied));
            prove(session, next.sequence);
            let stale = session.apply(&acknowledge(id));
            assert_eq!(stale.outcome, Some(Outcome::Unreconciled));
            assert_eq!(stale.state.railway.locks, locks);
            let accepted = session.apply(&acknowledge(next.sequence));
            assert_eq!(accepted.outcome, Some(Outcome::Applied));
            assert!(accepted.state.brake_test.unwrap().withdrawn);
            assert_eq!(accepted.state.railway.locks, locks);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn separation_recovery_requires_new_proof_after_a_clear_report() {
        use SidingDetectorOccupancy::{Clear, Occupied};

        let mut scenario = separable_wagon_scenario();
        scenario.separation_recovery = true;
        let locomotive = "shunter".to_owned();
        let tick = HandoverEvent::Tick {};
        let separate = HandoverEvent::TrainSeparated {
            locomotive: locomotive.clone(),
        };
        let confirm = HandoverEvent::ConfirmSeparationContact {
            locomotive: locomotive.clone(),
        };
        let recouple = HandoverEvent::RecoupleSeparatedWagon {
            locomotive: locomotive.clone(),
        };
        let acknowledge = HandoverEvent::AcknowledgeSeparationRecovery {
            locomotive: locomotive.clone(),
        };
        let sample = |reported, sample_id| HandoverEvent::SidingDetectorSample {
            block: "goods-siding".to_owned(),
            reported,
            sample_id,
        };
        with_session(&scenario, |session| {
            assert_eq!(
                session.apply(&shunt("siding-to-headshunt")).route_decisions[0].result,
                ShuntingResult::Granted
            );
            session.apply(&tick);
            let separated = session.apply(&separate);
            assert_eq!(separated.outcome, Some(Outcome::Applied));
            let locks = separated.state.railway.locks;

            let sampled = session.apply(&sample(Occupied, 1));
            assert_eq!(sampled.outcome, Some(Outcome::Applied));
            let proof = sampled
                .state
                .separation_recovery
                .expect("separation recovery");
            assert!(proof.fresh_occupied);
            assert!(!proof.standstill_verified);
            assert_eq!(session.apply(&confirm).outcome, Some(Outcome::Unreconciled));
            session.apply(&tick);
            assert_eq!(
                session.apply(&recouple).outcome,
                Some(Outcome::Unreconciled)
            );
            assert_eq!(session.apply(&confirm).outcome, Some(Outcome::Applied));

            let disagreement = session.apply(&sample(Clear, 2));
            assert_eq!(disagreement.outcome, Some(Outcome::Applied));
            assert_eq!(
                disagreement.state.railway.occupancy["goods-siding"].as_deref(),
                Some("wagon")
            );
            let proof = disagreement
                .state
                .separation_recovery
                .expect("separation recovery");
            assert!(!proof.fresh_occupied && !proof.contact_confirmed);
            assert_eq!(
                session.apply(&sample(Occupied, 2)).outcome,
                Some(Outcome::Unreconciled)
            );
            assert_eq!(
                session.apply(&sample(Occupied, 3)).outcome,
                Some(Outcome::Applied)
            );
            assert_eq!(
                session.apply(&recouple).outcome,
                Some(Outcome::Unreconciled)
            );
            assert_eq!(session.apply(&confirm).outcome, Some(Outcome::Applied));

            let coupled = session.apply(&recouple);
            assert_eq!(coupled.outcome, Some(Outcome::Applied));
            assert_eq!(coupled.state.railway.locks, locks);
            assert!(coupled.commands.is_empty());
            assert_eq!(
                coupled.state.leases[&locomotive].speed_limit_mm_per_tick,
                Some(0)
            );
            assert!(
                coupled
                    .state
                    .separation_recovery
                    .expect("held after coupling")
                    .recoupled
            );
            let withdrawn_proof = session.apply(&sample(Clear, 4));
            assert_eq!(withdrawn_proof.outcome, Some(Outcome::Applied));
            let proof = withdrawn_proof
                .state
                .separation_recovery
                .expect("held after false clear");
            assert!(proof.recoupled && !proof.fresh_occupied);
            assert_eq!(
                session.apply(&acknowledge).outcome,
                Some(Outcome::Unreconciled)
            );
            assert_eq!(
                session.apply(&sample(Occupied, 5)).outcome,
                Some(Outcome::Applied)
            );

            let stop = session.apply(&HandoverEvent::EmergencyStop {});
            assert_eq!(
                session.apply(&acknowledge).outcome,
                Some(Outcome::EmergencyStopActive)
            );
            session.apply(&tick);
            assert_eq!(
                session
                    .apply(&HandoverEvent::ResetEmergencyStop {
                        stop_id: stop.sequence
                    })
                    .outcome,
                Some(Outcome::Applied)
            );
            let released = session.apply(&acknowledge);
            assert_eq!(released.outcome, Some(Outcome::Applied));
            assert!(released.commands.is_empty());
            assert!(released.state.separation_recovery.is_none());
            assert_eq!(released.state.railway.locks, locks);
            assert_eq!(
                released.state.leases[&locomotive].requested_speed_mm_per_tick,
                0
            );
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn siding_detector_requires_wagon_only_occupancy_no_lock_and_fresh_samples() {
        let mut scenario = wagon_scenario(80);
        // This speed exposes separate samples for head clearance, tail clearance, and release.
        scenario.locomotives[0].cruise_speed_mm_per_tick = 120;
        let being_reversed = HandoverEvent::Reverse {
            locomotive: "shunter".to_owned(),
        };
        let tick = HandoverEvent::Tick {};
        let sample = |block: &str, reported, sample_id| HandoverEvent::SidingDetectorSample {
            block: block.to_owned(),
            reported,
            sample_id,
        };
        let siding = "goods-siding";
        let clear = sample(siding, SidingDetectorOccupancy::Clear, 2);
        with_session(&scenario, |session| {
            assert_eq!(session.apply(&clear).outcome, Some(Outcome::NoAuthority));
            session.apply(&shunt("shunt-to-headshunt"));
            for _ in 0..32 {
                session.apply(&tick);
            }
            session.apply(&being_reversed);
            session.apply(&shunt("shunt-to-siding"));
            for _ in 0..32 {
                session.apply(&tick);
            }
            let uncoupled = session.apply(&HandoverEvent::UncoupleWagon {
                locomotive: "shunter".to_owned(),
            });
            assert_eq!(uncoupled.outcome, Some(Outcome::Applied));
            let early = session.apply(&clear);
            assert_eq!(early.outcome, Some(Outcome::Unreconciled));
            assert_eq!(early.state, uncoupled.state);

            session.apply(&being_reversed);
            let withdrawal = session.apply(&shunt("siding-to-headshunt"));
            assert_eq!(
                withdrawal.route_decisions[0].result,
                ShuntingResult::Granted
            );
            for _ in 0..24 {
                session.apply(&tick);
            }
            let head_clear = session.apply(&clear);
            let shunter = &head_clear.state.railway.locomotives[0];
            assert_eq!(shunter.block, "headshunt");
            assert_eq!(shunter.position_mm, 36);
            assert_eq!(head_clear.outcome, Some(Outcome::Unreconciled));
            for _ in 0..2 {
                session.apply(&tick);
            }
            let tail_clear = session.apply(&clear);
            assert_eq!(tail_clear.state.railway.locomotives[0].position_mm, 276);
            assert!(
                tail_clear
                    .state
                    .railway
                    .locks
                    .contains_key("block:goods-siding")
            );
            assert_eq!(tail_clear.outcome, Some(Outcome::Unreconciled));

            let released = session.apply(&tick).state;
            assert!(released.railway.locks.is_empty());
            let wrong_block =
                session.apply(&sample("headshunt", SidingDetectorOccupancy::Clear, 3));
            assert_eq!(wrong_block.outcome, Some(Outcome::NoAuthority));
            assert_eq!(wrong_block.state, released);
            let zero = session.apply(&sample(siding, SidingDetectorOccupancy::Clear, 0));
            assert_eq!(zero.outcome, Some(Outcome::Unreconciled));
            assert_eq!(zero.state, released);

            let disagreement = session.apply(&clear);
            assert_eq!(disagreement.outcome, Some(Outcome::Applied));
            assert!(
                disagreement
                    .state
                    .siding_detector
                    .as_ref()
                    .unwrap()
                    .disagreement
            );
            assert_eq!(disagreement.state.railway, released.railway);
            for stale_id in [2, 1] {
                let stale =
                    session.apply(&sample(siding, SidingDetectorOccupancy::Occupied, stale_id));
                assert_eq!(stale.outcome, Some(Outcome::Unreconciled));
                assert_eq!(stale.state, disagreement.state);
            }
            let restored = session.apply(&sample(siding, SidingDetectorOccupancy::Occupied, 3));
            assert_eq!(restored.outcome, Some(Outcome::Applied));
            assert!(!restored.state.siding_detector.unwrap().disagreement);
            assert_eq!(restored.state.railway, released.railway);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn siding_restart_invalidates_feedback_and_retains_arrival_locks_until_acknowledged() {
        let mut scenario = wagon_scenario(80);
        scenario.locomotives[1].motion_profile = Some(MotionProfile {
            acceleration_mm_per_tick_squared: 100,
            braking_mm_per_tick_squared: 120,
            approach: BrakingApproach {
                route: "passenger-via-up".to_owned(),
                detector_block: "up-ne-liftout".to_owned(),
                observation_window_mm: 1200,
            },
        });
        let sid = "goods-siding";
        let restart = HandoverEvent::RestartRecovery {
            block: sid.to_owned(),
        };
        let acknowledge = HandoverEvent::AcknowledgeDetector {
            block: sid.to_owned(),
        };
        let sample = |reported, sample_id| HandoverEvent::SidingDetectorSample {
            block: sid.to_owned(),
            reported,
            sample_id,
        };
        let reverse = HandoverEvent::Reverse {
            locomotive: "shunter".to_owned(),
        };
        let tick = HandoverEvent::Tick {};
        with_session(&scenario, |session| {
            assert_eq!(session.apply(&restart).outcome, Some(Outcome::NoAuthority));
            session.apply(&shunt("shunt-to-headshunt"));
            for _ in 0..16 {
                session.apply(&tick);
            }
            session.apply(&reverse);
            session.apply(&shunt("shunt-to-siding"));
            for _ in 0..16 {
                session.apply(&tick);
            }
            assert_eq!(
                session
                    .apply(&HandoverEvent::UncoupleWagon {
                        locomotive: "shunter".to_owned(),
                    })
                    .outcome,
                Some(Outcome::Applied),
            );
            session.apply(&reverse);
            session.apply(&shunt("siding-to-headshunt"));
            for _ in 0..16 {
                session.apply(&tick);
            }
            session.apply(&reverse);
            assert_eq!(
                session
                    .apply(&sample(SidingDetectorOccupancy::Clear, 1))
                    .outcome,
                Some(Outcome::Applied),
            );

            let passenger_route = session.apply(&HandoverEvent::ReserveRoutes {
                requests: vec![RouteRequest {
                    locomotive: "passenger".to_owned(),
                    route: "passenger-via-up".to_owned(),
                }],
            });
            assert_eq!(
                passenger_route.route_decisions[0].result,
                ShuntingResult::Granted
            );
            // A profiled passenger reports its last nonzero speed at the end of the route.
            // The next tick would release that route once the observed speed reaches zero.
            let arriving = (0..64)
                .find_map(|_| {
                    let state = session.apply(&tick).state;
                    let passenger = &state.railway.locomotives[1];
                    (passenger.block == "down-west" && passenger.position_mm == 0).then_some(state)
                })
                .expect("passenger approached the end of its route");
            assert!(arriving.railway.locomotives[1].speed_mm_per_tick > 0);
            assert!(!arriving.railway.locks.is_empty());
            let cab = session.apply(&HandoverEvent::Acquire {
                locomotive: "passenger".to_owned(),
                client: "test-cab".to_owned(),
            });
            assert_eq!(cab.outcome, Some(Outcome::Acquired));

            let restarted = session.apply(&restart);
            assert_eq!(restarted.outcome, Some(Outcome::Applied));
            assert!(restarted.state.recovery_required);
            assert_eq!(restarted.state.railway, arriving.railway);
            assert_eq!(restarted.state.leases["passenger"].epoch, 2);
            assert_eq!(restarted.state.leases["passenger"].client, None);
            assert_eq!(
                restarted.state.leases["passenger"].requested_speed_mm_per_tick,
                0
            );
            assert_eq!(
                restarted.state.siding_recovery,
                Some(SidingRecoveryObservation {
                    standstill_verified: false,
                    fresh_occupied: false,
                })
            );
            assert_eq!(
                session
                    .apply(&sample(SidingDetectorOccupancy::Occupied, 1))
                    .outcome,
                Some(Outcome::Unreconciled),
            );
            let occupied = session.apply(&sample(SidingDetectorOccupancy::Occupied, 2));
            let required = occupied.state.siding_recovery.unwrap();
            assert!(required.fresh_occupied);
            assert!(!required.standstill_verified);
            assert_eq!(
                session.apply(&acknowledge).outcome,
                Some(Outcome::Unreconciled)
            );

            let stopped = session.apply(&tick).state;
            assert!(stopped.siding_recovery.unwrap().standstill_verified);
            assert_eq!(stopped.railway.locks, arriving.railway.locks);
            let clear = session.apply(&sample(SidingDetectorOccupancy::Clear, 3));
            assert!(!clear.state.siding_recovery.unwrap().fresh_occupied);
            assert_eq!(
                session.apply(&acknowledge).outcome,
                Some(Outcome::Unreconciled)
            );
            let occupied = session.apply(&sample(SidingDetectorOccupancy::Occupied, 4));
            assert!(occupied.state.siding_recovery.unwrap().fresh_occupied);

            let repeated = session.apply(&restart);
            assert_eq!(repeated.outcome, Some(Outcome::Applied));
            assert_eq!(repeated.state.railway.locks, arriving.railway.locks);
            assert_eq!(
                repeated.state.siding_recovery,
                Some(SidingRecoveryObservation {
                    standstill_verified: false,
                    fresh_occupied: false,
                })
            );
            assert_eq!(
                session
                    .apply(&sample(SidingDetectorOccupancy::Occupied, 4))
                    .outcome,
                Some(Outcome::Unreconciled),
            );
            let stopped_again = session.apply(&tick).state;
            assert!(stopped_again.siding_recovery.unwrap().standstill_verified);
            assert_eq!(
                session.apply(&acknowledge).outcome,
                Some(Outcome::Unreconciled)
            );
            let occupied_again = session.apply(&sample(SidingDetectorOccupancy::Occupied, 5));
            assert!(occupied_again.state.siding_recovery.unwrap().fresh_occupied);
            let cleared = session.apply(&acknowledge);
            assert_eq!(cleared.outcome, Some(Outcome::Applied));
            assert_eq!(cleared.state.siding_recovery, None);
            assert!(!cleared.state.recovery_required);
            assert_eq!(cleared.state.railway.locks, arriving.railway.locks);
            assert_eq!(cleared.state.railway.wagon, arriving.railway.wagon);
            let blocked = session.apply(&shunt("shunt-to-siding"));
            assert_eq!(
                blocked.route_decisions[0].result,
                ShuntingResult::BlockOccupied
            );
            assert!(session.apply(&tick).state.railway.locks.is_empty());
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn device_faults_after_a_session_poll_require_new_proof_before_acknowledgement() {
        use Outcome::{Applied, Unreconciled};
        use SidingDetectorOccupancy::{Clear, Occupied};

        let mut scenario = wagon_scenario(80);
        let point = "xo2-up".to_owned();
        let block = "up-ne-liftout".to_owned();
        scenario.point_proof = Some(PointProofConfig {
            point: point.clone(),
        });
        for route in [
            "shunt-to-headshunt",
            "shunt-to-siding",
            "siding-to-headshunt",
        ] {
            scenario.events.push(shunt(route));
            for _ in 0..16 {
                scenario.events.push(HandoverEvent::Tick {});
            }
            if route == "shunt-to-siding" {
                scenario.events.push(HandoverEvent::UncoupleWagon {
                    locomotive: "shunter".to_owned(),
                });
            }
            scenario.events.push(HandoverEvent::Reverse {
                locomotive: "shunter".to_owned(),
            });
        }
        scenario.events.push(HandoverEvent::ReserveRoutes {
            requests: vec![RouteRequest {
                locomotive: "passenger".to_owned(),
                route: "passenger-via-up".to_owned(),
            }],
        });
        let hold_id = scenario.events.len() + 1;
        scenario.events.push(HandoverEvent::HoldSession {
            reason: SessionRecoveryReason::CommandStation,
        });
        scenario.events.push(HandoverEvent::Tick {});

        let poll = |sample_id| HandoverEvent::SampleSessionRecovery { hold_id, sample_id };
        let acknowledge = HandoverEvent::AcknowledgeSessionRecovery { hold_id };
        let siding = |reported, sample_id| HandoverEvent::SidingDetectorSample {
            block: "goods-siding".to_owned(),
            reported,
            sample_id,
        };
        let lost = HandoverEvent::DetectorLost {
            block: block.clone(),
        };
        let fresh = HandoverEvent::DetectorFresh {
            block: block.clone(),
        };
        let failed = HandoverEvent::PointFeedbackFailed {
            point: point.clone(),
        };
        let restored = HandoverEvent::RestorePointFeedback {
            point: point.clone(),
        };
        let checks = [
            (poll(1), Applied),
            (lost, Applied),
            (acknowledge.clone(), Unreconciled),
            (fresh, Applied),
            (HandoverEvent::AcknowledgeDetector { block }, Applied),
            (acknowledge.clone(), Unreconciled),
            (poll(1), Unreconciled),
            (poll(2), Applied),
            (failed, Applied),
            (acknowledge.clone(), Unreconciled),
            (restored, Applied),
            (HandoverEvent::AcknowledgePointProof { point }, Applied),
            (acknowledge.clone(), Unreconciled),
            (poll(3), Applied),
            (siding(Clear, 1), Applied),
            (acknowledge.clone(), Unreconciled),
            (siding(Occupied, 1), Unreconciled),
            (siding(Occupied, 2), Applied),
            (acknowledge.clone(), Unreconciled),
            (poll(4), Applied),
            (siding(Clear, 1), Unreconciled),
            (acknowledge, Applied),
        ];
        let start = scenario.events.len();
        for (event, _) in &checks {
            scenario.events.push(event.clone());
        }
        let report = simulate_handover(scenario).unwrap();
        let locks = &report.steps[start - 1].state.railway.locks;
        assert!(locks.contains_key("point:xo2-up"));
        for (step, (event, expected)) in report.steps[start..].iter().zip(checks) {
            assert_eq!(step.outcome, Some(expected), "{event:?}");
            assert_eq!(&step.state.railway.locks, locks);
        }
        assert_eq!(replay_handover(&report).unwrap(), report);
    }

    #[test]
    fn arrival_under_detector_hold_or_restart_keeps_locks_until_acknowledged() {
        let mut scenario = maryport_signal_scenario();
        let entrance = scenario.signal.take().unwrap();
        for (block, restart) in [("up-ne-liftout", false), ("goods-siding", true)] {
            with_session(&scenario, |session| {
                let reserved = session.apply(&HandoverEvent::ReserveRoutes {
                    requests: vec![RouteRequest {
                        locomotive: entrance.locomotive.clone(),
                        route: entrance.route.clone(),
                    }],
                });
                let locks = reserved.state.railway.locks;
                assert!(!locks.is_empty());
                let tick = HandoverEvent::Tick {};
                let arrival = (0..40)
                    .map(|_| session.apply(&tick))
                    .find(|step| {
                        let train = &step.state.railway.locomotives[1];
                        train.block == "down-west" && train.position_mm == 0
                    })
                    .expect("passenger reaches the berth");
                assert!(arrival.state.railway.locomotives[1].speed_mm_per_tick > 0);
                let block = block.to_owned();
                session.apply(&HandoverEvent::DetectorLost {
                    block: block.clone(),
                });
                if restart {
                    session.apply(&HandoverEvent::RestartRecovery {
                        block: block.clone(),
                    });
                }
                let stopped = session.apply(&tick);
                assert_eq!(stopped.state.railway.locomotives[1].speed_mm_per_tick, 0);
                assert_eq!(stopped.state.railway.locks, locks);
                let fresh = session.apply(&HandoverEvent::DetectorFresh {
                    block: block.clone(),
                });
                assert_eq!(fresh.outcome, Some(Outcome::Applied));
                assert_eq!(session.apply(&tick).state.railway.locks, locks);
                let acknowledged = session.apply(&HandoverEvent::AcknowledgeDetector { block });
                assert_eq!(acknowledged.outcome, Some(Outcome::Applied));
                assert!(session.apply(&tick).state.railway.locks.is_empty());
                Ok(())
            })
            .unwrap();
        }
    }

    #[test]
    fn late_detector_loss_stops_short_even_without_a_signal() {
        let mut scenario = maryport_signal_scenario();
        let entrance = scenario.signal.take().unwrap();
        let reserve = HandoverEvent::ReserveRoutes {
            requests: vec![RouteRequest {
                locomotive: entrance.locomotive.clone(),
                route: entrance.route,
            }],
        };
        // The passenger covers 4,840 mm in 12 ticks. The lift-out is 329 mm
        // ahead, closer than the 360 mm of travel on the next braking tick.
        scenario.events.push(reserve);
        for _ in 0..12 {
            scenario.events.push(HandoverEvent::Tick {});
        }
        scenario.events.push(HandoverEvent::DetectorLost {
            block: entrance.protected_block.clone(),
        });
        for _ in 0..4 {
            scenario.events.push(HandoverEvent::Tick {});
        }
        scenario.events.extend([
            HandoverEvent::DetectorFresh {
                block: entrance.protected_block.clone(),
            },
            HandoverEvent::AcknowledgeDetector {
                block: entrance.protected_block.clone(),
            },
            HandoverEvent::AutoSpeed {
                locomotive: entrance.locomotive,
                epoch: 0,
                speed_mm_per_tick: 480,
            },
            HandoverEvent::Tick {},
        ]);
        let report = simulate_handover(scenario).unwrap();
        let approach = &report.steps[12].state.railway;
        assert_eq!(approach.locomotives[1].position_mm, 329);
        assert_eq!(approach.locomotives[1].speed_mm_per_tick, 480);
        assert!(!approach.locks.is_empty());
        for step in &report.steps[13..=17] {
            let railway = &step.state.railway;
            assert_eq!(railway.locks, approach.locks);
            assert_eq!(railway.occupancy[&entrance.protected_block], None);
            assert_eq!(railway.locomotives[1].block, entrance.approach_block);
            assert!(railway.locomotives[1].position_mm > 0);
        }
        let stopped = &report.steps[17].state.railway.locomotives[1];
        assert_eq!(stopped.speed_mm_per_tick, 0);
        for step in &report.steps[18..=20] {
            assert_eq!(step.outcome, Some(Outcome::Applied));
        }
        let resumed = &report.steps[21].state.railway.locomotives[1];
        assert_eq!(resumed.block, entrance.protected_block);
        assert_eq!(replay_handover(&report).unwrap(), report);
    }

    #[test]
    fn red_signal_waits_for_fresh_proof_and_protects_the_boundary_even_after_late_loss() {
        let scenario = maryport_signal_scenario();
        let signal = scenario.signal.as_ref().unwrap();
        let route = |locomotive: &str| HandoverEvent::ReserveRoutes {
            requests: vec![RouteRequest {
                locomotive: locomotive.to_owned(),
                route: signal.route.clone(),
            }],
        };
        let drive = HandoverEvent::AutoSpeed {
            locomotive: signal.locomotive.clone(),
            epoch: 0,
            speed_mm_per_tick: 480,
        };
        let tick = HandoverEvent::Tick {};

        with_session(&scenario, |session| {
            let wrong_train = session.apply(&route("shunter"));
            assert_eq!(
                wrong_train.route_decisions[0].result,
                ShuntingResult::SignalHeld
            );
            let reserved = session.apply(&route(&signal.locomotive));
            assert_eq!(reserved.route_decisions[0].result, ShuntingResult::Granted);
            let locks = reserved.state.railway.locks;
            let observed = reserved.state.signal.unwrap();
            assert_eq!(observed.aspect, SignalAspect::Red);
            assert!(observed.holds_movement);
            assert_eq!(observed.clear_sample_tick, None);
            assert_eq!(session.apply(&drive).outcome, Some(Outcome::NoAuthority));

            let sampled = session.apply(&tick);
            let observed = sampled.state.signal.unwrap();
            assert_eq!(observed.aspect, SignalAspect::Green);
            assert_eq!(observed.clear_sample_tick, Some(sampled.state.railway.tick));

            // An old sample at the preceding tick cannot clear the signal,
            // even when the virtual block still appears unoccupied.
            session.signal.as_mut().unwrap().clear_sample_tick = Some(0);
            assert_eq!(session.state().signal.unwrap().aspect, SignalAspect::Red);
            assert_eq!(session.apply(&drive).outcome, Some(Outcome::NoAuthority));
            session.apply(&tick);
            assert_eq!(session.apply(&drive).outcome, Some(Outcome::Applied));
            let near_signal = (0..40)
                .map(|_| session.apply(&tick))
                .find(|step| {
                    let passenger = &step.state.railway.locomotives[1];
                    passenger.block == signal.approach_block
                        && passenger.position_mm < passenger.speed_mm_per_tick
                })
                .expect("passenger reaches the signal at speed");
            assert_eq!(
                near_signal.state.signal.unwrap().aspect,
                SignalAspect::Green
            );
            let lost = session.apply(&HandoverEvent::DetectorLost {
                block: signal.protected_block.clone(),
            });
            assert_eq!(lost.state.signal.unwrap().aspect, SignalAspect::Red);
            for _ in 0..4 {
                let braking = session.apply(&tick);
                assert_eq!(braking.state.railway.locks, locks);
                let passenger = &braking.state.railway.locomotives[1];
                assert_eq!(passenger.block, signal.approach_block);
                assert!(passenger.position_mm > 0);
            }
            assert_eq!(session.state().railway.locomotives[1].speed_mm_per_tick, 0);
            let sampled = session.apply(&HandoverEvent::DetectorFresh {
                block: signal.protected_block.clone(),
            });
            assert_eq!(sampled.state.signal.unwrap().aspect, SignalAspect::Red);
            let acknowledged = session.apply(&HandoverEvent::AcknowledgeDetector {
                block: signal.protected_block.clone(),
            });
            assert_eq!(
                acknowledged.state.signal.unwrap().aspect,
                SignalAspect::Green
            );
            assert_eq!(session.apply(&drive).outcome, Some(Outcome::Applied));
            let entered = session.apply(&tick);
            assert_eq!(
                entered.state.railway.locomotives[1].block,
                signal.protected_block
            );
            let observed = entered.state.signal.unwrap();
            assert_eq!(observed.aspect, SignalAspect::Red);
            assert!(!observed.holds_movement);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn point_disagreement_requires_fresh_proof_and_standstill_before_acknowledgement() {
        let mut scenario = maryport_signal_scenario();
        let point = "xo2-up";
        scenario.point_proof = Some(PointProofConfig {
            point: point.to_owned(),
        });
        let signal = scenario.signal.as_ref().unwrap();
        let route = HandoverEvent::ReserveRoutes {
            requests: vec![RouteRequest {
                locomotive: signal.locomotive.clone(),
                route: signal.route.clone(),
            }],
        };
        let drive = HandoverEvent::AutoSpeed {
            locomotive: signal.locomotive.clone(),
            epoch: 0,
            speed_mm_per_tick: 480,
        };
        let tick = HandoverEvent::Tick {};
        let acknowledge = HandoverEvent::AcknowledgePointProof {
            point: point.to_owned(),
        };

        with_session(&scenario, |session| {
            session.apply(&tick);
            let reserved = session.apply(&route);
            assert_eq!(reserved.route_decisions[0].result, ShuntingResult::Granted);
            let locks = reserved.state.railway.locks;
            assert_eq!(reserved.state.signal.unwrap().aspect, SignalAspect::Green);
            assert_eq!(session.apply(&drive).outcome, Some(Outcome::Applied));
            let approach = (0..40)
                .map(|_| session.apply(&tick))
                .find(|step| {
                    let passenger = &step.state.railway.locomotives[1];
                    passenger.block == signal.approach_block && passenger.position_mm <= 1200
                })
                .expect("passenger reaches the braking approach");
            assert_eq!(approach.state.railway.locomotives[1].speed_mm_per_tick, 480);
            let failed = session.apply(&HandoverEvent::PointFeedbackFailed {
                point: point.to_owned(),
            });
            let observed = failed.state.point_proof.unwrap();
            assert_eq!(observed.commanded, PointPosition::Reverse);
            assert_eq!(observed.observed, Some(PointPosition::Normal));
            assert_eq!(observed.status, PointProofStatus::Disagreement);
            assert_eq!(failed.state.railway.points[point], PointPosition::Reverse);
            assert_eq!(failed.state.signal.unwrap().aspect, SignalAspect::Red);
            assert_eq!(
                session.apply(&route).route_decisions[0].result,
                ShuntingResult::PointProofHeld
            );
            assert_eq!(
                session.apply(&acknowledge).outcome,
                Some(Outcome::Unreconciled)
            );

            let restored = session.apply(&HandoverEvent::RestorePointFeedback {
                point: point.to_owned(),
            });
            let observed = restored.state.point_proof.unwrap();
            assert_eq!(observed.observed, Some(PointPosition::Reverse));
            assert_eq!(observed.observed_tick, Some(restored.state.railway.tick));
            assert_eq!(observed.status, PointProofStatus::AwaitingAcknowledgement);
            assert_eq!(restored.state.signal.unwrap().aspect, SignalAspect::Red);
            assert_eq!(
                session.apply(&acknowledge).outcome,
                Some(Outcome::Unreconciled)
            );
            assert_eq!(session.apply(&drive).outcome, Some(Outcome::NoAuthority));

            for _ in 0..4 {
                let braking = session.apply(&tick);
                assert_eq!(braking.state.railway.locks, locks);
                assert_eq!(
                    braking.state.railway.locomotives[1].block,
                    signal.approach_block
                );
            }
            let stopped = session.state().railway;
            assert_eq!(stopped.locomotives[1].speed_mm_per_tick, 0);
            assert!(stopped.locomotives[1].position_mm > 0);

            let acknowledged = session.apply(&acknowledge);
            assert_eq!(acknowledged.outcome, Some(Outcome::Applied));
            assert_eq!(
                acknowledged.state.signal.unwrap().aspect,
                SignalAspect::Green
            );
            assert_eq!(session.apply(&drive).outcome, Some(Outcome::Applied));
            let entered = session.apply(&tick);
            assert_eq!(
                entered.state.railway.locomotives[1].block,
                signal.protected_block
            );
            assert_eq!(entered.state.signal.unwrap().aspect, SignalAspect::Red);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn emergency_stop_holds_both_trains_until_fresh_standstill_and_matching_reset() {
        let mut scenario: HandoverScenario =
            serde_json::from_str(include_str!("../tests/fixtures/b04_live.json")).unwrap();
        let acquire = |locomotive: &str| HandoverEvent::Acquire {
            locomotive: locomotive.to_owned(),
            client: "cab".to_owned(),
        };
        scenario.events.push(acquire("shunter"));
        let first_stop = scenario.events.len() + 1;
        let stop = HandoverEvent::EmergencyStop {};
        let reset = |stop_id| HandoverEvent::ResetEmergencyStop { stop_id };
        let tick = HandoverEvent::Tick {};
        let manual = HandoverEvent::ManualSpeed {
            locomotive: "shunter".to_owned(),
            client: "cab".to_owned(),
            epoch: 1,
            speed_step: 126,
        };
        let auto = HandoverEvent::AutoSpeed {
            locomotive: "main-train".to_owned(),
            epoch: 0,
            speed_mm_per_tick: 250,
        };
        scenario.events.extend([
            stop.clone(),
            reset(first_stop),
            manual.clone(),
            auto.clone(),
            acquire("main-train"),
            HandoverEvent::ReserveRoutes {
                requests: vec![RouteRequest {
                    locomotive: "main-train".to_owned(),
                    route: "workington-to-station".to_owned(),
                }],
            },
            HandoverEvent::Reverse {
                locomotive: "shunter".to_owned(),
            },
            stop.clone(),
            tick.clone(),
            stop.clone(),
            reset(first_stop),
            manual,
            auto,
            tick.clone(),
        ]);
        let second_stop = scenario.events.len() + 1;
        scenario
            .events
            .extend([stop, tick, reset(first_stop), reset(second_stop)]);

        let report = simulate_handover(scenario).unwrap();
        let [
            moving,
            latched,
            early_reset,
            manual_blocked,
            auto_blocked,
            acquire_blocked,
            route_blocked,
            reverse_blocked,
            duplicate,
            standstill,
            duplicate_verified,
            cleared,
            manual_resumed,
            auto_resumed,
            moving_again,
            relatched,
            stood_again,
            stale_reset,
            cleared_again,
        ] = &report.steps[first_stop - 2..]
        else {
            panic!("unexpected emergency-stop event count")
        };
        assert_eq!(
            moving
                .state
                .railway
                .locomotives
                .iter()
                .map(|train| train.speed_mm_per_tick)
                .collect::<Vec<_>>(),
            [250, 250],
        );
        assert_eq!(latched.state.railway, moving.state.railway);
        assert_eq!(latched.state.emergency_stop_id, Some(first_stop));
        assert_eq!(
            latched.state.emergency_stop,
            Some(EmergencyStopState::Stopping)
        );
        assert_eq!(
            latched.commands,
            ["main-train", "shunter"].map(|locomotive| ShuntingCommand::SetSpeed {
                locomotive: locomotive.to_owned(),
                speed_mm_per_tick: 0,
            }),
        );
        assert_eq!(latched.acknowledgements, latched.commands);
        assert_eq!(
            latched.state.leases["shunter"].client.as_deref(),
            Some("cab")
        );
        assert_eq!(latched.state.leases["shunter"].epoch, 1);
        assert_eq!(early_reset.outcome, Some(Outcome::Unreconciled));
        for step in [manual_blocked, auto_blocked, acquire_blocked] {
            assert_eq!(step.outcome, Some(Outcome::EmergencyStopActive));
            assert!(step.commands.is_empty());
        }
        for step in [route_blocked, reverse_blocked] {
            assert_eq!(
                step.route_decisions[0].result,
                ShuntingResult::EmergencyStopActive
            );
        }
        assert_eq!(duplicate.state, latched.state);
        assert!(duplicate.commands.is_empty());
        assert_eq!(
            standstill.state.emergency_stop,
            Some(EmergencyStopState::StandstillVerified)
        );
        assert_eq!(duplicate_verified.state, standstill.state);
        for step in &report.steps[first_stop - 1..first_stop + 10] {
            assert_eq!(step.state.railway.locks, moving.state.railway.locks);
        }
        assert!(
            standstill
                .state
                .railway
                .locomotives
                .iter()
                .all(|train| train.speed_mm_per_tick == 0)
        );
        assert_eq!(cleared.outcome, Some(Outcome::Applied));
        assert_eq!(cleared.state.emergency_stop, None);
        assert_eq!(cleared.state.emergency_stop_id, None);
        assert_eq!(cleared.state.railway, standstill.state.railway);
        assert!(cleared.commands.is_empty());
        for step in [manual_resumed, auto_resumed] {
            assert_eq!(step.outcome, Some(Outcome::Applied));
        }
        assert!(
            moving_again
                .state
                .railway
                .locomotives
                .iter()
                .all(|train| train.speed_mm_per_tick > 0)
        );
        assert_eq!(relatched.state.emergency_stop_id, Some(second_stop));
        assert_eq!(
            relatched.state.emergency_stop,
            Some(EmergencyStopState::Stopping)
        );
        assert_eq!(
            stood_again.state.emergency_stop,
            Some(EmergencyStopState::StandstillVerified)
        );
        assert_eq!(stale_reset.outcome, Some(Outcome::NoAuthority));
        assert_eq!(stale_reset.state, stood_again.state);
        assert_eq!(cleared_again.outcome, Some(Outcome::Applied));
        assert_eq!(replay_handover(&report).unwrap(), report);
    }

    #[test]
    fn detector_restart_invalidates_emergency_standstill_without_clearing_the_latch() {
        let mut scenario: HandoverScenario =
            serde_json::from_str(include_str!("../tests/fixtures/b04_live.json")).unwrap();
        let stop_id = scenario.events.len() + 1;
        let block = "goods-siding".to_owned();
        scenario.events.extend([
            HandoverEvent::EmergencyStop {},
            HandoverEvent::Tick {},
            HandoverEvent::DetectorLost {
                block: block.clone(),
            },
            HandoverEvent::RestartRecovery { block },
            HandoverEvent::ResetEmergencyStop { stop_id },
            HandoverEvent::Tick {},
            HandoverEvent::ResetEmergencyStop { stop_id },
        ]);
        let report = simulate_handover(scenario).unwrap();
        let [_, stood, _, restarted, rejected, reobserved, reset] = &report.steps[stop_id - 1..]
        else {
            panic!("unexpected overlap event count")
        };
        assert_eq!(
            stood.state.emergency_stop,
            Some(EmergencyStopState::StandstillVerified)
        );
        assert_eq!(restarted.state.emergency_stop_id, Some(stop_id));
        assert_eq!(
            restarted.state.emergency_stop,
            Some(EmergencyStopState::Stopping)
        );
        assert!(restarted.state.recovery_required);
        assert_eq!(restarted.state.railway.locks, stood.state.railway.locks);
        assert_eq!(rejected.outcome, Some(Outcome::Unreconciled));
        assert_eq!(
            reobserved.state.emergency_stop,
            Some(EmergencyStopState::StandstillVerified)
        );
        assert_eq!(reset.outcome, Some(Outcome::Applied));
        assert_eq!(reset.state.emergency_stop, None);
        assert!(reset.state.recovery_required);
        assert!(reset.state.detector_hold.is_some());
        assert_eq!(reset.state.railway, reobserved.state.railway);
        assert_eq!(replay_handover(&report).unwrap(), report);
    }

    #[test]
    fn restart_requires_fresh_feedback_and_revokes_leases_without_releasing_locks() {
        let mut scenario: HandoverScenario =
            serde_json::from_str(include_str!("../tests/fixtures/b04_live.json")).unwrap();
        let block = "goods-siding".to_owned();
        let restart = HandoverEvent::RestartRecovery {
            block: block.clone(),
        };
        let fresh = HandoverEvent::DetectorFresh {
            block: block.clone(),
        };
        let acknowledge = HandoverEvent::AcknowledgeDetector {
            block: block.clone(),
        };
        let acquire = HandoverEvent::Acquire {
            locomotive: "shunter".to_owned(),
            client: "cab".to_owned(),
        };
        let nudge_main = HandoverEvent::AutoSpeed {
            locomotive: "main-train".to_owned(),
            epoch: 1,
            speed_mm_per_tick: 250,
        };
        let initial_len = scenario.events.len();
        scenario.events.extend([
            restart.clone(),
            acquire.clone(),
            HandoverEvent::DetectorLost { block },
            HandoverEvent::Tick {},
            fresh.clone(),
            restart,
            acknowledge.clone(),
            fresh,
            acknowledge.clone(),
            acquire.clone(),
            nudge_main.clone(),
            HandoverEvent::ManualSpeed {
                locomotive: "shunter".to_owned(),
                client: "cab".to_owned(),
                epoch: 1,
                speed_step: 126,
            },
            HandoverEvent::ReserveRoutes {
                requests: vec![RouteRequest {
                    locomotive: "main-train".to_owned(),
                    route: "workington-to-station".to_owned(),
                }],
            },
            HandoverEvent::Reverse {
                locomotive: "shunter".to_owned(),
            },
            HandoverEvent::Tick {},
            acknowledge,
            nudge_main,
            acquire,
            HandoverEvent::Tick {},
        ]);
        let report = simulate_handover(scenario).unwrap();
        let [
            invalid_restart,
            _,
            _,
            _,
            pre_restart,
            restarted,
            rejected_stale_feedback,
            fresh,
            rejected_unobserved_stop,
            rejected_acquire,
            rejected_speed,
            stale_cab,
            rejected_route,
            rejected_reverse,
            stopped,
            acknowledged,
            resumed,
            reacquired,
            moving,
        ] = &report.steps[initial_len..]
        else {
            panic!("unexpected restart recovery event count")
        };
        assert_eq!(invalid_restart.outcome, Some(Outcome::NoAuthority));
        assert_eq!(pre_restart.state.leases["shunter"].owner, Owner::Manual);
        assert_eq!(pre_restart.state.leases["shunter"].epoch, 1);
        assert_eq!(
            pre_restart.state.detector_hold.as_ref().unwrap().status,
            DetectorStatus::AwaitingAcknowledgement
        );
        assert_eq!(restarted.outcome, Some(Outcome::Applied));
        assert_eq!(restarted.state.railway, pre_restart.state.railway);
        assert_eq!(restarted.state.leases["shunter"].owner, Owner::Automation);
        assert_eq!(restarted.state.leases["shunter"].client, None);
        assert_eq!(restarted.state.leases["shunter"].epoch, 2);
        assert_eq!(restarted.state.leases["main-train"].epoch, 1);
        assert_eq!(
            restarted.commands,
            [ShuntingCommand::SetSpeed {
                locomotive: "main-train".to_owned(),
                speed_mm_per_tick: 0,
            }]
        );
        assert_eq!(restarted.commands, restarted.acknowledgements);
        assert_eq!(
            restarted.state.detector_hold.as_ref().unwrap().status,
            DetectorStatus::Unknown
        );
        assert_eq!(rejected_stale_feedback.outcome, Some(Outcome::Unreconciled));
        assert_eq!(fresh.outcome, Some(Outcome::Applied));
        assert_eq!(
            rejected_unobserved_stop.outcome,
            Some(Outcome::Unreconciled)
        );
        assert_eq!(rejected_acquire.outcome, Some(Outcome::NoAuthority));
        assert_eq!(rejected_speed.outcome, Some(Outcome::NoAuthority));
        assert_eq!(stale_cab.outcome, Some(Outcome::StaleLease));
        for step in [rejected_route, rejected_reverse] {
            assert_eq!(
                step.route_decisions[0].result,
                ShuntingResult::RecoveryRequired
            );
        }
        let previous = &pre_restart.state.railway;
        for step in &report.steps[initial_len + 5..=initial_len + 14] {
            let state = &step.state;
            assert!(state.recovery_required);
            assert_eq!(state.railway.locks, previous.locks);
            assert_eq!(state.railway.points, previous.points);
            assert_eq!(state.railway.occupancy, previous.occupancy);
            assert!(
                state
                    .leases
                    .values()
                    .all(|lease| lease.requested_speed_mm_per_tick == 0)
            );
        }
        for (before, after) in previous
            .locomotives
            .iter()
            .zip(&stopped.state.railway.locomotives)
        {
            assert_eq!(before.position_mm, after.position_mm);
            assert_eq!(after.speed_mm_per_tick, 0);
        }
        assert_eq!(acknowledged.outcome, Some(Outcome::Applied));
        assert!(!acknowledged.state.recovery_required);
        assert!(acknowledged.state.detector_hold.is_none());
        assert_eq!(acknowledged.state.railway.locks, previous.locks);
        assert_eq!(resumed.outcome, Some(Outcome::Applied));
        assert_eq!(reacquired.outcome, Some(Outcome::Acquired));
        assert_eq!(reacquired.state.leases["shunter"].epoch, 3);
        assert_eq!(moving.state.railway.locomotives[1].speed_mm_per_tick, 250);
        assert_eq!(replay_handover(&report).unwrap(), report);
    }

    #[test]
    fn detector_hold_preserves_the_route_until_a_fresh_clear_sample_is_acknowledged() {
        let mut scenario: HandoverScenario =
            serde_json::from_str(include_str!("../tests/fixtures/b04_live.json")).unwrap();
        // At the end of this prelude both trains have independent routes.
        scenario.events.truncate(8);
        scenario.events.push(HandoverEvent::Tick {});
        let detector = "goods-siding".to_owned();
        let fresh = HandoverEvent::DetectorFresh {
            block: detector.clone(),
        };
        let acknowledge = HandoverEvent::AcknowledgeDetector {
            block: detector.clone(),
        };
        let accelerate = HandoverEvent::AutoSpeed {
            locomotive: "shunter".to_owned(),
            epoch: 0,
            speed_mm_per_tick: 250,
        };
        let lose = HandoverEvent::DetectorLost {
            block: detector.clone(),
        };
        scenario.events.extend([
            lose.clone(),
            acknowledge.clone(),
            fresh.clone(),
            acknowledge.clone(),
            lose,
            HandoverEvent::Tick {},
            acknowledge.clone(),
            fresh,
            accelerate.clone(),
            acknowledge,
            accelerate,
            HandoverEvent::Tick {},
        ]);

        let report = simulate_handover(scenario).unwrap();
        let [
            moving,
            lost,
            no_feedback,
            refreshed,
            still_moving,
            lost_again,
            stopped,
            no_new_feedback,
            refreshed_again,
            held,
            acknowledged,
            resumed,
            moving_again,
        ] = &report.steps[8..]
        else {
            panic!("unexpected rehearsal sequence")
        };
        assert_eq!(lost.outcome, Some(Outcome::Applied));
        assert_eq!(
            lost.state.detector_hold,
            Some(DetectorHold {
                block: detector.clone(),
                status: DetectorStatus::Unknown,
            })
        );
        assert_eq!(
            lost.commands,
            vec![ShuntingCommand::SetSpeed {
                locomotive: "shunter".to_owned(),
                speed_mm_per_tick: 0,
            }]
        );
        assert_eq!(lost.acknowledgements, lost.commands);
        assert_eq!(no_feedback.outcome, Some(Outcome::Unreconciled));
        assert_eq!(
            refreshed.state.detector_hold.as_ref().unwrap().status,
            DetectorStatus::AwaitingAcknowledgement
        );
        assert_eq!(still_moving.outcome, Some(Outcome::Unreconciled));
        assert_eq!(
            lost_again.state.detector_hold.as_ref().unwrap().status,
            DetectorStatus::Unknown
        );
        assert_eq!(no_new_feedback.outcome, Some(Outcome::Unreconciled));
        assert_eq!(refreshed_again.outcome, Some(Outcome::Applied));
        assert_eq!(held.outcome, Some(Outcome::NoAuthority));
        assert!(held.commands.is_empty());
        assert_eq!(stopped.state.railway.occupancy[&detector], None);
        assert_eq!(stopped.state.railway.locomotives[0].speed_mm_per_tick, 0);
        assert_eq!(
            stopped.state.railway.locomotives[0].position_mm,
            moving.state.railway.locomotives[0].position_mm
        );
        assert_ne!(
            stopped.state.railway.locomotives[1],
            moving.state.railway.locomotives[1]
        );
        assert_eq!(stopped.state.railway.locks, moving.state.railway.locks);
        assert_eq!(stopped.state.leases["shunter"].owner, Owner::Automation);
        assert_eq!(acknowledged.outcome, Some(Outcome::Applied));
        assert_eq!(acknowledged.state.detector_hold, None);
        assert!(acknowledged.commands.is_empty());
        assert_eq!(resumed.outcome, Some(Outcome::Applied));
        assert_eq!(
            moving_again.state.railway.locomotives[0].speed_mm_per_tick,
            250
        );
        assert_eq!(replay_handover(&report).unwrap(), report);
    }

    #[test]
    fn routes_over_the_held_block_are_rejected_before_and_after_refresh() {
        let mut scenario: HandoverScenario =
            serde_json::from_str(include_str!("../tests/fixtures/b04_live.json")).unwrap();
        let reserve = scenario.events[0].clone();
        let block = "headshunt".to_owned();
        scenario.events = vec![
            HandoverEvent::DetectorLost {
                block: block.clone(),
            },
            reserve.clone(),
            HandoverEvent::DetectorFresh {
                block: block.clone(),
            },
            reserve.clone(),
            HandoverEvent::AcknowledgeDetector { block },
            reserve,
        ];
        let report = simulate_handover(scenario).unwrap();
        for step in [&report.steps[1], &report.steps[3]] {
            assert_eq!(step.route_decisions[0].result, ShuntingResult::DetectorHeld);
            assert!(step.state.railway.locks.is_empty());
        }
        assert_eq!(
            report.steps[5].route_decisions[0].result,
            ShuntingResult::Granted
        );
    }
}
