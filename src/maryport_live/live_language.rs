//! Dispatch a validated text or voice transcript against the live timetable.

use serde::{Deserialize, Serialize};

use crate::{
    maryport_schedule::{
        MovementKind, PASSENGER_DOWN, PASSENGER_UP, SIDING_TO_HEADSHUNT, TO_HEADSHUNT, TO_SIDING,
    },
    natural_language::{Intent, Outcome as InterpretationOutcome, interpret, validate_context},
    shunting::ShuntingResult,
};

use super::{LiveStatus, MaryportLive, OperatingSessionInput, valid_cab_client};

const ROUTE_ALIASES: &[(&str, &str)] = &[
    ("up main", PASSENGER_UP),
    ("down main", PASSENGER_DOWN),
    ("headshunt", TO_HEADSHUNT),
    ("goods siding", TO_SIDING),
    ("siding to headshunt", SIDING_TO_HEADSHUNT),
];

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LanguageSource {
    Text,
    Voice,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LanguageReply {
    pub intent: Option<Intent>,
    pub outcome: LiveLanguageOutcome,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum LiveLanguageOutcome {
    Validation(InterpretationOutcome),
    Refused(LiveLanguageRefusal),
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum LiveLanguageRefusal {
    Disabled,
    SessionNotRunning,
    NotBooked,
    MovementNotReady,
    TimetableControlled,
}

impl From<InterpretationOutcome> for LiveLanguageOutcome {
    fn from(outcome: InterpretationOutcome) -> Self {
        Self::Validation(outcome)
    }
}

impl From<LiveLanguageRefusal> for LiveLanguageOutcome {
    fn from(outcome: LiveLanguageRefusal) -> Self {
        Self::Refused(outcome)
    }
}

impl LanguageReply {
    fn refused(outcome: impl Into<LiveLanguageOutcome>) -> Self {
        Self {
            intent: None,
            outcome: outcome.into(),
        }
    }
}

impl MaryportLive<'_, '_> {
    /// Dispatch a request submitted by an operator authenticated by the transport.
    pub fn language_command(
        &mut self,
        run_id: u64,
        client: &str,
        observed_revision: usize,
        source: LanguageSource,
        text: &str,
    ) -> LanguageReply {
        if !valid_cab_client(client) {
            return LanguageReply::refused(InterpretationOutcome::Unauthorized);
        }
        if run_id != self.run_id {
            return LanguageReply::refused(InterpretationOutcome::StaleContext);
        }
        if !self.live_language {
            return LanguageReply::refused(LiveLanguageRefusal::Disabled);
        }

        let reply = self.evaluate_language(observed_revision, text);
        self.operating_inputs
            .push(OperatingSessionInput::LanguageCommand {
                client: client.to_owned(),
                observed_revision,
                source,
                text: text.to_owned(),
                reply: reply.clone(),
            });
        reply
    }

    fn evaluate_language(&mut self, observed_revision: usize, text: &str) -> LanguageReply {
        let intent =
            match validate_context(true, observed_revision, self.revision()).and_then(|()| {
                interpret(
                    text,
                    &self.scenario.locomotives,
                    &self.scenario.handover,
                    ROUTE_ALIASES,
                )
            }) {
                Ok(intent) => intent,
                Err(outcome) => return LanguageReply::refused(outcome),
            };

        let outcome = if self.status != LiveStatus::Running {
            LiveLanguageRefusal::SessionNotRunning.into()
        } else {
            match &intent {
                Intent::ReserveRoute { locomotive, route } => {
                    self.request_booked_route(locomotive, route)
                }
                Intent::Reverse { .. } => LiveLanguageRefusal::TimetableControlled.into(),
            }
        };
        LanguageReply {
            intent: Some(intent),
            outcome,
        }
    }

    fn request_booked_route(&mut self, locomotive: &str, route: &str) -> LiveLanguageOutcome {
        let timetable = self
            .operating_timetable
            .as_ref()
            .expect("signalled timetable");
        let Some((index, movement)) = timetable
            .next_booked(locomotive)
            .filter(|(_, movement)| movement.route == route)
        else {
            return LiveLanguageRefusal::NotBooked.into();
        };
        // Shunting sequences may need to turn the locomotive or uncouple stock
        // before a route can be tried. Those operations stay with the timetable.
        if movement.kind != MovementKind::Running {
            return LiveLanguageRefusal::TimetableControlled.into();
        }
        let tick = self.state().railway.tick;
        let owner = self.state().leases[locomotive].owner;
        if !timetable.ready_for_request(index, tick, owner) {
            return LiveLanguageRefusal::MovementNotReady.into();
        }

        let result = self
            .dispatch_operating_move(&movement)
            .expect("one booked route request");
        if result == ShuntingResult::Granted {
            self.operating_timetable
                .as_mut()
                .expect("signalled timetable")
                .dispatched(index, tick, result);
            self.activity = "Booked route granted by the Maryport interlocking.";
        }
        InterpretationOutcome::Control { result }.into()
    }
}
