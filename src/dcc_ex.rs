//! Native DCC-EX transport for an isolated, supervised bench.

use std::collections::BTreeMap;
use std::io::{self, ErrorKind, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use crate::shunting::Direction;

mod feedback;
mod supervised;
mod wire;

pub use feedback::{BlockSensor, FeedbackConfig, FeedbackSnapshot, Occupancy, PointSensors};
pub use supervised::{Bd4nBlockSensor, Bd4nFeedback};
pub use wire::{Command, StationEvent};

use feedback::Feedback;
use supervised::SupervisedFeedback;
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

enum FeedbackSource {
    Single(Feedback),
    Bd4n(SupervisedFeedback),
}

/// Owns one connection. It performs no background writes or automatic reconnection.
pub struct Adapter {
    socket: TcpStream,
    timeout: Duration,
    decoder: Decoder,
    feedback: FeedbackSource,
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
        let age = feedback.max_age;
        let feedback = Feedback::new(feedback).map_err(invalid_input)?;
        Self::connect_with_feedback(
            endpoint,
            timeout,
            FeedbackSource::Single(feedback),
            age,
            control,
        )
    }

    /// Opens a session using the BD4N monitor's paired sensor inputs.
    pub fn connect_bd4n(
        endpoint: SocketAddr,
        timeout: Duration,
        config: Bd4nFeedback,
        points: &[PointSensors],
        max_age: Duration,
        control: Option<ControlLimits>,
    ) -> io::Result<Self> {
        let feedback = SupervisedFeedback::new(config, points, max_age).map_err(invalid_input)?;
        Self::connect_with_feedback(
            endpoint,
            timeout,
            FeedbackSource::Bd4n(feedback),
            max_age,
            control,
        )
    }

    fn connect_with_feedback(
        endpoint: SocketAddr,
        timeout: Duration,
        feedback: FeedbackSource,
        feedback_age: Duration,
        control: Option<ControlLimits>,
    ) -> io::Result<Self> {
        if timeout.is_zero() {
            return Err(invalid_input("the socket timeout must be positive"));
        }
        if let Some(limits) = &control {
            validate_limits(limits)?;
        }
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
        self.snapshot(Instant::now())
    }

    /// When available, the supervisory view may be used for grants and releases.
    pub(crate) fn authorisation_feedback(&self) -> io::Result<FeedbackSnapshot> {
        let now = Instant::now();
        if self.decoder.is_partial() {
            return Err(denied("DCC-EX feedback frame is incomplete"));
        }
        if let FeedbackSource::Bd4n(feedback) = &self.feedback
            && (!feedback.can_authorise(now)
                || self.control.is_some() && !self.track_is_powered(now))
        {
            return Err(denied(
                "BD4N requires current supervisory feedback and track power",
            ));
        }
        Ok(self.snapshot(now))
    }

    pub fn status_query(&self) -> Option<Command> {
        match &self.feedback {
            FeedbackSource::Single(_) => Some(Command::QueryStatus),
            FeedbackSource::Bd4n(feedback) if !feedback.poll_pending() => {
                Some(Command::QuerySupervisedStatus)
            }
            FeedbackSource::Bd4n(_) => None,
        }
    }

    pub(crate) fn feedback_poll_timed_out(&self) -> bool {
        matches!(&self.feedback, FeedbackSource::Bd4n(feedback) if feedback.poll_timed_out(Instant::now()))
    }

    pub(crate) fn asserted_occupancy(&self, id: u16) -> Option<&str> {
        match &self.feedback {
            FeedbackSource::Bd4n(feedback) => feedback.asserted_occupancy(id),
            FeedbackSource::Single(_) => None,
        }
    }

    pub(crate) fn is_supervised(&self) -> bool {
        matches!(&self.feedback, FeedbackSource::Bd4n(_))
    }

    fn snapshot(&self, now: Instant) -> FeedbackSnapshot {
        match &self.feedback {
            FeedbackSource::Single(feedback) => feedback.snapshot(now),
            FeedbackSource::Bd4n(feedback) => feedback.snapshot(now),
        }
    }

    /// Called by the authorised writer after independent operator reconciliation.
    /// This enables the transport. Route authority remains with the writer.
    pub fn arm_control(&mut self) -> io::Result<()> {
        self.disarm_control();
        self.require_connection()?;
        if self.control.is_none() || !self.authorisation_feedback()?.all_known() {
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
        if command == Command::QuerySupervisedStatus
            && let FeedbackSource::Bd4n(feedback) = &mut self.feedback
        {
            feedback.begin_poll(Instant::now());
        }
        if let Command::SetTurnout { id, .. } = command {
            self.disarm_control();
            self.invalidate_point(id);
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
        let result = self.receive_observing(wait, |_, _| {});
        if result.is_err() && !wait.is_zero() {
            self.disconnect();
        }
        result
    }

    /// On read failure the writer must discard this session after any protective
    /// stop attempt. The peer may still accept a write after ending its replies.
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
                self.track_power = None;
                self.invalidate_feedback();
                Err(error)
            }
        }
    }

    fn disarm_if_feedback_expired(&mut self, now: Instant) {
        if self.control_armed
            && (self.track_power.is_some_and(|(on, at)| {
                on && now.saturating_duration_since(at) >= self.feedback_age
            }) || !self.snapshot(now).all_known())
        {
            self.disarm_control();
        }
    }

    fn check_command(&mut self, command: Command) -> io::Result<()> {
        if matches!(
            command,
            Command::QueryStatus | Command::QuerySensors | Command::QuerySupervisedStatus
        ) {
            return match (&self.feedback, command) {
                (FeedbackSource::Single(_), Command::QueryStatus | Command::QuerySensors) => Ok(()),
                (FeedbackSource::Bd4n(feedback), Command::QuerySupervisedStatus)
                    if !feedback.poll_pending() =>
                {
                    Ok(())
                }
                _ => Err(denied(
                    "query incompatible with the feedback profile or pending poll",
                )),
            };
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
                if !self.track_is_powered(Instant::now()) {
                    self.invalidate_feedback();
                    return Err(denied("no fresh power-on report for the configured track"));
                }
            }
            Command::SetTurnout { id, .. } => {
                let has_point = match &self.feedback {
                    FeedbackSource::Single(feedback) => feedback.has_point(id),
                    FeedbackSource::Bd4n(feedback) => feedback.has_point(id),
                };
                if !has_point {
                    return Err(denied("turnout outside the control profile"));
                }
            }
            Command::QueryStatus | Command::QuerySensors | Command::QuerySupervisedStatus => {
                unreachable!("queries handled above")
            }
        }
        if !self.control_armed
            || !self
                .authorisation_feedback()
                .is_ok_and(|view| view.all_known())
        {
            self.control_armed = false;
            return Err(denied(
                "control requires arming and current, consistent feedback",
            ));
        }
        Ok(())
    }

    fn apply_event(&mut self, event: &StationEvent, now: Instant) {
        match &mut self.feedback {
            FeedbackSource::Single(feedback) => {
                if let StationEvent::Sensor { id, active } = *event {
                    feedback.observe(id, active, now);
                }
            }
            FeedbackSource::Bd4n(feedback) => feedback.observe(event, now),
        }
        match *event {
            StationEvent::PowerReported { on, track } => {
                let configured_track = self.control.as_ref().map(|limits| limits.track);
                if track.is_some() && track == configured_track {
                    let previous = self.track_power.map(|(previous, _)| previous);
                    if previous != Some(on)
                        && !(on
                            && previous.is_none()
                            && matches!(&self.feedback, FeedbackSource::Bd4n(_)))
                    {
                        self.invalidate_feedback();
                    }
                    self.track_power = Some((on, now));
                } else if !on && track.is_none() {
                    self.track_power = None;
                    self.invalidate_feedback();
                }
            }
            StationEvent::TurnoutReported { id, position } => {
                let observed = self.snapshot(now).points.get(&id).copied().flatten();
                if observed.is_some_and(|observed| observed != position) {
                    self.disarm_control();
                    self.invalidate_point(id);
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
        match &mut self.feedback {
            FeedbackSource::Single(feedback) => feedback.invalidate(),
            FeedbackSource::Bd4n(feedback) => feedback.invalidate(),
        }
    }

    fn invalidate_point(&mut self, id: u16) {
        match &mut self.feedback {
            FeedbackSource::Single(feedback) => feedback.invalidate_point(id),
            FeedbackSource::Bd4n(feedback) => feedback.invalidate_point(id),
        }
    }

    fn track_is_powered(&self, now: Instant) -> bool {
        self.track_power
            .is_some_and(|(on, at)| on && now.saturating_duration_since(at) < self.feedback_age)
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
