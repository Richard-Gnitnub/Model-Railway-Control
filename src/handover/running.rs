//! Running indications describe proved movements. Only a separately locked
//! approach can take a train towards a junction which is still at Stop.

use super::{
    HandoverScenario, RouteRequest, RouteSignalConfig, RouteSignalProof, Session, ShuntingCommand,
    ShuntingResult, SignalAspect, Simulation,
};
use crate::shunting::distance_to_stop;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum RunningHead {
    /// Red or green. The route ends at a booked stop.
    Starter,
    /// The home and entry must clear together.
    Entry { home: String },
    /// A shorter point-free authority may end before the home.
    Approach {
        home: String,
        prefix: String,
        stop_distance_mm: u32,
    },
    /// A three-aspect head reading up to the next signal.
    Three { next: String, feather: bool },
}

impl RunningHead {
    pub(super) fn count(&self) -> u8 {
        match self {
            Self::Starter => 2,
            Self::Entry { .. } | Self::Approach { .. } | Self::Three { .. } => 3,
        }
    }
}

impl RouteSignalConfig {
    pub(super) fn indication(&self, route: &str) -> (SignalAspect, bool) {
        match &self.running {
            // The proved route ends at the next post. Its starter is a
            // separate booking for this same train, always at Stop here.
            Some(RunningHead::Three { feather, .. }) => (SignalAspect::Yellow, *feather),
            Some(RunningHead::Approach { prefix, .. }) if route == prefix => {
                (SignalAspect::Yellow, false)
            }
            _ => (SignalAspect::Green, false),
        }
    }

    fn prefix(&self) -> Option<&str> {
        match &self.running {
            Some(RunningHead::Approach { prefix, .. }) => Some(prefix),
            _ => None,
        }
    }

    pub(super) fn applies_to(&self, request: &RouteRequest) -> bool {
        self.locomotive == request.locomotive
            && (self.route == request.route || self.prefix() == Some(&request.route))
    }

    pub(super) fn active_route(&self, simulation: &Simulation<'_>) -> &str {
        if let Some(prefix) = self.prefix()
            && simulation
                .control_observation(&self.locomotive)
                .is_some_and(|t| t.observation.active_route.as_deref() == Some(prefix))
        {
            return prefix;
        }
        &self.route
    }
}

pub(super) fn validate(
    scenario: &HandoverScenario,
    simulation: &Simulation<'_>,
) -> Result<(), String> {
    let blocks = |id: &str| {
        scenario
            .handover
            .routes
            .iter()
            .find(|r| r.id == id)
            .map(|r| r.blocks.as_slice())
            .ok_or_else(|| format!("Missing running route {id}"))
    };
    for signal in &scenario.route_signals {
        let linked = |id: &str| {
            scenario
                .route_signals
                .iter()
                .find(|s| s.id == id && s.locomotive == signal.locomotive && s.running.is_some())
                .ok_or_else(|| format!("Missing next signal {id} for {}", signal.id))
        };
        match &signal.running {
            None | Some(RunningHead::Starter) => continue,
            Some(RunningHead::Three { next, .. }) => {
                let starter = linked(next)?;
                // A platform stop can precede its starter by a length of
                // fixed track, never by a junction or a different berth.
                let mut berth = Some(&starter.approach_block);
                if matches!(starter.running, Some(RunningHead::Starter))
                    && starter.post_distance_mm.is_some()
                {
                    let path = blocks(&starter.route)?;
                    let fixed = scenario.handover.joins.iter().any(|join| {
                        let [a, b] = &join.ends;
                        (a.block == path[0] && b.block == path[1])
                            || (a.block == path[1] && b.block == path[0])
                    });
                    if !fixed || path.get(1) != Some(&starter.approach_block) {
                        return Err(format!("{} must read up to {next}", signal.id));
                    }
                    berth = path.first();
                }
                if blocks(&signal.route)?.last() != berth {
                    return Err(format!("{} must read up to {next}", signal.id));
                }
            }
            Some(RunningHead::Entry { home } | RunningHead::Approach { home, .. }) => {
                let junction = linked(home)?;
                let path = blocks(&signal.route)?;
                if junction.route != signal.route
                    || !matches!(junction.running, Some(RunningHead::Three { .. }))
                    || path.first() != Some(&signal.approach_block)
                    || path.get(2) != Some(&junction.approach_block)
                {
                    return Err(format!("Invalid entry to {home}"));
                }
                if let Some(RunningHead::Approach {
                    prefix,
                    stop_distance_mm,
                    ..
                }) = &signal.running
                {
                    let train = scenario
                        .locomotives
                        .iter()
                        .find(|t| t.id == signal.locomotive)
                        .expect("validated signal train");
                    let braking = distance_to_stop(
                        signal.approach_speed_mm_per_tick,
                        signal.braking_mm_per_tick_squared,
                    );
                    // The last locked block contains the entire stopped set,
                    // the home post and the overlap before the first points.
                    if blocks(prefix)? != &path[..3]
                        || !simulation.route_point_requirements(prefix).is_empty()
                        || train.motion_profile.is_some()
                        || train.traction_profile.is_some()
                        || scenario
                            .wagon
                            .as_ref()
                            .is_some_and(|w| w.locomotive == train.id)
                        || *stop_distance_mm <= train.length_mm
                        || u64::from(*stop_distance_mm) < braking
                        || *stop_distance_mm >= junction.post_distance_mm.unwrap_or(0)
                        || signal.approach_speed_mm_per_tick > junction.approach_speed_mm_per_tick
                        || signal.braking_mm_per_tick_squared
                            != junction.braking_mm_per_tick_squared
                    {
                        return Err(format!("Unsafe approach to {home}"));
                    }
                }
            }
        }
    }
    Ok(())
}

pub(super) fn position_berths(
    scenario: &HandoverScenario,
    simulation: &mut Simulation<'_>,
) -> Result<(), String> {
    for signal in &scenario.route_signals {
        if let Some(service) = signal.service
            && service.destination_margin_mm > 0
        {
            if signal.running != Some(RunningHead::Starter)
                || scenario
                    .wagon
                    .as_ref()
                    .is_some_and(|w| w.locomotive == signal.locomotive)
            {
                return Err(format!("Invalid staging margin for {}", signal.id));
            }
            simulation.configure_berth(
                &signal.locomotive,
                &signal.route,
                service.destination_margin_mm,
            )?;
        }
    }
    Ok(())
}

impl Session<'_> {
    /// A repeated full-route request from the designated approach is an
    /// extension. All other requests retain the normal busy-train refusal.
    pub(super) fn reserve_running(
        &mut self,
        request: &RouteRequest,
        start_stopped: bool,
    ) -> Result<Option<(ShuntingCommand, ShuntingCommand)>, ShuntingResult> {
        for signal in &self.route_signals {
            let c = &signal.config;
            if c.route == request.route
                && c.locomotive == request.locomotive
                && let Some(prefix) = c.prefix()
                && c.active_route(&self.simulation) == prefix
            {
                if self
                    .route_signals
                    .iter()
                    .any(|s| s.config.applies_to(request) && s.proof != RouteSignalProof::Ready)
                {
                    return Err(ShuntingResult::SignalHeld);
                }
                self.simulation.extend_approach(request, prefix)?;
                return Ok(None);
            }
        }
        self.simulation
            .reserve_movement(request, start_stopped)
            .map(Some)
    }

    pub(super) fn apply_stop_target(&mut self, request: &RouteRequest) {
        for signal in &self.route_signals {
            let c = &signal.config;
            if !c.applies_to(request) {
                continue;
            }
            if let Some(service) = c.service {
                self.simulation.apply_service(&request.locomotive, service);
            }
            let Some(head) = &c.running else { continue };
            if let RunningHead::Approach {
                home,
                prefix,
                stop_distance_mm,
            } = head
                && request.route == *prefix
            {
                let post = self
                    .route_signals
                    .iter()
                    .find(|s| s.config.id == *home)
                    .expect("validated home");
                let stop = self
                    .simulation
                    .signal_post(prefix, &post.config.approach_block, *stop_distance_mm)
                    .expect("validated approach stop");
                self.simulation.set_approach_stop(&request.locomotive, stop);
            } else {
                self.simulation.brake_at_destination(&request.locomotive);
            }
            return;
        }
    }
}

#[cfg(test)]
mod tests;
