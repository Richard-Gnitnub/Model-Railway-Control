use std::{
    fmt::Write as _,
    io,
    net::{IpAddr, SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc::{self, Receiver, SyncSender, TrySendError},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use qrcode::{Color, QrCode};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Audit, CabRequest, Rejection, Request, Responder, audit, listen, read_request};

pub(super) const CLIENT_PREFIX: &str = "phone-";
const PHONE_LIMIT: usize = 16;
pub(super) const CONNECTION_LIMIT: usize = 8;
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(2);
const BAD_INVITATION: Rejection = ("403 Forbidden", "Scan the pairing code on the local TV.");

pub(super) struct PhoneStation {
    listener: TcpListener,
    connections: super::Connections,
    host: String,
    origin: String,
    invitation: String,
    qr: Vec<String>,
    phones: Vec<Phone>,
    responses: Receiver<PendingRequest>,
    request_queue: SyncSender<PendingRequest>,
    stops: Receiver<PendingRequest>,
    stop_queue: SyncSender<PendingRequest>,
    workers: Vec<JoinHandle<()>>,
    reading: Arc<AtomicUsize>,
}

struct PendingRead(Arc<AtomicUsize>);

impl Drop for PendingRead {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Release);
    }
}

pub(super) struct PendingRequest {
    pub(super) request: Request,
    pub(super) reply: Responder,
    deadline: Instant,
}

fn audit_queue_failure(error: TrySendError<PendingRequest>, audit: &Audit, revision: usize) {
    let request = match error {
        TrySendError::Full(pending) | TrySendError::Disconnected(pending) => pending.request,
    };
    if request.post && request.path == "/api/cab" {
        let command = serde_json::from_slice(&request.body).ok();
        let entry = audit::cab(revision, None, None, &request, command.as_ref());
        audit.record(entry.result(false, "queue_unavailable"));
    }
}

struct Phone {
    credential: String,
    client: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Join {
    code: String,
}

impl PhoneStation {
    pub(super) fn start(address: SocketAddr) -> Result<Self, String> {
        if !private_ipv4(address.ip()) {
            return Err("The phone operator station requires a private IPv4 address.".to_owned());
        }
        Self::from_listener(listen(address)?)
    }

    pub(super) fn from_listener(listener: TcpListener) -> Result<Self, String> {
        let host = listener
            .local_addr()
            .map_err(|error| error.to_string())?
            .to_string();
        let origin = format!("http://{host}");
        let invitation = random_token::<16>()?;
        let qr = qr_rows(&join_url(&origin, &invitation))?;
        let (request_queue, responses) = mpsc::sync_channel(CONNECTION_LIMIT);
        let (stop_queue, stops) = mpsc::sync_channel(CONNECTION_LIMIT);
        Ok(Self {
            listener,
            connections: super::Connections::default(),
            host,
            origin,
            invitation,
            qr,
            phones: Vec::new(),
            responses,
            request_queue,
            stops,
            stop_queue,
            workers: Vec::new(),
            reading: Arc::default(),
        })
    }

    pub(super) fn origin(&self) -> &str {
        &self.origin
    }

    pub(super) fn mark_waiting(&mut self, at: Instant) -> io::Result<()> {
        self.connections.mark_waiting(&self.listener, at)
    }

    pub(super) fn uncertain(&self, started: Instant) -> bool {
        self.connections.uncertain(started)
    }

    pub(super) fn collect_stops(
        &mut self,
        stops: &mut Vec<(Request, Responder)>,
    ) -> io::Result<bool> {
        let uncertain = self.connections.collect_stops(
            &self.listener,
            &self.host,
            &self.origin,
            true,
            stops,
        )?;
        // The writer drains published stops after checking for readers still holding one.
        Ok(uncertain || self.reading.load(Ordering::Acquire) != 0)
    }

    pub(super) fn poll(
        &mut self,
        audit: &Audit,
        revision: usize,
    ) -> io::Result<Option<PendingRequest>> {
        self.workers.retain(|worker| !worker.is_finished());
        if self.workers.len() < CONNECTION_LIMIT
            && let Some((stream, peer, admitted)) = self.connections.next(&self.listener)?
            && private_ipv4(peer.ip())
        {
            self.start_worker(stream, admitted, audit, revision)?;
        }
        Ok(self.next_request(Instant::now(), audit, revision))
    }

    fn start_worker(
        &mut self,
        mut stream: TcpStream,
        admitted: Instant,
        audit: &Audit,
        revision: usize,
    ) -> io::Result<()> {
        let host = self.host.clone();
        let origin = self.origin.clone();
        let request_queue = self.request_queue.clone();
        let stop_queue = self.stop_queue.clone();
        let audit = audit.clone();
        self.reading.fetch_add(1, Ordering::Relaxed);
        let reading = PendingRead(Arc::clone(&self.reading));
        let worker = thread::Builder::new()
            .name("maryport-phone-http".into())
            .spawn(move || {
                let Some(mut request) =
                    read_request(&mut stream, &host, &origin, &audit, "phone", revision)
                else {
                    return;
                };
                request.started = admitted;
                let pending = PendingRequest {
                    request,
                    reply: Responder::PhoneSocket(stream),
                    deadline: Instant::now() + RESPONSE_TIMEOUT,
                };
                // Only the worker may wait for stop capacity. The writer still checks authority.
                let sent = if pending.request.is_stop() {
                    stop_queue
                        .send(pending)
                        .map_err(|error| TrySendError::Disconnected(error.0))
                } else {
                    // An ordinary start must not count its own reader against it.
                    drop(reading);
                    request_queue.try_send(pending)
                };
                if let Err(error) = sent {
                    audit_queue_failure(error, &audit, revision);
                }
            })?;
        self.workers.push(worker);
        Ok(())
    }

    pub(super) fn next_stop(&self) -> Option<PendingRequest> {
        self.stops.try_recv().ok()
    }

    fn next_request(&self, now: Instant, audit: &Audit, revision: usize) -> Option<PendingRequest> {
        if let Some(stop) = self.next_stop() {
            return Some(stop);
        }
        self.responses.try_iter().find(|pending| {
            if now < pending.deadline {
                return true;
            }
            // An expired request must not leave a cab command waiting to run.
            // Late emergency stops still go through normal pairing and run checks.
            let request = &pending.request;
            if !request.post || request.path != "/api/cab" {
                return false;
            }
            let command = serde_json::from_slice(&request.body).ok();
            if matches!(command, Some(CabRequest::EmergencyStop { .. })) {
                return true;
            }
            let paired = request
                .credential
                .as_deref()
                .and_then(|token| self.paired_client(token));
            let entry = audit::cab(revision, None, paired, request, command.as_ref());
            audit.record(entry.result(false, "queue_expired"));
            false
        })
    }

    pub(super) fn metadata(&self, local: bool, paired: bool, trains: &[&str]) -> Value {
        if local {
            json!({
                "enabled": true,
                "authorized": true,
                "trains": trains,
                "join_url": join_url(&self.origin, &self.invitation),
                "qr": self.qr,
            })
        } else {
            json!({"enabled": true, "authorized": paired, "trains": trains})
        }
    }

    pub(super) fn paired_client(&self, credential: &str) -> Option<&str> {
        self.phones
            .iter()
            .find(|phone| token_eq(credential, &phone.credential))
            .map(|phone| phone.client.as_str())
    }

    pub(super) fn join(&mut self, body: &[u8]) -> Result<Value, Rejection> {
        let join: Join = serde_json::from_slice(body)
            .map_err(|_| ("400 Bad Request", "Invalid phone pairing request."))?;
        if !token_eq(&join.code, &self.invitation) {
            return Err(BAD_INVITATION);
        }
        if self.phones.len() >= PHONE_LIMIT {
            return Err(("409 Conflict", "The phone pairing limit has been reached."));
        }
        let credential = random_token::<32>().map_err(|_| {
            (
                "503 Service Unavailable",
                "Cannot allocate a phone credential.",
            )
        })?;
        // The identity is recorded in replay. The credential remains in the transport.
        let client = format!("{CLIENT_PREFIX}{}", self.phones.len() + 1);
        let result = json!({"client": client, "credential": credential});
        self.phones.push(Phone { credential, client });
        Ok(result)
    }
}

pub(super) fn private_ipv4(address: IpAddr) -> bool {
    matches!(address, IpAddr::V4(address) if address.is_private())
}

fn random_token<const N: usize>() -> Result<String, String> {
    let mut bytes = [0_u8; N];
    getrandom::fill(&mut bytes)
        .map_err(|error| format!("cannot generate phone credential: {error}"))?;
    let mut token = String::with_capacity(N * 2);
    for byte in bytes {
        write!(token, "{byte:02x}").expect("writing to a string cannot fail");
    }
    Ok(token)
}

fn token_eq(provided: &str, expected: &str) -> bool {
    provided.len() == expected.len()
        && provided
            .bytes()
            .zip(expected.bytes())
            .fold(0, |difference, (left, right)| difference | (left ^ right))
            == 0
}

fn join_url(origin: &str, invitation: &str) -> String {
    format!("{origin}/cab#join={invitation}")
}

fn qr_rows(url: &str) -> Result<Vec<String>, String> {
    let code =
        QrCode::new(url).map_err(|error| format!("cannot encode phone pairing QR: {error}"))?;
    Ok(code
        .to_colors()
        .chunks_exact(code.width())
        .map(|row| {
            row.iter()
                .map(|color| if *color == Color::Dark { '1' } else { '0' })
                .collect()
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paired_server() -> (super::super::Server, u64, String) {
        let run = getrandom::u64().unwrap();
        let mut server = super::super::tests::test_server_for(run);
        let station = server.phone.as_mut().unwrap();
        let invitation = json!({"code": station.invitation}).to_string();
        let joined = station.join(invitation.as_bytes()).unwrap();
        (server, run, joined["credential"].as_str().unwrap().into())
    }

    fn phone_message(station: &PhoneStation, token: &str, action: &str) -> String {
        let host = station.listener.local_addr().unwrap();
        let body = json!({"action":action,"client":"phone-1","run_id":12}).to_string();
        format!(
            "POST /api/cab HTTP/1.1\r\nHost: {host}\r\nOrigin: http://{host}\r\n\
             X-Maryport-Phone: {token}\r\nContent-Type: application/json\r\n\
             Content-Length: {}\r\n\r\n{body}",
            body.len()
        )
    }

    fn send_phone(station: &PhoneStation, token: &str, action: &str) -> TcpStream {
        use std::io::Write;

        let mut client = TcpStream::connect(&station.host).unwrap();
        client.set_read_timeout(Some(RESPONSE_TIMEOUT)).unwrap();
        let message = phone_message(station, token, action);
        client.write_all(message.as_bytes()).unwrap();
        client
    }

    fn submit_stop(station: &mut PhoneStation, token: &str, audit: &Audit) -> TcpStream {
        let client = send_phone(station, token, "emergency_stop");
        admit_loopback(station, audit);
        client
    }

    // Exercise the paired reader after the separately tested private IPv4 restriction.
    fn admit_loopback(station: &mut PhoneStation, audit: &Audit) {
        let accepted = station.connections.next(&station.listener).unwrap();
        let (stream, _, admitted) = accepted.unwrap();
        station.start_worker(stream, admitted, audit, 0).unwrap();
    }

    #[test]
    fn local_invite_pairs_distinct_phones_without_disclosing_their_credentials() {
        let mut station =
            PhoneStation::from_listener(listen("127.0.0.1:0".parse().unwrap()).unwrap()).unwrap();
        let trains = ["shunter", "passenger"];
        let metadata = station.metadata(true, false, &trains);
        let join_url = metadata["join_url"].as_str().unwrap();
        let (_, invite) = join_url.split_once("#join=").unwrap();
        let matrix = metadata["qr"].as_array().unwrap();
        assert!(matrix.len() >= 21);
        assert!(matrix.iter().all(|row| {
            let row = row.as_str().unwrap();
            row.len() == matrix.len() && row.bytes().all(|bit| bit == b'0' || bit == b'1')
        }));
        assert_eq!(station.join(br#"{"code":"bogus"}"#), Err(BAD_INVITATION));

        let join = json!({"code":invite}).to_string();
        let first = station.join(join.as_bytes()).unwrap();
        let second = station.join(join.as_bytes()).unwrap();
        assert_ne!(first["client"], second["client"]);
        assert_ne!(first["credential"], second["credential"]);
        assert_eq!(
            station.paired_client(first["credential"].as_str().unwrap()),
            first["client"].as_str()
        );
        assert_eq!(station.paired_client(invite), None);
        assert_eq!(
            station.paired_client(first["client"].as_str().unwrap()),
            None
        );
        assert_eq!(
            station.metadata(false, true, &trains),
            json!({"enabled":true, "authorized":true, "trains":trains})
        );
        assert_eq!(
            station.metadata(false, false, &trains),
            json!({"enabled":true, "authorized":false, "trains":trains})
        );
    }

    #[test]
    fn phone_worker_records_only_cab_refusals_when_the_queue_is_full() -> io::Result<()> {
        use crate::maryport_http::tests::test_request;
        use std::io::Write;

        let mut station =
            PhoneStation::from_listener(listen("127.0.0.1:0".parse().unwrap()).unwrap()).unwrap();
        let host = station.listener.local_addr()?;
        let run = getrandom::u64().unwrap();
        let audit = Audit::start(run);
        let peer = TcpStream::connect(host)?;
        assert!(station.poll(&audit, 5)?.is_none());
        assert!(station.workers.is_empty());
        drop(peer);

        // Exercise the HTTP worker separately from the private network admission check.
        let send = |station: &mut PhoneStation, message: &str| -> io::Result<TcpStream> {
            let mut client = TcpStream::connect(host)?;
            client.set_read_timeout(Some(RESPONSE_TIMEOUT))?;
            client.write_all(message.as_bytes())?;
            let (stream, _) = station.listener.accept()?;
            station.start_worker(stream, Instant::now(), &audit, 5)?;
            Ok(client)
        };
        let view = format!("GET /api/operator HTTP/1.1\r\nHost: {host}\r\n\r\n");
        let client = send(&mut station, &view)?;
        let pending = station.responses.recv_timeout(RESPONSE_TIMEOUT).unwrap();
        assert_eq!(pending.request.path, "/api/operator");
        let metadata = station.metadata(false, false, &[]);
        pending.reply.send_json("200 OK", metadata);
        assert!(io::read_to_string(client)?.starts_with("HTTP/1.1 200 OK"));

        let abandoned = send(&mut station, &view)?;
        drop(station.responses.recv_timeout(RESPONSE_TIMEOUT).unwrap());
        assert!(io::read_to_string(abandoned)?.is_empty());
        let bad = format!("POST /api/cab HTTP/1.1\r\nHost: {host}\r\n\r\n");
        let rejected = send(&mut station, &bad)?;
        assert!(io::read_to_string(rejected)?.starts_with("HTTP/1.1 403 Forbidden"));

        for _ in 0..CONNECTION_LIMIT {
            let pending = PendingRequest {
                request: test_request("/api/operator", None),
                reply: Responder::Phone(mpsc::sync_channel(1).0),
                deadline: Instant::now(),
            };
            station.request_queue.try_send(pending).unwrap();
        }
        let body = json!({"action":"acquire", "client":"private-claim", "run_id":run}).to_string();
        let post = format!(
            "POST /api/cab HTTP/1.1\r\nHost: {host}\r\nOrigin: http://{host}\r\n\
             X-Maryport-Phone: private-token\r\nX-Maryport-Locomotive: shunter\r\n\
             Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        for message in [view, post.replace("/api/cab", "/api/operator/join"), post] {
            assert!(io::read_to_string(send(&mut station, &message)?)?.is_empty());
        }
        assert!(station.next_request(Instant::now(), &audit, 5).is_none());
        let data = crate::audit_test::read(None, run, 2);
        assert!(!data.contains("private-"));
        let mut rows = data
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap());
        let origin = rows.next().unwrap();
        assert_eq!(
            origin["reason"],
            "Cab commands require the local page origin."
        );
        let full = rows.next().unwrap();
        assert_eq!(full["source"], "phone");
        assert_eq!(full["operator"], "unknown");
        assert_eq!(full["action"], "acquire");
        assert_eq!(full["target"], "shunter");
        assert_eq!(full["decision"], "refused");
        assert_eq!(full["reason"], "queue_unavailable");
        Ok(())
    }

    #[test]
    fn paired_stop_preempts_a_full_queue_even_after_the_reply_is_lost() -> Result<(), String> {
        use crate::maryport_http::tests::test_request;
        use model_railway_control::{
            handover::{EmergencyStopState, Outcome},
            maryport_live::{MaryportPilot, replay_operating_session, with_maryport_live_pilot},
        };

        let (mut server, run, token) = paired_server();
        let station = server.phone.as_mut().unwrap();
        let now = Instant::now();
        for _ in 0..CONNECTION_LIMIT {
            let pending = PendingRequest {
                request: test_request("/api/state", None),
                reply: Responder::Phone(mpsc::sync_channel(1).0),
                deadline: now + RESPONSE_TIMEOUT,
            };
            station.request_queue.try_send(pending).unwrap();
        }
        drop(submit_stop(station, &token, &server.audit));
        station.workers.pop().unwrap().join().unwrap();

        // Poll at the same logical instant so every ordinary request is still eligible.
        let first = station.next_request(now, &server.audit, 0).unwrap();
        assert_eq!(first.request.path, "/api/cab");
        let pilot = Some(MaryportPilot::SignalledTimetable);
        with_maryport_live_pilot(12, None, pilot, |live| {
            let start = CabRequest::Start {
                run_id: 12,
                client: "local".into(),
            };
            assert_eq!(live.command(start, now)?, Outcome::Applied);
            live.tick(now);
            let moving = live.snapshot().state;
            assert!(moving.leases["shunter"].requested_speed_mm_per_tick > 0);
            assert!(!moving.railway.locks.is_empty());
            server.serve_request(first.request, first.reply, live)?;
            let stopping = live.snapshot().state;
            assert_eq!(stopping.emergency_stop, Some(EmergencyStopState::Stopping));
            assert_eq!(stopping.leases["shunter"].requested_speed_mm_per_tick, 0);
            live.tick(Instant::now());
            let stopped = live.snapshot().state;
            assert_eq!(
                stopped.emergency_stop,
                Some(EmergencyStopState::StandstillVerified)
            );
            assert_eq!(stopped.railway.locks, moving.railway.locks);
            let report = live.operating_session_report().unwrap();
            assert_eq!(replay_operating_session(&report)?, report);
            Ok(())
        })?;
        let data = crate::audit_test::read(None, run, 1);
        assert!(!data.contains(&token));
        let row: Value = serde_json::from_str(&data).unwrap();
        assert_eq!(row["operator"], "phone-1");
        assert_eq!(row["action"], "emergency_stop");
        assert_eq!(row["decision"], "accepted");
        Ok(())
    }

    #[test]
    fn outstanding_phone_and_display_replies_leave_stop_admission_open() -> Result<(), String> {
        use crate::maryport_http::{REQUEST_TIMEOUT, Responder, tests::test_request};
        use model_railway_control::{
            handover::{EmergencyStopState, Outcome},
            maryport_live::{MaryportPilot, replay_operating_session, with_maryport_live_pilot},
        };
        use std::io::Write;

        let (mut server, run, token) = paired_server();
        server.display = vec![b'x'; 8 * 1024 * 1024].into();
        let pilot = Some(MaryportPilot::SignalledTimetable);
        with_maryport_live_pilot(12, None, pilot, |live| {
            let start = CabRequest::Start {
                run_id: 12,
                client: "local".into(),
            };
            let now = Instant::now();
            assert_eq!(live.command(start, now)?, Outcome::Applied);
            live.tick(now);
            let moving = live.snapshot().state;
            assert!(moving.leases["shunter"].requested_speed_mm_per_tick > 0);
            assert!(!moving.railway.locks.is_empty());

            let station = server.phone.as_mut().unwrap();
            let address = station.listener.local_addr().unwrap();
            let get = format!("GET /api/state HTTP/1.1\r\nHost: {address}\r\n\r\n");
            let mut held = Vec::new();
            for _ in 0..CONNECTION_LIMIT {
                let mut client = TcpStream::connect(address).unwrap();
                client.write_all(get.as_bytes()).unwrap();
                admit_loopback(station, &server.audit);
                let pending = station.responses.recv_timeout(RESPONSE_TIMEOUT).unwrap();
                held.push((client, pending));
            }
            // A slow display cannot read its body until the cab has stopped the train.
            let display = TcpStream::connect(server.listener.local_addr().unwrap()).unwrap();
            display.set_read_timeout(Some(RESPONSE_TIMEOUT)).unwrap();
            let (socket, _) = server.listener.accept().unwrap();
            socket.set_write_timeout(Some(REQUEST_TIMEOUT)).unwrap();
            let request = test_request("/cab", None);
            server.serve_request(request, Responder::Local(socket), live)?;

            // The public listener must still accept and reject a loopback peer.
            // Send the paired request through the same reader after that address check.
            let station = server.phone.as_mut().unwrap();
            let _probe = TcpStream::connect(address).unwrap();
            assert!(station.poll(&server.audit, 0).unwrap().is_none());
            let admitted = match station.listener.accept() {
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => true,
                Ok(_) => false,
                Err(error) => panic!("{error}"),
            };
            let phone = submit_stop(station, &token, &server.audit);
            let stop = station.stops.recv_timeout(RESPONSE_TIMEOUT).unwrap();
            server.serve_request(stop.request, stop.reply, live)?;
            let response = io::read_to_string(phone).unwrap();
            assert!(response.starts_with("HTTP/1.1 200"));
            live.tick(Instant::now());
            let stopped = live.snapshot().state;
            assert_eq!(
                stopped.emergency_stop,
                Some(EmergencyStopState::StandstillVerified)
            );
            assert_eq!(stopped.railway.locks, moving.railway.locks);
            assert_eq!(stopped.leases["shunter"].requested_speed_mm_per_tick, 0);
            let page = io::read_to_string(display).unwrap();
            let (_, body) = page.split_once("\r\n\r\n").unwrap();
            assert_eq!((admitted, body.len()), (true, server.display.len()));
            assert!(body.as_bytes() == server.display.as_ref());
            drop(held);
            let report = live.operating_session_report().unwrap();
            assert_eq!(replay_operating_session(&report)?, report);
            Ok(())
        })?;
        let data = crate::audit_test::read(None, run, 1);
        let row: Value = serde_json::from_str(&data).unwrap();
        assert_eq!(row["action"], "emergency_stop");
        assert_eq!(row["decision"], "accepted");
        Ok(())
    }

    #[test]
    fn writer_latches_a_ready_stop_before_the_next_tick_and_queued_view() {
        use crate::maryport_http::{SessionChange, tests::test_request};
        use model_railway_control::{
            handover::Outcome,
            maryport_live::{
                LiveFeatures, MaryportPilot, replay_operating_session, with_maryport_plan,
            },
            withrottle::Gateway,
        };
        use std::io::Write;

        let (mut server, _, token) = paired_server();
        server.interval = Duration::from_millis(1);
        let station = server.phone.as_mut().unwrap();
        let queue = station.request_queue.clone();
        let enqueue = |path, body| {
            let (reply, response) = mpsc::sync_channel(1);
            let mut request = test_request(path, body);
            request.credential = Some(token.clone());
            let pending = PendingRequest {
                request,
                reply: Responder::Phone(reply),
                deadline: Instant::now() + RESPONSE_TIMEOUT,
            };
            queue.try_send(pending).unwrap();
            response
        };
        let view = enqueue("/api/state", None);
        let phone = submit_stop(station, &token, &server.audit);
        station.workers.pop().unwrap().join().unwrap();
        let mut invalid = TcpStream::connect(server.listener.local_addr().unwrap()).unwrap();
        invalid.set_read_timeout(Some(RESPONSE_TIMEOUT)).unwrap();
        let extra = b"GET /api/state HTTP/1.1 extra\r\n\r\n";
        invalid.write_all(extra).unwrap();
        let worker = thread::spawn(move || {
            let pilot = Some(MaryportPilot::Automatic);
            let features = LiveFeatures::default();
            with_maryport_plan(12, None, pilot, features, true, |live| {
                let start = CabRequest::Start {
                    run_id: 12,
                    client: "local".into(),
                };
                let now = Instant::now();
                assert_eq!(live.command(start, now)?, Outcome::Applied);
                for _ in 0..260 {
                    live.tick(now);
                    let trains = live.snapshot().state.railway.locomotives;
                    let down = trains.iter().find(|t| t.id == "passenger-down").unwrap();
                    if down.speed_mm_per_tick > 0 {
                        break;
                    }
                }
                let moving = live.snapshot().state.railway;
                assert!(!moving.locks.is_empty());
                let local = "127.0.0.1:0".parse().unwrap();
                let mut gateway = Gateway::bind(local, live.roster(), live.locomotives())?;
                let change = server.run(live, Some(&mut gateway))?;
                assert!(matches!(change, SessionChange::Reset(_)));
                let report = live.operating_session_report().unwrap();
                assert_eq!(replay_operating_session(&report)?, report);
                Ok(moving)
            })
        });
        let timeout = Duration::from_secs(15);
        let response = io::read_to_string(phone).unwrap();
        let (_, body) = response.split_once("\r\n\r\n").unwrap();
        let stop: Value = serde_json::from_str(body).unwrap();
        let state = &stop["snapshot"]["state"];
        assert_eq!(state["emergency_stop"], "stopping");
        let refused = io::read_to_string(invalid).unwrap();
        assert!(refused.starts_with("HTTP/1.1 400"));
        let read = |response: mpsc::Receiver<super::super::Response>| {
            let reply = response.recv_timeout(timeout).unwrap();
            assert_eq!(reply.status, "200 OK");
            serde_json::from_slice::<Value>(&reply.body).unwrap()
        };
        let first = read(view);
        let id = &state["emergency_stop_id"];
        assert_eq!(first["state"]["emergency_stop_id"], *id);
        let until = Instant::now() + timeout;
        let wait = |field: &str, expected: &str| loop {
            assert!(Instant::now() < until, "missing {expected}");
            let current = read(enqueue("/api/state", None));
            if current.pointer(field).unwrap() == expected {
                break current;
            }
            thread::sleep(Duration::from_millis(10));
        };
        let held = wait("/state/emergency_stop", "standstill_verified");
        let reset = |stop_id| {
            let body = json!({"action":"reset_emergency_stop","client":"phone-1",
                              "run_id":12,"stop_id":stop_id});
            read(enqueue("/api/cab", Some(body)))
        };
        assert_eq!(reset(json!(0))["outcome"], "no_authority");
        assert_eq!(reset(id.clone())["outcome"], "applied");
        wait("/status", "complete");
        let finish = json!({"action":"reset","client":"phone-1","run_id":12});
        let reply = enqueue("/api/cab", Some(finish));
        assert!(matches!(
            reply.recv_timeout(timeout),
            Err(mpsc::RecvTimeoutError::Disconnected)
        ));
        let moving = worker.join().unwrap().unwrap();
        assert_eq!(state["railway"]["tick"], moving.tick);
        assert_eq!(held["state"]["railway"]["locks"], json!(moving.locks));
    }

    #[test]
    fn a_stop_in_ready_supersedes_queued_starts_but_allows_fresh_starts() -> Result<(), String> {
        use crate::maryport_http::tests::test_request;
        use model_railway_control::maryport_live::{
            CabKind, LiveFeatures, LiveStatus, MaryportPilot, OperatingSessionInput as Input,
            replay_operating_session, with_maryport_plan,
        };

        let signals = MaryportPilot::SignalledTimetable;
        let cab = MaryportPilot::LocomotiveCab(CabKind::Class37);
        for (action, pilot, input) in [
            ("start", signals, Input::Start),
            ("start_drill", signals, Input::StartSignalDrill),
            ("start_xo3_drill", signals, Input::StartXo3Drill),
            ("start_aws_drill", cab, Input::StartAwsDrill),
        ] {
            let (mut server, run, token) = paired_server();
            let station = server.phone.as_mut().unwrap();
            let queue = station.request_queue.clone();
            let enqueue = || {
                let body = json!({"action":action,"client":"phone-1","run_id":12});
                let mut request = test_request("/api/cab", Some(body));
                request.credential = Some(token.clone());
                let (reply, response) = mpsc::sync_channel(1);
                let pending = PendingRequest {
                    request,
                    reply: Responder::Phone(reply),
                    deadline: Instant::now() + RESPONSE_TIMEOUT,
                };
                queue.try_send(pending).unwrap();
                response
            };
            let now = Instant::now();
            let old = enqueue();
            let stop = submit_stop(station, &token, &server.audit);
            station.workers.pop().unwrap().join().unwrap();
            let features = LiveFeatures::default();
            with_maryport_plan(12, None, Some(pilot), features, true, |live| {
                let ready = live.snapshot();
                for _ in 0..2 {
                    let station = server.phone.as_ref().unwrap();
                    let next = station.next_request(now, &server.audit, 0).unwrap();
                    server.serve_request(next.request, next.reply, live)?;
                }
                let reply = io::read_to_string(stop).unwrap();
                assert!(reply.starts_with("HTTP/1.1 409"));
                assert_eq!(live.snapshot().status, LiveStatus::Ready, "{action}");
                assert_eq!(live.snapshot().state, ready.state);
                assert_eq!(old.try_recv().unwrap().status, "409 Conflict");

                // Neither a stale run nor an unpaired stop can cancel this fresh start.
                let fresh = enqueue();
                for (id, credential, expected) in [
                    (11, Some(token.clone()), "409 Conflict"),
                    (12, None, "403 Forbidden"),
                ] {
                    let body = json!({"action":"emergency_stop","client":"phone-1","run_id":id});
                    let mut request = test_request("/api/cab", Some(body));
                    request.credential = credential;
                    let (reply, response) = mpsc::sync_channel(1);
                    server.serve_request(request, Responder::Phone(reply), live)?;
                    assert_eq!(response.try_recv().unwrap().status, expected);
                }
                let station = server.phone.as_ref().unwrap();
                let next = station.next_request(now, &server.audit, 0).unwrap();
                server.serve_request(next.request, next.reply, live)?;
                assert_eq!(fresh.try_recv().unwrap().status, "200 OK");
                assert_eq!(live.snapshot().status, LiveStatus::Running);
                let report = live.operating_session_report().unwrap();
                assert_eq!(report.inputs, [input]);
                assert_eq!(replay_operating_session(&report)?, report);
                Ok(())
            })?;
            let data = crate::audit_test::read(None, run, 5);
            assert!(!data.contains(&token));
            let rows: Vec<Value> = data
                .lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect();
            assert_eq!(rows[0]["reason"], "not_running");
            assert_eq!(rows[1]["action"], action);
            assert_eq!(rows[1]["reason"], "superseded_by_stop");
            assert_eq!(rows[2]["reason"], "stale_session");
            assert_eq!(rows[3]["reason"], "pairing_required");
            assert_eq!(rows[4]["action"], action);
            assert_eq!(rows[4]["decision"], "accepted");
        }
        Ok(())
    }

    #[test]
    fn only_a_fresh_start_runs_after_a_stop_at_dispatch() {
        check_waiting_starts(0, false);
    }

    #[test]
    fn a_start_behind_a_full_batch_of_local_views_is_still_superseded() {
        check_waiting_starts(CONNECTION_LIMIT, false);
    }

    #[test]
    fn rejecting_a_stale_stop_cannot_make_ambiguous_starts_fresh() {
        check_waiting_starts(CONNECTION_LIMIT, true);
    }

    fn check_waiting_starts(views: usize, refill: bool) {
        use crate::maryport_http::{SessionChange, tests::test_request, timeouts::post};
        use model_railway_control::maryport_live::{
            LiveFeatures, MaryportPilot, replay_operating_session, with_maryport_plan,
        };
        use std::io::Write;

        let (mut server, run, token) = paired_server();
        server.interval = Duration::from_millis(1);
        let addr = server.listener.local_addr().unwrap();
        let send = |message: &str| {
            let mut socket = TcpStream::connect(addr).unwrap();
            socket.set_read_timeout(Some(RESPONSE_TIMEOUT)).unwrap();
            socket.write_all(message.as_bytes()).unwrap();
            socket
        };
        let local = |action| {
            let body = json!({"action":action,"client":"cab","run_id":12});
            post(&server, &body)
        };
        let start = local("start");
        let reset = local("reset");
        let stale = json!({"action":"emergency_stop","client":"cab","run_id":11});
        let stale = refill.then(|| send(&post(&server, &stale)));
        let state = format!("GET /api/state HTTP/1.1\r\nHost: {addr}\r\n\r\n");

        // One start has left the ordinary queue. Another waits in the local listener.
        let station = server.phone.as_mut().unwrap();
        let body = json!({"action":"start","client":"phone-1","run_id":12});
        let mut request = test_request("/api/cab", Some(body));
        request.credential = Some(token.clone());
        let (reply, response) = mpsc::sync_channel(1);
        let now = Instant::now();
        let pending = PendingRequest {
            request,
            reply: Responder::Phone(reply),
            deadline: now + RESPONSE_TIMEOUT,
        };
        station.request_queue.try_send(pending).unwrap();
        let selected = station.next_request(now, &server.audit, 0).unwrap();
        let observers: Vec<_> = (0..views).map(|_| send(&state)).collect();
        let waiting = send(&start);
        let stop = submit_stop(station, &token, &server.audit);
        station.workers.pop().unwrap().join().unwrap();
        let (resume, gate) = mpsc::sync_channel(1);
        let worker = thread::spawn(move || {
            let pilot = Some(MaryportPilot::Automatic);
            let features = LiveFeatures::default();
            with_maryport_plan(12, None, pilot, features, true, |live| {
                if refill {
                    // Keep both sides of the stop reply in the same undrained backlog.
                    server.drain_stops(live)?;
                    gate.recv_timeout(RESPONSE_TIMEOUT).unwrap();
                }
                server.serve_request(selected.request, selected.reply, live)?;
                let change = server.run(live, None)?;
                assert!(matches!(change, SessionChange::Reset(_)));
                let report = live.operating_session_report().unwrap();
                assert_eq!(replay_operating_session(&report)?, report);
                Ok(())
            })
        });

        let read = |socket| {
            let text = io::read_to_string(socket).unwrap();
            let (_, body) = text.split_once("\r\n\r\n").unwrap();
            serde_json::from_str::<Value>(body).unwrap()
        };
        let stopped = read(stop);
        let late = refill.then(|| {
            let socket = send(&start);
            resume.send(()).unwrap();
            socket
        });
        let phone = response.recv_timeout(RESPONSE_TIMEOUT).unwrap();
        for observer in observers {
            assert_eq!(read(observer)["status"], "ready");
        }
        let local_reply = read(waiting);
        let current = read(send(&state));
        assert_eq!(current["status"], "ready");
        assert_eq!(current["state"], stopped["snapshot"]["state"]);
        assert_eq!(phone.status, "409 Conflict");
        if let Some(late) = late {
            let message = "Start order is uncertain. Check the cab state.";
            assert_eq!(local_reply["error"], message);
            assert_eq!(read(late)["error"], message);
            assert!(read(stale.unwrap())["error"].is_string());
        } else {
            assert_eq!(
                local_reply["error"],
                "Command superseded by emergency stop."
            );
        }
        let fresh = read(send(&start));
        assert_eq!(fresh["outcome"], "applied");
        assert_eq!(fresh["snapshot"]["status"], "running");
        let until = Instant::now() + Duration::from_secs(15);
        while read(send(&state))["status"] != "complete" {
            assert!(Instant::now() < until);
            thread::sleep(Duration::from_millis(10));
        }
        let _reset = send(&reset);
        worker.join().unwrap().unwrap();
        let data = crate::audit_test::read(None, run, if refill { 7 } else { 5 });
        assert!(!data.contains(&token));
        if refill {
            assert_eq!(data.matches("stale_session").count(), 1);
            assert_eq!(data.matches("superseded_by_stop").count(), 1);
            assert_eq!(data.matches("ordering_uncertain").count(), 2);
        } else {
            assert_eq!(data.matches("superseded_by_stop").count(), 2);
        }
    }

    fn waiting_phone_request(phone: &mut PhoneStation, message: &str) -> TcpStream {
        use std::io::Write;

        let mut client = TcpStream::connect(&phone.host).unwrap();
        client.set_read_timeout(Some(RESPONSE_TIMEOUT)).unwrap();
        client.write_all(message.as_bytes()).unwrap();
        let (stream, _) = phone.listener.accept().unwrap();
        stream.set_read_timeout(Some(RESPONSE_TIMEOUT)).unwrap();
        let deadline = Instant::now() + RESPONSE_TIMEOUT;
        let mut bytes = vec![0; message.len()];
        while stream.peek(&mut bytes).unwrap() < message.len() {
            assert!(Instant::now() < deadline, "incomplete phone request");
            thread::yield_now();
        }
        assert!(bytes == message.as_bytes());
        // Only the accepted peer address is synthetic. Traffic stays on loopback.
        let peer = "192.168.0.2:1234".parse().unwrap();
        let socket = (stream, peer, Instant::now());
        phone.connections.waiting.push_back(socket);
        client
    }

    #[test]
    fn waiting_phone_stops_require_pairing_private_peer_and_current_run() -> Result<(), String> {
        use crate::maryport_http::timeouts::{exchange, post};
        use model_railway_control::maryport_live::{
            LiveStatus, MaryportPilot, replay_operating_session, with_maryport_live_pilot,
        };

        let (mut server, run, token) = paired_server();
        let pilot = Some(MaryportPilot::SignalledTimetable);
        with_maryport_live_pilot(12, None, pilot, |live| {
            let ready = live.snapshot();
            let body = json!({"action":"start","client":"cab","run_id":12});
            let start = post(&server, &body);
            let phone = server.phone.as_mut().unwrap();
            let valid = phone_message(phone, &token, "emergency_stop");
            let stop = waiting_phone_request(phone, &valid);
            let (status, reply) = exchange(&mut server, live, &start, true);
            assert_eq!(status, 409);
            assert_eq!(reply["error"], "Command superseded by emergency stop.");
            let stopped = io::read_to_string(stop).unwrap();
            assert!(stopped.starts_with("HTTP/1.1 409"));
            assert_eq!(live.snapshot().status, LiveStatus::Ready);
            assert_eq!(live.snapshot().state, ready.state);

            let phone = server.phone.as_mut().unwrap();
            let bad = phone_message(phone, "unpaired", "emergency_stop");
            let unpaired = waiting_phone_request(phone, &bad);
            let stale = valid.replace("\"run_id\":12", "\"run_id\":11");
            let stale = waiting_phone_request(phone, &stale);
            let _loopback = send_phone(phone, &token, "emergency_stop");
            assert_eq!(exchange(&mut server, live, &start, true).0, 200);
            let denied = io::read_to_string(unpaired).unwrap();
            assert!(denied.starts_with("HTTP/1.1 403"));
            let refused = io::read_to_string(stale).unwrap();
            assert!(refused.starts_with("HTTP/1.1 409"));
            assert_eq!(live.snapshot().status, LiveStatus::Running);
            let report = live.operating_session_report().unwrap();
            assert_eq!(replay_operating_session(&report)?, report);
            Ok(())
        })?;
        let data = crate::audit_test::read(None, run, 5);
        assert_eq!(data.matches("superseded_by_stop").count(), 1);
        assert_eq!(data.matches("pairing_required").count(), 1);
        assert_eq!(data.matches("stale_session").count(), 1);
        assert!(!data.contains(&token));
        Ok(())
    }

    #[test]
    fn a_start_cannot_pass_an_unclassified_phone_request() -> Result<(), String> {
        use crate::maryport_http::timeouts::{exchange, post};
        use model_railway_control::maryport_live::{
            LiveStatus, MaryportPilot, replay_operating_session, with_maryport_live_pilot,
        };
        use std::io::Write;

        let (mut server, run, token) = paired_server();
        let pilot = Some(MaryportPilot::SignalledTimetable);
        with_maryport_live_pilot(12, None, pilot, |live| {
            let ready = live.snapshot();
            let body = json!({"action":"start","client":"cab","run_id":12});
            let start = post(&server, &body);
            let phone = server.phone.as_mut().unwrap();
            let message = phone_message(phone, &token, "emergency_stop");
            let mut socket = TcpStream::connect(&phone.host).unwrap();
            socket.set_read_timeout(Some(RESPONSE_TIMEOUT)).unwrap();
            let (prefix, tail) = message.as_bytes().split_at(message.len() - 1);
            socket.write_all(prefix).unwrap();
            admit_loopback(phone, &server.audit);

            let (status, reply) = exchange(&mut server, live, &start, true);
            assert_eq!(status, 409);
            let message = "Start order is uncertain. Check the cab state.";
            assert_eq!(reply["error"], message);
            assert_eq!(live.snapshot().state, ready.state);
            socket.write_all(tail).unwrap();
            let phone = server.phone.as_mut().unwrap();
            phone.workers.pop().unwrap().join().unwrap();
            assert!(server.drain_stops(live)?);
            let stop = io::read_to_string(socket).unwrap();
            assert!(stop.starts_with("HTTP/1.1 409"));
            assert_eq!(live.snapshot().status, LiveStatus::Ready);
            assert_eq!(live.snapshot().state, ready.state);
            assert_eq!(exchange(&mut server, live, &start, true).0, 200);
            let report = live.operating_session_report().unwrap();
            assert_eq!(replay_operating_session(&report)?, report);
            Ok(())
        })?;
        let data = crate::audit_test::read(None, run, 3);
        assert_eq!(data.matches("ordering_uncertain").count(), 1);
        assert_eq!(data.matches("not_running").count(), 1);
        assert!(!data.contains(&token));
        Ok(())
    }

    #[test]
    fn fresh_paired_phone_start_runs_after_a_local_stop_in_ready() -> Result<(), String> {
        use crate::maryport_http::timeouts::{exchange, post};
        use model_railway_control::maryport_live::{
            LiveStatus, MaryportPilot, OperatingSessionInput, replay_operating_session,
            with_maryport_live_pilot,
        };

        let (mut server, run, token) = paired_server();
        let pilot = Some(MaryportPilot::SignalledTimetable);
        with_maryport_live_pilot(12, None, pilot, |live| {
            let ready = live.snapshot();
            let body = json!({"action":"emergency_stop","client":"cab","run_id":12});
            let stop = post(&server, &body);
            assert_eq!(exchange(&mut server, live, &stop, true).0, 409);
            assert_eq!(live.snapshot().status, LiveStatus::Ready);
            assert_eq!(live.snapshot().state, ready.state);

            let phone = server.phone.as_mut().unwrap();
            let fresh = send_phone(phone, &token, "start");
            admit_loopback(phone, &server.audit);
            let pending = phone.responses.recv_timeout(RESPONSE_TIMEOUT).unwrap();
            server.serve_request(pending.request, pending.reply, live)?;
            let reply = io::read_to_string(fresh).unwrap();
            assert!(reply.starts_with("HTTP/1.1 200"));
            assert_eq!(live.snapshot().status, LiveStatus::Running);
            let report = live.operating_session_report().unwrap();
            assert_eq!(report.inputs, [OperatingSessionInput::Start]);
            assert_eq!(replay_operating_session(&report)?, report);
            Ok(())
        })?;
        let data = crate::audit_test::read(None, run, 2);
        let rows: Vec<Value> = data
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(rows[0]["reason"], "not_running");
        assert_eq!(rows[1]["operator"], "phone-1");
        assert_eq!(rows[1]["decision"], "accepted");
        assert!(!data.contains(&token));
        Ok(())
    }

    #[test]
    fn local_stop_supersedes_a_start_waiting_on_the_phone_listener() -> Result<(), String> {
        use crate::maryport_http::timeouts::{exchange, post};
        use model_railway_control::maryport_live::{
            LiveStatus, MaryportPilot, replay_operating_session, with_maryport_live_pilot,
        };

        let (mut server, _, token) = paired_server();
        let pilot = Some(MaryportPilot::SignalledTimetable);
        with_maryport_live_pilot(12, None, pilot, |live| {
            let ready = live.snapshot();
            let local = |action| {
                let body = json!({"action":action,"client":"cab","run_id":12});
                post(&server, &body)
            };
            let stop = local("emergency_stop");
            let start = local("start");
            let phone = server.phone.as_ref().unwrap();
            let waiting = send_phone(phone, &token, "start");
            assert_eq!(exchange(&mut server, live, &stop, true).0, 409);

            let station = server.phone.as_mut().unwrap();
            admit_loopback(station, &server.audit);
            let pending = station.responses.recv_timeout(RESPONSE_TIMEOUT).unwrap();
            server.serve_request(pending.request, pending.reply, live)?;
            assert_eq!(live.snapshot().status, LiveStatus::Ready);
            assert_eq!(live.snapshot().state, ready.state);
            let reply = io::read_to_string(waiting).unwrap();
            assert!(reply.contains("Command superseded by emergency stop."));
            assert_eq!(exchange(&mut server, live, &start, true).0, 200);
            assert_eq!(live.snapshot().status, LiveStatus::Running);
            let report = live.operating_session_report().unwrap();
            assert_eq!(replay_operating_session(&report)?, report);
            Ok(())
        })
    }

    #[test]
    fn only_a_fresh_manual_goods_start_can_leave_ready_after_a_stop() -> Result<(), String> {
        use crate::maryport_http::{
            tests::test_request,
            timeouts::{exchange, post},
        };
        use model_railway_control::maryport_live::{
            LiveFeatures, LiveStatus, MaryportPilot, replay_operating_session, with_maryport_plan,
        };

        let mut server = super::super::tests::test_server();
        server.phone = None;
        let pilot = Some(MaryportPilot::SignalledTimetable);
        let features = LiveFeatures::default();
        with_maryport_plan(12, None, pilot, features, true, |live| {
            let goods = json!({
                "action":"manual_goods","operation":"start","client":"cab","run_id":12
            });
            let earlier = test_request("/api/cab", Some(goods.clone()));
            let client = TcpStream::connect(server.listener.local_addr().unwrap()).unwrap();
            let (socket, _) = server.listener.accept().unwrap();
            let stop = json!({"action":"emergency_stop","client":"cab","run_id":12});
            let stop = post(&server, &stop);
            let ready = live.snapshot();
            assert_eq!(exchange(&mut server, live, &stop, true).0, 409);
            server.serve_request(earlier, Responder::Local(socket), live)?;
            assert_eq!(live.snapshot().status, LiveStatus::Ready);
            assert_eq!(live.snapshot().state, ready.state);
            let reply = io::read_to_string(client).unwrap();
            assert!(reply.contains("Command superseded by emergency stop."));
            let fresh = post(&server, &goods);
            assert_eq!(exchange(&mut server, live, &fresh, true).0, 200);
            assert_eq!(live.snapshot().status, LiveStatus::Running);
            let report = live.operating_session_report().unwrap();
            assert_eq!(replay_operating_session(&report)?, report);
            Ok(())
        })
    }

    #[test]
    fn a_superseded_reset_records_the_revision_of_the_intervening_stop() -> Result<(), String> {
        use crate::maryport_http::tests::test_request;
        use model_railway_control::{
            handover::Outcome,
            maryport_live::{MaryportPilot, replay_operating_session, with_maryport_live_pilot},
        };

        let (mut server, run, token) = paired_server();
        let pilot = Some(MaryportPilot::SignalledTimetable);
        let revision = with_maryport_live_pilot(12, None, pilot, |live| {
            let start = CabRequest::Start {
                run_id: 12,
                client: "local".into(),
            };
            assert_eq!(live.command(start, Instant::now())?, Outcome::Applied);
            let reset = json!({
                "action":"reset_emergency_stop","client":"phone-1","run_id":12,"stop_id":1
            });
            let mut request = test_request("/api/cab", Some(reset));
            request.credential = Some(token.clone());
            let before = live.revision();
            let station = server.phone.as_mut().unwrap();
            let stop = submit_stop(station, &token, &server.audit);
            station.workers.pop().unwrap().join().unwrap();
            let (reply, response) = mpsc::sync_channel(1);
            server.serve_request(request, Responder::Phone(reply), live)?;
            let reply = io::read_to_string(stop).unwrap();
            assert!(reply.starts_with("HTTP/1.1 200"));
            assert_eq!(response.try_recv().unwrap().status, "409 Conflict");
            assert!(live.revision() > before);
            let report = live.operating_session_report().unwrap();
            assert_eq!(replay_operating_session(&report)?, report);
            Ok(live.revision())
        })?;
        let data = crate::audit_test::read(None, run, 2);
        let rows: Vec<Value> = data
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(rows[0]["revision"], revision);
        assert_eq!(rows[1]["reason"], "superseded_by_stop");
        assert_eq!(rows[1]["revision"], revision);
        Ok(())
    }

    #[test]
    fn repeated_stop_supersedes_a_queued_reset_of_the_same_latch() -> Result<(), String> {
        check_queued_reset(false)
    }

    #[test]
    fn complete_phone_stop_waiting_at_dispatch_supersedes_a_queued_reset() -> Result<(), String> {
        check_queued_reset(true)
    }

    fn check_queued_reset(waiting_on_phone: bool) -> Result<(), String> {
        use crate::maryport_http::{
            Responder,
            tests::test_request,
            timeouts::{exchange, post},
        };
        use model_railway_control::{
            handover::{EmergencyStopState, Outcome},
            maryport_live::{MaryportPilot, replay_operating_session, with_maryport_live_pilot},
        };

        let (mut server, run, token) = paired_server();
        let token = token.as_str();
        let queue = server.phone.as_ref().unwrap().request_queue.clone();
        let pilot = Some(MaryportPilot::SignalledTimetable);
        let revision = with_maryport_live_pilot(12, None, pilot, |live| {
            let start = CabRequest::Start {
                run_id: 12,
                client: "local".into(),
            };
            let now = Instant::now();
            assert_eq!(live.command(start, now)?, Outcome::Applied);
            live.tick(now);
            let take = CabRequest::Acquire {
                run_id: 12,
                client: "phone-1".into(),
            };
            let taken = live.operator_command("shunter", take, now)?;
            assert_eq!(taken, Outcome::Acquired);
            let epoch = live.snapshot().state.leases["shunter"].epoch;
            let speed = json!({
                "action":"speed","client":"phone-1","run_id":12,"epoch":epoch,"speed_step":10
            });
            let demand = || {
                let mut request = test_request("/api/cab", Some(speed.clone()));
                request.credential = Some(token.into());
                request.locomotive = Some("shunter".into());
                request
            };
            let delayed = demand();
            let stop = json!({"action":"emergency_stop","client":"local","run_id":12});
            let message = post(&server, &stop);
            assert_eq!(exchange(&mut server, live, &message, true).0, 200);
            live.tick(now);
            let held = live.snapshot().state;
            assert_eq!(
                held.emergency_stop,
                Some(EmergencyStopState::StandstillVerified)
            );
            let reset = json!({
                "action":"reset_emergency_stop","client":"phone-1","run_id":12,
                "stop_id":held.emergency_stop_id.unwrap()
            });
            let mut repeated_at = None;
            for stale in [true, false] {
                let mut request = test_request("/api/cab", Some(reset.clone()));
                request.credential = Some(token.into());
                let (reply, response) = mpsc::sync_channel(1);
                let queued = Instant::now();
                queue
                    .try_send(PendingRequest {
                        request,
                        reply: Responder::Phone(reply),
                        deadline: queued + RESPONSE_TIMEOUT,
                    })
                    .unwrap();
                let repeat = match (stale, waiting_on_phone) {
                    (true, true) => {
                        let phone = server.phone.as_mut().unwrap();
                        let stop = phone_message(phone, token, "emergency_stop");
                        Some(waiting_phone_request(phone, &stop))
                    }
                    (true, false) => {
                        assert_eq!(exchange(&mut server, live, &message, true).0, 200);
                        None
                    }
                    (false, _) => None,
                };
                let station = server.phone.as_ref().unwrap();
                if let Some(next) = station.next_request(queued, &server.audit, live.revision()) {
                    server.serve_request(next.request, next.reply, live)?;
                }
                let reply = response.try_recv().unwrap();
                if stale {
                    let latch = live.snapshot().state.emergency_stop_id;
                    let expected = ("409 Conflict", held.emergency_stop_id);
                    assert_eq!((reply.status, latch), expected);
                    assert_eq!(live.snapshot().state, held);
                    repeated_at = Some(live.revision());
                    if let Some(socket) = repeat {
                        let repeated = io::read_to_string(socket).unwrap();
                        assert!(repeated.starts_with("HTTP/1.1 200"));
                    }
                } else {
                    assert_eq!(reply.status, "200 OK");
                    assert!(live.snapshot().state.emergency_stop.is_none());
                    assert_eq!(live.snapshot().state.railway, held.railway);
                }
            }
            // The old demand arrives at dispatch after reset with the same valid lease.
            let (reply, response) = mpsc::sync_channel(1);
            server.serve_request(delayed, Responder::Phone(reply), live)?;
            assert_eq!(response.try_recv().unwrap().status, "409 Conflict");
            let lease = &live.snapshot().state.leases["shunter"];
            assert_eq!(lease.epoch, epoch);
            assert_eq!(lease.requested_speed_mm_per_tick, 0);
            let (reply, response) = mpsc::sync_channel(1);
            server.serve_request(demand(), Responder::Phone(reply), live)?;
            assert_eq!(response.try_recv().unwrap().status, "200 OK");
            let resumed = live.snapshot().state;
            assert!(resumed.leases["shunter"].requested_speed_mm_per_tick > 0);
            let report = live.operating_session_report().unwrap();
            assert_eq!(replay_operating_session(&report)?, report);
            Ok(repeated_at.unwrap())
        })?;
        let data = crate::audit_test::read(None, run, 6);
        assert!(!data.contains(token));
        let rows: Vec<Value> = data
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(rows[1]["decision"], "duplicate");
        assert_eq!(rows[1]["duplicate_of"], rows[0]["sequence"]);
        assert_eq!(rows[1]["revision"], revision);
        assert_eq!(rows[2]["action"], "reset_emergency_stop");
        assert_eq!(rows[2]["decision"], "refused");
        assert_eq!(rows[2]["reason"], "superseded_by_stop");
        assert_eq!(rows[2]["revision"], revision);
        assert_eq!(rows[3]["decision"], "accepted");
        assert_eq!(rows[4]["action"], "speed");
        assert_eq!(rows[4]["reason"], "superseded_by_stop");
        assert_eq!(rows[5]["decision"], "accepted");
        Ok(())
    }

    #[test]
    fn a_cab_timeout_cannot_relabel_the_stop_that_superseded_a_reset() -> Result<(), String> {
        use crate::maryport_http::{
            tests::test_request,
            timeouts::{exchange, post},
        };
        use model_railway_control::{
            handover::{EmergencyStopState, Outcome, Owner},
            maryport_live::{MaryportPilot, replay_operating_session, with_maryport_live_pilot},
        };

        let (mut server, run, token) = paired_server();
        let pilot = Some(MaryportPilot::SignalledTimetable);
        let stopped_at = with_maryport_live_pilot(12, None, pilot, |live| {
            let acquired = Instant::now() - Duration::from_secs(5);
            let start = CabRequest::Start {
                run_id: 12,
                client: "local".into(),
            };
            assert_eq!(live.command(start, acquired)?, Outcome::Applied);
            live.tick(acquired);
            let take = CabRequest::Acquire {
                run_id: 12,
                client: "phone-1".into(),
            };
            let taken = live.operator_command("shunter", take, acquired)?;
            assert_eq!(taken, Outcome::Acquired);
            let stop = json!({"action":"emergency_stop","client":"local","run_id":12});
            let message = post(&server, &stop);
            assert_eq!(exchange(&mut server, live, &message, true).0, 200);
            live.tick(Instant::now());
            let held = live.snapshot().state;
            assert_eq!(
                held.emergency_stop,
                Some(EmergencyStopState::StandstillVerified)
            );
            let reset = json!({
                "action":"reset_emergency_stop","client":"phone-1","run_id":12,
                "stop_id":held.emergency_stop_id.unwrap()
            });
            let mut request = test_request("/api/cab", Some(reset));
            request.credential = Some(token.clone());
            assert_eq!(exchange(&mut server, live, &message, true).0, 200);
            let revision = live.revision();
            server.poll_cab_timeouts(live, acquired + Duration::from_secs(6))?;
            let expired = live.snapshot();
            assert!(expired.revision > revision);
            assert_eq!(expired.state.leases["shunter"].owner, Owner::Suspended);
            assert_eq!(expired.state.emergency_stop_id, held.emergency_stop_id);
            assert_eq!(expired.state.railway.locks, held.railway.locks);

            let (reply, response) = mpsc::sync_channel(1);
            server.serve_request(request, Responder::Phone(reply), live)?;
            assert_eq!(response.try_recv().unwrap().status, "409 Conflict");
            assert_eq!(live.snapshot().state, expired.state);
            let report = live.operating_session_report().unwrap();
            assert_eq!(replay_operating_session(&report)?, report);
            Ok(revision)
        })?;
        let data = crate::audit_test::read(None, run, 4);
        assert!(!data.contains(&token));
        let rows: Vec<Value> = data
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(rows[1]["duplicate_of"], rows[0]["sequence"]);
        assert_eq!(rows[1]["revision"], stopped_at);
        assert_eq!(rows[2]["action"], "cab_timeout");
        assert_eq!(rows[2]["revision"], stopped_at + 1);
        assert_eq!(rows[3]["action"], "reset_emergency_stop");
        assert_eq!(rows[3]["decision"], "refused");
        assert_eq!(rows[3]["reason"], "superseded_by_stop");
        assert_eq!(rows[3]["revision"], stopped_at);
        Ok(())
    }

    #[test]
    fn a_reset_cannot_pass_an_unclassified_phone_request() -> Result<(), String> {
        use crate::maryport_http::timeouts::{exchange, post};
        use model_railway_control::{
            handover::{EmergencyStopState, Outcome},
            maryport_live::{MaryportPilot, replay_operating_session, with_maryport_live_pilot},
        };
        use std::io::Write;

        let (mut server, run, token) = paired_server();
        let pilot = Some(MaryportPilot::SignalledTimetable);
        with_maryport_live_pilot(12, None, pilot, |live| {
            let start = CabRequest::Start {
                run_id: 12,
                client: "local".into(),
            };
            let now = Instant::now();
            assert_eq!(live.command(start, now)?, Outcome::Applied);
            live.tick(now);
            let stop = json!({"action":"emergency_stop","client":"local","run_id":12});
            let message = post(&server, &stop);
            assert_eq!(exchange(&mut server, live, &message, true).0, 200);
            live.tick(now);
            let held = live.snapshot().state;
            assert_eq!(
                held.emergency_stop,
                Some(EmergencyStopState::StandstillVerified)
            );
            assert!(!held.railway.locks.is_empty());
            let body = json!({
                "action":"reset_emergency_stop","client":"local","run_id":12,
                "stop_id":held.emergency_stop_id.unwrap()
            });
            let reset = post(&server, &body);
            let phone = server.phone.as_mut().unwrap();
            let message = phone_message(phone, &token, "emergency_stop");
            let mut socket = TcpStream::connect(&phone.host).unwrap();
            socket.set_read_timeout(Some(RESPONSE_TIMEOUT)).unwrap();
            let (prefix, tail) = message.as_bytes().split_at(message.len() - 1);
            socket.write_all(prefix).unwrap();
            admit_loopback(phone, &server.audit);

            let (status, reply) = exchange(&mut server, live, &reset, true);
            assert_eq!(status, 409);
            let message = "Reset order is uncertain. Check the cab state.";
            assert_eq!(reply["error"], message);
            assert_eq!(live.snapshot().state, held);
            socket.write_all(tail).unwrap();
            let phone = server.phone.as_mut().unwrap();
            phone.workers.pop().unwrap().join().unwrap();
            assert!(server.drain_stops(live)?);
            let reply = io::read_to_string(socket).unwrap();
            assert!(reply.starts_with("HTTP/1.1 200"));
            assert_eq!(live.snapshot().state, held);
            assert_eq!(exchange(&mut server, live, &reset, true).0, 200);
            assert!(live.snapshot().state.emergency_stop.is_none());
            assert_eq!(live.snapshot().state.railway.locks, held.railway.locks);
            let report = live.operating_session_report().unwrap();
            assert_eq!(replay_operating_session(&report)?, report);
            Ok(())
        })?;
        let data = crate::audit_test::read(None, run, 4);
        assert!(!data.contains(&token));
        let rows: Vec<Value> = data
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(rows[1]["action"], "reset_emergency_stop");
        assert_eq!(rows[1]["decision"], "refused");
        assert_eq!(rows[1]["reason"], "ordering_uncertain");
        assert_eq!(rows[2]["duplicate_of"], rows[0]["sequence"]);
        assert_eq!(rows[3]["decision"], "accepted");
        Ok(())
    }

    #[test]
    fn traction_received_during_a_stop_cannot_run_after_reset() -> Result<(), String> {
        use crate::maryport_http::{
            Responder,
            tests::test_request,
            timeouts::{exchange, post},
        };
        use model_railway_control::{
            handover::{EmergencyStopState, Outcome},
            maryport_live::{
                CabKind, MaryportPilot, replay_operating_session, with_maryport_live_pilot,
            },
            shunting::CabDriveDemand,
        };

        let mut replies = Vec::new();
        for (train, pilot) in [
            ("shunter", MaryportPilot::SignalledTimetable),
            ("passenger", MaryportPilot::LocomotiveCab(CabKind::Class37)),
        ] {
            let (mut server, _, token) = paired_server();
            with_maryport_live_pilot(12, None, Some(pilot), |live| {
                let now = Instant::now();
                let start = CabRequest::Start {
                    run_id: 12,
                    client: "local".into(),
                };
                assert_eq!(live.command(start, now)?, Outcome::Applied);
                for _ in 0..500 {
                    live.tick(now);
                    let trains = live.snapshot().state.railway.locomotives;
                    let active = trains.iter().find(|t| t.id == train).unwrap();
                    if active.speed_mm_per_tick > 0 {
                        break;
                    }
                }
                let take = CabRequest::Acquire {
                    run_id: 12,
                    client: "phone-1".into(),
                };
                let taken = live.operator_command(train, take, now)?;
                assert_eq!(taken, Outcome::Acquired);
                let moving = live.snapshot().state;
                assert!(!moving.railway.locks.is_empty());
                let epoch = moving.leases[train].epoch;
                let stop = json!({"action":"emergency_stop","client":"local","run_id":12});
                let message = post(&server, &stop);
                assert_eq!(exchange(&mut server, live, &message, true).0, 200);
                for _ in 0..10 {
                    live.tick(now);
                    let status = live.snapshot().state.emergency_stop;
                    if status == Some(EmergencyStopState::StandstillVerified) {
                        break;
                    }
                }
                let held = live.snapshot().state;
                assert_eq!(
                    held.emergency_stop,
                    Some(EmergencyStopState::StandstillVerified)
                );
                let drive = CabDriveDemand {
                    power: 50,
                    ..CabDriveDemand::default()
                };
                let demand = || {
                    let body = if train == "shunter" {
                        json!({"action":"speed","client":"phone-1","run_id":12,
                               "epoch":epoch,"speed_step":10})
                    } else {
                        json!({"action":"cab_drive","client":"phone-1","run_id":12,
                               "epoch":epoch,"drive":drive})
                    };
                    let mut request = test_request("/api/cab", Some(body));
                    request.credential = Some(token.clone());
                    request.locomotive = Some(train.into());
                    request
                };
                let queued = demand();
                let reset = json!({"action":"reset_emergency_stop","client":"local",
                                   "run_id":12,"stop_id":held.emergency_stop_id.unwrap()});
                let message = post(&server, &reset);
                assert_eq!(exchange(&mut server, live, &message, true).0, 200);
                let reset = live.snapshot().state;
                assert!(reset.emergency_stop.is_none());
                assert_eq!(reset.railway.locks, moving.railway.locks);
                for request in [queued, demand()] {
                    let (reply, response) = mpsc::sync_channel(1);
                    server.serve_request(request, Responder::Phone(reply), live)?;
                    let response = response.try_recv().unwrap();
                    let status = response.status;
                    replies.push((train, status, live.snapshot().state == reset));
                    if status == "200 OK" {
                        let body: Value = serde_json::from_slice(&response.body).unwrap();
                        assert_eq!(body["outcome"], "applied");
                    }
                }
                let fresh = live.snapshot().state;
                assert_eq!(fresh.leases[train].epoch, epoch);
                assert_eq!(fresh.leases[train].client.as_deref(), Some("phone-1"));
                assert!(fresh.leases[train].requested_speed_mm_per_tick > 0);
                if train == "passenger" {
                    assert_eq!(fresh.cab_controls[train].drive, drive);
                }
                let report = live.operating_session_report().unwrap();
                assert_eq!(replay_operating_session(&report)?, report);
                Ok(())
            })?;
        }
        assert_eq!(
            replies,
            [
                ("shunter", "409 Conflict", true),
                ("shunter", "200 OK", false),
                ("passenger", "409 Conflict", true),
                ("passenger", "200 OK", false)
            ]
        );
        Ok(())
    }

    #[test]
    fn queued_requests_expire_at_deadline_except_for_emergency_stop() {
        let mut station =
            PhoneStation::from_listener(listen("127.0.0.1:0".parse().unwrap()).unwrap()).unwrap();
        let invitation = json!({"code": station.invitation}).to_string();
        let joined = station.join(invitation.as_bytes()).unwrap();
        let token = joined["credential"].as_str().unwrap();
        let run = getrandom::u64().unwrap();
        let audit = Audit::start(run);
        let now = Instant::now();
        for (action, deadline) in [
            ("start", now),
            ("emergency_stop", now),
            ("start", now + RESPONSE_TIMEOUT),
        ] {
            let request = Request {
                started: Instant::now(),
                post: true,
                path: "/api/cab".into(),
                client: None,
                credential: Some(token.into()),
                locomotive: None,
                body: json!({"action":action, "run_id":run, "client":"phone-1"})
                    .to_string()
                    .into_bytes(),
            };
            let (reply, _) = mpsc::sync_channel(1);
            let pending = PendingRequest {
                request,
                reply: Responder::Phone(reply),
                deadline,
            };
            if action == "emergency_stop" {
                station.stop_queue.try_send(pending).unwrap();
            } else {
                station.request_queue.try_send(pending).unwrap();
            }
        }
        let next = || {
            let pending = station.next_request(now, &audit, 7).unwrap();
            serde_json::from_slice::<CabRequest>(&pending.request.body).unwrap()
        };
        assert!(matches!(next(), CabRequest::EmergencyStop { .. }));
        assert!(matches!(next(), CabRequest::Start { .. }));
        assert!(station.next_request(now, &audit, 7).is_none());

        let data = crate::audit_test::read(None, run, 1);
        assert!(!data.contains(token));
        let row: Value = serde_json::from_str(&data).unwrap();
        assert!(row["source"] == "phone" && row["operator"] == "phone-1");
        assert_eq!(row["action"], "start");
        assert_eq!(row["decision"], "refused");
        assert_eq!(row["reason"], "queue_expired");
        assert_eq!(row["revision"], 7);
    }

    #[test]
    fn late_stop_still_needs_pairing_and_current_run() -> Result<(), String> {
        use crate::maryport_http::{Responder, tests::test_server};
        use model_railway_control::{
            handover::{EmergencyStopState, Outcome, Owner},
            maryport_live::{
                MaryportLive, MaryportPilot, replay_operating_session, with_maryport_live_pilot,
            },
        };

        let mut server = test_server();
        let station = server.phone.as_mut().unwrap();
        let invitation = json!({"code": station.invitation}).to_string();
        let joined = station.join(invitation.as_bytes()).unwrap();
        let client = joined["client"].as_str().unwrap();
        let token = joined["credential"].as_str();
        let queue = station.request_queue.clone();
        let now = Instant::now();
        let deadline = now + RESPONSE_TIMEOUT;
        let enqueue = |credential: Option<&str>, train: Option<&str>, body: Value| {
            let request = Request {
                started: Instant::now(),
                post: true,
                path: "/api/cab".into(),
                client: None,
                credential: credential.map(str::to_owned),
                locomotive: train.map(str::to_owned),
                body: body.to_string().into_bytes(),
            };
            let (reply, response) = mpsc::sync_channel(1);
            let pending = PendingRequest {
                request,
                reply: Responder::Phone(reply),
                deadline,
            };
            queue.try_send(pending).unwrap();
            response
        };
        let mut deliver = |at, live: &mut MaryportLive<'_, '_>| {
            let station = server.phone.as_ref().unwrap();
            let pending = station
                .next_request(at, &server.audit, live.revision())
                .unwrap();
            let result = server.serve_request(pending.request, pending.reply, live);
            assert!(result.unwrap().is_none());
        };

        let pilot = Some(MaryportPilot::SignalledTimetable);
        with_maryport_live_pilot(12, None, pilot, |live| {
            let start = CabRequest::Start {
                run_id: 12,
                client: "local".into(),
            };
            assert_eq!(live.command(start, now)?, Outcome::Applied);
            live.tick(now);
            let take = json!({"action":"acquire", "run_id":12, "client":client});
            let taken = enqueue(token, Some("shunter"), take);
            deliver(deadline - Duration::from_nanos(1), live);
            assert_eq!(taken.try_recv().unwrap().status, "200 OK");
            let before = live.snapshot();
            let lease = &before.state.leases["shunter"];
            assert_eq!(lease.owner, Owner::Manual);
            assert_eq!(lease.client.as_deref(), Some(client));
            assert!(lease.requested_speed_mm_per_tick > 0);
            assert!(!before.state.railway.locks.is_empty());

            let release = json!({
                "action":"release", "run_id":12, "client":client, "epoch":lease.epoch
            });
            let expired = enqueue(token, Some("shunter"), release);
            let stop = json!({"action":"emergency_stop", "run_id":12, "client":client});
            let unpaired = enqueue(None, None, stop.clone());
            let mut old = stop.clone();
            old["run_id"] = json!(11);
            let stale = enqueue(token, None, old);
            // The worker has timed out. The valid stop must outlive its response channel.
            drop(enqueue(token, None, stop));
            for (reply, status) in [(unpaired, "403 Forbidden"), (stale, "409 Conflict")] {
                deliver(deadline, live);
                assert_eq!(reply.try_recv().unwrap().status, status);
                assert_eq!(live.snapshot().revision, before.revision);
                assert_eq!(live.snapshot().state, before.state);
            }
            assert!(matches!(
                expired.try_recv(),
                Err(mpsc::TryRecvError::Disconnected)
            ));
            deliver(deadline + Duration::from_millis(1), live);
            let stopping = live.snapshot().state;
            assert_eq!(stopping.emergency_stop, Some(EmergencyStopState::Stopping));
            assert_eq!(stopping.leases["shunter"].requested_speed_mm_per_tick, 0);
            live.tick(deadline + Duration::from_millis(2));
            let stopped = live.snapshot().state;
            assert_eq!(
                stopped.emergency_stop,
                Some(EmergencyStopState::StandstillVerified)
            );
            assert_eq!(stopped.leases["shunter"].owner, Owner::Manual);
            assert_eq!(stopped.leases["shunter"].epoch, lease.epoch);
            assert_eq!(stopped.railway.locks, before.state.railway.locks);
            let report = live.operating_session_report().unwrap();
            assert_eq!(replay_operating_session(&report)?, report);
            Ok(())
        })
    }

    #[test]
    fn a_published_phone_stop_cannot_be_lost_to_an_xo3_restart() -> Result<(), String> {
        use crate::maryport_http::{CheckpointStore, SessionChange, timeouts::post};
        use model_railway_control::{
            handover::{Outcome, Xo3Phase},
            maryport_live::{
                LiveFeatures, MaryportPilot, replay_operating_session, with_maryport_plan,
            },
        };
        use std::{fs, io::Write};

        let (mut server, run, token) = paired_server();
        let dir = std::env::temp_dir().join(format!("maryport-stop-{run}"));
        fs::create_dir(&dir).unwrap();
        let pilot = Some(MaryportPilot::SignalledTimetable);
        let features = LiveFeatures {
            session_recovery: true,
            ..LiveFeatures::default()
        };
        let result = with_maryport_plan(12, None, pilot, features, true, |live| {
            server.checkpoint = Some(CheckpointStore::open(&dir.join("session.json"))?);
            let now = Instant::now();
            let start = CabRequest::StartXo3Drill {
                run_id: 12,
                client: "local".into(),
            };
            assert_eq!(live.command(start, now)?, Outcome::Applied);
            for _ in 0..4 {
                live.tick(now);
            }
            server.persist(live)?;
            assert!(server.xo3_checkpoint(live).is_ok());
            let held = live.snapshot().state;
            let nodes = held.xo3.as_ref().unwrap();
            assert_eq!(nodes.phase, Xo3Phase::Held);
            assert!(nodes.standstill_verified && !nodes.yard.online);
            assert!(!held.recovery_required && held.emergency_stop.is_none());
            for key in [
                "block:up-east",
                "block:xo3-lead",
                "block:goods-siding",
                "point:xo3-main",
                "point:xo3-yard",
            ] {
                assert_eq!(held.railway.locks[key].locomotive, "shunter");
            }

            // The phone reader is already admitted when the writer checks for stops.
            let phone = server.phone.as_mut().unwrap();
            let message = phone_message(phone, &token, "emergency_stop");
            let mut stop = TcpStream::connect(&phone.host).unwrap();
            stop.set_read_timeout(Some(RESPONSE_TIMEOUT)).unwrap();
            admit_loopback(phone, &server.audit);
            assert!(!server.drain_stops(live)?);

            let body = json!({"action":"restart_xo3","client":"local","run_id":12});
            let mut desk = TcpStream::connect(&server.host).unwrap();
            desk.set_read_timeout(Some(RESPONSE_TIMEOUT)).unwrap();
            desk.write_all(post(&server, &body).as_bytes()).unwrap();
            let (mut stream, _) = server.listener.accept().unwrap();
            let request = read_request(
                &mut stream,
                &server.host,
                &server.origin,
                &server.audit,
                "cab",
                live.revision(),
            )
            .unwrap();
            // The local restart has been selected. Finish publishing the paired stop first.
            stop.write_all(message.as_bytes()).unwrap();
            let phone = server.phone.as_mut().unwrap();
            phone.workers.pop().unwrap().join().unwrap();
            let change = server.serve_request(request, Responder::Local(stream), live)?;
            let report = live.operating_session_report().unwrap();
            assert_eq!(replay_operating_session(&report)?, report);
            let (current, data) = match change {
                None => {
                    let reply = io::read_to_string(desk).unwrap();
                    let (head, body) = reply.split_once("\r\n\r\n").unwrap();
                    let body: Value = serde_json::from_str(body).unwrap();
                    let conflict = head.starts_with("HTTP/1.1 409");
                    let refused = conflict && body["error"].is_string();
                    let ok = head.starts_with("HTTP/1.1 200");
                    let denied = ok && body["outcome"] == "no_authority";
                    assert!(refused || denied);
                    assert!(server.xo3_checkpoint(live).is_ok());
                    (live.snapshot(), crate::audit_test::read(None, run, 2))
                }
                Some(SessionChange::RestartXo3(_, saved)) => {
                    // Observe the pending stop in the run restored from this checkpoint.
                    let next = getrandom::u64().unwrap();
                    server.audit = Audit::start(next);
                    let fresh = with_maryport_plan(13, None, pilot, features, true, |fresh| {
                        saved.restore(fresh)?;
                        server.persist(fresh)?;
                        assert!(server.drain_stops(fresh)?);
                        let report = fresh.operating_session_report().unwrap();
                        assert_eq!(replay_operating_session(&report)?, report);
                        Ok(fresh.snapshot())
                    })?;
                    assert!(fresh.state.recovery_required);
                    let mut data = crate::audit_test::read(None, run, 1);
                    data.push_str(&crate::audit_test::read(None, next, 1));
                    (fresh, data)
                }
                Some(SessionChange::Reset(_)) => panic!("unexpected session reset"),
            };
            assert_eq!(current.state.railway.locks, held.railway.locks);
            assert!(!data.contains(&token));
            let reply = io::read_to_string(stop).unwrap();
            Ok((current, reply, data))
        });
        fs::remove_dir_all(dir).unwrap();
        let (current, reply, data) = result?;
        let rows: Vec<Value> = data
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        let stop = rows.iter().find(|row| row["action"] == "emergency_stop");
        let stop = stop.expect("paired stop decision");
        let observed = (
            current.run_id,
            reply.lines().next().unwrap(),
            stop["reason"].as_str().unwrap(),
            current.state.emergency_stop.is_some(),
        );
        assert_eq!(observed, (12, "HTTP/1.1 200 OK", "applied", true));
        assert_eq!(rows[0]["decision"], "accepted");
        assert_eq!(rows[1]["action"], "restart_xo3");
        assert_eq!(rows[1]["decision"], "refused");
        Ok(())
    }

    #[test]
    fn an_unclassified_phone_request_does_not_block_desk_braking() -> Result<(), String> {
        use crate::maryport_http::timeouts::{exchange, post};
        use model_railway_control::{
            handover::Outcome,
            maryport_live::{
                CabKind, MaryportPilot, replay_operating_session, with_maryport_live_pilot,
            },
            shunting::CabDriveDemand,
        };
        use std::io::Write;

        let (mut server, _, token) = paired_server();
        let pilot = Some(MaryportPilot::LocomotiveCab(CabKind::Class37));
        with_maryport_live_pilot(12, None, pilot, |live| {
            let now = Instant::now();
            let start = CabRequest::Start {
                run_id: 12,
                client: "desk".into(),
            };
            assert_eq!(live.command(start, now)?, Outcome::Applied);
            let trains = live.snapshot().state.railway.locomotives;
            let index = trains.iter().position(|t| t.id == "passenger").unwrap();
            for _ in 0..500 {
                live.tick(now);
                let train = &live.snapshot().state.railway.locomotives[index];
                if train.speed_mm_per_tick > 0 {
                    break;
                }
            }
            let take = CabRequest::Acquire {
                run_id: 12,
                client: "desk".into(),
            };
            assert_eq!(live.command(take, now)?, Outcome::Acquired);
            let moving = live.snapshot().state;
            let locks = &moving.railway.locks;
            assert!(locks.values().any(|lock| lock.locomotive == "passenger"));
            let speed = moving.railway.locomotives[index].speed_mm_per_tick;
            assert!(speed > 0);
            let epoch = moving.leases["passenger"].epoch;
            // A brake application cuts tractive effort even with the power handle open.
            let drive = CabDriveDemand {
                power: 50,
                train_brake: 100,
                ..CabDriveDemand::default()
            };
            let body = json!({
                "action":"cab_drive","client":"desk","run_id":12,"epoch":epoch,"drive":drive
            });
            let brake = post(&server, &body);
            let phone = server.phone.as_mut().unwrap();
            let message = phone_message(phone, &token, "emergency_stop");
            let mut socket = TcpStream::connect(&phone.host).unwrap();
            socket.set_read_timeout(Some(RESPONSE_TIMEOUT)).unwrap();
            admit_loopback(phone, &server.audit);
            let (status, reply) = exchange(&mut server, live, &brake, true);
            assert_eq!(status, 200);
            assert_eq!(reply["outcome"], "applied");
            live.tick(now);
            let braked = live.snapshot().state;
            let train = &braked.railway.locomotives[index];
            let force = train.traction.as_ref().unwrap().cab_force.as_ref().unwrap();
            assert!(force.train_brake_force_n > 0);
            assert_eq!(force.lead_tractive_effort_n, 0);
            assert!(train.speed_mm_per_tick < speed);
            assert!(braked.emergency_stop.is_none());
            assert_eq!(braked.leases["passenger"].epoch, epoch);
            assert_eq!(braked.railway.locks, moving.railway.locks);

            socket.write_all(message.as_bytes()).unwrap();
            let phone = server.phone.as_mut().unwrap();
            phone.workers.pop().unwrap().join().unwrap();
            assert!(server.drain_stops(live)?);
            let reply = io::read_to_string(socket).unwrap();
            assert!(reply.starts_with("HTTP/1.1 200"));
            assert!(live.snapshot().state.emergency_stop.is_some());
            let report = live.operating_session_report().unwrap();
            assert_eq!(replay_operating_session(&report)?, report);
            Ok(())
        })
    }

    #[test]
    fn operator_listener_allows_only_explicit_private_ipv4() {
        for rejected in [
            "0.0.0.0",
            "127.0.0.1",
            "169.254.1.2",
            "172.32.0.1",
            "8.8.8.8",
            "::1",
        ] {
            assert!(!private_ipv4(rejected.parse().unwrap()), "{rejected}");
        }
        for allowed in ["10.0.0.1", "172.16.0.1", "172.31.0.1", "192.168.0.1"] {
            assert!(private_ipv4(allowed.parse().unwrap()), "{allowed}");
        }
    }
}
