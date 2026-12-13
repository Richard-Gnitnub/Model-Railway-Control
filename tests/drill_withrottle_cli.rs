use std::collections::BTreeMap;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use model_railway_control::{
    handover::{
        DetectorHold, DetectorStatus, HandoverEvent, HandoverReport, HandoverState, Outcome, Owner,
    },
    passing_loop::RouteLock,
    shunting::ShuntingObservation,
};
use serde::Deserialize;
use serde_json::json;

const BINARY: &str = env!("CARGO_BIN_EXE_model-railway-control");
const TIMEOUT: Duration = Duration::from_secs(3);
const PASSENGER: &str = "passenger";
const LIFT_OUT: &str = "up-ne-liftout";

struct ServerProcess(Child);

impl Drop for ServerProcess {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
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
}

impl Server {
    fn spawn() -> Self {
        let display = Path::new(env!("CARGO_MANIFEST_DIR")).join("tools/tv-display/monitor.html");
        let mut process = ServerProcess(
            Command::new(BINARY)
                .arg("serve-maryport")
                .arg(display)
                .args(["127.0.0.1:0", "90", "127.0.0.1:0"])
                .stdout(Stdio::piped())
                .spawn()
                .expect("start Maryport with WiThrottle"),
        );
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
            response.starts_with(b"HTTP/1.1 200 OK\r\n"),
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
        #[derive(Deserialize)]
        struct Reply {
            outcome: Outcome,
        }
        let body = json!({"action":action, "run_id":run_id, "client":"drill-desk"}).to_string();
        serde_json::from_slice::<Reply>(&self.request("/api/cab", Some(&body)))
            .expect("decode cab outcome")
            .outcome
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
