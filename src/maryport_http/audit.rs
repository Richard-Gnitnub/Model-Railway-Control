//! Keep only recognised action tags, targets and controller outcomes.
use model_railway_control::{
    command_audit::{Audit, Ownership},
    maryport_live::{LanguageReply, LanguageSource, LiveLanguageOutcome},
    natural_language::{Intent, Outcome as Interpretation},
    shunting::ShuntingResult,
};
use serde::Deserialize;

use super::{CabRequest, Decision, MaryportLive, Outcome, Request, json};

#[derive(Deserialize)]
struct Tag {
    action: String,
}

// Keep the exhaustive command mapping and the allowlist for invalid bodies together.
macro_rules! cab_actions {
    (
        locomotive { $($train:ident => $local:literal,)+ }
        railway { $($other:ident => $global:literal,)+ }
    ) => {
        fn cab_action(command: &CabRequest) -> String {
            match command {
                $(CabRequest::$train { .. } => $local,)+
                $(CabRequest::$other { .. } => $global,)+
                CabRequest::LanguageCommand { source, .. } => match source {
                    LanguageSource::Text => "text_command",
                    LanguageSource::Voice => "voice_command",
                },
                CabRequest::ManualGoods { operation, .. } => {
                    let name = json!(operation);
                    return format!("manual_goods.{}", name.as_str().unwrap_or("unknown"));
                }
            }
            .into()
        }

        fn malformed_target<'a>(action: &str, local: Option<&'a str>) -> Option<&'a str> {
            match action {
                $($local)|+ => Some(local.unwrap_or("unselected")),
                $($global)|+ | "language_command" => Some("railway"),
                "manual_goods" => Some("shunter"),
                _ => None,
            }
        }
    };
}

cab_actions! {
    locomotive {
        Acquire => "acquire",
        Release => "release",
        Speed => "speed",
        Sand => "sand",
        CabDrive => "cab_drive",
        CabReverser => "cab_reverser",
        CabHorn => "cab_horn",
        CabAwsAcknowledge => "cab_aws_acknowledge",
        Heartbeat => "heartbeat",
    }
    railway {
        Start => "start",
        StartDrill => "start_drill",
        StartXo3Drill => "start_xo3_drill",
        RestartXo3 => "restart_xo3",
        TestStaleXo3Feedback => "test_stale_xo3_feedback",
        RestoreXo3Feedback => "restore_xo3_feedback",
        ReconnectXo3Jammed => "reconnect_xo3_jammed",
        ReconnectXo3Conflict => "reconnect_xo3_conflict",
        CorrectXo3Contacts => "correct_xo3_contacts",
        ClearXo3Jam => "clear_xo3_jam",
        AcknowledgeXo3WithLoss => "acknowledge_xo3_with_loss",
        AcknowledgeXo3WithRestart => "acknowledge_xo3_with_restart",
        AcknowledgeXo3 => "acknowledge_xo3",
        SetWeather => "set_weather",
        SetSeason => "set_season",
        SetOperatingDate => "set_operating_date",
        SetLayoutTime => "set_layout_time",
        SetClockHeld => "set_clock_held",
        SampleBrakeTest => "sample_brake_test",
        RetryBrakeTest => "retry_brake_test",
        InjectSessionFault => "inject_session_fault",
        SampleSessionRecovery => "sample_session_recovery",
        AcknowledgeSessionRecovery => "acknowledge_session_recovery",
        RestoreSignalProof => "restore_signal_proof",
        AcknowledgeSignalProof => "acknowledge_signal_proof",
        RestoreFeedback => "restore_feedback",
        RestoreSidingFeedback => "restore_siding_feedback",
        TestStaleSidingFeedback => "test_stale_siding_feedback",
        AcknowledgeSidingRecovery => "acknowledge_siding_recovery",
        ConfirmSeparationContact => "confirm_separation_contact",
        RecoupleSeparatedWagon => "recouple_separated_wagon",
        AcknowledgeSeparationRecovery => "acknowledge_separation_recovery",
        AcknowledgeBrakeRetest => "acknowledge_brake_retest",
        AcknowledgeDetector => "acknowledge_detector",
        RestorePointFeedback => "restore_point_feedback",
        AcknowledgePointProof => "acknowledge_point_proof",
        EmergencyStop => "emergency_stop",
        ResetEmergencyStop => "reset_emergency_stop",
        Reset => "reset",
        StartAwsDrill => "start_aws_drill",
    }
}

pub(super) fn observed(mut entry: Decision, live: &MaryportLive<'_, '_>, from: usize) -> Decision {
    let (initial, steps) = live.handover_history();
    for index in from..steps.len() {
        let prior = if index == 0 {
            initial
        } else {
            &steps[index - 1].state
        };
        entry = entry.transfers(Ownership::capture(prior), &steps[index].state);
    }
    entry.revision = live.revision();
    entry
}

pub(super) fn transfers(
    audit: &Audit,
    live: &MaryportLive<'_, '_>,
    from: usize,
    action: &'static str,
) {
    let entry = Decision::new("controller", action, "railway", live.revision());
    let entry = observed(entry, live, from);
    if !entry.transfers.is_empty() {
        audit.record(entry.result(true, "ownership_changed"));
    }
}

pub(super) fn cab(
    revision: usize,
    local_locomotive: Option<&str>,
    paired: Option<&str>,
    request: &Request,
    command: Option<&CabRequest>,
) -> Decision {
    let source = if local_locomotive.is_some() {
        "cab"
    } else {
        "phone"
    };
    let target = match request.locomotive.as_deref() {
        Some("passenger") => "passenger",
        Some("shunter") => "shunter",
        _ => "unknown",
    };
    let mut entry = Decision::new(source, "unknown", target, revision);
    entry.operator = paired.unwrap_or("unknown").into();
    let Some(command) = command else {
        if let Ok(tag) = serde_json::from_slice::<Tag>(&request.body)
            && let Some(default) = malformed_target(&tag.action, local_locomotive)
        {
            entry.action = tag.action;
            if request.locomotive.is_none() {
                entry.target = default.into();
            }
        }
        return entry;
    };
    entry.action = cab_action(command);
    if request.locomotive.is_none() {
        entry.target = match command {
            CabRequest::ManualGoods { .. } => "shunter",
            _ if super::locomotive_command(command) => local_locomotive.unwrap_or("unselected"),
            _ => "railway",
        }
        .into();
    }
    entry
}

pub(super) fn language(mut entry: Decision, reply: &LanguageReply) -> Decision {
    if let Some(intent) = &reply.intent {
        entry.target = match intent {
            Intent::ReserveRoute { route, .. } => route.clone(),
            Intent::Reverse { locomotive } => locomotive.clone(),
        };
    }
    let result = json!(reply.outcome);
    let reason = result["result"]
        .as_str()
        .or_else(|| result["type"].as_str())
        .expect("typed language outcome");
    let granted = matches!(
        reply.outcome,
        LiveLanguageOutcome::Validation(Interpretation::Control {
            result: ShuntingResult::Granted
        })
    );
    entry.result(granted, reason)
}

pub(super) fn outcome(entry: Decision, outcome: &Result<Outcome, String>) -> Decision {
    match outcome {
        Ok(outcome) => {
            let accepted = matches!(
                outcome,
                Outcome::Applied | Outcome::Acquired | Outcome::Released | Outcome::Disconnected
            );
            entry.result(
                accepted,
                json!(outcome).as_str().expect("typed cab outcome"),
            )
        }
        Err(message) => {
            // Only fixed controller messages may cross the redaction boundary.
            let reason = match message.as_str() {
                "This session has changed. Reload the cab state." => "stale_session",
                "Invalid cab identifier." => "invalid_identity",
                "Select a valid operating date from 2000 to 2099." => "invalid_date",
                "Select a layout time from 00:00 to 23:59." => "invalid_time",
                "The selected layout time falls in the missing spring hour on this date." => {
                    "missing_hour"
                }
                "The Maryport session has already started." => "already_started",
                "The Maryport session is not running." => "not_running",
                "Complete the current session first." => "incomplete_session",
                "The Maryport opening routes were not reconciled." => "opening_routes",
                _ => "command_rejected",
            };
            entry.result(false, reason)
        }
    }
}
