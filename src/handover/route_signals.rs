use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::{Effects, Outcome, RunningHead, Session, SignalAspect, Xo3Phase, Xo3Snapshot};
use crate::{
    passing_loop::{PointPosition, RouteRequest},
    shunting::{ShuntingResult, SignalApproach, Simulation},
};

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RouteSignalConfig {
    pub id: String,
    pub route: String,
    pub locomotive: String,
    pub approach_block: String,
    pub protected_block: String,
    /// Distance from approach entry in the direction of travel. If omitted,
    /// the post stands at the entrance to the protected block.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub post_distance_mm: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub running: Option<RunningHead>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service: Option<crate::shunting::ServiceMotion>,
    pub approach_speed_mm_per_tick: u32,
    pub braking_mm_per_tick_squared: u32,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RouteSignalObservation {
    pub id: String,
    pub route: String,
    pub locomotive: String,
    pub approach_block: String,
    pub protected_block: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub post_distance_mm: Option<u32>,
    pub aspect: SignalAspect,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aspects: Option<u8>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub feather: bool,
    pub restricted: bool,
    pub holds_movement: bool,
    pub clear_sample_tick: Option<u64>,
    pub proof: RouteSignalProof,
    pub points: Vec<RouteSignalPointObservation>,
    pub approach_speed_mm_per_tick: u32,
    pub effective_speed_limit_mm_per_tick: Option<u32>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteSignalProof {
    Ready,
    FeedbackLost,
    AwaitingAcknowledgement,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RouteSignalPointObservation {
    pub id: String,
    pub commanded: PointPosition,
    pub observed: Option<PointPosition>,
}

pub(super) struct RouteSignal {
    pub(super) config: RouteSignalConfig,
    post_mm: Option<u64>,
    pub(super) proof: RouteSignalProof,
    sample: Option<Sample>,
}

struct Sample {
    tick: u64,
    entrance: EntranceObservation,
    points: BTreeMap<String, PointPosition>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EntranceObservation {
    Clear,
    ParkedPickupWagon,
    Unproved,
}

pub(super) struct RouteSignalLimit {
    pub speed: u32,
    pub braking: u32,
}

impl RouteSignal {
    pub(super) fn configure(
        configs: &[RouteSignalConfig],
        simulation: &Simulation<'_>,
    ) -> Result<Vec<Self>, String> {
        let mut ids = BTreeSet::new();
        let mut entrances = BTreeSet::new();
        configs
            .iter()
            .map(|config| {
                if config.id.trim().is_empty() || !ids.insert(config.id.as_str()) {
                    return Err(format!(
                        "blank or duplicate route signal ID: {:?}",
                        config.id
                    ));
                }
                if config.approach_speed_mm_per_tick == 0 || config.braking_mm_per_tick_squared == 0
                {
                    return Err(format!(
                        "route signal {} needs a positive speed and braking rate",
                        config.id
                    ));
                }
                if simulation.control_observation(&config.locomotive).is_none()
                    || !simulation.route_uses_signal(
                        &config.route,
                        &config.approach_block,
                        &config.protected_block,
                    )
                {
                    return Err(format!(
                        "route signal {} needs adjacent route blocks and a known train",
                        config.id
                    ));
                }
                if !entrances.insert((
                    &config.route,
                    &config.locomotive,
                    &config.approach_block,
                    &config.protected_block,
                )) {
                    return Err(format!("duplicate route signal entrance: {}", config.id));
                }
                let post_mm = if let Some(distance) = config.post_distance_mm {
                    let route = &config.route;
                    let block = &config.approach_block;
                    let Some(post) = simulation.signal_post(route, block, distance) else {
                        return Err(format!("signal {} post must be inside {block}", config.id));
                    };
                    Some(post)
                } else {
                    None
                };
                Ok(Self {
                    config: config.clone(),
                    post_mm,
                    proof: RouteSignalProof::Ready,
                    sample: None,
                })
            })
            .collect()
    }

    fn on_route(&self, request: &RouteRequest) -> bool {
        self.config.applies_to(request)
    }

    fn boundary(&self, simulation: &Simulation<'_>) -> Option<SignalApproach> {
        simulation.signal_approach(
            &self.config.locomotive,
            self.config.active_route(simulation),
            &self.config.approach_block,
            &self.config.protected_block,
            self.post_mm,
        )
    }

    fn observe_entrance(
        &self,
        simulation: &Simulation<'_>,
        feedback_unavailable: bool,
    ) -> EntranceObservation {
        let block = &self.config.protected_block;
        if feedback_unavailable {
            EntranceObservation::Unproved
        } else if simulation.block_is_clear(block) == Some(true) {
            EntranceObservation::Clear
        } else if simulation.restricted_pickup_is_proven(&self.config.locomotive, block) {
            EntranceObservation::ParkedPickupWagon
        } else {
            EntranceObservation::Unproved
        }
    }

    fn observe(
        &mut self,
        simulation: &Simulation<'_>,
        detector_unavailable: bool,
        points_unavailable: bool,
        xo3: Option<&Xo3Snapshot>,
    ) {
        self.sample = (self.proof != RouteSignalProof::FeedbackLost).then(|| Sample {
            tick: simulation.tick(),
            entrance: self.observe_entrance(simulation, detector_unavailable),
            points: if points_unavailable {
                BTreeMap::new()
            } else {
                simulation
                    .route_point_requirements(self.config.active_route(simulation))
                    .into_iter()
                    .filter_map(|(id, _)| {
                        let observed = super::xo3::observed_point(simulation, xo3, id);
                        observed.map(|position| (id.to_owned(), position))
                    })
                    .collect()
            },
        });
    }

    fn fresh_proof(
        &self,
        simulation: &Simulation<'_>,
        feedback_unavailable: bool,
    ) -> EntranceObservation {
        let Some(sample) = &self.sample else {
            return EntranceObservation::Unproved;
        };
        if sample.tick != simulation.tick()
            || sample.entrance != self.observe_entrance(simulation, feedback_unavailable)
            || !simulation
                .route_point_requirements(self.config.active_route(simulation))
                .iter()
                .all(|(point, position)| sample.points.get(*point) == Some(position))
        {
            return EntranceObservation::Unproved;
        }
        sample.entrance
    }
}

impl Session<'_> {
    pub(super) fn booked_signal_limit(
        &self,
        request: &RouteRequest,
    ) -> Result<Option<RouteSignalLimit>, ShuntingResult> {
        let applies = |signal: &RouteSignal| {
            self.simulation.route_uses_signal(
                &request.route,
                &signal.config.approach_block,
                &signal.config.protected_block,
            )
        };
        let mut limit: Option<RouteSignalLimit> = None;
        for signal in self.route_signals.iter().filter(|signal| applies(signal)) {
            if signal.on_route(request) {
                let restriction = limit.get_or_insert(RouteSignalLimit {
                    speed: signal.config.approach_speed_mm_per_tick,
                    braking: signal.config.braking_mm_per_tick_squared,
                });
                restriction.speed = restriction
                    .speed
                    .min(signal.config.approach_speed_mm_per_tick);
                restriction.braking = restriction
                    .braking
                    .min(signal.config.braking_mm_per_tick_squared);
            } else if !self.route_signals.iter().any(|candidate| {
                candidate.on_route(request)
                    && candidate.config.approach_block == signal.config.approach_block
                    && candidate.config.protected_block == signal.config.protected_block
            }) {
                return Err(ShuntingResult::SignalHeld);
            }
        }
        Ok(limit)
    }

    pub(super) fn observe_route_signals(&mut self) {
        let (detectors_unavailable, points_unavailable) = self
            .session_recovery
            .hold
            .as_ref()
            .map_or((false, false), |hold| {
                (!hold.detectors_ready, !hold.points_ready)
            });
        for signal in &mut self.route_signals {
            let unavailable = detectors_unavailable
                || self
                    .detector_hold
                    .as_ref()
                    .is_some_and(|hold| hold.block == signal.config.protected_block)
                || self.siding_detector.as_ref().is_some_and(|detector| {
                    detector.block == signal.config.protected_block && detector.disagreement
                });
            signal.observe(
                &self.simulation,
                unavailable,
                points_unavailable,
                self.xo3.as_ref(),
            );
        }
    }

    fn route_entrance_unavailable(&self, signal: &RouteSignal) -> bool {
        self.session_recovery
            .hold
            .as_ref()
            .is_some_and(|hold| !hold.detectors_ready)
            || self
                .detector_hold
                .as_ref()
                .is_some_and(|hold| hold.block == signal.config.protected_block)
            || self.siding_detector.as_ref().is_some_and(|detector| {
                detector.block == signal.config.protected_block && detector.disagreement
            })
    }

    fn workington_signal(&self) -> Option<&RouteSignal> {
        self.route_signals.iter().find(|signal| {
            let config = &signal.config;
            config.id == "workington-shunt"
                && config.route == "up-to-siding"
                && config.locomotive == "shunter"
                && config.approach_block == "up-east"
                && config.protected_block == "xo3-lead"
        })
    }

    pub(super) fn has_workington_signal(&self) -> bool {
        self.workington_signal().is_some()
    }

    pub(super) fn workington_proved(&self) -> bool {
        self.workington_signal().is_some_and(|signal| {
            signal.proof == RouteSignalProof::Ready
                && signal.boundary(&self.simulation).is_some()
                && signal.fresh_proof(&self.simulation, self.route_entrance_unavailable(signal))
                    == EntranceObservation::Clear
        })
    }

    fn effective_proof(&self, signal: &RouteSignal) -> RouteSignalProof {
        if signal.config.id != "workington-shunt" || signal.proof != RouteSignalProof::Ready {
            return signal.proof;
        }
        match self.xo3.as_ref().map(|pair| pair.phase) {
            Some(Xo3Phase::Setting | Xo3Phase::Held | Xo3Phase::Checking) => {
                RouteSignalProof::FeedbackLost
            }
            Some(Xo3Phase::AwaitingAcknowledgement) => RouteSignalProof::AwaitingAcknowledgement,
            _ => signal.proof,
        }
    }

    fn authorized_entrance(&self, signal: &RouteSignal) -> EntranceObservation {
        let c = &signal.config;
        if c.running.is_some() && self.detector_holds_route(c.active_route(&self.simulation)) {
            return EntranceObservation::Unproved;
        }
        // A full booking cannot cross the deck with a failed home.
        // The separate approach instead has its own locked stopping limit.
        if let Some(RunningHead::Entry { home } | RunningHead::Approach { home, .. }) = &c.running
            && c.active_route(&self.simulation) == c.route
        {
            let next = self
                .route_signals
                .iter()
                .find(|s| s.config.id == *home)
                .unwrap();
            if self.local_proof(next) != EntranceObservation::Clear {
                return EntranceObservation::Unproved;
            }
        }
        self.local_proof(signal)
    }

    fn local_proof(&self, signal: &RouteSignal) -> EntranceObservation {
        if self.emergency_stop.is_some()
            || self.recovery_required()
            || self.effective_proof(signal) != RouteSignalProof::Ready
            || self.point_holds_movement(&signal.config.locomotive)
            || !self
                .simulation
                .control_observation(&signal.config.locomotive)
                .is_some_and(|observed| observed.route_locked && observed.position_reconciled)
        {
            return EntranceObservation::Unproved;
        }
        signal.fresh_proof(&self.simulation, self.route_entrance_unavailable(signal))
    }

    pub(super) fn route_signal_barriers(&self) -> Vec<(String, u64)> {
        self.route_signals
            .iter()
            .filter_map(|signal| {
                let boundary = signal.boundary(&self.simulation)?;
                (self.authorized_entrance(signal) == EntranceObservation::Unproved)
                    .then(|| (signal.config.locomotive.clone(), boundary.stop_mm))
            })
            .collect()
    }

    pub(super) fn route_signal_holds(&self, locomotive: &str) -> bool {
        self.route_signals.iter().any(|signal| {
            signal.config.locomotive == locomotive
                && signal.boundary(&self.simulation).is_some()
                && self.authorized_entrance(signal) == EntranceObservation::Unproved
        })
    }

    pub(super) fn protect_route_signals(&mut self, effects: &mut Effects) {
        for (locomotive, _) in self.route_signal_barriers() {
            if self
                .simulation
                .control_observation(&locomotive)
                .is_some_and(|observed| observed.requested_speed_mm_per_tick != 0)
            {
                effects.record(
                    self.simulation
                        .set_handover_speed(&locomotive, 0)
                        .expect("a held train has an active route"),
                );
            }
        }
    }

    pub(super) fn route_signal_observations(&self) -> Vec<RouteSignalObservation> {
        self.route_signals
            .iter()
            .map(|signal| {
                let config = &signal.config;
                let route = config.active_route(&self.simulation);
                let boundary = signal.boundary(&self.simulation);
                let approaching = boundary.is_some();
                let entrance = if approaching {
                    self.authorized_entrance(signal)
                } else {
                    EntranceObservation::Unproved
                };
                let holds_movement = approaching && entrance == EntranceObservation::Unproved;
                // Replacing the lamp behind a train does not revoke its route.
                let passed = boundary.is_some_and(|approach| approach.passed_post);
                let (aspect, feather) = if !passed && entrance == EntranceObservation::Clear {
                    config.indication(route)
                } else {
                    (SignalAspect::Red, false)
                };
                RouteSignalObservation {
                    id: config.id.clone(),
                    route: route.to_owned(),
                    locomotive: config.locomotive.clone(),
                    approach_block: config.approach_block.clone(),
                    protected_block: config.protected_block.clone(),
                    post_distance_mm: config.post_distance_mm,
                    aspect,
                    aspects: config.running.as_ref().map(RunningHead::count),
                    feather,
                    restricted: !passed && entrance == EntranceObservation::ParkedPickupWagon,
                    holds_movement,
                    clear_sample_tick: signal.sample.as_ref().and_then(|sample| {
                        (sample.entrance == EntranceObservation::Clear).then_some(sample.tick)
                    }),
                    proof: self.effective_proof(signal),
                    points: self
                        .simulation
                        .route_point_requirements(route)
                        .into_iter()
                        .map(|(id, commanded)| RouteSignalPointObservation {
                            id: id.to_owned(),
                            commanded,
                            observed: signal
                                .sample
                                .as_ref()
                                .and_then(|sample| sample.points.get(id).copied()),
                        })
                        .collect(),
                    approach_speed_mm_per_tick: config.approach_speed_mm_per_tick,
                    effective_speed_limit_mm_per_tick: approaching
                        .then(|| {
                            if self.route_signal_holds(&config.locomotive) {
                                Some(0)
                            } else {
                                self.simulation.signal_speed_limit(&config.locomotive)
                            }
                        })
                        .flatten(),
                }
            })
            .collect()
    }

    pub(super) fn lose_route_signal_feedback(&mut self, id: &str) -> Outcome {
        let Some(signal) = self
            .route_signals
            .iter_mut()
            .find(|signal| signal.config.id == id)
        else {
            return Outcome::NoAuthority;
        };
        signal.proof = RouteSignalProof::FeedbackLost;
        signal.sample = None;
        Outcome::Applied
    }

    pub(super) fn restore_route_signal_feedback(&mut self, id: &str) -> Outcome {
        let Some(index) = self
            .route_signals
            .iter()
            .position(|signal| signal.config.id == id)
        else {
            return Outcome::NoAuthority;
        };
        let signal = &self.route_signals[index];
        if signal.proof != RouteSignalProof::FeedbackLost
            || !self.stopped_and_reconciled(&signal.config.locomotive)
        {
            return Outcome::Unreconciled;
        }
        self.route_signals[index].proof = RouteSignalProof::AwaitingAcknowledgement;
        Outcome::Applied
    }

    pub(super) fn acknowledge_route_signal(&mut self, id: &str) -> Outcome {
        let Some(index) = self
            .route_signals
            .iter()
            .position(|signal| signal.config.id == id)
        else {
            return Outcome::NoAuthority;
        };
        let signal = &self.route_signals[index];
        if signal.proof != RouteSignalProof::AwaitingAcknowledgement
            || signal.fresh_proof(&self.simulation, self.route_entrance_unavailable(signal))
                == EntranceObservation::Unproved
            || !self.stopped_and_reconciled(&signal.config.locomotive)
        {
            return Outcome::Unreconciled;
        }
        self.route_signals[index].proof = RouteSignalProof::Ready;
        Outcome::Applied
    }
}

#[cfg(test)]
mod tests;
