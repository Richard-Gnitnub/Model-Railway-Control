use std::collections::BTreeMap;
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use model_railway_control::{
    handover::{
        DetectorHold, DetectorStatus, EmergencyStopState, HandoverEvent, HandoverReport,
        HandoverState, Outcome, Owner, PointProofStatus, SidingDetectorOccupancy, SignalAspect,
    },
    maryport_live::OperatingSessionReport,
    passing_loop::{PointPosition, RouteLock},
    shunting::{ShuntingCommand, ShuntingObservation, ShuntingResult},
    timetable::MovementStatus,
};
use serde::Deserialize;
use serde_json::{Value, json};

#[path = "support/audit.rs"]
mod audit_test;

const BINARY: &str = env!("CARGO_BIN_EXE_model-railway-control");
const TIMEOUT: Duration = Duration::from_secs(3);
const PASSENGER: &str = "passenger";
const SHUNTER: &str = "shunter";
const LIFT_OUT: &str = "up-ne-liftout";

struct ServerProcess(Child);

impl Drop for ServerProcess {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct ScratchDirectory(PathBuf);

impl ScratchDirectory {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let directory = std::env::temp_dir().join(format!(
            "mrc-drill-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&directory).expect("create drill test directory");
        Self(directory)
    }
}

impl Drop for ScratchDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn server_command(checkpoint: Option<&Path>) -> Command {
    server_command_at(checkpoint, "90")
}

fn server_command_at(checkpoint: Option<&Path>, tick_ms: &str) -> Command {
    let display = Path::new(env!("CARGO_MANIFEST_DIR")).join("tools/tv-display/monitor.html");
    let mut command = Command::new(BINARY);
    command
        .arg("serve-maryport")
        .arg(display)
        .args(["127.0.0.1:0", tick_ms, "127.0.0.1:0"])
        .stdout(Stdio::piped());
    if let Some(path) = checkpoint {
        command.arg("--checkpoint").arg(path);
    }
    command
}

struct Server {
    _process: ServerProcess,
    http: SocketAddr,
    withrottle: SocketAddr,
}

#[derive(Debug, Deserialize)]
struct Snapshot {
    run_id: u64,
    status: String,
    state: HandoverState,
    #[serde(default)]
    maryport_r13: bool,
    pickup_call: Option<Value>,
    separation_call: Option<Value>,
    #[serde(default)]
    siding_feedback_ready: bool,
}

#[derive(Deserialize)]
struct CabReply {
    outcome: Outcome,
    snapshot: Snapshot,
}

impl Server {
    fn spawn() -> Self {
        Self::spawn_with_checkpoint(None)
    }

    fn spawn_with_checkpoint(checkpoint: Option<&Path>) -> Self {
        Self::start(server_command(checkpoint))
    }

    fn start(mut command: Command) -> Self {
        let mut process = ServerProcess(command.spawn().expect("start Maryport with WiThrottle"));
        let stdout = process.0.stdout.take().expect("read startup messages");
        let (send, receive) = mpsc::channel();
        thread::spawn(move || {
            let mut stdout = BufReader::new(stdout);
            let mut startup = String::new();
            let result = stdout
                .read_line(&mut startup)
                .and_then(|_| stdout.read_line(&mut startup))
                .map(|_| startup);
            let _ = send.send(result);
            let _ = io::copy(&mut stdout, &mut io::sink());
        });
        let startup = receive
            .recv_timeout(TIMEOUT)
            .expect("Maryport announces both listeners")
            .expect("read startup messages");
        let parse_address = |prefix| {
            startup
                .lines()
                .find_map(|line| line.strip_prefix(prefix))
                .unwrap_or_else(|| panic!("expected {prefix:?} in {startup:?}"))
                .parse::<SocketAddr>()
                .expect("parse loopback listener address")
        };
        Self {
            _process: process,
            http: parse_address("Live Maryport at http://"),
            withrottle: parse_address("WiThrottle listening on "),
        }
    }

    fn request(&self, path: &str, command: Option<&str>) -> Vec<u8> {
        self.request_with_status(path, command, 200)
    }

    fn request_with_status(&self, path: &str, command: Option<&str>, status: u16) -> Vec<u8> {
        let mut stream = connect(self.http);
        if let Some(body) = command {
            write!(
                stream,
                "POST {path} HTTP/1.1\r\nHost: {}\r\nOrigin: http://{}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                self.http,
                self.http,
                body.len()
            )
            .expect("send cab command");
        } else {
            write!(stream, "GET {path} HTTP/1.1\r\nHost: {}\r\n\r\n", self.http)
                .expect("send HTTP request");
        }
        let mut response = Vec::new();
        stream.read_to_end(&mut response).expect("read HTTP reply");
        assert!(
            response.starts_with(format!("HTTP/1.1 {status} ").as_bytes()),
            "{}",
            String::from_utf8_lossy(&response)
        );
        let boundary = response
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .expect("HTTP header boundary");
        response.split_off(boundary + 4)
    }

    fn state(&self) -> Snapshot {
        serde_json::from_slice(&self.request("/api/state", None)).expect("decode Maryport state")
    }

    fn command(&self, run_id: u64, action: &str) -> Outcome {
        self.cab_reply(json!({"action":action, "run_id":run_id, "client":"drill-desk"}))
            .outcome
    }

    fn cab_reply(&self, body: Value) -> CabReply {
        serde_json::from_slice(&self.request("/api/cab", Some(&body.to_string())))
            .expect("decode cab reply")
    }

    fn wait_for(&self, predicate: impl Fn(&Snapshot) -> bool) -> Snapshot {
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            let snapshot = self.state();
            if predicate(&snapshot) {
                return snapshot;
            }
            assert!(
                Instant::now() < deadline,
                "Maryport stalled at {snapshot:?}"
            );
            thread::sleep(Duration::from_millis(15));
        }
    }
}

struct Cab(BufReader<TcpStream>);

impl Cab {
    fn connect(address: SocketAddr) -> Self {
        Self(BufReader::new(connect(address)))
    }

    fn send(&mut self, lines: &str) {
        self.0
            .get_mut()
            .write_all(lines.as_bytes())
            .expect("send WiThrottle frames");
    }

    fn expect(&mut self, expected: &str) {
        self.read_until(|line| line == expected, expected);
    }

    fn read_until(&mut self, matches: impl Fn(&str) -> bool, expected: &str) -> String {
        let mut received = Vec::new();
        for _ in 0..20 {
            let mut line = String::new();
            let count = self
                .0
                .read_line(&mut line)
                .unwrap_or_else(|error| panic!("wanted {expected:?}: {error}; got {received:?}"));
            assert_ne!(count, 0, "WiThrottle closed after {received:?}");
            if matches(line.trim_end()) {
                return line;
            }
            received.push(line);
        }
        panic!("wanted {expected:?}; got {received:?}");
    }
}

fn connect(address: SocketAddr) -> TcpStream {
    let stream = TcpStream::connect_timeout(&address, TIMEOUT).expect("connect to Maryport");
    stream
        .set_read_timeout(Some(TIMEOUT))
        .expect("read timeout");
    stream
        .set_write_timeout(Some(TIMEOUT))
        .expect("write timeout");
    stream
}

fn passenger(state: &HandoverState) -> &ShuntingObservation {
    state
        .railway
        .locomotives
        .iter()
        .find(|train| train.id == PASSENGER)
        .expect("passenger train")
}

fn shunter(state: &HandoverState) -> &ShuntingObservation {
    state
        .railway
        .locomotives
        .iter()
        .find(|train| train.id == SHUNTER)
        .expect("shunter")
}

fn passenger_locks(state: &HandoverState) -> BTreeMap<&str, &RouteLock> {
    state
        .railway
        .locks
        .iter()
        .filter(|(_, lock)| lock.locomotive == PASSENGER)
        .map(|(id, lock)| (id.as_str(), lock))
        .collect()
}

fn replay(recording: &[u8]) -> Output {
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
        .write_all(recording)
        .expect("submit recording");
    child.wait_with_output().expect("collect replay output")
}

fn assert_separation_call(snapshot: &Snapshot, report: &HandoverReport, split: usize) {
    // The stop command at the split is not proof of standstill. Find the first
    // later observation in the byte-verified replay, even if HTTP skipped it.
    let split_tick = report.steps[split].state.railway.tick;
    let stop = report.steps[split + 1..]
        .iter()
        .find(|step| {
            step.state.railway.tick > split_tick
                && shunter(&step.state).speed_mm_per_tick == 0
                && step.state.leases[SHUNTER].requested_speed_mm_per_tick == 0
        })
        .expect("observed stop after separation");
    assert!(stop.state.railway.train_separation.is_some());
    assert_eq!(shunter(&stop.state).block, "headshunt");
    assert!(snapshot.pickup_call.is_none());
    assert_eq!(
        snapshot.separation_call,
        Some(json!({
            "id": stop.sequence,
            "sequence": stop.sequence,
            "tick": stop.state.railway.tick,
            "kind": "train_separation",
            "locomotive": SHUNTER,
            "block": "headshunt"
        }))
    );
}

#[test]
fn maryport_separation_recovery_keeps_locks_until_the_recoupled_tail_clears() {
    const SIDING: &str = "goods-siding";
    const WITHDRAWAL: &str = "siding-to-headshunt";
    const CONTACT: &str = "confirm_separation_contact";
    const RECOUPLE: &str = "recouple_separated_wagon";
    const ACKNOWLEDGE: &str = "acknowledge_separation_recovery";

    let mut command = server_command(None);
    command.arg("--separation-recovery-drill");
    let server = Server::start(command);
    let run = server.state().run_id;
    assert_eq!(server.command(run, "start_drill"), Outcome::Applied);
    server.wait_for(|snapshot| snapshot.state.railway.wagon_pickup.is_some());
    let held = server.wait_for(|snapshot| snapshot.siding_feedback_ready);
    let recovery = held
        .state
        .separation_recovery
        .as_ref()
        .expect("separation recovery");
    assert!(recovery.standstill_verified);
    assert!(!recovery.fresh_occupied);
    assert!(!recovery.contact_confirmed);
    assert!(!recovery.recoupled);
    assert_eq!(
        held.state.railway.occupancy[SIDING].as_deref(),
        Some("wagon")
    );
    let shunter_locks = |state: &HandoverState| {
        state
            .railway
            .locks
            .iter()
            .filter(|(_, lock)| lock.locomotive == SHUNTER)
            .map(|(key, lock)| (key.clone(), lock.clone()))
            .collect::<BTreeMap<_, _>>()
    };
    let retained = shunter_locks(&held.state);
    for key in ["block:goods-siding", "block:headshunt", "point:xo3-yard"] {
        assert!(retained.contains_key(key));
    }
    server.wait_for(|snapshot| passenger(&snapshot.state).speed_mm_per_tick > 0);

    assert_eq!(server.command(run, ACKNOWLEDGE), Outcome::Unreconciled);
    assert_eq!(server.command(run, CONTACT), Outcome::Unreconciled);
    assert_eq!(server.command(run, RECOUPLE), Outcome::Unreconciled);
    assert_eq!(
        server.command(run, "restore_siding_feedback"),
        Outcome::Applied
    );
    let refreshed = server.state();
    assert_eq!(refreshed.separation_call, held.separation_call);
    let feedback = refreshed
        .state
        .siding_detector
        .as_ref()
        .expect("fresh siding observation");
    assert_eq!(feedback.reported, SidingDetectorOccupancy::Occupied);
    assert_eq!(feedback.sample_id, 2);
    assert!(
        refreshed
            .state
            .separation_recovery
            .as_ref()
            .unwrap()
            .fresh_occupied
    );
    assert_eq!(server.command(run, RECOUPLE), Outcome::Unreconciled);
    assert_eq!(server.command(run, CONTACT), Outcome::Applied);
    assert_eq!(server.command(run, ACKNOWLEDGE), Outcome::Unreconciled);
    assert_eq!(server.command(run, RECOUPLE), Outcome::Applied);
    let coupled = server.state();
    assert!(
        coupled
            .state
            .separation_recovery
            .as_ref()
            .unwrap()
            .recoupled
    );
    assert!(coupled.state.railway.train_separation.is_some());
    assert!(coupled.separation_call.is_none());
    assert!(coupled.pickup_call.is_none());
    assert_eq!(
        coupled
            .state
            .railway
            .wagon
            .as_ref()
            .unwrap()
            .attached_to
            .as_deref(),
        Some(SHUNTER)
    );
    assert_eq!(shunter(&coupled.state), shunter(&held.state));
    assert_eq!(shunter_locks(&coupled.state), retained);
    assert_eq!(
        coupled.state.leases[SHUNTER].speed_limit_mm_per_tick,
        Some(0)
    );
    assert_eq!(coupled.state.leases[SHUNTER].requested_speed_mm_per_tick, 0);

    let passenger_arrived = server.wait_for(|snapshot| {
        let passenger = passenger(&snapshot.state);
        !snapshot
            .state
            .railway
            .locks
            .values()
            .any(|lock| lock.locomotive == PASSENGER)
            && passenger.block == "down-platform"
            && passenger.speed_mm_per_tick == 0
    });
    assert_eq!(passenger_arrived.status, "running");
    assert_eq!(shunter(&passenger_arrived.state), shunter(&coupled.state));
    assert_eq!(shunter_locks(&passenger_arrived.state), retained);
    assert_eq!(server.command(run, ACKNOWLEDGE), Outcome::Applied);
    let finished = server.wait_for(|snapshot| snapshot.status == "complete");
    assert!(finished.separation_call.is_none());
    assert!(finished.pickup_call.is_none());
    assert_eq!(shunter(&finished.state).block, "headshunt");
    assert_eq!(passenger(&finished.state).block, "down-platform");
    assert!(finished.state.railway.locks.is_empty());
    assert!(finished.state.railway.occupancy[SIDING].is_none());

    let recording = server.request("/api/replay", None);
    let mut report: HandoverReport = serde_json::from_slice(&recording).expect("decode recording");
    let applied = |predicate: fn(&HandoverEvent) -> bool| {
        report
            .scenario
            .events
            .iter()
            .zip(&report.steps)
            .position(|(event, step)| predicate(event) && step.outcome == Some(Outcome::Applied))
            .expect("expected successful recovery event")
    };
    let separated = applied(|event| matches!(event, HandoverEvent::TrainSeparated { .. }));
    let fresh = applied(|event| {
        matches!(
            event,
            HandoverEvent::SidingDetectorSample { sample_id: 2, .. }
        )
    });
    let contact = applied(|event| matches!(event, HandoverEvent::ConfirmSeparationContact { .. }));
    let recoupled = applied(|event| matches!(event, HandoverEvent::RecoupleSeparatedWagon { .. }));
    let acknowledged =
        applied(|event| matches!(event, HandoverEvent::AcknowledgeSeparationRecovery { .. }));
    assert!(
        separated < fresh && fresh < contact && contact < recoupled && recoupled < acknowledged
    );
    assert!(
        report.steps[separated..fresh]
            .iter()
            .any(|step| step.outcome == Some(Outcome::Unreconciled))
    );
    let release = &report.steps[acknowledged];
    assert!(
        release.commands.is_empty(),
        "acknowledgement never issues speed"
    );
    assert_eq!(shunter_locks(&release.state), retained);
    assert_eq!(
        shunter(&release.state).active_route.as_deref(),
        Some(WITHDRAWAL)
    );
    assert_eq!(shunter(&release.state).position_mm, 36);
    let clearance = report.steps[acknowledged..]
        .iter()
        .position(|step| step.state.railway.occupancy[SIDING].is_none())
        .expect("siding clears during withdrawal")
        + acknowledged;
    for step in &report.steps[separated..clearance] {
        assert_eq!(shunter_locks(&step.state), retained);
        assert!(step.state.railway.occupancy[SIDING].is_some());
    }
    assert_eq!(shunter_locks(&report.steps[clearance].state), retained);
    assert!(shunter(&report.steps[clearance].state).position_mm > 260);

    let replayed = replay(&recording);
    assert!(
        replayed.status.success(),
        "{}",
        String::from_utf8_lossy(&replayed.stderr)
    );
    assert_eq!(replayed.stdout, recording);
    assert_separation_call(&held, &report, separated);
    report.steps[recoupled]
        .state
        .separation_recovery
        .as_mut()
        .unwrap()
        .contact_confirmed = false;
    let forged = replay(&serde_json::to_vec(&report).expect("encode forged contact proof"));
    assert!(!forged.status.success());
    assert!(String::from_utf8_lossy(&forged.stderr).contains("replay mismatch"));
}

#[test]
fn maryport_train_separation_retains_the_route_and_rejects_stale_clear() {
    const SIDING: &str = "goods-siding";
    const ENTRY: &str = "shunt-to-siding";
    const WITHDRAWAL: &str = "siding-to-headshunt";

    let mut command = server_command(None);
    command.arg("--train-separation-drill");
    let server = Server::start(command);
    let run = server.state().run_id;
    assert_eq!(server.command(run, "start_drill"), Outcome::Applied);
    server.wait_for(|snapshot| {
        assert!(snapshot.pickup_call.is_none());
        snapshot.state.railway.wagon_pickup.is_some()
    });
    let separated = server.wait_for(|snapshot| {
        assert!(snapshot.pickup_call.is_none());
        let split = snapshot.state.railway.train_separation.is_some();
        if !split || shunter(&snapshot.state).speed_mm_per_tick != 0 {
            assert!(snapshot.separation_call.is_none());
        }
        split
    });
    assert_eq!(
        separated.state.railway.occupancy[SIDING].as_deref(),
        Some("wagon")
    );
    let stopped = server.wait_for(|snapshot| {
        assert!(snapshot.pickup_call.is_none());
        shunter(&snapshot.state).speed_mm_per_tick == 0
    });
    let finished = server.wait_for(|snapshot| {
        assert!(snapshot.pickup_call.is_none());
        assert_eq!(snapshot.separation_call, stopped.separation_call);
        snapshot.status == "complete"
    });

    let recording = server.request("/api/replay", None);
    let mut report: HandoverReport = serde_json::from_slice(&recording).expect("decode recording");
    let event_index = |predicate: fn(&HandoverEvent) -> bool| {
        report
            .scenario
            .events
            .iter()
            .position(predicate)
            .expect("separation event recorded")
    };
    let separated_at = event_index(|event| matches!(event, HandoverEvent::TrainSeparated { .. }));
    let stale_at = event_index(|event| {
        matches!(
            event,
            HandoverEvent::SidingDetectorSample {
                reported: SidingDetectorOccupancy::Clear,
                sample_id: 1,
                ..
            }
        )
    });
    assert!(separated_at < stale_at);
    let before = &report.steps[separated_at - 1].state;
    let at_failure = shunter(before);
    assert_eq!(at_failure.block, "headshunt");
    assert_eq!(at_failure.position_mm, 36);
    assert_eq!(at_failure.active_route.as_deref(), Some(WITHDRAWAL));
    assert!(at_failure.speed_mm_per_tick > 0);
    assert_eq!(
        before
            .railway
            .wagon
            .as_ref()
            .unwrap()
            .attached_to
            .as_deref(),
        Some(SHUNTER)
    );
    assert_eq!(before.railway.occupancy[SIDING].as_deref(), Some(SHUNTER));
    let previous_feedback = before
        .siding_detector
        .as_ref()
        .expect("prior siding observation");
    assert_eq!(previous_feedback.sample_id, 1);
    assert_eq!(
        previous_feedback.reported,
        SidingDetectorOccupancy::Occupied
    );

    let failure = &report.steps[separated_at];
    assert_eq!(failure.outcome, Some(Outcome::Applied));
    assert_eq!(
        failure.commands,
        [ShuntingCommand::SetSpeed {
            locomotive: SHUNTER.to_owned(),
            speed_mm_per_tick: 0,
        }]
    );
    assert_eq!(failure.acknowledgements, failure.commands);
    let wagon = failure
        .state
        .railway
        .wagon
        .as_ref()
        .expect("separated wagon");
    assert_eq!(wagon.attached_to, None);
    assert_eq!(wagon.block.as_deref(), Some(SIDING));
    assert_eq!((wagon.start_mm, wagon.end_mm), (Some(2880), Some(2960)));
    let held = failure
        .state
        .railway
        .train_separation
        .as_ref()
        .expect("separation hold");
    assert_eq!(
        (
            held.locomotive.as_str(),
            held.block.as_str(),
            held.route.as_str()
        ),
        (SHUNTER, SIDING, WITHDRAWAL)
    );
    let shunter_locks = |state: &HandoverState| {
        state
            .railway
            .locks
            .iter()
            .filter(|(_, lock)| lock.locomotive == SHUNTER)
            .map(|(key, lock)| (key.clone(), lock.clone()))
            .collect::<BTreeMap<_, _>>()
    };
    let locked = shunter_locks(before);
    assert!(locked.contains_key("block:goods-siding"));
    assert!(locked.contains_key("point:xo3-yard"));
    assert!(locked.contains_key("block:headshunt"));
    for step in &report.steps[separated_at..] {
        assert_eq!(shunter_locks(&step.state), locked);
        assert_eq!(step.state.railway.wagon.as_ref(), Some(wagon));
        assert_eq!(
            step.state.railway.occupancy[SIDING].as_deref(),
            Some("wagon")
        );
        assert_eq!(step.state.railway.train_separation.as_ref(), Some(held));
        assert_eq!(
            shunter(&step.state).active_route.as_deref(),
            Some(WITHDRAWAL)
        );
        assert_eq!(shunter(&step.state).position_mm, at_failure.position_mm);
        assert_eq!(step.state.leases[SHUNTER].requested_speed_mm_per_tick, 0);
    }

    let stale = &report.steps[stale_at];
    assert_eq!(stale.outcome, Some(Outcome::Unreconciled));
    assert!(stale.commands.is_empty());
    assert_eq!(
        stale.state.siding_detector.as_ref(),
        Some(previous_feedback)
    );
    assert_eq!(shunter(&stale.state).speed_mm_per_tick, 0);
    assert!(report.steps[stale_at + 1..].iter().any(|step| {
        step.route_decisions.iter().any(|decision| {
            decision.route.as_deref() == Some(ENTRY)
                && decision.result == ShuntingResult::RouteConflict
        })
    }));
    assert_eq!(passenger(&stale.state).speed_mm_per_tick, 0);
    assert!(report.steps[stale_at + 1..].iter().any(|step| {
        passenger(&step.state).speed_mm_per_tick > 0
            && passenger_locks(&step.state)
                .keys()
                .all(|resource| !locked.contains_key(*resource))
    }));
    assert_eq!(passenger(&finished.state).block, "down-platform");
    assert_eq!(passenger(&finished.state).speed_mm_per_tick, 0);
    assert_eq!(finished.state.railway.locks, locked);

    let replayed = replay(&recording);
    assert!(
        replayed.status.success(),
        "{}",
        String::from_utf8_lossy(&replayed.stderr)
    );
    assert_eq!(replayed.stdout, recording);
    assert_separation_call(&stopped, &report, separated_at);
    report.steps[stale_at]
        .state
        .railway
        .locks
        .remove("block:goods-siding");
    let forged = replay(&serde_json::to_vec(&report).expect("encode premature release"));
    assert!(!forged.status.success());
    assert!(String::from_utf8_lossy(&forged.stderr).contains("replay mismatch"));
}

fn assert_r13_delivery(report: &HandoverReport) {
    assert_eq!(shunter(&report.initial).block, "up-east");
    let first = report
        .steps
        .iter()
        .find(|step| shunter(&step.state).active_route.is_some())
        .expect("shunter receives its first route");
    let train = shunter(&first.state);
    assert_eq!(train.active_route.as_deref(), Some("up-to-siding"));
    assert!(first.state.railway.wagon.as_ref().unwrap().leading);
    for point in ["xo3-main", "xo3-yard"] {
        let lock = &first.state.railway.locks[&format!("point:{point}")];
        assert_eq!(lock.locomotive, SHUNTER);
        assert_eq!(lock.route, "up-to-siding");
        assert_eq!(first.state.railway.points[point], PointPosition::Reverse);
    }
    let delivery = report
        .scenario
        .handover
        .routes
        .iter()
        .find(|route| route.id == "up-to-siding")
        .expect("R13 delivery route");
    assert_eq!(delivery.blocks, ["up-east", "xo3-lead", "goods-siding"]);
}

fn assert_pickup_call(snapshot: &Snapshot, report: &HandoverReport) {
    // Locate the first stop after the pickup independently of HTTP polling.
    let drawing = report
        .scenario
        .events
        .iter()
        .position(|event| matches!(event, HandoverEvent::WithdrawWagonPickup { .. }))
        .expect("pickup withdrawal");
    let stop = report.steps[drawing..]
        .iter()
        .find(|step| {
            let train = shunter(&step.state);
            train.block == "headshunt" && train.speed_mm_per_tick == 0
        })
        .expect("observed pickup stop");
    let wagon = stop.state.railway.wagon.as_ref().expect("collected wagon");
    assert_eq!(wagon.attached_to.as_deref(), Some(SHUNTER));
    assert!(!wagon.leading);
    assert_eq!(shunter(&stop.state).active_route, None);
    assert_eq!(stop.state.leases[SHUNTER].requested_speed_mm_per_tick, 0);
    assert_eq!(stop.state.railway.occupancy["goods-siding"], None);
    assert_eq!(
        snapshot.pickup_call,
        Some(json!({
            "id": stop.sequence,
            "sequence": stop.sequence,
            "tick": stop.state.railway.tick,
            "kind": "wagon_pickup",
            "locomotive": SHUNTER,
            "block": "headshunt"
        }))
    );
}

#[test]
fn maryport_r13_signalled_timetable_replays_the_pickup_and_eight_movements() {
    let mut command = server_command_at(None, "20");
    command.args(["--maryport-r13", "--layout-effects"]);
    let server = Server::start(command);
    let ready = server.state();
    assert!(ready.maryport_r13);
    assert!(ready.pickup_call.is_none());
    assert_eq!(server.command(ready.run_id, "start"), Outcome::Applied);
    let finished = server.wait_for(|snapshot| snapshot.status == "complete");
    let recording = server.request("/api/replay", None);
    let mut report: OperatingSessionReport =
        serde_json::from_slice(&recording).expect("decode R13 timetable");
    assert!(report.maryport_r13);
    assert!(report.layout_effects.is_some());
    assert!(!report.handover.scenario.route_signals.is_empty());
    assert_r13_delivery(&report.handover);
    assert_pickup_call(&finished, &report.handover);
    let movements = &report.operating_session.movements;
    assert_eq!(movements.len(), 8);
    for movement in movements {
        assert_eq!(movement.status, MovementStatus::Completed);
    }
    assert_eq!(passenger(&finished.state).block, "down-platform");
    assert!(finished.state.railway.locks.is_empty());

    let replayed = replay(&recording);
    assert!(
        replayed.status.success(),
        "{}",
        String::from_utf8_lossy(&replayed.stderr)
    );
    assert_eq!(replayed.stdout, recording);
    report.maryport_r13 = false;
    let wrong_plan = replay(&serde_json::to_vec(&report).unwrap());
    assert!(!wrong_plan.status.success());
}

#[test]
fn maryport_wagon_pickup_holds_authority_from_crawl_through_tail_clearance() {
    const SIDING: &str = "goods-siding";
    const ENTRY: &str = "shunt-to-siding";
    const DRAW_OUT: &str = "siding-to-headshunt";
    const CRAWL: u32 = 60;

    let mut command = server_command(None);
    command.arg("--wagon-pickup");
    let server = Server::start(command);
    let mut cab = Cab::connect(server.withrottle);
    cab.expect("VN2.0");
    let ready = server.state();
    assert!(ready.maryport_r13);
    assert!(ready.pickup_call.is_none());
    assert_eq!(
        server.command(ready.run_id, "start_drill"),
        Outcome::Applied
    );
    let approach = server.wait_for(|snapshot| {
        assert!(snapshot.pickup_call.is_none());
        snapshot.state.railway.wagon_pickup.is_some()
    });
    assert_eq!(
        approach.state.leases[SHUNTER].speed_limit_mm_per_tick,
        Some(CRAWL)
    );
    let arrival = server.wait_for(|snapshot| {
        let state = &snapshot.state;
        let train = shunter(state);
        let wagon = state.railway.wagon.as_ref().expect("pickup wagon");
        let stopped_clear = train.block == "headshunt"
            && train.active_route.is_none()
            && train.speed_mm_per_tick == 0
            && state.leases[SHUNTER].requested_speed_mm_per_tick == 0
            && wagon.attached_to.as_deref() == Some(SHUNTER)
            && !wagon.leading
            && state.railway.occupancy[SIDING].is_none();
        assert!(snapshot.separation_call.is_none());
        assert_eq!(snapshot.pickup_call.is_some(), stopped_clear);
        stopped_clear
    });
    let finished = server.wait_for(|snapshot| {
        assert_eq!(snapshot.pickup_call, arrival.pickup_call);
        snapshot.status == "complete"
    });

    let recording = server.request("/api/replay", None);
    let mut report: HandoverReport = serde_json::from_slice(&recording).expect("decode recording");
    let find = |predicate: fn(&HandoverEvent) -> bool| {
        report
            .scenario
            .events
            .iter()
            .position(predicate)
            .expect("pickup event recorded")
    };
    let reserved = find(|event| matches!(event, HandoverEvent::ReserveWagonPickup { .. }));
    let coupled = find(|event| matches!(event, HandoverEvent::CoupleWagon { .. }));
    let drawing = find(|event| matches!(event, HandoverEvent::WithdrawWagonPickup { .. }));
    assert!(reserved < coupled && coupled < drawing);
    assert_r13_delivery(&report);
    assert_eq!(
        report.steps[reserved - 1].route_decisions[0].result,
        ShuntingResult::BlockOccupied
    );
    assert_eq!(
        report.steps[reserved].route_decisions[0].result,
        ShuntingResult::Granted
    );
    let first = &report.steps[reserved].state;
    let shunter_resources = |state: &HandoverState| {
        state
            .railway
            .locks
            .iter()
            .filter(|(_, lock)| lock.locomotive == SHUNTER)
            .map(|(resource, _)| resource.clone())
            .collect::<Vec<_>>()
    };
    let locks = shunter_resources(first);
    for resource in ["block:goods-siding", "point:xo3-yard", "block:headshunt"] {
        assert!(locks.iter().any(|key| key == resource));
    }
    let approaching = &report.steps[reserved..coupled];
    assert!(
        approaching
            .iter()
            .any(|step| shunter(&step.state).speed_mm_per_tick == CRAWL)
    );
    for step in approaching {
        let train = shunter(&step.state);
        assert!(train.speed_mm_per_tick <= CRAWL);
        assert!(step.state.leases[SHUNTER].requested_speed_mm_per_tick <= CRAWL);
        assert_eq!(train.active_route.as_deref(), Some(ENTRY));
        assert_eq!(shunter_resources(&step.state), locks);
        assert_eq!(
            step.state.railway.occupancy[SIDING].as_deref(),
            Some("wagon")
        );
        if train.block == SIDING {
            assert!(
                train.position_mm >= 80,
                "shunter must stop at the wagon's near end"
            );
        }
    }
    assert!(
        approaching
            .iter()
            .any(|step| passenger(&step.state).speed_mm_per_tick > 0)
    );
    let contact = &report.steps[coupled - 1].state;
    assert_eq!(shunter(contact).block, SIDING);
    assert_eq!(shunter(contact).position_mm, 80);
    assert_eq!(shunter(contact).speed_mm_per_tick, 0);
    assert_eq!(contact.leases[SHUNTER].requested_speed_mm_per_tick, 0);
    assert_eq!(contact.leases[SHUNTER].speed_limit_mm_per_tick, Some(0));

    let coupled_step = &report.steps[coupled];
    let couple_state = &coupled_step.state;
    assert_eq!(coupled_step.outcome, Some(Outcome::Applied));
    assert_eq!(shunter_resources(couple_state), locks);
    assert_eq!(shunter(couple_state).position_mm, 0);
    assert_eq!(shunter(couple_state).speed_mm_per_tick, 0);
    let wagon = couple_state.railway.wagon.as_ref().expect("coupled wagon");
    assert_eq!(wagon.attached_to.as_deref(), Some(SHUNTER));
    assert!(wagon.leading);

    assert_eq!(
        report.steps[drawing].route_decisions[0].result,
        ShuntingResult::Granted
    );
    let withdrawal = &report.steps[drawing].state;
    assert_eq!(shunter(withdrawal).active_route.as_deref(), Some(DRAW_OUT));
    assert_eq!(shunter_resources(withdrawal), locks);
    assert!(!withdrawal.railway.wagon.as_ref().unwrap().leading);
    let drawing_steps = &report.steps[drawing..];
    let clear = drawing_steps
        .iter()
        .position(|step| step.state.railway.occupancy[SIDING].is_none())
        .expect("wagon clears the goods siding");
    assert!(
        drawing_steps[..clear].iter().any(|step| {
            let train = shunter(&step.state);
            train.block == "headshunt" && train.position_mm <= 260
        }),
        "the wagon still occupies the siding after the shunter head clears"
    );
    for step in &drawing_steps[..clear] {
        assert_eq!(shunter_resources(&step.state), locks);
        assert_eq!(
            step.state.railway.occupancy[SIDING].as_deref(),
            Some(SHUNTER)
        );
    }
    assert!(shunter(&drawing_steps[clear].state).position_mm > 260);
    // R13 has room to keep rolling after the tail clears the turnout.
    assert!(shunter(&drawing_steps[clear].state).speed_mm_per_tick > 0);
    assert_pickup_call(&arrival, &report);
    assert!(
        drawing_steps[clear..]
            .iter()
            .all(|step| step.state.railway.occupancy[SIDING].is_none())
    );
    assert_eq!(shunter(&finished.state).block, "headshunt");
    assert_eq!(passenger(&finished.state).block, "down-platform");
    assert!(finished.state.railway.locks.is_empty());

    let replayed = replay(&recording);
    assert!(
        replayed.status.success(),
        "{}",
        String::from_utf8_lossy(&replayed.stderr)
    );
    assert_eq!(replayed.stdout, recording);
    let forged_shunter = report.steps[coupled - 1]
        .state
        .railway
        .locomotives
        .iter_mut()
        .find(|train| train.id == SHUNTER)
        .unwrap();
    forged_shunter.position_mm = 79;
    let forged = replay(&serde_json::to_vec(&report).expect("encode forged contact"));
    assert!(!forged.status.success());
    assert!(String::from_utf8_lossy(&forged.stderr).contains("replay mismatch"));
}

#[test]
fn maryport_wagon_set_out_blocks_another_entry_after_the_shunter_clears() {
    const SIDING: &str = "goods-siding";
    const ENTRY: &str = "shunt-to-siding";
    const WITHDRAWAL: &str = "siding-to-headshunt";
    const SIDING_LOCK: &str = "block:goods-siding";
    const YARD_POINT_LOCK: &str = "point:xo3-yard";

    let mut command = server_command(None);
    command.arg("--wagon-setout");
    let server = Server::start(command);
    let mut cab = Cab::connect(server.withrottle);
    cab.expect("VN2.0");
    let roster = cab.read_until(|line| line.starts_with("RL2"), "two roster entries");
    assert!(roster.contains(PASSENGER) && roster.contains(SHUNTER));
    assert!(!roster.contains("wagon"));

    let ready = server.state();
    let coupled = ready.state.railway.wagon.as_ref().expect("coupled wagon");
    assert_eq!(coupled.attached_to.as_deref(), Some(SHUNTER));
    assert_eq!(coupled.length_mm, 80);
    assert!(!coupled.leading);
    assert_eq!(
        server.command(ready.run_id, "start_drill"),
        Outcome::Applied
    );
    let complete = server.wait_for(|snapshot| {
        assert!(snapshot.separation_call.is_none());
        assert!(snapshot.pickup_call.is_none());
        snapshot.status == "complete"
    });

    let recording = server.request("/api/replay", None);
    let mut report: HandoverReport = serde_json::from_slice(&recording).expect("decode recording");
    let uncoupled_at = report
        .scenario
        .events
        .iter()
        .position(|event| matches!(event, HandoverEvent::UncoupleWagon { locomotive } if locomotive == SHUNTER))
        .expect("record uncoupling");
    assert!(report.steps[..uncoupled_at].iter().any(|step| {
        let train = shunter(&step.state);
        train.active_route.as_deref() == Some(ENTRY)
            && train.speed_mm_per_tick > 0
            && step.state.railway.wagon.as_ref().unwrap().leading
    }));
    let before_uncoupling = &report.steps[uncoupled_at - 1].state;
    let stopped = shunter(before_uncoupling);
    assert_eq!(stopped.block, SIDING);
    assert_eq!(stopped.speed_mm_per_tick, 0);
    assert_eq!(stopped.active_route, None);
    assert_eq!(
        before_uncoupling.leases[SHUNTER].requested_speed_mm_per_tick,
        0
    );
    let uncoupled = &report.steps[uncoupled_at];
    assert_eq!(uncoupled.outcome, Some(Outcome::Applied));
    let wagon = uncoupled
        .state
        .railway
        .wagon
        .as_ref()
        .expect("detached wagon");
    assert_eq!(wagon.id, "wagon");
    assert_eq!(wagon.attached_to, None);
    assert_eq!(wagon.block.as_deref(), Some(SIDING));
    assert_eq!((wagon.start_mm, wagon.end_mm), (Some(0), Some(80)));
    assert_eq!(Some(stopped.position_mm), wagon.start_mm);
    assert_eq!(Some(shunter(&uncoupled.state).position_mm), wagon.end_mm);

    let blocked_at = report
        .steps
        .iter()
        .enumerate()
        .skip(uncoupled_at + 1)
        .find_map(|(index, step)| {
            step.route_decisions
                .iter()
                .any(|decision| {
                    decision.locomotive == SHUNTER
                        && decision.route.as_deref() == Some(ENTRY)
                        && decision.result == ShuntingResult::BlockOccupied
                })
                .then_some(index)
        })
        .expect("record a following entry refused for siding occupancy");
    assert!(
        report.steps[uncoupled_at + 1..blocked_at]
            .iter()
            .any(|step| {
                let train = shunter(&step.state);
                let locks = &step.state.railway.locks;
                train.active_route.as_deref() == Some(WITHDRAWAL)
                    && train.speed_mm_per_tick > 0
                    && [SIDING_LOCK, YARD_POINT_LOCK].iter().all(|resource| {
                        locks
                            .get(*resource)
                            .is_some_and(|lock| lock.locomotive == SHUNTER)
                    })
            })
    );
    let blocked = &report.steps[blocked_at].state;
    let withdrawn = shunter(blocked);
    assert_eq!(withdrawn.block, "headshunt");
    assert_eq!(withdrawn.speed_mm_per_tick, 0);
    assert_eq!(withdrawn.active_route, None);
    assert!(!blocked.railway.locks.contains_key(SIDING_LOCK));
    assert!(!blocked.railway.locks.contains_key(YARD_POINT_LOCK));
    assert!(report.steps[uncoupled_at..].iter().all(|step| {
        step.state.railway.occupancy[SIDING].as_deref() == Some("wagon")
            && step.state.railway.wagon.as_ref() == Some(wagon)
    }));

    for route in ["passenger-via-up", "passenger-via-down"] {
        assert!(report.steps.iter().any(|step| {
            let train = passenger(&step.state);
            train.active_route.as_deref() == Some(route) && train.speed_mm_per_tick > 0
        }));
    }
    assert_eq!(passenger(&complete.state).block, "down-platform");
    assert_eq!(passenger(&complete.state).speed_mm_per_tick, 0);
    assert!(complete.state.railway.locks.is_empty());
    assert_eq!(
        complete.state.railway.occupancy[SIDING].as_deref(),
        Some("wagon")
    );
    assert_eq!(complete.state.railway.wagon.as_ref(), Some(wagon));

    let replayed = replay(&recording);
    assert!(
        replayed.status.success(),
        "{}",
        String::from_utf8_lossy(&replayed.stderr)
    );
    assert_eq!(replayed.stdout, recording);

    *report.steps[blocked_at]
        .state
        .railway
        .occupancy
        .get_mut(SIDING)
        .unwrap() = None;
    let forged = replay(&serde_json::to_vec(&report).expect("encode false-clear recording"));
    assert!(!forged.status.success());
    assert!(String::from_utf8_lossy(&forged.stderr).contains("replay mismatch"));
}

#[test]
fn maryport_false_clear_holds_siding_entry_until_fresh_occupied_feedback() {
    const SIDING: &str = "goods-siding";
    const ENTRY: &str = "shunt-to-siding";

    let mut command = server_command(None);
    command.arg("--false-clear-drill");
    let server = Server::start(command);
    let run = server.state().run_id;
    assert_eq!(server.command(run, "start_drill"), Outcome::Applied);
    assert_eq!(
        server.command(run, "restore_siding_feedback"),
        Outcome::Unreconciled
    );

    let held = server.wait_for(|snapshot| snapshot.siding_feedback_ready);
    assert_eq!(held.status, "running");
    let disagreement = held.state.siding_detector.as_ref().expect("siding sample");
    assert_eq!(disagreement.block, SIDING);
    assert_eq!(disagreement.reported, SidingDetectorOccupancy::Clear);
    assert_eq!(disagreement.sample_id, 1);
    assert!(disagreement.disagreement);
    assert_eq!(
        held.state.railway.occupancy[SIDING].as_deref(),
        Some("wagon")
    );
    assert_eq!(passenger(&held.state).block, "down-platform");
    assert_eq!(passenger(&held.state).speed_mm_per_tick, 0);
    assert_eq!(passenger(&held.state).active_route, None);

    assert_eq!(
        server.command(run, "restore_siding_feedback"),
        Outcome::Applied
    );
    let complete = server.wait_for(|snapshot| snapshot.status == "complete");
    assert!(!complete.siding_feedback_ready);
    let restored = complete
        .state
        .siding_detector
        .as_ref()
        .expect("fresh siding sample");
    assert_eq!(restored.block, SIDING);
    assert_eq!(restored.reported, SidingDetectorOccupancy::Occupied);
    assert_eq!(restored.sample_id, 2);
    assert!(!restored.disagreement);
    assert_eq!(
        complete.state.railway.occupancy[SIDING].as_deref(),
        Some("wagon")
    );
    assert_eq!(complete.state.railway.wagon, held.state.railway.wagon);
    assert!(complete.state.railway.locks.is_empty());

    let recording = server.request("/api/replay", None);
    let mut report: HandoverReport = serde_json::from_slice(&recording).expect("decode recording");
    let samples = report
        .scenario
        .events
        .iter()
        .enumerate()
        .filter_map(|(index, event)| match event {
            HandoverEvent::SidingDetectorSample {
                block,
                reported,
                sample_id,
            } if block == SIDING => Some((index, *reported, *sample_id)),
            _ => None,
        })
        .collect::<Vec<_>>();
    let [
        (clear_at, SidingDetectorOccupancy::Clear, 1),
        (restored_at, SidingDetectorOccupancy::Occupied, 2),
    ] = samples.as_slice()
    else {
        panic!("expected false-clear and fresh occupied samples in order: {samples:?}");
    };
    assert_eq!(report.steps[*clear_at].outcome, Some(Outcome::Applied));
    assert_eq!(report.steps[*restored_at].outcome, Some(Outcome::Applied));

    let siding_decisions = report
        .steps
        .iter()
        .enumerate()
        .skip(*clear_at)
        .flat_map(|(index, step)| {
            step.route_decisions.iter().filter_map(move |decision| {
                (decision.locomotive == SHUNTER && decision.route.as_deref() == Some(ENTRY))
                    .then_some((index, decision.result))
            })
        })
        .collect::<Vec<_>>();
    let [
        (held_at, ShuntingResult::DetectorHeld),
        (blocked_at, ShuntingResult::BlockOccupied),
    ] = siding_decisions.as_slice()
    else {
        panic!(
            "expected siding denials for disagreement and wagon occupancy: {siding_decisions:?}"
        );
    };
    assert!(clear_at < held_at && held_at < restored_at && restored_at < blocked_at);

    for step in &report.steps[*clear_at..] {
        let state = &step.state;
        let siding = state
            .siding_detector
            .as_ref()
            .expect("retained siding sample");
        assert_eq!(
            siding.disagreement,
            step.sequence < report.steps[*restored_at].sequence
        );
        let stopped = shunter(state);
        assert_eq!(stopped.block, "headshunt");
        assert_eq!(stopped.speed_mm_per_tick, 0);
        assert_eq!(stopped.active_route, None);
        assert_eq!(state.leases[SHUNTER].requested_speed_mm_per_tick, 0);
        assert!(
            state
                .railway
                .locks
                .values()
                .all(|lock| lock.locomotive != SHUNTER)
        );
        assert_eq!(state.railway.occupancy[SIDING].as_deref(), Some("wagon"));
    }
    let held_steps = &report.steps[*clear_at..*restored_at];
    assert!(
        held_steps
            .iter()
            .any(|step| passenger(&step.state).speed_mm_per_tick > 0)
    );
    assert_eq!(
        passenger(&held_steps.last().unwrap().state).block,
        "down-platform"
    );

    let replayed = replay(&recording);
    assert!(
        replayed.status.success(),
        "{}",
        String::from_utf8_lossy(&replayed.stderr)
    );
    assert_eq!(replayed.stdout, recording);

    report.steps[*held_at]
        .state
        .siding_detector
        .as_mut()
        .unwrap()
        .disagreement = false;
    let forged = replay(&serde_json::to_vec(&report).expect("encode hidden disagreement"));
    assert!(!forged.status.success());
    assert!(String::from_utf8_lossy(&forged.stderr).contains("replay mismatch"));
}

#[test]
fn maryport_reconciles_private_throttle_decisions_with_moving_handover() {
    let scratch = ScratchDirectory::new();
    let mut command = server_command_at(None, "60");
    command.env("XDG_STATE_HOME", &scratch.0);
    let server = Server::start(command);
    let ready = server.state();
    let mut cab = Cab::connect(server.withrottle);
    cab.expect("VN2.0");
    cab.send("Nprivate-name\nHUprivate-id\nM0+S3<;>Eprivate-claim\n");
    cab.expect("HMLocomotive is not on the simulation roster");
    assert_eq!(server.state().state, ready.state);

    assert_eq!(server.command(ready.run_id, "start"), Outcome::Applied);
    server.wait_for(|snapshot| {
        let train = shunter(&snapshot.state);
        train.active_route.as_deref() == Some("shunt-to-siding") && train.speed_mm_per_tick > 0
    });
    cab.send("M0+S3<;>Eshunter\nMT+S3<;>S3\nM0-*<;>r\n");
    cab.expect("M0+S3<;>");
    cab.expect("M0+S3<;>");
    cab.expect("M0-S3<;>");
    server.wait_for(|snapshot| snapshot.status == "complete");
    let recording = server.request("/api/replay", None);
    let replayed = replay(&recording);
    assert!(replayed.status.success());
    assert_eq!(replayed.stdout, recording);
    let report: HandoverReport = serde_json::from_slice(&recording).unwrap();

    audit_test::read(Some(&scratch.0), ready.run_id, 5);
    drop(server);
    let retained = audit_test::read(Some(&scratch.0), ready.run_id, 5);
    for marker in ["private-", "drill-desk", "<;>"] {
        assert!(!retained.contains(marker));
    }
    let rows: Vec<Value> = retained
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let expected = [
        ("withrottle", "acquire", SHUNTER, "refused"),
        ("cab", "start", "railway", "accepted"),
        ("withrottle", "acquire", SHUNTER, "accepted"),
        ("withrottle", "acquire", SHUNTER, "duplicate"),
        ("withrottle", "release", SHUNTER, "accepted"),
    ];
    assert_eq!(rows.len(), expected.len());
    for (i, (source, action, target, decision)) in expected.into_iter().enumerate() {
        let row = &rows[i];
        assert_eq!(row["sequence"], i + 1);
        assert_eq!(row["session"], ready.run_id);
        assert_eq!(row["operator"], "unknown");
        assert_eq!(row["source"], source);
        assert_eq!(row["action"], action);
        assert_eq!(row["target"], target);
        assert_eq!(row["decision"], decision);
        assert!(!row["reason"].as_str().unwrap().is_empty());
        if i != 2 && i != 4 {
            assert!(row["transfers"].as_array().is_none_or(Vec::is_empty));
        }
    }
    assert_eq!(rows[0]["revision"], 0);
    assert_eq!(rows[1]["revision"], 1);
    assert_eq!(rows[3]["duplicate_of"], 3);
    let revision = rows[3]["revision"].as_u64().unwrap() as usize;
    assert_eq!(report.steps[revision - 1].state.leases[SHUNTER].epoch, 1);

    let mut transfers = report.steps.windows(2).filter(|steps| {
        steps[0].state.leases[SHUNTER].epoch != steps[1].state.leases[SHUNTER].epoch
    });
    for (index, previous, new, epoch) in [
        (2, Owner::Automation, Owner::Manual, 0),
        (4, Owner::Manual, Owner::Automation, 1),
    ] {
        let steps = transfers.next().expect("moving handover");
        let before = &steps[0].state;
        let after = &steps[1].state;
        assert_eq!(before.leases[SHUNTER].owner, previous);
        assert_eq!(after.leases[SHUNTER].owner, new);
        assert_eq!(before.leases[SHUNTER].epoch, epoch);
        assert_eq!(after.leases[SHUNTER].epoch, epoch + 1);
        assert!(shunter(before).speed_mm_per_tick > 0);
        assert!(before.railway.locks.contains_key("point:xo3-yard"));
        assert_eq!(before.railway, after.railway);
        assert_eq!(rows[index]["revision"], steps[1].sequence);
        assert_eq!(
            rows[index]["transfers"],
            json!([{
                "target": SHUNTER, "previous": previous, "new": new,
                "previous_epoch": epoch, "new_epoch": epoch + 1
            }])
        );
    }
    assert!(transfers.next().is_none());
}

#[test]
fn maryport_detector_drill_shares_authority_with_withrottle_and_replays() {
    let server = Server::spawn();
    let run = server.state().run_id;
    let mut cab = Cab::connect(server.withrottle);
    cab.expect("VN2.0");
    let roster = cab.read_until(|line| line.starts_with("RL2"), "two roster entries");
    assert!(roster.contains("passenger") && roster.contains("shunter"));
    cab.send("NDrill cab\nHUdetector-test\n");
    assert_eq!(server.command(run, "start_drill"), Outcome::Applied);

    server.wait_for(|snapshot| {
        passenger(&snapshot.state).speed_mm_per_tick > 0 && snapshot.state.detector_hold.is_none()
    });
    cab.send("M0+S4<;>Epassenger\n");
    cab.expect("M0+S4<;>");
    cab.expect("M0AS4<;>V126");
    cab.expect("M0AS4<;>V0");

    let halted = server.wait_for(|snapshot| {
        snapshot.state.detector_hold.is_some() && passenger(&snapshot.state).speed_mm_per_tick == 0
    });
    assert_eq!(
        halted.state.detector_hold,
        Some(DetectorHold {
            block: LIFT_OUT.to_owned(),
            status: DetectorStatus::Unknown,
        })
    );
    let stopped = passenger(&halted.state);
    assert_eq!(stopped.block, "up-east");
    assert!(stopped.position_mm > 0, "stopped before the lift-out");
    let locks = passenger_locks(&halted.state);
    assert!(locks.contains_key("block:up-ne-liftout"));
    assert!(locks.keys().any(|id| id.starts_with("point:")));

    cab.send("M0-S4<;>r\nM0+S4<;>S4\n");
    cab.expect("M0-S4<;>");
    cab.expect("M0+S4<;>");
    cab.expect("M0AS4<;>V0");
    assert_eq!(server.state().state.leases[PASSENGER].owner, Owner::Manual);
    let expect_held = |snapshot: &Snapshot, status| {
        assert_eq!(
            snapshot.state.detector_hold.as_ref().unwrap().status,
            status,
        );
        assert_eq!(passenger(&snapshot.state), stopped);
        assert_eq!(passenger_locks(&snapshot.state), locks);
        assert_eq!(
            snapshot.state.leases[PASSENGER].requested_speed_mm_per_tick,
            0
        );
    };

    assert_eq!(
        server.command(run, "acknowledge_detector"),
        Outcome::Unreconciled
    );
    cab.send("M0AS4<;>V126\n");
    cab.expect("HMDetector feedback must be fresh and acknowledged");
    expect_held(&server.state(), DetectorStatus::Unknown);

    assert_eq!(server.command(run, "restore_feedback"), Outcome::Applied);
    cab.send("M0AS4<;>V126\n");
    cab.expect("HMDetector feedback must be fresh and acknowledged");
    expect_held(&server.state(), DetectorStatus::AwaitingAcknowledgement);

    assert_eq!(
        server.command(run, "acknowledge_detector"),
        Outcome::Applied
    );
    assert!(server.state().state.detector_hold.is_none());
    cab.send("M0AS4<;>V126\n");
    cab.expect("M0AS4<;>V126");
    server.wait_for(|snapshot| passenger(&snapshot.state).speed_mm_per_tick > 0);
    cab.send("M0-S4<;>r\n");
    cab.expect("M0-S4<;>");
    let finished = server.wait_for(|snapshot| snapshot.status == "complete");
    assert_eq!(passenger(&finished.state).block, "down-platform");
    assert_eq!(finished.state.leases[PASSENGER].owner, Owner::Automation);

    let recording = server.request("/api/replay", None);
    let mut report: HandoverReport = serde_json::from_slice(&recording).expect("decode recording");
    let speeds = report
        .scenario
        .events
        .iter()
        .zip(&report.steps)
        .filter_map(|(event, step)| match event {
            HandoverEvent::ManualSpeed { locomotive, .. } if locomotive == PASSENGER => {
                Some(step.outcome)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        speeds,
        [
            Some(Outcome::NoAuthority),
            Some(Outcome::NoAuthority),
            Some(Outcome::Applied)
        ]
    );
    let release = report
        .scenario
        .events
        .iter()
        .rposition(|event| matches!(event, HandoverEvent::Release { locomotive, .. } if locomotive == PASSENGER))
        .expect("WiThrottle handback was recorded");
    let before = &report.steps[release - 1].state;
    assert!(passenger(before).speed_mm_per_tick > 0);
    assert_eq!(report.steps[release].outcome, Some(Outcome::Released));
    assert_eq!(report.steps[release].state.railway, before.railway);

    let replayed = replay(&recording);
    assert!(
        replayed.status.success(),
        "{}",
        String::from_utf8_lossy(&replayed.stderr)
    );
    assert_eq!(replayed.stdout, recording);

    let loss = report
        .scenario
        .events
        .iter()
        .position(|event| matches!(event, HandoverEvent::DetectorLost { .. }))
        .expect("detector loss was recorded");
    assert!(
        report.steps[loss]
            .state
            .railway
            .locks
            .remove("block:up-ne-liftout")
            .is_some()
    );
    let tampered = replay(&serde_json::to_vec(&report).expect("encode missing lock"));
    assert!(!tampered.status.success());
    assert!(String::from_utf8_lossy(&tampered.stderr).contains("replay mismatch"));
}

#[test]
fn maryport_braking_pilot_caps_withrottle_and_stops_short_under_lock() {
    let scratch = ScratchDirectory::new();
    let profile = scratch.0.join("braking.json");
    fs::write(
        &profile,
        serde_json::to_vec(&json!({
            "acceleration_mm_per_tick_squared": 100,
            "braking_mm_per_tick_squared": 120
        }))
        .unwrap(),
    )
    .unwrap();
    let mut command = server_command(None);
    command.arg("--braking-profile").arg(&profile);
    let server = Server::start(command);
    let initial: Value = serde_json::from_slice(&server.request("/api/state", None)).unwrap();
    assert_eq!(initial["braking_pilot"], true);
    let run = server.state().run_id;

    let mut cab = Cab::connect(server.withrottle);
    cab.expect("VN2.0");
    cab.send("NBraking cab\nHUbraking-test\n");
    assert_eq!(server.command(run, "start_drill"), Outcome::Applied);
    let approaching = server.wait_for(|snapshot| {
        passenger(&snapshot.state).active_route.as_deref() == Some("passenger-via-up")
    });
    assert_eq!(
        approaching.state.leases[PASSENGER].requested_speed_mm_per_tick,
        480
    );
    assert_eq!(
        approaching.state.leases[PASSENGER].speed_limit_mm_per_tick,
        Some(480)
    );
    let locks = passenger_locks(&approaching.state);
    assert_eq!(locks.len(), 18);
    assert!(locks.contains_key("block:up-ne-liftout"));

    cab.send("M0+S4<;>Epassenger\n");
    cab.expect("M0+S4<;>");
    cab.expect("M0AS4<;>V101");
    cab.send("M0AS4<;>V126\n");
    cab.expect("HMSpeed is outside the permitted range");
    cab.expect("M0AS4<;>V0");

    let halted = server.wait_for(|snapshot| {
        snapshot.state.detector_hold.is_some() && passenger(&snapshot.state).speed_mm_per_tick == 0
    });
    let stopped = passenger(&halted.state);
    assert_eq!(stopped.block, "up-east");
    assert_eq!(stopped.position_mm, 89);
    assert_eq!(passenger_locks(&halted.state), locks);
    assert_eq!(
        server.command(run, "acknowledge_detector"),
        Outcome::Unreconciled
    );
    assert_eq!(server.command(run, "restore_feedback"), Outcome::Applied);
    cab.send("M0AS4<;>V101\n");
    cab.expect("HMDetector feedback must be fresh and acknowledged");
    let fresh = server.state();
    assert_eq!(passenger(&fresh.state), stopped);
    assert_eq!(passenger_locks(&fresh.state), locks);
    assert_eq!(
        server.command(run, "acknowledge_detector"),
        Outcome::Applied
    );

    cab.send("M0AS4<;>V101\n");
    cab.expect("M0AS4<;>V101");
    let resumed = server.wait_for(|snapshot| passenger(&snapshot.state).speed_mm_per_tick == 480);
    assert_eq!(passenger_locks(&resumed.state), locks);
    cab.send("M0-S4<;>r\n");
    cab.expect("M0-S4<;>");
    let complete = server.wait_for(|snapshot| snapshot.status == "complete");
    assert_eq!(passenger(&complete.state).block, "down-platform");

    let recording = server.request("/api/replay", None);
    let mut report: HandoverReport = serde_json::from_slice(&recording).expect("decode recording");
    let loss = report
        .scenario
        .events
        .iter()
        .position(
            |event| matches!(event, HandoverEvent::DetectorLost { block } if block == LIFT_OUT),
        )
        .expect("record loss at the Up lift-out");
    let route_granted = report.steps[..loss]
        .iter()
        .position(|step| passenger(&step.state).active_route.as_deref() == Some("passenger-via-up"))
        .expect("record the route grant");
    let before_loss = &report.scenario.events[route_granted..loss];
    let accelerating = before_loss
        .iter()
        .zip(&report.steps[route_granted..loss])
        .filter(|(event, _)| matches!(event, HandoverEvent::Tick {}))
        .map(|(_, step)| passenger(&step.state).speed_mm_per_tick)
        .collect::<Vec<_>>();
    assert_eq!(
        accelerating,
        [100, 200, 300, 400, 480, 480, 480, 480, 480, 480, 480]
    );
    assert!(before_loss
        .iter()
        .zip(&report.steps[route_granted..loss])
        .any(|(event, step)| {
            matches!(event, HandoverEvent::ManualSpeed { locomotive, speed_step: 126, .. } if locomotive == PASSENGER)
                && step.outcome == Some(Outcome::InvalidSpeed)
                && step.state.leases[PASSENGER].owner == Owner::Manual
                && step.state.leases[PASSENGER].requested_speed_mm_per_tick == 480
        }));
    let loss_step = &report.steps[loss];
    assert_eq!(
        loss_step.state.leases[PASSENGER].requested_speed_mm_per_tick,
        0
    );
    assert_eq!(passenger(&loss_step.state).speed_mm_per_tick, 480);
    assert_eq!(passenger(&loss_step.state).position_mm, 809);
    assert_eq!(passenger_locks(&loss_step.state), locks);

    // At loss there are 809 mm left. The train moves another 360, 240
    // and 120 mm, with a final observed zero before acknowledgement.
    let brake_steps = report
        .scenario
        .events
        .iter()
        .zip(&report.steps)
        .enumerate()
        .skip(loss + 1)
        .filter(|(_, (event, _))| matches!(event, HandoverEvent::Tick {}))
        .take(4)
        .map(|(index, (_, step))| {
            let train = passenger(&step.state);
            assert_eq!(train.block, "up-east");
            assert_eq!(passenger_locks(&step.state), locks);
            assert_eq!(step.state.leases[PASSENGER].requested_speed_mm_per_tick, 0);
            (index, train.speed_mm_per_tick, train.position_mm)
        })
        .collect::<Vec<_>>();
    assert_eq!(
        brake_steps
            .iter()
            .map(|(_, speed, position)| (*speed, *position))
            .collect::<Vec<_>>(),
        [(360, 449), (240, 209), (120, 89), (0, 89)]
    );
    let replayed = replay(&recording);
    assert!(
        replayed.status.success(),
        "{}",
        String::from_utf8_lossy(&replayed.stderr)
    );
    assert_eq!(replayed.stdout, recording);

    report.steps[brake_steps[0].0]
        .state
        .railway
        .locomotives
        .iter_mut()
        .find(|train| train.id == PASSENGER)
        .unwrap()
        .speed_mm_per_tick += 1;
    let tampered = replay(&serde_json::to_vec(&report).unwrap());
    assert!(!tampered.status.success());
    assert!(String::from_utf8_lossy(&tampered.stderr).contains("replay mismatch"));
}

#[test]
fn maryport_lift_out_signal_stops_proceeds_and_returns_to_red() {
    let profile =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/maryport-braking-profile.json");
    let mut command = server_command(None);
    command
        .arg("--braking-profile")
        .arg(profile)
        .arg("--signal-pilot");
    let server = Server::start(command);
    let initial = server.state();
    let run = initial.run_id;
    let aspect = |state: &HandoverState| state.signal.as_ref().expect("lift-out signal").aspect;
    assert_eq!(aspect(&initial.state), SignalAspect::Red);
    assert!(passenger_locks(&initial.state).is_empty());

    let mut cab = Cab::connect(server.withrottle);
    cab.expect("VN2.0");
    cab.send("NSignal cab\nHUlift-out-signal-test\n");
    assert_eq!(server.command(run, "start_drill"), Outcome::Applied);
    let clear = server.wait_for(|snapshot| {
        aspect(&snapshot.state) == SignalAspect::Green
            && snapshot.state.leases[PASSENGER].requested_speed_mm_per_tick == 480
    });
    assert_eq!(
        passenger(&clear.state).active_route.as_deref(),
        Some("passenger-via-up")
    );
    assert_eq!(clear.state.railway.occupancy[LIFT_OUT], None);
    assert_eq!(
        clear.state.signal.as_ref().unwrap().clear_sample_tick,
        Some(clear.state.railway.tick)
    );
    let locks = passenger_locks(&clear.state);
    assert_eq!(locks.len(), 18);
    assert!(locks.contains_key("block:up-ne-liftout"));
    assert_eq!(
        clear.state.railway.points["xo3-main"],
        PointPosition::Normal
    );
    for point in ["xo1-up", "xo1-down", "xo2-up", "xo2-down"] {
        assert_eq!(clear.state.railway.points[point], PointPosition::Reverse);
        assert!(locks.contains_key(format!("point:{point}").as_str()));
    }

    cab.send("M0+S4<;>Epassenger\n");
    cab.expect("M0+S4<;>");
    cab.expect("M0AS4<;>V101");
    cab.expect("M0AS4<;>V0");
    let halted = server.wait_for(|snapshot| {
        snapshot.state.detector_hold.is_some() && passenger(&snapshot.state).speed_mm_per_tick == 0
    });
    let stopped = passenger(&halted.state);
    assert_eq!(aspect(&halted.state), SignalAspect::Red);
    assert!(halted.state.signal.as_ref().unwrap().holds_movement);
    assert_eq!(stopped.block, "up-east");
    assert_eq!(stopped.position_mm, 89);
    assert_eq!(halted.state.railway.occupancy[LIFT_OUT], None);
    assert_eq!(passenger_locks(&halted.state), locks);

    cab.send("M0AS4<;>V101\n");
    cab.expect("HMDetector feedback must be fresh and acknowledged");
    assert_eq!(server.command(run, "restore_feedback"), Outcome::Applied);
    cab.send("M0AS4<;>V101\n");
    cab.expect("HMDetector feedback must be fresh and acknowledged");
    let fresh = server.state();
    assert_eq!(
        fresh.state.detector_hold.as_ref().unwrap().status,
        DetectorStatus::AwaitingAcknowledgement
    );
    assert_eq!(aspect(&fresh.state), SignalAspect::Red);
    assert_eq!(passenger(&fresh.state), stopped);
    assert_eq!(passenger_locks(&fresh.state), locks);
    assert_eq!(
        server.command(run, "acknowledge_detector"),
        Outcome::Applied
    );

    let cleared = server.wait_for(|snapshot| aspect(&snapshot.state) == SignalAspect::Green);
    assert_eq!(passenger(&cleared.state), stopped);
    assert_eq!(
        cleared.state.leases[PASSENGER].requested_speed_mm_per_tick,
        0
    );
    cab.send("M0AS4<;>V101\n");
    cab.expect("M0AS4<;>V101");
    let entering = server.wait_for(|snapshot| passenger(&snapshot.state).block == LIFT_OUT);
    assert_eq!(aspect(&entering.state), SignalAspect::Red);
    assert!(!entering.state.signal.as_ref().unwrap().holds_movement);
    assert_eq!(
        entering.state.railway.occupancy[LIFT_OUT].as_deref(),
        Some(PASSENGER)
    );
    assert_eq!(passenger_locks(&entering.state), locks);
    server.wait_for(|snapshot| passenger(&snapshot.state).speed_mm_per_tick == 480);
    cab.send("M0-S4<;>r\n");
    cab.expect("M0-S4<;>");
    let complete = server.wait_for(|snapshot| snapshot.status == "complete");
    assert_eq!(aspect(&complete.state), SignalAspect::Red);

    let recording = server.request("/api/replay", None);
    let mut report: HandoverReport = serde_json::from_slice(&recording).expect("decode recording");
    let loss = report
        .scenario
        .events
        .iter()
        .position(
            |event| matches!(event, HandoverEvent::DetectorLost { block } if block == LIFT_OUT),
        )
        .expect("record the detector loss");
    let acknowledgement = report
        .scenario
        .events
        .iter()
        .rposition(
            |event| matches!(event, HandoverEvent::AcknowledgeDetector { block } if block == LIFT_OUT),
        )
        .expect("record clear feedback acknowledgement");
    let crossing = report
        .steps
        .iter()
        .position(|step| passenger(&step.state).block == LIFT_OUT)
        .expect("record passenger crossing the signal");
    assert_eq!(aspect(&report.steps[loss - 1].state), SignalAspect::Green);
    for step in &report.steps[loss..acknowledgement] {
        assert_eq!(aspect(&step.state), SignalAspect::Red);
        assert_eq!(passenger(&step.state).block, "up-east");
        assert_eq!(passenger_locks(&step.state), locks);
    }
    assert_eq!(
        aspect(&report.steps[acknowledgement].state),
        SignalAspect::Green
    );
    assert_eq!(
        aspect(&report.steps[crossing - 1].state),
        SignalAspect::Green
    );
    assert!(
        report.steps[crossing..]
            .iter()
            .all(|step| aspect(&step.state) == SignalAspect::Red)
    );
    assert!(report.steps[crossing..].iter().any(|step| {
        step.state.railway.occupancy[LIFT_OUT].is_none()
            && passenger(&step.state).active_route.as_deref() == Some("passenger-via-up")
    }));
    let throttle = report
        .scenario
        .events
        .iter()
        .zip(&report.steps)
        .filter_map(|(event, step)| match event {
            HandoverEvent::ManualSpeed {
                locomotive,
                speed_step: 101,
                ..
            } if locomotive == PASSENGER => Some((
                step.outcome,
                aspect(&step.state),
                step.state.leases[PASSENGER].requested_speed_mm_per_tick,
            )),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        throttle,
        [
            (Some(Outcome::NoAuthority), SignalAspect::Red, 0),
            (Some(Outcome::NoAuthority), SignalAspect::Red, 0),
            (Some(Outcome::Applied), SignalAspect::Green, 480),
        ]
    );

    let replayed = replay(&recording);
    assert!(
        replayed.status.success(),
        "{}",
        String::from_utf8_lossy(&replayed.stderr)
    );
    assert_eq!(replayed.stdout, recording);
    report.steps[loss].state.signal.as_mut().unwrap().aspect = SignalAspect::Green;
    let tampered = replay(&serde_json::to_vec(&report).unwrap());
    assert!(!tampered.status.success());
    assert!(String::from_utf8_lossy(&tampered.stderr).contains("replay mismatch"));
}

#[test]
fn maryport_point_disagreement_stops_under_red_until_fresh_proof_is_acknowledged() {
    let mut command = server_command(None);
    command.arg("--point-proof-pilot");
    let server = Server::start(command);
    let initial = server.state();
    let run = initial.run_id;
    let aspect = |state: &HandoverState| state.signal.as_ref().expect("lift-out signal").aspect;
    assert_eq!(aspect(&initial.state), SignalAspect::Red);
    assert_eq!(initial.state.point_proof.as_ref().unwrap().point, "xo2-up");

    let mut cab = Cab::connect(server.withrottle);
    cab.expect("VN2.0");
    cab.send("NPoint proof cab\nHUmaryport-point-proof-test\n");
    assert_eq!(server.command(run, "start_drill"), Outcome::Applied);
    let clear = server.wait_for(|snapshot| {
        aspect(&snapshot.state) == SignalAspect::Green
            && snapshot.state.leases[PASSENGER].requested_speed_mm_per_tick == 480
    });
    let proof = clear.state.point_proof.as_ref().unwrap();
    assert_eq!(proof.status, PointProofStatus::Proved);
    assert_eq!(proof.commanded, PointPosition::Reverse);
    assert_eq!(proof.observed, Some(PointPosition::Reverse));
    let locks = passenger_locks(&clear.state);
    assert_eq!(locks.len(), 18);
    assert!(locks.contains_key("point:xo2-up"));

    cab.send("M0+S4<;>Epassenger\n");
    cab.expect("M0+S4<;>");
    cab.expect("M0AS4<;>V101");
    cab.expect("M0AS4<;>V0");
    let halted = server.wait_for(|snapshot| {
        snapshot.state.point_proof.as_ref().unwrap().status == PointProofStatus::Disagreement
            && passenger(&snapshot.state).speed_mm_per_tick == 0
    });
    let stopped = passenger(&halted.state);
    let proof = halted.state.point_proof.as_ref().unwrap();
    assert_eq!(proof.commanded, PointPosition::Reverse);
    assert_eq!(proof.observed, Some(PointPosition::Normal));
    assert_eq!(
        halted.state.railway.points["xo2-up"],
        PointPosition::Reverse
    );
    assert_eq!(halted.state.detector_hold, None);
    assert_eq!(aspect(&halted.state), SignalAspect::Red);
    assert_eq!(stopped.block, "up-east");
    assert_eq!(stopped.position_mm, 89);
    assert_eq!(halted.state.railway.occupancy[LIFT_OUT], None);
    assert_eq!(passenger_locks(&halted.state), locks);

    assert_eq!(
        server.command(run, "acknowledge_point_proof"),
        Outcome::Unreconciled
    );
    cab.send("M0AS4<;>V101\n");
    cab.expect("HMPoint feedback must match and be acknowledged");
    let restored = server
        .cab_reply(json!({"action":"restore_point_feedback", "run_id":run, "client":"drill-desk"}));
    assert_eq!(restored.outcome, Outcome::Applied);
    let proof = restored.snapshot.state.point_proof.as_ref().unwrap();
    assert_eq!(proof.status, PointProofStatus::AwaitingAcknowledgement);
    assert_eq!(proof.commanded, PointPosition::Reverse);
    assert_eq!(proof.observed, Some(PointPosition::Reverse));
    assert_eq!(
        proof.observed_tick,
        Some(restored.snapshot.state.railway.tick)
    );
    assert_eq!(aspect(&restored.snapshot.state), SignalAspect::Red);
    assert_eq!(passenger(&restored.snapshot.state), stopped);
    assert_eq!(passenger_locks(&restored.snapshot.state), locks);
    cab.send("M0AS4<;>V101\n");
    cab.expect("HMPoint feedback must match and be acknowledged");

    let acknowledged = server.cab_reply(
        json!({"action":"acknowledge_point_proof", "run_id":run, "client":"drill-desk"}),
    );
    assert_eq!(acknowledged.outcome, Outcome::Applied);
    assert_eq!(
        acknowledged
            .snapshot
            .state
            .point_proof
            .as_ref()
            .unwrap()
            .status,
        PointProofStatus::Proved
    );
    assert_eq!(aspect(&acknowledged.snapshot.state), SignalAspect::Green);
    assert_eq!(passenger(&acknowledged.snapshot.state), stopped);
    cab.send("M0AS4<;>V101\n");
    cab.expect("M0AS4<;>V101");
    let crossing = server.wait_for(|snapshot| passenger(&snapshot.state).block == LIFT_OUT);
    assert_eq!(aspect(&crossing.state), SignalAspect::Red);
    assert_eq!(passenger_locks(&crossing.state), locks);
    server.wait_for(|snapshot| passenger(&snapshot.state).speed_mm_per_tick == 480);
    cab.send("M0-S4<;>r\n");
    cab.expect("M0-S4<;>");
    let complete = server.wait_for(|snapshot| snapshot.status == "complete");
    assert_eq!(aspect(&complete.state), SignalAspect::Red);

    let recording = server.request("/api/replay", None);
    let mut report: HandoverReport = serde_json::from_slice(&recording).expect("decode recording");
    let fault = report
        .scenario
        .events
        .iter()
        .position(|event| matches!(event, HandoverEvent::PointFeedbackFailed { point } if point == "xo2-up"))
        .expect("record the XO2 Up discrepancy");
    let acknowledgement = report
        .scenario
        .events
        .iter()
        .rposition(|event| matches!(event, HandoverEvent::AcknowledgePointProof { point } if point == "xo2-up"))
        .expect("record the acknowledgement");
    assert_eq!(aspect(&report.steps[fault - 1].state), SignalAspect::Green);
    for step in &report.steps[fault..acknowledgement] {
        assert_eq!(aspect(&step.state), SignalAspect::Red);
        assert_eq!(passenger(&step.state).block, "up-east");
        assert_eq!(passenger_locks(&step.state), locks);
    }

    let replayed = replay(&recording);
    assert!(
        replayed.status.success(),
        "{}",
        String::from_utf8_lossy(&replayed.stderr)
    );
    assert_eq!(replayed.stdout, recording);
    report.steps[fault]
        .state
        .point_proof
        .as_mut()
        .unwrap()
        .observed = Some(PointPosition::Reverse);
    let tampered = replay(&serde_json::to_vec(&report).unwrap());
    assert!(!tampered.status.success());
    assert!(String::from_utf8_lossy(&tampered.stderr).contains("replay mismatch"));
}

#[test]
fn maryport_emergency_stop_keeps_both_routes_locked_until_cab_reset() {
    let profile =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/maryport-braking-profile.json");
    let mut command = server_command(None);
    command.arg("--braking-profile").arg(profile);
    let server = Server::start(command);
    let run = server.state().run_id;
    let mut cab = Cab::connect(server.withrottle);
    cab.expect("VN2.0");
    cab.send("NEmergency stop cab\nHUemergency-stop-test\n");
    assert_eq!(server.command(run, "start"), Outcome::Applied);

    server.wait_for(|snapshot| passenger(&snapshot.state).active_route.is_some());
    cab.send("M0+S4<;>Epassenger\n");
    cab.expect("M0+S4<;>");
    cab.expect("M0AS4<;>V101");

    let moving = server.wait_for(|snapshot| {
        passenger(&snapshot.state).speed_mm_per_tick == 480
            && snapshot
                .state
                .railway
                .locomotives
                .iter()
                .all(|train| train.speed_mm_per_tick > 0)
    });
    let locks = &moving.state.railway.locks;
    assert_eq!(locks.len(), 21);
    assert_eq!(passenger_locks(&moving.state).len(), 18);
    let stop = server.cab_reply(json!({
        "action": "emergency_stop", "run_id": run, "client": "drill-desk"
    }));
    assert_eq!(stop.outcome, Outcome::Applied);
    let stop_id = stop
        .snapshot
        .state
        .emergency_stop_id
        .expect("active stop ID");
    assert_eq!(
        stop.snapshot.state.emergency_stop,
        Some(EmergencyStopState::Stopping)
    );
    assert_eq!(&stop.snapshot.state.railway.locks, locks);
    assert!(
        stop.snapshot
            .state
            .leases
            .values()
            .all(|lease| lease.requested_speed_mm_per_tick == 0)
    );

    let reset = |stop_id| {
        server.cab_reply(json!({
            "action": "reset_emergency_stop", "run_id": run, "client": "drill-desk",
            "stop_id": stop_id
        }))
    };
    assert_eq!(reset(stop_id).outcome, Outcome::Unreconciled);
    cab.expect("M0AS4<;>V0");
    cab.send("M0AS4<;>V101\n");
    cab.expect("HMEmergency stop is active");

    let stopped = server.wait_for(|snapshot| {
        snapshot.state.emergency_stop == Some(EmergencyStopState::StandstillVerified)
    });
    assert_eq!(stopped.state.emergency_stop_id, Some(stop_id));
    assert_eq!(&stopped.state.railway.locks, locks);
    assert!(
        stopped
            .state
            .railway
            .locomotives
            .iter()
            .all(|train| train.speed_mm_per_tick == 0)
    );
    assert_eq!(stopped.state.leases[PASSENGER].owner, Owner::Manual);
    assert_eq!(reset(stop_id + 1).outcome, Outcome::NoAuthority);
    cab.send("M0AS4<;>V101\n");
    cab.expect("HMEmergency stop is active");
    thread::sleep(Duration::from_millis(200));
    let held = server.state();
    assert_eq!(held.state.emergency_stop, stopped.state.emergency_stop);
    assert_eq!(
        held.state.railway.locomotives,
        stopped.state.railway.locomotives
    );
    assert_eq!(&held.state.railway.locks, locks);
    assert!(
        held.state
            .leases
            .values()
            .all(|lease| lease.requested_speed_mm_per_tick == 0)
    );

    let cleared = reset(stop_id);
    assert_eq!(cleared.outcome, Outcome::Applied);
    assert_eq!(cleared.snapshot.state.emergency_stop, None);
    assert_eq!(
        cleared.snapshot.state.railway.locomotives,
        stopped.state.railway.locomotives
    );
    assert_eq!(&cleared.snapshot.state.railway.locks, locks);
    cab.send("M0AS4<;>V101\n");
    cab.expect("M0AS4<;>V101");
    server.wait_for(|snapshot| passenger(&snapshot.state).speed_mm_per_tick == 480);
    cab.send("M0-S4<;>r\n");
    cab.expect("M0-S4<;>");
    let completed = server.wait_for(|snapshot| snapshot.status == "complete");
    assert!(completed.state.railway.locks.is_empty());

    let recording = server.request("/api/replay", None);
    let mut report: HandoverReport = serde_json::from_slice(&recording).expect("decode recording");
    let latch = report
        .scenario
        .events
        .iter()
        .position(|event| matches!(event, HandoverEvent::EmergencyStop {}))
        .expect("record the emergency stop");
    let stop_commands = &report.steps[latch].commands;
    assert_eq!(stop_commands.len(), 2);
    for locomotive in ["shunter", PASSENGER] {
        assert!(stop_commands.contains(&ShuntingCommand::SetSpeed {
            locomotive: locomotive.to_owned(),
            speed_mm_per_tick: 0,
        }));
    }
    let while_latched = report.scenario.events[latch..]
        .iter()
        .zip(&report.steps[latch..])
        .take_while(|(_, step)| step.state.emergency_stop.is_some())
        .collect::<Vec<_>>();
    assert!(
        while_latched
            .iter()
            .all(|(_, step)| &step.state.railway.locks == locks)
    );
    assert_eq!(
        while_latched
            .iter()
            .filter(|(event, _)| matches!(event, HandoverEvent::Tick {}))
            .take(4)
            .map(|(_, step)| passenger(&step.state).speed_mm_per_tick)
            .collect::<Vec<_>>(),
        [360, 240, 120, 0]
    );
    assert_eq!(
        while_latched
            .iter()
            .filter_map(|(event, step)| match event {
                HandoverEvent::ManualSpeed { locomotive, .. } if locomotive == PASSENGER =>
                    step.outcome,
                _ => None,
            })
            .collect::<Vec<_>>(),
        [Outcome::EmergencyStopActive, Outcome::EmergencyStopActive]
    );

    let replayed = replay(&recording);
    assert!(
        replayed.status.success(),
        "{}",
        String::from_utf8_lossy(&replayed.stderr)
    );
    assert_eq!(replayed.stdout, recording);
    report.steps[latch].state.emergency_stop = None;
    let tampered = replay(&serde_json::to_vec(&report).unwrap());
    assert!(!tampered.status.success());
    assert!(String::from_utf8_lossy(&tampered.stderr).contains("replay mismatch"));
}

#[test]
fn incomplete_installation_cannot_fall_back_to_the_checkout_braking_profile() {
    let installation = ScratchDirectory::new();
    let profile = "tests/fixtures/maryport-braking-profile.json";
    let installed = installation.0.join(profile);
    fs::create_dir_all(installed.parent().unwrap()).unwrap();
    let command = || {
        let mut command = server_command(None);
        command
            .current_dir(&installation.0)
            .args(["--braking-profile", profile]);
        command
    };

    assert_startup_failed(command(), &format!("cannot open {profile}"));
    fs::copy(profile, installed).unwrap();
    let server = Server::start(command());
    let state: Value = serde_json::from_slice(&server.request("/api/state", None)).unwrap();
    assert_eq!(state["braking_pilot"], true);
}

#[test]
fn maryport_rejects_a_zero_braking_rate_before_startup() {
    let scratch = ScratchDirectory::new();
    let profile = scratch.0.join("braking.json");
    fs::write(
        &profile,
        br#"{"acceleration_mm_per_tick_squared":100,"braking_mm_per_tick_squared":0}"#,
    )
    .unwrap();
    let mut command = server_command(None);
    command.arg("--braking-profile").arg(&profile);
    assert_startup_failed(command, "acceleration and braking must both be positive");
}

#[test]
fn maryport_restart_requires_new_feedback_and_a_new_cab_lease() {
    let scratch = ScratchDirectory::new();
    let checkpoint = scratch.0.join("checkpoint.json");
    let mut command = server_command(None);
    command.arg("--new-checkpoint").arg(&checkpoint);
    let server = Server::start(command);
    let run = server.state().run_id;
    assert_eq!(server.command(run, "start_drill"), Outcome::Applied);
    server.wait_for(|snapshot| {
        snapshot.state.detector_hold.is_some()
            && snapshot.state.railway.locomotives.iter().all(|train| {
                train.speed_mm_per_tick == 0
                    && (train.id != "shunter" || train.active_route.is_none())
            })
    });

    let mut cab = Cab::connect(server.withrottle);
    cab.expect("VN2.0");
    cab.send("NRestart cab\nHUrestart-test\nM0+S4<;>Epassenger\n");
    cab.expect("M0+S4<;>");
    cab.expect("M0AS4<;>V0");
    assert_eq!(server.command(run, "restore_feedback"), Outcome::Applied);
    let before = server.state();
    assert_eq!(before.state.leases[PASSENGER].owner, Owner::Manual);
    assert!(!before.state.recovery_required);
    assert_eq!(
        before.state.detector_hold.as_ref().unwrap().status,
        DetectorStatus::AwaitingAcknowledgement
    );
    let stopped = passenger(&before.state);
    assert_eq!(stopped.block, "up-east");
    assert_eq!(stopped.position_mm, 969);
    let locks = passenger_locks(&before.state);
    assert_eq!(locks.len(), 18);
    assert!(locks.contains_key("block:up-ne-liftout"));
    assert_checkpoint_startup_failed(&checkpoint, "cannot open Maryport checkpoint");

    let mut forged: Value =
        serde_json::from_slice(&fs::read(&checkpoint).expect("read saved checkpoint"))
            .expect("decode saved checkpoint");
    let final_step = forged["recording"]["steps"]
        .as_array_mut()
        .unwrap()
        .last_mut()
        .unwrap();
    assert!(
        final_step["state"]["railway"]["locks"]
            .as_object_mut()
            .unwrap()
            .remove("block:up-ne-liftout")
            .is_some()
    );
    let forged_checkpoint = scratch.0.join("forged.json");
    fs::write(&forged_checkpoint, serde_json::to_vec(&forged).unwrap()).unwrap();
    assert_checkpoint_startup_failed(&forged_checkpoint, "cannot verify the latest committed");
    let refused = replay(&serde_json::to_vec(&forged["recording"]).unwrap());
    assert!(!refused.status.success());
    assert!(refused.stdout.is_empty());

    // Even two identical files must pass semantic replay before serving a cab.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let state = scratch.0.join("state");
        let root = state.join("model-railway-control/maryport");
        let journal = forged_checkpoint.canonicalize().unwrap();
        let record = root.join(journal.strip_prefix("/").unwrap());
        fs::create_dir_all(record.parent().unwrap()).unwrap();
        fs::copy(&journal, &record).unwrap();
        fs::set_permissions(&record, fs::Permissions::from_mode(0o600)).unwrap();
        let mut command = server_command(Some(&journal));
        command.env("XDG_STATE_HOME", state);
        assert_startup_failed(command, "recording diverges");
    }

    // Kill the process while the original throttle connection still holds its lease.
    drop(server);
    drop(cab);
    let server = Server::spawn_with_checkpoint(Some(&checkpoint));
    let recovered = server.state();
    assert_ne!(recovered.run_id, run);
    assert_eq!(recovered.status, "running");
    assert!(recovered.state.recovery_required);
    assert_eq!(recovered.state.railway, before.state.railway);
    assert_eq!(recovered.state.leases[PASSENGER].owner, Owner::Automation);
    assert!(recovered.state.leases[PASSENGER].epoch > before.state.leases[PASSENGER].epoch);
    assert_eq!(
        recovered.state.leases[PASSENGER].requested_speed_mm_per_tick,
        0
    );
    assert_eq!(
        recovered.state.detector_hold.as_ref().unwrap().status,
        DetectorStatus::Unknown
    );

    let stale = json!({"action":"restore_feedback", "run_id":run, "client":"drill-desk"});
    let stale = server.request_with_status("/api/cab", Some(&stale.to_string()), 409);
    let stale: Value = serde_json::from_slice(&stale).unwrap();
    assert_eq!(
        stale["error"],
        "This session has changed. Reload the cab state."
    );

    let run = recovered.run_id;
    assert_eq!(
        server.command(run, "acknowledge_detector"),
        Outcome::Unreconciled
    );
    let mut cab = Cab::connect(server.withrottle);
    cab.expect("VN2.0");
    cab.send("NRestart cab\nHUrestart-test\nM0AS4<;>V126\n");
    cab.expect("HMNo locomotive selected");
    cab.send("M0+S4<;>Epassenger\n");
    cab.read_until(
        |line| line.starts_with("HM"),
        "acquisition denied during recovery",
    );

    assert_eq!(server.command(run, "restore_feedback"), Outcome::Applied);
    cab.send("M0+S4<;>S4\n");
    cab.read_until(
        |line| line.starts_with("HM"),
        "acquisition denied before acknowledgement",
    );
    thread::sleep(Duration::from_millis(270));
    let fresh = server.state();
    assert!(fresh.state.recovery_required);
    assert_eq!(fresh.state.railway, before.state.railway);
    assert_eq!(
        fresh.state.detector_hold.as_ref().unwrap().status,
        DetectorStatus::AwaitingAcknowledgement
    );

    drop(server);
    drop(cab);
    let server = Server::spawn_with_checkpoint(Some(&checkpoint));
    let recovered_again = server.state();
    let run = recovered_again.run_id;
    assert_ne!(run, recovered.run_id);
    assert!(recovered_again.state.recovery_required);
    assert_eq!(recovered_again.state.railway, before.state.railway);
    assert_eq!(
        recovered_again.state.detector_hold.as_ref().unwrap().status,
        DetectorStatus::Unknown
    );
    assert_eq!(
        server.command(run, "acknowledge_detector"),
        Outcome::Unreconciled
    );
    assert_eq!(server.command(run, "restore_feedback"), Outcome::Applied);
    assert_eq!(
        server.command(run, "acknowledge_detector"),
        Outcome::Applied
    );
    let resumed = server.wait_for(|snapshot| {
        !snapshot.state.recovery_required && passenger(&snapshot.state).speed_mm_per_tick > 0
    });
    assert_eq!(passenger_locks(&resumed.state), locks);
    let mut cab = Cab::connect(server.withrottle);
    cab.expect("VN2.0");
    cab.send("NRestart cab\nHUrestart-test\nM0+S4<;>S4\n");
    cab.expect("M0+S4<;>");
    cab.expect("M0AS4<;>V126");
    let manual = server.state();
    assert_eq!(manual.state.leases[PASSENGER].owner, Owner::Manual);
    assert!(manual.state.leases[PASSENGER].epoch > recovered_again.state.leases[PASSENGER].epoch);
    cab.send("M0-S4<;>r\n");
    cab.expect("M0-S4<;>");
    let complete = server.wait_for(|snapshot| snapshot.status == "complete");
    assert_eq!(passenger(&complete.state).block, "down-platform");
    assert!(!checkpoint.exists());

    let recording = server.request("/api/replay", None);
    let report: HandoverReport = serde_json::from_slice(&recording).expect("decode recording");
    let restarts = report
        .scenario
        .events
        .iter()
        .enumerate()
        .filter_map(|(index, event)| {
            matches!(event, HandoverEvent::RestartRecovery { block } if block == LIFT_OUT)
                .then_some(index)
        })
        .collect::<Vec<_>>();
    assert_eq!(restarts.len(), 2);
    for &index in &restarts {
        let restart = &report.steps[index];
        assert_eq!(restart.outcome, Some(Outcome::Applied));
        assert!(restart.state.recovery_required);
        assert_eq!(restart.state.railway, before.state.railway);
    }
    let acquisitions = report
        .scenario
        .events
        .iter()
        .zip(&report.steps)
        .skip(restarts[0])
        .filter_map(|(event, step)| match event {
            HandoverEvent::Acquire { locomotive, .. } if locomotive == PASSENGER => step.outcome,
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        acquisitions,
        [
            Outcome::NoAuthority,
            Outcome::NoAuthority,
            Outcome::Acquired
        ]
    );
    let replayed = replay(&recording);
    assert!(
        replayed.status.success(),
        "{}",
        String::from_utf8_lossy(&replayed.stderr)
    );
    assert_eq!(replayed.stdout, recording);
}

#[test]
fn maryport_siding_restart_preserves_authority_and_requires_fresh_occupied_feedback() {
    const SIDING: &str = "goods-siding";
    const ENTRY: &str = "shunt-to-siding";
    const ACKNOWLEDGE: &str = "acknowledge_siding_recovery";
    const RESTORE: &str = "restore_siding_feedback";

    let scratch = ScratchDirectory::new();
    let checkpoint = scratch.0.join("siding-checkpoint.json");
    let command = |flag: &str| {
        let mut command = server_command(None);
        command.args(["--siding-restart-drill", flag]);
        command.arg(&checkpoint);
        command
    };
    let server = Server::start(command("--new-checkpoint"));
    let run = server.state().run_id;
    assert_eq!(server.command(run, "start_drill"), Outcome::Applied);
    server.wait_for(|snapshot| {
        snapshot
            .state
            .siding_detector
            .as_ref()
            .is_some_and(|sample| sample.disagreement)
            && passenger(&snapshot.state).active_route.is_some()
            && checkpoint.exists()
    });
    assert_eq!(server.command(run, RESTORE), Outcome::Unreconciled);
    drop(server);

    let mut saved: Value = serde_json::from_slice(&fs::read(&checkpoint).expect("read checkpoint"))
        .expect("decode checkpoint");
    let saved_recording: HandoverReport =
        serde_json::from_value(saved["recording"].take()).expect("decode saved recording");
    let saved = &saved_recording
        .steps
        .last()
        .expect("saved operations")
        .state;
    let locks = passenger_locks(saved);
    assert!(!locks.is_empty());
    assert!(passenger(saved).active_route.is_some());
    assert_eq!(shunter(saved).block, "headshunt");
    assert_eq!(shunter(saved).active_route, None);
    assert_eq!(saved.railway.occupancy[SIDING].as_deref(), Some("wagon"));
    let wagon = saved.railway.wagon.as_ref().expect("saved wagon");
    assert_eq!(wagon.block.as_deref(), Some(SIDING));
    assert_eq!(wagon.attached_to, None);

    let server = Server::start(command("--checkpoint"));
    let recovered = server.state();
    assert_ne!(recovered.run_id, run);
    assert_eq!(recovered.status, "running");
    assert!(recovered.state.recovery_required);
    assert_eq!(passenger_locks(&recovered.state), locks);
    assert_eq!(recovered.state.railway.wagon.as_ref(), Some(wagon));
    assert!(recovered.state.leases[PASSENGER].epoch > saved.leases[PASSENGER].epoch);
    assert_eq!(
        recovered.state.leases[PASSENGER].requested_speed_mm_per_tick,
        0
    );

    let run = recovered.run_id;
    assert_eq!(server.command(run, ACKNOWLEDGE), Outcome::Unreconciled);
    assert_eq!(
        server.command(run, "test_stale_siding_feedback"),
        Outcome::Unreconciled
    );
    let stopped = server.wait_for(|snapshot| {
        snapshot
            .state
            .siding_recovery
            .as_ref()
            .is_some_and(|recovery| recovery.standstill_verified)
    });
    let recovery = stopped
        .state
        .siding_recovery
        .as_ref()
        .expect("siding recovery");
    assert!(!recovery.fresh_occupied);
    assert!(stopped.state.recovery_required);
    assert_eq!(passenger(&stopped.state).speed_mm_per_tick, 0);
    assert_eq!(passenger_locks(&stopped.state), locks);
    assert_eq!(server.command(run, ACKNOWLEDGE), Outcome::Unreconciled);
    assert_eq!(server.command(run, RESTORE), Outcome::Applied);
    let fresh = server.state();
    let recovery = fresh
        .state
        .siding_recovery
        .as_ref()
        .expect("acknowledgement pending");
    assert!(recovery.standstill_verified && recovery.fresh_occupied);
    assert!(fresh.state.recovery_required);
    assert_eq!(passenger(&fresh.state).speed_mm_per_tick, 0);
    assert_eq!(passenger_locks(&fresh.state), locks);
    assert_eq!(fresh.state.railway.wagon.as_ref(), Some(wagon));
    assert!(checkpoint.exists());

    // Fresh evidence from this process cannot authorise movement in the next one.
    drop(server);
    let server = Server::start(command("--checkpoint"));
    let recovered_again = server.state();
    assert_ne!(recovered_again.run_id, run);
    assert!(recovered_again.state.recovery_required);
    assert!(
        !recovered_again
            .state
            .siding_recovery
            .as_ref()
            .unwrap()
            .fresh_occupied
    );
    assert_eq!(passenger_locks(&recovered_again.state), locks);
    let run = recovered_again.run_id;
    assert_eq!(server.command(run, ACKNOWLEDGE), Outcome::Unreconciled);
    assert_eq!(server.command(run, RESTORE), Outcome::Applied);
    server.wait_for(|snapshot| {
        snapshot
            .state
            .siding_recovery
            .as_ref()
            .is_some_and(|recovery| recovery.standstill_verified)
    });
    assert_eq!(server.command(run, ACKNOWLEDGE), Outcome::Applied);
    let complete = server.wait_for(|snapshot| snapshot.status == "complete");
    assert!(!complete.state.recovery_required);
    assert!(complete.state.siding_recovery.is_none());
    assert_eq!(complete.state.railway.wagon.as_ref(), Some(wagon));
    assert_eq!(
        complete.state.railway.occupancy[SIDING].as_deref(),
        Some("wagon")
    );
    assert_eq!(passenger(&complete.state).block, "down-platform");
    assert_eq!(passenger(&complete.state).speed_mm_per_tick, 0);
    assert!(complete.state.railway.locks.is_empty());
    assert!(!checkpoint.exists());

    let recording = server.request("/api/replay", None);
    let mut report: HandoverReport = serde_json::from_slice(&recording).expect("decode recording");
    let applied_indices = |matches_event: fn(&HandoverEvent) -> bool| {
        report
            .scenario
            .events
            .iter()
            .zip(&report.steps)
            .enumerate()
            .filter_map(|(index, (event, step))| {
                (matches_event(event) && step.outcome == Some(Outcome::Applied)).then_some(index)
            })
            .collect::<Vec<_>>()
    };
    let restarts = applied_indices(
        |event| matches!(event, HandoverEvent::RestartRecovery { block } if block == SIDING),
    );
    assert_eq!(restarts.len(), 2);
    let acknowledgements = applied_indices(
        |event| matches!(event, HandoverEvent::AcknowledgeDetector { block } if block == SIDING),
    );
    assert_eq!(acknowledgements.len(), 1);
    let acknowledged_at = acknowledgements[0];
    assert!(restarts[0] < restarts[1] && restarts[1] < acknowledged_at);
    for &restart_at in &restarts {
        let restart = &report.steps[restart_at].state;
        let recovery = restart.siding_recovery.as_ref().expect("recorded restart");
        assert!(!recovery.standstill_verified);
        assert!(!recovery.fresh_occupied);
        assert_eq!(restart.railway, report.steps[restart_at - 1].state.railway);
    }
    for step in &report.steps[restarts[0]..acknowledged_at] {
        assert!(step.state.recovery_required);
        assert_eq!(step.state.leases[PASSENGER].requested_speed_mm_per_tick, 0);
        assert_eq!(passenger_locks(&step.state), locks);
        assert_eq!(step.state.railway.wagon.as_ref(), Some(wagon));
        assert_eq!(
            step.state.railway.occupancy[SIDING].as_deref(),
            Some("wagon")
        );
    }
    let samples = report
        .scenario
        .events
        .iter()
        .zip(&report.steps)
        .filter_map(|(event, step)| match event {
            HandoverEvent::SidingDetectorSample {
                block,
                reported,
                sample_id,
            } if block == SIDING => {
                Some((*reported, *sample_id, step.outcome.expect("sample outcome")))
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        samples,
        [
            (SidingDetectorOccupancy::Clear, 1, Outcome::Applied),
            (SidingDetectorOccupancy::Occupied, 1, Outcome::Unreconciled),
            (SidingDetectorOccupancy::Occupied, 2, Outcome::Applied),
            (SidingDetectorOccupancy::Occupied, 3, Outcome::Applied),
        ]
    );
    let resumed = &report.steps[acknowledged_at..];
    assert!(resumed.iter().any(|step| {
        step.route_decisions.iter().any(|decision| {
            decision.locomotive == SHUNTER
                && decision.route.as_deref() == Some(ENTRY)
                && decision.result == ShuntingResult::BlockOccupied
        })
    }));
    assert!(resumed.iter().any(|step| {
        passenger(&step.state).speed_mm_per_tick > 0 && passenger_locks(&step.state) == locks
    }));

    let replayed = replay(&recording);
    assert!(
        replayed.status.success(),
        "{}",
        String::from_utf8_lossy(&replayed.stderr)
    );
    assert_eq!(replayed.stdout, recording);

    report.steps[restarts[0]]
        .state
        .railway
        .occupancy
        .insert(SIDING.to_owned(), None);
    let forged = replay(&serde_json::to_vec(&report).expect("encode forged restart occupancy"));
    assert!(!forged.status.success());
    assert!(String::from_utf8_lossy(&forged.stderr).contains("replay mismatch"));
}

#[test]
fn maryport_siding_restart_requires_a_checkpoint() {
    let mut command = server_command(None);
    command.arg("--siding-restart-drill");
    assert_startup_failed(
        command,
        "--siding-restart-drill requires --checkpoint <file>",
    );
}

#[test]
fn maryport_rejects_an_unreadable_restart_checkpoint() {
    let scratch = ScratchDirectory::new();
    let checkpoint = scratch.0.join("checkpoint.json");
    let corrupt = b"{\"version\":1,\"recording\":";
    fs::write(&checkpoint, corrupt).unwrap();
    assert_checkpoint_startup_failed(&checkpoint, "cannot read Maryport checkpoint");
    assert_eq!(fs::read(checkpoint).unwrap(), corrupt);
}

fn assert_checkpoint_startup_failed(checkpoint: &Path, expected: &str) {
    assert_startup_failed(server_command(Some(checkpoint)), expected);
}

fn assert_startup_failed(mut command: Command, expected: &str) {
    let mut process = ServerProcess(
        command
            .stderr(Stdio::piped())
            .spawn()
            .expect("attempt Maryport startup"),
    );
    let deadline = Instant::now() + TIMEOUT;
    let status = loop {
        if let Some(status) = process.0.try_wait().expect("poll Maryport startup") {
            break status;
        }
        assert!(Instant::now() < deadline, "Maryport startup did not exit");
        thread::sleep(Duration::from_millis(10));
    };
    let mut stdout = String::new();
    process
        .0
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut stdout)
        .unwrap();
    let mut stderr = String::new();
    process
        .0
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut stderr)
        .unwrap();
    assert!(!status.success(), "Maryport startup did not fail");
    assert!(stderr.contains(expected), "{stderr}");
    assert!(!stdout.contains("Live Maryport at "), "{stdout}");
}
