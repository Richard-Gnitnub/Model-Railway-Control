//! Maryport's live operating sequence on the recorded virtual handover session.

use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};

mod automatic;
mod brake_test;
mod layout_effects;
mod live_language;
mod locomotive_cab;
mod manual_goods;
mod north_stops;
mod pickup_radio;
mod platform_loop;
mod separation_radio;
mod session_recovery;
mod study_c;
mod up_down;
use crate::handover::{BrakeFeedback, BrakeTestMode, Xo3Phase};
pub use crate::handover::{CabAws, CabReverser, SessionRecoveryReason};
use layout_effects::LayoutEffects;
pub use layout_effects::{
    LayoutCue, LayoutCueKind, LayoutDaylight, LayoutEffectsReport, LayoutEffectsSnapshot,
    LayoutLighting, LayoutRadioPolicy, LayoutSeason, LayoutWeather,
};
pub use live_language::{LanguageReply, LanguageSource, LiveLanguageOutcome, LiveLanguageRefusal};
pub use locomotive_cab::{CabKind, LocomotiveCabSnapshot};
use manual_goods::GoodsMode;
pub use manual_goods::{GoodsAction, GoodsDesk};
pub use north_stops::NorthStop;
use pickup_radio::PickupRadio;
use separation_radio::SeparationRadio;
pub use session_recovery::SessionRecoverySnapshot;

use crate::{
    handover::{
        EmergencyStopState, HandoverEvent, HandoverReport, HandoverScenario, HandoverState,
        HandoverStep, Outcome, Owner, PointProofConfig, PointProofStatus, RosterEntry,
        RouteSignalConfig, Session, SidingDetectorOccupancy, SignalConfig, with_session,
    },
    maryport_schedule::{
        GOODS_SIDING, HEADSHUNT, Movement, MovementKind, OperatingTimetable,
        OperatingTimetableSnapshot, PASSENGER, PASSENGER_DOWN, PASSENGER_UP, SHUNTER,
        SIDING_TO_HEADSHUNT, TO_HEADSHUNT, TO_SIDING, TimetableEdition, UP_TO_SIDING,
    },
    passing_loop::RouteRequest,
    shunting::{
        BlockEnd, BrakingApproach, CabDriveDemand, Direction, MotionProfile, ShuntingCommand,
        ShuntingLocomotive, ShuntingResult, ShuntingRoute, ShuntingScenario, TractionProfile,
        WagonConfig,
    },
    withrottle::ThrottleSession,
};

const LIFT_OUT: &str = "up-ne-liftout";
const TIMETABLE_DRILL_SIGNAL: &str = "up-lift-out";
const LIFT_OUT_RESOURCE: &str = "block:up-ne-liftout";
const XO2_UP: &str = "xo2-up";
const DRILL_APPROACH_MM: u32 = 1_200;
const CAB_TIMEOUT: Duration = Duration::from_secs(6);
const SEPARATION_SIDING_SAMPLE_ID: u64 = 1;
const LANGUAGE_DISPATCH_WINDOW_TICKS: u64 = 20;

fn valid_cab_client(client: &str) -> bool {
    !client.is_empty()
        && client.len() <= 64
        && !client.starts_with("withrottle-")
        && client
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum CabRequest {
    ManualGoods {
        run_id: u64,
        client: String,
        operation: GoodsAction,
    },
    Start {
        run_id: u64,
        client: String,
    },
    StartDrill {
        run_id: u64,
        client: String,
    },
    StartXo3Drill {
        run_id: u64,
        client: String,
    },
    RestartXo3 {
        run_id: u64,
        client: String,
    },
    TestStaleXo3Feedback {
        run_id: u64,
        client: String,
    },
    RestoreXo3Feedback {
        run_id: u64,
        client: String,
    },
    ReconnectXo3Jammed {
        run_id: u64,
        client: String,
    },
    ReconnectXo3Conflict {
        run_id: u64,
        client: String,
    },
    CorrectXo3Contacts {
        run_id: u64,
        client: String,
        epoch: u64,
    },
    ClearXo3Jam {
        run_id: u64,
        client: String,
        epoch: u64,
    },
    AcknowledgeXo3WithLoss {
        run_id: u64,
        client: String,
        epoch: u64,
        sample_tick: u64,
    },
    AcknowledgeXo3WithRestart {
        run_id: u64,
        client: String,
        epoch: u64,
        sample_tick: u64,
    },
    AcknowledgeXo3 {
        run_id: u64,
        client: String,
        epoch: u64,
        sample_tick: u64,
    },
    SetWeather {
        run_id: u64,
        client: String,
        weather: LayoutWeather,
    },
    SetSeason {
        run_id: u64,
        client: String,
        season: LayoutSeason,
    },
    SetOperatingDate {
        run_id: u64,
        client: String,
        date: String,
    },
    SetLayoutTime {
        run_id: u64,
        client: String,
        minute_of_day: u16,
    },
    SetClockHeld {
        run_id: u64,
        client: String,
        held: bool,
    },
    LanguageCommand {
        run_id: u64,
        client: String,
        observed_revision: usize,
        source: LanguageSource,
        text: String,
    },
    SampleBrakeTest {
        run_id: u64,
        client: String,
        test_id: usize,
        sample_id: u64,
        feedback: BrakeFeedback,
    },
    RetryBrakeTest {
        run_id: u64,
        client: String,
        test_id: usize,
    },
    InjectSessionFault {
        run_id: u64,
        client: String,
        fault: SessionRecoveryReason,
    },
    SampleSessionRecovery {
        run_id: u64,
        client: String,
        hold_id: usize,
        sample_id: u64,
    },
    AcknowledgeSessionRecovery {
        run_id: u64,
        client: String,
        hold_id: usize,
    },
    RestoreSignalProof {
        run_id: u64,
        client: String,
    },
    AcknowledgeSignalProof {
        run_id: u64,
        client: String,
    },
    RestoreFeedback {
        run_id: u64,
        client: String,
    },
    RestoreSidingFeedback {
        run_id: u64,
        client: String,
    },
    TestStaleSidingFeedback {
        run_id: u64,
        client: String,
    },
    AcknowledgeSidingRecovery {
        run_id: u64,
        client: String,
    },
    ConfirmSeparationContact {
        run_id: u64,
        client: String,
    },
    RecoupleSeparatedWagon {
        run_id: u64,
        client: String,
    },
    AcknowledgeSeparationRecovery {
        run_id: u64,
        client: String,
    },
    AcknowledgeBrakeRetest {
        run_id: u64,
        client: String,
        test_id: usize,
    },
    AcknowledgeDetector {
        run_id: u64,
        client: String,
    },
    RestorePointFeedback {
        run_id: u64,
        client: String,
    },
    AcknowledgePointProof {
        run_id: u64,
        client: String,
    },
    EmergencyStop {
        run_id: u64,
        client: String,
    },
    ResetEmergencyStop {
        run_id: u64,
        client: String,
        stop_id: usize,
    },
    Reset {
        run_id: u64,
        client: String,
    },
    Acquire {
        run_id: u64,
        client: String,
    },
    Speed {
        run_id: u64,
        client: String,
        epoch: u64,
        speed_step: u8,
    },
    StartAwsDrill {
        run_id: u64,
        client: String,
    },
    CabDrive {
        run_id: u64,
        client: String,
        epoch: u64,
        drive: CabDriveDemand,
    },
    CabReverser {
        run_id: u64,
        client: String,
        epoch: u64,
        reverser: CabReverser,
    },
    CabHorn {
        run_id: u64,
        client: String,
        epoch: u64,
    },
    CabAwsAcknowledge {
        run_id: u64,
        client: String,
        epoch: u64,
    },
    Sand {
        run_id: u64,
        client: String,
        epoch: u64,
        enabled: bool,
    },
    Release {
        run_id: u64,
        client: String,
        epoch: u64,
    },
    Heartbeat {
        run_id: u64,
        client: String,
        epoch: u64,
    },
}

impl CabRequest {
    fn context(&self) -> (u64, &str) {
        match self {
            Self::Start { run_id, client }
            | Self::ManualGoods { run_id, client, .. }
            | Self::StartDrill { run_id, client }
            | Self::StartXo3Drill { run_id, client }
            | Self::RestartXo3 { run_id, client }
            | Self::TestStaleXo3Feedback { run_id, client }
            | Self::RestoreXo3Feedback { run_id, client }
            | Self::ReconnectXo3Jammed { run_id, client }
            | Self::ReconnectXo3Conflict { run_id, client }
            | Self::CorrectXo3Contacts { run_id, client, .. }
            | Self::ClearXo3Jam { run_id, client, .. }
            | Self::AcknowledgeXo3WithLoss { run_id, client, .. }
            | Self::AcknowledgeXo3WithRestart { run_id, client, .. }
            | Self::AcknowledgeXo3 { run_id, client, .. }
            | Self::SetWeather { run_id, client, .. }
            | Self::SetSeason { run_id, client, .. }
            | Self::SetOperatingDate { run_id, client, .. }
            | Self::SetLayoutTime { run_id, client, .. }
            | Self::SetClockHeld { run_id, client, .. }
            | Self::LanguageCommand { run_id, client, .. }
            | Self::SampleBrakeTest { run_id, client, .. }
            | Self::RetryBrakeTest { run_id, client, .. }
            | Self::InjectSessionFault { run_id, client, .. }
            | Self::SampleSessionRecovery { run_id, client, .. }
            | Self::AcknowledgeSessionRecovery { run_id, client, .. }
            | Self::RestoreSignalProof { run_id, client }
            | Self::AcknowledgeSignalProof { run_id, client }
            | Self::RestoreFeedback { run_id, client }
            | Self::RestoreSidingFeedback { run_id, client }
            | Self::TestStaleSidingFeedback { run_id, client }
            | Self::AcknowledgeSidingRecovery { run_id, client }
            | Self::ConfirmSeparationContact { run_id, client }
            | Self::RecoupleSeparatedWagon { run_id, client }
            | Self::AcknowledgeSeparationRecovery { run_id, client }
            | Self::AcknowledgeBrakeRetest { run_id, client, .. }
            | Self::AcknowledgeDetector { run_id, client }
            | Self::RestorePointFeedback { run_id, client }
            | Self::AcknowledgePointProof { run_id, client }
            | Self::EmergencyStop { run_id, client }
            | Self::ResetEmergencyStop { run_id, client, .. }
            | Self::Reset { run_id, client }
            | Self::Acquire { run_id, client }
            | Self::Speed { run_id, client, .. }
            | Self::Sand { run_id, client, .. }
            | Self::StartAwsDrill { run_id, client }
            | Self::CabDrive { run_id, client, .. }
            | Self::CabReverser { run_id, client, .. }
            | Self::CabHorn { run_id, client, .. }
            | Self::CabAwsAcknowledge { run_id, client, .. }
            | Self::Release { run_id, client, .. }
            | Self::Heartbeat { run_id, client, .. } => (*run_id, client),
        }
    }

    pub fn client(&self) -> &str {
        self.context().1
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveStatus {
    Ready,
    Running,
    Complete,
}

#[derive(Serialize)]
pub struct LiveSnapshot {
    pub run_id: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub manual_goods: Option<GoodsDesk>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub north_stops: Option<[NorthStop; 2]>,
    pub revision: usize,
    pub status: LiveStatus,
    pub state: HandoverState,
    pub activity: &'static str,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub braking_pilot: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub false_clear_drill: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub siding_restart_drill: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub siding_checkpoint_ready: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub siding_feedback_ready: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub wagon_pickup_drill: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub brake_test_drill: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub brake_retest_drill: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retest_call: Option<LayoutCue>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub train_separation_drill: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub separation_call: Option<LayoutCue>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pickup_call: Option<LayoutCue>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub maryport_r13: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub up_down: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub study_c: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub platform_loop: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub automatic_timetable: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub separation_recovery_drill: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub signalled_timetable: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub xo3_available: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub engine_driver_demo: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub withrottle_cabs: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub driving_physics: Option<PhysicsPreset>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cab_locomotive: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub locomotive_cab: Option<LocomotiveCabSnapshot>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub physics_stop: Option<PhysicsStopObservation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operating_session: Option<OperatingTimetableSnapshot>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout_effects: Option<LayoutEffectsSnapshot>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub live_language: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_recovery: Option<SessionRecoverySnapshot>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OperatingSessionReport {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub maryport_r13: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub up_down: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub study_c: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub platform_loop: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub automatic_timetable: bool,
    pub inputs: Vec<OperatingSessionInput>,
    pub handover: HandoverReport,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xo3_observation: Option<automatic::xo3_observation::Xo3Observation>,
    pub operating_session: OperatingTimetableSnapshot,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub engine_driver_demo: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driving_physics: Option<PhysicsPreset>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locomotive_cab: Option<CabKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub physics_stop: Option<PhysicsStopObservation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout_effects: Option<LayoutEffectsReport>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub live_language: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub session_recovery: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum OperatingSessionInput {
    Start,
    ManualGoods {
        operation: GoodsAction,
    },
    StartSignalDrill,
    StartXo3Drill,
    StartAwsDrill,
    RestoreSignalProof,
    AcknowledgeSignalProof,
    SetWeather {
        weather: LayoutWeather,
    },
    SetSeason {
        season: LayoutSeason,
    },
    SetOperatingDate {
        date: String,
    },
    SetLayoutTime {
        minute_of_day: u16,
    },
    SetClockHeld {
        held: bool,
    },
    LanguageCommand {
        client: String,
        observed_revision: usize,
        source: LanguageSource,
        text: String,
        reply: LanguageReply,
    },
    InjectSessionFault {
        fault: SessionRecoveryReason,
    },
    RestartSession,
    SampleSessionRecovery {
        hold_id: usize,
        sample_id: u64,
    },
    AcknowledgeSessionRecovery {
        hold_id: usize,
    },
    Tick,
    Control {
        event: HandoverEvent,
    },
}

pub fn replay_operating_session(
    recorded: &OperatingSessionReport,
) -> Result<OperatingSessionReport, String> {
    verify_operating_session(recorded).map(|(report, _)| report)
}

fn verify_operating_session(
    recorded: &OperatingSessionReport,
) -> Result<(OperatingSessionReport, LiveStatus), String> {
    let brake_test = recorded.handover.scenario.brake_test;
    let pilot = if recorded.automatic_timetable {
        MaryportPilot::Automatic
    } else if recorded.platform_loop {
        MaryportPilot::PlatformLoop
    } else if recorded.study_c {
        MaryportPilot::StudyC
    } else if recorded.up_down {
        MaryportPilot::UpDown
    } else if brake_test == Some(BrakeTestMode::Drill) {
        MaryportPilot::BrakeTest
    } else if let Some(kind) = recorded.locomotive_cab {
        MaryportPilot::LocomotiveCab(kind)
    } else if let Some(preset) = recorded.driving_physics {
        MaryportPilot::DrivingPhysics(preset)
    } else if recorded.engine_driver_demo {
        MaryportPilot::EngineDriverDemo
    } else if recorded.handover.scenario.route_signals.is_empty() {
        MaryportPilot::OperatingSession
    } else {
        MaryportPilot::SignalledTimetable
    };
    let features = LiveFeatures {
        layout_effects: recorded.layout_effects.is_some(),
        live_language: recorded.live_language,
        session_recovery: recorded.session_recovery,
    };
    // R13 journals recorded before the brake-test drill have no proof events.
    // Replay their original plan. New live sessions never select this variant.
    let plan = match (recorded.maryport_r13, brake_test) {
        (true, None) => Plan::LegacyR13,
        (true, Some(_)) => Plan::R13,
        (false, _) => Plan::R12,
    };
    if let Some(effects) = &recorded.layout_effects
        && recorded.automatic_timetable
        && (effects.operating_date.is_none()
            || !matches!(
                effects.radio_policy,
                LayoutRadioPolicy::WeatherOnly | LayoutRadioPolicy::DriverAtDangerAndSetOut
            ))
    {
        return Err("Automatic R13 requires a dated timetable and current radio policy.".into());
    }
    if let Some(effects) = &recorded.layout_effects
        && effects.radio_policy == LayoutRadioPolicy::WeatherOnly
        && (plan != Plan::R13
            || brake_test != Some(BrakeTestMode::Automatic)
            || effects.operating_date.is_none())
    {
        return Err("Weather-only recordings require a dated R13 timetable.".to_owned());
    }
    let source = Some(PlanSource::Replay(
        &recorded.handover.scenario,
        recorded.operating_session.edition,
    ));
    with_plan(1, None, Some(pilot), features, plan, source, |live| {
        if let (Some(effects), Some(recorded_effects)) =
            (&mut live.layout_effects, &recorded.layout_effects)
        {
            effects.set_radio_policy(recorded_effects.radio_policy);
        }
        live.replay_operating_inputs(recorded)?;
        let report = live
            .operating_session_report()
            .expect("operating session has a timetable");
        if &report != recorded {
            return Err("Replay diverges from the recorded operating session.".to_owned());
        }
        Ok((report, live.status))
    })
}

impl MaryportLive<'_, '_> {
    fn replay_operating_inputs(&mut self, recorded: &OperatingSessionReport) -> Result<(), String> {
        if let (Some(effects), Some(recorded_effects)) =
            (&mut self.layout_effects, &recorded.layout_effects)
        {
            effects.prepare_clock_for_replay(recorded_effects);
        }
        for input in &recorded.inputs {
            if self.automatic_timetable && !automatic::valid_input(input) {
                return Err("Unexpected automatic timetable control.".into());
            }
            match input {
                OperatingSessionInput::ManualGoods { operation } => {
                    if self.goods_order(*operation) != Outcome::Applied {
                        return Err("Invalid manual goods order.".to_owned());
                    }
                }
                OperatingSessionInput::Start => {
                    self.start(false)?;
                }
                OperatingSessionInput::StartXo3Drill if self.xo3_available() => {
                    if self.start_xo3_drill() != Outcome::Applied {
                        return Err("Invalid XO3 drill request.".to_owned());
                    }
                }
                OperatingSessionInput::StartSignalDrill if self.is_signalled_timetable() => {
                    self.start(true)?;
                }
                OperatingSessionInput::StartAwsDrill
                    if self.locomotive_cab == Some(CabKind::Class37) =>
                {
                    self.start_aws_drill()?;
                }
                OperatingSessionInput::RestoreSignalProof if self.is_signalled_timetable() => {
                    self.timetable_proof_action(false);
                }
                OperatingSessionInput::AcknowledgeSignalProof if self.is_signalled_timetable() => {
                    self.timetable_proof_action(true);
                }
                OperatingSessionInput::SetWeather { weather } if self.layout_effects.is_some() => {
                    self.set_weather(*weather);
                }
                OperatingSessionInput::SetSeason { season } if self.layout_effects.is_some() => {
                    self.set_season(*season)?;
                }
                OperatingSessionInput::SetOperatingDate { .. }
                | OperatingSessionInput::SetLayoutTime { .. }
                | OperatingSessionInput::SetClockHeld { .. } => {
                    if self.clock_input(input.clone())? != Outcome::Applied {
                        return Err("Clock edits require a dated layout.".to_owned());
                    }
                }
                OperatingSessionInput::LanguageCommand {
                    client,
                    observed_revision,
                    source,
                    text,
                    ..
                } if self.live_language => {
                    // Replay runs both in the verifier and in the newly opened cab session.
                    self.language_command(self.run_id, client, *observed_revision, *source, text);
                }
                OperatingSessionInput::InjectSessionFault { fault }
                    if self.session_recovery && self.status == LiveStatus::Running =>
                {
                    self.inject_session_fault(*fault);
                }
                OperatingSessionInput::RestartSession
                    if self.session_recovery && self.status == LiveStatus::Running =>
                {
                    self.restart_operating_session();
                }
                OperatingSessionInput::SampleSessionRecovery { hold_id, sample_id }
                    if self.session_recovery && self.status == LiveStatus::Running =>
                {
                    self.sample_operating_session(*hold_id, *sample_id);
                }
                OperatingSessionInput::AcknowledgeSessionRecovery { hold_id }
                    if self.session_recovery && self.status == LiveStatus::Running =>
                {
                    self.acknowledge_operating_session(*hold_id);
                }
                OperatingSessionInput::Tick if self.status == LiveStatus::Running => {
                    self.tick_session();
                }
                OperatingSessionInput::Control { event }
                    if self.status == LiveStatus::Running && self.accepts_control_event(event) =>
                {
                    self.record_control(event.clone());
                }
                _ => return Err("Invalid operating-session replay input.".to_owned()),
            }
        }
        Ok(())
    }
}

fn is_brake_test_input(event: &HandoverEvent) -> bool {
    matches!(
        event,
        HandoverEvent::SampleBrakeTest { .. } | HandoverEvent::RetryBrakeTest { .. }
    )
}

fn is_xo3_input(event: &HandoverEvent) -> bool {
    matches!(
        event,
        HandoverEvent::RestoreXo3Feedback {}
            | HandoverEvent::ReconnectXo3Jammed {}
            | HandoverEvent::ReconnectXo3Conflict {}
            | HandoverEvent::CorrectXo3Contacts { .. }
            | HandoverEvent::ClearXo3Jam { .. }
            | HandoverEvent::TestStaleXo3Feedback {}
            | HandoverEvent::AcknowledgeXo3WithLoss { .. }
            | HandoverEvent::AcknowledgeXo3 { .. }
    )
}

fn is_control_event(event: &HandoverEvent) -> bool {
    matches!(
        event,
        HandoverEvent::Acquire { .. }
            | HandoverEvent::Release { .. }
            | HandoverEvent::ManualSpeed { .. }
            | HandoverEvent::ManualSand { .. }
            | HandoverEvent::ManualDirection { .. }
            | HandoverEvent::Disconnect { .. }
            | HandoverEvent::EmergencyStop {}
            | HandoverEvent::ResetEmergencyStop { .. }
    )
}

#[derive(Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrakingRates {
    pub acceleration_mm_per_tick_squared: u32,
    pub braking_mm_per_tick_squared: u32,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PhysicsPreset {
    Light,
    Heavy,
    LowAdhesion,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PhysicsProfiles {
    light: TractionProfile,
    heavy_consist_mass_kg: u32,
    low_adhesion_permille: u32,
    sanded_adhesion_permille: u32,
}

impl PhysicsPreset {
    fn profile(self) -> Result<TractionProfile, String> {
        let profiles: PhysicsProfiles = serde_json::from_str(include_str!(
            "../tests/fixtures/maryport-driving-physics.json"
        ))
        .map_err(|error| format!("invalid Maryport traction profiles: {error}"))?;
        let mut profile = profiles.light;
        match self {
            Self::Light => {}
            Self::Heavy => profile.consist_mass_kg = profiles.heavy_consist_mass_kg,
            Self::LowAdhesion => {
                profile.adhesion_permille = profiles.low_adhesion_permille;
                profile.sanded_adhesion_permille = Some(profiles.sanded_adhesion_permille);
            }
        }
        Ok(profile)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PhysicsStopObservation {
    pub distance_mm: u64,
    pub verified: bool,
}

struct PhysicsStop {
    start_mm: u64,
    observation: PhysicsStopObservation,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MaryportPilot {
    Signal,
    PointProof,
    WagonSetOut,
    FalseClear,
    SidingRestart,
    WagonPickup,
    BrakeTest,
    TrainSeparation,
    SeparationRecovery,
    OperatingSession,
    SignalledTimetable,
    UpDown,
    StudyC,
    PlatformLoop,
    Automatic,
    EngineDriverDemo,
    DrivingPhysics(PhysicsPreset),
    LocomotiveCab(CabKind),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PassengerLeg {
    Waiting,
    ViaUp,
    ViaDown,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WagonSetOut {
    Delivering,
    Withdrawing,
    AwaitingSidingFeedback,
    CheckingOccupiedSiding,
    ApproachingPickup,
    AtPickupContact,
    CoupledForPickup,
    RemovingWagon,
    SeparationStopping,
    SeparationHeld,
    ResumingWithdrawal,
    OccupancyProved,
}

pub struct MaryportLive<'track, 'run> {
    session: &'run mut Session<'track>,
    scenario: HandoverScenario,
    initial: HandoverState,
    steps: Vec<HandoverStep>,
    events: Vec<HandoverEvent>,
    run_id: u64,
    status: LiveStatus,
    activity: &'static str,
    passenger_leg: PassengerLeg,
    shunter_to_siding: bool,
    wagon_set_out: Option<WagonSetOut>,
    false_clear_drill: bool,
    siding_restart_drill: bool,
    wagon_pickup_drill: bool,
    train_separation_drill: bool,
    separation_radio: SeparationRadio,
    pickup_radio: PickupRadio,
    maryport_r13: bool,
    up_down: bool,
    study_c: bool,
    platform_loop: bool,
    automatic_timetable: bool,
    north_stops: Option<[NorthStop; 2]>,
    separation_recovery_drill: bool,
    engine_driver_demo: bool,
    driving_physics: Option<PhysicsPreset>,
    locomotive_cab: Option<CabKind>,
    aws_drill_armed: bool,
    physics_stop: Option<PhysicsStop>,
    operating_timetable: Option<OperatingTimetable>,
    goods_mode: GoodsMode,
    operating_inputs: Vec<OperatingSessionInput>,
    layout_effects: Option<LayoutEffects>,
    live_language: bool,
    session_recovery: bool,
    cab_contacts: BTreeMap<&'static str, CabContact>,
    approach_drill_armed: bool,
    restart_during_xo3_stop: bool,
}

struct CabContact {
    client: String,
    epoch: u64,
    at: Instant,
}

pub fn with_maryport_live<T>(
    run_id: u64,
    run: impl FnOnce(&mut MaryportLive<'_, '_>) -> Result<T, String>,
) -> Result<T, String> {
    with_maryport_live_profile(run_id, None, run)
}

pub fn with_maryport_live_profile<T>(
    run_id: u64,
    rates: Option<BrakingRates>,
    run: impl FnOnce(&mut MaryportLive<'_, '_>) -> Result<T, String>,
) -> Result<T, String> {
    with_maryport_live_options(run_id, rates, false, run)
}

pub fn with_maryport_live_options<T>(
    run_id: u64,
    rates: Option<BrakingRates>,
    signal_pilot: bool,
    run: impl FnOnce(&mut MaryportLive<'_, '_>) -> Result<T, String>,
) -> Result<T, String> {
    with_maryport_live_pilot(
        run_id,
        rates,
        signal_pilot.then_some(MaryportPilot::Signal),
        run,
    )
}

pub fn with_maryport_live_pilot<T>(
    run_id: u64,
    rates: Option<BrakingRates>,
    pilot: Option<MaryportPilot>,
    run: impl FnOnce(&mut MaryportLive<'_, '_>) -> Result<T, String>,
) -> Result<T, String> {
    with_maryport_live_environment(run_id, rates, pilot, false, run)
}

pub fn with_maryport_live_environment<T>(
    run_id: u64,
    rates: Option<BrakingRates>,
    pilot: Option<MaryportPilot>,
    layout_effects: bool,
    run: impl FnOnce(&mut MaryportLive<'_, '_>) -> Result<T, String>,
) -> Result<T, String> {
    with_maryport_live_features(
        run_id,
        rates,
        pilot,
        LiveFeatures {
            layout_effects,
            live_language: false,
            session_recovery: false,
        },
        run,
    )
}

#[derive(Clone, Copy, Debug, Default)]
pub struct LiveFeatures {
    pub layout_effects: bool,
    pub live_language: bool,
    pub session_recovery: bool,
}

pub fn with_maryport_live_features<T>(
    run_id: u64,
    rates: Option<BrakingRates>,
    pilot: Option<MaryportPilot>,
    features: LiveFeatures,
    run: impl FnOnce(&mut MaryportLive<'_, '_>) -> Result<T, String>,
) -> Result<T, String> {
    with_maryport_plan(run_id, rates, pilot, features, false, run)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Plan {
    R12,
    LegacyR13,
    R13,
}

pub fn with_maryport_plan<T>(
    run_id: u64,
    rates: Option<BrakingRates>,
    pilot: Option<MaryportPilot>,
    features: LiveFeatures,
    maryport_r13: bool,
    run: impl FnOnce(&mut MaryportLive<'_, '_>) -> Result<T, String>,
) -> Result<T, String> {
    let plan = if maryport_r13
        || matches!(
            pilot,
            Some(MaryportPilot::WagonPickup | MaryportPilot::BrakeTest)
        ) {
        Plan::R13
    } else {
        Plan::R12
    };
    // New signalled R13 sessions share one weather report even without sound.
    // Replay calls with_plan directly to preserve journals without a clock.
    with_plan(run_id, rates, pilot, features, plan, None, |live| {
        if live.maryport_r13 && live.is_signalled_timetable() && live.layout_effects.is_none() {
            live.layout_effects = Some(LayoutEffects::weather_only());
        }
        run(live)
    })
}

#[derive(Clone, Copy)]
enum PlanSource<'a> {
    Replay(&'a HandoverScenario, Option<TimetableEdition>),
    #[cfg(test)]
    BrakingOnly,
    #[cfg(test)]
    StudyD,
    #[cfg(test)]
    StoppingTrial,
}

fn with_plan<T>(
    run_id: u64,
    mut rates: Option<BrakingRates>,
    pilot: Option<MaryportPilot>,
    features: LiveFeatures,
    plan: Plan,
    source: Option<PlanSource<'_>>,
    run: impl FnOnce(&mut MaryportLive<'_, '_>) -> Result<T, String>,
) -> Result<T, String> {
    let LiveFeatures {
        layout_effects,
        live_language,
        session_recovery,
    } = features;
    let brake_test_drill = pilot == Some(MaryportPilot::BrakeTest);
    let layout_effects = layout_effects || brake_test_drill;
    let maryport_r13 = plan != Plan::R12;
    let pilot = pilot.or_else(|| {
        (layout_effects || live_language || session_recovery)
            .then_some(MaryportPilot::SignalledTimetable)
    });
    let engine_driver_demo = pilot == Some(MaryportPilot::EngineDriverDemo);
    let driving_physics = match pilot {
        Some(MaryportPilot::DrivingPhysics(preset)) => Some(preset),
        _ => None,
    };
    let locomotive_cab = match pilot {
        Some(MaryportPilot::LocomotiveCab(kind)) => Some(kind),
        _ => None,
    };
    let automatic_timetable = pilot == Some(MaryportPilot::Automatic);
    let platform_loop = automatic_timetable || pilot == Some(MaryportPilot::PlatformLoop);
    let study_c = platform_loop || pilot == Some(MaryportPilot::StudyC);
    let up_down = study_c || pilot == Some(MaryportPilot::UpDown);
    if up_down {
        up_down::check_options(plan, features)?;
    }
    let signalled_timetable = up_down
        || brake_test_drill
        || engine_driver_demo
        || locomotive_cab.is_some()
        || driving_physics.is_some()
        || pilot == Some(MaryportPilot::SignalledTimetable);
    if layout_effects && !signalled_timetable {
        return Err("Maryport layout effects need a signalled operating timetable.".to_owned());
    }
    if live_language && !signalled_timetable {
        return Err("Maryport live language needs a signalled operating timetable.".to_owned());
    }
    if session_recovery && !signalled_timetable {
        return Err(
            "Maryport whole-session recovery needs a signalled operating timetable.".to_owned(),
        );
    }
    let operating_session = signalled_timetable || pilot == Some(MaryportPilot::OperatingSession);
    if operating_session && rates.is_some() {
        return Err(
            "The Maryport operating timetable uses the built-in motion settings.".to_owned(),
        );
    }
    let signal: Option<SignalConfig> = if matches!(
        pilot,
        Some(MaryportPilot::Signal | MaryportPilot::PointProof)
    ) {
        if rates.is_none() {
            rates = Some(
                serde_json::from_str(include_str!(
                    "../tests/fixtures/maryport-braking-profile.json"
                ))
                .map_err(|error| format!("invalid Maryport braking profile: {error}"))?,
            );
        }
        Some(
            serde_json::from_str(include_str!(
                "../tests/fixtures/maryport-up-liftout-signal.json"
            ))
            .map_err(|error| format!("invalid Maryport signal configuration: {error}"))?,
        )
    } else {
        None
    };
    let mut route_signals: Vec<RouteSignalConfig> = if signalled_timetable {
        serde_json::from_str(include_str!(
            "../tests/fixtures/maryport-timetable-signals.json"
        ))
        .map_err(|error| format!("invalid Maryport timetable signal configuration: {error}"))?
    } else {
        Vec::new()
    };
    let fixture_json = if maryport_r13 {
        if signalled_timetable {
            let signal = route_signals
                .iter_mut()
                .find(|signal| signal.id == "workington-shunt")
                .ok_or("Missing Maryport approach signal")?;
            signal.route = UP_TO_SIDING.to_owned();
            signal.approach_block = "up-east".to_owned();
            signal.protected_block = "xo3-lead".to_owned();
        }
        include_str!("../tests/fixtures/maryport-r13.json")
    } else {
        include_str!("../tests/fixtures/b11.json")
    };
    let mut fixture: ShuntingScenario = serde_json::from_str(fixture_json)
        .map_err(|error| format!("invalid Maryport fixture: {error}"))?;
    let siding_restart_drill = pilot == Some(MaryportPilot::SidingRestart);
    let false_clear_drill = siding_restart_drill || pilot == Some(MaryportPilot::FalseClear);
    let separation_recovery_drill = pilot == Some(MaryportPilot::SeparationRecovery);
    let train_separation_drill =
        separation_recovery_drill || pilot == Some(MaryportPilot::TrainSeparation);
    let wagon_pickup_drill = train_separation_drill || pilot == Some(MaryportPilot::WagonPickup);
    let wagon_set_out =
        wagon_pickup_drill || false_clear_drill || pilot == Some(MaryportPilot::WagonSetOut);
    if maryport_r13 && !(wagon_set_out || operating_session) {
        return Err("Maryport R13 needs a wagon drill or operating timetable.".to_owned());
    }
    if !maryport_r13 && (wagon_set_out || operating_session) {
        let mut blocks = fixture
            .shunting
            .routes
            .iter()
            .find(|route| route.id == TO_SIDING)
            .ok_or("Maryport is missing the goods siding route")?
            .blocks
            .clone();
        blocks.reverse();
        fixture.shunting.routes.push(ShuntingRoute {
            id: SIDING_TO_HEADSHUNT.to_owned(),
            blocks,
        });
    }
    if let Some(rates) = rates {
        let passenger = fixture
            .locomotives
            .iter_mut()
            .find(|train| train.id == PASSENGER)
            .ok_or("Maryport's braking pilot needs a passenger locomotive")?;
        passenger.motion_profile = Some(MotionProfile {
            acceleration_mm_per_tick_squared: rates.acceleration_mm_per_tick_squared,
            braking_mm_per_tick_squared: rates.braking_mm_per_tick_squared,
            approach: BrakingApproach {
                route: PASSENGER_UP.to_owned(),
                detector_block: LIFT_OUT.to_owned(),
                observation_window_mm: DRILL_APPROACH_MM,
            },
        });
    }
    let traction = if let Some(kind) = locomotive_cab {
        Some(kind.profile()?)
    } else {
        driving_physics.map(PhysicsPreset::profile).transpose()?
    };
    if let Some(profile) = traction {
        let passenger = fixture
            .locomotives
            .iter_mut()
            .find(|train| train.id == PASSENGER)
            .ok_or("Maryport's driving physics needs a passenger locomotive")?;
        passenger.traction_profile = Some(profile);
    }
    let brake_test = if plan != Plan::R13 || !(wagon_pickup_drill || operating_session) {
        None
    } else if separation_recovery_drill {
        Some(BrakeTestMode::Retest)
    } else if brake_test_drill {
        Some(BrakeTestMode::Drill)
    } else {
        Some(BrakeTestMode::Automatic)
    };
    let mut scenario = HandoverScenario {
        brake_test,
        schema_version: fixture.schema_version,
        handover: fixture.shunting,
        locomotives: fixture.locomotives,
        roster: [
            RosterEntry {
                locomotive: SHUNTER.to_owned(),
                address: "S3".to_owned(),
            },
            RosterEntry {
                locomotive: PASSENGER.to_owned(),
                address: "S4".to_owned(),
            },
        ]
        .into(),
        events: Vec::new(),
        signal,
        route_signals,
        point_proof: (pilot == Some(MaryportPilot::PointProof)).then(|| PointProofConfig {
            point: XO2_UP.to_owned(),
        }),
        wagon: (wagon_set_out || operating_session).then(|| WagonConfig {
            id: "wagon".to_owned(),
            locomotive: SHUNTER.to_owned(),
            length_mm: 80,
            set_out_block: GOODS_SIDING.to_owned(),
        }),
        separation_recovery: separation_recovery_drill,
    };
    let north_stops = if up_down {
        up_down::configure(&mut scenario)?;
        if platform_loop {
            study_c::configure(&mut scenario, None)?;
            platform_loop::configure(&mut scenario)?;
            if automatic_timetable {
                automatic::configure(&mut scenario, source)?;
            }
        } else if study_c {
            let recording = match source {
                Some(PlanSource::Replay(recording, _)) => Some(recording),
                _ => None,
            };
            study_c::configure(&mut scenario, recording)?;
        }
        None
    } else if maryport_r13 && signalled_timetable {
        Some(north_stops::configure(&scenario)?)
    } else {
        None
    };
    let shunter_length = scenario
        .locomotives
        .iter()
        .find(|train| train.id == SHUNTER)
        .ok_or("Maryport is missing the shunter")?
        .length_mm;
    with_session(&scenario, |session| {
        let initial = session.state();
        run(&mut MaryportLive {
            session,
            scenario: scenario.clone(),
            initial,
            steps: Vec::new(),
            events: Vec::new(),
            run_id,
            status: LiveStatus::Ready,
            activity: "Ready to start the Maryport session.",
            passenger_leg: PassengerLeg::Waiting,
            shunter_to_siding: false,
            wagon_set_out: wagon_set_out.then_some(WagonSetOut::Delivering),
            false_clear_drill,
            siding_restart_drill,
            wagon_pickup_drill,
            train_separation_drill,
            separation_radio: SeparationRadio::default(),
            pickup_radio: PickupRadio::new(shunter_length),
            maryport_r13,
            up_down,
            study_c,
            platform_loop,
            automatic_timetable,
            north_stops,
            separation_recovery_drill,
            engine_driver_demo,
            driving_physics,
            locomotive_cab,
            aws_drill_armed: false,
            physics_stop: None,
            operating_timetable: operating_session.then(|| {
                let mut table = OperatingTimetable::new(
                    engine_driver_demo,
                    locomotive_cab == Some(CabKind::DistributedFreight),
                    maryport_r13,
                    brake_test.is_some(),
                );
                if automatic_timetable {
                    table.use_automatic_calls(automatic::edition(source));
                } else if platform_loop {
                    table.use_platform_loop();
                }
                table
            }),
            operating_inputs: Vec::new(),
            goods_mode: GoodsMode::Booked,
            layout_effects: if automatic_timetable {
                Some(LayoutEffects::automatic(layout_effects))
            } else {
                layout_effects.then(LayoutEffects::default)
            },
            live_language,
            session_recovery,
            cab_contacts: BTreeMap::new(),
            approach_drill_armed: false,
            restart_during_xo3_stop: false,
        })
    })
}

impl MaryportLive<'_, '_> {
    pub fn revision(&self) -> usize {
        self.steps.len()
            + self.goods_mode.orders_without_steps()
            + self.layout_effects.as_ref().map_or(0, |env| env.revision)
    }

    /// The transport can observe new ownership changes without copying the report.
    pub fn handover_history(&self) -> (&HandoverState, &[HandoverStep]) {
        (&self.initial, &self.steps)
    }

    pub fn roster(&self) -> &[RosterEntry] {
        &self.scenario.roster
    }

    pub fn locomotives(&self) -> &[ShuntingLocomotive] {
        &self.scenario.locomotives
    }

    pub fn snapshot(&self) -> LiveSnapshot {
        let state = self.state();
        let withrottle_cabs = if self.engine_driver_demo {
            state
                .leases
                .iter()
                .filter(|(_, lease)| {
                    lease
                        .client
                        .as_deref()
                        .is_some_and(|client| client.starts_with("withrottle-"))
                })
                .map(|(locomotive, _)| locomotive.clone())
                .collect()
        } else {
            Vec::new()
        };
        LiveSnapshot {
            run_id: self.run_id,
            manual_goods: self.goods_desk(),
            north_stops: self.north_stops,
            revision: self.revision(),
            status: self.status,
            xo3_available: self.xo3_available(),
            state: state.clone(),
            activity: self.brake_test_activity().unwrap_or(self.activity),
            braking_pilot: self
                .scenario
                .locomotives
                .iter()
                .any(|train| train.motion_profile.is_some()),
            false_clear_drill: self.false_clear_drill,
            siding_restart_drill: self.siding_restart_drill,
            siding_checkpoint_ready: self.siding_restart_drill
                && !self.state().recovery_required
                && self.checkpoint_block() == Some(GOODS_SIDING)
                && self.train(PASSENGER).speed_mm_per_tick == 0
                && self.state().leases[PASSENGER].requested_speed_mm_per_tick == 0,
            siding_feedback_ready: self.siding_feedback_ready(),
            wagon_pickup_drill: self.wagon_pickup_drill,
            brake_test_drill: self.scenario.brake_test == Some(BrakeTestMode::Drill),
            brake_retest_drill: self.scenario.brake_test == Some(BrakeTestMode::Retest),
            retest_call: self.retest_call(),
            train_separation_drill: self.train_separation_drill,
            separation_call: self.separation_radio.cue().cloned(),
            pickup_call: self.pickup_radio.cue().cloned(),
            maryport_r13: self.maryport_r13,
            up_down: self.up_down,
            study_c: self.study_c,
            platform_loop: self.platform_loop,
            automatic_timetable: self.automatic_timetable,
            separation_recovery_drill: self.separation_recovery_drill,
            signalled_timetable: self.is_signalled_timetable(),
            engine_driver_demo: self.engine_driver_demo,
            withrottle_cabs,
            driving_physics: self.driving_physics,
            cab_locomotive: (self.driving_physics.is_some() || self.locomotive_cab.is_some())
                .then_some(PASSENGER),
            locomotive_cab: self.locomotive_cab_snapshot(),
            physics_stop: self.physics_stop.as_ref().map(|stop| stop.observation),
            operating_session: self.operating_timetable_snapshot(),
            layout_effects: self
                .layout_effects
                .as_ref()
                .map(|environment| environment.snapshot(state.railway.tick)),
            live_language: self.live_language,
            session_recovery: self.session_recovery_snapshot(),
        }
    }

    pub fn report(&self) -> HandoverReport {
        HandoverReport {
            scenario: HandoverScenario {
                events: self.events.clone(),
                ..self.scenario.clone()
            },
            initial: self.initial.clone(),
            steps: self.steps.clone(),
        }
    }

    pub fn operating_session_report(&self) -> Option<OperatingSessionReport> {
        let timetable = self.operating_timetable_snapshot()?;
        let handover = self.report();
        let xo3_observation =
            if self.automatic_timetable && automatic::has_service_motion(&self.scenario) {
                automatic::xo3_observation::observe(&handover, &timetable)
            } else {
                None
            };
        Some(OperatingSessionReport {
            maryport_r13: self.maryport_r13,
            up_down: self.up_down,
            study_c: self.study_c,
            platform_loop: self.platform_loop,
            automatic_timetable: self.automatic_timetable,
            inputs: self.operating_inputs.clone(),
            handover,
            xo3_observation,
            operating_session: timetable,
            engine_driver_demo: self.engine_driver_demo,
            driving_physics: self.driving_physics,
            locomotive_cab: self.locomotive_cab,
            physics_stop: self.physics_stop.as_ref().map(|stop| stop.observation),
            layout_effects: self
                .layout_effects
                .as_ref()
                .map(|environment| environment.report(self.state().railway.tick)),
            live_language: self.live_language,
            session_recovery: self.session_recovery,
        })
    }

    pub fn checkpoint_revision(&self) -> Option<(u64, usize)> {
        self.checkpoint_block()?;
        Some((self.run_id, self.steps.len()))
    }

    fn checkpoint_block(&self) -> Option<&'static str> {
        if self.status != LiveStatus::Running {
            return None;
        }
        self.checkpoint_block_for(self.state())
    }

    fn checkpoint_block_for(&self, state: &HandoverState) -> Option<&'static str> {
        let train = |id: &str| {
            state
                .railway
                .locomotives
                .iter()
                .find(|train| train.id == id)
        };
        let passenger = train(PASSENGER)?;
        if self.scenario.brake_test == Some(BrakeTestMode::Retest) {
            // Save every pending attempt, including failures and interrupted
            // retries. Only a matching cab acknowledgement consumes the hold.
            let test = state.brake_test.as_ref()?;
            let proof = state.separation_recovery.as_ref()?;
            return (test.retest
                && !test.withdrawn
                && test.locomotive == SHUNTER
                && proof.recoupled
                && train(SHUNTER)?.active_route.as_deref() == Some(SIDING_TO_HEADSHUNT))
            .then_some(GOODS_SIDING);
        }
        if self.siding_restart_drill {
            return (Self::arrived_at(train(SHUNTER)?, HEADSHUNT)
                && matches!(
                    passenger.active_route.as_deref(),
                    Some(PASSENGER_UP | PASSENGER_DOWN)
                )
                && state.siding_detector.as_ref().is_some_and(|sample| {
                    sample.block == GOODS_SIDING
                        && (sample.disagreement || state.siding_recovery.is_some())
                }))
            .then_some(GOODS_SIDING);
        }
        (state
            .detector_hold
            .as_ref()
            .is_some_and(|hold| hold.block == LIFT_OUT)
            && passenger.block == "up-east"
            && passenger.facing == BlockEnd::A
            && (1..=DRILL_APPROACH_MM).contains(&passenger.position_mm)
            && passenger.active_route.as_deref() == Some(PASSENGER_UP)
            && state
                .railway
                .locks
                .get(LIFT_OUT_RESOURCE)
                .is_some_and(|lock| lock.locomotive == PASSENGER))
        .then_some(LIFT_OUT)
    }

    pub fn restore_checkpoint(&mut self, recording: HandoverReport) -> Result<(), String> {
        if self.status != LiveStatus::Ready
            || !self.steps.is_empty()
            || self.operating_timetable.is_some()
        {
            return Err("Detector checkpoints require a fresh Maryport drill.".to_owned());
        }
        let HandoverReport {
            mut scenario,
            initial,
            steps,
        } = recording;
        let events = std::mem::take(&mut scenario.events);
        if scenario != self.scenario || initial != self.initial || events.len() != steps.len() {
            return Err("recording does not match the Maryport scenario".to_owned());
        }
        // Validate the entire journal and its restart hold before touching the live session.
        let block = with_session(&scenario, |trial| {
            for (event, expected) in events.iter().zip(steps) {
                if trial.apply(event) != expected {
                    return Err(format!("recording diverges at event {}", expected.sequence));
                }
            }
            let block = self.checkpoint_block_for(&trial.state()).ok_or_else(|| {
                "recording does not contain the configured Maryport checkpoint".to_owned()
            })?;
            let restart = trial.apply(&HandoverEvent::RestartRecovery {
                block: block.to_owned(),
            });
            if restart.outcome != Some(Outcome::Applied) {
                return Err("restart could not protect the saved authority".to_owned());
            }
            Ok(block)
        })?;
        for event in events {
            self.record(event);
        }
        self.status = LiveStatus::Running;
        // An arrived passenger no longer has an active route. Recover the last
        // granted leg, including a completed return to the platform.
        for decision in self.steps.iter().flat_map(|step| &step.route_decisions) {
            if decision.result != ShuntingResult::Granted {
                continue;
            }
            match (decision.locomotive.as_str(), decision.route.as_deref()) {
                (PASSENGER, Some(PASSENGER_UP)) => self.passenger_leg = PassengerLeg::ViaUp,
                (PASSENGER, Some(PASSENGER_DOWN)) => self.passenger_leg = PassengerLeg::ViaDown,
                (SHUNTER, Some(TO_SIDING | UP_TO_SIDING)) => self.shunter_to_siding = true,
                _ => {}
            }
        }
        if block == GOODS_SIDING {
            self.wagon_set_out = Some(if self.separation_recovery_drill {
                WagonSetOut::SeparationHeld
            } else {
                WagonSetOut::AwaitingSidingFeedback
            });
        }
        let restart = self.record(HandoverEvent::RestartRecovery {
            block: block.to_owned(),
        });
        if restart.outcome != Some(Outcome::Applied) {
            return Err("restart could not protect the saved authority".to_owned());
        }
        self.activity = "Recovery required. Route locks retained and cab leases revoked.";
        Ok(())
    }

    pub fn command(&mut self, request: CabRequest, now: Instant) -> Result<Outcome, String> {
        self.command_for(self.cab_locomotive(), request, now)
    }

    /// Apply an explicitly addressed browser command on a signalled timetable.
    pub fn operator_command(
        &mut self,
        locomotive: &str,
        request: CabRequest,
        now: Instant,
    ) -> Result<Outcome, String> {
        if !self.is_signalled_timetable() {
            return Ok(Outcome::NoAuthority);
        }
        let target = match locomotive {
            SHUNTER => SHUNTER,
            PASSENGER => PASSENGER,
            _ => return Ok(Outcome::NoAuthority),
        };
        self.command_for(target, request, now)
    }

    fn check_cab_identity(&self, request: &CabRequest) -> Result<(), String> {
        let (run_id, client) = request.context();
        if run_id != self.run_id {
            return Err("This session has changed. Reload the cab state.".to_owned());
        }
        if !valid_cab_client(client) {
            return Err("Invalid cab identifier.".to_owned());
        }
        Ok(())
    }

    /// A valid stop in Ready cancels earlier starts without latching a running session.
    pub fn stop_in_ready(&self, request: &CabRequest) -> bool {
        self.status == LiveStatus::Ready
            && matches!(request, CabRequest::EmergencyStop { .. })
            && self.check_cab_identity(request).is_ok()
    }

    fn command_for(
        &mut self,
        locomotive: &'static str,
        request: CabRequest,
        now: Instant,
    ) -> Result<Outcome, String> {
        self.check_cab_identity(&request)?;
        if self.automatic_timetable && !automatic::valid_command(&request) {
            return Ok(Outcome::NoAuthority);
        }

        match request {
            CabRequest::ManualGoods { operation, .. } => {
                if locomotive != SHUNTER {
                    return Ok(Outcome::NoAuthority);
                }
                self.poll_cab_timeouts(now);
                return Ok(self.goods_order(operation));
            }
            CabRequest::Start { .. } => return self.start(false),
            CabRequest::StartXo3Drill { .. } => return Ok(self.start_xo3_drill()),
            CabRequest::SetWeather { weather, .. } => return Ok(self.set_weather(weather)),
            CabRequest::SetSeason { season, .. } => return self.set_season(season),
            CabRequest::SetOperatingDate { date, .. } => {
                return self.clock_input(OperatingSessionInput::SetOperatingDate { date });
            }
            CabRequest::SetLayoutTime { minute_of_day, .. } => {
                return self.clock_input(OperatingSessionInput::SetLayoutTime { minute_of_day });
            }
            CabRequest::SetClockHeld { held, .. } => {
                return self.clock_input(OperatingSessionInput::SetClockHeld { held });
            }
            CabRequest::LanguageCommand { .. } => return Ok(Outcome::NoAuthority),
            CabRequest::StartAwsDrill { .. } => return self.start_aws_drill(),
            CabRequest::StartDrill { .. } if self.is_signalled_timetable() => {
                return self.start(true);
            }
            CabRequest::StartDrill { .. } if self.operating_timetable.is_some() => {
                return Ok(Outcome::NoAuthority);
            }
            CabRequest::StartDrill { .. } => return self.start(true),
            CabRequest::Reset { .. } if self.status == LiveStatus::Complete => {
                return Ok(Outcome::Applied);
            }
            CabRequest::Reset { .. } => {
                return Err("Complete the current session first.".to_owned());
            }
            _ if self.status != LiveStatus::Running => {
                return Err("The Maryport session is not running.".to_owned());
            }
            _ => {}
        }
        self.poll_cab_timeouts(now);
        match request {
            CabRequest::SampleBrakeTest {
                test_id,
                sample_id,
                feedback,
                ..
            } => {
                return Ok(self.brake_test_input(
                    locomotive,
                    HandoverEvent::SampleBrakeTest {
                        test_id,
                        sample_id,
                        feedback,
                    },
                ));
            }
            CabRequest::RetryBrakeTest { test_id, .. } => {
                return Ok(
                    self.brake_test_input(locomotive, HandoverEvent::RetryBrakeTest { test_id })
                );
            }
            // Like Reset, the HTTP owner replaces this live instance. It
            // must reopen the saved journal before replying to the cab.
            CabRequest::RestartXo3 { .. } => {
                let state = self.state();
                let offline = state.xo3.as_ref().is_some_and(|pair| {
                    pair.phase == Xo3Phase::Held && pair.standstill_verified && !pair.yard.online
                });
                let allowed = self.session_recovery
                    && offline
                    && !state.recovery_required
                    && state.emergency_stop.is_none();
                return Ok(if allowed {
                    Outcome::Applied
                } else {
                    Outcome::NoAuthority
                });
            }
            CabRequest::TestStaleXo3Feedback { .. } => {
                return Ok(self.xo3_command(HandoverEvent::TestStaleXo3Feedback {}));
            }
            CabRequest::RestoreXo3Feedback { .. } => {
                return Ok(self.xo3_command(HandoverEvent::RestoreXo3Feedback {}));
            }
            CabRequest::ReconnectXo3Jammed { .. } => {
                return Ok(self.xo3_command(HandoverEvent::ReconnectXo3Jammed {}));
            }
            CabRequest::ReconnectXo3Conflict { .. } => {
                return Ok(self.xo3_command(HandoverEvent::ReconnectXo3Conflict {}));
            }
            CabRequest::CorrectXo3Contacts { epoch, .. } => {
                return Ok(self.xo3_command(HandoverEvent::CorrectXo3Contacts { epoch }));
            }
            CabRequest::ClearXo3Jam { epoch, .. } => {
                return Ok(self.xo3_command(HandoverEvent::ClearXo3Jam { epoch }));
            }
            CabRequest::AcknowledgeXo3WithLoss {
                epoch, sample_tick, ..
            } => {
                let event = HandoverEvent::AcknowledgeXo3WithLoss { epoch, sample_tick };
                return Ok(self.xo3_command(event));
            }
            CabRequest::AcknowledgeXo3WithRestart {
                epoch, sample_tick, ..
            } => {
                if !self.session_recovery || self.state().recovery_required {
                    return Ok(Outcome::NoAuthority);
                }
                // The journal records the loss and the actual restart. Replaying
                // it must never schedule another interruption of the new owner.
                let event = HandoverEvent::AcknowledgeXo3WithLoss { epoch, sample_tick };
                let outcome = self.xo3_command(event);
                if outcome == Outcome::Applied {
                    self.restart_during_xo3_stop = true;
                }
                return Ok(outcome);
            }
            CabRequest::AcknowledgeXo3 {
                epoch, sample_tick, ..
            } => {
                return Ok(self.xo3_command(HandoverEvent::AcknowledgeXo3 { epoch, sample_tick }));
            }
            CabRequest::InjectSessionFault { fault, .. } => {
                return Ok(self.inject_session_fault(fault));
            }
            CabRequest::SampleSessionRecovery {
                hold_id, sample_id, ..
            } => {
                return Ok(self.sample_operating_session(hold_id, sample_id));
            }
            CabRequest::AcknowledgeSessionRecovery { hold_id, .. } => {
                return Ok(self.acknowledge_operating_session(hold_id));
            }
            _ => {}
        }
        if self.is_signalled_timetable() {
            match request {
                CabRequest::RestoreSignalProof { .. } => {
                    return Ok(self.timetable_proof_action(false));
                }
                CabRequest::AcknowledgeSignalProof { .. } => {
                    return Ok(self.timetable_proof_action(true));
                }
                _ => {}
            }
        }
        if matches!(
            request,
            CabRequest::RestoreSignalProof { .. } | CabRequest::AcknowledgeSignalProof { .. }
        ) {
            return Ok(Outcome::NoAuthority);
        }
        if matches!(request, CabRequest::Sand { .. })
            && (locomotive != PASSENGER || self.driving_physics.is_none())
        {
            return Ok(Outcome::NoAuthority);
        }
        let advanced_desk = locomotive == PASSENGER && self.locomotive_cab.is_some();
        let locomotive_cab_command = matches!(
            request,
            CabRequest::CabDrive { .. }
                | CabRequest::CabReverser { .. }
                | CabRequest::CabHorn { .. }
                | CabRequest::CabAwsAcknowledge { .. }
        );
        if (locomotive_cab_command && !advanced_desk)
            || (advanced_desk
                && matches!(
                    request,
                    CabRequest::Speed {
                        speed_step: 1..,
                        ..
                    }
                ))
        {
            return Ok(Outcome::NoAuthority);
        }
        if self.operating_timetable.is_some()
            && !locomotive_cab_command
            && !matches!(
                request,
                CabRequest::Acquire { .. }
                    | CabRequest::Speed { .. }
                    | CabRequest::Sand { .. }
                    | CabRequest::Release { .. }
                    | CabRequest::Heartbeat { .. }
                    | CabRequest::EmergencyStop { .. }
                    | CabRequest::ResetEmergencyStop { .. }
            )
        {
            return Ok(Outcome::NoAuthority);
        }
        match request {
            CabRequest::RestoreSidingFeedback { .. } => return Ok(self.restore_siding_feedback()),
            CabRequest::TestStaleSidingFeedback { .. } => {
                return Ok(self.test_stale_siding_feedback());
            }
            CabRequest::AcknowledgeSidingRecovery { .. } => {
                return Ok(self.acknowledge_siding_recovery());
            }
            CabRequest::AcknowledgeSeparationRecovery { .. } => {
                return Ok(self.acknowledge_separation_recovery(None));
            }
            CabRequest::AcknowledgeBrakeRetest { test_id, .. } => {
                return Ok(self.acknowledge_separation_recovery(Some(test_id)));
            }
            _ => {}
        }

        let protective_action = match request {
            CabRequest::ConfirmSeparationContact { .. } => Some((
                HandoverEvent::ConfirmSeparationContact {
                    locomotive: SHUNTER.to_owned(),
                },
                "Coupler contact verified at standstill.",
            )),
            CabRequest::RecoupleSeparatedWagon { .. } => Some((
                HandoverEvent::RecoupleSeparatedWagon {
                    locomotive: SHUNTER.to_owned(),
                },
                if self.scenario.brake_test == Some(BrakeTestMode::Retest) {
                    "Wagon recoupled under lock. Brake retest required."
                } else {
                    "Wagon recoupled under lock. Withdrawal awaits cab acknowledgement."
                },
            )),
            CabRequest::RestoreFeedback { .. } => Some((
                HandoverEvent::DetectorFresh {
                    block: LIFT_OUT.to_owned(),
                },
                "Up lift-out feedback is fresh. Acknowledge recovery to release the hold.",
            )),
            CabRequest::AcknowledgeDetector { .. } => Some((
                HandoverEvent::AcknowledgeDetector {
                    block: LIFT_OUT.to_owned(),
                },
                if self.state().emergency_stop.is_some() {
                    "Up lift-out recovery acknowledged. Emergency stop remains active."
                } else {
                    "Up lift-out recovery acknowledged. Passenger movement authorised."
                },
            )),
            CabRequest::RestorePointFeedback { .. } => Some((
                HandoverEvent::RestorePointFeedback {
                    point: XO2_UP.to_owned(),
                },
                "XO2 Up now reports the commanded position. Cab acknowledgement required.",
            )),
            CabRequest::AcknowledgePointProof { .. } => Some((
                HandoverEvent::AcknowledgePointProof {
                    point: XO2_UP.to_owned(),
                },
                "XO2 Up point recovery acknowledged.",
            )),
            CabRequest::EmergencyStop { .. } => Some((
                HandoverEvent::EmergencyStop {},
                if self.state().emergency_stop == Some(EmergencyStopState::StandstillVerified) {
                    "All trains at standstill. Emergency stop awaits cab reset."
                } else {
                    "Emergency stop active. Stop requested for all trains."
                },
            )),
            CabRequest::ResetEmergencyStop { stop_id, .. } => Some((
                HandoverEvent::ResetEmergencyStop { stop_id },
                if self.state().detector_hold.is_some() {
                    "Emergency stop reset. Up lift-out recovery still required."
                } else {
                    "Emergency stop reset."
                },
            )),
            _ => None,
        };
        if let Some((event, activity)) = protective_action {
            let outcome = self
                .record_control(event)
                .outcome
                .expect("protective action has an outcome");
            if outcome == Outcome::Applied {
                self.activity = activity;
            }
            return Ok(outcome);
        }

        let (event, success, activity) = match request {
            CabRequest::Acquire { client, .. } => {
                if self.state().leases.iter().any(|(other, lease)| {
                    other != locomotive
                        && lease.owner == Owner::Manual
                        && lease.client.as_deref() == Some(client.as_str())
                }) {
                    return Ok(Outcome::NoAuthority);
                }
                if self.state().emergency_stop.is_none()
                    && self.state().leases[locomotive].owner == Owner::Automation
                    && self.train(locomotive).speed_mm_per_tick == 0
                    && !self.can_take_goods(locomotive)
                {
                    return Ok(Outcome::NoAuthority);
                }
                (
                    HandoverEvent::Acquire {
                        locomotive: locomotive.to_owned(),
                        client,
                    },
                    Outcome::Acquired,
                    if advanced_desk {
                        "Locomotive desk has the train under its existing route authority."
                    } else if locomotive == PASSENGER {
                        "Browser cab has the passenger train under its existing route authority."
                    } else {
                        "Browser cab has the shunter. Its route authority is unchanged."
                    },
                )
            }
            CabRequest::Speed {
                client,
                epoch,
                speed_step,
                ..
            } => (
                HandoverEvent::ManualSpeed {
                    locomotive: locomotive.to_owned(),
                    client,
                    epoch,
                    speed_step,
                },
                Outcome::Applied,
                if advanced_desk {
                    "Locomotive desk requested a stop."
                } else if locomotive == PASSENGER {
                    "Passenger speed request accepted."
                } else {
                    "Shunter speed request accepted."
                },
            ),
            CabRequest::CabDrive {
                client,
                epoch,
                drive,
                ..
            } => (
                HandoverEvent::CabDrive {
                    locomotive: locomotive.to_owned(),
                    client,
                    epoch,
                    drive,
                },
                Outcome::Applied,
                "Cab controls applied.",
            ),
            CabRequest::CabReverser {
                client,
                epoch,
                reverser,
                ..
            } => (
                HandoverEvent::CabReverser {
                    locomotive: locomotive.to_owned(),
                    client,
                    epoch,
                    reverser,
                },
                Outcome::Applied,
                "Cab reverser selected.",
            ),
            CabRequest::CabHorn { client, epoch, .. } => (
                HandoverEvent::CabHorn {
                    locomotive: locomotive.to_owned(),
                    client,
                    epoch,
                },
                Outcome::Applied,
                "Cab horn sounded.",
            ),
            CabRequest::CabAwsAcknowledge { client, epoch, .. } => (
                HandoverEvent::CabAwsAcknowledge {
                    locomotive: locomotive.to_owned(),
                    client,
                    epoch,
                },
                Outcome::Applied,
                "AWS acknowledged. Observe the movement authority.",
            ),
            CabRequest::Sand {
                client,
                epoch,
                enabled,
                ..
            } => (
                HandoverEvent::ManualSand {
                    locomotive: locomotive.to_owned(),
                    client,
                    epoch,
                    enabled,
                },
                Outcome::Applied,
                if enabled {
                    "Sanding applied."
                } else {
                    "Sanding released."
                },
            ),
            CabRequest::Release { client, epoch, .. } => (
                HandoverEvent::Release {
                    locomotive: locomotive.to_owned(),
                    client,
                    epoch,
                },
                Outcome::Released,
                if self.goods_mode.manual_throttle(locomotive) {
                    "Cab released at standstill. Goods operation remains manual."
                } else if advanced_desk {
                    "Train returned to automation under its existing route authority."
                } else if locomotive == PASSENGER {
                    "Passenger returned to automation with its existing route authority."
                } else {
                    "Shunter returned to automation with its existing route authority."
                },
            ),
            CabRequest::Heartbeat { client, epoch, .. } => {
                let lease = &self.state().leases[locomotive];
                if lease.owner == Owner::Manual
                    && lease.epoch == epoch
                    && lease.client.as_deref() == Some(client.as_str())
                {
                    self.note_cab_contact(locomotive, now);
                    return Ok(Outcome::Applied);
                }
                return Ok(Outcome::StaleLease);
            }
            _ => unreachable!("session and protective commands handled before cab commands"),
        };
        if let Some(refusal) = self.goods_control_refusal(&event) {
            return Ok(refusal);
        }
        let speed_request = matches!(event, HandoverEvent::ManualSpeed { .. });
        let outcome = self
            .record_control(event)
            .outcome
            .expect("cab action has an outcome");
        if outcome == success {
            self.activity = activity;
            if outcome == Outcome::Released {
                self.cab_contacts.remove(locomotive);
            } else {
                self.note_cab_contact(locomotive, now);
            }
        } else if self.is_signalled_timetable() && speed_request && outcome == Outcome::InvalidSpeed
        {
            self.activity = "Cab demand above the protected approach limit. Speed request refused.";
        }
        Ok(outcome)
    }

    pub fn tick(&mut self, now: Instant) {
        if self.status != LiveStatus::Running {
            return;
        }
        self.poll_cab_timeouts(now);
        self.tick_session();
    }

    fn tick_session(&mut self) {
        if self.waiting_for_brake_feedback() || self.xo3_waiting_for_cab() {
            return;
        }
        let recovering = self.state().recovery_required;
        let emergency_stop = self.state().emergency_stop;
        let operating_session = self.operating_timetable.is_some();
        let recovery_tick = self.session_recovery_needs_tick();
        if self.state().session_recovery.is_some()
            && !recovery_tick
            && emergency_stop != Some(EmergencyStopState::Stopping)
        {
            return;
        }
        if operating_session {
            if emergency_stop == Some(EmergencyStopState::StandstillVerified) {
                return;
            }
            self.operating_inputs.push(OperatingSessionInput::Tick);
        }
        if !recovering && emergency_stop.is_none() {
            self.resume_automation();
        }
        let state = self.state();
        let previous_aws = state.cab_controls.get(PASSENGER).map(|cab| cab.aws);
        let point_needs_sample = state
            .point_proof
            .as_ref()
            .is_some_and(|proof| proof.status == PointProofStatus::Proved && proof.holds_movement);
        let signal_needs_sample = !recovering
            && emergency_stop.is_none()
            && state.detector_hold.is_none()
            && state.signal.as_ref().is_some_and(|signal| {
                signal.holds_movement && (signal.clear_sample_tick.is_none() || point_needs_sample)
            });
        let verify_siding_standstill = state
            .siding_recovery
            .as_ref()
            .is_some_and(|recovery| !recovery.standstill_verified);
        if emergency_stop == Some(EmergencyStopState::Stopping)
            || signal_needs_sample
            || verify_siding_standstill
            || (recovering
                && state
                    .separation_recovery
                    .as_ref()
                    .is_some_and(|proof| !proof.standstill_verified))
            || (!recovering && emergency_stop.is_none() && self.automatic_brake_test_pending())
            || recovery_tick
            || (operating_session && !recovering && emergency_stop.is_none())
            || state.railway.locomotives.iter().any(|train| {
                train.speed_mm_per_tick != 0
                    || state.leases[&train.id].requested_speed_mm_per_tick != 0
            })
        {
            let first_sample = state
                .session_recovery
                .as_ref()
                .is_some_and(|hold| hold.started_tick == state.railway.tick);
            let yard_online = state.xo3.as_ref().is_some_and(|pair| pair.yard.online);
            let first_fault_sample = !recovering
                && state.xo3.as_ref().is_some_and(|pair| {
                    pair.yard.has_fault() && pair.yard.online && pair.yard.sample_tick.is_none()
                });
            self.record(HandoverEvent::Tick {});
            let offline = self.xo3_phase() == Some(Xo3Phase::Held);
            if first_fault_sample || (offline && (yard_online || first_sample)) {
                // Exercise the actual conflicting Up route under the retained
                // reservation without dispatching the passenger early.
                let route = self.departure_route(PASSENGER_UP);
                self.record(HandoverEvent::ReserveRoutes {
                    requests: vec![request(PASSENGER, route)],
                });
            }
        }
        if !recovering {
            self.trigger_approach_drill();
            if emergency_stop.is_none() {
                self.observe_aws_drill(previous_aws);
            }
        }
        if emergency_stop == Some(EmergencyStopState::Stopping)
            && self.state().emergency_stop == Some(EmergencyStopState::StandstillVerified)
        {
            self.activity = "All trains at standstill. Emergency stop awaits cab reset.";
        }
        if !recovering && emergency_stop.is_none() {
            if self.goods_mode != GoodsMode::Manual {
                self.sample_virtual_brakes();
            }
            if operating_session {
                self.advance_operating_timetable();
            } else {
                self.advance_operations();
            }
        }
    }

    fn start(&mut self, approach_drill_armed: bool) -> Result<Outcome, String> {
        if self.status != LiveStatus::Ready {
            return Err("The Maryport session has already started.".to_owned());
        }
        if self.operating_timetable.is_some() {
            let signalled_drill = self.is_signalled_timetable() && approach_drill_armed;
            self.start_operating(if signalled_drill {
                OperatingSessionInput::StartSignalDrill
            } else {
                OperatingSessionInput::Start
            });
            return Ok(Outcome::Applied);
        }
        let opening = if self.maryport_r13 {
            self.record(HandoverEvent::Reverse {
                locomotive: SHUNTER.to_owned(),
            });
            UP_TO_SIDING
        } else {
            TO_HEADSHUNT
        };
        let step = self.record(HandoverEvent::ReserveRoutes {
            requests: vec![request(SHUNTER, opening), request(PASSENGER, PASSENGER_UP)],
        });
        if step.route_decisions[0].result != ShuntingResult::Granted
            || step.route_decisions[1].result != ShuntingResult::RouteConflict
        {
            return Err("The Maryport opening routes were not reconciled.".to_owned());
        }
        self.status = LiveStatus::Running;
        self.approach_drill_armed = approach_drill_armed && self.wagon_set_out.is_none();
        self.shunter_to_siding = self.maryport_r13;
        self.activity = if self.maryport_r13 {
            "Shunter propelling into the goods siding via XO3. Passenger waiting for the Up main."
        } else {
            "Shunter headed for the headshunt. Passenger waiting for XO1."
        };
        Ok(Outcome::Applied)
    }

    fn note_cab_contact(&mut self, locomotive: &'static str, at: Instant) {
        let lease = &self.state().leases[locomotive];
        let contact = CabContact {
            client: lease.client.clone().expect("current browser cab lease"),
            epoch: lease.epoch,
            at,
        };
        self.cab_contacts.insert(locomotive, contact);
    }

    /// Expire silent browser cabs without advancing the simulation clock.
    /// Returns true when a disconnect was recorded and needs checkpointing.
    pub fn poll_cab_timeouts(&mut self, now: Instant) -> bool {
        if self.status != LiveStatus::Running || self.cab_contacts.is_empty() {
            return false;
        }
        let mut disconnected = false;
        for locomotive in [SHUNTER, PASSENGER] {
            if !self.cab_contacts.get(locomotive).is_some_and(|contact| {
                now.checked_duration_since(contact.at)
                    .is_some_and(|elapsed| elapsed >= CAB_TIMEOUT)
            }) {
                continue;
            }
            let contact = self.cab_contacts.remove(locomotive).expect("expired cab");
            let lease = &self.state().leases[locomotive];
            if lease.owner != Owner::Manual
                || lease.epoch != contact.epoch
                || lease.client.as_deref() != Some(contact.client.as_str())
            {
                continue;
            }
            self.record_control(HandoverEvent::Disconnect {
                client: contact.client,
            });
            disconnected = true;
            if self.state().session_recovery.is_some() {
                break;
            }
            self.activity = if locomotive == PASSENGER && self.locomotive_cab.is_some() {
                "Cab connection expired. Train stop requested."
            } else if locomotive == PASSENGER {
                "Cab connection expired. Passenger stop requested."
            } else {
                "Cab connection expired. Shunter stop requested."
            };
        }
        disconnected
    }

    fn start_operating(&mut self, input: OperatingSessionInput) {
        self.approach_drill_armed = input == OperatingSessionInput::StartSignalDrill;
        self.operating_inputs.push(input);
        self.status = LiveStatus::Running;
        self.activity = if self.locomotive_cab == Some(CabKind::DistributedFreight) {
            "Running the Maryport freight and goods timetable."
        } else {
            "Running the Maryport passenger and goods timetable."
        };
        self.advance_operating_timetable();
    }

    fn set_weather(&mut self, weather: LayoutWeather) -> Outcome {
        let Some(environment) = &mut self.layout_effects else {
            return Outcome::NoAuthority;
        };
        if environment.set_weather(weather) {
            self.operating_inputs
                .push(OperatingSessionInput::SetWeather { weather });
        }
        Outcome::Applied
    }

    pub fn cab_locomotive(&self) -> &'static str {
        if self.driving_physics.is_some() || self.locomotive_cab.is_some() {
            PASSENGER
        } else {
            SHUNTER
        }
    }

    fn resume_automation(&mut self) {
        let down = self.automatic_timetable.then_some(automatic::DOWN);
        for id in [SHUNTER, PASSENGER].into_iter().chain(down) {
            if self.goods_mode.manual_throttle(id) {
                continue;
            }
            if id == PASSENGER
                && self.siding_restart_drill
                && self.wagon_set_out == Some(WagonSetOut::AwaitingSidingFeedback)
            {
                continue;
            }
            let state = self.state();
            let lease = &state.leases[id];
            let detector_blocks_movement = state.detector_hold.is_some()
                && state
                    .railway
                    .locks
                    .get(LIFT_OUT_RESOURCE)
                    .is_some_and(|lock| lock.locomotive == id);
            let signal_blocks_movement = state
                .signal
                .as_ref()
                .is_some_and(|signal| signal.locomotive == id && signal.holds_movement);
            let point_blocks_movement = state.point_proof.as_ref().is_some_and(|point| {
                point.holds_movement
                    && state
                        .railway
                        .locks
                        .get(&format!("point:{}", point.point))
                        .is_some_and(|lock| lock.locomotive == id)
            });
            let cab_handback_needs_timetable_demand = id == PASSENGER
                && self.locomotive_cab.is_some()
                && lease
                    .speed_limit_mm_per_tick
                    .is_some_and(|limit| lease.requested_speed_mm_per_tick < limit);
            if lease.owner == Owner::Automation
                && (lease.requested_speed_mm_per_tick == 0 || cab_handback_needs_timetable_demand)
                && (!(self.wagon_pickup_drill || self.operating_timetable.is_some())
                    || lease.speed_limit_mm_per_tick != Some(0))
                && self.train(id).active_route.is_some()
                && !detector_blocks_movement
                && !signal_blocks_movement
                && !point_blocks_movement
            {
                let cruise = self
                    .scenario
                    .locomotives
                    .iter()
                    .find(|train| train.id == id)
                    .expect("validated Maryport locomotive")
                    .cruise_speed_mm_per_tick;
                let requested = lease
                    .speed_limit_mm_per_tick
                    .map_or(cruise, |limit| cruise.min(limit));
                self.record(HandoverEvent::AutoSpeed {
                    locomotive: id.to_owned(),
                    epoch: lease.epoch,
                    speed_mm_per_tick: requested,
                });
            }
        }
    }

    fn trigger_approach_drill(&mut self) {
        let train = self.train(PASSENGER);
        if self.approach_drill_armed
            && train.active_route.as_deref() == Some(PASSENGER_UP)
            && train.block == "up-east"
            && train.facing == BlockEnd::A
            && train.position_mm <= DRILL_APPROACH_MM
        {
            self.approach_drill_armed = false;
            let (failure, activity) = if self.is_signalled_timetable() {
                (
                    HandoverEvent::RouteSignalFeedbackLost {
                        signal: TIMETABLE_DRILL_SIGNAL.to_owned(),
                    },
                    if self.locomotive_cab.is_some() {
                        "Up lift-out signal at danger. Train braking under the retained route."
                    } else {
                        "Up lift-out signal at danger. Passenger braking under the retained route."
                    },
                )
            } else if self.scenario.point_proof.is_some() {
                (
                    HandoverEvent::PointFeedbackFailed {
                        point: XO2_UP.to_owned(),
                    },
                    "XO2 Up feedback disagrees. Passenger stop requested under the retained route.",
                )
            } else {
                (
                    HandoverEvent::DetectorLost {
                        block: LIFT_OUT.to_owned(),
                    },
                    "Up lift-out detector unknown. Passenger stop requested; route locks retained.",
                )
            };
            let loss = self.record(failure);
            debug_assert_eq!(loss.outcome, Some(Outcome::Applied));
            self.activity = activity;
        }
    }

    fn xo3_available(&self) -> bool {
        self.status == LiveStatus::Ready
            && !self.automatic_timetable
            && self.maryport_r13
            && self.is_signalled_timetable()
            && !self.engine_driver_demo
            && self.driving_physics.is_none()
            && self.locomotive_cab.is_none()
            && self.scenario.brake_test == Some(BrakeTestMode::Automatic)
            && !self.live_language
    }

    fn start_xo3_drill(&mut self) -> Outcome {
        if !self.xo3_available() {
            return Outcome::NoAuthority;
        }
        let step = self.record(HandoverEvent::StartXo3Drill {});
        if step.outcome != Some(Outcome::Applied) {
            return Outcome::NoAuthority;
        }
        self.start_operating(OperatingSessionInput::StartXo3Drill);
        Outcome::Applied
    }

    fn xo3_phase(&self) -> Option<Xo3Phase> {
        self.state().xo3.as_ref().map(|nodes| nodes.phase)
    }

    /// The local controller can interrupt only the selected moving approach.
    pub fn xo3_braking_restart_pending(&self) -> bool {
        let nodes = self.state().xo3.as_ref();
        self.restart_during_xo3_stop
            && nodes.is_some_and(|pair| pair.held_after_loss())
            && self.train(SHUNTER).speed_mm_per_tick > 0
    }

    fn xo3_waiting_for_cab(&self) -> bool {
        let state = self.state();
        state.emergency_stop != Some(EmergencyStopState::Stopping)
            && state.xo3.as_ref().is_some_and(|nodes| {
                let held = matches!(
                    nodes.phase,
                    Xo3Phase::Held | Xo3Phase::AwaitingAcknowledgement
                );
                let fault = nodes.observed_fault(state.railway.tick).is_some();
                nodes.standstill_verified && (held || fault)
            })
    }

    fn xo3_command(&mut self, event: HandoverEvent) -> Outcome {
        if self.state().xo3.is_none() {
            return Outcome::NoAuthority;
        }
        let outcome = self
            .record_control(event)
            .outcome
            .expect("XO3 controls return an outcome");
        if outcome == Outcome::Applied && self.xo3_phase() == Some(Xo3Phase::Released) {
            self.activity = "XO3 acknowledged. Shunter may proceed under the retained route.";
        }
        outcome
    }

    fn is_signalled_timetable(&self) -> bool {
        !self.scenario.route_signals.is_empty()
    }

    fn timetable_proof_action(&mut self, acknowledge: bool) -> Outcome {
        if self.status != LiveStatus::Running {
            return Outcome::NoAuthority;
        }
        let (input, event, activity) = if acknowledge {
            (
                OperatingSessionInput::AcknowledgeSignalProof,
                HandoverEvent::AcknowledgeRouteSignal {
                    signal: TIMETABLE_DRILL_SIGNAL.to_owned(),
                },
                if self.locomotive_cab.is_some() {
                    "Up lift-out proof acknowledged. Train may resume under the retained route."
                } else {
                    "Up lift-out proof acknowledged. Passenger may resume under the retained route."
                },
            )
        } else {
            (
                OperatingSessionInput::RestoreSignalProof,
                HandoverEvent::RestoreRouteSignalFeedback {
                    signal: TIMETABLE_DRILL_SIGNAL.to_owned(),
                },
                "Up lift-out feedback restored. Signal stays red until cab acknowledgement.",
            )
        };
        self.operating_inputs.push(input);
        let outcome = self
            .record(event)
            .outcome
            .expect("signal proof action has an outcome");
        if outcome == Outcome::Applied {
            self.activity = activity;
        }
        outcome
    }

    fn advance_operating_timetable(&mut self) {
        let tick = self.state().railway.tick;
        let count = self
            .operating_timetable
            .as_ref()
            .expect("configured timetable")
            .movements()
            .len();
        for index in 0..count {
            let movement = self
                .operating_timetable
                .as_ref()
                .expect("configured timetable")
                .movements()[index];
            let owner = self.state().leases[movement.locomotive].owner;
            let timetable = self
                .operating_timetable
                .as_mut()
                .expect("configured timetable");
            if timetable.running(index) {
                if self.operating_arrival(&movement, owner) {
                    self.operating_timetable
                        .as_mut()
                        .expect("configured timetable")
                        .complete_move(index, tick);
                }
            } else if timetable.ready(index, tick, owner) {
                if self.goods_mode.awaits_order(&movement) {
                    timetable.wait(index, "Awaiting goods operator");
                    continue;
                }
                if self.live_language
                    && movement.locomotive == PASSENGER
                    && movement.route == PASSENGER_UP
                    && tick < LANGUAGE_DISPATCH_WINDOW_TICKS
                {
                    timetable.wait(index, "Awaiting a passenger dispatch request");
                    continue;
                }
                let result = self.dispatch_operating_move(&movement);
                let timetable = self
                    .operating_timetable
                    .as_mut()
                    .expect("configured timetable");
                match result {
                    Ok(result) => timetable.dispatched(index, tick, result),
                    Err(reason) => timetable.wait(index, reason),
                }
            }
        }
        if self
            .operating_timetable
            .as_ref()
            .is_some_and(OperatingTimetable::complete)
            && self
                .state()
                .leases
                .values()
                .all(|lease| lease.owner == Owner::Automation)
        {
            self.status = LiveStatus::Complete;
            self.activity = if self.locomotive_cab == Some(CabKind::DistributedFreight) {
                "Freight timetable complete. Shunter and wagon clear in the headshunt."
            } else {
                "Passenger timetable complete. Shunter and wagon clear in the headshunt."
            };
        }
    }

    fn operating_arrival(&mut self, movement: &Movement, owner: Owner) -> bool {
        if self.automatic_timetable {
            self.extend_down_approach(movement, owner);
        } else if self.platform_loop && movement.locomotive == PASSENGER {
            self.continue_platform_run(movement.route, owner);
        }
        if movement.kind == MovementKind::Pickup {
            if self.goods_mode != GoodsMode::Booked {
                return false;
            }
            return owner == Owner::Automation
                && self.at_pickup_contact()
                && self
                    .record(HandoverEvent::CoupleWagon {
                        locomotive: SHUNTER.to_owned(),
                    })
                    .outcome
                    == Some(Outcome::Applied);
        }
        if !self.arrived(movement.locomotive, movement.destination) {
            return false;
        }
        match movement.kind {
            MovementKind::SetOutWithdrawal if self.wagon_parked_in_siding() => {
                self.sample_wagon_set_out_for_radio();
                true
            }
            MovementKind::SetOutWithdrawal => false,
            MovementKind::PickupWithdrawal => {
                self.state().railway.occupancy[GOODS_SIDING].is_none()
            }
            _ => true,
        }
    }

    fn sample_wagon_set_out_for_radio(&mut self) {
        let state = self.state();
        if !self
            .layout_effects
            .as_ref()
            .is_some_and(LayoutEffects::reports_wagon_set_out)
            || state.leases[SHUNTER].requested_speed_mm_per_tick != 0
            || state
                .detector_hold
                .as_ref()
                .is_some_and(|hold| hold.block == GOODS_SIDING || hold.block == HEADSHUNT)
            || state
                .siding_detector
                .as_ref()
                .is_some_and(|sample| sample.block == GOODS_SIDING && sample.disagreement)
        {
            return;
        }
        let previous_sample = state
            .siding_detector
            .as_ref()
            .map_or(0, |sample| sample.sample_id);
        if let Some(sample_id) = previous_sample.checked_add(1) {
            // The virtual detector observes the parked wagon once the booked withdrawal
            // ends. A refused sample leaves the timetable and route decisions alone.
            self.sample_siding(SidingDetectorOccupancy::Occupied, sample_id);
        }
    }

    fn dispatch_operating_move(
        &mut self,
        movement: &Movement,
    ) -> Result<ShuntingResult, &'static str> {
        let route = movement.route;
        let result = match movement.kind {
            MovementKind::Running => {
                if self.automatic_timetable {
                    return Ok(self.dispatch_automatic(movement));
                }
                if self.up_down {
                    self.face_passenger_route(route)?;
                }
                let route = self.departure_route(route);
                self.record(HandoverEvent::ReserveRoutes {
                    requests: vec![request(movement.locomotive, route)],
                })
                .route_decisions[0]
                    .result
            }
            MovementKind::Propel if route == UP_TO_SIDING => {
                self.request_set_out_route(route, BlockEnd::B)
            }
            MovementKind::Propel => self.request_set_out_route(route, BlockEnd::A),
            MovementKind::SetOutWithdrawal => {
                if !self.wagon_parked_in_siding()
                    && self
                        .record(HandoverEvent::UncoupleWagon {
                            locomotive: SHUNTER.to_owned(),
                        })
                        .outcome
                        != Some(Outcome::Applied)
                {
                    return Err("Waiting for verified wagon set-out");
                }
                self.request_set_out_route(route, BlockEnd::B)
            }
            MovementKind::Pickup => {
                if !self.wagon_parked_in_siding() {
                    return Err("Waiting for the parked wagon");
                }
                let ordinary = self.request_set_out_route(route, BlockEnd::A);
                if ordinary != ShuntingResult::BlockOccupied {
                    return Ok(ordinary);
                }
                self.record(HandoverEvent::ReserveWagonPickup {
                    request: request(SHUNTER, route),
                })
                .route_decisions[0]
                    .result
            }
            MovementKind::PickupWithdrawal => {
                self.brake_test_ready()?;
                self.record(HandoverEvent::WithdrawWagonPickup {
                    request: request(SHUNTER, route),
                })
                .route_decisions[0]
                    .result
            }
        };
        Ok(result)
    }

    fn advance_operations(&mut self) {
        let cleared_headshunt = !self.shunter_to_siding && self.arrived(SHUNTER, HEADSHUNT);
        let mut requests = Vec::new();
        if cleared_headshunt && self.state().leases[SHUNTER].owner == Owner::Automation {
            if self.train(SHUNTER).direction == Direction::Forward {
                self.record(HandoverEvent::Reverse {
                    locomotive: SHUNTER.to_owned(),
                });
            }
            requests.push(request(SHUNTER, TO_SIDING));
        }
        let passenger_may_start = !self.train_separation_drill
            || matches!(
                self.wagon_set_out,
                Some(
                    WagonSetOut::SeparationHeld
                        | WagonSetOut::ResumingWithdrawal
                        | WagonSetOut::OccupancyProved
                )
            );
        if passenger_may_start
            && self.train(SHUNTER).active_route.as_deref() != Some(UP_TO_SIDING)
            && self.passenger_leg == PassengerLeg::Waiting
            && (cleared_headshunt || self.shunter_to_siding)
        {
            requests.push(request(PASSENGER, PASSENGER_UP));
        }
        if self.passenger_leg == PassengerLeg::ViaUp && self.arrived(PASSENGER, "down-west") {
            requests.push(request(PASSENGER, PASSENGER_DOWN));
        }
        if !requests.is_empty() {
            let step = self.record(HandoverEvent::ReserveRoutes { requests });
            let mut siding = false;
            let mut passenger_leg = None;
            for decision in &step.route_decisions {
                if decision.result != ShuntingResult::Granted {
                    continue;
                }
                match decision.route.as_deref() {
                    Some(TO_SIDING) => siding = true,
                    Some(PASSENGER_UP) => passenger_leg = Some(PassengerLeg::ViaUp),
                    Some(PASSENGER_DOWN) => passenger_leg = Some(PassengerLeg::ViaDown),
                    _ => {}
                }
            }
            self.shunter_to_siding |= siding;
            if let Some(leg) = passenger_leg {
                self.passenger_leg = leg;
            }
            self.activity = match (siding, passenger_leg) {
                (true, Some(PassengerLeg::ViaUp)) => {
                    "Shunter reversed for the siding. Passenger now running via the Up main."
                }
                (true, _) => "Shunter reversed for the goods siding.",
                (_, Some(PassengerLeg::ViaUp)) => "Passenger now running via the Up main.",
                (_, Some(PassengerLeg::ViaDown)) => {
                    "Passenger returning to the platform via the Down main."
                }
                _ => self.activity,
            };
        }

        self.advance_wagon_set_out();
        let finished_shunting = match self.wagon_set_out {
            Some(stage) => {
                stage == WagonSetOut::OccupancyProved
                    || (!self.separation_recovery_drill && stage == WagonSetOut::SeparationHeld)
            }
            None => self.arrived(SHUNTER, GOODS_SIDING),
        };
        if self.shunter_to_siding
            && self.passenger_leg == PassengerLeg::ViaDown
            && finished_shunting
            && self.arrived(PASSENGER, "down-platform")
            && self
                .state()
                .leases
                .values()
                .all(|lease| lease.owner == Owner::Automation)
        {
            self.status = LiveStatus::Complete;
            self.activity = if self.separation_recovery_drill {
                "Recovered wagon in the headshunt. Goods siding clear. Passenger back at the platform."
            } else if self.train_separation_drill {
                "Detached wagon and shunter protected under lock. Passenger back at the platform."
            } else if self.wagon_pickup_drill {
                "Wagon back in the headshunt. Goods siding clear. Passenger back at the platform."
            } else if self.false_clear_drill {
                "Siding feedback agrees. Wagon still occupies the siding. Passenger back at the platform."
            } else if self.wagon_set_out.is_some() {
                "Wagon in the goods siding. Shunter clear. Passenger back at the platform."
            } else {
                "Shunter in the goods siding. Passenger back at the platform."
            };
        }
    }

    fn advance_wagon_set_out(&mut self) {
        if self.train_separation_drill && self.wagon_set_out == Some(WagonSetOut::RemovingWagon) {
            self.inject_train_separation();
            return;
        }
        if self.wagon_set_out.is_none() || self.state().leases[SHUNTER].owner != Owner::Automation {
            return;
        }
        match self.wagon_set_out {
            Some(WagonSetOut::Delivering) if self.arrived(SHUNTER, GOODS_SIDING) => {
                let step = self.record(HandoverEvent::UncoupleWagon {
                    locomotive: SHUNTER.to_owned(),
                });
                if step.outcome == Some(Outcome::Applied) {
                    self.wagon_set_out = Some(WagonSetOut::Withdrawing);
                    self.activity = "Wagon uncoupled at standstill. Goods siding occupied.";
                }
            }
            Some(WagonSetOut::Withdrawing) if self.arrived(SHUNTER, GOODS_SIDING) => {
                let withdrawal = self.request_set_out_route(SIDING_TO_HEADSHUNT, BlockEnd::B);
                if withdrawal == ShuntingResult::Granted {
                    self.activity = "Shunter withdrawing. Wagon remains in the goods siding.";
                }
            }
            Some(WagonSetOut::Withdrawing) if self.arrived(SHUNTER, HEADSHUNT) => {
                if self.false_clear_drill {
                    self.prove_false_clear();
                } else if self.wagon_pickup_drill {
                    self.request_wagon_pickup();
                } else {
                    self.prove_siding_occupancy();
                }
            }
            Some(WagonSetOut::CheckingOccupiedSiding) => self.prove_siding_occupancy(),
            Some(WagonSetOut::ApproachingPickup) if self.at_pickup_contact() => {
                self.wagon_set_out = Some(WagonSetOut::AtPickupContact);
                self.activity = "Shunter at the wagon. Standstill observed under the pickup route.";
            }
            Some(WagonSetOut::AtPickupContact) => self.couple_for_pickup(),
            Some(WagonSetOut::CoupledForPickup) if self.brake_test_ready().is_ok() => {
                self.draw_out_wagon();
            }
            Some(WagonSetOut::SeparationStopping) => self.prove_separation_hold(),
            Some(WagonSetOut::RemovingWagon | WagonSetOut::ResumingWithdrawal)
                if self.arrived(SHUNTER, HEADSHUNT)
                    && self.state().railway.occupancy[GOODS_SIDING].is_none() =>
            {
                self.wagon_set_out = Some(WagonSetOut::OccupancyProved);
                self.activity = "Wagon and shunter clear of the goods siding.";
            }
            _ => {}
        }
    }

    fn request_wagon_pickup(&mut self) {
        if !self.wagon_parked_in_siding() {
            return;
        }
        if self.train_separation_drill
            && self.state().siding_detector.is_none()
            && self.sample_siding(
                SidingDetectorOccupancy::Occupied,
                SEPARATION_SIDING_SAMPLE_ID,
            ) != Outcome::Applied
        {
            return;
        }
        if self.request_set_out_route(TO_SIDING, BlockEnd::A) != ShuntingResult::BlockOccupied {
            return;
        }
        let step = self.record(HandoverEvent::ReserveWagonPickup {
            request: request(SHUNTER, TO_SIDING),
        });
        if step.route_decisions[0].result == ShuntingResult::Granted {
            self.wagon_set_out = Some(WagonSetOut::ApproachingPickup);
            self.activity =
                "Ordinary siding entry refused. Pickup authority allows crawl to the wagon.";
        }
    }

    fn at_pickup_contact(&self) -> bool {
        let train = self.train(SHUNTER);
        let state = self.state();
        train.block == GOODS_SIDING
            && train.active_route.as_deref() == Some(TO_SIDING)
            && train.speed_mm_per_tick == 0
            && state.leases[SHUNTER].requested_speed_mm_per_tick == 0
            && state.railway.wagon_pickup.as_ref().is_some_and(|pickup| {
                pickup.locomotive == SHUNTER
                    && !pickup.coupled
                    && train.position_mm == pickup.stop_mm
            })
    }

    fn couple_for_pickup(&mut self) {
        let step = self.record(HandoverEvent::CoupleWagon {
            locomotive: SHUNTER.to_owned(),
        });
        if step.outcome == Some(Outcome::Applied) {
            self.wagon_set_out = Some(WagonSetOut::CoupledForPickup);
            self.activity =
                "Wagon coupled at verified standstill. Siding and point locks retained.";
        }
    }

    fn draw_out_wagon(&mut self) {
        let step = self.record(HandoverEvent::WithdrawWagonPickup {
            request: request(SHUNTER, SIDING_TO_HEADSHUNT),
        });
        if step.route_decisions[0].result == ShuntingResult::Granted {
            self.wagon_set_out = Some(WagonSetOut::RemovingWagon);
            self.activity = "Drawing the coupled wagon out under lock.";
        }
    }

    fn inject_train_separation(&mut self) {
        let train = self.train(SHUNTER);
        if train.block != HEADSHUNT || train.speed_mm_per_tick == 0 {
            return;
        }
        let step = self.record(HandoverEvent::TrainSeparated {
            locomotive: SHUNTER.to_owned(),
        });
        if step.outcome == Some(Outcome::Applied) {
            self.wagon_set_out = Some(WagonSetOut::SeparationStopping);
            self.activity =
                "Train separated. Shunter stop requested under the retained route locks.";
        }
    }

    fn prove_separation_hold(&mut self) {
        if self.train(SHUNTER).speed_mm_per_tick != 0
            || self.state().leases[SHUNTER].requested_speed_mm_per_tick != 0
        {
            return;
        }
        let stale = self.sample_siding(SidingDetectorOccupancy::Clear, SEPARATION_SIDING_SAMPLE_ID);
        let step = self.record(HandoverEvent::ReserveRoutes {
            requests: vec![request(SHUNTER, TO_SIDING)],
        });
        if stale == Outcome::Unreconciled
            && step.route_decisions[0].result == ShuntingResult::RouteConflict
        {
            self.wagon_set_out = Some(WagonSetOut::SeparationHeld);
            self.activity =
                "Shunter stopped under lock. Stale Clear and conflicting siding entry refused.";
        }
    }

    fn prove_false_clear(&mut self) {
        if self.state().siding_detector.is_none()
            && self.sample_siding(SidingDetectorOccupancy::Clear, 1) != Outcome::Applied
        {
            return;
        }
        if self.request_set_out_route(TO_SIDING, BlockEnd::A) == ShuntingResult::DetectorHeld {
            self.wagon_set_out = Some(WagonSetOut::AwaitingSidingFeedback);
            self.activity =
                "Goods siding detector disagrees with the parked wagon. Siding entry refused.";
            if self.siding_restart_drill {
                let lease = &self.state().leases[PASSENGER];
                if lease.owner == Owner::Automation && lease.requested_speed_mm_per_tick != 0 {
                    self.record(HandoverEvent::AutoSpeed {
                        locomotive: PASSENGER.to_owned(),
                        epoch: lease.epoch,
                        speed_mm_per_tick: 0,
                    });
                }
                self.activity = "Siding detector disagreement. Stop the passenger under its route before restart.";
            }
        }
    }

    fn prove_siding_occupancy(&mut self) {
        if self.request_set_out_route(TO_SIDING, BlockEnd::A) == ShuntingResult::BlockOccupied {
            self.wagon_set_out = Some(WagonSetOut::OccupancyProved);
            self.activity =
                "Shunter clear. Goods siding entry refused because of the detached wagon.";
        }
    }

    fn siding_feedback_ready(&self) -> bool {
        if self.status != LiveStatus::Running || self.state().emergency_stop.is_some() {
            return false;
        }
        if self.siding_restart_drill {
            return self
                .state()
                .siding_recovery
                .as_ref()
                .is_some_and(|recovery| !recovery.fresh_occupied);
        }
        if self.separation_recovery_drill {
            return self.wagon_set_out == Some(WagonSetOut::SeparationHeld)
                && self
                    .state()
                    .separation_recovery
                    .as_ref()
                    .is_some_and(|recovery| {
                        recovery.standstill_verified && !recovery.fresh_occupied
                    });
        }
        self.wagon_set_out == Some(WagonSetOut::AwaitingSidingFeedback)
            && self.passenger_leg == PassengerLeg::ViaDown
            && self.arrived(PASSENGER, "down-platform")
            && self.state().leases[SHUNTER].owner == Owner::Automation
    }

    fn restore_siding_feedback(&mut self) -> Outcome {
        if !self.false_clear_drill && !self.separation_recovery_drill {
            return Outcome::NoAuthority;
        }
        if !self.siding_feedback_ready() {
            return Outcome::Unreconciled;
        }
        let Some(sample_id) = self
            .state()
            .siding_detector
            .as_ref()
            .and_then(|sample| sample.sample_id.checked_add(1))
        else {
            return Outcome::Unreconciled;
        };
        let outcome = self.sample_siding(SidingDetectorOccupancy::Occupied, sample_id);
        if outcome == Outcome::Applied {
            if self.separation_recovery_drill {
                self.activity = if self.state().recovery_required {
                    "Recovery required. Occupied confirmed. Retry the brake test."
                } else {
                    "Fresh Occupied feedback received. Check coupler contact before recoupling."
                };
            } else if self.siding_restart_drill {
                self.activity =
                    "Fresh Occupied feedback received. Siding recovery awaits cab acknowledgement.";
            } else {
                self.wagon_set_out = Some(WagonSetOut::CheckingOccupiedSiding);
                self.advance_operations();
            }
        }
        outcome
    }

    fn test_stale_siding_feedback(&mut self) -> Outcome {
        let state = self.state();
        let retest_restart = self.scenario.brake_test == Some(BrakeTestMode::Retest)
            && state.recovery_required
            && state.separation_recovery.is_some();
        let siding_restart = self.siding_restart_drill && state.siding_recovery.is_some();
        if !retest_restart && !siding_restart {
            return Outcome::NoAuthority;
        }
        let Some(sample_id) = self
            .state()
            .siding_detector
            .as_ref()
            .map(|sample| sample.sample_id)
        else {
            return Outcome::Unreconciled;
        };
        self.sample_siding(SidingDetectorOccupancy::Occupied, sample_id)
    }

    fn acknowledge_siding_recovery(&mut self) -> Outcome {
        if !self.siding_restart_drill {
            return Outcome::NoAuthority;
        }
        let outcome = self
            .record(HandoverEvent::AcknowledgeDetector {
                block: GOODS_SIDING.to_owned(),
            })
            .outcome
            .expect("siding recovery acknowledgement has an outcome");
        if outcome == Outcome::Applied {
            self.wagon_set_out = Some(WagonSetOut::CheckingOccupiedSiding);
            self.activity =
                "Siding recovery acknowledged. Passenger can resume under its route locks.";
        }
        outcome
    }

    fn acknowledge_separation_recovery(&mut self, test_id: Option<usize>) -> Outcome {
        let locomotive = SHUNTER.to_owned();
        let event = match test_id {
            Some(test_id) => HandoverEvent::AcknowledgeBrakeRetest {
                locomotive,
                test_id,
            },
            None => HandoverEvent::AcknowledgeSeparationRecovery { locomotive },
        };
        let outcome = self
            .record(event)
            .outcome
            .expect("separation recovery acknowledgement has an outcome");
        if outcome == Outcome::Applied {
            self.wagon_set_out = Some(WagonSetOut::ResumingWithdrawal);
            self.activity =
                "Recovery acknowledged. Withdrawal can resume under the retained route locks.";
        }
        outcome
    }

    fn sample_siding(&mut self, reported: SidingDetectorOccupancy, sample_id: u64) -> Outcome {
        self.record(HandoverEvent::SidingDetectorSample {
            block: GOODS_SIDING.to_owned(),
            reported,
            sample_id,
        })
        .outcome
        .expect("siding detector sample has an outcome")
    }

    fn request_set_out_route(&mut self, route: &str, facing: BlockEnd) -> ShuntingResult {
        if self.train(SHUNTER).facing != facing {
            self.record(HandoverEvent::Reverse {
                locomotive: SHUNTER.to_owned(),
            });
        }
        self.record(HandoverEvent::ReserveRoutes {
            requests: vec![request(SHUNTER, route)],
        })
        .route_decisions[0]
            .result
    }

    fn arrived(&self, id: &str, destination: &str) -> bool {
        Self::arrived_at(self.train(id), destination)
    }

    fn arrived_at(train: &crate::shunting::ShuntingObservation, destination: &str) -> bool {
        train.block == destination && train.active_route.is_none() && train.speed_mm_per_tick == 0
    }

    fn wagon_parked_in_siding(&self) -> bool {
        self.state()
            .railway
            .wagon
            .as_ref()
            .is_some_and(|wagon| wagon.block.as_deref() == Some(GOODS_SIDING))
    }

    fn train(&self, id: &str) -> &crate::shunting::ShuntingObservation {
        self.state()
            .railway
            .locomotives
            .iter()
            .find(|train| train.id == id)
            .expect("validated Maryport locomotive")
    }

    fn state(&self) -> &HandoverState {
        self.steps.last().map_or(&self.initial, |step| &step.state)
    }

    fn record(&mut self, event: HandoverEvent) -> &HandoverStep {
        let moving_progress = if self.driving_physics.is_some() {
            let train = self.train(PASSENGER);
            train
                .traction
                .as_ref()
                .filter(|_| train.speed_mm_per_tick != 0)
                .and_then(|traction| traction.route_progress_mm)
        } else {
            None
        };
        let step = self.session.apply(&event);
        if self.train_separation_drill {
            self.separation_radio.observe(&event, &step);
        } else if self.wagon_pickup_drill
            || self
                .layout_effects
                .as_ref()
                .is_some_and(LayoutEffects::sound_enabled)
        {
            self.pickup_radio.observe(&event, &step);
        }
        if let Some(environment) = &mut self.layout_effects {
            let previous = self.steps.last().map_or(&self.initial, |step| &step.state);
            environment.observe(previous, &step, &event);
        }
        if self.driving_physics.is_some() {
            self.observe_physics_stop(moving_progress, &step);
        }
        self.steps.push(step);
        self.events.push(event);
        self.steps.last().expect("recorded step")
    }

    fn observe_physics_stop(&mut self, moving_progress: Option<u64>, step: &HandoverStep) {
        if let Some(start_mm) = moving_progress
            && self
                .physics_stop
                .as_ref()
                .is_none_or(|stop| stop.observation.verified)
            && step.commands.iter().any(|command| {
                matches!(
                    command,
                    ShuntingCommand::SetSpeed { locomotive, speed_mm_per_tick: 0 }
                    if locomotive == PASSENGER
                )
            })
        {
            self.physics_stop = Some(PhysicsStop {
                start_mm,
                observation: PhysicsStopObservation {
                    distance_mm: 0,
                    verified: false,
                },
            });
        }
        let Some(stop) = self
            .physics_stop
            .as_mut()
            .filter(|stop| !stop.observation.verified)
        else {
            return;
        };
        let passenger = step
            .state
            .railway
            .locomotives
            .iter()
            .find(|train| train.id == PASSENGER)
            .expect("configured passenger");
        if step.state.leases[PASSENGER].requested_speed_mm_per_tick != 0 {
            self.physics_stop = None;
        } else if let Some(progress) = passenger
            .traction
            .as_ref()
            .and_then(|traction| traction.route_progress_mm)
        {
            stop.observation = PhysicsStopObservation {
                distance_mm: progress.saturating_sub(stop.start_mm),
                verified: passenger.speed_mm_per_tick == 0,
            };
        } else {
            self.physics_stop = None;
        }
    }

    fn accepts_control_event(&self, event: &HandoverEvent) -> bool {
        if self.goods_control_refusal(event).is_some() {
            return false;
        }
        if is_xo3_input(event) {
            return self.state().xo3.is_some();
        }
        if is_brake_test_input(event) {
            return self.scenario.brake_test == Some(BrakeTestMode::Drill);
        }
        if self.locomotive_cab.is_none() {
            return is_control_event(event);
        }
        match event {
            HandoverEvent::Acquire { locomotive, client }
                if locomotive == PASSENGER && client.starts_with("withrottle-") =>
            {
                false
            }
            HandoverEvent::ManualSpeed {
                locomotive,
                speed_step: 1..,
                ..
            } if locomotive == PASSENGER => false,
            HandoverEvent::CabDrive { locomotive, .. }
            | HandoverEvent::CabReverser { locomotive, .. }
            | HandoverEvent::CabHorn { locomotive, .. }
            | HandoverEvent::CabAwsAcknowledge { locomotive, .. } => locomotive == PASSENGER,
            _ => is_control_event(event),
        }
    }

    fn record_control(&mut self, event: HandoverEvent) -> &HandoverStep {
        if self.operating_timetable.is_some() {
            debug_assert!(self.accepts_control_event(&event));
            self.operating_inputs.push(OperatingSessionInput::Control {
                event: event.clone(),
            });
        }
        if self.session_recovery
            && let HandoverEvent::Disconnect { client } = &event
            && self
                .state()
                .leases
                .values()
                .any(|lease| lease.client.as_ref() == Some(client))
        {
            self.cab_contacts.clear();
            self.activity = "Recovery required after cab loss. Route locks retained.";
            return self.record(HandoverEvent::SessionCabDisconnected {
                client: client.clone(),
            });
        }
        self.record(event)
    }
}

impl ThrottleSession for MaryportLive<'_, '_> {
    fn throttle_revision(&self) -> usize {
        self.revision()
    }

    fn throttle_reset_sequence(&self) -> usize {
        self.session.last_emergency_reset()
    }

    fn throttle_state(&self) -> HandoverState {
        self.state().clone()
    }

    fn throttle_apply(&mut self, event: HandoverEvent) -> HandoverStep {
        // A throttle cannot supply recovery evidence or acknowledge proof.
        if self.status == LiveStatus::Running
            && !is_brake_test_input(&event)
            && !is_xo3_input(&event)
            && !matches!(event, HandoverEvent::StartXo3Drill {})
            && !matches!(event, HandoverEvent::AcknowledgeBrakeRetest { .. })
            && (self.operating_timetable.is_none() || self.accepts_control_event(&event))
        {
            return self.record_control(event).clone();
        }
        let outcome = if matches!(event, HandoverEvent::Disconnect { .. }) {
            Outcome::Disconnected
        } else {
            Outcome::NoAuthority
        };
        HandoverStep {
            sequence: self.steps.len(),
            route_decisions: Vec::new(),
            outcome: Some(outcome),
            commands: Vec::new(),
            acknowledgements: Vec::new(),
            state: self.state().clone(),
        }
    }
}

fn request(locomotive: &str, route: &str) -> RouteRequest {
    RouteRequest {
        locomotive: locomotive.to_owned(),
        route: route.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::handover::{SignalAspect, replay_handover};

    mod siding;

    #[test]
    fn checkpoint_restart_requires_point_and_detector_recovery_independently() -> Result<(), String>
    {
        let pilot = Some(MaryportPilot::PointProof);
        let now = Instant::now();
        let client = "cab";
        let recorded = with_maryport_live_pilot(1, None, pilot, |live| {
            live.command(
                CabRequest::StartDrill {
                    run_id: 1,
                    client: client.into(),
                },
                now,
            )?;
            for _ in 0..60 {
                live.tick(now);
                if live.state().point_proof.as_ref().unwrap().holds_movement
                    && live.train(PASSENGER).speed_mm_per_tick == 0
                {
                    break;
                }
            }
            assert_eq!(live.train(PASSENGER).position_mm, 89);
            assert!(live.state().point_proof.as_ref().unwrap().holds_movement);
            assert_eq!(
                live.record(HandoverEvent::DetectorLost {
                    block: LIFT_OUT.to_owned()
                })
                .outcome,
                Some(Outcome::Applied),
            );
            for request in [
                CabRequest::RestorePointFeedback {
                    run_id: 1,
                    client: client.into(),
                },
                CabRequest::RestoreFeedback {
                    run_id: 1,
                    client: client.into(),
                },
            ] {
                assert_eq!(live.command(request, now)?, Outcome::Applied);
            }
            assert!(live.checkpoint_revision().is_some());
            Ok(live.report())
        })?;
        with_maryport_live_pilot(2, None, pilot, |live| {
            live.restore_checkpoint(recorded)?;
            let proof = live.state().point_proof.as_ref().unwrap();
            assert!(proof.holds_movement);
            assert_eq!(proof.observed, None);
            let acknowledge_point = || CabRequest::AcknowledgePointProof {
                run_id: 2,
                client: client.into(),
            };
            assert_eq!(
                live.command(acknowledge_point(), now)?,
                Outcome::Unreconciled
            );
            assert_eq!(
                live.command(
                    CabRequest::RestorePointFeedback {
                        run_id: 2,
                        client: client.into()
                    },
                    now
                )?,
                Outcome::Applied,
            );
            assert_eq!(live.command(acknowledge_point(), now)?, Outcome::Applied);
            assert!(!live.state().point_proof.as_ref().unwrap().holds_movement);
            assert_eq!(
                live.state().signal.as_ref().unwrap().aspect,
                SignalAspect::Red
            );
            assert!(live.state().recovery_required);
            assert_eq!(live.train(PASSENGER).speed_mm_per_tick, 0);
            for request in [
                CabRequest::RestoreFeedback {
                    run_id: 2,
                    client: client.into(),
                },
                CabRequest::AcknowledgeDetector {
                    run_id: 2,
                    client: client.into(),
                },
            ] {
                assert_eq!(live.command(request, now)?, Outcome::Applied);
            }
            assert_eq!(
                live.state().signal.as_ref().unwrap().aspect,
                SignalAspect::Green
            );
            assert_eq!(replay_handover(&live.report())?, live.report());
            Ok(())
        })
    }

    #[test]
    fn signal_checkpoint_requires_a_new_clear_sample_after_restart() -> Result<(), String> {
        let now = Instant::now();
        let client = "signal-cab";
        let recorded = with_maryport_live_options(1, None, true, |live| {
            live.command(
                CabRequest::StartDrill {
                    run_id: 1,
                    client: client.into(),
                },
                now,
            )?;
            for _ in 0..60 {
                live.tick(now);
                if live.state().detector_hold.is_some()
                    && live.train(PASSENGER).speed_mm_per_tick == 0
                {
                    break;
                }
            }
            assert_eq!(live.train(PASSENGER).position_mm, 89);
            assert_eq!(
                live.command(
                    CabRequest::RestoreFeedback {
                        run_id: 1,
                        client: client.into()
                    },
                    now
                )?,
                Outcome::Applied,
            );
            let signal = live.state().signal.as_ref().unwrap();
            assert_eq!(signal.aspect, SignalAspect::Red);
            assert!(signal.clear_sample_tick.is_some());
            Ok(live.report())
        })?;
        with_maryport_live_options(2, None, true, |live| {
            live.restore_checkpoint(recorded)?;
            let signal = live.state().signal.as_ref().unwrap();
            assert_eq!(signal.aspect, SignalAspect::Red);
            assert_eq!(signal.clear_sample_tick, None);
            let acknowledge = || CabRequest::AcknowledgeDetector {
                run_id: 2,
                client: client.into(),
            };
            assert_eq!(live.command(acknowledge(), now)?, Outcome::Unreconciled);
            assert_eq!(
                live.command(
                    CabRequest::RestoreFeedback {
                        run_id: 2,
                        client: client.into()
                    },
                    now
                )?,
                Outcome::Applied,
            );
            assert_eq!(
                live.state().signal.as_ref().unwrap().aspect,
                SignalAspect::Red
            );
            assert_eq!(live.command(acknowledge(), now)?, Outcome::Applied);
            assert_eq!(
                live.state().signal.as_ref().unwrap().aspect,
                SignalAspect::Green
            );
            live.tick(now);
            assert_eq!(live.train(PASSENGER).block, LIFT_OUT);
            assert_eq!(
                live.state().signal.as_ref().unwrap().aspect,
                SignalAspect::Red
            );
            assert!(live.state().railway.locks.contains_key(LIFT_OUT_RESOURCE));
            assert_eq!(replay_handover(&live.report())?, live.report());
            Ok(())
        })
    }

    #[test]
    fn emergency_stop_and_detector_checkpoint_each_require_recovery() -> Result<(), String> {
        let rates = Some(BrakingRates {
            acceleration_mm_per_tick_squared: 100,
            braking_mm_per_tick_squared: 120,
        });
        let now = Instant::now();
        let client = "cab";
        let saved = with_maryport_live_profile(1, rates, |live| {
            live.command(
                CabRequest::StartDrill {
                    run_id: 1,
                    client: client.into(),
                },
                now,
            )?;
            for _ in 0..40 {
                live.tick(now);
                let passenger = live.train(PASSENGER);
                if passenger.block == "up-east" && passenger.position_mm == 1289 {
                    break;
                }
            }
            assert_eq!(live.train(PASSENGER).position_mm, 1289);
            assert!(live.state().detector_hold.is_none());
            let locks = live.state().railway.locks.clone();
            assert_eq!(
                live.command(
                    CabRequest::EmergencyStop {
                        run_id: 1,
                        client: client.into()
                    },
                    now
                )?,
                Outcome::Applied,
            );
            live.tick(now);
            assert!(live.state().detector_hold.is_some());
            for _ in 0..4 {
                live.tick(now);
            }
            assert_eq!(live.train(PASSENGER).position_mm, 569);
            assert_eq!(live.state().railway.locks, locks);
            assert_eq!(
                live.state().emergency_stop,
                Some(EmergencyStopState::StandstillVerified)
            );
            assert!(live.checkpoint_revision().is_some());
            Ok(live.report())
        })?;
        with_maryport_live_profile(2, rates, |live| {
            live.restore_checkpoint(saved)?;
            let stop_id = live.state().emergency_stop_id.unwrap();
            let reset = || CabRequest::ResetEmergencyStop {
                run_id: 2,
                client: client.into(),
                stop_id,
            };
            assert_eq!(
                live.state().emergency_stop,
                Some(EmergencyStopState::Stopping)
            );
            assert_eq!(live.command(reset(), now)?, Outcome::Unreconciled);
            live.tick(now);
            assert_eq!(live.command(reset(), now)?, Outcome::Applied);
            live.tick(now);
            assert!(live.state().recovery_required);
            assert_eq!(live.train(PASSENGER).speed_mm_per_tick, 0);
            assert_eq!(live.train(PASSENGER).position_mm, 569);
            assert!(live.state().railway.locks.contains_key(LIFT_OUT_RESOURCE));
            assert_eq!(replay_handover(&live.report())?, live.report());
            Ok(())
        })
    }

    #[test]
    fn braking_pilot_restart_preserves_momentum_and_blocks_recovery_until_stopped()
    -> Result<(), String> {
        let rates = Some(BrakingRates {
            acceleration_mm_per_tick_squared: 100,
            braking_mm_per_tick_squared: 120,
        });
        let now = Instant::now();
        let saved = with_maryport_live_profile(1, rates, |live| {
            live.command(
                CabRequest::StartDrill {
                    run_id: 1,
                    client: "cab".into(),
                },
                now,
            )?;
            for _ in 0..50 {
                live.tick(now);
                if live.state().detector_hold.is_some() {
                    break;
                }
            }
            assert!(live.state().detector_hold.is_some());
            assert_eq!(live.train(PASSENGER).position_mm, 809);
            assert_eq!(live.train(PASSENGER).speed_mm_per_tick, 480);
            assert_eq!(
                live.state().leases[PASSENGER].requested_speed_mm_per_tick,
                0
            );
            live.tick(now);
            assert_eq!(live.train(PASSENGER).position_mm, 449);
            assert_eq!(live.train(PASSENGER).speed_mm_per_tick, 360);
            Ok(live.report())
        })?;
        let before = saved.steps.last().unwrap().state.railway.clone();

        with_maryport_live_profile(2, rates, |live| {
            live.restore_checkpoint(saved)?;
            assert!(live.state().recovery_required);
            assert_eq!(live.state().railway, before);
            let acknowledge = || CabRequest::AcknowledgeDetector {
                run_id: 2,
                client: "cab".into(),
            };
            assert_eq!(
                live.command(
                    CabRequest::RestoreFeedback {
                        run_id: 2,
                        client: "cab".into()
                    },
                    now
                )?,
                Outcome::Applied,
            );
            assert_eq!(live.command(acknowledge(), now)?, Outcome::Unreconciled);
            for (speed, position) in [(240, 209), (120, 89), (0, 89)] {
                live.tick(now);
                let passenger = live.train(PASSENGER);
                assert_eq!(passenger.block, "up-east");
                assert_eq!(passenger.speed_mm_per_tick, speed);
                assert_eq!(passenger.position_mm, position);
                assert_eq!(live.state().railway.locks, before.locks);
            }
            assert_eq!(live.command(acknowledge(), now)?, Outcome::Applied);
            live.tick(now);
            assert_eq!(
                live.state().leases[PASSENGER].requested_speed_mm_per_tick,
                480
            );
            assert_eq!(live.train(PASSENGER).speed_mm_per_tick, 100);
            for _ in 0..100 {
                live.tick(now);
            }
            assert_eq!(live.status, LiveStatus::Complete);
            let report = live.report();
            assert_eq!(replay_handover(&report)?, report);
            Ok(())
        })
    }

    #[test]
    fn drill_stops_short_and_resumes_automation_only_after_acknowledgement() {
        use crate::{handover::DetectorStatus, shunting::ShuntingCommand};

        with_maryport_live(1, |live| {
            let now = Instant::now();
            let client = "drill-cab";
            assert_eq!(
                live.command(
                    CabRequest::StartDrill {
                        run_id: 1,
                        client: client.into(),
                    },
                    now,
                )?,
                Outcome::Applied,
            );
            for _ in 0..11 {
                live.tick(now);
            }

            let loss = live.steps.last().unwrap();
            assert_eq!(
                loss.state.detector_hold.as_ref().unwrap().status,
                DetectorStatus::Unknown,
            );
            assert!(matches!(
                loss.commands.as_slice(),
                [ShuntingCommand::SetSpeed {
                    locomotive,
                    speed_mm_per_tick: 0,
                    ..
                }] if locomotive == PASSENGER
            ));
            let passenger = live.train(PASSENGER);
            assert_eq!(passenger.block, "up-east");
            assert_eq!(passenger.position_mm, 969);
            assert_eq!(passenger.active_route.as_deref(), Some(PASSENGER_UP));

            let locks = |live: &MaryportLive<'_, '_>| {
                live.state()
                    .railway
                    .locks
                    .iter()
                    .filter(|(_, lock)| lock.locomotive == PASSENGER)
                    .map(|(resource, lock)| (resource.clone(), lock.clone()))
                    .collect::<std::collections::BTreeMap<_, _>>()
            };
            let locked = locks(live);
            assert!(locked.contains_key(LIFT_OUT_RESOURCE));

            let acknowledge = || CabRequest::AcknowledgeDetector {
                run_id: 1,
                client: client.into(),
            };
            live.tick(now);
            assert_eq!(live.train(PASSENGER).speed_mm_per_tick, 0);
            assert_eq!(live.train(PASSENGER).position_mm, 969);
            assert_eq!(locks(live), locked);
            assert_eq!(live.command(acknowledge(), now)?, Outcome::Unreconciled);
            assert_eq!(
                live.command(
                    CabRequest::RestoreFeedback {
                        run_id: 1,
                        client: client.into(),
                    },
                    now,
                )?,
                Outcome::Applied,
            );
            live.tick(now);
            assert_eq!(
                live.state().detector_hold.as_ref().unwrap().status,
                DetectorStatus::AwaitingAcknowledgement,
            );
            assert_eq!(live.train(PASSENGER).speed_mm_per_tick, 0);
            assert_eq!(live.train(PASSENGER).position_mm, 969);
            assert_eq!(locks(live), locked);

            assert_eq!(live.command(acknowledge(), now)?, Outcome::Applied);
            assert_eq!(locks(live), locked);
            live.tick(now);
            assert_eq!(live.train(PASSENGER).speed_mm_per_tick, 600);
            assert!(live.train(PASSENGER).position_mm < 969);
            assert_eq!(locks(live), locked);

            for _ in 0..60 {
                live.tick(now);
            }
            assert_eq!(live.status, LiveStatus::Complete);
            let report = live.report();
            assert_eq!(replay_handover(&report)?, report);
            Ok(())
        })
        .expect("run deterministic Maryport detector-loss drill");
    }

    #[test]
    fn expired_cab_stops_under_lock_and_a_zero_speed_handback_resumes() {
        with_maryport_live(1, |live| {
            let initial = Instant::now();
            let client = "first-cab";
            assert_eq!(
                live.command(
                    CabRequest::Start {
                        run_id: 1,
                        client: client.into()
                    },
                    initial
                )?,
                Outcome::Applied
            );
            for step in 1..=5 {
                live.tick(initial + Duration::from_millis(step * 600));
            }
            assert_eq!(live.train(SHUNTER).active_route.as_deref(), Some(TO_SIDING));
            assert!(live.train(SHUNTER).speed_mm_per_tick > 0);
            let shunter_locks = |live: &MaryportLive<'_, '_>| {
                live.state()
                    .railway
                    .locks
                    .iter()
                    .filter(|(_, lock)| lock.locomotive == SHUNTER)
                    .map(|(resource, lock)| (resource.clone(), lock.clone()))
                    .collect::<std::collections::BTreeMap<_, _>>()
            };
            let locked = shunter_locks(live);
            assert!(!locked.is_empty());
            let acquired_at = initial + Duration::from_secs(3);
            assert_eq!(
                live.command(
                    CabRequest::Acquire {
                        run_id: 1,
                        client: client.into()
                    },
                    acquired_at
                )?,
                Outcome::Acquired
            );
            let old_epoch = live.state().leases[SHUNTER].epoch;
            let expiry = acquired_at + CAB_TIMEOUT;
            live.tick(expiry);
            assert_eq!(live.state().leases[SHUNTER].owner, Owner::Suspended);
            assert_eq!(live.train(SHUNTER).speed_mm_per_tick, 0);
            assert!(live.train(PASSENGER).speed_mm_per_tick > 0);
            assert_eq!(shunter_locks(live), locked);
            assert_eq!(
                live.command(
                    CabRequest::Heartbeat {
                        run_id: 1,
                        client: client.into(),
                        epoch: old_epoch
                    },
                    expiry
                )?,
                Outcome::StaleLease
            );

            let recovery = "replacement-cab";
            assert_eq!(
                live.command(
                    CabRequest::Acquire {
                        run_id: 1,
                        client: recovery.into()
                    },
                    expiry
                )?,
                Outcome::Acquired
            );
            assert_eq!(
                live.command(
                    CabRequest::Release {
                        run_id: 1,
                        client: recovery.into(),
                        epoch: live.state().leases[SHUNTER].epoch
                    },
                    expiry
                )?,
                Outcome::Released
            );
            assert_eq!(live.train(SHUNTER).speed_mm_per_tick, 0);
            assert_eq!(shunter_locks(live), locked);
            live.tick(expiry + Duration::from_millis(600));
            assert_eq!(live.train(SHUNTER).speed_mm_per_tick, 240);
            assert_eq!(shunter_locks(live), locked);

            let report = live.report();
            assert_eq!(replay_handover(&report)?, report);
            Ok(())
        })
        .expect("run deterministic Maryport expiry case");
    }
}
