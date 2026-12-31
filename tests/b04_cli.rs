use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use serde_json::{Value, json};

#[path = "support/audit.rs"]
mod audit_test;

const BINARY: &str = env!("CARGO_BIN_EXE_model-railway-control");
const FIXTURE: &str = include_str!("fixtures/b04.json");

fn run_cli(operation: &str, input: &[u8]) -> Output {
    let mut child = Command::new(BINARY)
        .args([operation, "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start model-railway-control");
    child
        .stdin
        .take()
        .expect("open input pipe")
        .write_all(input)
        .expect("send B04 input");
    child.wait_with_output().expect("collect B04 output")
}

fn expect_success(output: Output) -> Vec<u8> {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty());
    output.stdout
}

fn fixture() -> Value {
    serde_json::from_str(FIXTURE).expect("read B04 fixture")
}

fn simulate_fixture() -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/b04.json");
    let output = Command::new(BINARY)
        .arg("simulate")
        .arg(path)
        .output()
        .expect("run B04 fixture");
    expect_success(output)
}

fn simulate(scenario: &Value) -> Value {
    let input = serde_json::to_vec(scenario).expect("encode B04 input");
    let output = expect_success(run_cli("simulate", &input));
    serde_json::from_slice(&output).expect("read B04 report")
}

#[test]
fn b04_replay_is_byte_identical_across_fresh_processes() {
    let original = simulate_fixture();
    assert_eq!(simulate_fixture(), original);
    assert_eq!(expect_success(run_cli("replay", &original)), original);
}

struct GatewayProcess(std::process::Child);

impl Drop for GatewayProcess {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct ThrottleClient(std::io::BufReader<std::net::TcpStream>);

impl ThrottleClient {
    fn connect(address: std::net::SocketAddr) -> Self {
        let stream =
            std::net::TcpStream::connect_timeout(&address, std::time::Duration::from_secs(3))
                .expect("connect to loopback WiThrottle gateway");
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(3)))
            .expect("set WiThrottle read deadline");
        stream
            .set_write_timeout(Some(std::time::Duration::from_secs(3)))
            .expect("set WiThrottle write deadline");
        Self(std::io::BufReader::new(stream))
    }

    fn send(&mut self, bytes: &[u8]) {
        self.0
            .get_mut()
            .write_all(bytes)
            .expect("send WiThrottle command");
    }

    fn expect(&mut self, matches: impl Fn(&str) -> bool) -> String {
        use std::io::BufRead;

        let mut received = Vec::new();
        for _ in 0..24 {
            let mut line = String::new();
            let count = self.0.read_line(&mut line).unwrap_or_else(|error| {
                panic!("read WiThrottle response: {error}; received {received:?}")
            });
            assert_ne!(count, 0, "WiThrottle closed after {received:?}");
            let line = line.trim_end_matches(['\r', '\n']).to_owned();
            if matches(&line) {
                return line;
            }
            received.push(line);
        }
        panic!("WiThrottle response missing after {received:?}");
    }

    fn expect_line(&mut self, expected: &str) {
        self.expect(|line| line == expected);
    }

    fn expect_closed(&mut self) {
        use std::io::Read;

        let mut trailing = Vec::new();
        self.0
            .read_to_end(&mut trailing)
            .expect("gateway closes the connection after Q");
    }
}

fn step(report: &Value, sequence: usize) -> &Value {
    let step = &report["steps"][sequence - 1];
    assert_eq!(step["sequence"], sequence);
    step
}

fn train<'a>(step: &'a Value, id: &str) -> &'a Value {
    step["state"]["railway"]["locomotives"]
        .as_array()
        .expect("railway locomotives")
        .iter()
        .find(|train| train["id"] == id)
        .expect("configured locomotive")
}

fn no_effect(step: &Value) {
    assert_eq!(step["route_decisions"], json!([]));
    assert_eq!(step["commands"], json!([]));
    assert_eq!(step["acknowledgements"], json!([]));
}

fn command(step: &Value, speed_mm_per_tick: u32) {
    let expected = json!([{
        "type": "set_speed",
        "locomotive": "shunter",
        "speed_mm_per_tick": speed_mm_per_tick
    }]);
    assert_eq!(step["commands"], expected);
    assert_eq!(step["acknowledgements"], expected);
}

fn lease(owner: &str, client: Option<&str>, epoch: u64, speed_mm_per_tick: u32) -> Value {
    json!({
        "owner": owner,
        "client": client,
        "epoch": epoch,
        "requested_speed_mm_per_tick": speed_mm_per_tick
    })
}

fn protected_shunter_locks(step: &Value) -> Value {
    let holds = step["state"]["railway"]["locks"]
        .as_object()
        .expect("reported locks");
    Value::Object(
        holds
            .iter()
            .filter(|(_, hold)| hold["locomotive"] == "shunter")
            .map(|(resource, hold)| (resource.clone(), hold.clone()))
            .collect(),
    )
}

fn assert_motion(step: &Value, id: &str, block: &str, position_mm: u32, speed_mm_per_tick: u32) {
    let observation = train(step, id);
    assert_eq!(observation["block"], block, "event {}", step["sequence"]);
    assert_eq!(
        observation["position_mm"], position_mm,
        "event {}",
        step["sequence"]
    );
    assert_eq!(
        observation["speed_mm_per_tick"], speed_mm_per_tick,
        "event {}",
        step["sequence"]
    );
}

#[test]
fn b04_nonzero_takeover_and_return_preserve_movement_authority() {
    let report: Value = serde_json::from_slice(&simulate_fixture()).expect("read B04 report");
    assert_eq!(report["scenario"], fixture());
    let before = step(&report, 9);
    let acquired = step(&report, 10);
    assert_motion(before, "shunter", "headshunt", 450, 250);
    assert_eq!(train(before, "shunter")["facing"], "a");
    assert_eq!(train(before, "shunter")["direction"], "reverse");
    assert_eq!(train(before, "shunter")["active_route"], "to-goods");
    assert_motion(before, "main-train", "up-station", 750, 250);
    assert_eq!(
        before["state"]["leases"]["shunter"],
        lease("automation", None, 0, 250)
    );
    let expected_locks = json!({
        "block:headshunt": {"locomotive": "shunter", "route": "to-goods"},
        "block:goods-siding": {"locomotive": "shunter", "route": "to-goods"},
        "point:xo3-yard": {"locomotive": "shunter", "route": "to-goods"}
    });
    assert_eq!(protected_shunter_locks(before), expected_locks);
    assert_eq!(acquired["outcome"], "acquired");
    assert_eq!(acquired["state"]["railway"], before["state"]["railway"]);
    assert_eq!(
        acquired["state"]["leases"]["shunter"],
        lease("manual", Some("desk"), 1, 250)
    );
    no_effect(acquired);

    for (sequence, outcome) in [
        (11, "already_owned"),
        (12, "stale_lease"),
        (13, "stale_lease"),
        (14, "invalid_speed"),
        (15, "direction_denied"),
    ] {
        let denied = step(&report, sequence);
        assert_eq!(denied["outcome"], outcome);
        assert_eq!(denied["state"], acquired["state"]);
        no_effect(denied);
    }

    let trimmed = step(&report, 16);
    assert_eq!(trimmed["outcome"], "applied");
    assert_eq!(trimmed["state"]["railway"], acquired["state"]["railway"]);
    assert_eq!(
        trimmed["state"]["leases"]["shunter"],
        lease("manual", Some("desk"), 1, 125)
    );
    command(trimmed, 125);

    let unreconciled = step(&report, 17);
    assert_eq!(unreconciled["outcome"], "unreconciled");
    assert_eq!(unreconciled["state"], trimmed["state"]);
    no_effect(unreconciled);

    let observed = step(&report, 18);
    assert_motion(observed, "shunter", "headshunt", 325, 125);
    assert_motion(observed, "main-train", "up-station", 500, 250);
    assert_eq!(protected_shunter_locks(observed), expected_locks);

    let returned = step(&report, 19);
    assert_eq!(returned["outcome"], "released");
    assert_eq!(returned["state"]["railway"], observed["state"]["railway"]);
    assert_eq!(
        returned["state"]["leases"]["shunter"],
        lease("automation", None, 2, 125)
    );
    no_effect(returned);

    let old_desk = step(&report, 20);
    assert_eq!(old_desk["outcome"], "stale_lease");
    assert_eq!(old_desk["state"], returned["state"]);
    no_effect(old_desk);

    let next_tick = step(&report, 21);
    assert_motion(next_tick, "shunter", "headshunt", 200, 125);
    assert_motion(next_tick, "main-train", "up-station", 250, 250);
    assert_eq!(protected_shunter_locks(next_tick), expected_locks);
}

#[test]
fn b04_lost_client_stops_only_its_train_and_recovery_retains_locks() {
    let report: Value = serde_json::from_slice(&simulate_fixture()).expect("read B04 report");
    let before = step(&report, 22);
    let expected_locks = protected_shunter_locks(before);
    assert_eq!(expected_locks.as_object().expect("held resources").len(), 3);
    assert_eq!(
        before["state"]["leases"]["shunter"],
        lease("manual", Some("second-desk"), 3, 125)
    );

    let disconnected = step(&report, 23);
    assert_eq!(disconnected["outcome"], "disconnected");
    assert_eq!(disconnected["state"]["railway"], before["state"]["railway"]);
    assert_eq!(
        disconnected["state"]["leases"]["shunter"],
        lease("suspended", None, 4, 0)
    );
    command(disconnected, 0);

    let premature = step(&report, 24);
    assert_eq!(premature["outcome"], "unreconciled");
    assert_eq!(premature["state"], disconnected["state"]);
    no_effect(premature);

    let stopped = step(&report, 25);
    assert_motion(stopped, "shunter", "headshunt", 200, 0);
    assert_motion(stopped, "main-train", "up-station", 0, 0);
    assert_eq!(train(stopped, "main-train")["active_route"], Value::Null);
    assert_eq!(train(stopped, "shunter")["active_route"], "to-goods");
    assert_eq!(stopped["state"]["railway"]["locks"], expected_locks);

    let recovered = step(&report, 26);
    assert_eq!(recovered["outcome"], "acquired");
    assert_eq!(recovered["state"]["railway"], stopped["state"]["railway"]);
    assert_eq!(
        recovered["state"]["leases"]["shunter"],
        lease("manual", Some("recovery-desk"), 5, 0)
    );
    no_effect(recovered);

    let stale = step(&report, 27);
    assert_eq!(stale["outcome"], "stale_lease");
    assert_eq!(stale["state"], recovered["state"]);
    no_effect(stale);

    let returned = step(&report, 28);
    assert_eq!(returned["outcome"], "released");
    assert_eq!(returned["state"]["railway"], recovered["state"]["railway"]);
    assert_eq!(
        returned["state"]["leases"]["shunter"],
        lease("automation", None, 6, 0)
    );
    no_effect(returned);

    let resumed = step(&report, 29);
    assert_eq!(resumed["outcome"], "applied");
    assert_eq!(resumed["state"]["railway"], returned["state"]["railway"]);
    command(resumed, 150);
    assert_motion(step(&report, 30), "shunter", "headshunt", 50, 150);
    assert_motion(step(&report, 31), "shunter", "goods-siding", 900, 150);

    for sequence in 22..37 {
        assert_eq!(
            protected_shunter_locks(step(&report, sequence)),
            expected_locks,
            "protected route before contained stop, event {sequence}"
        );
    }
    let arrived = step(&report, 37);
    assert_motion(arrived, "shunter", "goods-siding", 0, 0);
    assert_eq!(train(arrived, "shunter")["active_route"], Value::Null);
    assert_eq!(arrived["state"]["railway"]["locks"], json!({}));
}

#[test]
fn b04_wrong_client_cannot_use_the_current_manual_epoch() {
    let mut scenario = fixture();
    let events = scenario["events"].as_array_mut().expect("fixture events");
    events.truncate(10);
    events.push(json!({
        "type": "manual_speed",
        "locomotive": "shunter",
        "client": "rival",
        "epoch": 1,
        "speed_step": 63
    }));
    let report = simulate(&scenario);
    let denied = step(&report, 11);
    assert_eq!(denied["outcome"], "stale_lease");
    assert_eq!(denied["state"], step(&report, 10)["state"]);
    no_effect(denied);
}

#[test]
fn b04_contained_stop_ends_movement_authority_without_reassigning_the_lease() {
    let mut scenario = fixture();
    let events = scenario["events"].as_array_mut().expect("fixture events");
    events.truncate(10);
    events.extend((0..6).map(|_| json!({"type": "tick"})));
    events.push(json!({
        "type": "release",
        "locomotive": "shunter",
        "client": "desk",
        "epoch": 1
    }));
    events.push(json!({
        "type": "auto_speed",
        "locomotive": "shunter",
        "epoch": 2,
        "speed_mm_per_tick": 150
    }));

    let report = simulate(&scenario);
    let moving = step(&report, 15);
    assert_motion(moving, "shunter", "goods-siding", 200, 250);
    assert_eq!(
        protected_shunter_locks(moving),
        protected_shunter_locks(step(&report, 10))
    );
    let stopped = step(&report, 16);
    assert_motion(stopped, "shunter", "goods-siding", 0, 0);
    assert_eq!(train(stopped, "shunter")["active_route"], Value::Null);
    assert_eq!(stopped["state"]["railway"]["locks"], json!({}));
    assert_eq!(
        stopped["state"]["leases"]["shunter"],
        lease("manual", Some("desk"), 1, 0)
    );

    let returned = step(&report, 17);
    assert_eq!(returned["outcome"], "released");
    assert_eq!(returned["state"]["railway"], stopped["state"]["railway"]);
    assert_eq!(
        returned["state"]["leases"]["shunter"],
        lease("automation", None, 2, 0)
    );
    no_effect(returned);
    let denied = step(&report, 18);
    assert_eq!(denied["outcome"], "no_authority");
    assert_eq!(denied["state"], returned["state"]);
    no_effect(denied);
}

#[test]
fn b04_replay_rejects_tampered_lease_or_missing_route_lock() {
    let original = simulate_fixture();
    let mut lease_rewrite: Value = serde_json::from_slice(&original).expect("read report");
    lease_rewrite["steps"][9]["state"]["leases"]["shunter"]["epoch"] = json!(93);
    let mut dropped_lock: Value = serde_json::from_slice(&original).expect("read report");
    dropped_lock["steps"][18]["state"]["railway"]["locks"]
        .as_object_mut()
        .expect("held resources")
        .remove("point:xo3-yard")
        .expect("held point");

    for (record, event) in [(lease_rewrite, 10), (dropped_lock, 19)] {
        let output = run_cli(
            "replay",
            &serde_json::to_vec(&record).expect("encode report"),
        );
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        let diagnostic = String::from_utf8_lossy(&output.stderr);
        assert!(diagnostic.contains("replay mismatch"), "{diagnostic}");
        assert!(
            diagnostic.contains(&format!("step {event}")),
            "{diagnostic}"
        );
    }
}

fn start_gateway() -> (
    GatewayProcess,
    std::net::SocketAddr,
    std::sync::mpsc::Receiver<String>,
) {
    use std::{
        io::{self, BufRead, BufReader},
        sync::mpsc,
        thread,
        time::Duration,
    };

    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/b04_live.json");
    let child = Command::new(BINARY)
        .arg("serve-withrottle")
        .arg(path)
        .args(["127.0.0.1:0", "30000"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start WiThrottle gateway");
    let mut process = GatewayProcess(child);
    let stderr = process.0.stderr.take().expect("read gateway status");
    let (ready, status) = mpsc::channel();
    let (session, notice) = mpsc::channel();
    thread::spawn(move || {
        let mut stderr = BufReader::new(stderr);
        let mut line = String::new();
        let outcome = stderr.read_line(&mut line).and(Ok(line));
        let _ = ready.send(outcome);
        let mut line = String::new();
        if stderr.read_line(&mut line).is_ok() {
            let _ = session.send(line);
        }
        let _ = io::copy(&mut stderr, &mut io::sink());
    });
    let line = status
        .recv_timeout(Duration::from_secs(5))
        .expect("gateway readiness")
        .expect("read readiness");
    let address = line
        .trim()
        .strip_prefix("WiThrottle listening on ")
        .unwrap_or_else(|| panic!("expected gateway bound address, received {line:?}"))
        .parse::<std::net::SocketAddr>()
        .expect("parse bound loopback address");
    assert!(address.ip().is_loopback());
    (process, address, notice)
}

fn expect_greeting(client: &mut ThrottleClient) {
    client.expect_line("VN2.0");
    let roster = client.expect(|line| line.starts_with("RL2"));
    assert!(
        roster.contains("shunter") && roster.contains("main-train"),
        "{roster}"
    );
    client.expect_line("PPA1");
    client.expect_line("*10");
}

#[test]
fn standalone_throttle_keeps_requested_and_observed_speeds_after_exit() {
    let (process, address, session) = start_gateway();
    let mut desk = ThrottleClient::connect(address);
    expect_greeting(&mut desk);
    desk.send(b"M0+S3<;>S3\nM0A*<;>V63\n");
    desk.expect_line("M0+S3<;>");
    desk.expect_line("M0AS3<;>V126");
    desk.expect_line("M0AS3<;>V63");
    let line = session
        .recv_timeout(std::time::Duration::from_secs(3))
        .expect("missing standalone audit session");
    let run = line.trim().strip_prefix("Audit session ").unwrap();
    let id = run.parse().unwrap();
    audit_test::read(None, id, 2);
    drop(process);
    let data = audit_test::read(None, id, 2);
    let speed: Value = serde_json::from_str(data.lines().nth(1).unwrap()).unwrap();
    assert_eq!(speed["action"], "speed");
    assert_eq!(speed["decision"], "accepted");
    assert_eq!(speed["motion"]["requested_mm_per_tick"], 125);
    assert_eq!(speed["motion"]["observed_mm_per_tick"], 250);
}

#[test]
fn b04_withrottle_tcp_acquires_controls_and_returns_a_moving_locomotive() {
    let (_process, address, _) = start_gateway();
    let mut desk = ThrottleClient::connect(address);
    let mut other = ThrottleClient::connect(address);
    expect_greeting(&mut desk);
    expect_greeting(&mut other);

    // Deliver a packet fragment and then both CRLF- and LF-delimited commands.
    desk.send(b"NDesk\r\nHUdesk-test\r\nM0+S");
    desk.send(b"3<;>S3\r\nM0A*<;>qR\n");
    desk.expect_line("M0+S3<;>");
    desk.expect_line("M0AS3<;>V126");
    desk.expect_line("M0AS3<;>R0");

    other.send(b"NRival\nHUrival-test\nM0+S3<;>S3\n");
    other.expect(|line| line.starts_with("HM"));

    desk.send(b"M0AS3<;>R1\rM0AS3<;>qR\r");
    desk.expect(|line| line.starts_with("HM"));
    desk.expect_line("M0AS3<;>R0");

    desk.send(b"M0A*<;>V63\n");
    desk.expect_line("M0AS3<;>V63");
    // The long tick interval keeps the independent motion observation at
    // 250 mm/tick until the requested speed matches 250 again.
    desk.send(b"M0-*<;>r\n");
    desk.expect(|line| line.starts_with("HM"));
    desk.send(b"M0AS3<;>V126\nM0-*<;>r\n");
    desk.expect_line("M0AS3<;>V126");
    desk.expect_line("M0-S3<;>");

    other.send(b"M0+S3<;>S3\n");
    other.expect_line("M0+S3<;>");
    other.expect_line("M0AS3<;>V126");
    other.expect_line("M0AS3<;>R0");
    other.send(b"M0-S3<;>r\nQ\n");
    other.expect_line("M0-S3<;>");
    other.expect_closed();
}
