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
        Self::start_with(|endpoint| configuration(endpoint, max_run_ms))
    }

    fn start_bd4n() -> Self {
        Self::start_with(|endpoint| {
            let mut config = configuration(endpoint, 30000);
            config["timeout_ms"] = json!(1000);
            config["max_feedback_age_ms"] = json!(10000);
            config["blocks"] = json!([]);
            config["bd4n"] = json!({
                "validity_sensor": 90,
                "heartbeat_sensor": 91,
                "blocks": [
                    {"block": "approach", "clear_sensor": 40, "occupied_sensor": 41},
                    {"block": "point-zone", "clear_sensor": 42, "occupied_sensor": 43},
                    {"block": "west", "clear_sensor": 44, "occupied_sensor": 45},
                    {"block": "east", "clear_sensor": 46, "occupied_sensor": 47}
                ]
            });
            config
        })
    }

    fn start_with(make_config: impl FnOnce(SocketAddr) -> Value) -> Self {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let config = ConfigFile::new(&make_config(listener.local_addr().unwrap()));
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
fn receive_failure_attempts_one_emergency_stop_before_closing_the_writable_socket() {
    for stopping in [false, true] {
        let mut bench = Bench::start(8000);
        let mut station = bench.accept();
        station.report(REVERSE_AT_ORIGIN);
        wait_for_position(&bench, "reverse");
        bench.decided(json!({"type":"reconcile"}), true);
        reserve_a(&mut bench, true);
        start_a(&mut bench, 2, true);
        station.expect_control("<t 3 2 1>");

        if stopping {
            bench.decided(json!({"type":"stop"}), true);
            station.expect_control("<t 3 0 1>");
            // A half-close ends feedback but still permits a stop request.
            station.peer.shutdown(Shutdown::Write).unwrap();
        } else {
            station.report(b"<Q invalid>");
        }
        let fault = bench.until("receive failure", |value| {
            value["state"]["connected"] == false && phase(value) == Some("faulted")
        });
        assert_a_holds_route(&fault);
        assert_eq!(fault["state"]["authority"]["reconciled"], false);
        assert!(fault["state"]["feedback"].is_null());
        let stop = json!({"command":{"type":"emergency_stop"},"error":null});
        assert!(fault["writes"].as_array().unwrap().contains(&stop));
        station.expect_control("<!>");
        station.assert_queries_only_until_closed();
        assert_a_holds_route(&bench.decided(json!({"type":"release_stopped"}), false));
        bench.quit();
    }
}

#[test]
fn incomplete_detector_report_prevents_release_from_cached_clearance() {
    let mut bench = Bench::start(8000);
    let mut station = bench.accept();
    station.report(REVERSE_AT_ORIGIN);
    wait_for_position(&bench, "reverse");
    bench.decided(json!({"type":"reconcile"}), true);
    reserve_a(&mut bench, true);
    start_a(&mut bench, 2, true);
    station.expect_control("<t 3 2 1>");

    // Cached readings suggest containment. A later report is still incomplete.
    station.report(b"<Q 13><q 12><Q 14><q 13><Q 1");
    station.expect_control("<t 3 0 1>");
    bench.until("apparent containment", |value| {
        phase(value) == Some("stopping")
            && value["state"]["feedback"]["occupancy"]["point-zone"] == "clear"
    });
    assert_a_holds_route(&bench.decided(json!({"type":"release_stopped"}), false));
    station.report(b"3>");
    bench.until("point zone occupied", |value| {
        value["state"]["feedback"]["occupancy"]["point-zone"] == "occupied"
    });
    assert_a_holds_route(&bench.decided(json!({"type":"release_stopped"}), false));

    station.report(b"<q 13>");
    bench.until("point zone clear", |value| {
        value["state"]["feedback"]["occupancy"]["point-zone"] == "clear"
    });
    let release = bench.decided(json!({"type":"release_stopped"}), true);
    assert_eq!(release["state"]["authority"]["locks"], json!({}));
    bench.quit();
    station.assert_queries_only_until_closed();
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

#[test]
fn bd4n_broken_feedback_lead_stops_and_holds_route_until_reconciled() {
    let mut bench = Bench::start_bd4n();
    let mut station = bench.accept();
    start_bd4n_movement(&mut bench, &mut station);

    // The west-block clear line opens. Its occupied line is still inactive.
    station.bd4n_poll(false, true);
    station.expect_bd4n_control("<!>", true);
    let fault = bench.until("broken feedback lead withdraws authority", |value| {
        phase(value) == Some("faulted")
    });
    assert_eq!(fault["state"]["feedback"]["occupancy"]["west"], "unknown");
    assert_a_holds_route(&fault);
    let refusal = bench.decided(json!({"type":"release_stopped"}), false);
    assert_a_holds_route(&refusal);

    restore_bd4n_feedback(&bench, &mut station);
    bench.decided(json!({"type":"reconcile"}), false);
    let released = bench.decided(json!({"type":"release_stopped"}), true);
    assert_eq!(released["state"]["authority"]["locks"], json!({}));
    assert_eq!(released["state"]["authority"]["reconciled"], false);
    reserve_a(&mut bench, false);
    bench.decided(json!({"type":"reconcile"}), true);
    assert_a_holds_route(&reserve_a(&mut bench, true));
    bench.quit();
    station.assert_queries_only_until_closed();
}

#[test]
fn bd4n_lost_track_power_stops_and_holds_route_despite_station_power_on() {
    let mut bench = Bench::start_bd4n();
    let mut station = bench.accept();
    start_bd4n_movement(&mut bench, &mut station);

    // The hardware validity line drops even though the station still reports p1 A.
    // Leave any pending status query unanswered to exercise the broadcast path.
    station.report(b"<p1 A><q 90>");
    station.expect_control("<!>");
    let fault = bench.until("independent track power loss", |value| {
        phase(value) == Some("faulted")
            && value["events"].as_array().is_some_and(|events| {
                events.contains(&json!({"type":"sensor","id":90,"active":false}))
            })
    });
    for block in ["approach", "point-zone", "west", "east"] {
        assert_eq!(fault["state"]["feedback"]["occupancy"][block], "unknown");
    }
    assert_a_holds_route(&fault);
    assert_a_holds_route(&bench.decided(json!({"type":"release_stopped"}), false));
    assert_a_holds_route(&start_a(&mut bench, 2, false));
    bench.quit();
    station.assert_queries_only_until_closed();
}

#[test]
fn bd4n_destination_pulse_sends_service_stop_and_broadcasts_cannot_release() {
    let mut bench = Bench::start_bd4n();
    let mut station = bench.accept();
    start_bd4n_movement(&mut bench, &mut station);

    // The west detector asserts briefly between complete replies and then clears.
    station.report(b"<q 44><Q 45><q 45><Q 44>");
    station.expect_control("<t 3 0 1>");
    let stopped = bench.until("service stop on the destination pulse", |value| {
        phase(value) == Some("stopping")
    });
    assert_a_holds_route(&stopped);

    // The broadcasts would suggest containment if used directly for release.
    station.report(b"<q 44><Q 45><q 41><Q 40>");
    let observed = bench.until("unsolicited origin clear assertion", |value| {
        value["events"]
            .as_array()
            .is_some_and(|events| events.contains(&json!({"type":"sensor","id":40,"active":true})))
    });
    assert_eq!(phase(&observed), Some("stopping"));
    let refusal = bench.decided(json!({"type":"release_stopped"}), false);
    assert_eq!(phase(&refusal), Some("stopping"));
    assert_a_holds_route(&refusal);

    assert_a_holds_route(&bench.quit());
    station.expect_control("<!>");
    station.assert_queries_only_until_closed();
}

fn restore_bd4n_feedback(bench: &Bench, station: &mut Station) {
    for heartbeat in [true, false, true] {
        station.bd4n_poll(heartbeat, false);
    }
    wait_for_position(bench, "reverse");
}

fn start_bd4n_movement(bench: &mut Bench, station: &mut Station) {
    restore_bd4n_feedback(bench, station);
    bench.decided(json!({"type":"reconcile"}), true);
    assert_a_holds_route(&reserve_a(bench, true));
    let movement = start_a(bench, 2, true);
    assert_eq!(phase(&movement), Some("moving"));
    assert_a_holds_route(&movement);
    station.expect_bd4n_control("<t 3 2 1>", false);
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

    fn bd4n_poll(&mut self, heartbeat: bool, west_lead_open: bool) {
        assert_eq!(self.requests.recv_timeout(WAIT).unwrap(), "<s>");
        self.finish_bd4n_poll(heartbeat, west_lead_open);
    }

    fn finish_bd4n_poll(&mut self, heartbeat: bool, west_lead_open: bool) {
        assert_eq!(self.requests.recv_timeout(WAIT).unwrap(), "<#>");
        let west = if west_lead_open {
            "<q 44><q 45>"
        } else {
            "<Q 44><q 45>"
        };
        let heartbeat = if heartbeat { "<Q 91>" } else { "<q 91>" };
        self.report(
            format!(
                "<iDCC-EX V-5.6.6 / ESP32 / EXCSB1 G-test><p1 A>\
                 <q 40><Q 41><Q 42><q 43>{west}<q 46><Q 47>\
                 <q 21><Q 22><Q 90>{heartbeat}<# 50>"
            )
            .as_bytes(),
        );
    }

    fn expect_bd4n_control(&mut self, expected: &str, west_lead_open: bool) {
        let deadline = Instant::now() + WAIT;
        loop {
            let wait = deadline.saturating_duration_since(Instant::now());
            assert!(!wait.is_zero(), "missing DCC-EX command {expected}");
            let frame = self.requests.recv_timeout(wait).unwrap();
            if frame == "<s>" {
                self.finish_bd4n_poll(false, west_lead_open);
            } else {
                assert_eq!(frame, expected);
                break;
            }
        }
    }

    fn expect_control(&self, expected: &str) {
        let deadline = Instant::now() + WAIT;
        loop {
            let wait = deadline.saturating_duration_since(Instant::now());
            assert!(!wait.is_zero(), "missing DCC-EX command {expected}");
            let actual = self.requests.recv_timeout(wait).unwrap();
            if !matches!(actual.as_str(), "<s>" | "<Q>" | "<#>") {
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
                Ok(frame) => assert!(
                    matches!(frame.as_str(), "<s>" | "<Q>" | "<#>"),
                    "unexpected frame {frame}"
                ),
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(error) => panic!("bench did not close native socket: {error}"),
            }
        }
    }
}
