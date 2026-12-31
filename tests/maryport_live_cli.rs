use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use model_railway_control::{
    handover::{HandoverEvent, HandoverReport, HandoverState, Outcome, Owner},
    passing_loop::RouteLock,
    shunting::{ShuntingObservation, ShuntingResult},
};
use serde::Deserialize;
use serde_json::{Value, json};

#[path = "support/audit.rs"]
mod audit_test;

const BINARY: &str = env!("CARGO_BIN_EXE_model-railway-control");
const CAB: &str = "b16aad75-4b66-41c9-8d51-b5a5a3251aea";
const OTHER_CAB: &str = "b16aad75-4b66-41c9-8d51-b5a5a3251aeb";
const SHUNTER: &str = "shunter";
const PASSENGER: &str = "passenger";

struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Server {
    _process: Process,
    address: SocketAddr,
    state_home: PathBuf,
}

struct Response {
    status: u16,
    body: Vec<u8>,
}

impl Response {
    fn ok(self) -> Vec<u8> {
        assert_eq!(self.status, 200, "{}", String::from_utf8_lossy(&self.body));
        self.body
    }
}

#[derive(Debug, Deserialize)]
struct Snapshot {
    run_id: u64,
    revision: usize,
    status: String,
    state: HandoverState,
}

#[derive(Deserialize)]
struct CommandReply {
    snapshot: Snapshot,
    outcome: Value,
}

impl Server {
    fn spawn() -> Self {
        let id = getrandom::u64().unwrap();
        let state_home = std::env::temp_dir().join(format!("maryport-audit-{id}"));
        Self::spawn_in(state_home, &[])
    }

    fn spawn_in(state_home: PathBuf, options: &[&str]) -> Self {
        let display = Path::new(env!("CARGO_MANIFEST_DIR")).join("tools/tv-display/monitor.html");
        let mut process = Process(
            Command::new(BINARY)
                .env("XDG_STATE_HOME", &state_home)
                .arg("serve-maryport")
                .arg(display)
                .args(["127.0.0.1:0", "60"])
                .args(options)
                .stderr(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .expect("start live Maryport"),
        );
        let stdout = process.0.stdout.take().expect("open server stdout");
        let (ready, notice) = mpsc::sync_channel(1);
        thread::spawn(move || {
            let mut stdout = BufReader::new(stdout);
            let mut line = String::new();
            let result = stdout.read_line(&mut line).map(|_| line);
            let _ = ready.send(result);
            let _ = std::io::copy(&mut stdout, &mut std::io::sink());
        });
        let line = notice
            .recv_timeout(Duration::from_secs(5))
            .expect("Maryport announces its address")
            .expect("read Maryport address");
        let address = line
            .trim()
            .strip_prefix("Live Maryport at http://")
            .unwrap_or_else(|| panic!("unexpected startup message: {line:?}"))
            .parse()
            .expect("parse loopback address");
        Self {
            _process: process,
            address,
            state_home,
        }
    }

    fn request(&self, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8]) -> Response {
        let timeout = Duration::from_secs(3);
        let mut stream =
            TcpStream::connect_timeout(&self.address, timeout).expect("connect to Maryport");
        stream
            .set_read_timeout(Some(timeout))
            .expect("HTTP read timeout");
        stream
            .set_write_timeout(Some(timeout))
            .expect("HTTP write timeout");
        let mut request = format!(
            "{method} {path} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n",
            self.address
        );
        if method == "POST" {
            request.push_str(&format!(
                "Content-Type: application/json\r\nContent-Length: {}\r\n",
                body.len()
            ));
        }
        for (name, value) in headers {
            request.push_str(&format!("{name}: {value}\r\n"));
        }
        request.push_str("\r\n");
        stream
            .write_all(request.as_bytes())
            .expect("send HTTP request");
        stream.write_all(body).expect("send JSON body");
        let mut response = Vec::new();
        stream.read_to_end(&mut response).unwrap_or_else(|error| {
            panic!(
                "read {method} {path}: {error}; {}",
                String::from_utf8_lossy(&response)
            )
        });
        let boundary = response
            .windows(4)
            .position(|bytes| bytes == b"\r\n\r\n")
            .expect("HTTP header boundary");
        let head = std::str::from_utf8(&response[..boundary]).expect("decode HTTP headers");
        let status = head
            .lines()
            .next()
            .and_then(|line| line.split_ascii_whitespace().nth(1))
            .expect("HTTP status")
            .parse()
            .expect("parse status code");
        Response {
            status,
            body: response.split_off(boundary + 4),
        }
    }

    fn post(&self, command: Value) -> Response {
        self.request(
            "POST",
            "/api/cab",
            &[("Origin", &format!("http://{}", self.address))],
            &serde_json::to_vec(&command).expect("encode cab command"),
        )
    }

    fn command(&self, command: Value) -> CommandReply {
        serde_json::from_slice(&self.post(command).ok()).expect("decode cab reply")
    }

    fn state(&self, client: Option<&str>) -> Snapshot {
        let headers: Vec<_> = client
            .map(|value| ("X-Maryport-Cab", value))
            .into_iter()
            .collect();
        serde_json::from_slice(&self.request("GET", "/api/state", &headers, &[]).ok())
            .expect("decode live snapshot")
    }

    fn wait_for(&self, accept: impl Fn(&Snapshot) -> bool) -> Snapshot {
        let deadline = Instant::now() + Duration::from_secs(9);
        loop {
            let state = self.state(Some(CAB));
            if accept(&state) {
                return state;
            }
            assert!(Instant::now() < deadline, "Maryport stalled at {state:?}");
            thread::sleep(Duration::from_millis(15));
        }
    }
}

fn train<'a>(state: &'a HandoverState, id: &str) -> &'a ShuntingObservation {
    state
        .railway
        .locomotives
        .iter()
        .find(|train| train.id == id)
        .expect("recorded train")
}

fn shunter_locks(state: &HandoverState) -> BTreeMap<&str, &RouteLock> {
    state
        .railway
        .locks
        .iter()
        .filter(|(_, lock)| lock.locomotive == SHUNTER)
        .map(|(id, lock)| (id.as_str(), lock))
        .collect()
}

fn replay(report: &[u8]) -> Output {
    let mut child = Command::new(BINARY)
        .args(["replay", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start native replay");
    child
        .stdin
        .take()
        .expect("open replay input")
        .write_all(report)
        .expect("write replay input");
    child.wait_with_output().expect("collect replay output")
}

#[test]
fn malformed_cab_input_keeps_only_known_actions_and_default_targets() {
    let server = Server::spawn();
    let ready = server.state(None);
    let run = ready.run_id;
    for command in [
        json!({"action":"speed", "run_id":run, "client":CAB, "epoch":1, "speed_step":256}),
        json!({"action":"set_layout_time", "run_id":run, "client":CAB, "minute_of_day":65536}),
        json!({"action":"private-action", "run_id":run, "client":CAB}),
    ] {
        assert_eq!(server.post(command).status, 400);
        assert_eq!(server.state(None).state, ready.state);
    }
    let home = server.state_home.clone();
    audit_test::read(Some(&home), run, 3);
    drop(server);
    let data = audit_test::read(Some(&home), run, 3);
    assert!(!data.contains("private-action"));
    assert!(!data.contains(CAB));
    let expected = [
        ("speed", "shunter"),
        ("set_layout_time", "railway"),
        ("unknown", "unknown"),
    ];
    for (line, (action, target)) in data.lines().zip(expected) {
        let row: Value = serde_json::from_str(line).unwrap();
        assert_eq!(row["action"], action);
        assert_eq!(row["target"], target);
        assert_eq!(row["reason"], "invalid_command");
        assert_eq!(row["revision"], ready.revision);
    }
}

#[test]
fn rejected_train_selection_retains_a_private_decision_without_dispatch() {
    let server = Server::spawn();
    let before = server.state(None);
    let start = json!({"action":"start", "client":CAB, "run_id":before.run_id});
    let refused = server.request(
        "POST",
        "/api/cab",
        &[
            ("Origin", &format!("http://{}", server.address)),
            ("X-Maryport-Locomotive", SHUNTER),
            ("X-Maryport-Phone", "synthetic-secret"),
        ],
        &serde_json::to_vec(&start).unwrap(),
    );
    assert_eq!(refused.status, 400);
    let after = server.state(None);
    assert_eq!(after.revision, before.revision);
    assert_eq!(after.state, before.state);
    assert_eq!(server.command(start).outcome, "applied");
    let home = server.state_home.clone();
    audit_test::read(Some(&home), before.run_id, 2);
    drop(server);
    let bytes = audit_test::read(Some(&home), before.run_id, 2);
    assert!(!bytes.contains(CAB));
    assert!(!bytes.contains("synthetic-secret"));
    let rows: Vec<Value> = bytes
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["action"], "start");
    assert_eq!(rows[0]["target"], SHUNTER);
    assert_eq!(rows[0]["operator"], "unknown");
    assert_eq!(rows[0]["decision"], "refused");
    assert_eq!(rows[0]["revision"], before.revision);
    assert_eq!(rows[1]["decision"], "accepted");
    assert_eq!(rows[1]["session"], before.run_id);
}

fn audit_warning(server: &mut Server) -> mpsc::Receiver<()> {
    let stderr = server._process.0.stderr.take().unwrap();
    let (sender, warning) = mpsc::sync_channel(1);
    thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if line.contains("Command audit unavailable") {
                let _ = sender.send(());
                break;
            }
        }
    });
    warning
}

#[test]
fn unavailable_storage_warns_and_still_allows_an_emergency_stop() {
    use model_railway_control::handover::EmergencyStopState;

    let home = std::env::temp_dir().join(format!("offline-audit-{}", getrandom::u64().unwrap()));
    let mut file = std::fs::OpenOptions::new();
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut file, 0o600);
    file.write(true).create_new(true).open(&home).unwrap();
    let mut server = Server::spawn_in(home.clone(), &[]);
    audit_warning(&mut server)
        .recv_timeout(Duration::from_secs(3))
        .unwrap();

    let run = server.state(None).run_id;
    let command = |action| server.command(json!({"action":action, "client":CAB, "run_id":run}));
    assert_eq!(command("start").outcome, "applied");
    server.wait_for(|s| train(&s.state, SHUNTER).speed_mm_per_tick > 0);
    let stop = command("emergency_stop");
    assert_eq!(stop.outcome, "applied");
    let held = stop.snapshot.state;
    assert_eq!(held.emergency_stop, Some(EmergencyStopState::Stopping));
    assert!(!held.railway.locks.is_empty());
    let stopped =
        server.wait_for(|s| s.state.emergency_stop == Some(EmergencyStopState::StandstillVerified));
    assert_eq!(stopped.state.railway.locks, held.railway.locks);
    for id in [SHUNTER, PASSENGER] {
        assert_eq!(train(&stopped.state, id).speed_mm_per_tick, 0);
    }
    drop(server);
    std::fs::remove_file(home).unwrap();
}

#[test]
fn repeated_stop_preserves_locks_and_a_missing_tail_is_detectable() {
    let mut server = Server::spawn();
    let warning = audit_warning(&mut server);
    let run = server.state(None).run_id;
    let command = |action| server.command(json!({"action":action, "client":CAB, "run_id":run}));
    assert_eq!(command("start").outcome, "applied");
    server.wait_for(|s| train(&s.state, SHUNTER).speed_mm_per_tick > 0);
    let stop = command("emergency_stop");
    assert_eq!(stop.outcome, "applied");
    let first = stop.snapshot.state;
    assert!(first.emergency_stop_id.is_some());
    assert!(!first.railway.locks.is_empty());
    let again = command("emergency_stop");
    assert_eq!(again.outcome, "applied");
    let second = again.snapshot.state;
    assert_eq!(second.emergency_stop_id, first.emergency_stop_id);
    assert_eq!(second.railway.locks, first.railway.locks);

    let dir = server.state_home.join("model-railway-control/audit");
    let journal = dir.join(format!("{run}.jsonl"));
    let data = audit_test::read(Some(&server.state_home), run, 3);
    let rows: Vec<Value> = data
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[1]["decision"], "accepted");
    assert_eq!(rows[2]["action"], "emergency_stop");
    assert_eq!(rows[2]["decision"], "duplicate");
    assert_eq!(rows[2]["duplicate_of"], 2);
    let count = std::fs::read_to_string(journal.with_extension("count")).unwrap();
    assert_eq!(count.trim(), "3");
    let retained = data.lines().take(2).collect::<Vec<_>>().join("\n");
    std::fs::write(&journal, format!("{retained}\n")).unwrap();
    let reopened = std::fs::read_to_string(&journal).unwrap();
    let expected: usize = count.trim().parse().unwrap();
    assert_ne!(reopened.lines().count(), expected);
    let final_stop = command("emergency_stop");
    assert_eq!(final_stop.outcome, "applied");
    assert_eq!(final_stop.snapshot.state.railway.locks, first.railway.locks);
    warning.recv_timeout(Duration::from_secs(3)).unwrap();
}

#[test]
fn accessory_decisions_include_origin_rejection_and_refused_route() {
    let home = std::env::temp_dir().join(format!("drill-audit-{}", getrandom::u64().unwrap()));
    let server = Server::spawn_in(home, &["--accessory-node-drill"]);
    let snapshot = || {
        let body = server.request("GET", "/api/state", &[], &[]).ok();
        serde_json::from_slice::<Value>(&body).unwrap()
    };
    let ready = snapshot();
    let run = ready["run_id"].as_u64().unwrap();
    let reserve = json!({"action":"reserve", "revision":0, "run_id":run});
    let untrusted = server.request("POST", "/api/cab", &[], b"private-origin");
    assert_eq!(untrusted.status, 403);
    assert_eq!(snapshot(), ready);
    let invalid = json!({"action":"private-input", "revision":0, "run_id":run});
    assert_eq!(server.post(invalid).status, 400);
    let held: Value = serde_json::from_slice(&server.post(reserve.clone()).ok()).unwrap();
    assert_eq!(server.post(reserve).status, 409);
    let deadline = Instant::now() + Duration::from_secs(3);
    while snapshot()["state"]["can_move"] != true {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(10));
    }
    let revision = snapshot()["revision"].clone();
    let conflict = json!({"action":"conflict", "revision":revision, "run_id":run});
    let refused: Value = serde_json::from_slice(&server.post(conflict).ok()).unwrap();
    assert_eq!(refused["message"], "Conflicting route refused.");
    let locks = &held["state"]["locks"];
    assert_eq!(locks.as_object().unwrap().len(), 3);
    assert_eq!(&refused["state"]["locks"], locks);
    let report = server.request("GET", "/api/replay", &[], &[]).ok();
    let replayed = replay(&report);
    assert!(replayed.status.success());
    assert_eq!(replayed.stdout, report);

    let home = server.state_home.clone();
    audit_test::read(Some(&home), run, 5);
    drop(server);
    let data = audit_test::read(Some(&home), run, 5);
    assert!(!data.contains("private-"));
    let expected = [
        ("unknown", "refused"),
        ("unknown", "refused"),
        ("reserve", "accepted"),
        ("reserve", "duplicate"),
        ("conflict", "refused"),
    ];
    assert_eq!(data.lines().count(), expected.len());
    for (i, (line, (action, decision))) in data.lines().zip(expected).enumerate() {
        let row: Value = serde_json::from_str(line).unwrap();
        assert_eq!(row["source"], "accessory");
        assert_eq!(row["action"], action);
        assert_eq!(row["decision"], decision);
        assert_eq!(row["sequence"], i + 1);
        if i == 3 {
            assert_eq!(row["duplicate_of"], 3);
        }
    }
}

#[test]
fn maryport_live_browser_handover_preserves_route_and_replays_exactly() {
    let server = Server::spawn();
    let ready = server.state(None);
    assert_eq!(ready.status, "ready");
    assert_eq!(ready.revision, 0);
    let run = ready.run_id;
    let started = server.command(json!({"action":"start", "client":CAB, "run_id":run}));
    assert_eq!(started.snapshot.status, "running");

    let running = server.wait_for(|snapshot| {
        let shunter = train(&snapshot.state, SHUNTER);
        let passenger = train(&snapshot.state, PASSENGER);
        shunter.active_route.as_deref() == Some("shunt-to-siding")
            && passenger.active_route.as_deref() == Some("passenger-via-up")
            && shunter.speed_mm_per_tick > 0
            && passenger.speed_mm_per_tick > 0
    });
    let locked = shunter_locks(&running.state);
    assert_eq!(
        locked.keys().copied().collect::<Vec<_>>(),
        ["block:goods-siding", "block:headshunt", "point:xo3-yard"]
    );
    let acquired = server.command(json!({"action":"acquire", "client":CAB, "run_id":run}));
    assert_eq!(acquired.outcome, "acquired");
    assert_eq!(shunter_locks(&acquired.snapshot.state), locked);
    let lease = &acquired.snapshot.state.leases[SHUNTER];
    assert_eq!(lease.owner, Owner::Manual);
    assert_eq!(lease.client.as_deref(), Some(CAB));
    let epoch = lease.epoch;
    assert_eq!(server.state(None).state.leases[SHUNTER].client, None);
    assert_eq!(
        server.state(Some(OTHER_CAB)).state.leases[SHUNTER].client,
        None
    );

    let rival = server.command(json!({"action":"acquire", "client":OTHER_CAB, "run_id":run}));
    assert_eq!(rival.outcome, "already_owned");
    let foreign = server.command(json!({
        "action":"speed", "client":OTHER_CAB, "run_id":run, "epoch":epoch, "speed_step":0
    }));
    assert_eq!(foreign.outcome, "stale_lease");
    assert_eq!(shunter_locks(&foreign.snapshot.state), locked);

    let changed = server.command(json!({
        "action":"speed", "client":CAB, "run_id":run, "epoch":epoch, "speed_step":63
    }));
    assert_eq!(changed.outcome, "applied");
    assert_eq!(
        changed.snapshot.state.leases[SHUNTER].requested_speed_mm_per_tick,
        120
    );
    let passenger_before = train(&acquired.snapshot.state, PASSENGER);
    let adjusted = server.wait_for(|snapshot| {
        train(&snapshot.state, SHUNTER).speed_mm_per_tick == 120
            && train(&snapshot.state, PASSENGER) != passenger_before
    });
    assert_eq!(adjusted.state.leases[SHUNTER].owner, Owner::Manual);
    assert_eq!(shunter_locks(&adjusted.state), locked);

    let released =
        server.command(json!({"action":"release", "client":CAB, "run_id":run, "epoch":epoch}));
    assert_eq!(released.outcome, "released");
    assert_eq!(
        released.snapshot.state.leases[SHUNTER].owner,
        Owner::Automation
    );
    assert_eq!(released.snapshot.state.leases[SHUNTER].epoch, epoch + 1);
    assert_eq!(shunter_locks(&released.snapshot.state), locked);
    assert_eq!(
        train(&released.snapshot.state, SHUNTER).speed_mm_per_tick,
        120
    );
    let stale = server.command(json!({
        "action":"speed", "client":CAB, "run_id":run, "epoch":epoch, "speed_step":0
    }));
    assert_eq!(stale.outcome, "stale_lease");
    assert_eq!(shunter_locks(&stale.snapshot.state), locked);

    let finish = server.wait_for(|snapshot| snapshot.status == "complete");
    assert!(finish.state.railway.locks.is_empty());
    assert_eq!(train(&finish.state, SHUNTER).block, "goods-siding");
    assert_eq!(train(&finish.state, PASSENGER).block, "down-platform");
    assert_eq!(train(&finish.state, SHUNTER).speed_mm_per_tick, 0);
    assert_eq!(train(&finish.state, PASSENGER).speed_mm_per_tick, 0);

    let recorded = server.request("GET", "/api/replay", &[], &[]).ok();
    let mut report: HandoverReport = serde_json::from_slice(&recorded).expect("read native report");
    assert_eq!(report.steps.last().unwrap().state, finish.state);
    assert_eq!(report.scenario.events.len(), report.steps.len());
    let before_acquire = acquired.snapshot.revision - 2;
    let before_release = released.snapshot.revision - 2;
    for (before, outcome) in [
        (before_acquire, Outcome::Acquired),
        (before_release, Outcome::Released),
    ] {
        let prior = &report.steps[before].state;
        let handover = &report.steps[before + 1];
        assert_eq!(handover.outcome, Some(outcome));
        assert!(train(prior, SHUNTER).speed_mm_per_tick > 0);
        assert_eq!(
            handover.state.railway, prior.railway,
            "handover must not change observed railway state"
        );
        assert!(handover.commands.is_empty());
        assert!(handover.acknowledgements.is_empty());
    }
    assert!(matches!(
        &report.scenario.events[before_acquire + 1],
        HandoverEvent::Acquire { locomotive, client } if locomotive == SHUNTER && client == CAB
    ));
    assert!(matches!(
        &report.scenario.events[before_release + 1],
        HandoverEvent::Release { locomotive, client, epoch: accepted }
            if locomotive == SHUNTER && client == CAB && *accepted == epoch
    ));
    for step in &report.steps[before_acquire + 1..=before_release + 1] {
        assert_eq!(shunter_locks(&step.state), locked);
    }
    for step in &report.steps[before_acquire + 1..=before_release] {
        let lease = &step.state.leases[SHUNTER];
        assert_eq!(lease.owner, Owner::Manual);
        assert_eq!(lease.epoch, epoch);
    }
    assert!(
        report
            .steps
            .iter()
            .any(|step| step.route_decisions.iter().any(|decision| {
                decision.locomotive == PASSENGER && decision.result == ShuntingResult::RouteConflict
            }))
    );
    for _ in 0..2 {
        let result = replay(&recorded);
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(result.stdout, recorded);
    }

    assert!(
        report.steps[before_acquire + 1]
            .state
            .railway
            .locks
            .remove("point:xo3-yard")
            .is_some()
    );
    let tampered = replay(&serde_json::to_vec(&report).expect("encode altered lock"));
    assert!(!tampered.status.success());
    assert!(tampered.stdout.is_empty());
    assert!(String::from_utf8_lossy(&tampered.stderr).contains("replay mismatch"));

    let reset = server.command(json!({"action":"reset", "client":CAB, "run_id":run}));
    assert_eq!(reset.snapshot.status, "ready");
    assert_eq!(reset.snapshot.run_id, run + 1);
    assert_eq!(reset.snapshot.revision, 0);
    let old = server.post(json!({"action":"start", "client":CAB, "run_id":run}));
    assert_eq!(old.status, 409);
    assert_eq!(server.state(None).status, "ready");
}

#[test]
fn maryport_tv_reads_state_and_cab_requires_same_origin() {
    let server = Server::spawn();
    for page in ["/cab", "/tv"] {
        let html = server.request("GET", page, &[], &[]).ok();
        assert!(
            std::str::from_utf8(&html)
                .expect("display HTML")
                .contains("Railway monitor")
        );
    }
    let ready = server.state(None);
    let recording = server.request("GET", "/api/replay", &[], &[]);
    assert_eq!(recording.status, 409);
    let command =
        serde_json::to_vec(&json!({"action":"start", "client":CAB, "run_id":ready.run_id}))
            .expect("encode start command");
    let foreign = server.request(
        "POST",
        "/api/cab",
        &[("Origin", "https://example.invalid")],
        &command,
    );
    assert_eq!(foreign.status, 403);
    let absent = server.request("POST", "/api/cab", &[], &command);
    assert_eq!(absent.status, 403);
    let current = server.state(None);
    assert_eq!(current.status, "ready");
    assert_eq!(current.revision, ready.revision);
    assert_eq!(current.state, ready.state);
}
