use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

const WAIT: Duration = Duration::from_secs(3);
const NORMAL_AT_ORIGIN: &[u8] = b"<p1 A><Q 12><q 13><q 14><Q 15><Q 21><q 22>";
const REVERSE_AT_ORIGIN: &[u8] = b"<p1 A><Q 12><q 13><q 14><Q 15><q 21><Q 22>";

fn configuration(endpoint: SocketAddr, max_run_ms: u64) -> Value {
    json!({
        "endpoint": endpoint.to_string(),
        "timeout_ms": 200,
        "poll_ms": 20,
        "max_run_ms": max_run_ms,
        "max_feedback_age_ms": 2500,
        "track": "A",
        "blocks": [
            { "block": "approach", "sensor": 12, "occupied_when_active": true },
            { "block": "point-zone", "sensor": 13, "occupied_when_active": true },
            { "block": "west", "sensor": 14, "occupied_when_active": true },
            { "block": "east", "sensor": 15, "occupied_when_active": true }
        ],
        "points": [{ "id": 31, "normal": 21, "reverse": 22 }],
        "cabs": [
            { "id": "A", "address": 3, "max_step": 5 },
            { "id": "B", "address": 4, "max_step": 5 }
        ],
        "routes": [
            { "id": "A-out", "blocks": ["approach", "point-zone", "west"], "turnout": 31,
              "position": "reverse", "direction": "forward" },
            { "id": "B-in", "blocks": ["east", "point-zone", "approach"], "turnout": 31,
              "position": "normal", "direction": "forward" }
        ]
    })
}

struct ConfigFile(PathBuf);

impl ConfigFile {
    fn new(config: &Value) -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "mrc-live-bench-{}-{}.json",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        serde_json::to_writer(&mut file, config).unwrap();
        Self(path)
    }
}

impl Drop for ConfigFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

struct Bench {
    child: Child,
    input: Option<ChildStdin>,
    records: Receiver<Value>,
    listener: TcpListener,
    _config: ConfigFile,
}

impl Bench {
    fn start(max_run_ms: u64) -> Self {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let config = ConfigFile::new(&configuration(listener.local_addr().unwrap(), max_run_ms));
        let mut child = Command::new(env!("CARGO_BIN_EXE_model-railway-control"))
            .arg("bench-dcc-ex")
            .arg(&config.0)
            .arg("--enable-control")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let input = child.stdin.take().unwrap();
        let output = BufReader::new(child.stdout.take().unwrap());
        let (tx, records) = mpsc::channel();
        thread::spawn(move || {
            for line in output.lines() {
                let line = line.unwrap();
                let value = serde_json::from_str::<Value>(&line)
                    .unwrap_or_else(|error| panic!("invalid bench record {line:?}: {error}"));
                if tx.send(value).is_err() {
                    break;
                }
            }
        });
        Self {
            child,
            input: Some(input),
            records,
            listener,
            _config: config,
        }
    }

    fn accept(&self) -> Station {
        let deadline = Instant::now() + WAIT;
        loop {
            match self.listener.accept() {
                Ok((peer, _)) => return Station::new(peer),
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    assert!(
                        Instant::now() < deadline,
                        "bench did not connect to loopback"
                    );
                    thread::sleep(Duration::from_millis(5));
                }
                Err(error) => panic!("failed accepting bench connection: {error}"),
            }
        }
    }

    fn request(&mut self, intent: Value) {
        let input = self.input.as_mut().unwrap();
        serde_json::to_writer(&mut *input, &intent).unwrap();
        writeln!(input).unwrap();
        input.flush().unwrap();
    }

    fn decided(&mut self, intent: Value, accepted: bool) -> Value {
        self.request(intent.clone());
        let value = self.until("control decision", |value| value["intent"] == intent);
        assert_eq!(
            value["error"].is_null(),
            accepted,
            "unexpected outcome for {intent}: {value}"
        );
        value
    }

    fn until(&self, description: &str, mut predicate: impl FnMut(&Value) -> bool) -> Value {
        let deadline = Instant::now() + WAIT;
        let mut last = None;
        loop {
            let wait = deadline.saturating_duration_since(Instant::now());
            assert!(
                !wait.is_zero(),
                "waiting for {description}; last record: {last:?}"
            );
            let value = self.records.recv_timeout(wait).unwrap_or_else(|error| {
                panic!("waiting for {description}: {error}; last record: {last:?}")
            });
            if predicate(&value) {
                return value;
            }
            last = Some(value);
        }
    }

    fn wait_for_exit(&mut self) {
        let deadline = Instant::now() + WAIT;
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                assert!(status.success(), "bench failed to exit normally: {status}");
                break;
            }
            assert!(Instant::now() < deadline, "bench failed to exit");
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn quit(&mut self) -> Value {
        let result = self.decided(json!({"type":"quit"}), true);
        self.wait_for_exit();
        result
    }
}

fn phase(record: &Value) -> Option<&str> {
    record["state"]["authority"]["phase"].as_str()
}

fn assert_a_holds_route(record: &Value) {
    let authority = &record["state"]["authority"];
    assert_eq!(authority["route"], "A-out");
    assert_eq!(authority["locomotive"], "A");
    let locks = authority["locks"].as_object().unwrap();
    assert_eq!(
        locks.len(),
        4,
        "three route blocks plus the point: {locks:?}"
    );
    for name in ["block:approach", "block:point-zone", "block:west"] {
        assert!(locks.contains_key(name), "missing {name}: {locks:?}");
    }
    for owner in locks.values() {
        assert_eq!(owner["locomotive"], "A");
        assert_eq!(owner["route"], "A-out");
    }
}

fn wait_for_position(bench: &Bench, position: &str) {
    bench.until("physical end sensors", |value| {
        value["state"]["feedback"]["points"]["31"] == position
            && value["state"]["feedback"]["occupancy"]["approach"] == "occupied"
    });
}

fn reserve_a(bench: &mut Bench, accepted: bool) -> Value {
    bench.decided(
        json!({"type":"reserve","locomotive":"A","route":"A-out"}),
        accepted,
    )
}

fn start_a(bench: &mut Bench, step: u8, accepted: bool) -> Value {
    bench.decided(json!({"type":"start","step":step}), accepted)
}

#[test]
fn route_authority_gates_native_control_and_holds_through_a_destination_pulse() {
    let mut bench = Bench::start(8000);
    let mut station = bench.accept();
    station.report(NORMAL_AT_ORIGIN);
    wait_for_position(&bench, "normal");
    reserve_a(&mut bench, false);
    bench.decided(json!({"type":"reconcile"}), true);

    station.report(b"<Q 14>");
    bench.until("occupied destination", |value| {
        value["state"]["feedback"]["occupancy"]["west"] == "occupied"
    });
    reserve_a(&mut bench, false);
    station.report(b"<q 14>");
    bench.until("clear destination", |value| {
        value["state"]["feedback"]["occupancy"]["west"] == "clear"
    });

    let reservation = reserve_a(&mut bench, true);
    assert_eq!(phase(&reservation), Some("reserved"));
    assert_a_holds_route(&reservation);
    station.expect_control("<T 31 1>");
    let refusal = bench.decided(
        json!({"type":"reserve","locomotive":"B","route":"B-in"}),
        false,
    );
    assert_a_holds_route(&refusal);
    start_a(&mut bench, 4, false);

    station.report(b"<H 31 1><q 21>");
    bench.until("actuator report recorded separately", |value| {
        value["events"].as_array().is_some_and(|events| {
            events
                .iter()
                .any(|event| event["type"] == "turnout_reported")
        })
    });
    start_a(&mut bench, 4, false);
    station.report(b"<Q 22>");
    wait_for_position(&bench, "reverse");
    start_a(&mut bench, 6, false);
    let movement = start_a(&mut bench, 4, true);
    assert_eq!(phase(&movement), Some("moving"));
    assert_a_holds_route(&movement);
    station.expect_control("<t 3 4 1>");
    start_a(&mut bench, 4, false);

    station.report(b"<l 3 0 128 0>");
    bench.decided(json!({"type":"release_stopped"}), false);
    station.report(b"<Q 14><q 14>");
    station.expect_control("<t 3 0 1>");
    let service_stop = bench.until("stop on brief destination occupancy", |value| {
        phase(value) == Some("stopping")
    });
    assert_a_holds_route(&service_stop);
    bench.decided(json!({"type":"release_stopped"}), false);

    station.report(b"<Q 13><q 12><Q 14>");
    bench.until("tail still in the point zone", |value| {
        value["state"]["feedback"]["occupancy"]["point-zone"] == "occupied"
            && value["state"]["feedback"]["occupancy"]["west"] == "occupied"
    });
    bench.decided(json!({"type":"release_stopped"}), false);
    station.report(b"<q 13>");
    bench.until("destination containment", |value| {
        value["state"]["feedback"]["occupancy"]["point-zone"] == "clear"
            && value["state"]["feedback"]["occupancy"]["west"] == "occupied"
    });
    let release = bench.decided(json!({"type":"release_stopped"}), true);
    assert!(phase(&release).is_none());
    assert_eq!(release["state"]["authority"]["locks"], json!({}));
    bench.quit();
    station.assert_queries_only_until_closed();
}

#[test]
fn power_loss_and_reconnect_preserve_authority_until_physical_reconciliation() {
    let mut bench = Bench::start(8000);
    let mut first = bench.accept();
    first.report(REVERSE_AT_ORIGIN);
    wait_for_position(&bench, "reverse");
    bench.decided(json!({"type":"reconcile"}), true);
    reserve_a(&mut bench, true);
    start_a(&mut bench, 3, true);
    first.expect_control("<t 3 3 1>");

    // Fresh-looking frames after a power interruption cannot preserve existing authority
    // to move, even when all those frames arrive in one TCP read.
    first.report(b"<p0 A><p1 A><Q 12><q 13><q 14><Q 15><q 21><Q 22>");
    first.expect_control("<!>");
    let fault = bench.until("power loss fault", |value| phase(value) == Some("faulted"));
    assert_a_holds_route(&fault);
    start_a(&mut bench, 3, false);
    bench.decided(json!({"type":"reconcile"}), false);

    first.peer.shutdown(Shutdown::Write).unwrap();
    let disconnected = bench.until("connection ended", |value| {
        value["state"]["connected"] == false
    });
    assert_a_holds_route(&disconnected);
    bench.decided(json!({"type":"reconnect"}), true);
    let mut second = bench.accept();
    first.assert_queries_only_until_closed();
    let refusal = bench.decided(json!({"type":"release_stopped"}), false);
    assert_a_holds_route(&refusal);

    second.report(REVERSE_AT_ORIGIN);
    wait_for_position(&bench, "reverse");
    let released = bench.decided(json!({"type":"release_stopped"}), true);
    assert_eq!(released["state"]["authority"]["reconciled"], false);
    reserve_a(&mut bench, false);
    bench.decided(json!({"type":"reconcile"}), true);
    reserve_a(&mut bench, true);
    start_a(&mut bench, 2, true);
    second.expect_control("<t 3 2 1>");
    let exit = bench.quit();
    second.expect_control("<!>");
    assert_a_holds_route(&exit);
    second.assert_queries_only_until_closed();
}

#[test]
fn reaching_the_run_limit_trips_the_controller_without_an_operator_input() {
    let mut bench = Bench::start(250);
    let mut station = bench.accept();
    station.report(REVERSE_AT_ORIGIN);
    wait_for_position(&bench, "reverse");
    bench.decided(json!({"type":"reconcile"}), true);
    reserve_a(&mut bench, true);
    start_a(&mut bench, 2, true);
    station.expect_control("<t 3 2 1>");
    station.expect_control("<!>");
    let fault = bench.until("movement deadline", |value| phase(value) == Some("faulted"));
    assert_a_holds_route(&fault);
    start_a(&mut bench, 2, false);
    bench.quit();
    station.assert_queries_only_until_closed();
}

#[test]
fn a_transmitted_service_stop_does_not_cancel_the_movement_deadline() {
    let mut bench = Bench::start(900);
    let mut station = bench.accept();
    station.report(REVERSE_AT_ORIGIN);
    wait_for_position(&bench, "reverse");
    bench.decided(json!({"type":"reconcile"}), true);
    reserve_a(&mut bench, true);
    start_a(&mut bench, 2, true);
    station.expect_control("<t 3 2 1>");
    station.report(b"<Q 13><q 12><Q 14>");
    station.expect_control("<t 3 0 1>");
    let stopping = bench.until("destination stop sent", |value| {
        phase(value) == Some("stopping")
    });
    assert_a_holds_route(&stopping);

    // Even a cab report showing zero says nothing about the consist physically stopping.
    station.report(b"<l 3 0 128 0>");
    station.expect_control("<!>");
    let fault = bench.until("unconfirmed stop at the deadline", |value| {
        phase(value) == Some("faulted")
            && value["state"]["fault"]
                .as_str()
                .is_some_and(|fault| fault.contains("time limit"))
    });
    assert_a_holds_route(&fault);
    bench.quit();
    station.assert_queries_only_until_closed();
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Station {
    peer: TcpStream,
    requests: Receiver<String>,
}

impl Station {
    fn new(peer: TcpStream) -> Self {
        let mut reader = BufReader::new(peer.try_clone().unwrap());
        let (tx, requests) = mpsc::channel();
        thread::spawn(move || {
            let mut raw = [0];
            let mut frame = String::new();
            while reader.read_exact(&mut raw).is_ok() {
                frame.push(char::from(raw[0]));
                if raw[0] == b'>' && tx.send(std::mem::take(&mut frame)).is_err() {
                    break;
                }
            }
        });
        Self { peer, requests }
    }

    fn report(&mut self, frames: &[u8]) {
        self.peer.write_all(frames).unwrap();
    }

    fn expect_control(&self, expected: &str) {
        let deadline = Instant::now() + WAIT;
        loop {
            let wait = deadline.saturating_duration_since(Instant::now());
            assert!(!wait.is_zero(), "missing DCC-EX command {expected}");
            let actual = self.requests.recv_timeout(wait).unwrap();
            if actual != "<s>" && actual != "<Q>" {
                assert_eq!(actual, expected);
                break;
            }
        }
    }

    fn assert_queries_only_until_closed(&self) {
        let deadline = Instant::now() + WAIT;
        loop {
            let wait = deadline.saturating_duration_since(Instant::now());
            assert!(!wait.is_zero(), "bench did not close native socket");
            match self.requests.recv_timeout(wait) {
                Ok(frame) => assert!(frame == "<s>" || frame == "<Q>", "unexpected frame {frame}"),
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(error) => panic!("bench did not close native socket: {error}"),
            }
        }
    }
}
