//! Loopback WiThrottle 2.0 gateway for simulator sessions.

use std::{
    collections::BTreeMap,
    io::{self, ErrorKind, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    thread,
    time::{Duration, Instant},
};

use crate::{
    command_audit::{Audit, Decision, Ownership},
    handover::{
        HandoverEvent, HandoverScenario, HandoverState, HandoverStep, Outcome, Owner, RosterEntry,
        Session, with_session,
    },
    shunting::{Direction, ShuntingLocomotive},
};

mod wire;

use wire::{AcquireTarget, Address, Message, ThrottleCommand};

const HEARTBEAT: Duration = Duration::from_secs(10);
const QUIT_DRAIN_TIMEOUT: Duration = Duration::from_millis(250);
const POLL_INTERVAL: Duration = Duration::from_millis(5);
const MAX_CLIENTS: usize = 16;
const MAX_FRAME_BYTES: usize = 1024;
const MAX_PENDING_BYTES: usize = 64 * 1024;
const MAX_SPEED_STEP: u64 = 126;

/// Serve the B04 simulator. The scenario events are the automatic prelude.
/// Socket events and simulation ticks run through the same single writer.
pub fn serve_withrottle(
    scenario: &HandoverScenario,
    address: SocketAddr,
    tick_interval: Duration,
) -> Result<(), String> {
    if !address.ip().is_loopback() {
        return Err("WiThrottle simulation requires a loopback address".into());
    }
    if tick_interval.is_zero() || Instant::now().checked_add(tick_interval).is_none() {
        return Err("Invalid WiThrottle simulation tick interval".into());
    }
    with_session(scenario, |session| {
        for event in &scenario.events {
            if !matches!(
                event,
                HandoverEvent::ReserveRoutes { .. }
                    | HandoverEvent::Reverse { .. }
                    | HandoverEvent::Tick {}
            ) {
                return Err("Live WiThrottle prelude must contain only automatic events".into());
            }
            session.apply(event);
        }

        let mut gateway = Gateway::bind_named(
            address,
            &scenario.roster,
            &scenario.locomotives,
            "Model Railway Control B04 simulator",
        )?;
        let bound = gateway.local_addr().map_err(|error| error.to_string())?;
        let mut stderr = io::stderr().lock();
        writeln!(stderr, "WiThrottle listening on {bound}").map_err(|error| error.to_string())?;
        stderr.flush().map_err(|error| error.to_string())?;
        drop(stderr);

        match getrandom::u64() {
            Ok(run) => {
                gateway.set_audit(Audit::start(run));
                eprintln!("Audit session {run}");
            }
            Err(_) => eprintln!("Command audit unavailable. Cannot allocate session."),
        }
        let mut last_tick = Instant::now();
        loop {
            gateway.poll(session)?;
            if last_tick.elapsed() >= tick_interval {
                session.apply(&HandoverEvent::Tick {});
                gateway.announce_motion(session);
                last_tick = Instant::now();
            }
            thread::sleep(POLL_INTERVAL.min(tick_interval));
        }
    })
}

/// The simulator owns movement authority and records operations for replay.
pub trait ThrottleSession {
    fn throttle_revision(&self) -> usize;

    /// Sequence of the last successful layout stop reset, initially zero.
    /// Without reset history, treat any revision change as a possible reset.
    fn throttle_reset_sequence(&self) -> usize {
        self.throttle_revision()
    }

    fn throttle_state(&self) -> HandoverState;
    fn throttle_apply(&mut self, event: HandoverEvent) -> HandoverStep;
}

impl ThrottleSession for Session<'_> {
    fn throttle_revision(&self) -> usize {
        self.sequence()
    }

    fn throttle_reset_sequence(&self) -> usize {
        self.last_emergency_reset()
    }

    fn throttle_state(&self) -> HandoverState {
        self.state()
    }

    fn throttle_apply(&mut self, event: HandoverEvent) -> HandoverStep {
        self.apply(&event)
    }
}

struct RosterItem {
    locomotive: String,
    address: Address,
    maximum_speed: u32,
}

fn build_roster(
    entries: &[RosterEntry],
    locomotives: &[ShuntingLocomotive],
) -> Result<Vec<RosterItem>, String> {
    let mut roster = Vec::<RosterItem>::new();
    for entry in entries {
        let address = Address::parse(&entry.address).map_err(str::to_owned)?;
        let locomotive = locomotives
            .iter()
            .find(|locomotive| locomotive.id == entry.locomotive)
            .ok_or_else(|| "WiThrottle roster locomotive does not exist".to_owned())?;
        if locomotive.id.chars().any(char::is_control)
            || ["]\\[", "}|{", "<;>"]
                .iter()
                .any(|marker| locomotive.id.contains(marker))
        {
            return Err("Locomotive name contains a WiThrottle delimiter".into());
        }
        if roster
            .iter()
            .any(|item| item.address == address || item.locomotive == locomotive.id)
        {
            return Err("Duplicate WiThrottle roster address or locomotive".into());
        }
        roster.push(RosterItem {
            locomotive: locomotive.id.clone(),
            address,
            maximum_speed: locomotive.cruise_speed_mm_per_tick,
        });
    }
    Ok(roster)
}

fn roster_frame(roster: &[RosterItem]) -> String {
    use std::fmt::Write as _;

    const FIELD_DIVIDER: &str = "}|{";
    let mut frame = format!("RL{}", roster.len());
    for entry in roster {
        write!(
            frame,
            "]\\[{}{FIELD_DIVIDER}{}{FIELD_DIVIDER}{}",
            entry.locomotive, entry.address.number, entry.address.kind
        )
        .expect("formatting into a String cannot fail");
    }
    frame
}

/// Nonblocking WiThrottle access to the same session as the simulator host.
pub struct Gateway {
    listener: TcpListener,
    roster: Vec<RosterItem>,
    clients: Vec<Client>,
    next_client: u64,
    last_reset: usize,
    display_name: &'static str,
    audit: Option<Audit>,
}

impl Gateway {
    pub fn bind(
        address: SocketAddr,
        roster: &[RosterEntry],
        locomotives: &[ShuntingLocomotive],
    ) -> Result<Self, String> {
        Self::bind_named(address, roster, locomotives, "Maryport simulator")
    }

    fn bind_named(
        address: SocketAddr,
        roster: &[RosterEntry],
        locomotives: &[ShuntingLocomotive],
        display_name: &'static str,
    ) -> Result<Self, String> {
        if !address.ip().is_loopback() {
            return Err("WiThrottle simulation requires a loopback address".into());
        }
        let roster = build_roster(roster, locomotives)?;
        let listener = TcpListener::bind(address).map_err(|error| error.to_string())?;
        listener
            .set_nonblocking(true)
            .map_err(|error| error.to_string())?;
        Ok(Self {
            listener,
            roster,
            clients: Vec::new(),
            next_client: 1,
            last_reset: 0,
            display_name,
            audit: None,
        })
    }

    pub fn set_audit(&mut self, audit: Audit) {
        self.audit = Some(audit);
    }

    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.listener.local_addr()
    }

    /// Close sockets from a completed session when the host resets the simulation.
    pub fn reset_clients(&mut self) {
        self.clients.clear();
        self.last_reset = 0;
    }

    /// Handle pending socket work without advancing the simulation clock.
    pub fn poll(&mut self, session: &mut impl ThrottleSession) -> Result<(), String> {
        for _ in 0..MAX_CLIENTS {
            match self.listener.accept() {
                Ok((stream, _)) if self.clients.len() < MAX_CLIENTS => {
                    let id = format!("withrottle-{}", self.next_client);
                    self.next_client = self
                        .next_client
                        .checked_add(1)
                        .ok_or("WiThrottle client limit reached")?;
                    if let Ok(client) = Client::new(stream, id, &self.roster, self.display_name) {
                        self.clients.push(client);
                    }
                }
                Ok(_) => {}
                Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(error) => return Err(error.to_string()),
            }
        }

        // The entire stop and reset can occur between polls. Only old fragments cross it.
        let reset = session.throttle_reset_sequence();
        let reset_since_poll = reset != self.last_reset;
        self.last_reset = reset;
        let audit = self.audit.as_ref();
        self.clients.retain_mut(|client| {
            client.frame_during_stop |= reset_since_poll && !client.frame.is_empty();
            if client.poll(session, &self.roster, audit) {
                true
            } else {
                if !client.quitting {
                    client.disconnect(session, audit, "connection_lost");
                }
                false
            }
        });

        self.announce_motion(session);
        Ok(())
    }

    fn announce_motion(&mut self, session: &impl ThrottleSession) {
        if self.clients.iter().any(|client| !client.slots.is_empty()) {
            let state = session.throttle_state();
            for client in &mut self.clients {
                client.announce_motion(&state, &self.roster);
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Selection {
    address: Address,
    epoch: u64,
    acquisition: Option<u64>,
    emergency_stopped: bool,
    advertised_step: u8,
    advertised_direction: Direction,
}

struct Client {
    stream: TcpStream,
    id: String,
    activity: Instant,
    quitting: bool,
    slots: BTreeMap<char, Selection>,
    frame: Vec<u8>,
    frame_during_stop: bool,
    outgoing: Vec<u8>,
}

impl Client {
    fn new(
        stream: TcpStream,
        id: String,
        roster: &[RosterItem],
        display_name: &str,
    ) -> io::Result<Self> {
        stream.set_nonblocking(true)?;
        stream.set_nodelay(true)?;
        let mut client = Self {
            stream,
            id,
            activity: Instant::now(),
            quitting: false,
            slots: BTreeMap::new(),
            frame: Vec::new(),
            frame_during_stop: false,
            outgoing: Vec::new(),
        };
        client.line("VN2.0");
        client.line(&format!("Ht{display_name}"));
        client.line(&roster_frame(roster));
        client.line("PPA1");
        client.line(&format!("*{}", HEARTBEAT.as_secs()));
        client.line("HTModelRailwayControl");
        Ok(client)
    }

    fn poll(
        &mut self,
        session: &mut impl ThrottleSession,
        roster: &[RosterItem],
        audit: Option<&Audit>,
    ) -> bool {
        if self.quitting {
            return self.activity.elapsed() < QUIT_DRAIN_TIMEOUT
                && self.flush()
                && !self.outgoing.is_empty();
        }
        if self.activity.elapsed() >= HEARTBEAT {
            return false;
        }

        let mut input = [0_u8; MAX_FRAME_BYTES];
        match self.stream.read(&mut input) {
            Ok(0) => return false,
            Ok(count) => {
                for &byte in &input[..count] {
                    if matches!(byte, b'\r' | b'\n') {
                        if self.frame.is_empty() {
                            continue;
                        }
                        let mut frame = std::mem::take(&mut self.frame);
                        let connected = match std::str::from_utf8(&frame) {
                            Ok(line) => self.receive(line, session, roster, audit),
                            Err(_) => {
                                let reason = "Expected UTF-8 WiThrottle command";
                                self.reject_frame(session, audit, reason);
                                true
                            }
                        };
                        frame.clear();
                        self.frame = frame;
                        self.frame_during_stop = false;
                        if !connected {
                            // Q revokes the lease immediately. Drain any replies
                            // queued by preceding commands before closing TCP.
                            self.disconnect(session, audit, "quit");
                            self.quitting = true;
                            self.slots.clear();
                            break;
                        }
                    } else {
                        if self.frame.len() == MAX_FRAME_BYTES {
                            self.reject_frame(session, audit, "WiThrottle frame too long");
                            return false;
                        }
                        self.frame.push(byte);
                    }
                }
            }
            Err(error)
                if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {}
            Err(_) => return false,
        }

        self.outgoing.len() <= MAX_PENDING_BYTES
            && self.flush()
            && (!self.quitting || !self.outgoing.is_empty())
    }

    fn reject_frame(
        &mut self,
        session: &impl ThrottleSession,
        audit: Option<&Audit>,
        reason: &'static str,
    ) {
        self.alert(reason);
        if let Some(audit) = audit {
            let revision = session.throttle_revision();
            let entry = Decision::new("withrottle", "unknown", "unknown", revision);
            audit.record(entry.result(false, reason));
        }
    }

    fn disconnect(&self, session: &mut impl ThrottleSession, audit: Option<&Audit>, reason: &str) {
        let before = audit.map(|_| Ownership::capture(&session.throttle_state()));
        let step = session.throttle_apply(HandoverEvent::Disconnect {
            client: self.id.clone(),
        });
        if let (Some(audit), Some(before)) = (audit, before) {
            let revision = session.throttle_revision();
            let entry = Decision::new("withrottle", "disconnect", "railway", revision);
            audit.record(entry.result(true, reason).transfers(before, &step.state));
        }
    }

    fn flush(&mut self) -> bool {
        if self.outgoing.is_empty() {
            return true;
        }
        match self.stream.write(&self.outgoing) {
            Ok(0) => false,
            Ok(count) => {
                self.outgoing.drain(..count);
                true
            }
            Err(error) => matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted),
        }
    }

    fn receive(
        &mut self,
        line: &str,
        session: &mut impl ThrottleSession,
        roster: &[RosterItem],
        audit: Option<&Audit>,
    ) -> bool {
        let message = match wire::parse(line) {
            Ok(message) => message,
            Err(error) => {
                self.reject_frame(session, audit, error);
                return true;
            }
        };
        if !matches!(
            message,
            Message::Throttle {
                command: Err(_),
                ..
            }
        ) {
            self.activity = Instant::now();
        }
        match message {
            Message::Quit => return false,
            Message::Identify => self.line(&format!("*{}", HEARTBEAT.as_secs())),
            Message::Heartbeat => {}
            Message::Roster => self.line(&roster_frame(roster)),
            Message::PowerStatus => self.line("PPA1"),
            Message::Throttle {
                slot,
                address,
                command,
            } => {
                let selected = self.slots.get(&slot).copied();
                let target = |action: &str| {
                    let current = selected.filter(|_| !matches!(action, "acquire" | "unknown"));
                    address
                        .or_else(|| current.map(|s| s.address))
                        .and_then(|key| roster.iter().find(|entry| entry.address == key))
                        .map_or("unknown", |entry| entry.locomotive.as_str())
                };
                let command = match command {
                    Ok(command) => command,
                    Err((action, reason)) => {
                        self.alert(reason);
                        if let Some(audit) = audit {
                            let revision = session.throttle_revision();
                            let target = target(action);
                            let entry = Decision::new("withrottle", action, target, revision);
                            audit.record(entry.result(false, reason));
                        }
                        return true;
                    }
                };
                let before = match command {
                    ThrottleCommand::Acquire(_) | ThrottleCommand::Release => {
                        audit.map(|_| Ownership::capture(&session.throttle_state()))
                    }
                    _ => None,
                };
                // Finish stops in this bounded read before disconnecting a slow reader.
                let result = if self.outgoing.len() > MAX_PENDING_BYTES
                    && !matches!(command, ThrottleCommand::EmergencyStop)
                {
                    Err("WiThrottle reply buffer full")
                } else {
                    self.throttle(slot, address, &command, session, roster)
                };
                if let Err(error) = result {
                    self.alert(error);
                }
                let Some(audit) = audit else {
                    return true;
                };
                let (action, success) = match command {
                    ThrottleCommand::Acquire(_) => ("acquire", "acquired"),
                    ThrottleCommand::Release => ("release", "released"),
                    ThrottleCommand::Speed(_) => ("speed", "applied"),
                    ThrottleCommand::Direction(_) => ("direction", "applied"),
                    ThrottleCommand::EmergencyStop => ("emergency_stop", "applied"),
                    _ => return true,
                };
                let target = target(action);
                let revision = session.throttle_revision();
                let mut entry = Decision::new("withrottle", action, target, revision)
                    .result(result.is_ok(), result.err().unwrap_or(success));
                let after = session.throttle_state();
                entry.observe_motion(&after);
                if let Some(before) = before {
                    entry = entry.transfers(before, &after);
                }
                // Successful reselection has verified the original slot, owner and lease epoch.
                if result.is_ok() && matches!(command, ThrottleCommand::Acquire(_)) {
                    let original = selected.and_then(|s| s.acquisition);
                    if original.is_some() {
                        entry.decision = "duplicate";
                        entry.duplicate_of = original;
                        entry.reason = "already_selected".into();
                    }
                    let sequence = audit.record(entry);
                    if let Some(slot) = self.slots.get_mut(&slot) {
                        slot.acquisition = Some(original.unwrap_or(sequence));
                    }
                } else {
                    audit.record(entry);
                }
            }
        }
        true
    }

    fn throttle(
        &mut self,
        slot: char,
        address: Option<Address>,
        command: &ThrottleCommand<'_>,
        session: &mut impl ThrottleSession,
        roster: &[RosterItem],
    ) -> Result<(), &'static str> {
        if let ThrottleCommand::Acquire(target) = command {
            return self.acquire(
                slot,
                address.ok_or("No locomotive address")?,
                target,
                session,
                roster,
            );
        }
        let selected = self
            .slots
            .get(&slot)
            .copied()
            .ok_or("No locomotive selected")?;
        if address.is_some_and(|address| address != selected.address) {
            return Err("Locomotive is not selected on this throttle");
        }
        let entry = roster
            .iter()
            .find(|entry| entry.address == selected.address)
            .ok_or("Selected locomotive is absent from the roster")?;
        let locomotive = entry.locomotive.clone();
        let client = self.id.clone();
        let epoch = selected.epoch;

        // A late delimiter cannot make buffered traction a post-reset instruction.
        if matches!(command, ThrottleCommand::Speed(1..))
            && (selected.emergency_stopped || self.frame_during_stop)
        {
            let state = session.throttle_state();
            self.motion(&state, entry, epoch)?;
            if selected.emergency_stopped {
                return Err("Emergency stop is active");
            }
            if state.emergency_stop.is_none() {
                return Err("Speed superseded by emergency stop");
            }
        }
        let event = match command {
            ThrottleCommand::Release => HandoverEvent::Release {
                locomotive,
                client,
                epoch,
            },
            ThrottleCommand::Speed(speed_step) => HandoverEvent::ManualSpeed {
                locomotive,
                client,
                epoch,
                speed_step: *speed_step,
            },
            ThrottleCommand::EmergencyStop => HandoverEvent::ManualSpeed {
                locomotive,
                client,
                epoch,
                speed_step: 0,
            },
            ThrottleCommand::Direction(forward) => HandoverEvent::ManualDirection {
                locomotive,
                client,
                epoch,
                direction: if *forward {
                    Direction::Forward
                } else {
                    Direction::Reverse
                },
            },
            ThrottleCommand::QuerySpeed
            | ThrottleCommand::QueryDirection
            | ThrottleCommand::SpeedMode => {
                let (speed, direction) = self.motion(&session.throttle_state(), entry, epoch)?;
                match command {
                    ThrottleCommand::QuerySpeed => self.speed(slot, selected.address, speed),
                    ThrottleCommand::QueryDirection => {
                        self.direction(slot, selected.address, direction)
                    }
                    _ => self.line(&format!("M{slot}A{}<;>s1", selected.address)),
                }
                return Ok(());
            }
            ThrottleCommand::Acquire(_) => unreachable!(),
        };
        let step = session.throttle_apply(event);
        match step.outcome {
            Some(Outcome::Released) => {
                self.slots.remove(&slot);
                self.line(&format!("M{slot}-{}<;>", selected.address));
            }
            Some(Outcome::Applied) => {
                let (speed, direction) = self.motion(&step.state, entry, epoch)?;
                match command {
                    ThrottleCommand::Direction(_) => {
                        self.direction(slot, selected.address, direction)
                    }
                    _ => self.speed(slot, selected.address, speed),
                }
                self.slots.insert(
                    slot,
                    Selection {
                        emergency_stopped: selected.emergency_stopped
                            || matches!(command, ThrottleCommand::EmergencyStop),
                        advertised_step: speed,
                        advertised_direction: direction,
                        ..selected
                    },
                );
            }
            Some(Outcome::NoAuthority)
                if matches!(command, ThrottleCommand::Speed(1..))
                    && step.state.detector_hold.as_ref().is_some_and(|hold| {
                        step.state
                            .railway
                            .locks
                            .get(&format!("block:{}", hold.block))
                            .is_some_and(|lock| lock.locomotive == entry.locomotive)
                    }) =>
            {
                return Err("Detector feedback must be fresh and acknowledged");
            }
            Some(Outcome::NoAuthority)
                if matches!(command, ThrottleCommand::Speed(1..))
                    && step.state.point_proof.as_ref().is_some_and(|proof| {
                        proof.holds_movement
                            && step
                                .state
                                .railway
                                .locks
                                .get(&format!("point:{}", proof.point))
                                .is_some_and(|lock| lock.locomotive == entry.locomotive)
                    }) =>
            {
                return Err("Point feedback must match and be acknowledged");
            }
            outcome => return Err(alert_for(outcome)),
        }
        Ok(())
    }

    fn acquire(
        &mut self,
        slot: char,
        address: Address,
        target: &AcquireTarget<'_>,
        session: &mut impl ThrottleSession,
        roster: &[RosterItem],
    ) -> Result<(), &'static str> {
        let entry = roster
            .iter()
            .find(|entry| {
                entry.address == address
                    && match target {
                        AcquireTarget::Address(target) => entry.address == *target,
                        AcquireTarget::Name(name) => entry.locomotive == *name,
                    }
            })
            .ok_or("Locomotive is not on the simulation roster")?;

        let previous = self.slots.get(&slot);
        let (epoch, state) = if let Some(selected) = previous {
            if selected.address != address {
                return Err("Release the current locomotive before selecting another");
            }
            (selected.epoch, session.throttle_state())
        } else {
            let step = session.throttle_apply(HandoverEvent::Acquire {
                locomotive: entry.locomotive.clone(),
                client: self.id.clone(),
            });
            if !matches!(step.outcome, Some(Outcome::Acquired)) {
                return Err(alert_for(step.outcome));
            }
            let epoch = step
                .state
                .leases
                .get(&entry.locomotive)
                .ok_or("No control lease")?
                .epoch;
            (epoch, step.state)
        };
        let (speed, direction) = self.motion(&state, entry, epoch)?;
        self.slots.insert(
            slot,
            Selection {
                address,
                epoch,
                acquisition: None,
                emergency_stopped: previous.is_some_and(|s| s.emergency_stopped),
                advertised_step: speed,
                advertised_direction: direction,
            },
        );
        self.line(&format!("M{slot}+{address}<;>"));
        self.speed(slot, address, speed);
        self.direction(slot, address, direction);
        self.line(&format!("M{slot}A{address}<;>s1"));
        Ok(())
    }

    fn motion(
        &self,
        state: &HandoverState,
        entry: &RosterItem,
        epoch: u64,
    ) -> Result<(u8, Direction), &'static str> {
        let lease = state
            .leases
            .get(&entry.locomotive)
            .ok_or("No control lease")?;
        if !matches!(lease.owner, Owner::Manual)
            || lease.client.as_deref() != Some(self.id.as_str())
            || lease.epoch != epoch
        {
            return Err("Throttle control lease is no longer current");
        }
        let direction = state
            .railway
            .locomotives
            .iter()
            .find(|locomotive| locomotive.id == entry.locomotive)
            .ok_or("Locomotive observation unavailable")?
            .direction;
        let limit = u64::from(entry.maximum_speed.max(1));
        let requested = u64::from(lease.requested_speed_mm_per_tick);
        let step = (requested * MAX_SPEED_STEP + limit / 2) / limit;
        // Keep the advertised step selectable, even when rounding a
        // restricted speed would produce a step above the route's cap.
        let maximum = lease.speed_limit_mm_per_tick.map_or(MAX_SPEED_STEP, |cap| {
            ((u64::from(cap) + 1) * MAX_SPEED_STEP).div_ceil(limit) - 1
        });
        Ok((step.min(maximum).min(MAX_SPEED_STEP) as u8, direction))
    }

    fn announce_motion(&mut self, state: &HandoverState, roster: &[RosterItem]) {
        self.frame_during_stop |= !self.frame.is_empty() && state.emergency_stop.is_some();
        for (&slot, &selected) in &self.slots.clone() {
            let Some(entry) = roster
                .iter()
                .find(|entry| entry.address == selected.address)
            else {
                continue;
            };
            let Ok((speed, direction)) = self.motion(state, entry, selected.epoch) else {
                self.slots.remove(&slot);
                self.line(&format!("M{slot}-{}<;>", selected.address));
                continue;
            };
            if speed != selected.advertised_step {
                self.speed(slot, selected.address, speed);
            }
            if direction != selected.advertised_direction {
                self.direction(slot, selected.address, direction);
            }
            self.slots.insert(
                slot,
                Selection {
                    advertised_step: speed,
                    advertised_direction: direction,
                    ..selected
                },
            );
        }
    }

    fn speed(&mut self, slot: char, address: Address, speed: u8) {
        self.line(&format!("M{slot}A{address}<;>V{speed}"));
    }

    fn direction(&mut self, slot: char, address: Address, direction: Direction) {
        let forward = u8::from(direction == Direction::Forward);
        self.line(&format!("M{slot}A{address}<;>R{forward}"));
    }

    fn line(&mut self, line: &str) {
        if self.outgoing.len() > MAX_PENDING_BYTES {
            return;
        }
        self.outgoing.extend_from_slice(line.as_bytes());
        self.outgoing.push(b'\n');
    }

    fn alert(&mut self, text: &str) {
        self.line(&format!("HM{text}"));
    }
}

fn alert_for(outcome: Option<Outcome>) -> &'static str {
    match outcome {
        Some(Outcome::UnknownLocomotive) => "Locomotive is not on the simulation roster",
        Some(Outcome::AlreadyOwned) => "Locomotive is controlled by another throttle",
        Some(Outcome::StaleLease) => "Throttle control lease is no longer current",
        Some(Outcome::NoAuthority) => "Movement requires an active protected route",
        Some(Outcome::Unreconciled) => "Automation cannot reconcile this train state",
        Some(Outcome::EmergencyStopActive) => "Emergency stop is active",
        Some(Outcome::DirectionDenied) => "Direction change denied under this movement authority",
        Some(Outcome::InvalidSpeed) => "Speed is outside the permitted range",
        _ => "Throttle request denied",
    }
}

#[cfg(test)]
mod tests {
    mod gateway;

    use super::*;
    use crate::{
        handover::replay_handover,
        maryport_live::{CabRequest, with_maryport_live},
    };

    #[test]
    fn expired_throttle_discards_queued_heartbeat_speed_and_release() -> Result<(), String> {
        let frames = b"*\nM0A*<;>V63\nM0-*<;>r\n";
        queued_disconnect(frames, None)
    }

    #[test]
    fn buffered_speed_cannot_cross_a_layout_stop_between_gateway_polls() -> Result<(), String> {
        use crate::{
            handover::EmergencyStopState,
            maryport_live::{MaryportPilot, replay_operating_session, with_maryport_live_pilot},
        };

        let id = getrandom::u64().unwrap();
        let pilot = Some(MaryportPilot::EngineDriverDemo);
        with_maryport_live_pilot(1, None, pilot, |live| {
            let start = CabRequest::Start {
                run_id: 1,
                client: "desk".into(),
            };
            let now = Instant::now();
            assert_eq!(live.command(start, now)?, Outcome::Applied);
            for _ in 0..260 {
                live.tick(now);
                let trains = live.throttle_state().railway.locomotives;
                if trains.iter().any(|train| {
                    train.id == "shunter"
                        && train.active_route.as_deref() == Some("shunt-to-siding")
                        && train.speed_mm_per_tick > 0
                }) {
                    break;
                }
            }
            let address = "127.0.0.1:0".parse().unwrap();
            let mut gateway = Gateway::bind(address, live.roster(), live.locomotives())?;
            gateway.set_audit(Audit::start(id));
            let mut cab = TcpStream::connect(gateway.local_addr().unwrap()).unwrap();
            cab.set_nodelay(true).unwrap();
            cab.write_all(b"M0+S3<;>Eshunter\nM0A*<;>V63").unwrap();
            // A selection reply alone cannot prove the trailing bytes reached the gateway.
            let deadline = Instant::now() + Duration::from_secs(3);
            loop {
                gateway.poll(live)?;
                if let Some(client) = gateway.clients.first()
                    && client.frame.as_slice() == b"M0A*<;>V63"
                {
                    break;
                }
                assert!(Instant::now() < deadline, "partial speed did not arrive");
                thread::yield_now();
            }
            let moving = live.throttle_state();
            assert_eq!(moving.leases["shunter"].owner, Owner::Manual);
            assert!(moving.leases["shunter"].requested_speed_mm_per_tick > 0);
            assert!(moving.railway.locks.contains_key("point:xo3-yard"));

            // A paired stop, one due tick and a fresh local reset can fit between polls.
            let stop = CabRequest::EmergencyStop {
                run_id: 1,
                client: "phone-1".into(),
            };
            assert_eq!(live.command(stop, now)?, Outcome::Applied);
            live.tick(now);
            let held = live.throttle_state();
            let verified = EmergencyStopState::StandstillVerified;
            assert_eq!(held.emergency_stop, Some(verified));
            assert_eq!(held.leases["shunter"].requested_speed_mm_per_tick, 0);
            assert_eq!(held.railway.locks, moving.railway.locks);
            let reset = CabRequest::ResetEmergencyStop {
                run_id: 1,
                client: "desk".into(),
                stop_id: held.emergency_stop_id.unwrap(),
            };
            assert_eq!(live.command(reset, now)?, Outcome::Applied);
            let cleared = live.throttle_state();
            assert!(cleared.emergency_stop.is_none());
            assert_eq!(cleared.leases["shunter"], held.leases["shunter"]);
            assert_eq!(cleared.railway.locks, held.railway.locks);

            cab.write_all(b"\n").unwrap();
            while !gateway.clients[0].frame.is_empty() {
                assert!(Instant::now() < deadline, "delimiter did not arrive");
                gateway.poll(live)?;
                thread::yield_now();
            }
            let refused = live.throttle_state();
            assert_eq!(refused.leases["shunter"].requested_speed_mm_per_tick, 0);
            assert_eq!(refused.leases["shunter"], held.leases["shunter"]);
            assert_eq!(refused.railway.locks, held.railway.locks);

            cab.write_all(b"M0A*<;>V63\n").unwrap();
            let fresh = loop {
                gateway.poll(live)?;
                let state = live.throttle_state();
                if state.leases["shunter"].requested_speed_mm_per_tick > 0 {
                    break state;
                }
                assert!(Instant::now() < deadline, "fresh speed was not accepted");
                thread::yield_now();
            };
            assert_eq!(fresh.leases["shunter"].requested_speed_mm_per_tick, 120);
            assert_eq!(fresh.leases["shunter"].epoch, held.leases["shunter"].epoch);
            let report = live.operating_session_report().unwrap();
            assert_eq!(replay_operating_session(&report)?, report);
            Ok(())
        })?;
        let data = crate::audit_test::read(None, id, 3);
        let rows: Vec<serde_json::Value> = data
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(rows[0]["action"], "acquire");
        assert_eq!(rows[1]["action"], "speed");
        assert_eq!(rows[1]["decision"], "refused");
        assert_eq!(rows[2]["action"], "speed");
        assert_eq!(rows[2]["decision"], "accepted");
        Ok(())
    }

    #[test]
    fn pending_replies_cannot_hide_stops_before_disconnect() -> Result<(), String> {
        let frames = b"M0A*<;>qV\nM0A*<;>V-1\nM0A*<;>V63\nM0A*<;>X\nM0-*<;>r\n";
        for pending in [MAX_PENDING_BYTES, MAX_PENDING_BYTES + 1] {
            let id = getrandom::u64().unwrap();
            queued_disconnect(frames, Some((pending, id)))?;
            let records = crate::audit_test::read(None, id, 5);
            let rows: Vec<serde_json::Value> = records
                .lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect();
            let expected = [
                ("emergency_stop", "accepted"),
                ("speed", "refused"),
                ("emergency_stop", "accepted"),
                ("release", "refused"),
                ("disconnect", "accepted"),
            ];
            assert_eq!(rows.len(), expected.len());
            for (row, (action, decision)) in rows.iter().zip(expected) {
                assert_eq!(row["action"], action);
                assert_eq!(row["decision"], decision);
            }
        }
        Ok(())
    }

    fn queued_disconnect(frames: &[u8], backlog: Option<(usize, u64)>) -> Result<(), String> {
        with_maryport_live(1, |live| {
            let start = CabRequest::Start {
                run_id: 1,
                client: "desk".into(),
            };
            let now = Instant::now();
            assert_eq!(live.command(start, now)?, Outcome::Applied);
            for _ in 0..5 {
                live.tick(now);
            }
            let address = "127.0.0.1:0".parse().unwrap();
            let mut gateway = Gateway::bind(address, live.roster(), live.locomotives())?;
            let mut cab = TcpStream::connect(gateway.local_addr().unwrap()).unwrap();
            cab.set_nodelay(true).unwrap();
            cab.write_all(b"M0+S3<;>Eshunter\n").unwrap();
            let deadline = Instant::now() + Duration::from_secs(3);
            while live.throttle_state().leases["shunter"].owner != Owner::Manual {
                assert!(Instant::now() < deadline, "acquisition timed out");
                gateway.poll(live)?;
                thread::yield_now();
            }
            let moving = live.throttle_state();
            let owner = &moving.leases["shunter"];
            assert_eq!(moving.railway.locomotives[0].id, "shunter");
            assert!(moving.railway.locomotives[0].speed_mm_per_tick > 0);
            assert!(moving.railway.locks.contains_key("point:xo3-yard"));
            let first = live.report().steps.len();

            // All frames must be waiting on the socket before the next poll.
            cab.write_all(frames).unwrap();
            let client = &mut gateway.clients[0];
            let mut bytes = [0; 128];
            loop {
                match client.stream.peek(&mut bytes) {
                    Ok(n) if &bytes[..n] == frames => break,
                    Ok(0) => panic!("cab closed before expiry"),
                    Ok(_) => {}
                    Err(error) if error.kind() == ErrorKind::WouldBlock => {}
                    Err(error) => panic!("WiThrottle peek failed: {error}"),
                }
                assert!(Instant::now() < deadline, "frames not queued");
                thread::yield_now();
            }
            if let Some((bytes, id)) = backlog {
                client.outgoing.resize(bytes, b' ');
                gateway.set_audit(Audit::start(id));
            } else {
                client.activity = Instant::now() - HEARTBEAT;
            }
            gateway.poll(live)?;
            assert!(gateway.clients.is_empty());
            let suspended = live.throttle_state();
            let lease = &suspended.leases["shunter"];
            assert_eq!(lease.owner, Owner::Suspended);
            assert!(lease.epoch > owner.epoch);
            assert_eq!(lease.requested_speed_mm_per_tick, 0);
            assert_eq!(suspended.railway.locks, moving.railway.locks);
            let report = live.report();
            let mut expected = Vec::new();
            if backlog.is_some() {
                assert_eq!(report.steps.len() - first, 3, "two stops then disconnect");
                for step in &report.steps[first..first + 2] {
                    assert_eq!(step.outcome, Some(Outcome::Applied));
                    let held = &step.state.leases["shunter"];
                    assert_eq!(held.epoch, owner.epoch);
                    assert_eq!(held.owner, Owner::Manual);
                    assert_eq!(held.requested_speed_mm_per_tick, 0);
                    assert_eq!(step.state.railway.locks, moving.railway.locks);
                    expected.push(HandoverEvent::ManualSpeed {
                        locomotive: "shunter".into(),
                        client: owner.client.clone().unwrap(),
                        epoch: owner.epoch,
                        speed_step: 0,
                    });
                }
            }
            expected.push(HandoverEvent::Disconnect {
                client: owner.client.clone().unwrap(),
            });
            assert_eq!(report.scenario.events[first..], expected);
            live.tick(now);
            let stopped = live.throttle_state();
            assert_eq!(stopped.railway.locomotives[0].speed_mm_per_tick, 0);
            assert_eq!(stopped.railway.locks, moving.railway.locks);
            let report = live.report();
            assert_eq!(replay_handover(&report)?, report);
            Ok(())
        })
    }
}
