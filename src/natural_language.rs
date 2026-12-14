//! Validate whole text commands before submitting typed intents to the simulator.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::{
    passing_loop::RouteRequest,
    shunting::{
        ShuntingCommand, ShuntingEvent, ShuntingLocomotive, ShuntingResult, ShuntingState,
        ShuntingTrack, Simulation, with_simulation,
    },
    validate_schema_version, verify_replay,
};

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct NaturalLanguageScenario {
    pub schema_version: u32,
    pub natural_language: ShuntingTrack,
    pub locomotives: Vec<ShuntingLocomotive>,
    pub operators: Vec<String>,
    pub events: Vec<NaturalLanguageEvent>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum NaturalLanguageEvent {
    Command {
        operator: String,
        observed_sequence: usize,
        text: String,
    },
    InterpretationUnavailable {
        operator: String,
        observed_sequence: usize,
        text: String,
    },
    Tick {},
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Intent {
    ReserveRoute { locomotive: String, route: String },
    Reverse { locomotive: String },
}

impl Intent {
    fn shunting_event(&self) -> ShuntingEvent {
        match self {
            Self::ReserveRoute { locomotive, route } => ShuntingEvent::ReserveRoutes {
                requests: vec![RouteRequest {
                    locomotive: locomotive.clone(),
                    route: route.clone(),
                }],
            },
            Self::Reverse { locomotive } => ShuntingEvent::Reverse {
                locomotive: locomotive.clone(),
            },
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Outcome {
    Unauthorized,
    StaleContext,
    Unsupported,
    Ambiguous,
    UnknownLocomotive,
    UnknownRoute,
    ProviderUnavailable,
    Control { result: ShuntingResult },
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct NaturalLanguageStep {
    pub sequence: usize,
    pub intent: Option<Intent>,
    pub outcome: Option<Outcome>,
    pub commands: Vec<ShuntingCommand>,
    pub acknowledgements: Vec<ShuntingCommand>,
    pub state: ShuntingState,
}

impl NaturalLanguageStep {
    fn without_intent(sequence: usize, outcome: Option<Outcome>, state: ShuntingState) -> Self {
        Self {
            sequence,
            intent: None,
            outcome,
            commands: Vec::new(),
            acknowledgements: Vec::new(),
            state,
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct NaturalLanguageReport {
    pub scenario: NaturalLanguageScenario,
    pub initial: ShuntingState,
    pub steps: Vec<NaturalLanguageStep>,
}

pub fn simulate_natural_language(
    scenario: NaturalLanguageScenario,
) -> Result<NaturalLanguageReport, String> {
    validate_schema_version(scenario.schema_version)?;
    let mut operators = BTreeSet::new();
    for operator in &scenario.operators {
        if operator.trim().is_empty() || !operators.insert(operator.as_str()) {
            return Err(format!("blank or duplicate operator ID: {operator:?}"));
        }
    }

    let (initial, steps) = with_simulation(
        &scenario.natural_language,
        &scenario.locomotives,
        |mut simulation| {
            let initial = simulation.state();
            let steps = scenario
                .events
                .iter()
                .enumerate()
                .map(|(index, event)| {
                    apply_event(&mut simulation, &scenario, &operators, index + 1, event)
                })
                .collect();
            (initial, steps)
        },
    )?;
    Ok(NaturalLanguageReport {
        scenario,
        initial,
        steps,
    })
}

pub fn replay_natural_language(
    recorded: &NaturalLanguageReport,
) -> Result<NaturalLanguageReport, String> {
    let reproduced = simulate_natural_language(recorded.scenario.clone())?;
    verify_replay(
        &recorded.initial,
        &recorded.steps,
        &reproduced.initial,
        &reproduced.steps,
    )?;
    Ok(reproduced)
}

fn apply_event(
    simulation: &mut Simulation<'_>,
    scenario: &NaturalLanguageScenario,
    operators: &BTreeSet<&str>,
    sequence: usize,
    event: &NaturalLanguageEvent,
) -> NaturalLanguageStep {
    let (operator, observed_sequence, text) = match event {
        NaturalLanguageEvent::Command {
            operator,
            observed_sequence,
            text,
        }
        | NaturalLanguageEvent::InterpretationUnavailable {
            operator,
            observed_sequence,
            text,
        } => (operator, *observed_sequence, text),
        NaturalLanguageEvent::Tick {} => {
            simulation.advance_tick();
            return NaturalLanguageStep::without_intent(sequence, None, simulation.state());
        }
    };

    let interpretation = validate_context(
        operators.contains(operator.as_str()),
        observed_sequence,
        sequence - 1,
    )
    .and_then(|()| {
        if matches!(
            event,
            NaturalLanguageEvent::InterpretationUnavailable { .. }
        ) {
            return Err(Outcome::ProviderUnavailable);
        }
        interpret(text, &scenario.locomotives, &scenario.natural_language, &[])
    });
    let intent = match interpretation {
        Ok(intent) => intent,
        Err(outcome) => {
            return NaturalLanguageStep::without_intent(
                sequence,
                Some(outcome),
                simulation.state(),
            );
        }
    };

    let applied = simulation.apply(sequence, &intent.shunting_event());
    // Each supported intent submits exactly one request through the shared control path.
    let result = applied.decisions[0].result;
    NaturalLanguageStep {
        sequence,
        intent: Some(intent),
        outcome: Some(Outcome::Control { result }),
        commands: applied.commands,
        acknowledgements: applied.acknowledgements,
        state: applied.state,
    }
}

pub(crate) fn validate_context(
    authorized: bool,
    observed_sequence: usize,
    current_sequence: usize,
) -> Result<(), Outcome> {
    if !authorized {
        return Err(Outcome::Unauthorized);
    }
    if observed_sequence != current_sequence {
        return Err(Outcome::StaleContext);
    }
    Ok(())
}

pub(crate) fn interpret(
    text: &str,
    locomotives: &[ShuntingLocomotive],
    track: &ShuntingTrack,
    route_aliases: &[(&str, &str)],
) -> Result<Intent, Outcome> {
    let text = text.trim_ascii().to_ascii_lowercase();
    let text = text.strip_suffix('.').unwrap_or(&text);
    let words: Vec<_> = text.split_ascii_whitespace().collect();
    let words = words
        .strip_prefix(&["please"])
        .or_else(|| {
            if route_aliases.is_empty() {
                None
            } else {
                words.strip_prefix(&["please,"])
            }
        })
        .unwrap_or(&words);
    let (locomotive, route) = match words {
        ["send" | "move", locomotive, "via", route]
        | ["send" | "move", "train", locomotive, "via", route]
        | ["send" | "move", locomotive, "via", "route", route]
        | ["send" | "move", "train", locomotive, "via", "route", route] => {
            (*locomotive, Some(*route))
        }
        ["reverse", locomotive] | ["reverse", "train", locomotive] => (*locomotive, None),
        ["send" | "move", selector @ ..] if !route_aliases.is_empty() => {
            let (locomotive, route) = explicit_route_alias(selector, route_aliases, track)?;
            (locomotive, Some(route))
        }
        _ => return Err(Outcome::Unsupported),
    };
    if !valid_selector(locomotive) || route.is_some_and(|route| !valid_selector(route)) {
        return Err(Outcome::Unsupported);
    }

    let locomotive = resolve(
        locomotive,
        locomotives.iter().map(|train| train.id.as_str()),
        Outcome::UnknownLocomotive,
    )?;
    match route {
        Some(route) => {
            let route = route_aliases
                .iter()
                .find_map(|(spoken, canonical)| (*spoken == route).then_some(*canonical))
                .unwrap_or(route);
            let route = resolve(
                route,
                track.routes.iter().map(|route| route.id.as_str()),
                Outcome::UnknownRoute,
            )?;
            Ok(Intent::ReserveRoute { locomotive, route })
        }
        None => Ok(Intent::Reverse { locomotive }),
    }
}

fn explicit_route_alias<'a>(
    selector: &[&'a str],
    aliases: &[(&str, &'a str)],
    track: &ShuntingTrack,
) -> Result<(&'a str, &'a str), Outcome> {
    let (locomotive, route) = match selector {
        ["train", locomotive, "via", route @ ..] | [locomotive, "via", route @ ..] => {
            (*locomotive, route)
        }
        _ => return Err(Outcome::Unsupported),
    };
    let route = route.strip_prefix(&["route"]).unwrap_or(route);
    if route.contains(&"or")
        && route.split(|word| *word == "or").all(|choice| {
            let choice = choice.strip_prefix(&["route"]).unwrap_or(choice);
            aliases
                .iter()
                .any(|(spoken, _)| spoken.split_ascii_whitespace().eq(choice.iter().copied()))
                || matches!(choice, [name] if track.routes.iter().any(|route| route.id == *name))
        })
    {
        return Err(Outcome::Ambiguous);
    }
    let mut matches = aliases.iter().filter_map(|(spoken, canonical)| {
        spoken
            .split_ascii_whitespace()
            .eq(route.iter().copied())
            .then_some(*canonical)
    });
    let canonical = matches.next().ok_or(Outcome::Unsupported)?;
    if matches.next().is_some() {
        return Err(Outcome::Ambiguous);
    }
    Ok((locomotive, canonical))
}

fn valid_selector(selector: &str) -> bool {
    selector
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn resolve<'a>(
    selector: &str,
    candidates: impl Iterator<Item = &'a str>,
    unknown: Outcome,
) -> Result<String, Outcome> {
    let mut matches = candidates.filter(|candidate| candidate.eq_ignore_ascii_case(selector));
    let identifier = matches.next().ok_or(unknown)?;
    if matches.next().is_some() {
        return Err(Outcome::Ambiguous);
    }
    Ok(identifier.to_owned())
}
