//! Presentation cues projected from the observed virtual railway.

mod calendar;

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::handover::{
    HandoverEvent, HandoverState, HandoverStep, Outcome, RouteSignalProof, SidingDetectorOccupancy,
    SignalAspect,
};
use crate::maryport_schedule::{GOODS_SIDING, HEADSHUNT, SHUNTER};

use super::{MaryportLive, OperatingSessionInput};
use calendar::Calendar;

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
pub enum LayoutSeason {
    Spring,
    Summer,
    Autumn,
    Winter,
}

/// Minutes after local midnight. First and last light are civil twilight.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LayoutDaylight {
    pub season: LayoutSeason,
    pub first_light: u16,
    pub sunrise: u16,
    pub sunset: u16,
    pub last_light: u16,
}

impl LayoutSeason {
    fn preset_date(self) -> &'static str {
        match self {
            Self::Spring => "2026-03-21",
            Self::Summer => "2026-06-21",
            Self::Autumn => "2026-09-21",
            Self::Winter => "2026-12-21",
        }
    }

    fn daylight(self) -> LayoutDaylight {
        // Maryport, 21 March, June, September and December. Local GMT/BST is
        // already included. https://sunrisealmanac.com/uk/england/maryport/2026/
        let at = |hour: u16, minute: u16| hour * 60 + minute;
        let (first_light, sunrise, sunset, last_light) = match self {
            Self::Spring => (at(5, 38), at(6, 14), at(18, 29), at(19, 5)),
            Self::Summer => (at(3, 39), at(4, 37), at(21, 55), at(22, 52)),
            Self::Autumn => (at(6, 21), at(6, 58), at(19, 15), at(19, 51)),
            Self::Winter => (at(7, 50), at(8, 35), at(15, 49), at(16, 34)),
        };
        LayoutDaylight {
            season: self,
            first_light,
            sunrise,
            sunset,
            last_light,
        }
    }
}

impl LayoutDaylight {
    fn lighting_at(self, minute: u16) -> LayoutLighting {
        if minute < self.first_light || minute >= self.last_light {
            LayoutLighting::Night
        } else if minute < self.sunrise {
            LayoutLighting::Dawn
        } else if minute < self.sunset {
            LayoutLighting::Day
        } else {
            LayoutLighting::Dusk
        }
    }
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
    WagonSetOut,
    TrainSeparation,
    WagonPickup,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LayoutRadioPolicy {
    #[default]
    LegacyClearance,
    DriverAtDanger,
    DriverAtDangerAndSetOut,
    /// Baseline R13 clock and conditions without adding audio or detector events.
    WeatherOnly,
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
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub clock_held: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operating_date: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub utc_offset_minutes: Option<i16>,
    /// On a clock-change day the sunrise offset can differ from the current offset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daylight_offset_minutes: Option<i16>,
    pub lighting: LayoutLighting,
    pub weather: LayoutWeather,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daylight: Option<LayoutDaylight>,
    #[serde(default, skip_serializing_if = "LayoutRadioPolicy::is_legacy")]
    pub radio_policy: LayoutRadioPolicy,
    pub cues: Vec<LayoutCue>,
}

/// The replay report retains the full cue history rather than the live window.
pub type LayoutEffectsReport = LayoutEffectsSnapshot;

enum LayoutClock {
    Legacy(Option<LayoutSeason>),
    Dated(Calendar),
}

pub(super) struct LayoutEffects {
    weather: LayoutWeather,
    clock: LayoutClock,
    radio_policy: LayoutRadioPolicy,
    reported_signals: BTreeSet<String>,
    pending_wagon_set_out: bool,
    cues: Vec<LayoutCue>,
    pub(super) revision: usize,
}

impl Default for LayoutEffects {
    fn default() -> Self {
        Self {
            weather: LayoutWeather::default(),
            clock: LayoutClock::Dated(Calendar::default()),
            radio_policy: LayoutRadioPolicy::DriverAtDangerAndSetOut,
            reported_signals: BTreeSet::new(),
            pending_wagon_set_out: false,
            cues: Vec::new(),
            revision: 0,
        }
    }
}

impl MaryportLive<'_, '_> {
    pub(super) fn set_season(&mut self, season: LayoutSeason) -> Result<Outcome, String> {
        let tick = self.state().railway.tick;
        let Some(effects) = &mut self.layout_effects else {
            return Ok(Outcome::NoAuthority);
        };
        let changed = match &mut effects.clock {
            LayoutClock::Legacy(None) => return Ok(Outcome::NoAuthority),
            LayoutClock::Legacy(Some(current)) => std::mem::replace(current, season) != season,
            LayoutClock::Dated(calendar) => calendar.set_date(season.preset_date(), tick)?,
        };
        if changed {
            effects.revision += 1;
            self.operating_inputs
                .push(OperatingSessionInput::SetSeason { season });
        }
        Ok(Outcome::Applied)
    }

    pub(super) fn clock_input(&mut self, input: OperatingSessionInput) -> Result<Outcome, String> {
        let tick = self.state().railway.tick;
        let Some(effects) = &mut self.layout_effects else {
            return Ok(Outcome::NoAuthority);
        };
        let LayoutClock::Dated(calendar) = &mut effects.clock else {
            return Ok(Outcome::NoAuthority);
        };
        let changed = match &input {
            OperatingSessionInput::SetOperatingDate { date } => calendar.set_date(date, tick)?,
            OperatingSessionInput::SetLayoutTime { minute_of_day } => {
                calendar.set_time(*minute_of_day, tick)?
            }
            OperatingSessionInput::SetClockHeld { held } => calendar.set_held(*held, tick),
            _ => return Err("Invalid layout clock input.".to_owned()),
        };
        if changed {
            effects.revision += 1;
            self.operating_inputs.push(input);
        }
        Ok(Outcome::Applied)
    }
}

impl LayoutEffects {
    pub(super) fn automatic(sound: bool) -> Self {
        let mut effects = if sound {
            Self::default()
        } else {
            Self::weather_only()
        };
        effects.clock = LayoutClock::Dated(Calendar::timetable());
        effects
    }

    pub(super) fn weather_only() -> Self {
        Self {
            radio_policy: LayoutRadioPolicy::WeatherOnly,
            ..Self::default()
        }
    }

    pub(super) fn sound_enabled(&self) -> bool {
        self.radio_policy != LayoutRadioPolicy::WeatherOnly
    }

    pub(super) fn prepare_clock_for_replay(&mut self, saved: &LayoutEffectsReport) {
        // Select the original clock model. Rebuild dates and times only from inputs.
        if saved.operating_date.is_none() {
            self.clock = LayoutClock::Legacy(saved.daylight.map(|_| LayoutSeason::Spring));
        }
    }

    pub(super) fn set_radio_policy(&mut self, radio_policy: LayoutRadioPolicy) {
        self.radio_policy = radio_policy;
    }

    pub(super) fn reports_wagon_set_out(&self) -> bool {
        self.radio_policy == LayoutRadioPolicy::DriverAtDangerAndSetOut
    }

    pub(super) fn set_weather(&mut self, weather: LayoutWeather) -> bool {
        if self.weather == weather {
            return false;
        }
        self.weather = weather;
        self.revision += 1;
        true
    }

    pub(super) fn snapshot(&self, tick: u64) -> LayoutEffectsSnapshot {
        self.snapshot_from(tick, self.cues.len().saturating_sub(RECENT_CUES))
    }

    pub(super) fn report(&self, tick: u64) -> LayoutEffectsReport {
        self.snapshot_from(tick, 0)
    }

    fn snapshot_from(&self, tick: u64, start: usize) -> LayoutEffectsSnapshot {
        let mut operating_date = None;
        let mut utc_offset_minutes = None;
        let mut daylight_offset_minutes = None;
        let (minute_of_day, daylight, clock_held) = match &self.clock {
            LayoutClock::Dated(calendar) => {
                let (date, minute, offset, times, noon_offset) = calendar.local_time(tick);
                operating_date = Some(date);
                utc_offset_minutes = Some(offset);
                daylight_offset_minutes = Some(noon_offset);
                (minute, Some(times), calendar.held())
            }
            LayoutClock::Legacy(season) => {
                let cycle = MINUTES_PER_DAY / MINUTES_PER_TICK;
                let minute = (START_MINUTE + (tick % cycle) * MINUTES_PER_TICK) % MINUTES_PER_DAY;
                let minute = u16::try_from(minute).expect("clock minute fits in u16");
                (minute, season.map(LayoutSeason::daylight), false)
            }
        };
        let lighting = match daylight {
            Some(times) => times.lighting_at(minute_of_day),
            // Preserve the fixed clock bands of recordings made before seasons.
            None => match minute_of_day {
                300..420 => LayoutLighting::Dawn,
                420..1080 => LayoutLighting::Day,
                1080..1200 => LayoutLighting::Dusk,
                _ => LayoutLighting::Night,
            },
        };
        LayoutEffectsSnapshot {
            minute_of_day,
            clock_held,
            operating_date,
            utc_offset_minutes,
            daylight_offset_minutes,
            lighting,
            weather: self.weather,
            daylight,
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
            LayoutRadioPolicy::WeatherOnly => return,
            LayoutRadioPolicy::LegacyClearance => self.observe_legacy_clearances(previous, step),
            LayoutRadioPolicy::DriverAtDanger | LayoutRadioPolicy::DriverAtDangerAndSetOut => {
                self.observe_danger_reports(step);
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
        if self.reports_wagon_set_out() {
            self.observe_wagon_set_out(step, event);
        }
    }

    fn observe_wagon_set_out(&mut self, step: &HandoverStep, event: &HandoverEvent) {
        if step.outcome != Some(Outcome::Applied) {
            return;
        }
        match event {
            HandoverEvent::UncoupleWagon { locomotive } if locomotive == SHUNTER => {
                self.pending_wagon_set_out = true;
            }
            HandoverEvent::CoupleWagon { locomotive }
            | HandoverEvent::TrainSeparated { locomotive }
                if locomotive == SHUNTER =>
            {
                self.pending_wagon_set_out = false;
            }
            HandoverEvent::SidingDetectorSample {
                block,
                reported: SidingDetectorOccupancy::Occupied,
                sample_id,
            } if self.pending_wagon_set_out
                && block == GOODS_SIDING
                && verified_wagon_set_out(&step.state, *sample_id) =>
            {
                self.pending_wagon_set_out = false;
                self.push(step, LayoutCueKind::WagonSetOut, SHUNTER, HEADSHUNT, None);
            }
            _ => {}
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

fn verified_wagon_set_out(state: &HandoverState, sample_id: u64) -> bool {
    let railway = &state.railway;
    let stopped = railway.locomotives.iter().any(|train| {
        train.id == SHUNTER
            && train.block == HEADSHUNT
            && train.active_route.is_none()
            && train.speed_mm_per_tick == 0
    }) && railway.occupancy.get(HEADSHUNT).and_then(Option::as_deref)
        == Some(SHUNTER)
        && state
            .leases
            .get(SHUNTER)
            .is_some_and(|lease| lease.requested_speed_mm_per_tick == 0);
    let wagon_parked = railway.wagon.as_ref().is_some_and(|wagon| {
        wagon.attached_to.is_none()
            && wagon.block.as_deref() == Some(GOODS_SIDING)
            && railway
                .occupancy
                .get(GOODS_SIDING)
                .and_then(Option::as_deref)
                == Some(wagon.id.as_str())
    });
    let siding_proved = state.siding_detector.as_ref().is_some_and(|sample| {
        sample.block == GOODS_SIDING
            && sample.sample_id == sample_id
            && sample.reported == SidingDetectorOccupancy::Occupied
            && !sample.disagreement
    }) && state
        .detector_hold
        .as_ref()
        .is_none_or(|hold| hold.block != GOODS_SIDING && hold.block != HEADSHUNT);
    stopped && wagon_parked && siding_proved && railway.train_separation.is_none()
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use crate::handover::{DetectorHold, DetectorStatus, HandoverScenario, Session, with_session};
    use crate::maryport_schedule::SIDING_TO_HEADSHUNT;
    use crate::shunting::TrainSeparationObservation;

    use super::super::{MaryportPilot, with_maryport_live_environment};
    use super::*;

    #[test]
    fn maryport_light_changes_at_each_local_minute_boundary() {
        use LayoutLighting::{Dawn, Day, Dusk, Night};
        use LayoutSeason::{Autumn, Spring, Summer, Winter};

        for (season, times) in [
            (Spring, [338, 374, 1109, 1145]),
            (Summer, [219, 277, 1315, 1372]),
            (Autumn, [381, 418, 1155, 1191]),
            (Winter, [470, 515, 949, 994]),
        ] {
            let light = season.daylight();
            assert_eq!(light.lighting_at(0), Night);
            let changes = [(Night, Dawn), (Dawn, Day), (Day, Dusk), (Dusk, Night)];
            for (minute, (before, after)) in times.into_iter().zip(changes) {
                assert_eq!(light.lighting_at(minute - 1), before);
                assert_eq!(light.lighting_at(minute), after);
            }
        }
    }

    fn withdrawal_recording() -> Result<HandoverScenario, String> {
        with_maryport_live_environment(
            1,
            None,
            Some(MaryportPilot::SignalledTimetable),
            false,
            |live| {
                live.start(false)?;
                let mut now = Instant::now();
                for _ in 0..100 {
                    now += Duration::from_millis(100);
                    live.tick(now);
                    if live.arrived(SHUNTER, HEADSHUNT) && live.wagon_parked_in_siding() {
                        return Ok(live.operating_session_report().unwrap().handover.scenario);
                    }
                }
                Err("The shunter did not finish the set-out withdrawal.".to_owned())
            },
        )
    }

    fn apply_observed(
        effects: &mut LayoutEffects,
        session: &mut Session<'_>,
        event: &HandoverEvent,
    ) -> HandoverStep {
        let previous = session.state();
        let step = session.apply(event);
        effects.observe(&previous, &step, event);
        step
    }

    #[test]
    fn wagon_radio_requires_new_matching_proof_and_stationary_normal_set_out() -> Result<(), String>
    {
        let scenario = withdrawal_recording()?;
        let count = |effects: &LayoutEffects| {
            effects
                .cues
                .iter()
                .filter(|cue| cue.kind == LayoutCueKind::WagonSetOut)
                .count()
        };
        let sample = |reported, sample_id| HandoverEvent::SidingDetectorSample {
            block: GOODS_SIDING.to_owned(),
            reported,
            sample_id,
        };
        let occupied = |id| sample(SidingDetectorOccupancy::Occupied, id);
        with_session(&scenario, |session| {
            let mut effects = LayoutEffects::default();
            let mut moving_checked = false;
            for event in &scenario.events {
                let step = apply_observed(&mut effects, session, event);
                if !moving_checked
                    && step.state.railway.locomotives.iter().any(|train| {
                        train.id == SHUNTER
                            && train.active_route.as_deref() == Some(SIDING_TO_HEADSHUNT)
                            && train.speed_mm_per_tick > 0
                    })
                    && step.state.railway.locks.contains_key("block:goods-siding")
                {
                    let early = apply_observed(&mut effects, session, &occupied(1));
                    assert_eq!(early.outcome, Some(Outcome::Unreconciled));
                    moving_checked = true;
                }
                assert_eq!(count(&effects), 0);
            }
            assert!(moving_checked, "replayed the moving withdrawal");
            assert!(effects.pending_wagon_set_out);
            assert!(session.state().siding_detector.is_none());

            // Seed a previously accepted observation without notifying the
            // presentation projection. It must not report on a duplicate.
            let old = session.apply(&occupied(1));
            assert_eq!(old.outcome, Some(Outcome::Applied));
            let stale = apply_observed(&mut effects, session, &occupied(1));
            assert_eq!(stale.outcome, Some(Outcome::Unreconciled));
            assert_eq!(stale.state.siding_detector, old.state.siding_detector);
            assert_eq!(count(&effects), 0);

            let false_clear = apply_observed(
                &mut effects,
                session,
                &sample(SidingDetectorOccupancy::Clear, 2),
            );
            assert_eq!(false_clear.outcome, Some(Outcome::Applied));
            assert!(false_clear.state.siding_detector.unwrap().disagreement);
            assert_eq!(count(&effects), 0);

            let next = occupied(3);
            let previous = session.state();
            let fresh = session.apply(&next);
            assert_eq!(fresh.outcome, Some(Outcome::Applied));

            // An accepted detector sample alone says nothing about the shunter.
            let mut moving = fresh.clone();
            moving
                .state
                .railway
                .locomotives
                .iter_mut()
                .find(|train| train.id == SHUNTER)
                .unwrap()
                .speed_mm_per_tick = 1;
            effects.observe_wagon_set_out(&moving, &next);
            assert_eq!(count(&effects), 0);

            let mut commanded = fresh.clone();
            commanded
                .state
                .leases
                .get_mut(SHUNTER)
                .unwrap()
                .requested_speed_mm_per_tick = 1;
            effects.observe_wagon_set_out(&commanded, &next);
            assert_eq!(count(&effects), 0);

            let mut unknown = fresh.clone();
            unknown.state.detector_hold = Some(DetectorHold {
                block: HEADSHUNT.to_owned(),
                status: DetectorStatus::Unknown,
            });
            effects.observe_wagon_set_out(&unknown, &next);
            assert_eq!(count(&effects), 0);

            let mut unoccupied = fresh.clone();
            unoccupied
                .state
                .railway
                .occupancy
                .insert(HEADSHUNT.to_owned(), None);
            effects.observe_wagon_set_out(&unoccupied, &next);
            assert_eq!(count(&effects), 0);

            let mut separated = fresh.clone();
            separated.state.railway.train_separation = Some(TrainSeparationObservation {
                locomotive: SHUNTER.to_owned(),
                block: GOODS_SIDING.to_owned(),
                route: SIDING_TO_HEADSHUNT.to_owned(),
            });
            effects.observe_wagon_set_out(&separated, &next);
            assert_eq!(count(&effects), 0);

            effects.observe(&previous, &fresh, &next);
            assert_eq!(count(&effects), 1);
            assert_eq!(effects.cues.last().unwrap().sequence, fresh.sequence);
            let repeated = apply_observed(&mut effects, session, &occupied(4));
            assert_eq!(repeated.outcome, Some(Outcome::Applied));
            assert_eq!(count(&effects), 1);
            Ok(())
        })
    }
}
