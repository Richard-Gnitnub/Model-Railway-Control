//! Local HTTP transport for the simulated Maryport cab and observer display.

use std::{
    collections::VecDeque,
    fs,
    io::{self, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::Path,
    sync::Arc,
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[cfg(test)]
use model_railway_control::maryport_live::with_maryport_live_features;
use model_railway_control::{
    command_audit::{Audit, Decision},
    handover::Outcome,
    maryport_live::{
        BrakingRates, CabRequest, GoodsAction, LiveFeatures, LiveSnapshot, LiveStatus,
        MaryportLive, MaryportPilot, with_maryport_plan,
    },
    withrottle::Gateway,
};
use serde_json::{Value, json};

use crate::maryport_checkpoint::{CheckpointStore, RUN_ID_LIMIT, SavedCheckpoint};

mod accessory;
mod audit;
mod phone;
#[cfg(test)]
mod timeouts;
use phone::PhoneStation;

const HEADER_LIMIT: usize = 8192;
const BODY_LIMIT: usize = 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_millis(250);
const REQUEST_TIMED_OUT: Rejection = ("408 Request Timeout", "Request timed out.");
const HEADER_TOO_LARGE: Rejection = (
    "431 Request Header Fields Too Large",
    "HTTP headers are too large.",
);
const POLL_INTERVAL: Duration = Duration::from_millis(10);
const HTML: &str = "text/html; charset=utf-8";
const JSON: &str = "application/json; charset=utf-8";
const PHONE_AUTH_REQUIRED: Rejection = (
    "403 Forbidden",
    "Pair the phone from the local TV before operating the railway.",
);
type Rejection = (&'static str, &'static str);

pub struct ListenAddresses {
    pub local: SocketAddr,
    pub operator: Option<SocketAddr>,
}

pub enum CheckpointStart<'a> {
    New(&'a Path),
    Recover(&'a Path),
}

pub struct SessionOptions<'a> {
    pub accessory_node: bool,
    pub maryport_r13: bool,
    pub checkpoint: Option<CheckpointStart<'a>>,
    pub braking_profile: Option<BrakingRates>,
    pub pilot: Option<MaryportPilot>,
    pub features: LiveFeatures,
}

pub fn serve(
    display: &Path,
    addresses: ListenAddresses,
    interval: Duration,
    withrottle: Option<SocketAddr>,
    options: SessionOptions<'_>,
) -> Result<(), String> {
    if !addresses.local.ip().is_loopback() {
        return Err("the Maryport simulator requires a loopback address".to_owned());
    }
    let (checkpoint, mut saved) = match options.checkpoint {
        None => (None, None),
        Some(CheckpointStart::New(path)) => (Some(CheckpointStore::create(path)?), None),
        Some(CheckpointStart::Recover(path)) => {
            let store = CheckpointStore::open(path)?;
            let saved = store.load_committed()?;
            (Some(store), Some(saved))
        }
    };
    let display = if options.accessory_node {
        include_bytes!("../tools/tv-display/accessory.html").to_vec()
    } else {
        fs::read(display).map_err(|error| {
            format!(
                "cannot read Maryport display {}: {error}",
                display.display()
            )
        })?
    };
    let listener = listen(addresses.local)?;
    let host = listener
        .local_addr()
        .map_err(|error| format!("cannot read Maryport listener address: {error}"))?
        .to_string();
    let origin = format!("http://{host}");
    let mut gateway = withrottle
        .map(|address| {
            with_maryport_plan(
                0,
                options.braking_profile,
                options.pilot,
                options.features,
                options.maryport_r13,
                |live| Gateway::bind(address, live.roster(), live.locomotives()),
            )
        })
        .transpose()?;
    // The run ID scopes cab requests, including across restarts. Replay uses
    // the recorded simulation events and does not depend on the wall clock.
    let mut run_id = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| u64::try_from(elapsed.as_micros()).ok())
        .filter(|run_id| (1..RUN_ID_LIMIT).contains(run_id))
        .ok_or("cannot allocate a Maryport run ID")?;
    if let Some(saved) = &saved {
        let next = saved
            .run_id
            .checked_add(1)
            .filter(|next| *next < RUN_ID_LIMIT)
            .ok_or("invalid run ID in Maryport checkpoint")?;
        run_id = run_id.max(next);
    }
    let mut server = Server {
        audit: Audit::start(run_id),
        last_stop: None,
        local_queue: Connections::default(),
        listener,
        phone: addresses.operator.map(PhoneStation::start).transpose()?,
        display: display.into(),
        host,
        origin,
        interval,
        checkpoint,
    };
    if options.accessory_node {
        return server.run_accessory(run_id);
    }
    let first_run = run_id;
    let mut pending_reply: Option<Responder> = None;
    loop {
        let change = with_maryport_plan(
            run_id,
            options.braking_profile,
            options.pilot,
            options.features,
            options.maryport_r13,
            |live| {
                // Both a process restart and a cab restart create a new owner
                // and commit its recovery hold before exposing a snapshot.
                if let Some(saved) = saved.take() {
                    saved
                        .restore(live)
                        .map_err(|error| format!("cannot restore Maryport checkpoint: {error}"))?;
                    // Only the new recovery hold belongs to this session.
                    let restored = live.handover_history().1.len().saturating_sub(1);
                    audit::transfers(&server.audit, live, restored, "restart");
                }
                server.persist(live)?;
                if let Some(responder) = pending_reply.take() {
                    responder.send_json(
                        "200 OK",
                        json!({"snapshot": view(live, None), "outcome": "applied"}),
                    );
                } else if run_id == first_run {
                    println!("Live Maryport at {}", server.origin);
                    if let Some(phone) = &server.phone {
                        println!("Phone operator station at {}", phone.origin());
                    }
                    if let Some(gateway) = &gateway {
                        let bound = gateway.local_addr().map_err(|error| error.to_string())?;
                        println!("WiThrottle listening on {bound}");
                    }
                    io::stdout().flush().map_err(|error| error.to_string())?;
                }
                server.run(live, gateway.as_mut())
            },
        )?;
        if let Some(gateway) = &mut gateway {
            gateway.reset_clients();
        }
        pending_reply = match change {
            SessionChange::Reset(responder) => Some(responder),
            SessionChange::RestartXo3(responder, checkpoint) => {
                saved = Some(checkpoint);
                responder
            }
        };
        run_id = run_id
            .checked_add(1)
            .filter(|next| *next < RUN_ID_LIMIT)
            .ok_or("Maryport run ID exhausted")?;
        server.audit = Audit::start(run_id);
        server.last_stop = None;
    }
}

fn listen(address: SocketAddr) -> Result<TcpListener, String> {
    let listener = TcpListener::bind(address)
        .map_err(|error| format!("cannot listen for Maryport cab: {error}"))?;
    listener
        .set_nonblocking(true)
        .map_err(|error| format!("cannot set nonblocking Maryport listener: {error}"))?;
    Ok(listener)
}

enum SessionChange {
    Reset(Responder),
    RestartXo3(Option<Responder>, SavedCheckpoint),
}

struct StopBarrier {
    stopped_at: Instant,
    revision: usize,
    blocked_through: Instant,
    // Only a running session has a latch ID and an original audit decision to link.
    latch: Option<(usize, u64)>,
}

#[derive(Default)]
struct Connections {
    waiting: VecDeque<(TcpStream, SocketAddr, Instant)>,
    backlogged: bool,
    uncertain_through: Option<Instant>,
}

impl Connections {
    // Both listeners are nonblocking. Mark waiting sockets without reading any request bodies.
    fn collect(&mut self, listener: &TcpListener, at: Instant, limit: usize) -> io::Result<()> {
        while self.waiting.len() < limit {
            match listener.accept() {
                Ok((stream, peer)) => {
                    if self.backlogged {
                        self.uncertain_through = Some(at);
                    }
                    self.waiting.push_back((stream, peer, at));
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    self.backlogged = false;
                    break;
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    fn mark_waiting(&mut self, listener: &TcpListener, at: Instant) -> io::Result<()> {
        // One lookahead distinguishes a start already behind eight views from later refills.
        self.collect(listener, at, phone::CONNECTION_LIMIT + 1)?;
        self.backlogged = self.waiting.len() > phone::CONNECTION_LIMIT;
        Ok(())
    }

    fn uncertain(&self, started: Instant) -> bool {
        self.uncertain_through.is_some_and(|end| started <= end)
    }

    fn collect_stops(
        &mut self,
        listener: &TcpListener,
        host: &str,
        origin: &str,
        phone: bool,
        stops: &mut Vec<(Request, Responder)>,
    ) -> io::Result<bool> {
        self.collect(listener, Instant::now(), phone::CONNECTION_LIMIT)?;
        // Removing a stop or an invalid peer below cannot prove the backlog was empty.
        let mut uncertain = self.waiting.len() >= phone::CONNECTION_LIMIT;
        for _ in 0..self.waiting.len() {
            let (mut stream, peer, at) = self.waiting.pop_front().unwrap();
            if phone && !phone::private_ipv4(peer.ip()) {
                continue;
            }
            match Request::waiting_stop(&mut stream, host, origin, at) {
                Ok(Some(request)) => {
                    let reply = if phone {
                        Responder::PhoneSocket(stream)
                    } else {
                        Responder::Local(stream)
                    };
                    stops.push((request, reply));
                }
                Ok(None) => self.waiting.push_back((stream, peer, at)),
                Err(_) => {
                    uncertain = true;
                    self.waiting.push_back((stream, peer, at));
                }
            }
        }
        Ok(uncertain)
    }

    fn next(
        &mut self,
        listener: &TcpListener,
    ) -> io::Result<Option<(TcpStream, SocketAddr, Instant)>> {
        self.collect(listener, Instant::now(), 1)?;
        let next = self.waiting.pop_front();
        if self.backlogged {
            self.collect(listener, Instant::now(), phone::CONNECTION_LIMIT)?;
        }
        Ok(next)
    }
}

struct Server {
    audit: Audit,
    last_stop: Option<StopBarrier>,
    local_queue: Connections,
    listener: TcpListener,
    phone: Option<PhoneStation>,
    display: Arc<[u8]>,
    host: String,
    origin: String,
    interval: Duration,
    checkpoint: Option<CheckpointStore>,
}

impl Server {
    fn xo3_checkpoint(&self, live: &MaryportLive<'_, '_>) -> Result<SavedCheckpoint, &'static str> {
        self.checkpoint
            .as_ref()
            .and_then(|store| store.load_current_session(live))
            .ok_or("XO3 restart needs the current, intact session checkpoint.")
    }

    fn persist(&mut self, live: &MaryportLive<'_, '_>) -> Result<(), String> {
        if let Some(checkpoint) = &mut self.checkpoint {
            checkpoint.sync(live)?;
        }
        Ok(())
    }

    fn tick(
        &mut self,
        live: &mut MaryportLive<'_, '_>,
        now: Instant,
    ) -> Result<Option<SavedCheckpoint>, String> {
        // Interrupt one tick after proof loss, while the shunter is still
        // braking. Reopen the journal before serving any more requests.
        let braking = live.xo3_braking_restart_pending();
        let before = live.handover_history().1.len();
        live.tick(now);
        audit::transfers(&self.audit, live, before, "tick");
        self.persist(live)?;
        if braking && live.xo3_braking_restart_pending() {
            return Ok(Some(self.xo3_checkpoint(live)?));
        }
        Ok(None)
    }

    fn poll_cab_timeouts(
        &mut self,
        live: &mut MaryportLive<'_, '_>,
        now: Instant,
    ) -> Result<(), String> {
        let before = live.handover_history().1.len();
        if live.poll_cab_timeouts(now) {
            audit::transfers(&self.audit, live, before, "cab_timeout");
            self.persist(live)?;
        }
        Ok(())
    }

    fn drain_stops(&mut self, live: &mut MaryportLive<'_, '_>) -> Result<bool, String> {
        let mut handled = false;
        while let Some(stop) = self.phone.as_ref().and_then(PhoneStation::next_stop) {
            self.serve_request(stop.request, stop.reply, live)?;
            handled = true;
        }
        Ok(handled)
    }

    fn run(
        &mut self,
        live: &mut MaryportLive<'_, '_>,
        mut gateway: Option<&mut Gateway>,
    ) -> Result<SessionChange, String> {
        if let Some(gateway) = &mut gateway {
            gateway.set_audit(self.audit.clone());
        }
        let mut next_tick = Instant::now() + self.interval;
        loop {
            // Loss of contact takes precedence over a due movement tick, even
            // when the operator has selected a very slow simulation clock.
            self.poll_cab_timeouts(live, Instant::now())?;
            self.drain_stops(live)?;
            if let Some(gateway) = &mut gateway {
                gateway.poll(live)?;
                self.persist(live)?;
                self.drain_stops(live)?;
            }
            let now = Instant::now();
            if now >= next_tick {
                if let Some(saved) = self.tick(live, now)? {
                    return Ok(SessionChange::RestartXo3(None, saved));
                }
                next_tick = now + self.interval;
            }
            let mut handled_request = false;
            let local = self
                .local_queue
                .next(&self.listener)
                .map_err(|error| format!("Maryport listener failed: {error}"))?;
            if let Some((mut stream, _, admitted)) = local {
                handled_request = true;
                if let Some(mut request) = read_request(
                    &mut stream,
                    &self.host,
                    &self.origin,
                    &self.audit,
                    "cab",
                    live.revision(),
                ) {
                    request.started = admitted;
                    if let Some(change) =
                        self.serve_request(request, Responder::Local(stream), live)?
                    {
                        return Ok(change);
                    }
                }
            }
            if let Some(phone) = &mut self.phone
                && let Some(pending) = phone
                    .poll(&self.audit, live.revision())
                    .map_err(|error| format!("Maryport phone listener failed: {error}"))?
            {
                handled_request = true;
                if let Some(change) = self.serve_request(pending.request, pending.reply, live)? {
                    return Ok(change);
                }
            }
            if !handled_request {
                thread::sleep(POLL_INTERVAL.min(next_tick.saturating_duration_since(now)));
            }
        }
    }

    fn serve_request(
        &mut self,
        request: Request,
        responder: Responder,
        live: &mut MaryportLive<'_, '_>,
    ) -> Result<Option<SessionChange>, String> {
        // Reading the request may have crossed a lease deadline. Apply the
        // disconnect before exposing state or validating a route request.
        let mut now = Instant::now();
        self.poll_cab_timeouts(live, now)?;
        let local = matches!(responder, Responder::Local(_));
        let paired_client = (!local)
            .then(|| {
                self.phone
                    .as_ref()?
                    .paired_client(request.credential.as_deref()?)
            })
            .flatten();
        // Reserve the phone namespace even before the first pairing. A local
        // lease must never collide with the next identity issued to a phone.
        let reserved =
            |client: &str| self.phone.is_some() && client.starts_with(phone::CLIENT_PREFIX);
        let view_client = if local {
            request.client.as_deref().filter(|client| !reserved(client))
        } else {
            paired_client
        };
        match (request.post, request.path.as_str()) {
            (false, "/") => responder.send(Response::new(
                "303 See Other",
                HTML,
                "Location: /cab\r\n",
                Arc::from([]),
            )),
            (false, "/cab" | "/tv") => {
                responder.send(Response::new("200 OK", HTML, "", Arc::clone(&self.display)))
            }
            (false, "/favicon.ico") => responder.send(Response::new(
                "204 No Content",
                "text/plain",
                "",
                Arc::from([]),
            )),
            (false, "/api/operator") => {
                let metadata = self.phone.as_ref().map_or_else(
                    || json!({"enabled":false,"authorized":local,"trains":[]}),
                    |phone| {
                        let trains = live
                            .roster()
                            .iter()
                            .map(|entry| entry.locomotive.as_str())
                            .collect::<Vec<_>>();
                        phone.metadata(local, paired_client.is_some(), &trains)
                    },
                );
                responder.send_json("200 OK", metadata);
            }
            (true, "/api/operator/join") if !local => {
                let phone = self
                    .phone
                    .as_mut()
                    .expect("phone listener requires phone station");
                match phone.join(&request.body) {
                    Ok(joined) => responder.send_json("200 OK", joined),
                    Err(error) => responder.reject(error),
                }
            }
            (false, "/api/state")
                if !local && request.credential.is_some() && paired_client.is_none() =>
            {
                responder.reject(PHONE_AUTH_REQUIRED);
            }
            (false, "/api/state") => responder.send_json("200 OK", json!(view(live, view_client))),
            (false, "/api/replay") if !local && paired_client.is_none() => {
                responder.reject(PHONE_AUTH_REQUIRED);
            }
            (false, "/api/replay") => {
                if live.snapshot().status != LiveStatus::Complete {
                    responder.send_json(
                        "409 Conflict",
                        json!({"error": "Recording is available when the session completes."}),
                    );
                } else {
                    let (report, disposition) = if let Some(report) =
                        live.operating_session_report()
                    {
                        (
                            serde_json::to_vec_pretty(&report),
                            "Content-Disposition: attachment; filename=\"maryport-operating-session.json\"\r\n",
                        )
                    } else {
                        (
                            serde_json::to_vec_pretty(&live.report()),
                            "Content-Disposition: attachment; filename=\"maryport-live-report.json\"\r\n",
                        )
                    };
                    let mut bytes = report.expect("serializable Maryport report");
                    bytes.push(b'\n');
                    responder.send(Response::new("200 OK", JSON, disposition, bytes.into()));
                }
            }
            (true, "/api/cab") => {
                let command = serde_json::from_slice::<CabRequest>(&request.body);
                let mut decision = audit::cab(
                    live.revision(),
                    local.then(|| live.cab_locomotive()),
                    paired_client,
                    &request,
                    command.as_ref().ok(),
                );
                if !local && paired_client.is_none() {
                    self.audit
                        .record(decision.result(false, "pairing_required"));
                    responder.reject(PHONE_AUTH_REQUIRED);
                    return Ok(None);
                }
                let command = match command {
                    Ok(command) => command,
                    Err(_) => {
                        self.audit.record(decision);
                        responder
                            .send_json("400 Bad Request", json!({"error": "Invalid cab command."}));
                        return Ok(None);
                    }
                };
                let reset = matches!(command, CabRequest::Reset { .. });
                let stop = matches!(command, CabRequest::EmergencyStop { .. });
                let clear_stop = matches!(command, CabRequest::ResetEmergencyStop { .. });
                let restart = matches!(command, CabRequest::RestartXo3 { .. });
                let client = command.client().to_owned();
                if local && reserved(&client) {
                    self.audit
                        .record(decision.result(false, "reserved_identity"));
                    responder.reject(PHONE_AUTH_REQUIRED);
                    return Ok(None);
                }
                if !local && paired_client != Some(client.as_str()) {
                    self.audit.record(decision.result(false, "wrong_phone"));
                    responder.reject((
                        "403 Forbidden",
                        "The command does not belong to this phone.",
                    ));
                    return Ok(None);
                }
                if let Err(rejection) =
                    check_target(self.phone.is_some(), local, &request, &command)
                {
                    self.audit.record(decision.result(false, rejection.1));
                    responder.reject(rejection);
                    return Ok(None);
                }
                let start = matches!(
                    command,
                    CabRequest::Start { .. }
                        | CabRequest::ManualGoods {
                            operation: GoodsAction::Start,
                            ..
                        }
                        | CabRequest::StartDrill { .. }
                        | CabRequest::StartXo3Drill { .. }
                        | CabRequest::StartAwsDrill { .. }
                );
                let traction = matches!(
                    command,
                    CabRequest::Speed {
                        speed_step: 1..,
                        ..
                    } | CabRequest::CabDrive { .. }
                );
                if start || clear_stop || traction {
                    let mut stops = Vec::new();
                    let mut uncertain = self
                        .local_queue
                        .collect_stops(&self.listener, &self.host, &self.origin, false, &mut stops)
                        .map_err(|error| format!("Maryport listener failed: {error}"))?;
                    if let Some(phone) = &mut self.phone {
                        uncertain |= phone
                            .collect_stops(&mut stops)
                            .map_err(|error| format!("Maryport phone listener failed: {error}"))?;
                    }
                    for (request, reply) in stops {
                        self.serve_request(request, reply, live)?;
                    }
                    // A phone reader can publish a stop during the listener scan.
                    self.drain_stops(live)?;
                    now = Instant::now();
                    self.poll_cab_timeouts(live, now)?;
                    decision.revision = live.revision();
                    let refill = if local {
                        self.local_queue.uncertain(request.started)
                    } else {
                        self.phone
                            .as_ref()
                            .is_some_and(|phone| phone.uncertain(request.started))
                    };
                    let stale_traction = traction && refill;
                    if let Some(last) = &self.last_stop
                        && (request.started <= last.blocked_through || stale_traction)
                    {
                        // A later cab timeout has its own revision and audit decision.
                        if clear_stop && request.started <= last.stopped_at {
                            decision.revision = last.revision;
                        }
                        self.audit
                            .record(decision.result(false, "superseded_by_stop"));
                        responder.reject(("409 Conflict", "Command superseded by emergency stop."));
                        return Ok(None);
                    }
                    // An unclassified request alone must not block a running cab's brakes.
                    if (start || clear_stop) && (uncertain || refill) {
                        self.audit
                            .record(decision.result(false, "ordering_uncertain"));
                        let message = if clear_stop {
                            "Reset order is uncertain. Check the cab state."
                        } else {
                            "Start order is uncertain. Check the cab state."
                        };
                        responder.reject(("409 Conflict", message));
                        return Ok(None);
                    }
                } else if restart && self.drain_stops(live)? {
                    // Apply published stops in their original run before XO3 checks the latch.
                    now = Instant::now();
                    self.poll_cab_timeouts(live, now)?;
                }
                let before = live.handover_history().1.len();
                if let CabRequest::LanguageCommand {
                    run_id,
                    client,
                    observed_revision,
                    source,
                    text,
                } = command
                {
                    let reply =
                        live.language_command(run_id, &client, observed_revision, source, &text);
                    decision = audit::observed(decision, live, before);
                    self.audit.record(audit::language(decision, &reply));
                    self.persist(live)?;
                    responder.send_json(
                        "200 OK",
                        json!({"snapshot": view(live, Some(&client)), "language": reply}),
                    );
                    return Ok(None);
                }
                let stop_in_ready = live.stop_in_ready(&command);
                let outcome = match request.locomotive.as_deref() {
                    Some(locomotive) => live.operator_command(locomotive, command, now),
                    None => live.command(command, now),
                };
                decision = audit::observed(decision, live, before);
                if restart && outcome == Ok(Outcome::Applied) {
                    // The held tick was persisted before dispatch. Never write
                    // over missing or damaged evidence to make a restart work.
                    match self.xo3_checkpoint(live) {
                        Ok(saved) => {
                            self.audit.record(decision.result(true, "restart_verified"));
                            return Ok(Some(SessionChange::RestartXo3(Some(responder), saved)));
                        }
                        Err(error) => {
                            self.audit.record(decision.result(false, error));
                            responder.reject(("409 Conflict", error));
                            return Ok(None);
                        }
                    }
                }
                let mut decision = audit::outcome(decision, &outcome);
                // Link only an observed latch. Always dispatch every stop first.
                let latch = if stop && outcome == Ok(Outcome::Applied) {
                    let (_, steps) = live.handover_history();
                    steps.last().and_then(|step| step.state.emergency_stop_id)
                } else {
                    None
                };
                let previous = self
                    .last_stop
                    .as_ref()
                    .and_then(|last| last.latch)
                    .filter(|(id, _)| Some(*id) == latch)
                    .map(|(_, first)| first);
                if let Some(first) = previous {
                    decision.decision = "duplicate";
                    decision.reason = "already_latched".into();
                    decision.duplicate_of = Some(first);
                }
                let sequence = self.audit.record(decision);
                let at = Instant::now();
                self.persist(live)?;
                let stopped = stop_in_ready || latch.is_some();
                if stopped || (clear_stop && outcome == Ok(Outcome::Applied)) {
                    self.local_queue
                        .mark_waiting(&self.listener, at)
                        .map_err(|error| format!("Maryport listener failed: {error}"))?;
                    if let Some(phone) = &mut self.phone {
                        phone
                            .mark_waiting(at)
                            .map_err(|error| format!("Maryport phone listener failed: {error}"))?;
                    }
                    if stopped {
                        self.last_stop = Some(StopBarrier {
                            stopped_at: at,
                            revision: live.revision(),
                            blocked_through: at,
                            latch: latch.map(|id| (id, previous.unwrap_or(sequence))),
                        });
                    } else if let Some(last) = &mut self.last_stop {
                        // Only a demand admitted after reset can restore manual traction.
                        last.blocked_through = at;
                    }
                }
                match outcome {
                    Ok(Outcome::Applied) if reset => {
                        return Ok(Some(SessionChange::Reset(responder)));
                    }
                    Ok(outcome) => responder.send_json(
                        "200 OK",
                        json!({"snapshot":view(live, Some(&client)), "outcome":outcome}),
                    ),
                    Err(error) => responder.send_json(
                        "409 Conflict",
                        json!({"snapshot":view(live, Some(&client)), "error":error}),
                    ),
                }
            }
            _ => responder.send_json("404 Not Found", json!({"error": "Unknown Maryport path."})),
        }
        Ok(None)
    }
}

fn check_target(
    enabled: bool,
    local: bool,
    request: &Request,
    command: &CabRequest,
) -> Result<(), Rejection> {
    if (!local || enabled) && matches!(command, CabRequest::ManualGoods { .. }) {
        return Err(("403 Forbidden", "Give goods orders from the local cab."));
    }
    if !local
        && matches!(
            command,
            CabRequest::RestartXo3 { .. } | CabRequest::AcknowledgeXo3WithRestart { .. }
        )
    {
        return Err(("403 Forbidden", "Restart XO3 from the local cab."));
    }
    let locomotive_command = locomotive_command(command);
    match request.locomotive.as_deref() {
        Some(_) if !enabled || !locomotive_command => {
            Err(("400 Bad Request", "Unexpected locomotive selection."))
        }
        None if !local && locomotive_command => {
            Err(("400 Bad Request", "Select a locomotive for this command."))
        }
        _ => Ok(()),
    }
}

fn locomotive_command(command: &CabRequest) -> bool {
    matches!(
        command,
        CabRequest::Acquire { .. }
            | CabRequest::Speed { .. }
            | CabRequest::Sand { .. }
            | CabRequest::Release { .. }
            | CabRequest::Heartbeat { .. }
            | CabRequest::CabDrive { .. }
            | CabRequest::CabReverser { .. }
            | CabRequest::CabHorn { .. }
            | CabRequest::CabAwsAcknowledge { .. }
    )
}

fn view(live: &MaryportLive<'_, '_>, client: Option<&str>) -> LiveSnapshot {
    let mut snapshot = live.snapshot();
    for lease in snapshot.state.leases.values_mut() {
        if lease.client.as_deref() != client {
            lease.client = None;
        }
    }
    snapshot
}

struct Request {
    started: Instant,
    post: bool,
    path: String,
    client: Option<String>,
    credential: Option<String>,
    locomotive: Option<String>,
    body: Vec<u8>,
}

impl Request {
    fn is_stop(&self) -> bool {
        self.post
            && self.path == "/api/cab"
            && matches!(
                serde_json::from_slice(&self.body),
                Ok(CabRequest::EmergencyStop { .. })
            )
    }

    // Peek without consuming ordinary or incomplete requests, even on a slow connection.
    fn waiting_stop(
        stream: &mut TcpStream,
        host: &str,
        origin: &str,
        at: Instant,
    ) -> io::Result<Option<Self>> {
        stream.set_nonblocking(true)?;
        let mut bytes = vec![0; HEADER_LIMIT + BODY_LIMIT];
        let size = match stream.peek(&mut bytes) {
            Ok(size) => size,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(None),
            Err(error) => return Err(error),
        };
        bytes.truncate(size);
        let parsed = Self::parse(host, origin, &mut bytes, at, |_, _| Err(REQUEST_TIMED_OUT));
        let Ok(request) = parsed else {
            return Ok(None);
        };
        if !request.is_stop() {
            return Ok(None);
        }
        // Consume the buffered input for the reply. A lost peer cannot retract a complete stop.
        let _ = stream.read_exact(&mut bytes);
        let _ = stream.set_write_timeout(Some(REQUEST_TIMEOUT));
        Ok(Some(request))
    }

    fn read(
        stream: &mut TcpStream,
        host: &str,
        origin: &str,
        bytes: &mut Vec<u8>,
    ) -> Result<Self, Rejection> {
        let started = Instant::now();
        let deadline = started + REQUEST_TIMEOUT;
        Self::parse(host, origin, bytes, started, |bytes, limit| {
            read_more(stream, bytes, limit, deadline, Instant::now)
        })
    }

    fn parse(
        host: &str,
        origin: &str,
        bytes: &mut Vec<u8>,
        started: Instant,
        mut more: impl FnMut(&mut Vec<u8>, usize) -> Result<(), Rejection>,
    ) -> Result<Self, Rejection> {
        let end = loop {
            if let Some(end) = bytes.windows(4).position(|part| part == b"\r\n\r\n") {
                break end;
            }
            more(bytes, HEADER_LIMIT)?;
        };
        if end + 4 > HEADER_LIMIT {
            return Err(HEADER_TOO_LARGE);
        }
        let headers = std::str::from_utf8(&bytes[..end])
            .map_err(|_| ("400 Bad Request", "Invalid HTTP headers."))?;
        let mut lines = headers.split("\r\n");
        let mut parts = lines.next().unwrap_or_default().split(' ');
        let post = match parts.next() {
            Some("GET") => false,
            Some("POST") => true,
            _ => return Err(("405 Method Not Allowed", "Use GET or POST.")),
        };
        let path = parts
            .next()
            .filter(|path| path.starts_with('/'))
            .ok_or(("400 Bad Request", "Invalid request path."))?
            .to_owned();
        if parts.next() != Some("HTTP/1.1") || parts.next().is_some() {
            return Err(("400 Bad Request", "Use HTTP/1.1."));
        }
        let headers = lines
            .map(|line| {
                line.split_once(':')
                    .ok_or(("400 Bad Request", "Invalid header."))
            })
            .collect::<Result<Vec<_>, _>>()?;
        if header(&headers, "Host")? != Some(host) {
            return Err(("403 Forbidden", "Use the configured Maryport address."));
        }
        if header(&headers, "Transfer-Encoding")?.is_some() {
            return Err(("400 Bad Request", "Transfer encoding is unsupported."));
        }
        let length = header(&headers, "Content-Length")?
            .map(str::parse::<usize>)
            .transpose()
            .map_err(|_| ("400 Bad Request", "Invalid content length."))?;
        let client = header(&headers, "X-Maryport-Cab")?.map(str::to_owned);
        let credential = header(&headers, "X-Maryport-Phone")?.map(str::to_owned);
        let locomotive = header(&headers, "X-Maryport-Locomotive")?.map(str::to_owned);
        let body_start = end + 4;
        if !post {
            if length.unwrap_or_default() != 0 {
                return Err(("400 Bad Request", "GET requests do not carry a body."));
            }
            return Ok(Self {
                started,
                post,
                path,
                client,
                credential,
                locomotive,
                body: Vec::new(),
            });
        }
        if header(&headers, "Origin")? != Some(origin) {
            return Err((
                "403 Forbidden",
                "Cab commands require the local page origin.",
            ));
        }
        let content_type = header(&headers, "Content-Type")?.unwrap_or_default();
        if !content_type
            .split(';')
            .next()
            .unwrap_or_default()
            .trim()
            .eq_ignore_ascii_case("application/json")
        {
            return Err((
                "415 Unsupported Media Type",
                "Cab commands use application/json.",
            ));
        }
        let length = length.ok_or(("411 Length Required", "Supply a content length."))?;
        if length > BODY_LIMIT {
            return Err(("413 Content Too Large", "Cab command is too large."));
        }
        let body_end = body_start + length;
        while bytes.len() < body_end {
            more(bytes, body_end)?;
        }
        Ok(Self {
            started,
            post,
            path,
            client,
            credential,
            locomotive,
            body: bytes[body_start..body_end].to_vec(),
        })
    }
}

fn read_more(
    stream: &mut TcpStream,
    bytes: &mut Vec<u8>,
    limit: usize,
    deadline: Instant,
    mut now: impl FnMut() -> Instant,
) -> Result<(), Rejection> {
    if bytes.len() >= limit {
        return Err(HEADER_TOO_LARGE);
    }
    let remaining = deadline.saturating_duration_since(now());
    if remaining.is_zero() {
        return Err(REQUEST_TIMED_OUT);
    }
    stream
        .set_read_timeout(Some(remaining))
        .map_err(|_| ("400 Bad Request", "Cannot read request."))?;
    let mut buffer = [0; 1024];
    let capacity = buffer.len().min(limit - bytes.len());
    match stream.read(&mut buffer[..capacity]) {
        Ok(0) => Err(("400 Bad Request", "Request ended early.")),
        // A socket timeout can round up. A late final fragment must not
        // complete a command after the shared header and body deadline.
        Ok(_) if now() >= deadline => Err(REQUEST_TIMED_OUT),
        Ok(count) => {
            bytes.extend_from_slice(&buffer[..count]);
            Ok(())
        }
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
            ) =>
        {
            Err(REQUEST_TIMED_OUT)
        }
        Err(_) => Err(("400 Bad Request", "Cannot read request.")),
    }
}

fn header<'a>(headers: &[(&str, &'a str)], name: &str) -> Result<Option<&'a str>, Rejection> {
    let mut matches = headers
        .iter()
        .filter(|(field, _)| field.eq_ignore_ascii_case(name));
    let value = matches.next().map(|(_, value)| value.trim());
    if matches.next().is_some() {
        return Err(("400 Bad Request", "Duplicate HTTP header."));
    }
    Ok(value)
}

fn read_request(
    stream: &mut TcpStream,
    host: &str,
    origin: &str,
    audit: &Audit,
    source: &'static str,
    revision: usize,
) -> Option<Request> {
    stream
        .set_nonblocking(false)
        .and_then(|()| stream.set_write_timeout(Some(REQUEST_TIMEOUT)))
        .ok()?;
    let mut bytes = Vec::new();
    match Request::read(stream, host, origin, &mut bytes) {
        Ok(request) => Some(request),
        Err((status, message)) => {
            if bytes.starts_with(b"POST /api/cab ") {
                let refusal = Decision::new(source, "unknown", "unknown", revision);
                audit.record(refusal.result(false, message));
            }
            Response::json(status, json!({"error": message})).write(stream);
            None
        }
    }
}

enum Responder {
    Local(TcpStream),
    PhoneSocket(TcpStream),
    #[cfg(test)]
    Phone(std::sync::mpsc::SyncSender<Response>),
}

impl Responder {
    fn send(self, response: Response) {
        match self {
            Self::Local(mut stream) | Self::PhoneSocket(mut stream) => response.write(&mut stream),
            #[cfg(test)]
            Self::Phone(reply) => {
                let _ = reply.send(response);
            }
        }
    }

    fn send_json(self, status: &'static str, body: Value) {
        self.send(Response::json(status, body));
    }

    fn reject(self, (status, message): Rejection) {
        self.send_json(status, json!({"error": message}));
    }
}

struct Response {
    status: &'static str,
    kind: &'static str,
    extra: &'static str,
    body: Arc<[u8]>,
}

impl Response {
    fn new(status: &'static str, kind: &'static str, extra: &'static str, body: Arc<[u8]>) -> Self {
        Self {
            status,
            kind,
            extra,
            body,
        }
    }

    fn json(status: &'static str, body: Value) -> Self {
        Self::new(status, JSON, "", body.to_string().into_bytes().into())
    }

    fn write(self, stream: &mut TcpStream) {
        // A lost reply never changes the controller's decision.
        let _ = self.try_write(stream);
    }

    fn try_write(self, stream: &mut TcpStream) -> io::Result<()> {
        let header = format!(
            "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\n\
             Cache-Control: no-store\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\n\
             Content-Security-Policy: default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'\r\n\
             Referrer-Policy: no-referrer\r\n{}\r\n",
            self.status,
            self.kind,
            self.body.len(),
            self.extra
        );
        stream.set_nonblocking(true)?;
        let parts = [
            io::IoSlice::new(header.as_bytes()),
            io::IoSlice::new(&self.body),
        ];
        let sent = match stream.write_vectored(&parts) {
            Ok(n) if n == header.len() + self.body.len() => return Ok(()),
            Ok(n) => n,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => 0,
            Err(error) => return Err(error),
        };
        // Only a slow reader needs a worker. Never wait for capacity on the layout writer.
        let slot = SlowReply::reserve().ok_or(io::ErrorKind::WouldBlock)?;
        let mut socket = stream.try_clone()?;
        thread::Builder::new()
            .name("maryport-http-reply".into())
            .spawn(move || {
                let _slot = slot;
                socket.set_nonblocking(false)?;
                socket.write_all(&header.as_bytes()[sent.min(header.len())..])?;
                socket.write_all(&self.body[sent.saturating_sub(header.len())..])
            })?;
        Ok(())
    }
}

struct SlowReply;

static SLOW_REPLIES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

impl SlowReply {
    fn reserve() -> Option<Self> {
        use std::sync::atomic::Ordering::Relaxed;

        SLOW_REPLIES
            .try_update(Relaxed, Relaxed, |n| {
                (n < phone::CONNECTION_LIMIT).then_some(n + 1)
            })
            .ok()
            .map(|_| Self)
    }
}

impl Drop for SlowReply {
    fn drop(&mut self) {
        SLOW_REPLIES.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[path = "audit.rs"]
    mod audit_decisions;
    mod requests;

    pub(super) fn test_request(path: &str, body: Option<Value>) -> Request {
        Request {
            started: Instant::now(),
            post: body.is_some(),
            path: path.into(),
            client: None,
            credential: None,
            locomotive: None,
            body: body.map(|v| v.to_string().into_bytes()).unwrap_or_default(),
        }
    }

    pub(super) fn test_server() -> Server {
        test_server_for(getrandom::u64().unwrap())
    }

    pub(super) fn test_server_for(run: u64) -> Server {
        let listener = listen("127.0.0.1:0".parse().unwrap()).unwrap();
        let phone =
            PhoneStation::from_listener(listen("127.0.0.1:0".parse().unwrap()).unwrap()).unwrap();
        let host = listener.local_addr().unwrap().to_string();
        Server {
            audit: Audit::start(run),
            last_stop: None,
            local_queue: Connections::default(),
            listener,
            display: Arc::from([]),
            phone: Some(phone),
            origin: format!("http://{host}"),
            host,
            interval: Duration::from_millis(100),
            checkpoint: None,
        }
    }

    #[test]
    fn xo3_interrupt_reopens_only_the_tick_published_after_loss() -> Result<(), String> {
        let dir = std::env::temp_dir().join(format!("maryport-xo3-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("session.json");
        let pilot = Some(MaryportPilot::SignalledTimetable);
        let features = LiveFeatures {
            session_recovery: true,
            ..LiveFeatures::default()
        };
        let result = with_maryport_plan(17, None, pilot, features, true, |live| {
            let mut server = test_server();
            server.checkpoint = Some(CheckpointStore::open(&path)?);
            let now = Instant::now();
            let start = CabRequest::StartXo3Drill {
                run_id: 17,
                client: "local".into(),
            };
            assert_eq!(live.command(start, now)?, Outcome::Applied);
            for _ in 0..4 {
                assert!(server.tick(live, now)?.is_none());
            }
            let restore = CabRequest::RestoreXo3Feedback {
                run_id: 17,
                client: "local".into(),
            };
            assert_eq!(live.command(restore, now)?, Outcome::Applied);
            for _ in 0..4 {
                assert!(server.tick(live, now)?.is_none());
            }
            let proved = live.snapshot().state;
            let arm = CabRequest::AcknowledgeXo3WithRestart {
                run_id: 17,
                client: "local".into(),
                epoch: proved.xo3.unwrap().yard.epoch,
                sample_tick: proved.railway.tick,
            };
            assert_eq!(live.command(arm, now)?, Outcome::Applied);
            for _ in 0..12 {
                assert!(server.tick(live, now)?.is_none());
            }
            let loss = fs::read(&path).unwrap();
            let saved = server.tick(live, now)?.expect("first braking tick");
            let moving = live.snapshot().state;
            assert_eq!(moving.railway.tick, proved.railway.tick + 13);
            // Even the immediately preceding valid journal is too old.
            fs::write(&path, &loss).unwrap();
            assert!(server.xo3_checkpoint(live).is_err());
            assert_eq!(fs::read(&path).unwrap(), loss);
            with_maryport_plan(18, None, pilot, features, true, |fresh| {
                saved.restore(fresh)?;
                let held = fresh.snapshot().state;
                assert!(held.recovery_required);
                assert_eq!(held.railway, moving.railway);
                assert!(server.tick(fresh, now)?.is_none());
                assert!(server.xo3_checkpoint(fresh).is_ok());
                Ok(())
            })
        });
        fs::remove_dir_all(dir).unwrap();
        result
    }

    #[test]
    fn local_cab_cannot_use_a_paired_phone_identity() {
        let mut server = test_server();
        let phone = server.phone.as_mut().unwrap();
        let invitation = phone.metadata(true, false, &[]);
        let (_, code) = invitation["join_url"]
            .as_str()
            .unwrap()
            .split_once("#join=")
            .unwrap();
        let join = json!({"code":code}).to_string();
        let joined = phone.join(join.as_bytes()).unwrap();
        let client = joined["client"].as_str().unwrap();
        with_maryport_live_features(
            12,
            None,
            Some(MaryportPilot::SignalledTimetable),
            LiveFeatures::default(),
            |live| {
                let now = Instant::now();
                let start = CabRequest::Start {
                    run_id: 12,
                    client: "local".into(),
                };
                assert_eq!(live.command(start, now)?, Outcome::Applied);
                live.tick(now);
                let acquire = CabRequest::Acquire {
                    run_id: 12,
                    client: client.into(),
                };
                assert_eq!(
                    live.operator_command("shunter", acquire, now)?,
                    Outcome::Acquired
                );
                let before = live.snapshot();
                assert!(!before.state.railway.locks.is_empty());
                let request = Request {
                    started: Instant::now(),
                    post: true,
                    path: "/api/cab".into(),
                    client: None,
                    credential: None,
                    locomotive: Some("shunter".into()),
                    body: serde_json::to_vec(&json!({
                        "action": "release", "run_id": 12,
                        "client": client, "epoch": before.state.leases["shunter"].epoch
                    }))
                    .unwrap(),
                };
                let mut local_reply = |request| -> Result<String, String> {
                    let address = server.listener.local_addr().unwrap();
                    let mut socket = TcpStream::connect(address).unwrap();
                    let (connection, _) = server.listener.accept().unwrap();
                    assert!(
                        server
                            .serve_request(request, Responder::Local(connection), live)?
                            .is_none()
                    );
                    let mut reply = String::new();
                    socket.read_to_string(&mut reply).unwrap();
                    Ok(reply)
                };
                let denied = local_reply(request)?;
                assert!(denied.starts_with("HTTP/1.1 403 Forbidden"));
                let view = local_reply(Request {
                    started: Instant::now(),
                    post: false,
                    path: "/api/state".into(),
                    client: Some(client.into()),
                    credential: None,
                    locomotive: None,
                    body: Vec::new(),
                })?;
                let (_, body) = view.split_once("\r\n\r\n").unwrap();
                let snapshot: Value = serde_json::from_str(body).unwrap();
                let lease = &snapshot["state"]["leases"]["shunter"];
                assert_eq!(lease["owner"], "manual");
                assert!(lease["client"].is_null());
                assert_eq!(live.snapshot().state, before.state);
                assert_eq!(live.snapshot().revision, before.revision);
                Ok(())
            },
        )
        .unwrap();
    }

    #[test]
    fn phone_commands_require_pairing_and_the_authenticated_identity() {
        let mut server = test_server();
        let invitation = server.phone.as_ref().unwrap().metadata(true, false, &[]);
        let (_, code) = invitation["join_url"]
            .as_str()
            .unwrap()
            .split_once("#join=")
            .unwrap();
        with_maryport_live_features(12, None, Some(MaryportPilot::SignalledTimetable), LiveFeatures {
            live_language: true,
            ..LiveFeatures::default()
        }, |live| {
            let mut call = |path: &str, credential: Option<&str>, payload: Value| {
                let (reply, response) = mpsc::sync_channel(1);
                let request = Request {
                    started: Instant::now(),
                    post: true,
                    path: path.to_owned(),
                    client: None,
                    credential: credential.map(str::to_owned),
                    locomotive: None,
                    body: payload.to_string().into_bytes(),
                };
                assert!(
                    server
                        .serve_request(request, Responder::Phone(reply), live)
                        .unwrap()
                        .is_none()
                );
                response.try_recv().unwrap()
            };
            let start = json!({"action":"start", "run_id":12, "client":"phone-1"});
            assert_eq!(
                call("/api/cab", None, start.clone()).status,
                "403 Forbidden"
            );
            assert_eq!(
                call("/api/cab", Some("stale"), start.clone()).status,
                "403 Forbidden"
            );
            let joined = call("/api/operator/join", None, json!({"code":code}));
            assert_eq!(joined.status, "200 OK");
            let joined: Value = serde_json::from_slice(&joined.body).unwrap();
            let credential = joined["credential"].as_str();
            let foreign_command = json!({"action":"start", "run_id":12, "client":"phone-2"});
            assert_eq!(
                call("/api/cab", credential, foreign_command).status,
                "403 Forbidden"
            );
            let restart = json!({"action":"restart_xo3", "run_id":12, "client":"phone-1"});
            assert_eq!(
                call("/api/cab", credential, restart).status,
                "403 Forbidden"
            );
            let interrupt = json!({
                "action": "acknowledge_xo3_with_restart", "run_id": 12, "client": "phone-1",
                "epoch": 2, "sample_tick": 8
            });
            assert_eq!(
                call("/api/cab", credential, interrupt).status,
                "403 Forbidden"
            );
            let goods = json!({
                "action":"manual_goods", "run_id":12, "client":"phone-1", "operation":"start"
            });
            assert_eq!(call("/api/cab", credential, goods).status, "403 Forbidden");
            let unselected = json!({"action":"acquire", "run_id":12, "client":"phone-1"});
            assert_eq!(
                call("/api/cab", credential, unselected).status,
                "400 Bad Request"
            );
            let started = call("/api/cab", credential, start);
            let started: Value = serde_json::from_slice(&started.body).unwrap();
            assert_eq!(started["outcome"], "applied");

            // Let the shunter clear the passenger's opening route while the
            // passenger is still awaiting its language dispatch request.
            let start = Instant::now();
            let mut before = live.snapshot();
            for tick in 1..20 {
                live.tick(start + Duration::from_millis(100 * tick));
                before = live.snapshot();
                if before.state.railway.locomotives.iter().any(|train| {
                    train.id == "shunter" && train.active_route.as_deref() == Some("shunt-to-siding")
                }) {
                    break;
                }
            }
            let phone_origin = server.phone.as_ref().unwrap().origin().to_owned();
            let command = json!({
                "action":"language_command", "run_id":12, "client":"phone-1",
                "observed_revision":before.revision, "source":"voice",
                "text":"Please, send passenger via Up main."
            });
            for (origin, credential) in [
                ("http://other.example", credential),
                (phone_origin.as_str(), None),
                (phone_origin.as_str(), Some("stale")),
            ] {
                assert_eq!(post_language(&mut server, live, origin, credential, &command).status, "403 Forbidden");
            }
            let mut mismatched_client = command.clone();
            mismatched_client["client"] = json!("phone-2");
            assert_eq!(post_language(&mut server, live, &phone_origin, credential, &mismatched_client).status, "403 Forbidden");
            assert_eq!(live.snapshot().state, before.state);

            let dispatched = post_language(&mut server, live, &phone_origin, credential, &command);
            assert_eq!(dispatched.status, "200 OK");
            let dispatched: Value = serde_json::from_slice(&dispatched.body).unwrap();
            assert_eq!(dispatched["language"], json!({
                "intent":{"type":"reserve_route","locomotive":"passenger","route":"passenger-via-up"},
                "outcome":{"type":"control","result":"granted"}
            }));
            let locked = live.snapshot();
            assert!(locked.state.railway.locks.values().any(|lock| lock.locomotive == "passenger"));

            let repeated = post_language(&mut server, live, &phone_origin, credential, &command);
            assert_eq!(repeated.status, "200 OK");
            let repeated: Value = serde_json::from_slice(&repeated.body).unwrap();
            assert_eq!(repeated["language"], json!({
                "intent": null, "outcome": {"type": "stale_context"}
            }));
            assert_eq!(live.snapshot().state, locked.state);
            Ok(())
        })
        .unwrap();
    }

    fn post_language(
        server: &mut Server,
        live: &mut MaryportLive<'_, '_>,
        origin: &str,
        credential: Option<&str>,
        body: &Value,
    ) -> Response {
        let expected_origin = server.phone.as_ref().unwrap().origin();
        let host = expected_origin.strip_prefix("http://").unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (mut connection, _) = listener.accept().unwrap();
        let payload = serde_json::to_vec(body).unwrap();
        write!(client, "POST /api/cab HTTP/1.1\r\nHost: {host}\r\nOrigin: {origin}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n", payload.len()).unwrap();
        if let Some(credential) = credential {
            write!(client, "X-Maryport-Phone: {credential}\r\n").unwrap();
        }
        client.write_all(b"\r\n").unwrap();
        client.write_all(&payload).unwrap();
        match Request::read(&mut connection, host, expected_origin, &mut Vec::new()) {
            Ok(request) => {
                let (reply, response) = mpsc::sync_channel(1);
                assert!(
                    server
                        .serve_request(request, Responder::Phone(reply), live)
                        .unwrap()
                        .is_none()
                );
                response.try_recv().unwrap()
            }
            Err((status, message)) => Response::json(status, json!({"error":message})),
        }
    }

    #[test]
    fn duplicate_phone_identity_or_locomotive_selection_is_rejected() {
        for header_name in ["x-maryport-phone", "x-maryport-locomotive"] {
            let headers = vec![(header_name, "one"), (header_name, "two")];
            assert_eq!(
                header(&headers, header_name),
                Err(("400 Bad Request", "Duplicate HTTP header."))
            );
        }
    }
}
