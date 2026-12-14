//! Presentation cues projected from the observed virtual railway.

use serde::{Deserialize, Serialize};

use crate::handover::{HandoverEvent, HandoverState, HandoverStep, Outcome, SignalAspect};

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
    BrakeTest,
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
    pub cues: Vec<LayoutCue>,
}

/// The replay report retains the full cue history rather than the live window.
pub type LayoutEffectsReport = LayoutEffectsSnapshot;

#[derive(Default)]
pub(super) struct LayoutEffects {
    weather: LayoutWeather,
    cues: Vec<LayoutCue>,
    pub(super) weather_revision: usize,
}

impl LayoutEffects {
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
            cues: self.cues[start..].to_vec(),
        }
    }

    pub(super) fn observe(
        &mut self,
        previous: &HandoverState,
        step: &HandoverStep,
        event: &HandoverEvent,
    ) {
        for signal in &step.state.route_signals {
            // The controller reports green only when the route, point positions
            // and fresh block feedback are proved.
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
