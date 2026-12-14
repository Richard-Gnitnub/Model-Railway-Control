//! Local HTTP transport for the simulated Maryport cab and observer display.

use std::{
    fs,
    io::{self, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::Path,
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use model_railway_control::{
    handover::Outcome,
    maryport_live::{
        BrakingRates, CabRequest, LiveSnapshot, LiveStatus, MaryportLive, MaryportPilot,
        with_maryport_live_pilot,
    },
    withrottle::Gateway,
};
use serde_json::{Value, json};

use crate::maryport_checkpoint::CheckpointStore;

const HEADER_LIMIT: usize = 8192;
const BODY_LIMIT: usize = 1024;
const RUN_ID_LIMIT: u64 = 1 << 53; // Browser JSON parses integers as Number.
const REQUEST_TIMEOUT: Duration = Duration::from_millis(250);
const POLL_INTERVAL: Duration = Duration::from_millis(10);
const HTML: &str = "text/html; charset=utf-8";
const JSON: &str = "application/json; charset=utf-8";
type Rejection = (&'static str, &'static str);

pub fn serve(
    display: &Path,
    address: SocketAddr,
    interval: Duration,
    withrottle: Option<SocketAddr>,
    checkpoint: Option<&Path>,
    braking_profile: Option<BrakingRates>,
    pilot: Option<MaryportPilot>,
) -> Result<(), String> {
    if !address.ip().is_loopback() {
        return Err("the Maryport simulator requires a loopback address".to_owned());
    }
    let checkpoint = checkpoint.map(CheckpointStore::open).transpose()?;
    let mut saved = checkpoint
        .as_ref()
        .map(CheckpointStore::load)
        .transpose()?
        .flatten();
    let display = fs::read(display).map_err(|error| {
        format!(
            "cannot read Maryport display {}: {error}",
            display.display()
        )
    })?;
    let listener = TcpListener::bind(address)
        .map_err(|error| format!("cannot listen for Maryport cab: {error}"))?;
    listener
        .set_nonblocking(true)
        .map_err(|error| format!("cannot set nonblocking Maryport listener: {error}"))?;
    let host = listener
        .local_addr()
        .map_err(|error| format!("cannot read Maryport listener address: {error}"))?
        .to_string();
    let origin = format!("http://{host}");
    let mut gateway = withrottle
        .map(|address| {
            with_maryport_live_pilot(0, braking_profile, pilot, |live| {
                Gateway::bind(address, live.roster(), live.locomotives())
            })
        })
        .transpose()?;
    // The run ID scopes cab requests, including across restarts. Replay uses
    // the recorded simulation events and does not depend on the wall clock.
    let mut run_id = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| u64::try_from(elapsed.as_micros()).ok())
        .filter(|run_id| *run_id < RUN_ID_LIMIT)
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
        listener,
        display,
        host,
        origin,
        interval,
        checkpoint,
    };
    let mut pending_reset: Option<TcpStream> = None;
    loop {
        pending_reset = Some(with_maryport_live_pilot(
            run_id,
            braking_profile,
            pilot,
            |live| {
                if let Some(mut stream) = pending_reset.take() {
                    if let Some(gateway) = &mut gateway {
                        gateway.reset_clients();
                    }
                    send_json(
                        &mut stream,
                        "200 OK",
                        json!({"snapshot": view(live, None), "outcome": "applied"}),
                    );
                } else {
                    if let Some(saved) = saved.take() {
                        live.restore_checkpoint(saved.recording).map_err(|error| {
                            format!("cannot restore Maryport checkpoint: {error}")
                        })?;
                        server.persist(live)?;
                    }
                    println!("Live Maryport at {}", server.origin);
                    if let Some(gateway) = &gateway {
                        let bound = gateway.local_addr().map_err(|error| error.to_string())?;
                        println!("WiThrottle listening on {bound}");
                    }
                    io::stdout().flush().map_err(|error| error.to_string())?;
                }
                server.run(live, gateway.as_mut())
            },
        )?);
        run_id = run_id
            .checked_add(1)
            .filter(|next| *next < RUN_ID_LIMIT)
            .ok_or("Maryport run ID exhausted")?;
    }
}

struct Server {
    listener: TcpListener,
    display: Vec<u8>,
    host: String,
    origin: String,
    interval: Duration,
    checkpoint: Option<CheckpointStore>,
}

impl Server {
    fn persist(&mut self, live: &MaryportLive<'_, '_>) -> Result<(), String> {
        if let Some(checkpoint) = &mut self.checkpoint {
            checkpoint.sync(live)?;
        }
        Ok(())
    }

    fn run(
        &mut self,
        live: &mut MaryportLive<'_, '_>,
        mut gateway: Option<&mut Gateway>,
    ) -> Result<TcpStream, String> {
        let mut next_tick = Instant::now() + self.interval;
        loop {
            let now = Instant::now();
            if now >= next_tick {
                live.tick(now);
                self.persist(live)?;
                next_tick = now + self.interval;
            }
            if let Some(gateway) = &mut gateway {
                gateway.poll(live)?;
                self.persist(live)?;
            }
            match self.listener.accept() {
                Ok((stream, _)) => {
                    if let Some(reset) = self.serve_request(stream, live)? {
                        return Ok(reset);
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    thread::sleep(POLL_INTERVAL.min(next_tick.saturating_duration_since(now)));
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(format!("Maryport listener failed: {error}")),
            }
        }
    }

    fn serve_request(
        &mut self,
        mut stream: TcpStream,
        live: &mut MaryportLive<'_, '_>,
    ) -> Result<Option<TcpStream>, String> {
        if stream
            .set_nonblocking(false)
            .and_then(|()| stream.set_write_timeout(Some(REQUEST_TIMEOUT)))
            .is_err()
        {
            return Ok(None);
        }
        let request = match Request::read(&mut stream, &self.host, &self.origin) {
            Ok(request) => request,
            Err((status, message)) => {
                send_json(&mut stream, status, json!({"error": message}));
                return Ok(None);
            }
        };
        match (request.post, request.path.as_str()) {
            (false, "/") => send(
                &mut stream,
                "303 See Other",
                HTML,
                "Location: /cab\r\n",
                b"",
            ),
            (false, "/cab" | "/tv") => send(&mut stream, "200 OK", HTML, "", &self.display),
            (false, "/favicon.ico") => send(&mut stream, "204 No Content", "text/plain", "", b""),
            (false, "/api/state") => send_json(
                &mut stream,
                "200 OK",
                json!(view(live, request.client.as_deref())),
            ),
            (false, "/api/replay") => {
                if live.snapshot().status != LiveStatus::Complete {
                    send_json(
                        &mut stream,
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
                    send(&mut stream, "200 OK", JSON, disposition, &bytes);
                }
            }
            (true, "/api/cab") => {
                let command: CabRequest = match serde_json::from_slice(&request.body) {
                    Ok(command) => command,
                    Err(_) => {
                        send_json(
                            &mut stream,
                            "400 Bad Request",
                            json!({"error": "Invalid cab command."}),
                        );
                        return Ok(None);
                    }
                };
                let reset = matches!(command, CabRequest::Reset { .. });
                let client = command.client().to_owned();
                let outcome = live.command(command, Instant::now());
                self.persist(live)?;
                match outcome {
                    Ok(Outcome::Applied) if reset => return Ok(Some(stream)),
                    Ok(outcome) => send_json(
                        &mut stream,
                        "200 OK",
                        json!({"snapshot":view(live, Some(&client)), "outcome":outcome}),
                    ),
                    Err(error) => send_json(
                        &mut stream,
                        "409 Conflict",
                        json!({"snapshot":view(live, Some(&client)), "error":error}),
                    ),
                }
            }
            _ => send_json(
                &mut stream,
                "404 Not Found",
                json!({"error": "Unknown Maryport path."}),
            ),
        }
        Ok(None)
    }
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
    post: bool,
    path: String,
    client: Option<String>,
    body: Vec<u8>,
}

impl Request {
    fn read(stream: &mut TcpStream, host: &str, origin: &str) -> Result<Self, Rejection> {
        let deadline = Instant::now() + REQUEST_TIMEOUT;
        let mut bytes = Vec::new();
        let end = loop {
            if let Some(end) = bytes.windows(4).position(|part| part == b"\r\n\r\n") {
                break end;
            }
            read_more(stream, &mut bytes, HEADER_LIMIT, deadline)?;
        };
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
            return Err(("403 Forbidden", "Use the configured loopback address."));
        }
        if header(&headers, "Transfer-Encoding")?.is_some() {
            return Err(("400 Bad Request", "Transfer encoding is unsupported."));
        }
        let length = header(&headers, "Content-Length")?
            .map(str::parse::<usize>)
            .transpose()
            .map_err(|_| ("400 Bad Request", "Invalid content length."))?;
        let client = header(&headers, "X-Maryport-Cab")?.map(str::to_owned);
        let body_start = end + 4;
        if !post {
            if length.unwrap_or_default() != 0 {
                return Err(("400 Bad Request", "GET requests do not carry a body."));
            }
            return Ok(Self {
                post,
                path,
                client,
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
            read_more(stream, &mut bytes, body_end, deadline)?;
        }
        Ok(Self {
            post,
            path,
            client,
            body: bytes[body_start..body_end].to_vec(),
        })
    }
}

fn read_more(
    stream: &mut TcpStream,
    bytes: &mut Vec<u8>,
    limit: usize,
    deadline: Instant,
) -> Result<(), Rejection> {
    if bytes.len() >= limit {
        return Err((
            "431 Request Header Fields Too Large",
            "HTTP headers are too large.",
        ));
    }
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err(("408 Request Timeout", "Request timed out."));
    }
    stream
        .set_read_timeout(Some(remaining))
        .map_err(|_| ("400 Bad Request", "Cannot read request."))?;
    let mut buffer = [0; 1024];
    let capacity = buffer.len().min(limit - bytes.len());
    match stream.read(&mut buffer[..capacity]) {
        Ok(0) => Err(("400 Bad Request", "Request ended early.")),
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
            Err(("408 Request Timeout", "Request timed out."))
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

fn send_json(stream: &mut TcpStream, status: &str, body: Value) {
    let encoded = body.to_string();
    send(stream, status, JSON, "", encoded.as_bytes());
}

fn send(stream: &mut TcpStream, status: &str, kind: &str, extra: &str, body: &[u8]) {
    let result = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\
         Cache-Control: no-store\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\n\
         Content-Security-Policy: default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'\r\n\
         Referrer-Policy: no-referrer\r\n{extra}\r\n",
        body.len()
    );
    if result.is_ok() {
        let _ = stream.write_all(body);
    }
}
