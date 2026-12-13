//! Maryport's live operating sequence on the recorded virtual handover session.

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::{
    handover::{
        HandoverEvent, HandoverReport, HandoverScenario, HandoverState, HandoverStep, Outcome,
        Owner, RosterEntry, Session, with_session,
    },
    passing_loop::RouteRequest,
    shunting::{Direction, ShuntingResult, ShuntingScenario},
};

const SHUNTER: &str = "shunter";
const PASSENGER: &str = "passenger";
const TO_HEADSHUNT: &str = "shunt-to-headshunt";
const TO_SIDING: &str = "shunt-to-siding";
const PASSENGER_UP: &str = "passenger-via-up";
const PASSENGER_DOWN: &str = "passenger-via-down";
const CAB_TIMEOUT: Duration = Duration::from_secs(6);

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum CabRequest {
    Start {
        run_id: u64,
        client: String,
    },
    Reset {
        run_id: u64,
        client: String,
    },
    Acquire {
        run_id: u64,
        client: String,
    },
    Speed {
        run_id: u64,
        client: String,
        epoch: u64,
        speed_step: u8,
    },
    Release {
        run_id: u64,
        client: String,
        epoch: u64,
    },
    Heartbeat {
        run_id: u64,
        client: String,
        epoch: u64,
    },
}

impl CabRequest {
    fn context(&self) -> (u64, &str) {
        match self {
            Self::Start { run_id, client }
            | Self::Reset { run_id, client }
            | Self::Acquire { run_id, client }
            | Self::Speed { run_id, client, .. }
            | Self::Release { run_id, client, .. }
            | Self::Heartbeat { run_id, client, .. } => (*run_id, client),
        }
    }

    pub fn client(&self) -> &str {
        self.context().1
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveStatus {
    Ready,
    Running,
    Complete,
}

#[derive(Serialize)]
pub struct LiveSnapshot {
    pub run_id: u64,
    pub revision: usize,
    pub status: LiveStatus,
    pub state: HandoverState,
    pub activity: &'static str,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PassengerLeg {
    Waiting,
    ViaUp,
    ViaDown,
}

pub struct MaryportLive<'track, 'run> {
    session: &'run mut Session<'track>,
    scenario: HandoverScenario,
    initial: HandoverState,
    steps: Vec<HandoverStep>,
    events: Vec<HandoverEvent>,
    run_id: u64,
    status: LiveStatus,
    activity: &'static str,
    passenger_leg: PassengerLeg,
    shunter_to_siding: bool,
    last_cab_contact: Option<Instant>,
    shunter_cruise: u32,
}

pub fn with_maryport_live<T>(
    run_id: u64,
    run: impl FnOnce(&mut MaryportLive<'_, '_>) -> Result<T, String>,
) -> Result<T, String> {
    let fixture: ShuntingScenario =
        serde_json::from_str(include_str!("../tests/fixtures/b11.json"))
            .map_err(|error| format!("invalid Maryport fixture: {error}"))?;
    let shunter_cruise = fixture
        .locomotives
        .iter()
        .find(|train| train.id == SHUNTER)
        .ok_or_else(|| "Maryport fixture lacks the shunter".to_owned())?
        .cruise_speed_mm_per_tick;
    let scenario = HandoverScenario {
        schema_version: fixture.schema_version,
        handover: fixture.shunting,
        locomotives: fixture.locomotives,
        roster: [
            RosterEntry {
                locomotive: SHUNTER.to_owned(),
                address: "S3".to_owned(),
            },
            RosterEntry {
                locomotive: PASSENGER.to_owned(),
                address: "S4".to_owned(),
            },
        ]
        .into(),
        events: Vec::new(),
    };
    with_session(&scenario, |session| {
        let initial = session.state();
        run(&mut MaryportLive {
            session,
            scenario: scenario.clone(),
            initial,
            steps: Vec::new(),
            events: Vec::new(),
            run_id,
            status: LiveStatus::Ready,
            activity: "Ready to start the Maryport session.",
            passenger_leg: PassengerLeg::Waiting,
            shunter_to_siding: false,
            last_cab_contact: None,
            shunter_cruise,
        })
    })
}

impl MaryportLive<'_, '_> {
    pub fn snapshot(&self) -> LiveSnapshot {
        LiveSnapshot {
            run_id: self.run_id,
            revision: self.steps.len(),
            status: self.status,
            state: self.state().clone(),
            activity: self.activity,
        }
    }

    pub fn report(&self) -> HandoverReport {
        HandoverReport {
            scenario: HandoverScenario {
                events: self.events.clone(),
                ..self.scenario.clone()
            },
            initial: self.initial.clone(),
            steps: self.steps.clone(),
        }
    }

    pub fn command(&mut self, request: CabRequest, now: Instant) -> Result<Outcome, String> {
        let (run_id, client) = request.context();
        if run_id != self.run_id {
            return Err("This session has changed. Reload the cab state.".to_owned());
        }
        if client.is_empty()
            || client.len() > 64
            || !client
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        {
            return Err("Invalid cab identifier.".to_owned());
        }

        match request {
            CabRequest::Start { .. } => return self.start(),
            CabRequest::Reset { .. } if self.status == LiveStatus::Complete => {
                return Ok(Outcome::Applied);
            }
            CabRequest::Reset { .. } => {
                return Err("Complete the current session first.".to_owned());
            }
            _ if self.status != LiveStatus::Running => {
                return Err("The Maryport session is not running.".to_owned());
            }
            _ => {}
        }
        self.expire_cab(now);

        let (event, success, activity) = match request {
            CabRequest::Acquire { client, .. } => {
                if self.state().leases[SHUNTER].owner == Owner::Automation
                    && self.train(SHUNTER).speed_mm_per_tick == 0
                {
                    return Ok(Outcome::NoAuthority);
                }
                (
                    HandoverEvent::Acquire {
                        locomotive: SHUNTER.to_owned(),
                        client,
                    },
                    Outcome::Acquired,
                    "Browser cab has the shunter. Its route authority is unchanged.",
                )
            }
            CabRequest::Speed {
                client,
                epoch,
                speed_step,
                ..
            } => (
                HandoverEvent::ManualSpeed {
                    locomotive: SHUNTER.to_owned(),
                    client,
                    epoch,
                    speed_step,
                },
                Outcome::Applied,
                "Shunter speed request accepted.",
            ),
            CabRequest::Release { client, epoch, .. } => (
                HandoverEvent::Release {
                    locomotive: SHUNTER.to_owned(),
                    client,
                    epoch,
                },
                Outcome::Released,
                "Shunter returned to automation with its existing route authority.",
            ),
            CabRequest::Heartbeat { client, epoch, .. } => {
                let lease = &self.state().leases[SHUNTER];
                if lease.owner == Owner::Manual
                    && lease.epoch == epoch
                    && lease.client.as_deref() == Some(client.as_str())
                {
                    self.last_cab_contact = Some(now);
                    return Ok(Outcome::Applied);
                }
                return Ok(Outcome::StaleLease);
            }
            CabRequest::Start { .. } | CabRequest::Reset { .. } => unreachable!(),
        };
        let outcome = self
            .record(event)
            .outcome
            .expect("cab action has an outcome");
        if outcome == success {
            self.activity = activity;
            self.last_cab_contact = (outcome != Outcome::Released).then_some(now);
        }
        Ok(outcome)
    }

    pub fn tick(&mut self, now: Instant) {
        if self.status != LiveStatus::Running {
            return;
        }
        self.expire_cab(now);
        self.resume_automation();
        let state = self.state();
        if state.railway.locomotives.iter().any(|train| {
            train.speed_mm_per_tick != 0 || state.leases[&train.id].requested_speed_mm_per_tick != 0
        }) {
            self.record(HandoverEvent::Tick {});
        }
        self.advance_operations();
    }

    fn start(&mut self) -> Result<Outcome, String> {
        if self.status != LiveStatus::Ready {
            return Err("The Maryport session has already started.".to_owned());
        }
        let step = self.record(HandoverEvent::ReserveRoutes {
            requests: vec![
                request(SHUNTER, TO_HEADSHUNT),
                request(PASSENGER, PASSENGER_UP),
            ],
        });
        if step.route_decisions[0].result != ShuntingResult::Granted
            || step.route_decisions[1].result != ShuntingResult::RouteConflict
        {
            return Err("The Maryport opening routes were not reconciled.".to_owned());
        }
        self.status = LiveStatus::Running;
        self.activity = "Shunter headed for the headshunt. Passenger waiting for XO1.";
        Ok(Outcome::Applied)
    }

    fn expire_cab(&mut self, now: Instant) {
        if !self.last_cab_contact.is_some_and(|last| {
            now.checked_duration_since(last)
                .is_some_and(|elapsed| elapsed >= CAB_TIMEOUT)
        }) {
            return;
        }
        self.last_cab_contact = None;
        let lease = &self.state().leases[SHUNTER];
        if let Some(client) = lease.client.clone() {
            self.record(HandoverEvent::Disconnect { client });
            self.activity = "Cab connection expired. Shunter stop requested.";
        }
    }

    fn resume_automation(&mut self) {
        let lease = &self.state().leases[SHUNTER];
        if lease.owner == Owner::Automation
            && lease.requested_speed_mm_per_tick == 0
            && self.train(SHUNTER).active_route.is_some()
        {
            let epoch = lease.epoch;
            self.record(HandoverEvent::AutoSpeed {
                locomotive: SHUNTER.to_owned(),
                epoch,
                speed_mm_per_tick: self.shunter_cruise,
            });
        }
    }

    fn advance_operations(&mut self) {
        let cleared_headshunt = !self.shunter_to_siding && self.arrived(SHUNTER, "headshunt");
        let mut requests = Vec::new();
        if cleared_headshunt && self.state().leases[SHUNTER].owner == Owner::Automation {
            if self.train(SHUNTER).direction == Direction::Forward {
                self.record(HandoverEvent::Reverse {
                    locomotive: SHUNTER.to_owned(),
                });
            }
            requests.push(request(SHUNTER, TO_SIDING));
        }
        if self.passenger_leg == PassengerLeg::Waiting
            && (cleared_headshunt || self.shunter_to_siding)
        {
            requests.push(request(PASSENGER, PASSENGER_UP));
        }
        if self.passenger_leg == PassengerLeg::ViaUp && self.arrived(PASSENGER, "down-west") {
            requests.push(request(PASSENGER, PASSENGER_DOWN));
        }
        if !requests.is_empty() {
            let step = self.record(HandoverEvent::ReserveRoutes { requests });
            let mut siding = false;
            let mut passenger_leg = None;
            for decision in &step.route_decisions {
                if decision.result != ShuntingResult::Granted {
                    continue;
                }
                match decision.route.as_deref() {
                    Some(TO_SIDING) => siding = true,
                    Some(PASSENGER_UP) => passenger_leg = Some(PassengerLeg::ViaUp),
                    Some(PASSENGER_DOWN) => passenger_leg = Some(PassengerLeg::ViaDown),
                    _ => {}
                }
            }
            self.shunter_to_siding |= siding;
            if let Some(leg) = passenger_leg {
                self.passenger_leg = leg;
            }
            self.activity = match (siding, passenger_leg) {
                (true, Some(PassengerLeg::ViaUp)) => {
                    "Shunter reversed for the siding. Passenger now running via the Up main."
                }
                (true, _) => "Shunter reversed for the goods siding.",
                (_, Some(PassengerLeg::ViaUp)) => "Passenger now running via the Up main.",
                (_, Some(PassengerLeg::ViaDown)) => {
                    "Passenger returning to the platform via the Down main."
                }
                _ => self.activity,
            };
        }

        if self.shunter_to_siding
            && self.passenger_leg == PassengerLeg::ViaDown
            && self.arrived(SHUNTER, "goods-siding")
            && self.arrived(PASSENGER, "down-platform")
            && self.state().leases[SHUNTER].owner == Owner::Automation
        {
            self.status = LiveStatus::Complete;
            self.activity = "Shunter in the goods siding. Passenger back at the platform.";
        }
    }

    fn arrived(&self, id: &str, destination: &str) -> bool {
        let train = self.train(id);
        train.block == destination && train.active_route.is_none() && train.speed_mm_per_tick == 0
    }

    fn train(&self, id: &str) -> &crate::shunting::ShuntingObservation {
        self.state()
            .railway
            .locomotives
            .iter()
            .find(|train| train.id == id)
            .expect("validated Maryport locomotive")
    }

    fn state(&self) -> &HandoverState {
        self.steps.last().map_or(&self.initial, |step| &step.state)
    }

    fn record(&mut self, event: HandoverEvent) -> &HandoverStep {
        self.steps.push(self.session.apply(&event));
        self.events.push(event);
        self.steps.last().expect("recorded step")
    }
}

fn request(locomotive: &str, route: &str) -> RouteRequest {
    RouteRequest {
        locomotive: locomotive.to_owned(),
        route: route.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::handover::replay_handover;

    #[test]
    fn expired_cab_stops_under_lock_and_a_zero_speed_handback_resumes() {
        with_maryport_live(1, |live| {
            let initial = Instant::now();
            let client = "first-cab";
            assert_eq!(
                live.command(
                    CabRequest::Start {
                        run_id: 1,
                        client: client.into()
                    },
                    initial
                )?,
                Outcome::Applied
            );
            for step in 1..=5 {
                live.tick(initial + Duration::from_millis(step * 600));
            }
            assert_eq!(live.train(SHUNTER).active_route.as_deref(), Some(TO_SIDING));
            assert!(live.train(SHUNTER).speed_mm_per_tick > 0);
            let shunter_locks = |live: &MaryportLive<'_, '_>| {
                live.state()
                    .railway
                    .locks
                    .iter()
                    .filter(|(_, lock)| lock.locomotive == SHUNTER)
                    .map(|(resource, lock)| (resource.clone(), lock.clone()))
                    .collect::<std::collections::BTreeMap<_, _>>()
            };
            let locked = shunter_locks(live);
            assert!(!locked.is_empty());
            let acquired_at = initial + Duration::from_secs(3);
            assert_eq!(
                live.command(
                    CabRequest::Acquire {
                        run_id: 1,
                        client: client.into()
                    },
                    acquired_at
                )?,
                Outcome::Acquired
            );
            let old_epoch = live.state().leases[SHUNTER].epoch;
            let expiry = acquired_at + CAB_TIMEOUT;
            live.tick(expiry);
            assert_eq!(live.state().leases[SHUNTER].owner, Owner::Suspended);
            assert_eq!(live.train(SHUNTER).speed_mm_per_tick, 0);
            assert!(live.train(PASSENGER).speed_mm_per_tick > 0);
            assert_eq!(shunter_locks(live), locked);
            assert_eq!(
                live.command(
                    CabRequest::Heartbeat {
                        run_id: 1,
                        client: client.into(),
                        epoch: old_epoch
                    },
                    expiry
                )?,
                Outcome::StaleLease
            );

            let recovery = "replacement-cab";
            assert_eq!(
                live.command(
                    CabRequest::Acquire {
                        run_id: 1,
                        client: recovery.into()
                    },
                    expiry
                )?,
                Outcome::Acquired
            );
            assert_eq!(
                live.command(
                    CabRequest::Release {
                        run_id: 1,
                        client: recovery.into(),
                        epoch: live.state().leases[SHUNTER].epoch
                    },
                    expiry
                )?,
                Outcome::Released
            );
            assert_eq!(live.train(SHUNTER).speed_mm_per_tick, 0);
            assert_eq!(shunter_locks(live), locked);
            live.tick(expiry + Duration::from_millis(600));
            assert_eq!(live.train(SHUNTER).speed_mm_per_tick, 240);
            assert_eq!(shunter_locks(live), locked);

            let report = live.report();
            assert_eq!(replay_handover(&report)?, report);
            Ok(())
        })
        .expect("run deterministic Maryport expiry case");
    }
}
