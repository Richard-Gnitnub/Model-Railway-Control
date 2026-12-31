use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use model_railway_control::{
    handover::{
        HandoverEvent, HandoverReport, HandoverState, Outcome, Owner, SignalAspect, Xo3Phase,
    },
    maryport_live::{
        CabRequest, LiveSnapshot, LiveStatus, MaryportLive, MaryportPilot, OperatingSessionReport,
        with_maryport_live_pilot,
    },
    maryport_schedule::{OperatingMovementSnapshot, OperatingTimetableSnapshot},
    shunting::{ShuntingObservation, ShuntingResult, ShuntingScenario},
    timetable::MovementStatus,
};
use serde::Deserialize;
use serde_json::{Value, json};

#[path = "maryport_operating_session_cli/commands.rs"]
mod commands;

const BINARY: &str = env!("CARGO_BIN_EXE_model-railway-control");
const RECOVERY_OPTIONS: &[&str] = &["--session-recovery", "--layout-effects"];
const XO3_OPTIONS: &[&str] = &[
    "--maryport-r13",
    "--signalled-timetable",
    "--session-recovery",
];
const CAB: &str = "operating-session-desk";
const SHUNTER: &str = "shunter";
const PASSENGER: &str = "passenger";
const SIDING: &str = "goods-siding";
const HEADSHUNT: &str = "headshunt";
const PLATFORM: &str = "down-platform";
const TO_SIDING: &str = "shunt-to-siding";
const PASSENGER_UP: &str = "passenger-via-up";
const PASSENGER_DOWN: &str = "passenger-via-down";

struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Server {
    process: Process,
    address: SocketAddr,
}

#[derive(Debug, Deserialize)]
struct Snapshot {
    run_id: u64,
    revision: usize,
    status: String,
    state: HandoverState,
    operating_session: OperatingTimetableSnapshot,
    #[serde(default)]
    session_recovery: Value,
}

#[derive(Deserialize)]
struct CabReply {
    outcome: Outcome,
    snapshot: Snapshot,
}

fn movement<'a>(
    timetable: &'a OperatingTimetableSnapshot,
    id: &str,
) -> &'a OperatingMovementSnapshot {
    timetable
        .movements
        .iter()
        .find(|movement| movement.id == id)
        .unwrap_or_else(|| panic!("missing timetable movement {id}"))
}

impl Server {
    fn start() -> Self {
        Self::spawn(&["--operating-session"], None)
    }

    fn recovery(checkpoint: &Path) -> Self {
        Self::spawn(RECOVERY_OPTIONS, Some(checkpoint))
    }

    fn create(options: &[&str], path: &Path, tick_ms: &str) -> Self {
        let mut command = Self::program(options, None, tick_ms);
        Self::launch(command.arg("--new-checkpoint").arg(path))
    }

    fn program(options: &[&str], checkpoint: Option<&Path>, tick_ms: &str) -> Command {
        let display = Path::new(env!("CARGO_MANIFEST_DIR")).join("tools/tv-display/monitor.html");
        let mut command = Command::new(BINARY);
        command
            .arg("serve-maryport")
            .arg(display)
            .args(["127.0.0.1:0", tick_ms])
            .args(options);
        if let Some(checkpoint) = checkpoint {
            command.arg("--checkpoint").arg(checkpoint);
        }
        command.stdout(Stdio::piped());
        command
    }

    fn spawn(options: &[&str], checkpoint: Option<&Path>) -> Self {
        Self::spawn_at(options, checkpoint, "120")
    }

    fn spawn_at(options: &[&str], checkpoint: Option<&Path>, tick_ms: &str) -> Self {
        Self::launch(&mut Self::program(options, checkpoint, tick_ms))
    }

    fn launch(command: &mut Command) -> Self {
        let mut process = Process(command.spawn().expect("start Maryport"));
        let stdout = process.0.stdout.take().expect("read startup address");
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
        Self { process, address }
    }

    fn request(&self, path: &str, command: Option<Value>) -> Vec<u8> {
        self.request_with_status(path, command, 200)
    }

    fn exchange(&self, path: &str, command: Option<Value>) -> Vec<u8> {
        let timeout = Duration::from_secs(3);
        let mut stream =
            TcpStream::connect_timeout(&self.address, timeout).expect("connect to Maryport");
        stream
            .set_read_timeout(Some(timeout))
            .expect("read timeout");
        stream
            .set_write_timeout(Some(timeout))
            .expect("write timeout");
        if let Some(command) = command {
            let body = command.to_string();
            write!(
                stream,
                "POST {path} HTTP/1.1\r\nHost: {host}\r\nOrigin: http://{host}\r\nContent-Type: application/json\r\nContent-Length: {length}\r\n\r\n{body}",
                host = self.address,
                length = body.len(),
            )
            .expect("send cab command");
        } else {
            write!(
                stream,
                "GET {path} HTTP/1.1\r\nHost: {}\r\n\r\n",
                self.address
            )
            .expect("send HTTP request");
        }
        let mut response = Vec::new();
        stream
            .read_to_end(&mut response)
            .unwrap_or_else(|error| panic!("read Maryport {path}: {error}"));
        response
    }

    fn request_with_status(&self, path: &str, command: Option<Value>, status: u16) -> Vec<u8> {
        let mut response = self.exchange(path, command);
        assert!(
            response.starts_with(format!("HTTP/1.1 {status} ").as_bytes()),
            "{}",
            String::from_utf8_lossy(&response)
        );
        let boundary = response
            .windows(4)
            .position(|bytes| bytes == b"\r\n\r\n")
            .expect("HTTP header boundary");
        response.split_off(boundary + 4)
    }

    fn state(&self) -> Snapshot {
        serde_json::from_slice(&self.request("/api/state", None)).expect("decode TV snapshot")
    }

    fn command(&self, request: Value) -> CabReply {
        serde_json::from_slice(&self.request("/api/cab", Some(request))).expect("decode cab reply")
    }

    fn wait_for(&self, accept: impl Fn(&Snapshot) -> bool) -> Snapshot {
        let deadline = Instant::now() + Duration::from_secs(25);
        loop {
            let snapshot = self.state();
            if accept(&snapshot) {
                return snapshot;
            }
            assert!(
                snapshot.status != "complete" && Instant::now() < deadline,
                "expected observation did not occur at revision {}, timetable {:?}",
                snapshot.revision,
                snapshot.operating_session
            );
            thread::sleep(Duration::from_millis(15));
        }
    }
}

struct TestCheckpoint(PathBuf);

impl TestCheckpoint {
    fn new() -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory =
            std::env::temp_dir().join(format!("maryport-recovery-{}-{stamp}", std::process::id()));
        std::fs::create_dir(&directory).expect("create private test checkpoint directory");
        Self(directory)
    }

    fn path(&self) -> PathBuf {
        self.0.join("session.json")
    }
}

impl Drop for TestCheckpoint {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn private_record(state: &Path, path: &Path) -> PathBuf {
    let journal = path.canonicalize().unwrap();
    let root = state.join("model-railway-control/maryport");
    root.join(journal.strip_prefix("/").unwrap())
}

fn expect_failure(child: &mut Process, expected: &str) {
    let deadline = Instant::now() + Duration::from_secs(5);
    let status = loop {
        if let Some(status) = child.0.try_wait().unwrap() {
            break status;
        }
        assert!(Instant::now() < deadline, "Maryport did not exit");
        thread::sleep(Duration::from_millis(10));
    };
    let stderr = std::io::read_to_string(child.0.stderr.take().unwrap()).unwrap();
    assert_eq!(status.code(), Some(1));
    assert!(stderr.contains(expected), "{stderr}");
}

fn assert_recovery_refused(path: &Path, expected: &str) {
    let original = std::fs::read(path).unwrap();
    let mut child = Process(
        Server::program(RECOVERY_OPTIONS, Some(path), "120")
            .stderr(Stdio::piped())
            .spawn()
            .expect("attempt recovery"),
    );
    expect_failure(&mut child, expected);
    let stdout = std::io::read_to_string(child.0.stdout.take().unwrap()).unwrap();
    assert!(stdout.is_empty(), "{stdout}");
    assert_eq!(std::fs::read(path).unwrap(), original);
}

#[test]
fn first_publication_preserves_evidence_restored_while_the_cab_was_ready() {
    let checkpoint = TestCheckpoint::new();
    let path = checkpoint.path();
    let mut command = Server::program(RECOVERY_OPTIONS, None, "60000");
    command.arg("--new-checkpoint").arg(&path);
    let mut server = Server::launch(command.stderr(Stdio::piped()));
    let ready = server.state();
    let original = b"operator restored this file while the cab was idle";
    std::fs::write(&path, original).unwrap();
    let start = json!({"action": "start", "client": CAB, "run_id": ready.run_id});
    let reply = server.exchange("/api/cab", Some(start));
    assert!(reply.is_empty(), "conflicting save acknowledged");
    expect_failure(&mut server.process, "cannot commit Maryport checkpoint");
    assert_eq!(std::fs::read(&path).unwrap(), original);
}

#[test]
#[cfg(unix)]
fn a_failed_private_record_rename_preserves_the_last_committed_journal() {
    use std::fs;

    let checkpoint = TestCheckpoint::new();
    let path = checkpoint.path();
    let state = checkpoint.0.join("state");
    let mut command = Server::program(RECOVERY_OPTIONS, None, "60000");
    command.env("XDG_STATE_HOME", &state);
    command.arg("--new-checkpoint").arg(&path);
    let mut server = Server::launch(command.stderr(Stdio::piped()));
    let ready = server.state();
    let start = recovery_command(&server, &ready, "start", json!({}));
    assert_eq!(start.outcome, Outcome::Applied);
    let committed = fs::read(&path).unwrap();
    let record = private_record(&state, &path);
    let original = state.join("original");
    fs::rename(&record, &original).unwrap();
    fs::create_dir(&record).unwrap();
    let fault = json!({
        "action": "inject_session_fault", "fault": "detector",
        "run_id": ready.run_id, "client": CAB
    });
    let reply = server.exchange("/api/cab", Some(fault));
    assert!(reply.is_empty());
    expect_failure(&mut server.process, "cannot commit Maryport checkpoint");
    assert!(fs::read(&path).unwrap() == committed, "journal advanced");
    assert_eq!(fs::read(&original).unwrap(), committed);
    fs::remove_dir(&record).unwrap();
    fs::rename(original, record).unwrap();
    let mut recover = Server::program(RECOVERY_OPTIONS, Some(&path), "120");
    let held = Server::launch(recover.env("XDG_STATE_HOME", state)).state();
    assert_eq!(held.state.railway.locks, start.snapshot.state.railway.locks);
    assert_recovery_proof(&held, false);
}

#[test]
fn failed_checkpoint_commit_withholds_the_reply_and_preserves_the_last_grant() {
    let checkpoint = TestCheckpoint::new();
    let directory = checkpoint.0.join("active");
    let offline = checkpoint.0.join("offline");
    std::fs::create_dir(&directory).unwrap();
    let path = directory.join("session.json");
    // Keep the clock between ticks so the command itself must commit the next revision.
    let mut command = Server::program(RECOVERY_OPTIONS, None, "60000");
    command.arg("--new-checkpoint").arg(&path);
    let mut server = Server::launch(command.stderr(Stdio::piped()));
    let ready = server.state();
    let start = recovery_command(&server, &ready, "start", json!({}));
    assert_eq!(start.outcome, Outcome::Applied);
    let railway = &start.snapshot.state.railway;
    assert!(!railway.locks.is_empty());
    let committed = std::fs::read(&path).unwrap();

    // Take away the journal directory, even on runners that can bypass write permissions.
    std::fs::rename(&directory, &offline).unwrap();
    let fault = json!({
        "action": "inject_session_fault", "fault": "detector",
        "run_id": ready.run_id, "client": CAB
    });
    let reply = server.exchange("/api/cab", Some(fault));
    assert!(reply.is_empty(), "uncommitted command received a reply");
    expect_failure(&mut server.process, "cannot commit Maryport checkpoint");
    std::fs::rename(&offline, &directory).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), committed);

    let restarted = Server::recovery(&path);
    let held = restarted.state();
    assert_ne!(held.run_id, ready.run_id);
    assert_eq!(held.session_recovery["hold"]["reason"], "restart");
    assert_eq!(held.state.railway.locks, railway.locks);
    assert_eq!(held.state.railway.occupancy, railway.occupancy);
}

fn recovery_command(server: &Server, snapshot: &Snapshot, action: &str, fields: Value) -> CabReply {
    let mut command = json!({"action": action, "run_id": snapshot.run_id, "client": CAB});
    command
        .as_object_mut()
        .unwrap()
        .extend(fields.as_object().unwrap().clone());
    server.command(command)
}

fn wait_for_recovery_standstill(server: &Server, held: &Snapshot) -> Snapshot {
    let started = held.session_recovery["hold"]["started_tick"]
        .as_u64()
        .unwrap();
    server.wait_for(|snapshot| {
        let state = &snapshot.state;
        state.railway.tick > started
            && state
                .railway
                .locomotives
                .iter()
                .all(|train| train.speed_mm_per_tick == 0)
            && state
                .leases
                .values()
                .all(|lease| lease.requested_speed_mm_per_tick == 0)
    })
}

fn assert_recovery_proof(snapshot: &Snapshot, expected: bool) {
    let hold = &snapshot.session_recovery["hold"];
    for field in [
        "standstill_verified",
        "station_ready",
        "detectors_ready",
        "points_ready",
    ] {
        assert_eq!(hold[field], expected, "{field}");
    }
}

fn clear_session_hold(server: &Server, held: &Snapshot) -> Snapshot {
    let hold = &held.session_recovery["hold"];
    let id = hold["id"].as_u64().expect("numbered recovery hold");
    let floor = hold["feedback_floor"]
        .as_u64()
        .expect("recovery feedback floor");
    let acknowledge = |hold_id| {
        recovery_command(
            server,
            held,
            "acknowledge_session_recovery",
            json!({"hold_id": hold_id}),
        )
    };
    let sample = |sample_id| {
        recovery_command(
            server,
            held,
            "sample_session_recovery",
            json!({"hold_id": id, "sample_id": sample_id}),
        )
    };
    assert_ne!(acknowledge(id).outcome, Outcome::Applied);
    for rejected_id in [floor, floor + 2] {
        let refused = sample(rejected_id);
        assert_ne!(refused.outcome, Outcome::Applied);
        assert_eq!(
            refused.snapshot.session_recovery["hold"]["feedback_floor"],
            floor
        );
        assert_eq!(
            refused.snapshot.state.railway.locks,
            held.state.railway.locks
        );
    }
    let stopped = wait_for_recovery_standstill(server, held);
    assert_eq!(stopped.state.railway.locks, held.state.railway.locks);
    let proved = sample(floor + 1);
    assert_eq!(proved.outcome, Outcome::Applied);
    assert_recovery_proof(&proved.snapshot, true);
    assert_ne!(sample(floor + 1).outcome, Outcome::Applied);
    assert_ne!(acknowledge(id + 1).outcome, Outcome::Applied);
    let resumed = acknowledge(id);
    assert_eq!(resumed.outcome, Outcome::Applied);
    assert!(resumed.snapshot.session_recovery["hold"].is_null());
    assert_ne!(acknowledge(id).outcome, Outcome::Applied);
    resumed.snapshot
}

fn start_xo3_outage(path: &Path, tick_ms: &str) -> (Server, Snapshot) {
    let server = Server::create(XO3_OPTIONS, path, tick_ms);
    let held = hold_xo3(&server);
    (server, held)
}

fn hold_xo3(server: &Server) -> Snapshot {
    let ready = server.state();
    let started = recovery_command(server, &ready, "start_xo3_drill", json!({}));
    assert_eq!(started.outcome, Outcome::Applied);
    let held = server.wait_for(|snapshot| {
        let nodes = snapshot.state.xo3.as_ref().unwrap();
        nodes.phase == Xo3Phase::Held && nodes.standstill_verified && !nodes.yard.online
    });
    assert_eq!(
        resources(&held.state, SHUNTER),
        BTreeSet::from([
            "block:up-east",
            "block:xo3-lead",
            "block:goods-siding",
            "point:xo3-main",
            "point:xo3-yard",
        ])
    );
    held
}

#[test]
fn xo3_process_restart_keeps_the_yard_offline_and_rejects_the_previous_cab() {
    let checkpoint = TestCheckpoint::new();
    let path = checkpoint.path();
    let (server, before) = start_xo3_outage(&path, "120");
    drop(server);

    let restarted = Server::spawn(XO3_OPTIONS, Some(&path));
    let held = restarted.state();
    assert!(held.run_id > before.run_id);
    assert_eq!(held.session_recovery["hold"]["reason"], "restart");
    assert!(held.state.recovery_required);
    assert_eq!(held.state.railway.locks, before.state.railway.locks);
    let stopped = wait_for_recovery_standstill(&restarted, &held);
    let nodes = stopped.state.xo3.as_ref().unwrap();
    assert_eq!(nodes.phase, Xo3Phase::Held);
    assert!(nodes.standstill_verified && nodes.main.online && !nodes.yard.online);
    assert_eq!(nodes.yard.sample_tick, None);
    assert_eq!(stopped.state.railway.locks, before.state.railway.locks);

    // A valid request in the previous run must not restore this yard link.
    let stale = json!({"action":"restore_xo3_feedback", "client":CAB, "run_id":before.run_id});
    let bytes = std::fs::read(&path).unwrap();
    restarted.request_with_status("/api/cab", Some(stale), 409);
    assert_eq!(restarted.state().state, stopped.state);
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
}

fn prove_xo3(server: &Server, stopped: &Snapshot) -> Snapshot {
    let restored = recovery_command(server, stopped, "restore_xo3_feedback", json!({}));
    assert_eq!(restored.outcome, Outcome::Applied);
    let checking = restored.snapshot.state.xo3.unwrap();
    assert_eq!(checking.matching_ticks, 0);
    assert_eq!(checking.main.sample_tick, None);
    assert_eq!(checking.yard.sample_tick, None);
    let proved = server.wait_for(|snapshot| {
        snapshot.state.xo3.as_ref().unwrap().phase == Xo3Phase::AwaitingAcknowledgement
    });
    let pair = proved.state.xo3.as_ref().unwrap();
    let tick = proved.state.railway.tick;
    assert_eq!(tick, stopped.state.railway.tick + 4);
    assert_eq!(pair.matching_ticks, 4);
    assert_eq!(pair.main.sample_tick, Some(tick));
    assert_eq!(pair.yard.sample_tick, Some(tick));
    assert_eq!(proved.state.railway.locks, stopped.state.railway.locks);
    proved
}

fn arm_xo3(path: &Path, tick_ms: &str, action: &str) -> (Server, Snapshot) {
    let (server, held) = start_xo3_outage(path, tick_ms);
    let proved = prove_xo3(&server, &held);
    let epoch = proved.state.xo3.as_ref().unwrap().yard.epoch;
    let armed = recovery_command(
        &server,
        &proved,
        action,
        json!({"epoch": epoch, "sample_tick": proved.state.railway.tick}),
    );
    assert_eq!(armed.outcome, Outcome::Applied);
    (server, proved)
}

// Inspect every braking observation in the journal, independent of HTTP polling.
fn check_braking_restart(report: &HandoverReport, proved: &Snapshot) -> usize {
    let mut restarts = report
        .scenario
        .events
        .iter()
        .enumerate()
        .filter(|(_, event)| matches!(event, HandoverEvent::HoldSession { .. }));
    let (restart, _) = restarts.next().expect("controller restart");
    assert!(restarts.next().is_none());
    let steps = &report.steps;
    let moving = &steps[restart - 1].state;
    assert_eq!(moving.railway.tick, proved.state.railway.tick + 13);
    assert_eq!(train(moving, SHUNTER).position_mm, 2520);
    assert_eq!(train(moving, SHUNTER).speed_mm_per_tick, 100);
    assert_eq!(moving.leases[SHUNTER].requested_speed_mm_per_tick, 0);
    for (offset, position, speed) in [(0, 2520, 100), (1, 2540, 20), (2, 2540, 0)] {
        let tick = moving.railway.tick + offset;
        let step = steps[restart..]
            .iter()
            .find(|step| step.state.railway.tick == tick)
            .unwrap();
        let state = &step.state;
        let head = train(state, SHUNTER);
        assert_eq!(head.block, "up-east");
        assert_eq!(head.position_mm, position);
        assert_eq!(head.speed_mm_per_tick, speed);
        assert_eq!(state.leases[SHUNTER].requested_speed_mm_per_tick, 0);
        assert_eq!(state.railway.locks, proved.state.railway.locks);
        assert!(state.recovery_required);
        let nodes = state.xo3.as_ref().unwrap();
        assert_eq!(nodes.standstill_verified, speed == 0);
        assert!(!nodes.yard.online);
        assert_eq!(nodes.yard.sample_tick, None);
        let signal = state
            .route_signals
            .iter()
            .find(|signal| signal.id == "workington-shunt")
            .unwrap();
        assert_eq!(signal.aspect, SignalAspect::Red);
        assert!(signal.holds_movement);
    }
    restart
}

#[derive(Deserialize)]
struct SessionCheckpoint {
    run_id: u64,
    recording: OperatingSessionReport,
}

#[test]
fn xo3_cab_interrupts_once_on_the_first_braking_tick_and_expires_old_requests() {
    let checkpoint = TestCheckpoint::new();
    let path = checkpoint.path();
    let (server, proved) = arm_xo3(&path, "70", "acknowledge_xo3_with_restart");
    let held = server.wait_for(|snapshot| snapshot.run_id != proved.run_id);
    assert_eq!(held.run_id, proved.run_id + 1);
    assert_eq!(held.session_recovery["hold"]["reason"], "restart");
    let stopped = wait_for_recovery_standstill(&server, &held);
    let bytes = std::fs::read(&path).unwrap();
    let saved: SessionCheckpoint = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(saved.run_id, held.run_id);
    let report = saved.recording;
    check_braking_restart(&report.handover, &proved);
    assert_eq!(report.handover.steps.last().unwrap().state, stopped.state);

    let stale = json!({"action":"restore_xo3_feedback", "client":CAB, "run_id":proved.run_id});
    server.request_with_status("/api/cab", Some(stale), 409);
    assert_eq!(server.state().state, stopped.state);
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
}

#[test]
fn xo3_process_restart_during_braking_replays_the_stop_and_all_eight_moves() {
    let checkpoint = TestCheckpoint::new();
    let path = checkpoint.path();
    let (server, proved) = arm_xo3(&path, "500", "acknowledge_xo3_with_loss");
    // The public snapshot follows durable publication. Stop on that tick and
    // reopen the original slot rather than promoting a copied journal.
    let observed = server.wait_for(|s| train(&s.state, SHUNTER).position_mm >= 2520);
    drop(server);
    let moving = observed.state;
    assert_eq!(observed.run_id, proved.run_id);
    assert_eq!(train(&moving, SHUNTER).position_mm, 2520);
    assert_eq!(train(&moving, SHUNTER).speed_mm_per_tick, 100);

    let restarted = Server::spawn_at(XO3_OPTIONS, Some(&path), "50");
    let stopped = wait_for_recovery_standstill(&restarted, &restarted.state());
    assert!(stopped.run_id > proved.run_id);
    assert_eq!(stopped.session_recovery["hold"]["reason"], "restart");
    assert_eq!(stopped.state.railway.tick, moving.railway.tick + 2);
    assert_eq!(stopped.state.railway.locks, moving.railway.locks);
    let fresh = prove_xo3(&restarted, &stopped);
    assert_recovery_proof(&fresh, true);
    let current = fresh.state.xo3.as_ref().unwrap().yard.epoch;
    assert!(current > proved.state.xo3.as_ref().unwrap().yard.epoch);
    // Every field except the run ID is valid. A delayed request cannot
    // acknowledge even a fully proved recovery on the new controller.
    let mut ack = json!({
        "action": "acknowledge_xo3", "client": CAB, "run_id": proved.run_id,
        "epoch": current, "sample_tick": fresh.state.railway.tick
    });
    restarted.request_with_status("/api/cab", Some(ack.clone()), 409);
    assert_eq!(restarted.state().state, fresh.state);
    ack["run_id"] = json!(fresh.run_id);
    assert_eq!(restarted.command(ack).outcome, Outcome::Applied);
    let completed = restarted.wait_for(|snapshot| snapshot.status == "complete");
    assert_eq!(completed.operating_session.movements.len(), 8);
    for row in &completed.operating_session.movements {
        assert_eq!(row.status, MovementStatus::Completed);
    }
    let bytes = restarted.request("/api/replay", None);
    let replayed = replay(&bytes);
    assert!(replayed.status.success());
    assert_eq!(replayed.stdout, bytes);

    let mut report: OperatingSessionReport = serde_json::from_slice(&bytes).unwrap();
    let restart = check_braking_restart(&report.handover, &proved);
    assert_eq!(report.handover.steps[restart - 1].state, moving);
    let locks = &mut report.handover.steps[restart].state.railway.locks;
    locks.remove("point:xo3-yard").unwrap();
    let rejected = replay(&serde_json::to_vec(&report).unwrap());
    assert!(!rejected.status.success());
    assert!(rejected.stdout.is_empty());
}

#[test]
fn xo3_cab_restart_rejects_missing_stale_and_damaged_journals_before_handoff() {
    let checkpoint = TestCheckpoint::new();
    let path = checkpoint.path();
    let state = checkpoint.0.join("state");
    let mut command = Server::program(XO3_OPTIONS, None, "120");
    command.env("XDG_STATE_HOME", &state);
    let server = Server::launch(command.arg("--new-checkpoint").arg(&path));
    let held = hold_xo3(&server);
    let earlier = std::fs::read(&path).unwrap();
    // Preserve a valid earlier journal with the same run ID and locks.
    let stale = recovery_command(&server, &held, "test_stale_xo3_feedback", json!({}));
    assert_eq!(stale.outcome, Outcome::Unreconciled);
    let current = std::fs::read(&path).unwrap();
    assert_ne!(current, earlier);
    let request = json!({"action":"restart_xo3", "client":CAB, "run_id":held.run_id});
    let reject = || {
        server.request_with_status("/api/cab", Some(request.clone()), 409);
        let after = server.state();
        assert_eq!(after.run_id, held.run_id);
        assert_eq!(after.revision, stale.snapshot.revision);
        assert_eq!(after.state, stale.snapshot.state);
    };
    // Keep the journal identical to the live writer. Only the independent
    // record is missing or stale, so replay alone cannot detect the fault.
    let record = private_record(&state, &path);
    let backup = state.join("original");
    std::fs::rename(&record, &backup).unwrap();
    reject();
    assert!(!record.exists());
    std::fs::rename(backup, &record).unwrap();
    std::fs::write(&record, &earlier).unwrap();
    reject();
    assert_eq!(std::fs::read(&path).unwrap(), current);
    assert_eq!(std::fs::read(&record).unwrap(), earlier);
    std::fs::write(&record, &current).unwrap();
    std::fs::remove_file(&path).unwrap();
    reject();
    assert!(!path.exists());
    let mut edited: Value = serde_json::from_slice(&current).unwrap();
    edited["run_id"] = json!(held.run_id + 1);
    let wrong_run = serde_json::to_vec(&edited).unwrap();
    edited["run_id"] = json!(held.run_id);
    let steps = &mut edited["recording"]["handover"]["steps"];
    let last = steps.as_array_mut().unwrap().last_mut().unwrap();
    let locks = last["state"]["railway"]["locks"].as_object_mut().unwrap();
    locks.remove("point:xo3-yard").unwrap();
    let missing_lock = serde_json::to_vec(&edited).unwrap();
    for damaged in [earlier, wrong_run, missing_lock, current[..12].to_vec()] {
        std::fs::write(&path, &damaged).unwrap();
        reject();
        assert_eq!(std::fs::read(&path).unwrap(), damaged);
    }

    std::fs::write(&path, current).unwrap();
    let reply = server.command(request);
    assert_eq!(reply.outcome, Outcome::Applied);
    let fresh = reply.snapshot;
    assert!(fresh.run_id > held.run_id);
    assert_eq!(fresh.state.railway.locks, held.state.railway.locks);
    assert!(fresh.state.recovery_required);
    let saved: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(saved["run_id"], fresh.run_id);
}

#[test]
fn cold_restart_rejects_a_valid_journal_from_before_the_wagon_was_parked() {
    let checkpoint = TestCheckpoint::new();
    let path = checkpoint.path();
    let server = Server::create(RECOVERY_OPTIONS, &path, "120");
    let start = recovery_command(&server, &server.state(), "start", json!({}));
    assert_eq!(start.outcome, Outcome::Applied);
    let earlier = std::fs::read(&path).unwrap();
    let parked = server.wait_for(|s| {
        s.state.railway.occupancy[SIDING].as_deref() == Some("wagon")
            && train(&s.state, PASSENGER).speed_mm_per_tick > 0
    });
    let fault = recovery_command(
        &server,
        &parked,
        "inject_session_fault",
        json!({"fault": "detector"}),
    );
    assert_eq!(fault.outcome, Outcome::Applied);
    let stopped = wait_for_recovery_standstill(&server, &fault.snapshot);
    let ledger = stopped.state.railway;
    assert_eq!(ledger.occupancy[SIDING].as_deref(), Some("wagon"));
    drop(server);

    let latest = std::fs::read(&path).unwrap();
    assert_ne!(earlier, latest);
    std::fs::write(&path, earlier).unwrap();
    assert_recovery_refused(&path, "does not match the latest committed state");

    std::fs::write(&path, latest).unwrap();
    let restarted = Server::recovery(&path);
    let restored = restarted.state();
    assert_eq!(restored.session_recovery["hold"]["reason"], "restart");
    assert_recovery_proof(&restored, false);
    assert_eq!(restored.state.railway.locks, ledger.locks);
    assert_eq!(restored.state.railway.occupancy, ledger.occupancy);
    assert_eq!(restored.state.railway.wagon, ledger.wagon);

    clear_session_hold(&restarted, &restored);
    restarted.wait_for(|s| s.status == "complete");
    let bytes = restarted.request("/api/replay", None);
    let replayed = replay(&bytes);
    assert!(replayed.status.success());
    assert_eq!(replayed.stdout, bytes);
    let report: OperatingSessionReport = serde_json::from_slice(&replayed.stdout).unwrap();
    let restart = event_index(&report.handover, |event| {
        matches!(
            event,
            HandoverEvent::HoldSession {
                reason: model_railway_control::handover::SessionRecoveryReason::Restart
            }
        )
    });
    assert_eq!(report.handover.steps[restart - 1].state.railway, ledger);
}

#[test]
#[cfg(unix)]
fn recovery_requires_an_independent_private_record() {
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};

    let checkpoint = TestCheckpoint::new();
    let path = checkpoint.path();
    let server = Server::create(RECOVERY_OPTIONS, &path, "60000");
    let start = recovery_command(&server, &server.state(), "start", json!({}));
    assert_eq!(start.outcome, Outcome::Applied);
    drop(server);
    let journal = fs::read(&path).unwrap();

    // Simulate a misconfigured state store without changing the real record.
    let state = checkpoint.0.join("state");
    let root = state.join("model-railway-control/maryport");
    let record = private_record(&state, &path);
    fs::create_dir_all(record.parent().unwrap()).unwrap();
    let refuse = || {
        let mut command = Server::program(RECOVERY_OPTIONS, Some(&path), "120");
        command.env("XDG_STATE_HOME", &state).stderr(Stdio::piped());
        let mut child = Process(command.spawn().unwrap());
        expect_failure(&mut child, "cannot verify the latest committed");
        assert_eq!(fs::read(&path).unwrap(), journal);
    };

    symlink(&path, &record).unwrap();
    refuse();
    fs::remove_file(&record).unwrap();
    fs::hard_link(&path, &record).unwrap();
    refuse();
    fs::remove_file(&record).unwrap();
    fs::write(&record, &journal).unwrap();
    fs::set_permissions(&record, fs::Permissions::from_mode(0o644)).unwrap();
    refuse();
    fs::set_permissions(&record, fs::Permissions::from_mode(0o600)).unwrap();
    fs::hard_link(&record, state.join("alias")).unwrap();
    refuse();

    fs::remove_file(&record).unwrap();
    let parent = record.parent().unwrap();
    fs::remove_dir(parent).unwrap();
    symlink(path.parent().unwrap(), parent).unwrap();
    refuse();

    let mut nested = Server::program(RECOVERY_OPTIONS, None, "120");
    nested
        .env("XDG_STATE_HOME", &state)
        .arg("--new-checkpoint")
        .arg(root.join("journal.json"))
        .stderr(Stdio::piped());
    let mut child = Process(nested.spawn().unwrap());
    expect_failure(&mut child, "checkpoint inside private state directory");
}

#[test]
fn signalled_timetable_recovers_parked_wagon_and_authority_after_a_real_restart() {
    let checkpoint = TestCheckpoint::new();
    let path = checkpoint.path();
    let server = Server::create(RECOVERY_OPTIONS, &path, "120");
    let ready = server.state();
    assert_eq!(
        recovery_command(&server, &ready, "start", json!({})).outcome,
        Outcome::Applied
    );
    let underway = server.wait_for(|snapshot| {
        snapshot.state.railway.occupancy[SIDING].as_deref() == Some("wagon")
            && train(&snapshot.state, PASSENGER).speed_mm_per_tick > 0
    });
    drop(server);
    let moving = std::fs::read(&path).expect("durable session checkpoint");
    let persisted: Value = serde_json::from_slice(&moving).unwrap();
    assert_eq!(persisted["version"], 2);
    let recording: OperatingSessionReport =
        serde_json::from_value(persisted["recording"].clone()).unwrap();
    let saved = &recording
        .handover
        .steps
        .last()
        .expect("moving checkpoint")
        .state;
    assert!(!saved.railway.locks.is_empty());
    assert_eq!(saved.railway.occupancy[SIDING].as_deref(), Some("wagon"));

    let restarted = Server::recovery(&path);
    let held = restarted.state();
    assert_ne!(held.run_id, underway.run_id);
    assert_eq!(held.session_recovery["hold"]["reason"], "restart");
    assert_eq!(held.state.railway.locks, saved.railway.locks);
    assert_eq!(held.state.railway.wagon, saved.railway.wagon);
    assert_eq!(held.state.railway.occupancy, saved.railway.occupancy);
    for (restored, prior) in held
        .operating_session
        .movements
        .iter()
        .zip(&recording.operating_session.movements)
    {
        assert_eq!(restored.id, prior.id);
        assert_eq!(restored.status, prior.status);
        assert_eq!(restored.departed_tick, prior.departed_tick);
        assert_eq!(restored.arrived_tick, prior.arrived_tick);
    }
    for train_before in &saved.railway.locomotives {
        let stopped = train(&held.state, &train_before.id);
        assert_eq!(stopped.speed_mm_per_tick, 0);
        assert_eq!(stopped.position_mm, train_before.position_mm);
        assert_eq!(stopped.block, train_before.block);
        assert_eq!(stopped.active_route, train_before.active_route);
    }
    let stopped = wait_for_recovery_standstill(&restarted, &held);
    let proved_before_crash = recovery_command(
        &restarted,
        &stopped,
        "sample_session_recovery",
        json!({
            "hold_id": held.session_recovery["hold"]["id"], "sample_id": 1
        }),
    );
    assert_eq!(proved_before_crash.outcome, Outcome::Applied);
    assert_recovery_proof(&proved_before_crash.snapshot, true);
    let old_id = held.session_recovery["hold"]["id"].clone();
    assert_recovery_refused(&path, "cannot open Maryport checkpoint");
    drop(restarted);

    // Neither a complete older write nor a partial write supersedes the committed poll.
    std::fs::write(path.with_extension("json.tmp-999-1"), &moving).unwrap();
    std::fs::write(path.with_extension("json.tmp-999-2"), &moving[..16]).unwrap();
    let restarted = Server::recovery(&path);
    let held_again = restarted.state();
    assert!(held_again.run_id > held.run_id);
    assert_eq!(held_again.session_recovery["hold"]["reason"], "restart");
    assert_ne!(held_again.session_recovery["hold"]["id"], old_id);
    assert_eq!(held_again.session_recovery["hold"]["feedback_floor"], 1);
    assert_recovery_proof(&held_again, false);
    assert_eq!(held_again.state.railway.locks, saved.railway.locks);
    assert_eq!(held_again.state.railway.wagon, saved.railway.wagon);
    assert_eq!(held_again.state.railway.occupancy, saved.railway.occupancy);

    // Only the run ID is stale. The poll would otherwise prove this new hold.
    let stopped = wait_for_recovery_standstill(&restarted, &held_again);
    let committed = std::fs::read(&path).unwrap();
    let stale_poll = json!({
        "action": "sample_session_recovery", "client": CAB, "run_id": held.run_id,
        "hold_id": held_again.session_recovery["hold"]["id"], "sample_id": 2
    });
    let refused = restarted.request_with_status("/api/cab", Some(stale_poll), 409);
    let refusal: Value = serde_json::from_slice(&refused).unwrap();
    assert_eq!(refusal["snapshot"]["run_id"], held_again.run_id);
    assert_eq!(restarted.state().state, stopped.state);
    assert_eq!(std::fs::read(&path).unwrap(), committed);
    let stale_ack = recovery_command(
        &restarted,
        &held_again,
        "acknowledge_session_recovery",
        json!({"hold_id": old_id}),
    );
    assert_eq!(stale_ack.outcome, Outcome::NoAuthority);
    let resumed = clear_session_hold(&restarted, &held_again);
    for fault in ["detector", "point", "command_station"] {
        let faulted = recovery_command(
            &restarted,
            &resumed,
            "inject_session_fault",
            json!({"fault": fault}),
        );
        assert_eq!(faulted.outcome, Outcome::Applied);
        assert!(!faulted.snapshot.session_recovery["hold"].is_null());
        assert_eq!(
            faulted.snapshot.state.railway.occupancy[SIDING].as_deref(),
            Some("wagon")
        );
        clear_session_hold(&restarted, &faulted.snapshot);
    }
    let completed = restarted.wait_for(|snapshot| snapshot.status == "complete");
    assert!(
        completed
            .operating_session
            .movements
            .iter()
            .all(|movement| movement.status == MovementStatus::Completed)
    );
    let recorded = restarted.request("/api/replay", None);
    let replayed = replay(&recorded);
    assert!(
        replayed.status.success(),
        "{}",
        String::from_utf8_lossy(&replayed.stderr)
    );
    assert_eq!(replayed.stdout, recorded);
    let mut forged: Value = serde_json::from_slice(&recorded).unwrap();
    forged["inputs"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|event| event["type"] == "sample_session_recovery")
        .unwrap()["sample_id"] = json!(0);
    assert!(
        !replay(&serde_json::to_vec(&forged).unwrap())
            .status
            .success()
    );
    drop(restarted);
    let reopened = Server::recovery(&path);
    assert_eq!(reopened.state().status, "complete");
    assert_eq!(reopened.request("/api/replay", None), recorded);
    drop(reopened);

    // A valid temporary file cannot rescue an unreadable committed session.
    std::fs::write(path.with_extension("json.tmp-999-3"), &moving).unwrap();
    std::fs::write(&path, &moving[..16]).unwrap();
    assert_recovery_refused(&path, "cannot read Maryport checkpoint");
}

fn train<'a>(state: &'a HandoverState, id: &str) -> &'a ShuntingObservation {
    state
        .railway
        .locomotives
        .iter()
        .find(|train| train.id == id)
        .expect("Maryport train exists")
}

fn resources<'a>(state: &'a HandoverState, id: &str) -> BTreeSet<&'a str> {
    state
        .railway
        .locks
        .iter()
        .filter(|(_, lock)| lock.locomotive == id)
        .map(|(resource, _)| resource.as_str())
        .collect()
}

fn moving_on_independent_routes(state: &HandoverState) -> bool {
    let shunter = train(state, SHUNTER);
    let passenger = train(state, PASSENGER);
    shunter.active_route.as_deref() == Some(TO_SIDING)
        && passenger.active_route.as_deref() == Some(PASSENGER_UP)
        && shunter.speed_mm_per_tick > 0
        && passenger.speed_mm_per_tick > 0
}

fn replay(recorded: &[u8]) -> Output {
    let mut process = Command::new(BINARY)
        .args(["replay", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start Maryport replay");
    process
        .stdin
        .take()
        .expect("open replay input")
        .write_all(recorded)
        .expect("send recording");
    process.wait_with_output().expect("collect replay output")
}

fn event_index(report: &HandoverReport, matches: impl Fn(&HandoverEvent) -> bool) -> usize {
    report
        .scenario
        .events
        .iter()
        .position(matches)
        .expect("operating event in recording")
}

fn assert_moving_handover(report: &HandoverReport) -> usize {
    let acquire = event_index(report, |event| {
        matches!(event, HandoverEvent::Acquire { locomotive, client }
        if locomotive == SHUNTER && client == CAB)
    });
    let release = event_index(report, |event| {
        matches!(event, HandoverEvent::Release { locomotive, client, .. }
        if locomotive == SHUNTER && client == CAB)
    });
    assert!(acquire < release);

    for (index, outcome) in [(acquire, Outcome::Acquired), (release, Outcome::Released)] {
        let before = &report.steps[index - 1].state;
        let handover = &report.steps[index];
        assert_eq!(handover.outcome, Some(outcome));
        assert!(train(before, SHUNTER).speed_mm_per_tick > 0);
        assert_eq!(handover.state.railway, before.railway);
        assert!(handover.commands.is_empty());
        assert!(handover.acknowledgements.is_empty());
    }

    for step in &report.steps[acquire..release] {
        assert_eq!(step.state.leases[SHUNTER].owner, Owner::Manual);
        let locks = resources(&step.state, SHUNTER);
        assert_eq!(
            locks,
            BTreeSet::from(["block:goods-siding", "block:headshunt", "point:xo3-yard"])
        );
        let passenger_locks = resources(&step.state, PASSENGER);
        assert!(!passenger_locks.is_empty());
        assert!(passenger_locks.is_disjoint(&locks));
    }
    assert_eq!(
        report.steps[release].state.leases[SHUNTER].owner,
        Owner::Automation
    );
    let passenger_before = train(&report.steps[acquire].state, PASSENGER);
    let passenger_after = train(&report.steps[release - 1].state, PASSENGER);
    assert_ne!(
        (&passenger_before.block, passenger_before.position_mm),
        (&passenger_after.block, passenger_after.position_mm),
        "passenger position advances while the cab has the shunter"
    );
    assert!(report.steps[acquire..release].iter().any(|step| {
        train(&step.state, SHUNTER).speed_mm_per_tick == 120
            && train(&step.state, PASSENGER).speed_mm_per_tick > 0
    }));
    acquire
}

fn assert_r12_operations(report: &HandoverReport) {
    let plan: ShuntingScenario =
        serde_json::from_str(include_str!("fixtures/b11.json")).expect("read accepted R12 plan");
    let layout = &report.scenario.handover;
    assert_eq!(layout.blocks, plan.shunting.blocks);
    assert_eq!(layout.points, plan.shunting.points);
    assert_eq!(layout.joins, plan.shunting.joins);
    for route in &plan.shunting.routes {
        assert!(layout.routes.contains(route), "missing route {}", route.id);
    }

    let conflict = report.steps.iter().position(|step| {
        step.route_decisions.iter().any(|decision| {
            decision.locomotive == PASSENGER && decision.result == ShuntingResult::RouteConflict
        })
    });
    let first_grant = report.steps.iter().position(|step| {
        step.route_decisions.iter().any(|decision| {
            decision.locomotive == PASSENGER && decision.result == ShuntingResult::Granted
        })
    });
    assert!(
        conflict.expect("simultaneous passenger request conflicts")
            < first_grant.expect("passenger departs after the conflict")
    );
    let granted_routes: Vec<_> = report
        .steps
        .iter()
        .flat_map(|step| &step.route_decisions)
        .filter(|decision| {
            decision.locomotive == PASSENGER && decision.result == ShuntingResult::Granted
        })
        .filter_map(|decision| decision.route.as_deref())
        .collect();
    assert_eq!(
        granted_routes,
        [PASSENGER_UP, PASSENGER_DOWN, PASSENGER_UP, PASSENGER_DOWN]
    );
    for block in ["up-ne-liftout", "down-ne-liftout", "xo1-lead", "xo2-lead"] {
        assert!(
            report
                .steps
                .iter()
                .any(|step| { step.state.railway.occupancy[block].as_deref() == Some(PASSENGER) }),
            "passenger never occupies {block}"
        );
    }

    let set_out = event_index(report, |event| {
        matches!(event, HandoverEvent::UncoupleWagon { .. })
    });
    let pickup = event_index(report, |event| {
        matches!(event, HandoverEvent::ReserveWagonPickup { .. })
    });
    let couple = event_index(report, |event| {
        matches!(event, HandoverEvent::CoupleWagon { .. })
    });
    let withdraw = event_index(report, |event| {
        matches!(event, HandoverEvent::WithdrawWagonPickup { .. })
    });
    assert!(set_out < pickup && pickup < couple && couple < withdraw);

    let delivered = train(&report.steps[set_out - 1].state, SHUNTER);
    assert_eq!(delivered.block, SIDING);
    assert_eq!(delivered.speed_mm_per_tick, 0);
    assert_eq!(report.steps[set_out].outcome, Some(Outcome::Applied));
    assert!(
        report.steps[set_out..pickup].iter().any(|step| {
            let shunter = train(&step.state, SHUNTER);
            shunter.block == HEADSHUNT
                && shunter.active_route.is_none()
                && step.state.railway.occupancy[SIDING].as_deref() == Some("wagon")
        }),
        "wagon must keep the siding occupied after the shunter clears"
    );
    let parked = report.steps[set_out].state.railway.wagon.as_ref().unwrap();
    assert!(parked.attached_to.is_none());
    assert!(
        report.steps[set_out..couple]
            .iter()
            .all(|step| step.state.railway.wagon.as_ref() == Some(parked))
    );

    let contact = train(&report.steps[couple - 1].state, SHUNTER);
    assert_eq!(contact.block, SIDING);
    assert_eq!(contact.position_mm, 80);
    assert_eq!(contact.speed_mm_per_tick, 0);
    assert_eq!(report.steps[couple].outcome, Some(Outcome::Applied));

    let withdrawal = &report.steps[withdraw..];
    let cleared = withdrawal
        .iter()
        .position(|step| step.state.railway.occupancy[SIDING].is_none())
        .expect("collecting the wagon clears the siding");
    assert!(
        withdrawal[..cleared].iter().any(|step| {
            let shunter = train(&step.state, SHUNTER);
            shunter.block == HEADSHUNT && shunter.position_mm <= 260
        }),
        "the wagon tail must still foul the siding after the shunter head clears"
    );
    for step in &withdrawal[..cleared] {
        assert!(resources(&step.state, SHUNTER).contains("block:goods-siding"));
        assert!(resources(&step.state, SHUNTER).contains("point:xo3-yard"));
        assert_eq!(
            step.state.railway.occupancy[SIDING].as_deref(),
            Some(SHUNTER)
        );
    }
    assert!(train(&withdrawal[cleared].state, SHUNTER).position_mm > 260);

    let finish = &report.steps.last().expect("completed session").state;
    assert!(finish.railway.locks.is_empty());
    let shunter = train(finish, SHUNTER);
    assert_eq!(shunter.block, HEADSHUNT);
    assert_eq!(shunter.speed_mm_per_tick, 0);
    let passenger = train(finish, PASSENGER);
    assert_eq!(passenger.block, PLATFORM);
    assert_eq!(passenger.speed_mm_per_tick, 0);
    assert_eq!(finish.railway.occupancy[SIDING], None);
    assert_eq!(
        finish
            .railway
            .wagon
            .as_ref()
            .unwrap()
            .attached_to
            .as_deref(),
        Some(SHUNTER)
    );
}

fn assert_timetable_finished(timetable: &OperatingTimetableSnapshot) {
    assert_eq!(timetable.movements.len(), 9);
    for row in &timetable.movements {
        assert_eq!(
            row.status,
            MovementStatus::Completed,
            "{} did not complete",
            row.id
        );
        assert!(row.due_tick < row.due_arrival_tick);
        let departed = row.departed_tick.expect("actual departure tick");
        let arrived = row.arrived_tick.expect("actual arrival tick");
        assert!(row.due_tick <= departed && departed < arrived && arrived <= timetable.tick);
    }
    let passenger_up = movement(timetable, "passenger-up");
    assert_eq!(passenger_up.due_tick, 0);
    assert_eq!(passenger_up.wait_reason.as_deref(), Some("Route conflict"));
    assert!(passenger_up.departed_tick.unwrap() > passenger_up.due_tick);
    let initial_goods = movement(timetable, "goods-headshunt");
    assert_eq!(initial_goods.due_tick, 0);
    let passenger_down = movement(timetable, "passenger-down");
    let onward = movement(timetable, "passenger-onward-up");
    assert!(onward.departed_tick.unwrap() >= passenger_down.arrived_tick.unwrap() + 3);
    let onward_return = movement(timetable, "passenger-onward-down");
    assert!(onward_return.departed_tick.unwrap() >= onward.arrived_tick.unwrap());
    let goods_withdraw = movement(timetable, "goods-withdraw");
    let goods_pickup = movement(timetable, "goods-pickup");
    assert!(goods_pickup.departed_tick.unwrap() >= goods_withdraw.arrived_tick.unwrap() + 5);
    let goods_return = movement(timetable, "goods-return");
    assert!(goods_return.departed_tick.unwrap() >= goods_pickup.arrived_tick.unwrap());
}

fn next_observation(
    live: &mut MaryportLive<'_, '_>,
    clock: &mut Instant,
    accept: impl Fn(&LiveSnapshot) -> bool,
) -> LiveSnapshot {
    for _ in 0..250 {
        *clock += Duration::from_millis(100);
        live.tick(*clock);
        let snapshot = live.snapshot();
        if accept(&snapshot) {
            return snapshot;
        }
        assert_ne!(snapshot.status, LiveStatus::Complete);
    }
    panic!("Maryport did not reach the expected observation within 250 ticks");
}

fn run_with_fixed_ticks() -> OperatingSessionReport {
    let mut clock = Instant::now();
    let run_id = 48;
    with_maryport_live_pilot(
        run_id,
        None,
        Some(MaryportPilot::OperatingSession),
        |live| {
            let client = CAB.to_owned();
            assert_eq!(
                live.command(
                    CabRequest::Start {
                        run_id,
                        client: client.clone()
                    },
                    clock
                )?,
                Outcome::Applied
            );
            let running = next_observation(live, &mut clock, |snapshot| {
                moving_on_independent_routes(&snapshot.state)
            });
            assert_eq!(
                live.command(
                    CabRequest::Acquire {
                        run_id,
                        client: client.clone()
                    },
                    clock
                )?,
                Outcome::Acquired
            );
            let acquired = live.snapshot();
            assert_eq!(acquired.state.railway, running.state.railway);
            let epoch = acquired.state.leases[SHUNTER].epoch;
            assert_eq!(
                live.command(
                    CabRequest::Speed {
                        run_id,
                        client: client.clone(),
                        epoch,
                        speed_step: 63
                    },
                    clock
                )?,
                Outcome::Applied
            );
            next_observation(live, &mut clock, |snapshot| {
                train(&snapshot.state, SHUNTER).speed_mm_per_tick == 120
                    && train(&snapshot.state, PASSENGER) != train(&acquired.state, PASSENGER)
            });
            assert_eq!(
                live.command(
                    CabRequest::Release {
                        run_id,
                        client,
                        epoch
                    },
                    clock
                )?,
                Outcome::Released
            );
            let finish = next_observation(live, &mut clock, |snapshot| {
                snapshot.status == LiveStatus::Complete
            });
            let report = live
                .operating_session_report()
                .expect("record completed timetable");
            assert_eq!(report.handover.steps.last().unwrap().state, finish.state);
            assert_eq!(
                Some(&report.operating_session),
                finish.operating_session.as_ref()
            );
            Ok(report)
        },
    )
    .expect("run deterministic Maryport timetable")
}

#[test]
fn explicit_clock_repeats_the_full_operating_session() {
    let first = run_with_fixed_ticks();
    assert_moving_handover(&first.handover);
    assert_r12_operations(&first.handover);
    assert_timetable_finished(&first.operating_session);
    let platform_arrival = movement(&first.operating_session, "passenger-down")
        .arrived_tick
        .unwrap();
    let onward_departure = movement(&first.operating_session, "passenger-onward-up")
        .departed_tick
        .unwrap();
    for step in &first.handover.steps {
        if (platform_arrival..onward_departure).contains(&step.state.railway.tick) {
            let passenger = train(&step.state, PASSENGER);
            assert_eq!(passenger.block, PLATFORM);
            assert_eq!(passenger.speed_mm_per_tick, 0);
        }
    }
    assert_eq!(run_with_fixed_ticks(), first);
}

#[test]
fn live_timetable_refuses_unsupported_checkpoints() {
    let result = Command::new(BINARY)
        .args([
            "serve-maryport",
            "tools/tv-display/monitor.html",
            "127.0.0.1:0",
            "100",
            "--operating-session",
            "--checkpoint",
            "target/maryport-operating-session-checkpoint.json",
        ])
        .output()
        .expect("check unsupported live timetable launch");
    assert!(!result.status.success());
    assert!(result.stdout.is_empty());
    assert!(String::from_utf8_lossy(&result.stderr).contains("does not support checkpoints"));
}

#[test]
fn live_tv_and_browser_cab_share_the_timetable_and_replay() {
    let server = Server::start();
    let ready = server.state();
    assert_eq!(ready.status, "ready");
    assert!(
        ready
            .operating_session
            .movements
            .iter()
            .all(|row| row.status == MovementStatus::Scheduled)
    );
    let run_id = ready.run_id;
    let started = server.command(json!({"action": "start", "client": CAB, "run_id": run_id}));
    assert_eq!(started.outcome, Outcome::Applied);
    let waiting = server.wait_for(|snapshot| {
        movement(&snapshot.operating_session, "passenger-up").status == MovementStatus::Waiting
    });
    let passenger_waiting = movement(&waiting.operating_session, "passenger-up");
    assert_eq!(
        passenger_waiting.wait_reason.as_deref(),
        Some("Route conflict")
    );
    assert_eq!(passenger_waiting.departed_tick, None);
    assert_eq!(train(&waiting.state, PASSENGER).block, PLATFORM);
    assert_eq!(train(&waiting.state, PASSENGER).speed_mm_per_tick, 0);

    server.wait_for(|snapshot| moving_on_independent_routes(&snapshot.state));
    let acquire = server.command(json!({"action": "acquire", "client": CAB, "run_id": run_id}));
    assert_eq!(acquire.outcome, Outcome::Acquired);
    let lease = &acquire.snapshot.state.leases[SHUNTER];
    assert_eq!(lease.owner, Owner::Manual);
    assert_eq!(lease.client.as_deref(), Some(CAB));
    let epoch = lease.epoch;
    assert_eq!(server.state().state.leases[SHUNTER].client, None);

    let speed = server.command(json!({
        "action": "speed", "client": CAB, "run_id": run_id, "epoch": epoch, "speed_step": 63
    }));
    assert_eq!(speed.outcome, Outcome::Applied);
    server.wait_for(|snapshot| {
        snapshot.state.leases[SHUNTER].owner == Owner::Manual
            && train(&snapshot.state, SHUNTER).speed_mm_per_tick == 120
            && train(&snapshot.state, PASSENGER) != train(&acquire.snapshot.state, PASSENGER)
    });
    let release = server.command(json!({
        "action": "release", "client": CAB, "run_id": run_id, "epoch": epoch
    }));
    assert_eq!(release.outcome, Outcome::Released);
    let finish = server.wait_for(|snapshot| snapshot.status == "complete");
    assert_timetable_finished(&finish.operating_session);

    let recording = server.request("/api/replay", None);
    let mut document: Value = serde_json::from_slice(&recording).expect("read recording");
    let report: OperatingSessionReport =
        serde_json::from_slice(&recording).expect("read operating session recording");
    assert_eq!(report.handover.steps.last().unwrap().state, finish.state);
    assert_eq!(report.operating_session, finish.operating_session);
    let acquired_event = assert_moving_handover(&report.handover);
    for _ in 0..2 {
        let replayed = replay(&recording);
        assert!(
            replayed.status.success(),
            "{}",
            String::from_utf8_lossy(&replayed.stderr)
        );
        assert_eq!(replayed.stdout, recording);
    }

    let mut forged_schedule = document.clone();
    let rows = forged_schedule["operating_session"]["movements"]
        .as_array_mut()
        .unwrap();
    let passenger = rows
        .iter_mut()
        .find(|row| row["id"] == "passenger-up")
        .unwrap();
    passenger["departed_tick"] = json!(0);
    let missing_lock = document["handover"]["steps"][acquired_event]["state"]["railway"]["locks"]
        .as_object_mut()
        .unwrap()
        .remove("point:xo3-yard");
    assert!(missing_lock.is_some());
    for forged in [forged_schedule, document] {
        let refused = replay(&serde_json::to_vec(&forged).unwrap());
        assert!(
            !refused.status.success(),
            "forged timetable or route proof was accepted"
        );
        assert!(refused.stdout.is_empty());
        assert!(String::from_utf8_lossy(&refused.stderr).contains("diverges"));
    }
}

#[test]
fn accessory_cab_replays_the_r13_request_and_rejections_without_other_session_controls() {
    let server = Server::spawn(&["--accessory-node-drill"], None);
    let read = || server.request("/api/state", None);
    let initial: Value = serde_json::from_slice(&read()).unwrap();
    let run = &initial["run_id"];
    assert_eq!(initial["state"]["phase"], "idle");
    server.request_with_status("/", None, 303);
    server.request_with_status("/favicon.ico", None, 204);
    server.request_with_status("/api/operator", None, 404);
    for path in ["/cab", "/tv"] {
        let html = String::from_utf8(server.request(path, None)).unwrap();
        assert!(html.contains("Virtual accessory node"));
    }
    let cab = |revision: u64, action: &str, code: u16| {
        let body = json!({"run_id":run, "revision":revision, "action":action});
        server.request_with_status("/api/cab", Some(body), code);
    };
    let forged = json!({"run_id":run, "revision":0, "action":"reserve", "proof":"clear"});
    server.request_with_status("/api/cab", Some(forged), 400);
    cab(0, "tick", 400);
    cab(0, "reserve", 200);
    cab(0, "move", 409);
    cab(1, "wifi_loss", 200);
    cab(2, "conflict", 200);
    cab(3, "move", 200);
    cab(4, "reset", 409);
    let held: Value = serde_json::from_slice(&read()).unwrap();
    assert_eq!(held["state"]["request"]["route"], "up-to-siding");
    assert_eq!(held["state"]["phase"], "held");
    assert_eq!(held["state"]["locks"].as_object().unwrap().len(), 3);
    assert_eq!(held["state"]["position"], 0);
    let recorded = server.request("/api/replay", None);
    let replayed = replay(&recorded);
    assert!(replayed.status.success());
    assert_eq!(replayed.stdout, recorded);
    let mut altered: Value = serde_json::from_slice(&recorded).unwrap();
    altered["steps"][0]["state"]["request"]["route"] = json!("passenger-via-up");
    let tampered = serde_json::to_vec(&altered).unwrap();
    assert!(!replay(&tampered).status.success());
}

// Paired R13 runs. Hold the cab for six ticks on the first withdrawal only.
// Compare control transfer alone, a slower speed and restoring pace before release.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Driving {
    Automatic,
    TransferOnly,
    Step63,
    Step63Then84,
}

fn r13_session(driving: Driving) -> OperatingSessionReport {
    use model_railway_control::maryport_live::{LiveFeatures, with_maryport_plan};

    let run_id = 13;
    let pilot = Some(MaryportPilot::SignalledTimetable);
    let features = LiveFeatures::default();
    with_maryport_plan(run_id, None, pilot, features, true, |live| {
        let mut now = Instant::now();
        let client = CAB.to_owned();
        let start = CabRequest::Start {
            run_id,
            client: client.clone(),
        };
        assert_eq!(live.command(start, now)?, Outcome::Applied);
        let mut taken = false;
        let mut held = None;
        for _ in 0..300 {
            now += Duration::from_millis(550);
            live.tick(now);
            let snapshot = live.snapshot();
            let state = &snapshot.state;
            let shunter = train(state, SHUNTER);
            let passenger = train(state, PASSENGER);
            let tick = state.railway.tick;
            assert!(!state.recovery_required);
            assert_eq!(state.leases[PASSENGER].owner, Owner::Automation);
            if snapshot.status == LiveStatus::Complete {
                assert_eq!(taken, driving != Driving::Automatic);
                assert!(held.is_none());
                return Ok(live.operating_session_report().unwrap());
            }

            if driving != Driving::Automatic
                && !taken
                && shunter.active_route.as_deref() == Some("siding-to-headshunt")
                && passenger.active_route.as_deref() == Some(PASSENGER_UP)
                && shunter.speed_mm_per_tick > 0
                && passenger.speed_mm_per_tick > 0
            {
                let acquire = CabRequest::Acquire {
                    run_id,
                    client: client.clone(),
                };
                assert_eq!(live.command(acquire, now)?, Outcome::Acquired);
                let acquired = live.snapshot();
                assert_eq!(state.railway, acquired.state.railway);
                taken = true;
                held = Some((tick, acquired.state.leases[SHUNTER].epoch));
            }
            if let Some((begin, epoch)) = held {
                let elapsed = tick - begin;
                let step = match (elapsed, driving) {
                    (0, Driving::Step63 | Driving::Step63Then84) => Some(63),
                    (5, Driving::Step63Then84) => Some(84),
                    _ => None,
                };
                if let Some(speed_step) = step {
                    let speed = CabRequest::Speed {
                        run_id,
                        client: client.clone(),
                        epoch,
                        speed_step,
                    };
                    assert_eq!(live.command(speed, now)?, Outcome::Applied);
                }
                if elapsed == 6 {
                    let release = CabRequest::Release {
                        run_id,
                        client: client.clone(),
                        epoch,
                    };
                    assert!(shunter.speed_mm_per_tick > 0);
                    assert_eq!(live.command(release, now)?, Outcome::Released);
                    assert_eq!(live.snapshot().state.railway, state.railway);
                    held = None;
                }
            }
        }
        panic!("R13 timetable failed to finish within 300 ticks");
    })
    .unwrap()
}

#[test]
fn paired_r13_automatic_and_moving_cab_sessions() {
    use model_railway_control::maryport_live::replay_operating_session;

    let mut automatic = None;
    for (name, driving) in [
        ("automatic", Driving::Automatic),
        ("transfer", Driving::TransferOnly),
        ("manual", Driving::Step63),
        ("restored", Driving::Step63Then84),
    ] {
        let report = r13_session(driving);
        assert!(report.maryport_r13 && !report.engine_driver_demo);
        let timetable = &report.operating_session;
        assert_eq!(timetable.movements.len(), 8);
        for row in &timetable.movements {
            assert_eq!(row.status, MovementStatus::Completed);
            assert!(row.departed_tick.unwrap() < row.arrived_tick.unwrap());
        }
        let end = &report.handover.steps.last().unwrap().state;
        assert!(end.railway.locks.is_empty());
        assert_eq!(train(end, PASSENGER).block, PLATFORM);
        assert_eq!(train(end, SHUNTER).block, HEADSHUNT);
        match driving {
            Driving::Automatic => automatic = Some(timetable.clone()),
            Driving::TransferOnly => assert_eq!(automatic.as_ref(), Some(timetable)),
            Driving::Step63 | Driving::Step63Then84 => {
                assert_moving_handover(&report.handover);
            }
        }

        assert_eq!(report, r13_session(driving));
        let mut bytes = serde_json::to_vec_pretty(&report).unwrap();
        bytes.push(b'\n');
        let replayed = replay(&bytes);
        assert!(replayed.status.success());
        assert!(replayed.stdout == bytes);
        let directory = Path::new("target/evidence");
        if directory.is_dir() {
            std::fs::write(directory.join(format!("r13-{name}.json")), bytes).unwrap();
        }
        let mut forged = report;
        forged.operating_session.movements[0].arrived_tick = Some(1);
        assert!(replay_operating_session(&forged).is_err());
    }
}
