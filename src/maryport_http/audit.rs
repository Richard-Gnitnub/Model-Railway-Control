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
        // A malformed value can still identify a known cab operation.
        if let Ok(tag) = serde_json::from_slice::<Tag>(&request.body)
            && matches!(
                tag.action.as_str(),
                "acquire"
                    | "release"
                    | "speed"
                    | "sand"
                    | "cab_drive"
                    | "cab_reverser"
                    | "cab_horn"
                    | "cab_aws_acknowledge"
                    | "heartbeat"
                    | "emergency_stop"
            )
        {
            entry.action = tag.action;
        }
        return entry;
    };
    entry.action = match command {
        CabRequest::EmergencyStop { .. } => "emergency_stop".into(),
        CabRequest::ManualGoods { operation, .. } => {
            format!("manual_goods.{}", json!(operation).as_str().unwrap())
        }
        _ => {
            serde_json::from_slice::<Tag>(&request.body)
                .expect("decoded cab action")
                .action
        }
    };
    if request.locomotive.is_none() {
        entry.target = match command {
            CabRequest::ManualGoods { .. } => "shunter",
            _ if super::locomotive_command(command) => local_locomotive.unwrap_or("unselected"),
            _ => "railway",
        }
        .into();
    }
    if let CabRequest::LanguageCommand { source, .. } = command {
        entry.action = match source {
            LanguageSource::Text => "text_command",
            LanguageSource::Voice => "voice_command",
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
