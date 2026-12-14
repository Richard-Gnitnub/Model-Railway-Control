//! Presentation cues projected from the observed virtual railway.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::handover::{
    HandoverEvent, HandoverState, HandoverStep, Outcome, RouteSignalProof, SignalAspect,
};

const START_MINUTE: u64 = 990;
const MINUTES_PER_TICK: u64 = 10;
const MINUTES_PER_DAY: u64 = 1_440;
const RECENT_CUES: usize = 24;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LayoutWeather {
    #[default]
    Clear,
    Rain,
    Fog,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LayoutLighting {
    Dawn,
    Day,
    Dusk,
    Night,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LayoutCueKind {
    Departure,
    Passing,
    Arrival,
    SignalClearance,
    SignalAtDanger,
    BrakeTest,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LayoutRadioPolicy {
    #[default]
    LegacyClearance,
    DriverAtDanger,
}

impl LayoutRadioPolicy {
    fn is_legacy(&self) -> bool {
        *self == Self::LegacyClearance
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LayoutCue {
    pub id: usize,
    pub sequence: usize,
    pub tick: u64,
    pub kind: LayoutCueKind,
    pub locomotive: String,
    pub block: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signal: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LayoutEffectsSnapshot {
    pub minute_of_day: u16,
    pub lighting: LayoutLighting,
    pub weather: LayoutWeather,
    #[serde(default, skip_serializing_if = "LayoutRadioPolicy::is_legacy")]
    pub radio_policy: LayoutRadioPolicy,
    pub cues: Vec<LayoutCue>,
}

/// The replay report retains the full cue history rather than the live window.
pub type LayoutEffectsReport = LayoutEffectsSnapshot;

pub(super) struct LayoutEffects {
    weather: LayoutWeather,
    radio_policy: LayoutRadioPolicy,
    reported_signals: BTreeSet<String>,
    cues: Vec<LayoutCue>,
    pub(super) weather_revision: usize,
}

impl Default for LayoutEffects {
    fn default() -> Self {
        Self {
            weather: LayoutWeather::default(),
            radio_policy: LayoutRadioPolicy::DriverAtDanger,
            reported_signals: BTreeSet::new(),
            cues: Vec::new(),
            weather_revision: 0,
        }
    }
}

impl LayoutEffects {
    pub(super) fn set_radio_policy(&mut self, radio_policy: LayoutRadioPolicy) {
        self.radio_policy = radio_policy;
    }

    pub(super) fn set_weather(&mut self, weather: LayoutWeather) -> bool {
        if self.weather == weather {
            return false;
        }
        self.weather = weather;
        self.weather_revision += 1;
        true
    }

    pub(super) fn snapshot(&self, tick: u64) -> LayoutEffectsSnapshot {
        self.snapshot_from(tick, self.cues.len().saturating_sub(RECENT_CUES))
    }

    pub(super) fn report(&self, tick: u64) -> LayoutEffectsReport {
        self.snapshot_from(tick, 0)
    }

    fn snapshot_from(&self, tick: u64, start: usize) -> LayoutEffectsSnapshot {
        let cycle = MINUTES_PER_DAY / MINUTES_PER_TICK;
        let minute = (START_MINUTE + (tick % cycle) * MINUTES_PER_TICK) % MINUTES_PER_DAY;
        let lighting = match minute {
            300..420 => LayoutLighting::Dawn,
            420..1080 => LayoutLighting::Day,
            1080..1200 => LayoutLighting::Dusk,
            _ => LayoutLighting::Night,
        };
        LayoutEffectsSnapshot {
            minute_of_day: u16::try_from(minute).expect("clock minute fits in u16"),
            lighting,
            weather: self.weather,
            radio_policy: self.radio_policy,
            cues: self.cues[start..].to_vec(),
        }
    }

    pub(super) fn observe(
        &mut self,
        previous: &HandoverState,
        step: &HandoverStep,
        event: &HandoverEvent,
    ) {
        match self.radio_policy {
            LayoutRadioPolicy::LegacyClearance => self.observe_legacy_clearances(previous, step),
            LayoutRadioPolicy::DriverAtDanger => self.observe_danger_reports(step),
        }
        for train in &step.state.railway.locomotives {
            let old = previous
                .railway
                .locomotives
                .iter()
                .find(|old| old.id == train.id)
                .expect("same locomotives throughout a session");
            let kind = if train.speed_mm_per_tick > 0 {
                if old.speed_mm_per_tick == 0 {
                    Some(LayoutCueKind::Departure)
                } else if old.block != train.block {
                    Some(LayoutCueKind::Passing)
                } else {
                    None
                }
            } else if old.active_route.is_some() && train.active_route.is_none() {
                Some(LayoutCueKind::Arrival)
            } else {
                None
            };
            if let Some(kind) = kind {
                self.push(step, kind, &train.id, &train.block, None);
            }
        }
        // Applied coupling already proves standstill, contact and retained
        // locks. The cue requests a brake test for the newly coupled consist.
        if let HandoverEvent::CoupleWagon { locomotive } = event
            && step.outcome == Some(Outcome::Applied)
        {
            let train = step
                .state
                .railway
                .locomotives
                .iter()
                .find(|train| train.id == *locomotive)
                .expect("successful coupling identifies a locomotive");
            self.push(
                step,
                LayoutCueKind::BrakeTest,
                locomotive,
                &train.block,
                None,
            );
        }
    }

    // The legacy projection remains available to reproduce earlier recordings.
    fn observe_legacy_clearances(&mut self, previous: &HandoverState, step: &HandoverStep) {
        for signal in &step.state.route_signals {
            if signal.aspect == SignalAspect::Green
                && !signal.restricted
                && !previous.route_signals.iter().any(|old| {
                    old.id == signal.id && old.aspect == SignalAspect::Green && !old.restricted
                })
            {
                self.push(
                    step,
                    LayoutCueKind::SignalClearance,
                    &signal.locomotive,
                    &signal.approach_block,
                    Some(&signal.id),
                );
            }
        }
    }

    fn observe_danger_reports(&mut self, step: &HandoverStep) {
        let state = &step.state;
        for signal in &state.route_signals {
            if signal.proof == RouteSignalProof::Ready {
                self.reported_signals.remove(&signal.id);
            }
            if signal.proof != RouteSignalProof::FeedbackLost
                || signal.aspect != SignalAspect::Red
                || !signal.holds_movement
                || self.reported_signals.contains(&signal.id)
            {
                continue;
            }
            let stopped_at_approach = state.railway.locomotives.iter().any(|train| {
                train.id == signal.locomotive
                    && train.active_route.as_deref() == Some(&signal.route)
                    && train.block == signal.approach_block
                    && train.speed_mm_per_tick == 0
            });
            let stopped_demand = state
                .leases
                .get(&signal.locomotive)
                .is_some_and(|lease| lease.requested_speed_mm_per_tick == 0);
            let approach_locked = [&signal.approach_block, &signal.protected_block]
                .into_iter()
                .all(|block| {
                    state
                        .railway
                        .locks
                        .get(&format!("block:{block}"))
                        .is_some_and(|lock| {
                            lock.locomotive == signal.locomotive && lock.route == signal.route
                        })
                });
            if stopped_at_approach && stopped_demand && approach_locked {
                self.reported_signals.insert(signal.id.clone());
                self.push(
                    step,
                    LayoutCueKind::SignalAtDanger,
                    &signal.locomotive,
                    &signal.approach_block,
                    Some(&signal.id),
                );
            }
        }
    }

    fn push(
        &mut self,
        step: &HandoverStep,
        kind: LayoutCueKind,
        locomotive: &str,
        block: &str,
        signal: Option<&str>,
    ) {
        self.cues.push(LayoutCue {
            id: self.cues.len() + 1,
            sequence: step.sequence,
            tick: step.state.railway.tick,
            kind,
            locomotive: locomotive.to_owned(),
            block: block.to_owned(),
            signal: signal.map(str::to_owned),
        });
    }
}
