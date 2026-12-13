//! Deterministic route authority for one supervised bench movement at a time.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{
    dcc_ex::{Command, FeedbackConfig, FeedbackSnapshot, Occupancy},
    passing_loop::{PointPosition, RouteLock, RouteRequest},
    route_locking,
    shunting::Direction,
};

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BenchCab {
    pub id: String,
    pub address: u16,
    pub max_step: u8,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BenchRoute {
    pub id: String,
    /// Ordered origin, intermediate blocks including the point zone, and destination.
    pub blocks: Vec<String>,
    pub turnout: u16,
    pub position: PointPosition,
    pub direction: Direction,
}

struct Route {
    definition: BenchRoute,
    resources: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BenchPhase {
    Reserved,
    Moving,
    Stopping,
    Faulted,
}

struct HeldRoute {
    locomotive: String,
    route: String,
    phase: BenchPhase,
}

#[derive(Debug, Serialize)]
pub struct BenchState {
    pub reconciled: bool,
    pub locomotive: Option<String>,
    pub route: Option<String>,
    pub phase: Option<BenchPhase>,
    pub locks: BTreeMap<String, RouteLock>,
}

pub(crate) struct Authority {
    cabs: BTreeMap<String, BenchCab>,
    routes: BTreeMap<String, Route>,
    blocks: BTreeSet<String>,
    points: BTreeSet<u16>,
    reconciled: bool,
    held: Option<HeldRoute>,
    locks: BTreeMap<String, RouteLock>,
}

impl Authority {
    pub(crate) fn new(
        cabs: Vec<BenchCab>,
        routes: Vec<BenchRoute>,
        feedback: &FeedbackConfig,
    ) -> Result<Self, String> {
        if cabs.is_empty() || routes.is_empty() {
            return Err("the bench requires configured cabs and routes".to_owned());
        }

        let mut addresses = BTreeSet::new();
        let mut configured_cabs = BTreeMap::new();
        for cab in cabs {
            if !valid_id(&cab.id) || configured_cabs.contains_key(&cab.id) {
                return Err(format!("invalid or duplicate bench cab ID: {:?}", cab.id));
            }
            if !(1..=10_239).contains(&cab.address) || !addresses.insert(cab.address) {
                return Err(format!("invalid or duplicate DCC address: {}", cab.address));
            }
            if !(1..=126).contains(&cab.max_step) {
                return Err(format!("invalid positive speed cap for cab {}", cab.id));
            }
            configured_cabs.insert(cab.id.clone(), cab);
        }

        let blocks: BTreeSet<_> = feedback
            .blocks
            .iter()
            .map(|mapping| mapping.block.clone())
            .collect();
        let points: BTreeSet<_> = feedback.points.iter().map(|mapping| mapping.id).collect();
        let mut configured_routes = BTreeMap::new();
        for route in routes {
            if !valid_id(&route.id) || configured_routes.contains_key(&route.id) {
                return Err(format!(
                    "invalid or duplicate bench route ID: {:?}",
                    route.id
                ));
            }
            let unique_blocks: BTreeSet<_> = route.blocks.iter().collect();
            if route.blocks.len() < 3
                || unique_blocks.len() != route.blocks.len()
                || route.blocks.iter().any(|block| !blocks.contains(block))
                || !points.contains(&route.turnout)
            {
                return Err(format!(
                    "route {} requires at least three distinct mapped blocks, including the point zone, and a mapped turnout",
                    route.id
                ));
            }
            let resources = route
                .blocks
                .iter()
                .map(|block| format!("block:{block}"))
                .chain([format!("point:{}", route.turnout)])
                .collect();
            configured_routes.insert(
                route.id.clone(),
                Route {
                    definition: route,
                    resources,
                },
            );
        }
        Ok(Self {
            cabs: configured_cabs,
            routes: configured_routes,
            blocks,
            points,
            reconciled: false,
            held: None,
            locks: BTreeMap::new(),
        })
    }

    /// The operator confirms the bench is stationary and reconciles the observations.
    pub(crate) fn reconcile(&mut self, feedback: &FeedbackSnapshot) -> Result<(), String> {
        if self.authority_held() {
            return Err(
                "release the held route after confirming the train is contained".to_owned(),
            );
        }
        self.reconciled = false;
        self.require_known(feedback)?;
        self.reconciled = true;
        Ok(())
    }

    /// The operator confirms the requested locomotive is at the route origin.
    pub(crate) fn reserve(
        &mut self,
        request: &RouteRequest,
        feedback: &FeedbackSnapshot,
    ) -> Result<Option<Command>, String> {
        if !self.reconciled {
            return Err("reconcile the bench before requesting a route".to_owned());
        }
        if !self.cabs.contains_key(&request.locomotive) {
            return Err(format!("unknown bench cab: {}", request.locomotive));
        }
        let route = self
            .routes
            .get(&request.route)
            .ok_or_else(|| format!("unknown bench route: {}", request.route))?;
        if route_locking::conflicts(&self.locks, &route.resources) {
            return Err("the requested route conflicts with held authority".to_owned());
        }
        if self.authority_held() {
            return Err("the bench already has a route authority".to_owned());
        }

        if let Err(reason) = self.require_known(feedback) {
            self.reconciled = false;
            return Err(reason);
        }
        self.require_origin_only(&route.definition, feedback)?;
        route_locking::acquire(
            &mut self.locks,
            &route.resources,
            &request.locomotive,
            &request.route,
        );
        self.held = Some(HeldRoute {
            locomotive: request.locomotive.clone(),
            route: request.route.clone(),
            phase: BenchPhase::Reserved,
        });
        Ok(
            (!aligned(&route.definition, feedback)).then_some(Command::SetTurnout {
                id: route.definition.turnout,
                position: route.definition.position,
            }),
        )
    }

    pub(crate) fn start(
        &mut self,
        step: u8,
        feedback: &FeedbackSnapshot,
    ) -> Result<Command, String> {
        let held = self
            .held
            .as_ref()
            .filter(|held| self.reconciled && held.phase == BenchPhase::Reserved)
            .ok_or("start requires a reconciled, reserved route")?;
        let route = &self.routes[&held.route].definition;
        let cab = &self.cabs[&held.locomotive];
        if !(1..=cab.max_step).contains(&step) {
            return Err(format!("requested speed is outside 1..={}", cab.max_step));
        }
        self.require_known(feedback)?;
        self.require_origin_only(route, feedback)?;
        if !aligned(route, feedback) {
            return Err("the turnout has no matching physical position".to_owned());
        }
        let command = Command::SetSpeed {
            address: cab.address,
            step,
            direction: route.direction,
        };
        // Retain authority if the transport fails after any part of this write.
        self.held.as_mut().expect("reserved route").phase = BenchPhase::Moving;
        Ok(command)
    }

    pub(crate) fn stop(&mut self) -> Result<Command, String> {
        let held = self
            .held
            .as_mut()
            .filter(|held| held.phase == BenchPhase::Moving)
            .ok_or("no moving bench route to stop")?;
        held.phase = BenchPhase::Stopping;
        Ok(Command::SetSpeed {
            address: self.cabs[&held.locomotive].address,
            step: 0,
            direction: self.routes[&held.route].definition.direction,
        })
    }

    pub(crate) fn observe(&mut self, feedback: &FeedbackSnapshot) -> Option<Command> {
        let Some(held) = &self.held else {
            if self.reconciled && self.require_known(feedback).is_err() {
                self.reconciled = false;
            }
            return None;
        };
        let route = &self.routes[&held.route].definition;
        if held.phase == BenchPhase::Reserved {
            if !self.observations_known(feedback, Some(route.turnout)) {
                self.fault();
            }
            return None;
        }
        if !matches!(held.phase, BenchPhase::Moving | BenchPhase::Stopping) {
            return None;
        }
        if self.require_known(feedback).is_err()
            || !aligned(route, feedback)
            || route
                .blocks
                .iter()
                .all(|block| feedback.occupancy[block] == Occupancy::Clear)
        {
            return self.fault();
        }
        if held.phase == BenchPhase::Moving
            && feedback.occupancy[route.blocks.last().expect("configured route")]
                == Occupancy::Occupied
        {
            return Some(self.stop().expect("moving route"));
        }
        None
    }

    /// Revoke authority to act while retaining the protected resources.
    pub(crate) fn fault(&mut self) -> Option<Command> {
        self.reconciled = false;
        let held = self.held.as_mut()?;
        let moving = matches!(held.phase, BenchPhase::Moving | BenchPhase::Stopping);
        held.phase = BenchPhase::Faulted;
        moving.then_some(Command::EmergencyStop)
    }

    /// The operator independently confirms a physical stop and containment.
    pub(crate) fn release_stopped(&mut self, feedback: &FeedbackSnapshot) -> Result<(), String> {
        let held = self.held.as_ref().ok_or("no route is held")?;
        if held.phase == BenchPhase::Moving {
            return Err("stop the movement before confirming release".to_owned());
        }
        self.require_known(feedback)?;
        let route = &self.routes[&held.route];
        let required = &route.definition;
        let origin = &required.blocks[0];
        let destination = required.blocks.last().expect("configured route");
        let at_origin = contained_at(required, origin, feedback);
        let at_destination = contained_at(required, destination, feedback);
        let contained = match held.phase {
            BenchPhase::Reserved => at_origin,
            BenchPhase::Stopping => at_destination && aligned(required, feedback),
            BenchPhase::Faulted => at_origin || at_destination,
            BenchPhase::Moving => unreachable!("moving route rejected above"),
        };
        if !contained {
            return Err(
                "release requires a confirmed stop clear of the rest of the route".to_owned(),
            );
        }
        route_locking::release(&mut self.locks, &route.resources);
        self.held = None;
        Ok(())
    }

    pub(crate) fn phase(&self) -> Option<BenchPhase> {
        self.held.as_ref().map(|held| held.phase)
    }

    pub(crate) fn authority_held(&self) -> bool {
        self.held.is_some()
    }

    pub(crate) fn state(&self) -> BenchState {
        BenchState {
            reconciled: self.reconciled,
            locomotive: self.held.as_ref().map(|held| held.locomotive.clone()),
            route: self.held.as_ref().map(|held| held.route.clone()),
            phase: self.phase(),
            locks: self.locks.clone(),
        }
    }

    fn require_known(&self, feedback: &FeedbackSnapshot) -> Result<(), String> {
        if !self.observations_known(feedback, None) {
            return Err("the bench requires fresh block and point observations".to_owned());
        }
        Ok(())
    }

    fn observations_known(&self, feedback: &FeedbackSnapshot, throwing: Option<u16>) -> bool {
        self.blocks.iter().all(|block| {
            matches!(
                feedback.occupancy.get(block),
                Some(Occupancy::Clear | Occupancy::Occupied)
            )
        }) && self.points.iter().all(|point| {
            Some(*point) == throwing || feedback.points.get(point).is_some_and(Option::is_some)
        })
    }

    fn require_origin_only(
        &self,
        route: &BenchRoute,
        feedback: &FeedbackSnapshot,
    ) -> Result<(), String> {
        if !contained_at(route, &route.blocks[0], feedback) {
            return Err("the origin must be occupied and the rest of the route clear".to_owned());
        }
        Ok(())
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.trim() == id
}

fn aligned(route: &BenchRoute, feedback: &FeedbackSnapshot) -> bool {
    feedback.points.get(&route.turnout) == Some(&Some(route.position))
}

fn contained_at(route: &BenchRoute, occupied: &str, feedback: &FeedbackSnapshot) -> bool {
    route.blocks.iter().all(|block| {
        let expected = if block == occupied {
            Occupancy::Occupied
        } else {
            Occupancy::Clear
        };
        feedback.occupancy.get(block) == Some(&expected)
    })
}
