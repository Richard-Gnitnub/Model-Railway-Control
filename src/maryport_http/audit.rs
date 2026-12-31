//! Only a successfully decoded cab command can supply an action tag.
use model_railway_control::{
    command_audit::{Audit, Ownership},
    maryport_live::{LanguageReply, LanguageSource},
    natural_language::Intent,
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
    live: &MaryportLive<'_, '_>,
    local: bool,
    paired: Option<&str>,
    request: &Request,
    command: Option<&CabRequest>,
) -> Decision {
    let source = if local { "cab" } else { "phone" };
    let mut entry = Decision::new(source, "unknown", "railway", live.revision());
    entry.operator = paired.unwrap_or("unknown").into();
    let Some(command) = command else {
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
    entry.target = match request.locomotive.as_deref() {
        Some("passenger") => "passenger",
        Some("shunter") => "shunter",
        Some(_) => "unknown",
        None if matches!(command, CabRequest::ManualGoods { .. }) => "shunter",
        None if super::locomotive_command(command) && local => live.cab_locomotive(),
        None if super::locomotive_command(command) => "unselected",
        None => "railway",
    }
    .into();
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
    entry.result(reason == "granted", reason)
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
            let reason = match message.as_str() {
                "This session has changed. Reload the cab state." => "stale_session",
                "Invalid cab identifier." => "invalid_identity",
                _ => "session_conflict",
            };
            entry.result(false, reason)
        }
    }
}
