//! Native DCC-EX transport for an isolated, supervised bench.

use std::collections::BTreeMap;
use std::io::{self, ErrorKind, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use crate::shunting::Direction;

mod feedback;
mod wire;

pub use feedback::{BlockSensor, FeedbackConfig, FeedbackSnapshot, Occupancy, PointSensors};
pub use wire::{Command, StationEvent};

use feedback::Feedback;
use wire::{Decoder, encode};

/// Limits for a control connection to one approved TrackManager output.
#[derive(Debug)]
pub struct ControlLimits {
    pub track: char,
    pub cab_speed_limits: BTreeMap<u16, u8>,
}

/// Successful writing of a typed request to TCP, with no implied station acknowledgement.
#[derive(Debug, PartialEq, Eq)]
pub struct Sent {
    pub command: Command,
}

/// Owns one connection. It performs no background writes or automatic reconnection.
pub struct Adapter {
    socket: TcpStream,
    timeout: Duration,
    decoder: Decoder,
    feedback: Feedback,
    feedback_age: Duration,
    control: Option<ControlLimits>,
    control_armed: bool,
    track_power: Option<(bool, Instant)>,
    disconnected: bool,
}

impl Adapter {
    /// Opens a connection without sending commands. `None` selects a read-only session.
    pub fn connect(
        endpoint: SocketAddr,
        timeout: Duration,
        feedback: FeedbackConfig,
        control: Option<ControlLimits>,
    ) -> io::Result<Self> {
        if timeout.is_zero() {
            return Err(invalid_input("the socket timeout must be positive"));
        }
        if let Some(limits) = &control {
            validate_limits(limits)?;
        }
        let feedback_age = feedback.max_age;
        let feedback = Feedback::new(feedback).map_err(invalid_input)?;
        let socket = TcpStream::connect_timeout(&endpoint, timeout)?;
        socket.set_write_timeout(Some(timeout))?;
        Ok(Self {
            socket,
            timeout,
            decoder: Decoder::default(),
            feedback,
            feedback_age,
            control,
            control_armed: false,
            track_power: None,
            disconnected: false,
        })
    }

    /// Expires observations using monotonic host receipt time.
    pub fn feedback(&self) -> FeedbackSnapshot {
        self.feedback.snapshot(Instant::now())
    }

    /// Called by the authorised writer after independent operator reconciliation.
    /// This enables the transport. Route authority remains with the writer.
    pub fn arm_control(&mut self) -> io::Result<()> {
        self.require_connection()?;
        if self.control.is_none() || self.decoder.is_partial() || !self.feedback().all_known() {
            return Err(denied(
                "arming requires a control profile and fresh mapped sensors",
            ));
        }
        self.control_armed = true;
        Ok(())
    }

    pub fn disarm_control(&mut self) {
        self.control_armed = false;
    }

    pub(crate) fn control_is_armed(&self) -> bool {
        self.control_armed
    }

    pub(crate) fn is_connected(&self) -> bool {
        !self.disconnected
    }

    /// Sends a query or a request already authorised by the railway controller.
    /// The adapter checks its own device limits and observation state before writes.
    pub fn send(&mut self, command: Command) -> io::Result<Sent> {
        self.require_connection()?;
        let bytes = encode(command).map_err(invalid_input)?;
        self.check_command(command)?;
        if let Command::SetTurnout { id, .. } = command {
            self.disarm_control();
            self.feedback.invalidate_point(id);
        }
        if let Command::EmergencyStop = command {
            self.track_power = None;
            self.invalidate_feedback();
        }
        if let Err(error) = self.socket.write_all(bytes.as_bytes()) {
            self.disconnect();
            return Err(error);
        }
        Ok(Sent { command })
    }

    /// Reads once, up to `wait` or the socket timeout, whichever is shorter.
    /// An idle read returns no events. A disconnected or invalid stream is dropped.
    pub fn receive(&mut self, wait: Duration) -> io::Result<Vec<StationEvent>> {
        self.receive_observing(wait, |_, _| {})
    }

    pub(crate) fn receive_observing(
        &mut self,
        wait: Duration,
        mut observe: impl FnMut(Option<&StationEvent>, &Self),
    ) -> io::Result<Vec<StationEvent>> {
        self.require_connection()?;
        if wait.is_zero() {
            return Err(invalid_input("the read wait must be positive"));
        }
        let mut buffer = [0_u8; 4096];
        let read = self
            .socket
            .set_read_timeout(Some(wait.min(self.timeout)))
            .and_then(|()| self.socket.read(&mut buffer));
        let result = match read {
            Ok(0) if self.decoder.is_partial() => Err(io::Error::new(
                ErrorKind::UnexpectedEof,
                "truncated DCC-EX frame",
            )),
            Ok(0) => Err(io::Error::new(
                ErrorKind::UnexpectedEof,
                "DCC-EX connection closed",
            )),
            Ok(size) => self
                .decoder
                .push(&buffer[..size])
                .map_err(|error| io::Error::new(ErrorKind::InvalidData, error)),
            Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                Ok(Vec::new())
            }
            Err(error) => Err(error),
        };
        match result {
            Ok(events) => {
                let received_at = Instant::now();
                self.disarm_if_feedback_expired(received_at);
                observe(None, self);
                for event in &events {
                    self.apply_event(event, received_at);
                    self.disarm_if_feedback_expired(received_at);
                    observe(Some(event), self);
                }
                Ok(events)
            }
            Err(error) => {
                self.disconnect();
                Err(error)
            }
        }
    }

    fn disarm_if_feedback_expired(&mut self, now: Instant) {
        if self.control_armed
            && (self.track_power.is_some_and(|(on, at)| {
                on && now.saturating_duration_since(at) >= self.feedback_age
            }) || !self.feedback.snapshot(now).all_known())
        {
            self.disarm_control();
        }
    }

    fn check_command(&mut self, command: Command) -> io::Result<()> {
        if matches!(command, Command::QueryStatus | Command::QuerySensors) {
            return Ok(());
        }
        let Some(limits) = &self.control else {
            return Err(denied("read-only DCC-EX connection"));
        };
        match command {
            Command::EmergencyStop => return Ok(()),
            Command::SetSpeed { address, step, .. } => {
                if !limits
                    .cab_speed_limits
                    .get(&address)
                    .is_some_and(|&max| step <= max)
                {
                    return Err(denied("cab or speed step outside the control profile"));
                }
                // A configured cab may be stopped even when feedback is unavailable.
                if step == 0 {
                    return Ok(());
                }
                if !self
                    .track_power
                    .is_some_and(|(on, at)| on && at.elapsed() < self.feedback_age)
                {
                    self.invalidate_feedback();
                    return Err(denied("no fresh power-on report for the configured track"));
                }
            }
            Command::SetTurnout { id, .. } => {
                if !self.feedback.has_point(id) {
                    return Err(denied("turnout outside the control profile"));
                }
            }
            Command::QueryStatus | Command::QuerySensors => unreachable!("queries allowed above"),
        }
        if !self.control_armed || self.decoder.is_partial() || !self.feedback().all_known() {
            self.control_armed = false;
            return Err(denied(
                "control requires arming and current, consistent feedback",
            ));
        }
        Ok(())
    }

    fn apply_event(&mut self, event: &StationEvent, now: Instant) {
        match *event {
            StationEvent::Sensor { id, active } => self.feedback.observe(id, active, now),
            StationEvent::PowerReported { on, track } => {
                let configured_track = self.control.as_ref().map(|limits| limits.track);
                if track.is_some() && track == configured_track {
                    if self.track_power.map(|(previous, _)| previous) != Some(on) {
                        self.invalidate_feedback();
                    }
                    self.track_power = Some((on, now));
                } else if !on && track.is_none() {
                    self.track_power = None;
                    self.invalidate_feedback();
                }
            }
            StationEvent::TurnoutReported { id, position } => {
                let observed = self
                    .feedback
                    .snapshot(now)
                    .points
                    .get(&id)
                    .copied()
                    .flatten();
                if observed.is_some_and(|observed| observed != position) {
                    self.disarm_control();
                    self.feedback.invalidate_point(id);
                }
            }
            StationEvent::StationError => {
                self.track_power = None;
                self.invalidate_feedback();
            }
            _ => {}
        }
    }

    fn invalidate_feedback(&mut self) {
        self.disarm_control();
        self.feedback.invalidate();
    }

    fn disconnect(&mut self) {
        self.disconnected = true;
        self.track_power = None;
        self.invalidate_feedback();
        let _ = self.socket.shutdown(Shutdown::Both);
    }

    fn require_connection(&self) -> io::Result<()> {
        if self.disconnected {
            return Err(io::Error::new(
                ErrorKind::NotConnected,
                "DCC-EX session ended",
            ));
        }
        Ok(())
    }
}

fn validate_limits(limits: &ControlLimits) -> io::Result<()> {
    if !matches!(limits.track, 'A'..='H') || limits.cab_speed_limits.is_empty() {
        return Err(invalid_input(
            "control needs a TrackManager output and configured cabs",
        ));
    }
    for (&address, &step) in &limits.cab_speed_limits {
        encode(Command::SetSpeed {
            address,
            step,
            direction: Direction::Forward,
        })
        .map_err(invalid_input)?;
    }
    Ok(())
}

fn invalid_input(error: impl Into<String>) -> io::Error {
    io::Error::new(ErrorKind::InvalidInput, error.into())
}

fn denied(error: &str) -> io::Error {
    io::Error::new(ErrorKind::PermissionDenied, error)
}
