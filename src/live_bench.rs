//! The single writer for one supervised physical bench route.

use std::net::SocketAddr;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::bench_authority::Authority;
pub use crate::bench_authority::{BenchCab, BenchPhase, BenchRoute, BenchState};
use crate::dcc_ex::{
    Adapter, BlockSensor, Command, ControlLimits, FeedbackConfig, FeedbackSnapshot, PointSensors,
    StationEvent,
};
use crate::passing_loop::RouteRequest;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BenchConfig {
    pub endpoint: SocketAddr,
    pub timeout_ms: u64,
    pub poll_ms: u64,
    pub max_run_ms: u64,
    pub max_feedback_age_ms: u64,
    pub track: char,
    pub blocks: Vec<BlockSensor>,
    pub points: Vec<PointSensors>,
    pub cabs: Vec<BenchCab>,
    pub routes: Vec<BenchRoute>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum BenchIntent {
    /// The on-site operator has independently checked the bench and stopped stock.
    Reconcile {},
    Reserve {
        locomotive: String,
        route: String,
    },
    Start {
        step: u8,
    },
    Stop {},
    /// The on-site operator independently confirms a stationary and contained consist.
    ReleaseStopped {},
    EmergencyStop {},
    Status {},
    Reconnect {},
    Quit {},
}

#[derive(Serialize)]
pub struct WireWrite {
    pub command: Command,
    pub error: Option<String>,
}

#[derive(Serialize)]
pub struct LiveState {
    pub connected: bool,
    pub fault: Option<String>,
    pub feedback: Option<FeedbackSnapshot>,
    pub authority: BenchState,
}

#[derive(Serialize)]
pub struct BenchUpdate {
    pub elapsed_ms: u128,
    pub intent: Option<BenchIntent>,
    pub error: Option<String>,
    pub events: Vec<StationEvent>,
    pub writes: Vec<WireWrite>,
    pub state: LiveState,
}

pub struct LiveBench {
    endpoint: SocketAddr,
    timeout: Duration,
    refresh_interval: Duration,
    max_run: Duration,
    track: char,
    cabs: Vec<BenchCab>,
    feedback_config: FeedbackConfig,
    adapter: Option<Adapter>,
    authority: Authority,
    reported_power: Option<bool>,
    fault: Option<String>,
    movement_started: Option<Instant>,
    last_refresh: Option<Instant>,
    started: Instant,
}

impl LiveBench {
    pub fn connect(config: BenchConfig) -> Result<Self, String> {
        if config.poll_ms == 0
            || config.timeout_ms == 0
            || config.poll_ms >= config.max_feedback_age_ms
            || config.timeout_ms > config.max_feedback_age_ms
            || config.timeout_ms > config.max_run_ms
        {
            return Err("bench deadlines must be positive, with polling before feedback expiry and socket timeout within both limits".into());
        }
        let feedback_config = FeedbackConfig {
            blocks: config.blocks,
            points: config.points,
            max_age: Duration::from_millis(config.max_feedback_age_ms),
        };
        let authority = Authority::new(config.cabs.clone(), config.routes, &feedback_config)?;
        let mut bench = Self {
            endpoint: config.endpoint,
            timeout: Duration::from_millis(config.timeout_ms),
            refresh_interval: Duration::from_millis(config.poll_ms),
            max_run: Duration::from_millis(config.max_run_ms),
            track: config.track,
            cabs: config.cabs,
            feedback_config,
            adapter: None,
            authority,
            reported_power: None,
            fault: None,
            movement_started: None,
            last_refresh: None,
            started: Instant::now(),
        };
        bench.reconnect()?;
        Ok(bench)
    }

    pub fn request(&mut self, intent: BenchIntent) -> BenchUpdate {
        let mut writes = Vec::new();
        self.check_deadline(&mut writes);
        let result = match &intent {
            BenchIntent::Reconcile {} => self.feedback().and_then(|feedback| {
                self.authority.reconcile(&feedback)?;
                self.fault = None;
                Ok(())
            }),
            BenchIntent::Reserve { locomotive, route } => {
                let request = RouteRequest {
                    locomotive: locomotive.clone(),
                    route: route.clone(),
                };
                self.feedback().and_then(|feedback| {
                    if let Some(command) = self.authority.reserve(&request, &feedback)? {
                        self.send_authorised(command, &mut writes)?;
                    }
                    Ok(())
                })
            }
            BenchIntent::Start { step } => self.feedback().and_then(|feedback| {
                let command = self.authority.start(*step, &feedback)?;
                self.movement_started = Some(Instant::now());
                self.send_authorised(command, &mut writes)
            }),
            BenchIntent::Stop {} => self
                .authority
                .stop()
                .and_then(|command| self.send_protective(command, &mut writes)),
            BenchIntent::ReleaseStopped {} => self.feedback().and_then(|feedback| {
                self.authority.release_stopped(&feedback)?;
                self.movement_started = None;
                if let Some(adapter) = &mut self.adapter {
                    adapter.disarm_control();
                }
                Ok(())
            }),
            BenchIntent::EmergencyStop {} => {
                self.authority.fault();
                self.movement_started = None;
                self.fault = Some("operator emergency stop".into());
                self.transmit(Command::EmergencyStop, &mut writes)
            }
            BenchIntent::Status {} => Ok(()),
            BenchIntent::Reconnect {} => self.reconnect(),
            BenchIntent::Quit {} => {
                self.trip("operator closed the bench session", &mut writes);
                Ok(())
            }
        };
        self.update(Some(intent), result.err(), Vec::new(), writes)
    }

    /// Poll frequently while the bench is under this writer's control.
    /// Process every feedback frame so a destination pulse cannot be hidden by a later clear.
    pub fn poll(&mut self, wait: Duration) -> Option<BenchUpdate> {
        let mut writes = Vec::new();
        self.check_deadline(&mut writes);
        if self.adapter.is_none() {
            return (!writes.is_empty()).then(|| self.update(None, None, Vec::new(), writes));
        }
        if self.refresh_due_in().is_zero() {
            self.last_refresh = Some(Instant::now());
            if let Err(error) = self.transmit(Command::QueryStatus, &mut writes) {
                self.trip(&error, &mut writes);
                return Some(self.update(None, Some(error), Vec::new(), writes));
            }
        }

        let mut wait = wait.min(self.refresh_due_in());
        if let Some(start) = self.movement_started {
            wait = wait.min(self.max_run.saturating_sub(start.elapsed()));
        }
        if wait.is_zero() {
            self.check_deadline(&mut writes);
            return (!writes.is_empty()).then(|| self.update(None, None, Vec::new(), writes));
        }

        let mut pending = None;
        let mut trip_reason = None;
        let authority = &mut self.authority;
        let power = &mut self.reported_power;
        let track = self.track;
        let max_run = self.max_run;
        let movement_started = self.movement_started;
        let received = self
            .adapter
            .as_mut()
            .expect("connection checked")
            .receive_observing(wait, |event, adapter| {
                let station_fault = match event {
                    Some(StationEvent::StationError) => Some("station reported a command error"),
                    Some(StationEvent::PowerReported { on, track: output })
                        if *output == Some(track) || (!on && output.is_none()) =>
                    {
                        let previous = power.replace(*on);
                        (previous == Some(true) && !on)
                            .then_some("station reported lost track power")
                    }
                    _ => None,
                };
                let exposed = matches!(
                    authority.phase(),
                    Some(BenchPhase::Moving | BenchPhase::Stopping)
                );
                let reason = station_fault.or_else(|| {
                    if exposed && !adapter.control_is_armed() {
                        Some("adapter withdrew control after feedback loss")
                    } else if exposed
                        && movement_started.is_some_and(|start| start.elapsed() >= max_run)
                    {
                        Some("bench movement time limit reached")
                    } else {
                        None
                    }
                });
                if let Some(reason) = reason {
                    trip_reason.get_or_insert(reason);
                    pending = authority.fault().or(pending);
                } else if let Some(command) = authority.observe(&adapter.feedback()) {
                    if command == Command::EmergencyStop {
                        trip_reason.get_or_insert("route observations lost or inconsistent");
                    }
                    pending = Some(command);
                }
            });

        let events = match received {
            Ok(events) => events,
            Err(error) => {
                self.adapter = None;
                self.reported_power = None;
                let reason = format!("DCC-EX receive failed: {error}");
                self.trip(&reason, &mut writes);
                return Some(self.update(None, Some(reason), Vec::new(), writes));
            }
        };
        if let Some(reason) = trip_reason {
            self.mark_fault(reason);
        }
        let error = pending.and_then(|command| self.send_protective(command, &mut writes).err());
        self.check_deadline(&mut writes);
        (!events.is_empty() || !writes.is_empty() || trip_reason.is_some())
            .then(|| self.update(None, error, events, writes))
    }

    pub fn reject_input(&self, error: String) -> BenchUpdate {
        self.update(None, Some(error), Vec::new(), Vec::new())
    }

    pub fn is_connected(&self) -> bool {
        self.adapter.is_some()
    }

    fn reconnect(&mut self) -> Result<(), String> {
        if self.adapter.is_some() {
            return Err("already connected to DCC-EX".into());
        }
        let controls = ControlLimits {
            track: self.track,
            cab_speed_limits: self
                .cabs
                .iter()
                .map(|cab| (cab.address, cab.max_step))
                .collect(),
        };
        self.adapter = Some(
            Adapter::connect(
                self.endpoint,
                self.timeout,
                self.feedback_config.clone(),
                Some(controls),
            )
            .map_err(|error| format!("cannot connect to DCC-EX: {error}"))?,
        );
        self.last_refresh = None;
        self.reported_power = None;
        Ok(())
    }

    fn feedback(&self) -> Result<FeedbackSnapshot, String> {
        self.adapter
            .as_ref()
            .map(Adapter::feedback)
            .ok_or_else(|| "DCC-EX is disconnected".into())
    }

    fn refresh_due_in(&self) -> Duration {
        self.last_refresh.map_or(Duration::ZERO, |last| {
            self.refresh_interval.saturating_sub(last.elapsed())
        })
    }

    fn check_deadline(&mut self, writes: &mut Vec<WireWrite>) {
        if matches!(
            self.authority.phase(),
            Some(BenchPhase::Moving | BenchPhase::Stopping)
        ) && self
            .movement_started
            .is_some_and(|start| start.elapsed() >= self.max_run)
        {
            self.trip("bench movement time limit reached", writes);
        }
    }

    fn send_authorised(
        &mut self,
        command: Command,
        writes: &mut Vec<WireWrite>,
    ) -> Result<(), String> {
        let armed = self
            .adapter
            .as_mut()
            .ok_or_else(|| "DCC-EX is disconnected".to_owned())
            .and_then(|adapter| adapter.arm_control().map_err(|error| error.to_string()));
        if let Err(error) = armed.and_then(|()| self.transmit(command, writes)) {
            self.trip(&error, writes);
            return Err(error);
        }
        Ok(())
    }

    fn send_protective(
        &mut self,
        command: Command,
        writes: &mut Vec<WireWrite>,
    ) -> Result<(), String> {
        if let Err(error) = self.transmit(command, writes) {
            if command == Command::EmergencyStop {
                self.mark_fault(&error);
            } else {
                self.trip(&error, writes);
            }
            return Err(error);
        }
        Ok(())
    }

    fn transmit(&mut self, command: Command, writes: &mut Vec<WireWrite>) -> Result<(), String> {
        let result = self
            .adapter
            .as_mut()
            .ok_or_else(|| "DCC-EX is disconnected".to_owned())
            .and_then(|adapter| {
                adapter
                    .send(command)
                    .map(|_| ())
                    .map_err(|error| error.to_string())
            });
        if self
            .adapter
            .as_ref()
            .is_some_and(|adapter| !adapter.is_connected())
        {
            self.adapter = None;
            self.reported_power = None;
        }
        writes.push(WireWrite {
            command,
            error: result.as_ref().err().cloned(),
        });
        result
    }

    fn trip(&mut self, reason: &str, writes: &mut Vec<WireWrite>) {
        let stop = self.authority.fault();
        self.mark_fault(reason);
        if let Some(stop) = stop {
            let _ = self.transmit(stop, writes);
        }
    }

    fn mark_fault(&mut self, reason: &str) {
        self.fault = Some(reason.into());
        self.movement_started = None;
        if let Some(adapter) = &mut self.adapter {
            adapter.disarm_control();
        }
    }

    fn update(
        &self,
        intent: Option<BenchIntent>,
        error: Option<String>,
        events: Vec<StationEvent>,
        writes: Vec<WireWrite>,
    ) -> BenchUpdate {
        BenchUpdate {
            elapsed_ms: self.started.elapsed().as_millis(),
            intent,
            error,
            events,
            writes,
            state: LiveState {
                connected: self.adapter.is_some(),
                fault: self.fault.clone(),
                feedback: self.adapter.as_ref().map(Adapter::feedback),
                authority: self.authority.state(),
            },
        }
    }
}
